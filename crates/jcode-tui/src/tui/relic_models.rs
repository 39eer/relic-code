//! relic: the short model list.
//!
//! Upstream lists every model once per reasoning level and every version of a
//! family side by side. Here a model has one row: its level is shown on the
//! row and changed with left/right, and versions that a newer one replaces
//! move to a second tab, "older". Models that cannot be used (no login for
//! them) have a third tab, "locked", and an unusable copy of a model that
//! can be used another way is left out. Typing a search still looks through
//! everything.

use super::{InlineInteractiveState, PickerAction, PickerEntry, PickerKind};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering};

/// The tabs of the model list, in the order Tab walks them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListTab {
    Models,
    Older,
    Locked,
}

const TABS: [ListTab; 3] = [ListTab::Models, ListTab::Older, ListTab::Locked];

/// Which tab the open model list shows. Only one list is open at a time, so
/// this lives here instead of in every place that builds a picker.
static TAB: AtomicU8 = AtomicU8::new(0);

pub(crate) fn tab() -> ListTab {
    TABS[usize::from(TAB.load(Ordering::Relaxed)) % TABS.len()]
}

pub(crate) fn set_tab(tab: ListTab) {
    let at = TABS.iter().position(|known| *known == tab).unwrap_or(0);
    TAB.store(at as u8, Ordering::Relaxed);
}

/// Back to the first tab: a list that opens always starts there.
pub(crate) fn reset_tab() {
    set_tab(ListTab::Models);
}

/// A list of models to switch to, as opposed to accounts, logins or the
/// per-agent model choices that reuse the same picker.
fn is_model_list(picker: &InlineInteractiveState) -> bool {
    picker.kind == PickerKind::Model
        && picker
            .entries
            .iter()
            .any(|entry| matches!(entry.action, PickerAction::Model))
}

/// The model id of a row, without the level the row shows after it.
pub(crate) fn base_name(entry: &PickerEntry) -> &str {
    if entry.effort.is_some() {
        entry
            .name
            .rsplit_once(" (")
            .map(|(base, _)| base)
            .unwrap_or(&entry.name)
    } else {
        &entry.name
    }
}

/// Words that mark a build of the same model, not a different family.
const BUILD_WORDS: &[&str] = &["preview", "latest", "exp", "experimental", "beta"];

/// `claude-fable-5-2` -> (`claude-fable`, [5, 2]). The family is the name
/// without its version numbers, so two versions of one model share it.
pub(crate) fn family_version(model: &str) -> (String, Vec<u32>) {
    let lowered = model.trim().to_ascii_lowercase();
    // "anthropic/claude-opus-4.7" and "claude-opus-4-7" are one family
    let last = lowered.rsplit('/').next().unwrap_or("");
    // a tag such as "[1m]" or ":free" stays part of the family
    let (name, tag) = match last.find(|c: char| c == '[' || c == ':' || c == '@') {
        Some(at) => (&last[..at], &last[at..]),
        None => (last, ""),
    };
    let mut family: Vec<&str> = Vec::new();
    let mut version: Vec<u32> = Vec::new();
    let mut dated = false;
    for token in name.split(|c: char| c == '-' || c == '_' || c == ' ') {
        if token.is_empty() || BUILD_WORDS.contains(&token) {
            continue;
        }
        let digits = token.chars().filter(|c| c.is_ascii_digit()).count();
        let numeric = digits > 0 && token.chars().all(|c| c.is_ascii_digit() || c == '.');
        if !numeric {
            family.push(token);
            continue;
        }
        // a build date ("20250805", "0613", "2024-08-06"), not a version
        if dated || (digits >= 4 && !token.contains('.')) {
            dated = true;
            continue;
        }
        for part in token.split('.') {
            if let Ok(number) = part.parse::<u32>() {
                version.push(number);
            }
        }
    }
    (format!("{}{}", family.join("-"), tag), version)
}

/// A model served by an openai-compatible profile: a local server, or a host
/// the user added by hand. What is there was put there on purpose, so none of
/// it is called older.
fn is_own_server(api_method: &str) -> bool {
    matches!(
        crate::provider::ModelRouteApiMethod::parse(api_method),
        crate::provider::ModelRouteApiMethod::OpenAiCompatible { .. }
    )
}

