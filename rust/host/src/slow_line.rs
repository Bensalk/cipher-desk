//! Smaller video pictures while the line to the viewer is full.
//!
//! When more goes out than the line carries, pictures queue on the way: the
//! viewer gets few of them, and typing and clicks wait behind them. Then
//! each picture gets only the bits the line really carried, so more of them
//! arrive, sooner. Still parts are not touched by this: they go out as exact
//! copies ([`crate::sharp`]).
//!
//! Earlier rules guessed wrongly and blurred the picture on good lines, so:
//! only pictures that really had to be skipped *and* queued count (never a
//! still screen), the encoder keeps a limit on how rough a picture may get
//! (`rdpv_media::max_quantiser`), and if smaller pictures don't make more of them arrive (a busy
//! viewer looks just like a slow line), the step is undone.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// What one look at the viewer's confirmations found.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Look {
    pub(crate) at: Instant,
    /// How long pictures waited on the way (ms), beyond the line's own time.
    pub(crate) queue_ms: Option<f32>,
    /// Bits per second that got through.
    pub(crate) through: f64,
    /// Pictures the viewer confirmed.
    pub(crate) confirmed: u32,
    /// Pictures passed over because too many were on their way.
    pub(crate) skipped: u32,
}

/// Looks further back than this don't count.
const REMEMBER: Duration = Duration::from_millis(2600);
/// Looks needed before anything is decided (one every half second).
const LOOKS: usize = 4;
/// Pictures skipped in that time, and the wait on the way, of a full line.
const SKIPPED: u32 = 5;
const QUEUED_MS: f32 = 100.0;
/// Time for a step to show its effect before the next one.
const SETTLE: Duration = Duration::from_secs(3);
/// A step down is at least this big, so the rate doesn't creep.
const STEP: f64 = 0.85;
/// More pictures must arrive by this factor for a step to have helped ...
const FASTER: f64 = 1.1;
/// ... or the pictures hardly got smaller, which proves nothing.
const SMALLER: f64 = 0.85;
/// After a step that did not help: no new one for this long, longer each time.
const HOLD: Duration = Duration::from_secs(20);
const HOLD_MOST: Duration = Duration::from_secs(300);
/// Calm for this long (nothing skipped, hardly any wait): a little more.
const CALM: Duration = Duration::from_secs(3);
const CALM_MS: f32 = 50.0;

/// Averages over the last looks.
#[derive(Debug, Clone, Copy)]
struct Recent {
    queue_ms: f32,
    through: f64,
    per_second: f64,
    skipped: u32,
}

impl Recent {
    /// Bits in an average picture.
    fn size(&self) -> f64 {
        self.through / self.per_second.max(0.1)
    }
}

#[derive(Debug, Default)]
pub(crate) struct SlowLine {
    looks: VecDeque<Look>,
    /// Pictures are smaller than the usual rule would make them.
    limited: bool,
    changed: Option<Instant>,
    /// The first step down, until it is known whether it helped: how it was
    /// before, and the rate then.
    trial: Option<(Recent, u32)>,
    hold: Option<Duration>,
    not_before: Option<Instant>,
    calm_since: Option<Instant>,
}

impl SlowLine {
    /// True while pictures are kept small for the line.
    pub(crate) fn limited(&self) -> bool {
        self.limited
    }

    fn recent(&self) -> Option<Recent> {
        let (first, last) = (self.looks.front()?, self.looks.back()?);
        let secs = last.at.duration_since(first.at).as_secs_f64();
        if self.looks.len() < LOOKS || secs <= 0.0 {
            return None;
        }
        // The first look's counts belong to the time before it.
        let counted = || self.looks.iter().skip(1);
        let n = counted().count() as f64;
        let waits: Vec<f32> = counted().filter_map(|l| l.queue_ms).collect();
        Some(Recent {
            queue_ms: waits.iter().sum::<f32>() / waits.len().max(1) as f32,
            through: counted().map(|l| l.through).sum::<f64>() / n,
            per_second: counted().map(|l| f64::from(l.confirmed)).sum::<f64>() / secs,
            skipped: counted().map(|l| l.skipped).sum(),
        })
    }

    fn change(&mut self, now: Instant) {
        self.changed = Some(now);
        self.calm_since = None;
    }

