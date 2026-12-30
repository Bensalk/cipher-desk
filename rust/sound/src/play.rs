//! The viewer's side: plays what the shared computer sends.

use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::codec::Unpacker;
use crate::waiting::Waiting;
use crate::{SoundError, CHANNELS, RATE};

/// A loudspeaker (or headphones) that is open.
pub trait Output {
    /// Waits until the device takes more, at most a moment, and lets `next`
    /// fill what it takes.
    fn feed(&mut self, next: &mut dyn FnMut(&mut [i16])) -> Result<(), SoundError>;
}

/// Opens this device's sound output.
pub type Open = dyn Fn() -> Result<Box<dyn Output>, SoundError> + Send + Sync;

/// The device is closed after this long without sound.
const REST: Duration = Duration::from_secs(3);
/// A device that could not be opened (or broke) is tried again after this.
const AGAIN: Duration = Duration::from_secs(2);
/// An output that broke sooner than this may do so every time.
const SOON: Duration = Duration::from_secs(5);
/// Pieces that may wait for the player's thread.
const QUEUE: usize = 100;

/// One packed piece, and when it was recorded (milliseconds).
type Packed = (Vec<u8>, u32);

/// Plays pieces on a thread of its own, so nothing else ever waits for the
/// sound. Dropping it ends the thread.
pub struct Player {
    pieces: SyncSender<Packed>,
}

impl Player {
    /// A player for this device's own output. `None`: it has none that this
    /// app can use.
    #[must_use]
    pub fn new() -> Option<Self> {
        #[cfg(windows)]
        let open: Arc<Open> = Arc::new(|| Ok(Box::new(crate::win::Speaker::open()?)));
        #[cfg(target_os = "android")]
        let open: Arc<Open> = Arc::new(|| Ok(Box::new(crate::android::Speaker::open()?)));
        #[cfg(any(windows, target_os = "android"))]
        return Self::on(open);
        #[cfg(not(any(windows, target_os = "android")))]
        None
    }

    /// A player for another output (tests).
    #[must_use]
    pub fn on(open: Arc<Open>) -> Option<Self> {
        let (pieces, arrived) = std::sync::mpsc::sync_channel(QUEUE);
        std::thread::Builder::new()
            .name("cipher-desk-sound".into())
            .spawn(move || run(&arrived, &*open))
            .map_err(|e| tracing::warn!(error = %e, "sound: no thread"))
            .ok()?;
        Some(Self { pieces })
    }

    /// Plays this piece after the ones before it. Never waits.
    pub fn play(&self, packed: Vec<u8>, at: u32) {
        match self.pieces.try_send((packed, at)) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
            Err(TrySendError::Full(_)) => tracing::debug!("sound: the player is behind"),
        }
    }
}

fn run(arrived: &Receiver<Packed>, open: &Open) {
    let mut again: Option<Instant> = None;
    let mut broke_soon = 0_u32;
    loop {
        // Nothing plays: wait for sound, with the device closed.
        let Ok(first) = arrived.recv() else { return };
        if again.is_some_and(|t| Instant::now() < t) {
            continue;
        }
        let mut speaker = match open() {
            Ok(speaker) => speaker,
            Err(e) => {
                if again.is_none() {
                    tracing::warn!(error = %e, "sound: can't be played");
                }
                again = Some(Instant::now() + AGAIN);
                continue;
            }
        };
        let begin = Instant::now();
        match session(first, arrived, &mut *speaker) {
            Ok(true) => {
                again = None;
                broke_soon = 0;
            }
            Ok(false) => return,
            Err(e) => {
                // (Headphones pulled out: the next one is opened at once.)
                tracing::info!(error = %e, "sound: the output is gone, looking for another one");
                // One that breaks again and again gets a pause.
                broke_soon = if begin.elapsed() < SOON {
                    broke_soon + 1
                } else {
                    0
                };
                again = (broke_soon > 1).then(|| Instant::now() + AGAIN);
            }
        }
    }
}

/// Plays until it was quiet for a while (true) or the player is dropped
/// (false).
fn session(
    first: Packed,
    arrived: &Receiver<Packed>,
    speaker: &mut dyn Output,
) -> Result<bool, SoundError> {
    let mut unpacker = Unpacker::new()?;
    let mut waiting = Waiting::default();
    let mut stats = Stats::default();
    tracing::info!("sound: playing");
    let mut take = |(packed, at): Packed, waiting: &mut Waiting, stats: &mut Stats| {
        stats.pieces += 1;
        stats.bytes += packed.len();
        match unpacker.unpack(&packed) {
            Ok(piece) => waiting.add(&piece, at),
            Err(_) => stats.damaged += 1,
        }
    };
    take(first, &mut waiting, &mut stats);
    let mut heard = Instant::now();
    let goes_on = loop {
        // (Feeding the device sets the pace.)
        let gone = loop {
            match arrived.recv_timeout(Duration::ZERO) {
                Ok(piece) => take(piece, &mut waiting, &mut stats),
                Err(RecvTimeoutError::Timeout) => break false,
                Err(RecvTimeoutError::Disconnected) => break true,
            }
        };
        if gone && waiting.is_quiet() {
            break false;
        }
        let mut sound = false;
        speaker.feed(&mut |out| sound |= waiting.next(out))?;
        if sound {
            heard = Instant::now();
        } else if gone {
            break false;
        } else if heard.elapsed() > REST {
            break true;
        }
        stats.log_each_minute(&waiting);
    };
    stats.log(&waiting);
    Ok(goes_on)
}