/// Flag every model row that a newer usable version of the same family
/// replaces, so the "older" tab takes it. A newer version that cannot be used
/// (no login for it) does not push the usable one out.
pub(crate) fn mark_superseded(entries: &mut [PickerEntry]) {
    let keys: Vec<Option<(String, Vec<u32>)>> = entries
        .iter()
        .map(|entry| {
            if !matches!(entry.action, PickerAction::Model) {
                return None;
            }
            if entry
                .active_option()
                .is_some_and(|route| is_own_server(&route.api_method))
            {
                return None;
            }
            let (family, version) = family_version(base_name(entry));
            (!version.is_empty()).then_some((family, version))
        })
        .collect();
    let mut newest: HashMap<&str, &[u32]> = HashMap::new();
    for (entry, key) in entries.iter().zip(&keys) {
        let Some((family, version)) = key else {
            continue;
        };
        if !entry.active_option().is_some_and(|route| route.available) {
            continue;
        }
        let best = newest.entry(family.as_str()).or_insert(version.as_slice());
        if version.as_slice() > *best {
            *best = version.as_slice();
        }
    }
    for (entry, key) in entries.iter_mut().zip(&keys) {
        let Some((family, version)) = key else {
            continue;
        };
        if newest
            .get(family.as_str())
            .is_some_and(|best| version.as_slice() < *best)
        {
            entry.old = true;
        }
    }
}

/// One rule of the user's own "older" list. `gemini<4`: every gemini below
/// version 4 is older. `grok=4.7`: of grok, only version 4.7 is not.
#[derive(Debug, PartialEq)]
struct OlderRule {
    line: String,
    only: bool,
    version: Vec<u32>,
}

/// Rules are separated by commas or semicolons. One that does not read as
/// `name<version` or `name=version` is skipped.
fn parse_older_rules(text: &str) -> Vec<OlderRule> {
    text.split(|c: char| c == ',' || c == ';')
        .filter_map(|part| {
            let part = part.trim().to_ascii_lowercase();
            let at = part.find(|c: char| c == '<' || c == '=')?;
            let line = part[..at].trim().to_string();
            let version: Vec<u32> = part[at + 1..]
                .trim()
                .split('.')
                .map(|number| number.trim().parse::<u32>())
                .collect::<Result<_, _>>()
                .ok()?;
            if line.is_empty() || version.is_empty() {
                return None;
            }
            Some(OlderRule {
                line,
                only: part.as_bytes()[at] == b'=',
                version,
            })
        })
        .collect()
}

/// Whether the rules send this model to the older tab. The line of a model
/// is the first word of its name: `gemini`, `gpt`, `grok`.
fn rule_says_older(rules: &[OlderRule], model: &str) -> bool {
    let (family, version) = family_version(model);
    let line = family
        .split(|c: char| c == '-' || c == '[' || c == ':' || c == '@')
        .next()
        .unwrap_or("");
    let mut has_only = false;
    let mut kept = false;
    for rule in rules.iter().filter(|rule| rule.line == line) {
        if rule.only {
            has_only = true;
            kept |= version.starts_with(&rule.version);
        } else if !version.is_empty() && version < rule.version {
            return true;
        }
    }
    has_only && !kept
}

/// The user's own list of what is older (`RELIC_OLDER_MODELS`), on top of
/// the automatic rule. Release names change with every version (`gpt-5.6-luna`,
/// `gpt-6-astra`), so no automatic rule can tell that one replaced the other.
/// What runs on the user's own server is left alone here too.
pub(crate) fn mark_listed_older(entries: &mut [PickerEntry], rules_text: &str) {
    let rules = parse_older_rules(rules_text);
    if rules.is_empty() {
        return;
    }
    for entry in entries.iter_mut() {
        if !matches!(entry.action, PickerAction::Model) {
            continue;
        }
        if entry
            .active_option()
            .is_some_and(|route| is_own_server(&route.api_method))
        {
            continue;
        }
        if rule_says_older(&rules, base_name(entry)) {
            entry.old = true;
        }
    }
}

/// The rules the launcher passed, or nothing.
pub(crate) fn older_rules_from_env() -> String {
    std::env::var("RELIC_OLDER_MODELS").unwrap_or_default()
}

/// A model row whose way in says no: no login for it, or not in the plan.
/// Drawn with a cross in front.
fn is_locked(entry: &PickerEntry) -> bool {
    matches!(entry.action, PickerAction::Model)
        && entry
            .active_option()
            .is_some_and(|route| !route.available)
}

