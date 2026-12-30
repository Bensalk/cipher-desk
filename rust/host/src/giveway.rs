//! The device in control comes first.
//!
//! While another device watches, every picture is made and sent twice. When
//! that is too much for the line or for this computer, the one in control
//! clearly gets too few pictures. Then the watcher gets fewer for a while
//! (never softer ones), and its usual number again when things have been calm.
//! If the one in control gains nothing from that (its own line is bad, for
//! example), the watcher has its usual number back soon, and is left alone for
//! a while.

use std::sync::atomic::{AtomicU32, Ordering};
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
/// After it brought nothing: how long until it is tried again (doubling).
const USELESS: Duration = Duration::from_secs(60);
const USELESS_MOST: Duration = Duration::from_secs(10 * 60);

/// How often the pictures of the one in control are judged.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// Fewer pictures than this in one look: nothing much moves.
const FEWEST: u32 = 8;
/// Work per picture (ms) that leaves no room for 30 a second.
const WORK_MS: f32 = 30.0;
/// Share of its pictures that must be lost.
const LOST: f32 = 0.2;
/// So many bad looks in a row are trouble: a short hiccup isn't.
const BAD_LOOKS: u32 = 2;
/// After so many looks it is clear whether giving way helps,
const HELPS_LOOKS: u32 = 4;
/// which means this many times as many pictures (or no trouble any more).
const HELPS: f32 = 1.15;

#[derive(Debug, Default)]
struct State {
    until: Option<Instant>,
    hold: Duration,
    ended: Option<Instant>,
    /// Bad looks in a row, and the pictures the one in control got in them.
    bad: (u32, f32),
    /// What it got before the watcher gave way, and since: looks, bad ones,
    /// pictures.
    before: f32,
    since: (u32, u32, f32),
    /// When a watcher last wanted to know: is there one?
    watched: Option<Instant>,
    useless: Duration,
    not_before: Option<Instant>,
}

/// Shared by the pictures for the one in control and those for a watcher.
#[derive(Clone, Default)]
pub(crate) struct GiveWay(Arc<Mutex<State>>, Arc<AtomicU32>);

/// Somebody is in control as long as this lives.
pub(crate) struct InControl(Arc<AtomicU32>);

impl Drop for InControl {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl GiveWay {
    pub(crate) fn in_control(&self) -> InControl {
        self.1.fetch_add(1, Ordering::SeqCst);
        InControl(Arc::clone(&self.1))
    }

    pub(crate) fn somebody_is_in_control(&self) -> bool {
        self.1.load(Ordering::SeqCst) > 0
    }

    /// The one in control got `pictures` a second, and was that `trouble`?
    fn judged(&self, now: Instant, pictures: f32, trouble: bool) {
        let Ok(mut s) = self.0.lock() else { return };
        if (s.watched).is_none_or(|t| now.saturating_duration_since(t) > LOOK_EVERY * 2) {
            // Nobody watches.
            s.until = None;
            s.bad = (0, 0.0);
            return;
        }
        if s.until.is_none_or(|t| now >= t) {
            s.bad = if trouble {
                (s.bad.0 + 1, s.bad.1 + pictures)
            } else {
                (0, 0.0)
            };
            if s.bad.0 < BAD_LOOKS || s.not_before.is_some_and(|t| now < t) {
                return;
            }
            let soon = (s.ended.or(s.until)).is_some_and(|t| now.duration_since(t) < RELAPSE);
            s.hold = if soon {
                (s.hold * 2).clamp(FIRST, LONGEST)
            } else {
                FIRST
            };
            s.before = s.bad.1 / s.bad.0 as f32;
            s.bad = (0, 0.0);
            s.since = (0, 0, 0.0);
            s.until = Some(now + s.hold);
            return;
        }
        let (looks, bad, sum) = s.since;
        let (looks, bad, sum) = (looks + 1, bad + u32::from(trouble), sum + pictures);
        s.since = (looks, bad, sum);
        if looks < HELPS_LOOKS {
            if trouble {
                s.until = Some(now + s.hold);
            }
            return;
        }
        s.since = (0, 0, 0.0);
        if bad * 2 > looks && sum / (looks as f32) < s.before * HELPS {
            s.useless = (s.useless * 2).clamp(USELESS, USELESS_MOST);
            s.not_before = Some(now + s.useless);
            s.until = None;
            s.ended = None;
            tracing::info!("video: fewer pictures for the one that watches bring nothing");
        } else if trouble {
            s.until = Some(now + s.hold);
        }
    }

