//! How many pictures a second go out as video: 30, or 60 when the screen
//! really shows that many and everything on the way keeps up (this computer,
//! the line and the viewer). Nobody has to choose: 60 is tried when the signs
//! are good, and left again, with the picture as sharp as before, as soon as
//! something can't keep up.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Shortest time between pictures at the usual 30 a second.
pub(crate) const USUAL: Duration = Duration::from_millis(33);
/// ... and at 60 a second (a little less than a 60 Hz screen's own time, or
/// a picture would be missed now and then).
const FAST: Duration = Duration::from_millis(16);

/// How often [`Beat`] looks at how things go.
const LOOK_EVERY: Duration = Duration::from_millis(500);
/// 60 is tried after this many good looks in a row.
const GOOD_LOOKS: u32 = 4;
/// ... and left after this many bad ones (good ones count against them).
const BAD_LOOKS: u32 = 2;
/// ... or this many once 60 has worked for [`PROVEN`]: a short hiccup of the
/// line is no reason to leave it.
const BAD_LOOKS_PROVEN: u32 = 4;
/// New pictures a second on the screen that make 60 worthwhile, and below
/// which it no longer is.
const SCREEN_FAST: f64 = 45.0;
const SCREEN_USUAL: f64 = 40.0;
/// Looks in a row at a slower screen before going back to 30.
const SLOWER_LOOKS: u32 = 6;
/// Pictures a second that must go out before more are tried.
const FULL_USUAL: f64 = 25.0;
/// Longest work per picture (ms) with which trying makes sense. A bit more
/// than 60 a second allow: graphics chips get faster with more to do.
const WORK_TO_TRY_MS: f64 = 20.0;
/// Longest wait on the way (ms), at 30 a second, with which trying makes
/// sense: a viewer that needs longer for each picture can't show 60. An old
/// laptop had 20 to 70 here, and every try cost it a short freeze.
const WAITING_TO_TRY_MS: f32 = 16.0;
/// ... but waits at 30 say little about 60: graphics chips save power while
/// they have little to do. A tablet waited 18 to 23 ms at 30 and 12 at 60.
/// So a viewer that did 60 before in this connection may wait this long,
const WAITING_PROVEN_MS: f32 = 45.0;
/// and one whose usual wait (over about [`USUAL_LOOKS`] looks) stays below
/// this gets a try as well. (The old laptop's never came below 30.)
const WAITING_USUAL_MS: f32 = 23.0;
const USUAL_LOOKS: u32 = 20;
/// Even longer waits (on busy Wi-Fi, for example) don't mean that 60 can't
/// work: a tablet had 35 ms at 60 and showed nearly all. So one try is worth
/// it up to this usual wait, known over this many looks. If it fails, the next
/// one comes only after [`HOLD_VIEWER`], also when the device connects again.
const WAITING_BOLD_MS: f32 = 45.0;
const BOLD_LOOKS: u32 = 10;
/// Pictures skipped in a look that don't speak against such a try.
const SKIPPED_TO_TRY: u32 = 1;
/// This much of the time resting between two pictures means that the host is not the one that is too slow. Fewer pictures
/// go out then because less of the screen moves: small changes are sent in
/// another way, and are no pictures here.
const IDLE: f64 = 0.25;
/// The same at 30, before 60 is tried: it must leave room for twice the work.
const IDLE_TO_TRY: f64 = 0.5;
/// Share of the screen's pictures that must go out at 60.
const KEEPS_UP: f64 = 0.8;
/// Pictures skipped in one look (of about 30), and waiting on the way, that
/// show the viewer or the line is behind.
const SKIPPED: u32 = 4;
const WAITING_MS: f32 = 70.0;
/// After 60 did not work: how long until it is tried again (doubling).
const HOLD: Duration = Duration::from_secs(30);
/// ... when the viewer or the line could not: that seldom changes.
const HOLD_VIEWER: Duration = Duration::from_secs(10 * 60);
/// ... but the first time it may only have been a bad moment (a video that
/// was just starting, for example).
const HOLD_FIRST: Duration = Duration::from_secs(60);
/// Once 60 has worked for this long, viewer and line can do it.
/// (On an old laptop 60 never lasted longer than 3 seconds.)
const PROVEN: Duration = Duration::from_secs(10);
/// Then a failure was only a harder moment: 60 is tried again after this long
/// (doubling while it fails at once, and starting over when it works), and
/// after this long at the latest.
const HOLD_PROVEN: Duration = Duration::from_secs(10);
const HOLD_PROVEN_MOST: Duration = Duration::from_secs(3 * 60);
const HOLD_MOST: Duration = Duration::from_secs(60 * 60);
/// How often the log says why 60 is not used: the same reason, and another.
const TELL_AGAIN: Duration = Duration::from_secs(60);
const TELL_OTHER: Duration = Duration::from_secs(10);
/// For how long it is remembered that a device could show 60.
const REMEMBERED: Duration = Duration::from_secs(60 * 60);