/// The same model listed again for a way in the user does not have (a key,
/// another provider) is a row that can only say no. When the model can be
/// used through another row the unusable copy is left out, unless it is the
/// row in use, a favourite or the saved default. Names are compared the way
/// versions are, so `anthropic/claude-opus-4.7` is `claude-opus-4-7`.
pub(crate) fn drop_unusable_twins(entries: &mut Vec<PickerEntry>) {
    let usable: HashSet<(String, Vec<u32>)> = entries
        .iter()
        .filter(|entry| {
            matches!(entry.action, PickerAction::Model)
                && entry.active_option().is_some_and(|route| route.available)
        })
        .map(|entry| family_version(base_name(entry)))
        .collect();
    if usable.is_empty() {
        return;
    }
    entries.retain(|entry| {
        entry.is_current
            || entry.is_favorite
            || entry.is_default
            || !is_locked(entry)
            || !usable.contains(&family_version(base_name(entry)))
    });
}

/// The account a row is pinned to: ("claude-oauth", "me") for the method
/// `claude-oauth@me`.
fn pinned_account(api_method: &str) -> Option<(&str, &str)> {
    let label = jcode_provider_core::oauth_account_label(api_method)?;
    let (base, _) = api_method.trim().split_once("@")?;
    Some((base, label))
}

/// One login, two rows: a provider with accounts lists every model once for
/// "whichever account" and once for each account. With a single account both
/// rows do the same thing, so the pinned one is left out, unless it is the
/// row in use, a favourite or the saved default.
pub(crate) fn drop_single_account_twins(entries: &mut Vec<PickerEntry>) {
    let mut accounts: HashMap<String, Vec<String>> = HashMap::new();
    let mut unpinned: Vec<(String, String)> = Vec::new();
    for entry in entries.iter() {
        if !matches!(entry.action, PickerAction::Model) {
            continue;
        }
        let Some(route) = entry.active_option() else {
            continue;
        };
        match pinned_account(&route.api_method) {
            Some((base, label)) => {
                let labels = accounts.entry(base.to_string()).or_default();
                if !labels.iter().any(|known| known == label) {
                    labels.push(label.to_string());
                }
            }
            None => unpinned.push((
                base_name(entry).to_string(),
                route.api_method.trim().to_string(),
            )),
        }
    }
    entries.retain(|entry| {
        if entry.is_current
            || entry.is_favorite
            || entry.is_default
            || !matches!(entry.action, PickerAction::Model)
        {
            return true;
        }
        let Some((base, _)) = entry
            .active_option()
            .and_then(|route| pinned_account(&route.api_method))
        else {
            return true;
        };
        let single = accounts.get(base).is_some_and(|labels| labels.len() == 1);
        let model = base_name(entry);
        !(single
            && unpinned
                .iter()
                .any(|(name, method)| name == model && method == base))
    });
}

/// The levels each folded antigravity model really has, by (name without the
/// level, route). Filled when the list is built, read when a row is drawn or
/// its level is moved.
static SIBLING_LEVELS: Mutex<Option<HashMap<(String, String), Vec<&'static str>>>> =
    Mutex::new(None);

/// A row for a model that carries its level in its name, the way antigravity
/// lists them (`gemini-4-neon-high`): the name without the level, and the
/// level.
pub(crate) fn sibling_row(entry: &PickerEntry) -> Option<(&str, &'static str)> {
    if entry.effort.is_some() || !matches!(entry.action, PickerAction::Model) {
        return None;
    }
    let route = entry.active_option()?;
    if !route.provider.eq_ignore_ascii_case("antigravity") {
        return None;
    }
    jcode_provider_core::reasoning::split_antigravity_model_effort(&entry.name)
}

fn sibling_key(entry: &PickerEntry, base: &str) -> (String, String) {
    let method = entry
        .active_option()
        .map(|route| route.api_method.clone())
        .unwrap_or_default();
    (base.to_ascii_lowercase(), method)
}

/// Like `sibling_row`, for a row that has more than one level to move
/// between: such a row is drawn as `name <level>`.
pub(crate) fn folded_row(entry: &PickerEntry) -> Option<(&str, &'static str)> {
    let found = sibling_row(entry)?;
    (ladder(entry).len() >= 2).then_some(found)
}

