//! Pieces of sound on their way to the loudspeaker.
//!
//! They arrive unevenly, but have to be played evenly: a few are kept
//! waiting. How many follows the line. Every piece kept is delay, so there
//! are never more than needed.

use std::collections::VecDeque;

use crate::{CHANNELS, PIECE, PIECE_MS, RATE};

/// Kept waiting on a good line, in milliseconds ...
const LEAST_MS: u32 = 60;
/// ... and on a very uneven one.
const MOST_MS: u32 = 300;
/// More, after the sound had to stop because nothing was there.
const MORE_MS: u32 = 40;
/// Less, after this long without that.
const LESS_MS: u32 = 10;
const LESS_AFTER_MS: u32 = 20_000;
/// This much above what is wanted, all the time for [`TOO_MUCH_FOR_MS`]:
/// that part is left out.
const TOO_MUCH_MS: u32 = 40;
const TOO_MUCH_FOR_MS: u32 = 1_500;
/// Never more than this is kept.
const FULL_MS: u32 = 1_000;

const fn values(ms: u32) -> usize {
    (RATE / 1000 * ms) as usize * CHANNELS
}

#[derive(Debug)]
pub(crate) struct Waiting {
    values: VecDeque<i16>,
    wanted_ms: u32,
    /// Playing; else waiting until enough is there.
    plays: bool,
    /// The number of milliseconds the last piece said, to tell a line that
    /// was too slow from a computer that was silent for a moment.
    last: Option<u32>,
    ran_out: bool,
    /// Since the last change of `wanted_ms`, in milliseconds played.
    calm_ms: u32,
    /// The least that waited lately, and for how long that was watched.
    least: usize,
    watched_ms: u32,
    /// For the log.
    pub(crate) gaps: u32,
    pub(crate) left_out: u32,
}

impl Default for Waiting {
    fn default() -> Self {
        Self {
            values: VecDeque::new(),
            wanted_ms: LEAST_MS,
            plays: false,
            last: None,
            ran_out: false,
            calm_ms: 0,
            least: usize::MAX,
            watched_ms: 0,
            gaps: 0,
            left_out: 0,
        }
    }
}

impl Waiting {
    pub(crate) fn wanted_ms(&self) -> u32 {
        self.wanted_ms
    }

    /// A piece arrived; `at`: when it was recorded, in milliseconds.
    pub(crate) fn add(&mut self, piece: &[i16], at: u32) {
        let follows = self
            .last
            .is_some_and(|last| at.wrapping_sub(last) <= PIECE_MS * 2);
        self.last = Some(at);
        if std::mem::take(&mut self.ran_out) && follows {
            // The computer went on playing, but the line didn't bring it.
            self.gaps += 1;
            self.wanted_ms = (self.wanted_ms + MORE_MS).min(MOST_MS);
            self.calm_ms = 0;
        }
        self.values.extend(piece);
        let too_many = self.values.len().saturating_sub(values(FULL_MS));
        if too_many > 0 {
            // A line that stood still brings everything at once: only the
            // newest counts.
            let drop = self.values.len() - values(self.wanted_ms);
            self.values.drain(..drop - drop % CHANNELS);
            self.left_out += 1;
        }
    }

    /// Fills `out` with what is to be played next (silence if there is
    /// nothing). Returns whether that was sound.
    pub(crate) fn next(&mut self, out: &mut [i16]) -> bool {
        if !self.plays {
            if self.values.len() < values(self.wanted_ms) {
                out.fill(0);
                return false;
            }
            self.plays = true;
            self.least = usize::MAX;
            self.watched_ms = 0;
        }
        let there = self.values.len().min(out.len());
        for (to, from) in out.iter_mut().zip(self.values.drain(..there)) {
            *to = from;
        }
        out[there..].fill(0);
        if there < out.len() {
            // No click: the last bit gets quieter.
            fade_out(&mut out[..there]);
            self.plays = false;
            self.ran_out = true;
            return there > 0;
        }
        self.watch(out.len());
        true
    }

    fn watch(&mut self, played: usize) {
        #[allow(clippy::cast_possible_truncation)]
        let ms = (played / CHANNELS) as u32 * 1000 / RATE;
        self.least = self.least.min(self.values.len());
        self.watched_ms += ms;
        if self.watched_ms >= TOO_MUCH_FOR_MS {
            if self.least > values(self.wanted_ms + TOO_MUCH_MS) {
                self.leave_out_a_piece();
            }
            self.least = usize::MAX;
            self.watched_ms = 0;
        }
        self.calm_ms += ms;
        if self.calm_ms >= LESS_AFTER_MS {
            self.calm_ms = 0;
            self.wanted_ms = self.wanted_ms.saturating_sub(LESS_MS).max(LEAST_MS);
        }
    }

