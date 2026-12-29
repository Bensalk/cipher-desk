//! The device in control comes first.
//!
//! While another device watches, every picture is made and sent twice. When
//! that is too much for the line or for this computer, the one in control gets
//! too few pictures. Then the watcher gets fewer for a while (never softer
//! ones), and its usual number again when things have been calm. If that is
//! too much once more, it waits longer the next time.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Time between two pictures for a watcher that gives way (10 a second).
pub(crate) const SPARING: Duration = Duration::from_millis(100);
/// For how long it does that at first, and at most.
const FIRST: Duration = Duration::from_secs(3);
const LONGEST: Duration = Duration::from_secs(60);
/// Trouble this soon after the watcher got its usual number again: that was
/// probably the reason.
const RELAPSE: Duration = Duration::from_secs(15);

/// How often the pictures of the one in control are judged.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// Fewer pictures than this in one look: nothing much moves.
const FEWEST: u32 = 8;
/// Work per picture (ms) that leaves no room for 30 a second.
const WORK_MS: f32 = 30.0;
/// Pictures that waited this long on their way (ms), beyond the line's own
/// time.
const WAITING_MS: f32 = 80.0;
/// Pictures skipped in one look because the viewer was behind.
const SKIPPED: u32 = 4;

#[derive(Debug, Default)]
struct State {
    until: Option<Instant>,
    hold: Duration,
    ended: Option<Instant>,
}

/// Shared by the pictures for the one in control and those for a watcher.
#[derive(Clone, Default)]
pub(crate) struct GiveWay(Arc<Mutex<State>>);

impl GiveWay {
    /// The one in control gets too few pictures.
    fn trouble(&self, now: Instant) {
        let Ok(mut s) = self.0.lock() else { return };
        if s.until.is_none() {
            let soon = s.ended.is_some_and(|t| now.duration_since(t) < RELAPSE);
            s.hold = if soon {
                (s.hold * 2).clamp(FIRST, LONGEST)
            } else {
                FIRST
            };
        }
        s.until = Some(now + s.hold);
    }

    /// Whether a watcher gives way now.
    pub(crate) fn now(&self, now: Instant) -> bool {
        let Ok(mut s) = self.0.lock() else {
            return false;
        };
        match s.until {
            Some(t) if now < t => true,
            Some(t) => {
                s.until = None;
                s.ended = Some(t);
                false
            }
            None => false,
        }
    }
}

/// Judges the pictures of the one in control.
pub(crate) struct Judge {
    tell: GiveWay,
    since: Instant,
    pictures: u32,
    work: Duration,
    skipped: u32,
    waiting_ms: f32,
}

impl Judge {
    pub(crate) fn new(tell: GiveWay, now: Instant) -> Self {
        Self {
            tell,
            since: now,
            pictures: 0,
            work: Duration::ZERO,
            skipped: 0,
            waiting_ms: 0.0,
        }
    }

    pub(crate) fn picture(&mut self, work: Duration) {
        self.pictures += 1;
        self.work += work;
    }

    pub(crate) fn skipped(&mut self) {
        self.skipped += 1;
    }

    pub(crate) fn waited(&mut self, ms: f32) {
        self.waiting_ms = self.waiting_ms.max(ms);
    }

    pub(crate) fn look(&mut self, now: Instant) {
        if now.saturating_duration_since(self.since) < LOOK_EVERY {
            return;
        }
        let tried = self.pictures + self.skipped;
        let work_ms = self.work.as_secs_f32() * 1000.0 / self.pictures.max(1) as f32;
        let behind = self.skipped >= SKIPPED || self.waiting_ms > WAITING_MS || work_ms > WORK_MS;
        if tried >= FEWEST && behind {
            self.tell.trouble(now);
        }
        *self = Self::new(self.tell.clone(), now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seconds (of 120) in which a watcher gave way, when the one in control
    /// has work of `alone` ms per picture, and `both` beside a full watcher.
    fn gave_way(alone: u64, both: u64) -> Vec<u64> {
        let start = Instant::now();
        let way = GiveWay::default();
        let mut judge = Judge::new(way.clone(), start);
        let mut out = Vec::new();
        for ms in (0..120_000).step_by(40) {
            let now = start + Duration::from_millis(ms);
            let spares = way.now(now);
            judge.picture(Duration::from_millis(if spares { alone } else { both }));
            judge.look(now);
            if spares && ms % 1000 == 0 {
                out.push(ms / 1000);
            }
        }
        out
    }

    #[test]
    fn a_strong_computer_shows_both_everything() {
        assert!(gave_way(12, 14).is_empty());
    }

    #[test]
    fn a_weak_one_spares_the_watcher_more_and_more() {
        let seconds = gave_way(25, 37);
        assert!(seconds.len() > 85, "{seconds:?}");
        assert!(seconds.len() < 118, "it is tried again: {seconds:?}");
    }

    #[test]
    fn trouble_that_lasts_keeps_it_that_way() {
        assert!(gave_way(37, 37).len() >= 118);
    }

    #[test]
    fn a_line_that_is_behind_counts_and_a_still_screen_does_not() {
        let start = Instant::now();
        let later = start + LOOK_EVERY;
        for (pictures, skipped, waited, expected) in [
            (20, 0, 10.0, false),
            (20, 5, 10.0, true),
            (20, 0, 200.0, true),
            (2, 0, 200.0, false),
        ] {
            let way = GiveWay::default();
            let mut judge = Judge::new(way.clone(), start);
            for _ in 0..pictures {
                judge.picture(Duration::from_millis(5));
            }
            for _ in 0..skipped {
                judge.skipped();
            }
            judge.waited(waited);
            judge.look(later);
            assert_eq!(way.now(later), expected, "{pictures} {skipped} {waited}");
            assert!(!way.now(later + FIRST));
        }
    }
}