/// Antigravity lists a model once per level (`-low`, `-medium`, `-high`).
/// Keep one row of each: the one in use, else a favourite or the saved
/// default, else `high`, else the first. Left/right then walk the levels by
/// turning the row into its sibling.
pub(crate) fn fold_sibling_levels(entries: &mut Vec<PickerEntry>) {
    let order = jcode_provider_core::reasoning::ANTIGRAVITY_EFFORT_SUFFIXES;
    let mut keep: HashMap<(String, String), (usize, u8)> = HashMap::new();
    let mut levels: HashMap<(String, String), Vec<&'static str>> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let Some((base, level)) = sibling_row(entry) else {
            continue;
        };
        let key = sibling_key(entry, base);
        let usable = entry.active_option().is_some_and(|route| route.available);
        let mut rank: u8 = if entry.is_current {
            0
        } else if entry.is_favorite || entry.is_default {
            1
        } else if level == "high" {
            2
        } else {
            3
        };
        if !usable {
            rank += 4;
        }
        let known = levels.entry(key.clone()).or_default();
        if !known.contains(&level) {
            known.push(level);
        }
        let slot = keep.entry(key).or_insert((index, rank));
        if rank < slot.1 {
            *slot = (index, rank);
        }
    }
    for known in levels.values_mut() {
        known.sort_by_key(|level| order.iter().position(|name| name == level));
    }
    let kept: Vec<usize> = keep.values().map(|(index, _)| *index).collect();
    let mut index = 0;
    entries.retain(|entry| {
        let here = index;
        index += 1;
        sibling_row(entry).is_none() || kept.contains(&here)
    });
    if let Ok(mut store) = SIBLING_LEVELS.lock() {
        *store = Some(levels);
    }
}

/// The level a row is on.
fn level_of(entry: &PickerEntry) -> Option<&str> {
    match sibling_row(entry) {
        Some((_, level)) => Some(level),
        None => entry.effort.as_deref(),
    }
}

/// How a level is written on a row.
pub(crate) fn level_label(level: &str) -> &str {
    if level == "medium" { "med" } else { level }
}

/// The reasoning levels a row can be switched between; empty when its route
/// has none.
pub(crate) fn ladder(entry: &PickerEntry) -> Vec<&'static str> {
    if let Some((base, _)) = sibling_row(entry) {
        // the levels this model was listed with; a guess from its name when
        // the list was not built here
        let listed = SIBLING_LEVELS.lock().ok().and_then(|store| {
            store
                .as_ref()
                .and_then(|levels| levels.get(&sibling_key(entry, base)).cloned())
        });
        return listed.unwrap_or_else(|| {
            jcode_provider_core::inferred_reasoning_efforts(Some("antigravity"), Some(&entry.name))
                .into_iter()
                .filter(|level| !crate::prompt::is_swarm_mode_effort(level))
                .collect()
        });
    }
    if entry.effort.is_none() || !matches!(entry.action, PickerAction::Model) {
        return Vec::new();
    }
    let Some(route) = entry.active_option() else {
        return Vec::new();
    };
    jcode_provider_core::inferred_reasoning_efforts(Some(&route.api_method), Some(base_name(entry)))
        .into_iter()
        .filter(|level| !crate::prompt::is_swarm_mode_effort(level))
        .collect()
}

/// The level a model's single row starts on: the first wish its route can
/// do, else "high", else the middle of its ladder.
pub(crate) fn pick_level<'a>(levels: &[&'a str], wishes: &[Option<&str>]) -> Option<&'a str> {
    let usable: Vec<&'a str> = levels
        .iter()
        .copied()
        .filter(|level| !crate::prompt::is_swarm_mode_effort(level))
        .collect();
    for wish in wishes.iter().copied().flatten() {
        if let Some(found) = usable
            .iter()
            .copied()
            .find(|level| level.eq_ignore_ascii_case(wish))
        {
            return Some(found);
        }
    }
    usable
        .iter()
        .copied()
        .find(|level| *level == "high")
        .or_else(|| usable.get(usable.len() / 2).copied())
}

