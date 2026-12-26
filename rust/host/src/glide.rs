//! Smooth steps between the mouse movements that arrive.
//!
//! A viewer's mouse sends about 125 movements a second, and the network
//! delivers them unevenly. On a fast monitor at this computer the pointer
//! then jumps. [`Glide`] fills in the way from one place to the next. It is
//! used only while no mouse button is held (a drag keeps its exact path), and
//! the caller finishes the way before anything else happens, so a click always
//! lands exactly where the viewer clicked.

use std::time::{Duration, Instant};

/// How long to wait between two steps.
pub(crate) const STEP: Duration = Duration::from_millis(2);

/// After a rest this long the pointer goes to a new place at once.
const REST: Duration = Duration::from_millis(50);

/// The way to a new place takes this many times the usual time between two
/// movements, so one that comes a little late leaves no stop ...
const STRETCH: f64 = 1.5;
/// ... within these limits (ms).
const SHORTEST: f64 = 4.0;
const LONGEST: f64 = 16.0;

/// The way the pointer is on.
#[derive(Default)]
pub(crate) struct Glide {
    way: Option<Way>,
    /// Where it was last put.
    at: (f64, f64),
    last: Option<Instant>,
    /// Usual time between two movements (ms).
    usual: f64,
}

struct Way {
    from: (f64, f64),
    to: (u16, u16),
    began: Instant,
    takes: Duration,
}

impl Glide {
    /// A movement to `(x, y)` arrived. Returns where to put the pointer now,
    /// if it is not to go there in steps.
    pub fn moved(&mut self, x: u16, y: u16, now: Instant) -> Option<(u16, u16)> {
        let since = self.last.map(|t| now.saturating_duration_since(t));
        self.last = Some(now);
        let Some(since) = since.filter(|s| *s < REST) else {
            self.usual = 8.0;
            return Some(self.jump(x, y));
        };
        self.usual += (since.as_secs_f64() * 1000.0 - self.usual) * 0.1;
        let takes = (self.usual * STRETCH).clamp(SHORTEST, LONGEST);
        self.way = Some(Way {
            from: self.at,
            to: (x, y),
            began: now,
            takes: Duration::from_secs_f64(takes / 1000.0),
        });
        None
    }

    /// The pointer was put at `(x, y)` directly.
    pub fn jump(&mut self, x: u16, y: u16) -> (u16, u16) {
        self.way = None;
        self.at = (x.into(), y.into());
        (x, y)
    }

    /// Whether there is still some way to go.
    pub const fn going(&self) -> bool {
        self.way.is_some()
    }

    /// Where the pointer belongs now. `None`: it is there already.
    pub fn step(&mut self, now: Instant) -> Option<(u16, u16)> {
        let way = self.way.as_ref()?;
        let part = now.saturating_duration_since(way.began).as_secs_f64() / way.takes.as_secs_f64();
        if part >= 1.0 {
            return self.finish();
        }
        let (tx, ty) = (f64::from(way.to.0), f64::from(way.to.1));
        let before = pixel(self.at);
        self.at = (
            way.from.0 + (tx - way.from.0) * part,
            way.from.1 + (ty - way.from.1) * part,
        );
        let after = pixel(self.at);
        (after != before).then_some(after)
    }

    /// Goes the rest of the way at once.
    pub fn finish(&mut self) -> Option<(u16, u16)> {
        let to = self.way.take()?.to;
        Some(self.jump(to.0, to.1))
    }
}

/// `at` lies between places on the screen, so it always fits.
#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn pixel(at: (f64, f64)) -> (u16, u16) {
    (at.0.round() as u16, at.1.round() as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_movement_and_one_after_a_rest_go_there_at_once() {
        let zero = Instant::now();
        let mut g = Glide::default();
        assert_eq!(g.moved(500, 300, zero), Some((500, 300)));
        assert_eq!(g.moved(510, 300, zero + STEP * 4), None);
        assert!(g.going());
        assert_eq!(g.moved(9, 9, zero + REST * 2), Some((9, 9)));
        assert!(!g.going());
    }

    #[test]
    fn it_always_ends_exactly_at_the_last_place() {
        let zero = Instant::now();
        let mut g = Glide::default();
        g.moved(100, 100, zero);
        g.moved(140, 60, zero + STEP * 4);
        // A click: the rest of the way at once.
        assert_eq!(g.finish(), Some((140, 60)));
        assert_eq!(g.finish(), None);
        // Otherwise step by step, never beyond it.
        g.moved(180, 20, zero + STEP * 8);
        let mut last = (140, 60);
        let mut now = zero + STEP * 8;
        while g.going() {
            now += STEP;
            if let Some(p) = g.step(now) {
                assert!(p.0 >= last.0 && p.0 <= 180 && p.1 <= last.1 && p.1 >= 20);
                last = p;
            }
        }
        assert_eq!(last, (180, 20));
        assert!(now - zero < Duration::from_millis(40));
    }

    /// How uneven the steps are that a 165 Hz monitor shows (0: all alike),
    /// and how far behind the pointer is on average (ms), for a mouse moving
    /// evenly whose movements arrive up to 8 ms late.
    fn seen(glides: bool) -> (f64, f64) {
        let zero = Instant::now();
        let us = |v: u64| zero + Duration::from_micros(v);
        // (made, arrives): 125 a second, 3 pixels a millisecond, in order.
        let mut arrivals = Vec::new();
        let mut before = 0;
        for n in 0..500_u64 {
            let made = n * 8000;
            let late = [0, 5000, 1000, 8000, 2000, 6500, 0, 3000][n as usize % 8];
            before = before.max(made + late);
            arrivals.push((made, before));
        }
        let mut g = Glide::default();
        let (mut shown, mut next) = (0_u16, 0);
        let mut steps = Vec::new();
        let (mut behind, mut frames) = (0.0, 0.0);
        let mut last = 0_u16;
        for t in (0..4_000_000_u64).step_by(500) {
            while let Some(&(made, arrives)) = arrivals.get(next).filter(|a| a.1 <= t) {
                next += 1;
                let x = u16::try_from(made * 3 / 1000).unwrap_or(u16::MAX);
                if !glides {
                    shown = x;
                } else if let Some(p) = g.moved(x, 0, us(arrives)) {
                    shown = p.0;
                }
            }
            if glides && t % 2000 == 0 {
                if let Some(p) = g.step(us(t)) {
                    shown = p.0;
                }
            }
            // The monitor shows a new picture (every 6 ms).
            if t % 6000 == 0 && t > 200_000 && t < 3_900_000 {
                steps.push(f64::from(shown) - f64::from(last));
                behind += (t as f64 * 3.0 / 1000.0 - f64::from(shown)) / 3.0;
                frames += 1.0;
            }
            if t % 6000 == 0 {
                last = shown;
            }
        }
        let mean = steps.iter().sum::<f64>() / frames;
        let spread = steps.iter().map(|s| (s - mean).powi(2)).sum::<f64>() / frames;
        (spread.sqrt() / mean, behind / frames)
    }

    #[test]
    fn uneven_movements_become_even_with_little_delay() {
        let (raw, raw_behind) = seen(false);
        let (even, behind) = seen(true);
        assert!(even < raw / 2.0, "{even:.2}, was {raw:.2}");
        assert!(
            behind - raw_behind < 12.0,
            "{behind:.1} ms behind, was {raw_behind:.1}"
        );
    }
}