/// What is known about a device from earlier connections.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Past {
    /// 60 worked, and when.
    proven: Option<Instant>,
    /// 60 did not work: not before this, and the rest after the next failure.
    refused: Option<(Instant, Duration)>,
}

/// [`Past`] for every device (by address) while sharing goes on.
#[derive(Clone, Default)]
pub(crate) struct Speeds(Arc<Mutex<HashMap<String, Past>>>);

impl Speeds {
    pub(crate) fn of(&self, device: &str) -> Past {
        (self.0.lock()).map_or_else(
            |_| Past::default(),
            |m| m.get(device).copied().unwrap_or_default(),
        )
    }

    pub(crate) fn note(&self, device: &str, past: Past) {
        if let Ok(mut m) = self.0.lock() {
            // (Addresses that came by over a long time.)
            if m.len() >= 100 && !m.contains_key(device) {
                m.clear();
            }
            m.insert(device.to_owned(), past);
        }
    }
}

/// Why the pace changed, for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    /// 60 a second from now on.
    Up,
    /// Back to 30: the screen shows fewer pictures.
    ScreenSlower,
    /// Back to 30: this computer makes fewer pictures than that.
    HostBehind,
    /// Back to 30: the viewer or the line is behind.
    ViewerBehind,
}

impl Change {
    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::Up => "up to 60 pictures a second",
            Self::ScreenSlower => "back to 30 pictures a second, the screen shows fewer",
            Self::HostBehind => "back to 30 pictures a second, this computer can't make 60",
            Self::ViewerBehind => {
                "back to 30 pictures a second, the viewer or the line can't take 60"
            }
        }
    }
}

#[derive(Debug)]
pub(crate) struct Beat {
    fast: bool,
    /// When this pace began.
    since: Instant,
    last_look: Instant,
    /// The screen's own picture count at the last look.
    screen: u32,
    /// Since the last look: pictures dealt with, the work on them, pictures
    /// skipped because the viewer was behind, and waiting on the way.
    pictures: u32,
    work: Duration,
    idle: Duration,
    skipped: u32,
    waiting_ms: Option<f32>,
    /// The last wait known.
    last_waiting_ms: Option<f32>,
    /// The usual wait at 30, and over how many looks it is known.
    usual_waiting: (f32, u32),
    /// 60 worked for [`PROVEN`] in this connection.
    proven: bool,
    /// 60 failed because of the viewer or the line before.
    failed: bool,
    /// This try was made although pictures wait long.
    bold: bool,
    past: Past,
    good: u32,
    bad: u32,
    slower: u32,
    hold: Duration,
    not_before: Option<Instant>,
    /// Why 60 is not used although the screen shows that many: what was in
    /// the way at how many looks in a row, and what the log said last.
    obstacle: Option<(Obstacle, u32)>,
    told: Option<(Obstacle, Instant)>,
}

/// What keeps the pace at 30 while the screen shows 60.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Obstacle {
    /// Too much work per picture (ms), or too few pictures made.
    Host(u32),
    /// Pictures had to be skipped: the viewer or the line was behind.
    Behind,
    /// Pictures wait too long on their way (ms).
    Waiting(u32),
    /// No confirmations from the viewer yet.
    Unknown,
    /// 60 did not work a while ago.
    Tried,
}

impl Obstacle {
    /// The same kind of reason (whatever the number).
    fn is_like(self, other: Self) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }

    fn text(self) -> String {
        match self {
            Self::Host(ms) => format!("this computer is too busy ({ms} ms work per picture, or too few pictures made)"),
            Self::Behind => "the viewer or the line was behind and pictures were skipped".to_owned(),
            Self::Waiting(ms) => format!("pictures wait {ms} ms on their way to the viewer (up to {WAITING_BOLD_MS:.0} ms it is tried)"),
            Self::Unknown => "the viewer has not said yet how fast it is".to_owned(),
            Self::Tried => "it did not work a while ago; tried again later".to_owned(),
        }
    }
}