/// Left/right on a model row: move its level one step. True when the key was
/// used, so the caller stops there.
pub(crate) fn step_level(picker: &mut InlineInteractiveState, delta: isize) -> bool {
    if picker.column != 0 || !is_model_list(picker) {
        return false;
    }
    let Some(entry) = picker.selected_entry_mut() else {
        return false;
    };
    let levels = ladder(entry);
    if levels.len() < 2 {
        return false;
    }
    let at = level_of(entry)
        .and_then(|current| levels.iter().position(|level| *level == current))
        .unwrap_or(0);
    let level = levels[at.saturating_add_signed(delta).min(levels.len() - 1)];
    if let Some((base, _)) = sibling_row(entry) {
        // the level is part of the model name: the row becomes its sibling
        let name = format!("{base}-{level}");
        entry.name = name;
        return true;
    }
    let name = format!("{} ({})", base_name(entry), level_label(level));
    entry.name = name;
    entry.effort = Some(level.to_string());
    true
}

/// The tab a row is listed on. The row in use is always on the first one,
/// so the list never opens without it.
fn tab_of(entry: &PickerEntry) -> ListTab {
    if entry.is_current {
        ListTab::Models
    } else if is_locked(entry) {
        ListTab::Locked
    } else if entry.old {
        ListTab::Older
    } else {
        ListTab::Models
    }
}

/// Keep only the rows of the tab in view. Called when no search text is
/// typed; a search looks through every tab.
pub(crate) fn apply_tab(picker: &mut InlineInteractiveState) {
    if !is_model_list(picker) {
        return;
    }
    let shown = tab();
    let keep: Vec<usize> = picker
        .filtered
        .iter()
        .copied()
        .filter(|&index| {
            picker
                .entries
                .get(index)
                .is_some_and(|entry| tab_of(entry) == shown)
        })
        .collect();
    if keep.is_empty() {
        // nothing on this tab: fall back rather than show an empty list. On
        // the first tab that means nothing can be used yet, and the list
        // shows what there is.
        if shown != ListTab::Models {
            reset_tab();
            apply_tab(picker);
        }
        return;
    }
    picker.filtered = keep;
    picker.selected = picker.selected.min(picker.filtered.len() - 1);
}

/// Tab on the model list: step to the next tab that has rows (models, older,
/// locked, and round again). False when there is nothing to switch to, so
/// Tab keeps its usual job.
pub(crate) fn toggle_tab(picker: &mut InlineInteractiveState) -> bool {
    if !picker.filter.is_empty() || !is_model_list(picker) {
        return false;
    }
    let now = TABS.iter().position(|known| *known == tab()).unwrap_or(0);
    let next = (1..TABS.len())
        .map(|step| TABS[(now + step) % TABS.len()])
        .find(|next| {
            *next == ListTab::Models || picker.entries.iter().any(|entry| tab_of(entry) == *next)
        });
    let Some(next) = next else {
        return false;
    };
    set_tab(next);
    picker.filtered = (0..picker.entries.len()).collect();
    picker.selected = 0;
    apply_tab(picker);
    true
}

/// What the line under the list header shows: the tabs and the levels of the
/// selected model.
pub(crate) struct Bar {
    pub tab: ListTab,
    pub older_count: usize,
    pub locked_count: usize,
    pub levels: Vec<&'static str>,
    pub level: Option<usize>,
}

