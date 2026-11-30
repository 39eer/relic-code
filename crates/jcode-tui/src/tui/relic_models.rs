//! relic: the short model list.
//!
//! Upstream lists every model once per reasoning level and every version of a
//! family side by side. Here a model has one row: its level is shown on the
//! row and changed with left/right, and versions that a newer one replaces
//! move to a second tab, "older". Typing a search still looks through
//! everything.

use super::{InlineInteractiveState, PickerAction, PickerEntry, PickerKind};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

/// Which tab the open model list shows. Only one list is open at a time, so
/// this lives here instead of in every place that builds a picker.
static OLDER_TAB: AtomicBool = AtomicBool::new(false);

pub(crate) fn older_tab() -> bool {
    OLDER_TAB.load(Ordering::Relaxed)
}

pub(crate) fn set_older_tab(on: bool) {
    OLDER_TAB.store(on, Ordering::Relaxed);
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

/// How a level is written on a row.
pub(crate) fn level_label(level: &str) -> &str {
    if level == "medium" { "med" } else { level }
}

/// The reasoning levels a row can be switched between; empty when its route
/// has none.
pub(crate) fn ladder(entry: &PickerEntry) -> Vec<&'static str> {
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
    let at = entry
        .effort
        .as_deref()
        .and_then(|current| levels.iter().position(|level| *level == current))
        .unwrap_or(0);
    let level = levels[at.saturating_add_signed(delta).min(levels.len() - 1)];
    let name = format!("{} ({})", base_name(entry), level_label(level));
    entry.name = name;
    entry.effort = Some(level.to_string());
    true
}

fn is_older_row(entry: &PickerEntry) -> bool {
    entry.old && !entry.is_current
}

/// Keep only the rows of the tab in view. Called when no search text is
/// typed; a search looks through both tabs.
pub(crate) fn apply_tab(picker: &mut InlineInteractiveState) {
    if !is_model_list(picker) {
        return;
    }
    let older = older_tab();
    let keep: Vec<usize> = picker
        .filtered
        .iter()
        .copied()
        .filter(|&index| {
            picker
                .entries
                .get(index)
                .is_some_and(|entry| is_older_row(entry) == older)
        })
        .collect();
    if keep.is_empty() {
        // nothing on this tab: fall back rather than show an empty list
        if older {
            set_older_tab(false);
            apply_tab(picker);
        }
        return;
    }
    picker.filtered = keep;
    picker.selected = picker.selected.min(picker.filtered.len() - 1);
}

/// Tab on the model list: switch between the current and the older models.
/// False when there is nothing to switch to, so Tab keeps its usual job.
pub(crate) fn toggle_tab(picker: &mut InlineInteractiveState) -> bool {
    if !picker.filter.is_empty() || !is_model_list(picker) {
        return false;
    }
    if !picker.entries.iter().any(is_older_row) {
        return false;
    }
    set_older_tab(!older_tab());
    picker.filtered = (0..picker.entries.len()).collect();
    picker.selected = 0;
    apply_tab(picker);
    true
}

/// What the line under the list header shows: the two tabs and the levels of
/// the selected model.
pub(crate) struct Bar {
    pub older: bool,
    pub older_count: usize,
    pub levels: Vec<&'static str>,
    pub level: Option<usize>,
}

pub(crate) fn bar(picker: &InlineInteractiveState) -> Option<Bar> {
    if !is_model_list(picker) {
        return None;
    }
    let older_count = picker
        .entries
        .iter()
        .filter(|entry| is_older_row(entry))
        .count();
    let (levels, level) = match picker.selected_entry() {
        Some(entry) => {
            let levels = ladder(entry);
            let at = entry
                .effort
                .as_deref()
                .and_then(|current| levels.iter().position(|level| *level == current));
            (levels, at)
        }
        None => (Vec::new(), None),
    };
    if older_count == 0 && levels.is_empty() {
        return None;
    }
    Some(Bar {
        older: older_tab(),
        older_count,
        levels,
        level,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn family_is_the_name_without_its_version() {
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
    fn a_row_starts_on_the_first_wish_it_can_do() {
        let levels = ["low", "medium", "high", "xhigh"];
        assert_eq!(pick_level(&levels, &[None, Some("xhigh")]), Some("xhigh"));
        assert_eq!(pick_level(&levels, &[Some("max"), None]), Some("high"));
        assert_eq!(pick_level(&["low", "medium"], &[]), Some("medium"));
        assert_eq!(pick_level(&[], &[Some("high")]), None);
    }
}
