//! The shared computer's side: records what it plays, never a microphone.

use std::time::{Duration, Instant};

use crate::codec::Packer;
use crate::{SoundError, PIECE, PIECE_MS};

/// Records what the computer plays.
pub trait Recorder: Send {
    /// Adds what was played since the last call (both channels in turn).
    /// Nothing is added while nothing plays.
    fn read(&mut self, to: &mut Vec<i16>) -> Result<(), SoundError>;
}

/// Opens the recording of this computer's own output.
pub fn open() -> Result<Box<dyn Recorder>, SoundError> {
    #[cfg(windows)]
    return Ok(Box::new(crate::win::Loopback::open()?));
    #[cfg(not(windows))]
    Err(SoundError::NoDevice)
}

/// Good for music ...
pub const USUAL_BITS: u32 = 96_000;
/// ... and still fine, on a line that is behind.
pub const FEWER_BITS: u32 = 48_000;

/// After this much silence nothing is sent any more.
const SILENT_PIECES: u32 = 15;
/// More than this never waits: a computer that is too busy to keep up leaves
/// out the oldest, so the sound doesn't fall behind the picture.
const MOST_WAITING: usize = 15 * PIECE;
/// The last bit before a silence is sent after this long.
const REMAINS: Duration = Duration::from_millis(60);

/// Turns what was recorded into packed pieces.
pub struct Pieces {
    packer: Packer,
    recorded: Vec<i16>,
    silent: u32,
    started: Instant,
    /// When the next piece was recorded, in milliseconds since `started`.
    at: u32,
    last_new: Instant,
}

impl Pieces {
    pub fn new() -> Result<Self, SoundError> {
        let now = Instant::now();
        Ok(Self {
            packer: Packer::new(USUAL_BITS)?,
            recorded: Vec::new(),
            silent: SILENT_PIECES,
            started: now,
            at: 0,
            last_new: now,
        })
    }

    pub fn set_bits(&mut self, bits: u32) -> Result<(), SoundError> {
        self.packer.set_bits(bits)
    }

    #[must_use]
    pub fn bits(&self) -> u32 {
        self.packer.bits()
    }

    /// Where a [`Recorder`] puts what it recorded.
    pub fn recorded(&mut self) -> &mut Vec<i16> {
        &mut self.recorded
    }

    /// The pieces that are complete now, each with the time it was recorded
    /// (milliseconds). Silence is left out.
    pub fn take(&mut self, now: Instant) -> Result<Vec<(Vec<u8>, u32)>, SoundError> {
        #[allow(clippy::cast_possible_truncation)]
        let clock = now.saturating_duration_since(self.started).as_millis() as u32;
        if self.recorded.len() >= PIECE {
            self.last_new = now;
        } else if !self.recorded.is_empty() && now.duration_since(self.last_new) > REMAINS {
            // The computer stopped playing in the middle of a piece.
            self.recorded.resize(PIECE, 0);
        }
        // After a pause the time goes on from the clock.
        #[allow(clippy::cast_possible_truncation)]
        let waiting = (self.recorded.len() / PIECE) as u32 * PIECE_MS;
        if clock.saturating_sub(self.at) > waiting + 200 {
            self.at = clock.saturating_sub(waiting);
        }
        let too_many = self.recorded.len().saturating_sub(MOST_WAITING);
        if too_many > 0 {
            let pieces = too_many.div_ceil(PIECE);
            self.recorded.drain(..pieces * PIECE);
            #[allow(clippy::cast_possible_truncation)]
            let ms = pieces as u32 * PIECE_MS;
            self.at = self.at.wrapping_add(ms);
        }
        let whole = self.recorded.len() / PIECE * PIECE;
        let mut out = Vec::new();
        for piece in self.recorded[..whole].chunks_exact(PIECE) {
            let at = self.at;
            self.at = at.wrapping_add(PIECE_MS);
            if piece.iter().all(|v| v.unsigned_abs() <= 1) {
                self.silent = self.silent.saturating_add(1);
                if self.silent > SILENT_PIECES {
                    continue;
                }
            } else {
                self.silent = 0;
            }
            out.push((self.packer.pack(piece)?, at));
        }
        self.recorded.drain(..whole);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn only_sound_is_sent_and_its_times_follow_each_other() {
        let mut pieces = Pieces::new().unwrap();
        let start = Instant::now();
        let ms = |n: u32| start + Duration::from_millis(n.into());
        // Silence first: nothing.
        pieces.recorded().extend(vec![0; PIECE * 4]);
        assert!(pieces.take(ms(80)).unwrap().is_empty());
        // Sound in odd amounts.
        let mut got = Vec::new();
        for n in 0..100_u32 {
            pieces.recorded().extend(vec![5000; 882]);
            got.extend(pieces.take(ms(80 + n * 9)).unwrap());
        }
        assert_eq!(got.len(), 88_200 / PIECE);
        assert!(got.windows(2).all(|w| w[1].1 - w[0].1 == PIECE_MS));
        // Then silence: a little of it, then nothing.
        let mut after = 0;
        for n in 0..50 {
            pieces.recorded().extend(vec![0; PIECE]);
            after += pieces.take(ms(1000 + n * 20)).unwrap().len();
        }
        assert!((14..=17).contains(&after), "{after}");
        // Sound again much later: its time says so.
        pieces.recorded().extend(vec![5000; PIECE]);
        let later = pieces.take(ms(60_000)).unwrap();
        assert!(later[0].1 > got.last().unwrap().1 + 1000);
    }

    #[test]
    fn a_computer_that_cannot_keep_up_leaves_out_the_oldest() {
        let mut pieces = Pieces::new().unwrap();
        let start = Instant::now();
        pieces.recorded().extend(vec![5000; PIECE]);
        let before = pieces.take(start).unwrap()[0].1;
        pieces.recorded().extend(vec![5000; PIECE * 100]);
        let got = pieces.take(start + Duration::from_secs(2)).unwrap();
        assert_eq!(got.len(), 15);
        assert!(got[0].1 >= before + 1600, "{}", got[0].1);
    }

    #[test]
    fn the_last_bit_is_not_kept_back() {
        let mut pieces = Pieces::new().unwrap();
        let start = Instant::now();
        pieces.recorded().extend(vec![5000; PIECE + 200]);
        assert_eq!(pieces.take(start).unwrap().len(), 1);
        assert!(pieces
            .take(start + Duration::from_millis(20))
            .unwrap()
            .is_empty());
        let end = pieces.take(start + Duration::from_millis(100)).unwrap();
        assert_eq!(end.len(), 1);
    }
}