    /// Whether a watcher gives way now.
    pub(crate) fn now(&self, now: Instant) -> bool {
        let Ok(mut s) = self.0.lock() else {
            return false;
        };
        s.watched = Some(now);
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
}

impl Judge {
    pub(crate) fn new(tell: GiveWay, now: Instant) -> Self {
        Self {
            tell,
            since: now,
            pictures: 0,
            work: Duration::ZERO,
            skipped: 0,
        }
    }

    pub(crate) fn picture(&mut self, work: Duration) {
        self.pictures += 1;
        self.work += work;
    }

    pub(crate) fn skipped(&mut self) {
        self.skipped += 1;
    }

    pub(crate) fn look(&mut self, now: Instant) {
        let passed = now.saturating_duration_since(self.since);
        if passed < LOOK_EVERY {
            return;
        }
        let tried = self.pictures + self.skipped;
        let work_ms = self.work.as_secs_f32() * 1000.0 / self.pictures.max(1) as f32;
        if tried >= FEWEST {
            let lost = self.skipped as f32 / tried as f32;
            let pictures = self.pictures as f32 / passed.as_secs_f32();
            self.tell
                .judged(now, pictures, lost >= LOST || work_ms > WORK_MS);
        }
        *self = Self::new(self.tell.clone(), now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seconds (of 120) in which a watcher gave way. `both`, `spared`: work
    /// per picture (ms) of the one in control and how many of 30 pictures it
    /// loses, beside a full watcher and beside one that gives way.
    fn gave_way(both: (u64, u32), spared: (u64, u32)) -> Vec<u64> {
        let start = Instant::now();
        let way = GiveWay::default();
        let mut judge = Judge::new(way.clone(), start);
        let mut out = Vec::new();
        for n in 0..120 * 30_u32 {
            let now = start + Duration::from_millis(33) * n;
            let spares = way.now(now);
            let (work, loses) = if spares { spared } else { both };
            if n % 30 < loses {
                judge.skipped();
            } else if work <= 33 || n % 3 > 0 {
                judge.picture(Duration::from_millis(work));
            }
            judge.look(now);
            if spares && n % 30 == 0 {
                out.push(u64::from(n / 30));
            }
        }
        out
    }

    #[test]
    fn a_strong_computer_and_a_usual_line_show_both_everything() {
        assert!(gave_way((14, 0), (12, 0)).is_empty());
        // 29 December: one to three pictures lost a second, on Wi-Fi.
        for lost in 1..=4 {
            assert!(gave_way((6, lost), (6, lost)).is_empty(), "{lost}");
        }
    }

    #[test]
    fn a_weak_one_spares_the_watcher_more_and_more() {
        let seconds = gave_way((37, 0), (25, 0));
        assert!(seconds.len() > 75, "{seconds:?}");
        assert!(seconds.len() < 117, "it is tried again: {seconds:?}");
    }

    #[test]
    fn a_line_shared_by_both_is_left_to_the_one_in_control() {
        let seconds = gave_way((6, 12), (6, 2));
        assert!(seconds.len() > 75, "{seconds:?}");
    }

    #[test]
    fn what_brings_nothing_ends_soon_and_is_seldom_tried_again() {
        // 29 December: the line of the one in control was bad by itself.
        for both in [(6, 15), (45, 0)] {
            let seconds = gave_way(both, both);
            assert!((4..=12).contains(&seconds.len()), "{both:?}: {seconds:?}");
        }
    }

    #[test]
    fn a_short_hiccup_and_a_still_screen_are_no_trouble() {
        let start = Instant::now();
        let way = GiveWay::default();
        let mut judge = Judge::new(way.clone(), start);
        for (second, (pictures, skipped)) in
            [(20, 0), (10, 15), (30, 0), (2, 5), (2, 5), (2, 5), (30, 1)]
                .into_iter()
                .enumerate()
        {
            (0..pictures).for_each(|_| judge.picture(Duration::from_millis(5)));
            (0..skipped).for_each(|_| judge.skipped());
            let now = start + LOOK_EVERY * (second as u32 + 1);
            assert!(!way.now(now));
            judge.look(now);
            assert!(!way.now(now), "{second}");
        }
    }

    #[test]
    fn without_a_watcher_there_is_nothing_to_judge() {
        let start = Instant::now();
        let way = GiveWay::default();
        for second in 1..20 {
            way.judged(start + LOOK_EVERY * second, 10.0, true);
        }
        assert!(!way.now(start + LOOK_EVERY * 20));
    }

    #[test]
    fn it_is_known_whether_somebody_is_in_control() {
        let way = GiveWay::default();
        assert!(!way.somebody_is_in_control());
        let first = way.in_control();
        // (Another screen size: the next one starts before this one ends.)
        let second = way.clone().in_control();
        drop(first);
        assert!(way.somebody_is_in_control());
        drop(second);
        assert!(!way.somebody_is_in_control());
    }
}