impl Beat {
    /// `past`: what is known about this device already (the picture also
    /// starts anew when the screen gets another size).
    pub(crate) fn new(now: Instant, screen: u32, past: Past) -> Self {
        let proven = (past.proven).is_some_and(|t| now.saturating_duration_since(t) < REMEMBERED);
        let refused = past.refused.filter(|_| !proven);
        Self {
            fast: false,
            since: now,
            last_look: now,
            screen,
            pictures: 0,
            work: Duration::ZERO,
            idle: Duration::ZERO,
            skipped: 0,
            waiting_ms: None,
            last_waiting_ms: None,
            usual_waiting: (0.0, 0),
            proven,
            failed: refused.is_some(),
            bold: false,
            past,
            good: 0,
            bad: 0,
            slower: 0,
            hold: refused.map_or(if proven { HOLD_PROVEN } else { HOLD }, |r| r.1),
            not_before: refused.map(|r| r.0),
            obstacle: None,
            told: None,
        }
    }

    pub(crate) const fn fast(&self) -> bool {
        self.fast
    }

    /// What is known about this device now.
    pub(crate) const fn past(&self) -> Past {
        self.past
    }

    /// 30 at most for now (somebody else comes first).
    pub(crate) fn rest(&mut self, now: Instant) {
        if self.fast {
            self.set(false, now);
        }
    }

    /// Shortest time between two pictures now.
    pub(crate) const fn interval(&self) -> Duration {
        if self.fast {
            FAST
        } else {
            USUAL
        }
    }

    /// A picture was dealt with, which took `work` (without waiting for the
    /// viewer).
    pub(crate) fn note_picture(&mut self, work: Duration) {
        self.pictures += 1;
        self.work += work;
    }

    /// The host was done early and rested this long before the next picture.
    pub(crate) fn note_idle(&mut self, idle: Duration) {
        self.idle += idle;
    }

    /// A picture was skipped: the viewer was behind.
    pub(crate) fn note_skipped(&mut self) {
        self.skipped += 1;
    }

    /// How long pictures wait on their way, beyond the line's own time.
    pub(crate) fn note_waiting(&mut self, ms: f32) {
        self.waiting_ms = Some(ms);
        self.last_waiting_ms = Some(ms);
    }

    /// Looks at how things go, every [`LOOK_EVERY`]. `screen`: the running
    /// count of new pictures the screen has shown.
    pub(crate) fn look(&mut self, now: Instant, screen: u32) -> Option<Change> {
        let secs = now.saturating_duration_since(self.last_look).as_secs_f64();
        if secs < LOOK_EVERY.as_secs_f64() {
            return None;
        }
        self.last_look = now;
        let shown = f64::from(screen.wrapping_sub(self.screen)) / secs;
        self.screen = screen;
        let pictures = std::mem::take(&mut self.pictures);
        let sent = f64::from(pictures) / secs;
        let work_ms =
            std::mem::take(&mut self.work).as_secs_f64() * 1000.0 / f64::from(pictures.max(1));
        let idle = std::mem::take(&mut self.idle).as_secs_f64() / secs;
        let skipped = std::mem::take(&mut self.skipped);
        let waited = self.waiting_ms.take();
        let waiting = waited.is_some_and(|ms| ms > WAITING_MS);

        if !self.fast {
            if let Some(ms) = waited {
                let (usual, looks) = self.usual_waiting;
                let looks = (looks + 1).min(USUAL_LOOKS);
                self.usual_waiting = (usual + (ms - usual) / looks as f32, looks);
            }
            let good = shown >= SCREEN_FAST && {
                let obstacle = self.in_the_way(now, sent, work_ms, idle, skipped);
                self.obstacle = obstacle.map(|o| match self.obstacle {
                    Some((before, looks)) if before.is_like(o) => (o, looks + 1),
                    _ => (o, 1),
                });
                obstacle.is_none()
            };
            if shown < SCREEN_FAST {
                self.obstacle = None;
            }
            self.good = if good { self.good + 1 } else { 0 };
            if self.good < GOOD_LOOKS {
                return None;
            }
            self.bold = !self.proven && self.usual_waiting.0 > WAITING_USUAL_MS;
            self.set(true, now);
            return Some(Change::Up);
        }

        // The first look at a new pace still holds some of the old one.
        if now.saturating_duration_since(self.since) < LOOK_EVERY * 2 {
            return None;
        }
        let lasted = now.saturating_duration_since(self.since);
        if lasted >= PROVEN {
            self.worked(now);
        }
        self.slower = if shown < SCREEN_USUAL {
            self.slower + 1
        } else {
            0
        };
        if self.slower >= SLOWER_LOOKS {
            self.set(false, now);
            return Some(Change::ScreenSlower);
        }
        let viewer_behind = skipped >= SKIPPED || waiting;
        let host_behind = shown >= SCREEN_USUAL && sent < shown.min(60.0) * KEEPS_UP && idle < IDLE;
        if !viewer_behind && !host_behind {
            self.bad = self.bad.saturating_sub(1);
            return None;
        }
        self.bad += 1;
        let patience = if lasted >= PROVEN {
            BAD_LOOKS_PROVEN
        } else {
            BAD_LOOKS
        };
        if self.bad < patience {
            return None;
        }
        self.did_not_work(now, viewer_behind);
        Some(if viewer_behind {
            Change::ViewerBehind
        } else {
            Change::HostBehind
        })
    }