    /// Leaves out the next piece; what comes before goes over into what comes
    /// after it, so there is no click.
    fn leave_out_a_piece(&mut self) {
        const OVER: usize = PIECE / 4;
        if self.values.len() < PIECE + OVER {
            return;
        }
        for i in 0..OVER {
            #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
            let (part, whole) = ((i / CHANNELS) as i32, (OVER / CHANNELS) as i32);
            let mixed = (i32::from(self.values[i]) * (whole - part)
                + i32::from(self.values[PIECE + i]) * part)
                / whole;
            self.values[PIECE + i] = i16::try_from(mixed).unwrap_or(0);
        }
        self.values.drain(..PIECE);
        self.left_out += 1;
    }

    /// Nothing is played any more, and nothing waits.
    pub(crate) fn is_quiet(&self) -> bool {
        !self.plays && self.values.is_empty()
    }
}

fn fade_out(values: &mut [i16]) {
    let from = values.len().saturating_sub(PIECE / 4);
    let end = &mut values[from..];
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    let whole = end.len() as i32;
    for (left, v) in (0..whole).rev().zip(end.iter_mut()) {
        *v = i16::try_from(i32::from(*v) * left / whole).unwrap_or(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEN_MS: usize = PIECE / 2;

    /// Sends pieces that arrive as late as `late(n)` says (ms) and plays them
    /// in steps of 10 ms. Returns the queue and how many steps were silent
    /// after the first sound.
    fn play(pieces: u32, late: impl Fn(u32) -> u32) -> (Waiting, u32) {
        let mut waiting = Waiting::default();
        let mut out = vec![0; TEN_MS];
        let (mut sent, mut silent, mut heard) = (0, 0, false);
        for now in (0..pieces * PIECE_MS).step_by(10) {
            while sent < pieces && sent * PIECE_MS + late(sent) <= now {
                waiting.add(&vec![1000; PIECE], sent * PIECE_MS);
                sent += 1;
            }
            if waiting.next(&mut out) {
                heard = true;
            } else if heard {
                silent += 1;
            }
        }
        (waiting, silent)
    }

    #[test]
    fn an_even_line_needs_little_delay_and_has_no_gaps() {
        let (waiting, silent) = play(3000, |_| 30);
        assert_eq!((silent, waiting.gaps, waiting.left_out), (0, 0, 0));
        assert_eq!(waiting.wanted_ms(), LEAST_MS);
        assert!(waiting.values.len() <= values(LEAST_MS + 20));
    }

    #[test]
    fn an_uneven_line_gets_more_delay_until_it_is_smooth() {
        // After two good seconds, every second a piece (and all behind it) is
        // 150 ms late.
        let late = |n: u32| match n {
            0..100 => 30,
            _ => 30 + 150_u32.saturating_sub((n % 50) * PIECE_MS),
        };
        let (waiting, _) = play(1500, late);
        assert!(
            (1..=5).contains(&waiting.gaps),
            "{} gaps, {} ms",
            waiting.gaps,
            waiting.wanted_ms()
        );
        assert!(
            (LEAST_MS + 1..=220).contains(&waiting.wanted_ms()),
            "{} gaps, {} ms",
            waiting.gaps,
            waiting.wanted_ms()
        );
    }

    #[test]
    fn a_line_that_stood_still_does_not_stay_behind() {
        // Nothing for two seconds, then everything at once.
        let late = |n: u32| {
            if (100..200).contains(&n) {
                (200 - n) * PIECE_MS + 30
            } else {
                30
            }
        };
        let (waiting, _) = play(1000, late);
        assert!(waiting.left_out >= 1);
        let ms = waiting.values.len() * 1000 / CHANNELS / RATE as usize;
        assert!(ms <= 200, "still {ms} ms behind");
    }

    #[test]
    fn a_silent_computer_is_not_a_slow_line() {
        let mut waiting = Waiting::default();
        let mut out = vec![0; TEN_MS];
        let mut at = 0;
        for _ in 0..5 {
            for _ in 0..10 {
                waiting.add(&vec![1000; PIECE], at);
                at += PIECE_MS;
            }
            while waiting.next(&mut out) || !waiting.is_quiet() {}
            at += 5000;
        }
        assert_eq!((waiting.gaps, waiting.wanted_ms()), (0, LEAST_MS));
    }

    #[test]
    fn a_piece_left_out_makes_no_click() {
        let mut waiting = Waiting::default();
        // A slow ramp: neighbours never differ by much.
        let ramp: Vec<i16> = (0..PIECE * 4)
            .map(|i| i16::try_from(i / CHANNELS).unwrap_or(0))
            .collect();
        waiting.values.extend(ramp);
        waiting.leave_out_a_piece();
        assert_eq!(waiting.values.len(), PIECE * 3);
        let left: Vec<i16> = waiting.values.iter().step_by(CHANNELS).copied().collect();
        assert!(left.windows(2).all(|w| w[0].abs_diff(w[1]) <= 6));
    }
}
