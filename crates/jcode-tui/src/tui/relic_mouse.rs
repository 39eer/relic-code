//! relic: keep the wheel scrolling the chat on Windows.
//!
//! A Windows terminal that is not reporting the mouse turns each wheel step
//! in a full-screen program into an Up or Down key ("alternate scroll"). Here
//! those keys walk through old prompts, so the wheel looks like it is paging
//! through what you typed instead of scrolling the chat. Two things stop that:
//! the terminal is told not to translate the wheel at all (mode 1007 off, so
//! only real arrow keys reach the prompt history), and mouse reporting is
//! switched on again from time to time, because a terminal can drop it while
//! the screen stays up, and focus reports, which normally re-arm it, are not
//! always available.

/// Mouse reporting on, wheel-as-arrow-keys off.
#[cfg(any(windows, test))]
pub(crate) const MODES_ON: &[u8] =
    b"\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1015h\x1b[?1006h\x1b[?1007l";

/// How often the modes are sent again while keys arrive.
#[cfg(any(windows, test))]
const EVERY_MS: u64 = 3_000;

/// True when it is time to send the modes again. `next_ms` holds the earliest
/// time of the next send and is moved on when this answers yes.
#[cfg(any(windows, test))]
fn due(now_ms: u64, next_ms: &std::sync::atomic::AtomicU64) -> bool {
    use std::sync::atomic::Ordering;

    if now_ms < next_ms.load(Ordering::Relaxed) {
        return false;
    }
    next_ms.store(now_ms.saturating_add(EVERY_MS), Ordering::Relaxed);
    true
}

/// Called for every key, paste and mouse event.
#[cfg(windows)]
pub(crate) fn keep_modes() {
    use std::io::Write;
    use std::sync::OnceLock;
    use std::sync::atomic::AtomicU64;
    use std::time::Instant;

    static START: OnceLock<Instant> = OnceLock::new();
    static NEXT_MS: AtomicU64 = AtomicU64::new(EVERY_MS);

    let elapsed = START.get_or_init(Instant::now).elapsed().as_millis();
    let now_ms = u64::try_from(elapsed).unwrap_or(u64::MAX);
    if !due(now_ms, &NEXT_MS) || !crate::perf::tui_policy().enable_mouse_capture {
        return;
    }
    // The console's own mouse switch first (another program on the same
    // console can clear it), then the terminal's modes.
    let _ = crossterm::execute!(std::io::stdout(), crossterm::event::EnableMouseCapture);
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(MODES_ON);
    let _ = stdout.flush();
}

/// Other systems re-arm their modes from focus reports and need nothing here.
#[cfg(not(windows))]
pub(crate) fn keep_modes() {}

#[cfg(test)]
mod tests {
    use super::{EVERY_MS, MODES_ON, due};
    use std::sync::atomic::AtomicU64;

    #[test]
    fn relic_mouse_modes_stop_the_wheel_becoming_arrow_keys() {
        let modes = String::from_utf8_lossy(MODES_ON);
        for on in ["?1000h", "?1002h", "?1003h", "?1006h"] {
            assert!(modes.contains(on), "mouse reporting mode {on} is missing");
        }
        assert!(
            modes.ends_with("\x1b[?1007l"),
            "the wheel must not be turned into arrow keys"
        );
    }

    #[test]
    fn relic_mouse_modes_are_sent_again_only_now_and_then() {
        let next = AtomicU64::new(EVERY_MS);
        assert!(!due(0, &next));
        assert!(!due(EVERY_MS - 1, &next));
        assert!(due(EVERY_MS, &next));
        assert!(!due(EVERY_MS + 1, &next));
        assert!(due(EVERY_MS * 2, &next));
    }
}