    /// Its usual wait at 30 is short enough.
    fn steady(&self) -> bool {
        let (usual, looks) = self.usual_waiting;
        looks >= USUAL_LOOKS && usual <= WAITING_USUAL_MS
    }

    fn worked(&mut self, now: Instant) {
        self.proven = true;
        self.hold = HOLD_PROVEN;
        self.past = Past {
            proven: Some(now),
            refused: None,
        };
    }

    /// What speaks against trying 60 now; `None`: nothing.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn in_the_way(
        &self,
        now: Instant,
        sent: f64,
        work_ms: f64,
        idle: f64,
        skipped: u32,
    ) -> Option<Obstacle> {
        if self.not_before.is_some_and(|t| now < t) {
            return Some(Obstacle::Tried);
        }
        if work_ms > WORK_TO_TRY_MS {
            return Some(Obstacle::Host(work_ms.round() as u32));
        }
        let (usual, looks) = self.usual_waiting;
        let easy = self.steady() || (looks >= BOLD_LOOKS && usual <= WAITING_BOLD_MS);
        if skipped > u32::from(self.proven || easy) * SKIPPED_TO_TRY {
            return Some(Obstacle::Behind);
        }
        if sent < FULL_USUAL && idle < IDLE_TO_TRY {
            return Some(Obstacle::Host(work_ms.round() as u32));
        }
        match self.last_waiting_ms {
            None => Some(Obstacle::Unknown),
            Some(ms)
                if ms <= WAITING_TO_TRY_MS || easy || (self.proven && ms <= WAITING_PROVEN_MS) =>
            {
                None
            }
            Some(ms) => Some(Obstacle::Waiting(ms.round() as u32)),
        }
    }

    /// For the log: why the screen's 60 pictures a second go out as 30. Said
    /// once when a reason has held for a few looks, and again when it is
    /// another one, or a minute later.
    pub(crate) fn why_not_60(&mut self, now: Instant) -> Option<String> {
        let (obstacle, looks) = self.obstacle.filter(|_| !self.fast)?;
        let told = self.told.is_some_and(|(o, at)| {
            let ago = now.saturating_duration_since(at);
            ago < TELL_AGAIN && (o.is_like(obstacle) || ago < TELL_OTHER)
        });
        if looks < GOOD_LOOKS || told {
            return None;
        }
        self.told = Some((obstacle, now));
        Some(format!(
            "stays at 30 pictures a second although the screen shows 60: {}",
            obstacle.text()
        ))
    }

    /// The line is full: at 60 pictures a second, fewer pictures help before
    /// less sharp ones do. True when that was still possible.
    pub(crate) fn give_way(&mut self, now: Instant) -> bool {
        if self.fast {
            self.did_not_work(now, true);
            return true;
        }
        false
    }

    fn did_not_work(&mut self, now: Instant, viewer: bool) {
        if now.saturating_duration_since(self.since) >= PROVEN {
            self.worked(now);
        }
        let first = !self.failed && !self.bold;
        self.failed |= viewer;
        let (hold, next) = if !viewer {
            // This computer was too busy: other programs come and go.
            let hold = self.hold.max(HOLD);
            (hold, (hold * 2).min(HOLD_MOST))
        } else if self.proven {
            let hold = self.hold.min(HOLD_PROVEN_MOST);
            (hold, hold * 2)
        } else if first {
            (HOLD_FIRST, HOLD_VIEWER)
        } else {
            let hold = self.hold.max(HOLD_VIEWER);
            (hold, (hold * 2).min(HOLD_MOST))
        };
        self.not_before = Some(now + hold);
        self.hold = next;
        if viewer && !self.proven {
            self.past.refused = Some((now + hold, next));
        }
        self.set(false, now);
    }

    fn set(&mut self, fast: bool, now: Instant) {
        self.fast = fast;
        self.since = now;
        (self.good, self.bad, self.slower) = (0, 0, 0);
        self.obstacle = None;
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    /// A screen, a host and a viewer, half a second at a time.
    struct Bench {
        beat: Beat,
        now: Instant,
        screen: u32,
        changes: Vec<(f64, Change)>,
        start: Instant,
        /// Waiting on the way (ms); 0: the test says it itself.
        waits: f32,
    }

    impl Bench {
        fn new() -> Self {
            let start = Instant::now();
            Self {
                beat: Beat::new(start, u32::MAX - 100, Past::default()),
                now: start,
                screen: u32::MAX - 100,
                changes: Vec::new(),
                start,
                waits: 8.0,
            }
        }

        /// `secs` seconds of a screen with `shown` new pictures a second, a
        /// host that needs `work_ms` for each, and a viewer that takes `takes`
        /// a second.
        fn run(&mut self, secs: u32, shown: f64, work_ms: f64, takes: f64) -> &mut Self {
            for _ in 0..secs * 2 {
                if self.waits > 0.0 {
                    self.beat.note_waiting(self.waits);
                }
                self.now += LOOK_EVERY;
                self.screen = self.screen.wrapping_add((shown / 2.0) as u32);
                let pace = if self.beat.fast() { 60.0 } else { 30.0 };
                let made = shown.min(pace).min(1000.0 / work_ms);
                let sent = made.min(takes);
                for _ in 0..(sent / 2.0) as u32 {
                    self.beat
                        .note_picture(Duration::from_secs_f64(work_ms / 1000.0));
                }
                for _ in 0..((made - sent) / 2.0) as u32 {
                    self.beat.note_skipped();
                }
                if let Some(c) = self.beat.look(self.now, self.screen) {
                    let at = self.now.duration_since(self.start).as_secs_f64();
                    self.changes.push((at, c));
                }
            }
            self
        }

        fn kinds(&self) -> Vec<Change> {
            self.changes.iter().map(|c| c.1).collect()
        }
    }

    #[test]
    fn a_60_video_on_fast_computers_gets_60_and_keeps_it() {
        let mut b = Bench::new();
        b.run(300, 60.0, 8.0, 200.0);
        assert_eq!(b.kinds(), [Change::Up]);
        assert!(b.changes[0].0 <= 3.0, "{:?}", b.changes);
        assert_eq!(b.beat.interval(), FAST);
        // The next video has 30 a second.
        b.run(10, 30.0, 8.0, 200.0);
        assert_eq!(b.kinds(), [Change::Up, Change::ScreenSlower]);
        // That was no failure: 60 may come back at once.
        b.run(4, 60.0, 8.0, 200.0);
        assert!(b.beat.fast());
    }

    #[test]
    fn a_page_where_only_a_part_moves_does_not_end_60() {
        // 30 December: 12 to 20 pictures a second went out as video, the
        // rest as small changes, on a computer with nothing to do.
        let mut b = Bench::new();
        // (Such a page may go up to 60 in the first place, too.)
        for (busy, fast) in [(true, false), (false, true), (true, false)] {
            for _ in 0..20 {
                for _ in 0..8 {
                    b.beat.note_picture(Duration::from_millis(5));
                }
                b.beat.note_waiting(8.0);
                if !busy {
                    b.beat.note_idle(Duration::from_millis(300));
                }
                b.now += LOOK_EVERY;
                b.screen = b.screen.wrapping_add(50);
                b.beat.look(b.now, b.screen);
            }
            assert_eq!(b.beat.fast(), fast);
        }
    }

    #[test]
    fn a_144_hz_screen_gets_60_too() {
        let mut b = Bench::new();
        b.run(60, 144.0, 8.0, 200.0);
        assert_eq!(b.kinds(), [Change::Up]);
    }

    #[test]
    fn a_30_video_or_a_slow_host_never_leaves_30() {
        // 30 a second; and the times per picture of a small office computer.
        for (shown, work) in [(30.0, 5.0), (60.0, 25.0), (60.0, 40.0)] {
            let mut b = Bench::new();
            b.run(120, shown, work, 200.0);
            assert_eq!(b.kinds(), [], "{shown} {work}");
            assert_eq!(b.beat.interval(), USUAL);
        }
    }

    #[test]
    fn a_host_or_viewer_that_can_not_keep_up_goes_back_soon_and_tries_less_often() {
        for (work, takes, why) in [
            // Looks fast enough to try, but makes only 53 x 0.8 of 60.
            (22.0_f64.min(20.0), 40.0, Change::ViewerBehind),
            (8.0, 45.0, Change::ViewerBehind),
        ] {
            let mut b = Bench::new();
            b.run(3 * 3600, 60.0, work, takes);
            let ups: Vec<f64> = b
                .changes
                .iter()
                .filter(|c| c.1 == Change::Up)
                .map(|c| c.0)
                .collect();
            // (After 0, 1, 11, 31 and 71 minutes, then every hour.)
            assert!((5..=7).contains(&ups.len()), "{:?}", b.changes);
            for pair in b.changes.chunks(2) {
                let [up, down] = pair else { continue };
                assert_eq!((up.1, down.1), (Change::Up, why));
                assert!(down.0 - up.0 <= 2.0, "{:?}", b.changes);
            }
            // Ever longer in between.
            for w in ups[..4].windows(3) {
                assert!(w[2] - w[1] > (w[1] - w[0]) * 1.5, "{ups:?}");
            }
        }
    }

    #[test]
    fn a_viewer_that_could_do_60_for_a_while_gets_another_try_soon() {
        // The tablet, 25 December: 17 s at 60, then a harder scene.
        let mut b = Bench::new();
        b.run(19, 60.0, 8.0, 200.0);
        b.run(3, 60.0, 8.0, 45.0);
        assert_eq!(b.kinds(), [Change::Up, Change::ViewerBehind]);
        let failed = b.changes[1].0;
        b.run(90, 60.0, 8.0, 200.0);
        assert_eq!(b.kinds()[2..], [Change::Up]);
        let again = b.changes[2].0 - failed;
        assert!((10.0..=15.0).contains(&again), "{:?}", b.changes);
        // It fails at once from now on: ever longer in between.
        let mut b = Bench::new();
        b.run(19, 60.0, 8.0, 200.0);
        b.run(3600, 60.0, 8.0, 45.0);
        let ups = b.kinds().iter().filter(|c| **c == Change::Up).count();
        assert!((15..=25).contains(&ups), "{:?}", b.changes);
    }

    #[test]
    fn one_bad_start_does_not_keep_2k_at_30() {
        // The tablet at 2K, 26 December: the first try failed after 5 s, the
        // next one worked for 25 s until a scene that filled the line.
        let mut b = Bench::new();
        b.waits = 20.0;
        b.run(13, 60.0, 8.0, 200.0);
        assert_eq!(b.kinds(), [Change::Up]);
        b.run(2, 60.0, 8.0, 45.0);
        assert_eq!(b.kinds()[1..], [Change::ViewerBehind]);
        b.run(65, 60.0, 8.0, 200.0);
        assert!(b.beat.fast(), "{:?}", b.changes);
        b.run(20, 60.0, 8.0, 200.0);
        b.run(5, 60.0, 8.0, 20.0);
        assert!(!b.beat.fast());
        b.run(15, 60.0, 8.0, 200.0);
        assert!(b.beat.fast(), "{:?}", b.changes);
        // Not while the hard scene lasts: pictures are skipped at 30 too.
        b.run(5, 60.0, 8.0, 20.0);
        let before = b.changes.len();
        b.run(60, 60.0, 8.0, 20.0);
        assert_eq!(b.changes.len(), before, "{:?}", b.changes);
    }

    #[test]
    fn another_screen_size_does_not_forget_that_60_works() {
        let mut b = Bench::new();
        let past = Past {
            proven: Some(b.now),
            refused: None,
        };
        b.beat = Beat::new(b.now, b.screen, past);
        // Longer waits at 30, as at 2K, are no obstacle then ...
        b.waits = 28.0;
        b.run(3, 60.0, 8.0, 200.0);
        assert!(b.beat.fast());
        // ... and a failure is no reason for a long rest.
        b.run(2, 60.0, 8.0, 45.0);
        assert!(!b.beat.fast());
        b.run(14, 60.0, 8.0, 200.0);
        assert!(b.beat.fast(), "{:?}", b.changes);
    }

    #[test]
    fn a_short_hiccup_does_not_end_60_that_works() {
        let mut b = Bench::new();
        b.run(15, 60.0, 8.0, 200.0);
        // Two or three pictures lost here and there, 26 December.
        for _ in 0..20 {
            b.beat.note_skipped();
            b.beat.note_skipped();
            b.beat.note_skipped();
            b.run(1, 60.0, 8.0, 200.0);
        }
        // A second in which hardly anything gets through.
        b.run(1, 60.0, 8.0, 20.0);
        b.run(20, 60.0, 8.0, 200.0);
        assert_eq!(b.kinds(), [Change::Up]);
        // A line that stays bad ends it.
        b.run(4, 60.0, 8.0, 40.0);
        assert_eq!(b.kinds(), [Change::Up, Change::ViewerBehind]);
    }

    #[test]
    fn a_tablet_that_waits_longer_at_30_than_at_60_gets_its_tries() {
        // 2K on 26 December: its waits every 5 s at 30 a second.
        let mut b = Bench::new();
        for ms in [
            24.0, 31.0, 30.0, 27.0, 20.0, 24.0, 22.0, 22.0, 25.0, 22.0, 25.0, 21.0, 20.0, 22.0,
            24.0, 19.0, 18.0, 17.0,
        ] {
            b.waits = ms;
            b.run(5, 60.0, 10.0, 200.0);
        }
        assert_eq!(b.kinds(), [Change::Up]);
        // 60 worked, the video paused, and the waits are longer again.
        b.run(20, 5.0, 10.0, 200.0);
        assert!(!b.beat.fast());
        b.waits = 28.0;
        b.run(3, 60.0, 10.0, 200.0);
        assert!(b.beat.fast(), "{:?}", b.changes);
    }

    #[test]
    fn a_host_that_turns_out_too_slow_goes_back() {
        let mut b = Bench::new();
        b.run(3, 60.0, 15.0, 200.0);
        assert!(b.beat.fast());
        // Another program takes the graphics chip.
        b.run(2, 60.0, 28.0, 200.0);
        assert_eq!(b.kinds(), [Change::Up, Change::HostBehind]);
    }

    #[test]
    fn pictures_that_wait_on_the_way_end_60() {
        let mut b = Bench::new();
        b.run(4, 60.0, 8.0, 200.0);
        assert!(b.beat.fast());
        b.waits = 0.0;
        for _ in 0..2 {
            b.beat.note_waiting(120.0);
            b.run(1, 60.0, 8.0, 200.0);
            b.beat.note_waiting(120.0);
        }
        b.run(1, 60.0, 8.0, 200.0);
        // One bad look now and then is forgiven, as here ...
        assert!(b.beat.fast());
        // ... two in a row are not.
        for _ in 0..2 {
            b.beat.note_waiting(120.0);
            b.now += LOOK_EVERY;
            b.screen = b.screen.wrapping_add(30);
            (0..30).for_each(|_| b.beat.note_picture(Duration::from_millis(8)));
            let _ = b.beat.look(b.now, b.screen);
        }
        assert!(!b.beat.fast());
    }

    #[test]
    fn a_full_line_loses_pictures_before_sharpness() {
        let mut b = Bench::new();
        assert!(!b.beat.give_way(b.now), "30 is the least");
        b.run(4, 60.0, 8.0, 200.0);
        assert!(b.beat.give_way(b.now));
        assert_eq!(b.beat.interval(), USUAL);
        // Not tried again right away.
        b.run(20, 60.0, 8.0, 200.0);
        assert!(!b.beat.fast());
    }

    #[test]
    fn a_viewer_that_needs_long_for_a_picture_is_hardly_ever_tried() {
        // The old laptop: its waits every 5 s at 30 a second, 25 December.
        let mut b = Bench::new();
        for ms in [
            43.0, 101.0, 78.0, 100.0, 78.0, 104.0, 74.0, 58.0, 65.0, 38.0, 24.0, 56.0, 81.0, 39.0,
            41.0, 29.0, 30.0, 40.0, 70.0, 83.0, 68.0, 30.0, 34.0,
        ] {
            b.waits = ms;
            b.run(5, 60.0, 7.0, 32.0);
        }
        assert!(b.changes.len() <= 2, "one short try: {:?}", b.changes);
        // Nothing known about the viewer: not tried either.
        let mut b = Bench::new();
        b.waits = 0.0;
        b.run(30, 60.0, 7.0, 200.0);
        assert_eq!(b.kinds(), []);
    }

    #[test]
    fn busy_wi_fi_gets_one_try_and_keeps_60_if_that_works() {
        // The tablet, 29 December: its waits at 30 on the office network.
        let waits = [32.0, 49.0, 50.0, 44.0, 30.0, 32.0, 24.0, 35.0, 32.0, 34.0];
        let mut b = Bench::new();
        for ms in waits {
            b.waits = ms;
            b.run(5, 60.0, 7.0, 200.0);
        }
        assert_eq!(b.kinds(), [Change::Up]);

        // It doesn't work: back at once, and a long rest ...
        let mut b = Bench::new();
        for ms in waits.into_iter().cycle().take(100) {
            b.waits = ms;
            b.run(5, 60.0, 7.0, 40.0);
        }
        assert_eq!(b.kinds(), [Change::Up, Change::ViewerBehind]);
        assert!(b.changes[1].0 - b.changes[0].0 <= 2.0, "{:?}", b.changes);
        // ... also when the device connects again.
        let past = b.beat.past();
        b.beat = Beat::new(b.now, b.screen, past);
        b.changes.clear();
        for ms in waits {
            b.waits = ms;
            b.run(5, 60.0, 7.0, 200.0);
        }
        assert_eq!(b.kinds(), [], "too soon");
        for ms in waits.into_iter().cycle().take(20) {
            b.waits = ms;
            b.run(5, 60.0, 7.0, 200.0);
        }
        assert_eq!(b.kinds(), [Change::Up], "ten minutes later");
        // That worked, and it is remembered for the next connection.
        let speeds = Speeds::default();
        speeds.note("a", b.beat.past());
        assert_eq!(speeds.of("b"), Past::default());
        b.beat = Beat::new(b.now, b.screen, speeds.of("a"));
        b.waits = 40.0;
        b.run(3, 60.0, 7.0, 200.0);
        assert!(b.beat.fast());
        b.beat.rest(b.now);
        assert_eq!(b.beat.interval(), USUAL);
    }

    #[test]
    fn a_still_screen_changes_nothing() {
        let mut b = Bench::new();
        b.run(60, 2.0, 8.0, 200.0);
        assert_eq!(b.kinds(), []);
        assert_eq!(b.beat.why_not_60(b.now), None);
    }

    #[test]
    fn the_log_says_why_60_is_not_used() {
        // A viewer that needs long.
        let mut b = Bench::new();
        b.waits = 64.0;
        b.run(5, 60.0, 7.0, 200.0);
        let why = b.beat.why_not_60(b.now).unwrap();
        assert!(why.contains("wait 64 ms on their way"), "{why}");
        // Not again right away, but a minute later.
        b.run(5, 60.0, 7.0, 200.0);
        assert_eq!(b.beat.why_not_60(b.now), None);
        b.run(60, 60.0, 7.0, 200.0);
        assert!(b.beat.why_not_60(b.now).is_some());
        // Another reason: said sooner.
        b.run(11, 60.0, 40.0, 200.0);
        let why = b.beat.why_not_60(b.now).unwrap();
        assert!(why.contains("too busy (40 ms"), "{why}");

        // A 30 a second video: nothing to explain.
        let mut b = Bench::new();
        b.run(20, 30.0, 7.0, 200.0);
        assert_eq!(b.beat.why_not_60(b.now), None);

        // 60 works: nothing to explain. Then it fails: said as well.
        let mut b = Bench::new();
        b.run(5, 60.0, 8.0, 200.0);
        assert!(b.beat.fast());
        assert_eq!(b.beat.why_not_60(b.now), None);
        b.run(8, 60.0, 8.0, 45.0);
        assert!(!b.beat.fast());
        let why = b.beat.why_not_60(b.now).unwrap();
        assert!(why.contains("did not work a while ago"), "{why}");
    }
}