/// For the log: numbers only.
struct Stats {
    since: Instant,
    pieces: u32,
    bytes: usize,
    damaged: u32,
    gaps_before: u32,
    left_out_before: u32,
}

impl Default for Stats {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            pieces: 0,
            bytes: 0,
            damaged: 0,
            gaps_before: 0,
            left_out_before: 0,
        }
    }
}

impl Stats {
    fn log_each_minute(&mut self, waiting: &Waiting) {
        if self.since.elapsed() >= Duration::from_secs(60) {
            self.log(waiting);
            *self = Self {
                gaps_before: waiting.gaps,
                left_out_before: waiting.left_out,
                ..Self::default()
            };
        }
    }

    fn log(&self, waiting: &Waiting) {
        let ms = self.since.elapsed().as_millis().max(1);
        tracing::info!(
            "sound, last {} s: {} pieces, {} kbit/s, {} gaps, {} times shortened, {} damaged, kept waiting {} ms",
            ms / 1000,
            self.pieces,
            self.bytes as u128 * 8 / ms,
            waiting.gaps - self.gaps_before,
            waiting.left_out - self.left_out_before,
            self.damaged,
            waiting.wanted_ms(),
        );
    }
}

/// Values the device takes in `ms` milliseconds.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) const fn values_in(ms: u32) -> usize {
    (RATE / 1000 * ms) as usize * CHANNELS
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Mutex;

    use super::*;
    use crate::codec::Packer;
    use crate::{PIECE, PIECE_MS};

    /// Takes 10 ms every 2 ms and keeps what it got.
    struct Tape {
        kept: Arc<Mutex<Vec<i16>>>,
        breaks_after: Option<u32>,
    }

    impl Output for Tape {
        fn feed(&mut self, next: &mut dyn FnMut(&mut [i16])) -> Result<(), SoundError> {
            std::thread::sleep(Duration::from_millis(2));
            if let Some(left) = &mut self.breaks_after {
                *left = left.checked_sub(1).ok_or(SoundError::NoDevice)?;
            }
            let mut out = vec![0; PIECE / 2];
            next(&mut out);
            self.kept.lock().unwrap().extend(out);
            Ok(())
        }
    }

    fn loud(kept: &Mutex<Vec<i16>>) -> usize {
        let kept = kept.lock().unwrap();
        kept.iter().filter(|v| v.unsigned_abs() > 100).count()
    }

    fn wait_for(what: impl Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(20);
        while !what() {
            assert!(Instant::now() < until, "nothing played");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn plays_what_arrives_also_when_the_output_changes() {
        let kept = Arc::new(Mutex::new(Vec::new()));
        let opened = Arc::new(AtomicU32::new(0));
        let (tape, count) = (Arc::clone(&kept), Arc::clone(&opened));
        let player = Player::on(Arc::new(move || {
            // The first output breaks after a moment.
            let first = count.fetch_add(1, Ordering::SeqCst) == 0;
            Ok(Box::new(Tape {
                kept: Arc::clone(&tape),
                breaks_after: first.then_some(40),
            }))
        }))
        .unwrap();
        assert_eq!(opened.load(Ordering::SeqCst), 0, "opened without sound");
        let mut packer = Packer::new(96_000).unwrap();
        let piece: Vec<i16> = (0..PIECE)
            .map(|i| if (i / 100) % 2 == 0 { 8000 } else { -8000 })
            .collect();
        let mut at = 0;
        let mut send = |n| {
            for _ in 0..n {
                player.play(packer.pack(&piece).unwrap(), at);
                at += PIECE_MS;
                std::thread::sleep(Duration::from_millis(4));
            }
        };
        send(10);
        wait_for(|| loud(&kept) > PIECE * 3);
        // Damaged pieces are passed over.
        player.play(vec![0xFF; 40], 0);
        send(60);
        wait_for(|| opened.load(Ordering::SeqCst) == 2);
        kept.lock().unwrap().clear();
        send(20);
        wait_for(|| loud(&kept) > PIECE * 5);
    }

    #[test]
    fn an_output_that_always_breaks_is_not_opened_all_the_time() {
        let opened = Arc::new(AtomicU32::new(0));
        let count = Arc::clone(&opened);
        let player = Player::on(Arc::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(Tape {
                kept: Arc::default(),
                breaks_after: Some(0),
            }))
        }))
        .unwrap();
        for n in 0..200 {
            player.play(vec![1, 2, 3], n);
            std::thread::sleep(Duration::from_millis(3));
        }
        assert_eq!(opened.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_missing_output_is_no_fault() {
        let player = Player::on(Arc::new(|| Err(SoundError::NoDevice))).unwrap();
        for n in 0..500 {
            player.play(vec![1, 2, 3], n);
        }
    }
}