pub(crate) fn bar(picker: &InlineInteractiveState) -> Option<Bar> {
    if !is_model_list(picker) {
        return None;
    }
    let count = |wanted: ListTab| {
        picker
            .entries
            .iter()
            .filter(|entry| tab_of(entry) == wanted)
            .count()
    };
    let older_count = count(ListTab::Older);
    let locked_count = count(ListTab::Locked);
    let (levels, level) = match picker.selected_entry() {
        Some(entry) => {
            let levels = ladder(entry);
            let at = level_of(entry)
                .and_then(|current| levels.iter().position(|level| *level == current));
            (levels, at)
        }
        None => (Vec::new(), None),
    };
    if older_count == 0 && locked_count == 0 && levels.is_empty() {
        return None;
    }
    Some(Bar {
        tab: tab(),
        older_count,
        locked_count,
        levels,
        level,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::PickerOption;

    fn row(name: &str, method: &str, level: Option<&str>, available: bool) -> PickerEntry {
        PickerEntry {
            name: match level {
                Some(level) => format!("{name} ({})", level_label(level)),
                None => name.to_string(),
            },
            options: vec![PickerOption {
                provider: "test".to_string(),
                api_method: method.to_string(),
                available,
                detail: String::new(),
                estimated_reference_cost_micros: None,
            }],
            action: PickerAction::Model,
            selected_option: 0,
            is_current: false,
            is_default: false,
            is_favorite: false,
            recommended: false,
            recommendation_rank: usize::MAX,
            usage_score: 0,
            old: false,
            created_date: None,
            effort: level.map(str::to_string),
        }
    }

    fn list(entries: Vec<PickerEntry>) -> InlineInteractiveState {
        InlineInteractiveState {
            kind: PickerKind::Model,
            filtered: (0..entries.len()).collect(),
            entries,
            selected: 0,
            column: 0,
            filter: String::new(),
            preview: false,
        }
    }

    #[test]
    fn relic_newer_versions_send_the_old_ones_to_the_older_tab() {
        let mut entries = vec![
            row("claude-fable-5", "openrouter", None, true),
            row("claude-fable-5-1", "openrouter", None, true),
            row("claude-fable-5-2", "openrouter", None, true),
            row("claude-opus-5-5", "openrouter", None, true),
            // a newer one that cannot be used does not push the usable one out
            row("claude-sonnet-9", "openrouter", None, false),
            row("claude-sonnet-5-5", "openrouter", None, true),
            // what runs on the user's own server is never older
            row("mymodel-1", "openai-compatible", None, true),
            row("mymodel-2", "openai-compatible", None, true),
        ];
        mark_superseded(&mut entries);
        let old: Vec<bool> = entries.iter().map(|entry| entry.old).collect();
        assert_eq!(old, [true, true, false, false, false, false, false, false]);

        reset_tab();
        let mut picker = list(entries);
        apply_tab(&mut picker);
        // the one that cannot be used is on its own tab, "locked"
        assert_eq!(picker.filtered, [2, 3, 5, 6, 7]);
        assert_eq!(
            bar(&picker).map(|bar| (bar.tab, bar.older_count, bar.locked_count)),
            Some((ListTab::Models, 2, 1))
        );
        assert!(toggle_tab(&mut picker));
        assert_eq!(picker.filtered, [0, 1]);
        assert!(toggle_tab(&mut picker));
        assert_eq!(picker.filtered, [4]);
        assert_eq!(bar(&picker).map(|bar| bar.tab), Some(ListTab::Locked));
        assert!(toggle_tab(&mut picker));
        assert_eq!(picker.filtered, [2, 3, 5, 6, 7]);
        // the row in use stays on the first tab even when it cannot be used
        picker.entries[4].is_current = true;
        picker.filtered = (0..picker.entries.len()).collect();
        apply_tab(&mut picker);
        assert_eq!(picker.filtered, [2, 3, 4, 5, 6, 7]);
        // no locked rows left: Tab goes to older and straight back
        assert!(toggle_tab(&mut picker));
        assert_eq!(picker.filtered, [0, 1]);
        assert!(toggle_tab(&mut picker));
        assert_eq!(picker.filtered, [2, 3, 4, 5, 6, 7]);
        // a search is typed: Tab keeps its usual job
        picker.filter = "fable".to_string();
        assert!(!toggle_tab(&mut picker));
        // nothing can be used yet: the list shows what there is
        let mut none = list(vec![
            row("grok-5", "openrouter", None, false),
            row("gemini-4", "openrouter", None, false),
        ]);
        apply_tab(&mut none);
        assert_eq!(none.filtered, [0, 1]);
        reset_tab();
    }

    #[test]
    fn relic_the_users_own_list_says_what_is_older() {
        let mut entries = vec![
            row("gemini-3.8-flash", "https", Some("high"), true),
            row("gemini-2.5-flash-thinking", "https", None, true),
            row("gemini-4-neon", "https", None, true),
            row("gpt-5.6-luna", "openai-oauth", None, true),
            row("gpt-6-astra", "openai-oauth", None, true),
            // no version in the name: a "below" rule has nothing to compare
            row("gpt-oss-120b-medium", "https", None, true),
            row("grok-4.7-high-fast", "grok-build", None, true),
            row("grok-4.6", "grok-build", None, true),
            row("grok-code-fast-1", "grok-build", None, true),
            row("grok-build", "grok-build", None, true),
            // a line no rule names
            row("claude-opus-5-5", "claude-oauth", None, true),
            // what runs on the user's own server is never older
            row("gemini-3-local", "openai-compatible", None, true),
        ];
        mark_listed_older(
            &mut entries,
            " gemini<4, GPT < 6 ;grok=4.7, nonsense, =3, claude<",
        );
        let old: Vec<bool> = entries.iter().map(|entry| entry.old).collect();
        assert_eq!(
            old,
            [
                true, true, false, true, false, false, false, true, true, true, false, false
            ]
        );

        // two versions of one line may stay
        let mut two = vec![
            row("grok-4.7", "grok-build", None, true),
            row("grok-5", "grok-build", None, true),
            row("grok-4.6", "grok-build", None, true),
        ];
        mark_listed_older(&mut two, "grok=4.7,grok=5");
        let old: Vec<bool> = two.iter().map(|entry| entry.old).collect();
        assert_eq!(old, [false, false, true]);

        // no rules: nothing changes
        let mut none = vec![row("gemini-3.8-flash", "https", None, true)];
        mark_listed_older(&mut none, "");
        assert!(!none[0].old);
    }

    #[test]
    fn relic_an_unusable_copy_of_a_usable_model_is_left_out() {
        let mut entries = vec![
            row("claude-fable-5-2", "claude-oauth", Some("high"), true),
            // the same model through a key the user does not have
            row("claude-fable-5-2", "anthropic-api-key", Some("high"), false),
            // and under another spelling of its name
            row("anthropic/claude-fable-5.2", "openrouter", None, false),
            // not reachable any other way: it stays, for the locked tab
            row("grok-5", "openrouter", None, false),
            // a different model of the same family
            row("claude-fable-5-2[1m]", "anthropic-api-key", None, false),
            // an older version nobody is logged in for
            row("claude-fable-5-1", "anthropic-api-key", None, false),
        ];
        // an unusable copy that is a favourite stays
        entries.push(PickerEntry {
            is_favorite: true,
            ..row("claude-fable-5-2", "bedrock", None, false)
        });
        drop_unusable_twins(&mut entries);
        let names: Vec<String> = entries
            .iter()
            .map(|entry| {
                let method = entry.active_option().map(|route| route.api_method.clone());
                format!("{} {}", entry.name, method.unwrap_or_default())
            })
            .collect();
        assert_eq!(
            names,
            [
                "claude-fable-5-2 (high) claude-oauth",
                "grok-5 openrouter",
                "claude-fable-5-2[1m] anthropic-api-key",
                "claude-fable-5-1 anthropic-api-key",
                "claude-fable-5-2 bedrock",
            ]
        );

        // nothing usable: every row stays, there is no better copy of any
        let mut locked = vec![
            row("grok-5", "openrouter", None, false),
            row("grok-5", "xai-api-key", None, false),
        ];
        drop_unusable_twins(&mut locked);
        assert_eq!(locked.len(), 2);
    }

    #[test]
    fn relic_one_account_shows_each_model_once() {
        let names = |entries: &[PickerEntry]| -> Vec<String> {
            entries
                .iter()
                .map(|entry| {
                    let method = entry.active_option().map(|route| route.api_method.clone());
                    format!("{} {}", entry.name, method.unwrap_or_default())
                })
                .collect()
        };
        let mut one = vec![
            row("claude-fable-5-2", "claude-oauth", None, true),
            row("claude-fable-5-2", "claude-oauth@me", None, true),
            row("claude-opus-5-5", "claude-oauth@me", None, true),
            row("gpt-6", "openai-oauth@me", None, true),
        ];
        // a pinned row that is a favourite stays
        one.push(PickerEntry {
            is_favorite: true,
            ..row("claude-opus-5-5", "claude-oauth@me", None, true)
        });
        one.push(row("claude-opus-5-5", "claude-oauth", None, true));
        drop_single_account_twins(&mut one);
        assert_eq!(
            names(&one),
            [
                "claude-fable-5-2 claude-oauth",
                "gpt-6 openai-oauth@me",
                "claude-opus-5-5 claude-oauth@me",
                "claude-opus-5-5 claude-oauth",
            ]
        );

        // two accounts: the pinned rows are how one is chosen, so they stay
        let mut two = vec![
            row("claude-fable-5-2", "claude-oauth", None, true),
            row("claude-fable-5-2", "claude-oauth@me", None, true),
            row("claude-fable-5-2", "claude-oauth@work", None, true),
        ];
        drop_single_account_twins(&mut two);
        assert_eq!(two.len(), 3);
    }

    #[test]
    fn relic_models_with_the_level_in_their_name_fold_into_one_row() {
        let agy = |name: &str| {
            let mut entry = row(name, "https", None, true);
            entry.options[0].provider = "Antigravity".to_string();
            entry
        };
        let mut entries = vec![
            agy("gemini-4-neon-low"),
            agy("gemini-4-neon-medium"),
            agy("gemini-4-neon-high"),
            agy("gemini-3-flash"),
            agy("gpt-oss-120b-medium"),
            // the same ending on another provider is just a name
            row("o4-mini-high", "openrouter", None, true),
            row("o4-mini-low", "openrouter", None, true),
        ];
        fold_sibling_levels(&mut entries);
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "gemini-4-neon-high",
                "gemini-3-flash",
                "gpt-oss-120b-medium",
                "o4-mini-high",
                "o4-mini-low",
            ]
        );
        let mut picker = list(entries);
        assert_eq!(ladder(&picker.entries[0]), ["low", "medium", "high"]);
        assert_eq!(
            folded_row(&picker.entries[0]),
            Some(("gemini-4-neon", "high"))
        );
        assert_eq!(bar(&picker).and_then(|bar| bar.level), Some(2));
        assert!(step_level(&mut picker, -1));
        assert_eq!(picker.entries[0].name, "gemini-4-neon-medium");
        assert!(step_level(&mut picker, 5));
        assert_eq!(picker.entries[0].name, "gemini-4-neon-high");
        // one level only: nothing to move between, the name stays as it is
        picker.selected = 2;
        assert!(!step_level(&mut picker, 1));
        assert_eq!(folded_row(&picker.entries[2]), None);
    }

    #[test]
    fn relic_left_and_right_move_the_level_of_a_row() {
        let model = "anthropic/claude-fable-5.2";
        let probe = row(model, "openrouter", Some("high"), true);
        let levels = ladder(&probe);
        assert!(levels.len() >= 2, "{levels:?}");
        let mut picker = list(vec![
            row(model, "openrouter", Some(levels[0]), true),
            row("plain-model", "openai-compatible", None, true),
        ]);
        // already at the first level: the key is used, nothing moves
        assert!(step_level(&mut picker, -1));
        assert_eq!(picker.entries[0].effort.as_deref(), Some(levels[0]));
        assert!(step_level(&mut picker, 1));
        assert_eq!(picker.entries[0].effort.as_deref(), Some(levels[1]));
        assert_eq!(base_name(&picker.entries[0]), model);
        assert_eq!(
            picker.entries[0].name,
            format!("{model} ({})", level_label(levels[1]))
        );
        assert_eq!(bar(&picker).and_then(|bar| bar.level), Some(1));
        // a row without levels leaves the key to the caller
        picker.selected = 1;
        assert!(!step_level(&mut picker, 1));
    }

    #[test]
    fn relic_family_is_the_name_without_its_version() {
        let cases: &[(&str, &str, &[u32])] = &[
            ("claude-fable-5-2", "claude-fable", &[5, 2]),
            ("claude-fable-5", "claude-fable", &[5]),
            ("claude-3-5-sonnet-20241022", "claude-sonnet", &[3, 5]),
            ("anthropic/claude-opus-4.7", "claude-opus", &[4, 7]),
            ("gpt-5.5-codex", "gpt-codex", &[5, 5]),
            ("gpt-4o-2024-08-06", "gpt-4o", &[]),
            ("gemini-3-pro-preview", "gemini-pro", &[3]),
            ("claude-opus-4-7[1m]", "claude-opus[1m]", &[4, 7]),
            ("qwen3.8-flash-next", "qwen3.8-flash-next", &[]),
        ];
        for (model, family, version) in cases {
            let (got_family, got_version) = family_version(model);
            assert_eq!(&got_family, family, "{model}");
            assert_eq!(got_version.as_slice(), *version, "{model}");
        }
    }

    #[test]
    fn relic_a_row_starts_on_the_first_wish_it_can_do() {
        let levels = ["low", "medium", "high", "xhigh"];
        assert_eq!(pick_level(&levels, &[None, Some("xhigh")]), Some("xhigh"));
        assert_eq!(pick_level(&levels, &[Some("max"), None]), Some("high"));
        assert_eq!(pick_level(&["low", "medium"], &[]), Some("medium"));
        assert_eq!(pick_level(&[], &[Some("high")]), None);
    }
}