    /// Takes one look into account. `rate`: bits per second now; `floor` and
    /// `most`: the limits. Returns the new rate when it changes.
    pub(crate) fn update(&mut self, look: Look, rate: u32, floor: u32, most: u32) -> Option<u32> {
        let now = look.at;
        self.looks.push_back(look);
        while self
            .looks
            .front()
            .is_some_and(|l| now.duration_since(l.at) > REMEMBER)
        {
            self.looks.pop_front();
        }
        let recent = self.recent()?;
        let settled = self.changed.is_none_or(|t| now.duration_since(t) >= SETTLE);
        let full = recent.skipped >= SKIPPED && recent.queue_ms > QUEUED_MS;

        if let Some((before, rate_before)) = self.trial.filter(|_| settled) {
            // Still screens and tiny pictures prove nothing either way.
            if recent.per_second * 2.0 >= before.per_second {
                self.trial = None;
                if recent.per_second >= before.per_second * FASTER {
                    self.hold = None;
                } else if full && recent.size() < before.size() * SMALLER {
                    // Smaller pictures, but no more of them: the line was
                    // not what held them up.
                    let hold = self.hold.map_or(HOLD, |h| (h * 2).min(HOLD_MOST));
                    self.hold = Some(hold);
                    self.not_before = Some(now + hold);
                    self.limited = false;
                    self.change(now);
                    return Some(rate_before);
                }
            }
        }

        if full {
            self.calm_since = None;
            if !settled || self.not_before.is_some_and(|t| now < t) {
                return None;
            }
            // Already asked for less than gets through: the encoder's limit on
            // roughness keeps the pictures this big, less would not help.
            if recent.through >= f64::from(rate) {
                return None;
            }
            let fits = recent.through.min(f64::from(rate) * STEP) as u32;
            let new = fits.max(floor);
            if new >= rate {
                return None;
            }
            if !self.limited {
                self.trial = Some((recent, rate));
            }
            self.limited = true;
            self.change(now);
            return Some(new);
        }

        // More again, but only while the line proves it: a still screen says
        // nothing about it.
        if !self.limited {
            return None;
        }
        let calm = recent.skipped == 0
            && recent.queue_ms < CALM_MS
            && recent.through >= f64::from(rate) * 0.5;
        if !calm {
            self.calm_since = None;
            return None;
        }
        let since = *self.calm_since.get_or_insert(now);
        if now.duration_since(since) < CALM {
            return None;
        }
        self.change(now);
        let new = (rate / 100 * 115).min(most);
        if new >= most {
            self.limited = false;
        }
        Some(new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the line carried (kbit/s, one number for 5 seconds) during video
    /// over a phone's connection and over a relayed one, from real logs.
    const PHONE: [u32; 51] = [
        6919, 4867, 6194, 4798, 4218, 5433, 8657, 3033, 2794, 4047, 5411, 4604, 5929, 6480, 4620,
        4898, 3416, 3879, 4246, 3539, 5509, 8123, 5403, 4160, 3411, 2735, 3180, 4844, 3966, 5412,
        6534, 6039, 5761, 5211, 5421, 6436, 7452, 5624, 5401, 4450, 5476, 4616, 6401, 5848, 5737,
        7310, 5640, 4190, 5136, 3668, 4043,
    ];
    const RELAYED: [u32; 40] = [
        3161, 3046, 4277, 4862, 4810, 5209, 6458, 4072, 3944, 5644, 4117, 3069, 5010, 4695, 3944,
        3226, 4307, 4633, 3992, 3497, 4754, 5258, 5344, 5577, 4892, 2931, 3423, 3858, 4758, 5701,
        4922, 4056, 4924, 3475, 2205, 3331, 3261, 3640, 3174, 5033,
    ];
    const MOST: u32 = 11_404_800;
    const FLOOR: u32 = 1_296_000;

    #[derive(Debug)]
    struct Run {
        per_second: f64,
        /// Average round trip of the pictures (ms).
        delay: f64,
        lowest: u32,
        steps: u32,
        limited_share: f64,
    }

    /// A video at 28 pictures a second, over a line that carries `line`
    /// (kbit/s per 5 s), `own_ms` there and back, to a viewer that needs
    /// `viewer_ms` for a picture whatever its size. Without `rule` the
    /// pictures stay as they are today.
    fn run(line: &[u32], own_ms: f64, viewer_ms: f64, rule: bool) -> Run {
        let t0 = Instant::now();
        let mut slow = SlowLine::default();
        let mut speed = crate::video::PictureRate::default();
        let mut rate = MOST;
        let (mut line_free, mut viewer_free) = (0.0f64, 0.0f64);
        let mut on_way: VecDeque<(f64, f64, f64)> = VecDeque::new();
        let (mut confirmed, mut bits, mut skipped) = (0u32, 0.0f64, 0u32);
        let mut waits: Vec<f32> = Vec::new();
        let (mut all, mut delay, mut lowest, mut steps) = (0u32, 0.0, rate, 0u32);
        let (mut looks, mut limited) = (0u32, 0u32);
        let end = line.len() as f64 * 5000.0;
        let (mut t, mut next_look) = (0.0f64, 500.0f64);
        while t < end {
            t += 1000.0 / 28.0;
            while let Some(&(back, sent, size)) = on_way.front() {
                if back > t {
                    break;
                }
                on_way.pop_front();
                confirmed += 1;
                bits += size;
                waits.push((back - sent - own_ms) as f32);
                delay += back - sent;
                all += 1;
            }
            if t >= next_look {
                let now = t0 + Duration::from_secs_f64(t / 1000.0);
                next_look += 500.0;
                speed.note(now, confirmed as usize);
                waits.sort_by(f32::total_cmp);
                let look = Look {
                    at: now,
                    queue_ms: waits.get(waits.len() / 2).copied(),
                    through: bits * 2.0,
                    confirmed,
                    skipped,
                };
                if rule {
                    if let Some(new) = slow.update(look, rate, FLOOR, MOST) {
                        rate = new;
                        steps += 1;
                        lowest = lowest.min(new);
                    }
                }
                looks += 1;
                limited += u32::from(slow.limited());
                (confirmed, bits, skipped) = (0, 0.0, 0);
                waits.clear();
            }
            let most = crate::video::pictures_on_the_way(Some(own_ms as f32), speed.per_second());
            if on_way.len() >= most as usize {
                skipped += 1;
                continue;
            }
            // 46 KB in the logs at the full rate; less than about 21 KB the
            // encoder may not make of them (a limit on how rough they get).
            let size = (f64::from(rate) / 30.0).clamp(21.0 * 8192.0, 46.0 * 8192.0);
            let kbit = f64::from(line[((t / 5000.0) as usize).min(line.len() - 1)]);
            line_free = line_free.max(t) + size / kbit;
            viewer_free = viewer_free.max(line_free + own_ms / 2.0) + viewer_ms;
            on_way.push_back((viewer_free + own_ms / 2.0, t, size));
        }
        Run {
            per_second: f64::from(all) / (end / 1000.0),
            delay: delay / f64::from(all.max(1)),
            lowest,
            steps,
            limited_share: f64::from(limited) / f64::from(looks),
        }
    }

    #[test]
    fn weak_lines_from_real_logs_carry_more_pictures_sooner() {
        for (line, own) in [(&PHONE[..], 112.0), (&RELAYED[..], 120.0)] {
            let (before, after) = (run(line, own, 12.0, false), run(line, own, 12.0, true));
            assert!(after.per_second > before.per_second * 1.4, "{after:?}");
            assert!(after.delay < before.delay * 0.8, "{after:?}");
            assert!(after.lowest >= FLOOR * 3 / 2, "{after:?}");
        }
    }

    #[test]
    fn a_good_line_is_left_alone() {
        for own in [5.0, 25.0, 60.0] {
            let r = run(&[40_000; 60], own, 14.0, true);
            assert_eq!(r.steps, 0, "{own}: {r:?}");
            assert!(r.per_second > 25.0, "{own}: {r:?}");
        }
    }

    #[test]
    fn a_busy_viewer_keeps_its_picture_quality() {
        // Needs 55 ms for each picture, whatever its size.
        let r = run(&[40_000; 60], 17.0, 55.0, true);
        assert!(r.limited_share < 0.1, "{r:?}");
    }

    #[test]
    fn a_line_that_gets_better_gets_its_quality_back() {
        let mut line = vec![4_000; 12];
        line.extend([40_000; 40]);
        let r = run(&line, 60.0, 12.0, true);
        assert!(r.limited_share > 0.15 && r.limited_share < 0.6, "{r:?}");
    }

    #[test]
    fn a_still_screen_changes_nothing() {
        let t0 = Instant::now();
        let mut slow = SlowLine::default();
        for i in 0..200u64 {
            // One whole repaint every two seconds that takes its time.
            let whole = i % 4 == 0;
            let look = Look {
                at: t0 + Duration::from_millis(500 * i),
                queue_ms: whole.then_some(400.0),
                through: if whole { 600_000.0 } else { 0.0 },
                confirmed: u32::from(whole),
                skipped: 0,
            };
            assert_eq!(slow.update(look, MOST, FLOOR, MOST), None);
        }
        assert!(!slow.limited());
    }
}
