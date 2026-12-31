//! Tells a copy somebody made from a program that only touched the clipboard.
//!
//! Some programs put what is on the clipboard there again (clipboard
//! managers, other remote-access apps). Windows reports that exactly like a
//! new copy, so files that were sent long ago would be sent once more. A
//! person who copies has just pressed a key or a mouse button.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::Input;

/// A copy shows up on the clipboard within this time (a busy computer
/// included).
const SOON: Duration = Duration::from_secs(4);
/// Windows counts the viewer's input too, a little later than it came.
const SAME: Duration = Duration::from_millis(500);

#[derive(Default)]
struct Last {
    /// The viewer pressed a key or a button (or let it go).
    pressed: Option<Instant>,
    /// The viewer did anything, moving the mouse included.
    any: Option<Instant>,
}

/// When the viewer last did something.
#[derive(Clone, Default)]
pub(crate) struct Hands(Arc<Mutex<Last>>);

impl Hands {
    pub(crate) fn note(&self, input: Input) {
        let now = Instant::now();
        if let Ok(mut last) = self.0.lock() {
            last.any = Some(now);
            if matches!(
                input,
                Input::Key { .. } | Input::Unicode { .. } | Input::Button { .. }
            ) {
                last.pressed = Some(now);
            }
        }
    }

    /// Whether somebody may have copied something just now, the viewer or a
    /// person at this computer. `idle`: how long this computer has had no
    /// input at all, as Windows says (`None`: not known, then yes).
    pub(crate) fn may_have_copied(&self, idle: Option<Duration>) -> bool {
        let ago = |t: Option<Instant>| t.map(|t| t.elapsed());
        let (pressed, any) = self
            .0
            .lock()
            .map(|l| (ago(l.pressed), ago(l.any)))
            .unwrap_or_default();
        may_have_copied(pressed, any, idle)
    }
}

/// A viewer that is back within this time was only cut off.
const BREAK: Duration = Duration::from_secs(60);

/// When a viewer's connection ended, and what the clipboard was then.
pub(crate) struct Left {
    pub at: Instant,
    pub viewer: String,
    /// Windows' number for the clipboard's contents.
    pub clipboard: u32,
}

impl Left {
    /// Whether what is on the clipboard now was put there during a short break
    /// of this viewer's connection. Else it was copied before the viewer
    /// connected, for something else, and isn't sent by itself.
    pub(crate) fn copied_since(&self, viewer: &str, clipboard: u32) -> bool {
        self.at.elapsed() <= BREAK && self.viewer == viewer && self.clipboard != clipboard
    }
}

fn may_have_copied(
    pressed: Option<Duration>,
    viewer: Option<Duration>,
    idle: Option<Duration>,
) -> bool {
    if pressed.is_some_and(|p| p <= SOON) {
        return true;
    }
    let Some(idle) = idle else { return true };
    // Input here that didn't come from the viewer: somebody at the computer.
    idle <= SOON && viewer.is_none_or(|v| v > idle + SAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(n: u64) -> Option<Duration> {
        Some(Duration::from_millis(n))
    }

    #[test]
    fn a_program_that_touches_the_clipboard_is_no_copy() {
        // Nobody did anything for a while.
        assert!(!may_have_copied(None, None, ms(60_000)));
        assert!(!may_have_copied(ms(9_000), ms(9_000), ms(9_000)));
        // The viewer only moves the mouse.
        assert!(!may_have_copied(ms(30_000), ms(100), ms(90)));
        assert!(!may_have_copied(None, ms(100), ms(400)));
    }

    #[test]
    fn a_copy_by_hand_is_one() {
        // By the viewer.
        assert!(may_have_copied(ms(600), ms(100), ms(90)));
        // By somebody at the computer, also while a viewer is connected.
        assert!(may_have_copied(None, None, ms(600)));
        assert!(may_have_copied(ms(30_000), ms(20_000), ms(600)));
        // Not known: as before.
        assert!(may_have_copied(None, None, None));
    }

    #[test]
    fn only_a_short_break_counts_as_still_connected() {
        let left = |secs| Left {
            at: Instant::now()
                .checked_sub(Duration::from_secs(secs))
                .unwrap_or_else(Instant::now),
            viewer: "100.64.0.1".into(),
            clipboard: 7,
        };
        assert!(left(5).copied_since("100.64.0.1", 8));
        assert!(!left(5).copied_since("100.64.0.1", 7), "nothing new");
        assert!(!left(5).copied_since("100.64.0.2", 8), "another device");
        assert!(!left(61).copied_since("100.64.0.1", 8), "too long ago");
    }

    #[test]
    fn moving_the_mouse_is_not_pressing() {
        let hands = Hands::default();
        hands.note(Input::MoveTo { x: 1, y: 1 });
        assert!(!hands.may_have_copied(ms(10)));
        hands.note(Input::Key {
            scancode: 0x2E,
            extended: false,
            down: true,
        });
        assert!(hands.may_have_copied(ms(10)));
    }
}
