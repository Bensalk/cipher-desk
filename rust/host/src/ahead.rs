//! Reading the screen ahead (video level only): while one picture is being
//! encoded, a helper thread already reads the next one, so reading and
//! encoding overlap instead of taking turns. When asked, the helper also
//! turns the picture into the encoder's colours, in the time the picture
//! would otherwise only wait for its turn.
//!
//! The capture thread asks with [`Ahead::take`]; the helper runs
//! [`Ahead::run`] and reads one picture each time one is wanted. A picture
//! read too long ago is never used: a fresh one is read instead.

use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::frames::Frame;

/// How long [`Ahead::take`] waits for the helper before the capture thread
/// reads the screen itself.
const TAKE_WAIT: Duration = Duration::from_secs(1);

/// A picture in the encoder's colours. Its memory is used again for a later
/// picture once it is dropped.
pub(crate) struct Colours {
    pub(crate) nv12: Vec<u8>,
    /// Size of the screen picture it was made from.
    pub(crate) size: (u16, u16),
    /// How long making it took.
    pub(crate) took: Duration,
}

/// Memory of dropped [`Colours`]: one waits, one is encoded.
static SPARE: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());
const MAX_SPARE: usize = 2;

impl Colours {
    pub(crate) fn of(frame: &Frame) -> Option<Self> {
        let started = Instant::now();
        let mut nv12 = SPARE
            .lock()
            .ok()
            .and_then(|mut s| s.pop())
            .unwrap_or_default();
        rdpv_media::encoder_colours(&frame.bgra, frame.width, frame.height, &mut nv12).then(|| {
            Self {
                nv12,
                size: (frame.width, frame.height),
                took: started.elapsed(),
            }
        })
    }
}

impl Drop for Colours {
    fn drop(&mut self) {
        if let Ok(mut spare) = SPARE.lock() {
            if spare.len() < MAX_SPARE {
                spare.push(std::mem::take(&mut self.nv12));
            }
        }
    }
}

/// One picture read by the helper.
pub(crate) struct Read {
    pub(crate) frame: anyhow::Result<Frame>,
    /// How long reading it took.
    pub(crate) took: Duration,
    /// The same picture in the encoder's colours, when that was asked for.
    pub(crate) colours: Option<Colours>,
    /// When it was read.
    at: Instant,
}

#[derive(Default)]
struct Slot {
    /// The capture thread wants a picture.
    wanted: bool,
    /// ... and also in the encoder's colours.
    with_colours: bool,
    /// The helper is reading one now.
    reading: bool,
    picture: Option<Read>,
    stop: bool,
}

#[derive(Default)]
pub(crate) struct Ahead {
    slot: Mutex<Slot>,
    changed: Condvar,
}

impl Ahead {
    /// The helper's loop: reads one picture with `read` each time one is
    /// wanted, until [`Self::stop`]. `read` returns `None` when the screen
    /// source is gone; the helper then ends.
    pub(crate) fn run(&self, mut read: impl FnMut() -> Option<anyhow::Result<Frame>>) {
        loop {
            let with_colours = {
                let Ok(mut s) = self.slot.lock() else {
                    return;
                };
                while !s.wanted && !s.stop {
                    s = match self.changed.wait(s) {
                        Ok(s) => s,
                        Err(_) => return,
                    };
                }
                if s.stop {
                    return;
                }
                s.wanted = false;
                s.reading = true;
                s.with_colours
            };
            let started = Instant::now();
            let frame = read();
            let (took, at) = (started.elapsed(), Instant::now());
            let colours = match &frame {
                Some(Ok(frame)) if with_colours => Colours::of(frame),
                _ => None,
            };
            let Ok(mut s) = self.slot.lock() else {
                return;
            };
            s.reading = false;
            match frame {
                Some(frame) => {
                    s.picture = Some(Read {
                        frame,
                        took,
                        colours,
                        at,
                    });
                    self.changed.notify_all();
                }
                None => {
                    s.stop = true;
                    self.changed.notify_all();
                    return;
                }
            }
        }
    }

    /// A picture read at most `max_age` ago; asks for the next one straight
    /// away. Waits for the helper when it has none yet. `None` when the
    /// helper stopped or took too long: the caller reads the screen itself.
    /// `with_colours`: pictures read from now on also come in the encoder's
    /// colours.
    pub(crate) fn take(&self, max_age: Duration, with_colours: bool) -> Option<Read> {
        let deadline = Instant::now() + TAKE_WAIT;
        let mut s = self.slot.lock().ok()?;
        s.with_colours = with_colours;
        loop {
            if s.stop {
                return None;
            }
            if let Some(read) = s.picture.take() {
                if read.at.elapsed() <= max_age {
                    s.wanted = true;
                    self.changed.notify_all();
                    return Some(read);
                }
            }
            if !s.wanted && !s.reading {
                s.wanted = true;
                self.changed.notify_all();
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            s = self.changed.wait_timeout(s, left).ok()?.0;
        }
    }

    /// Stops reading ahead (video paused): drops a picture read already.
    pub(crate) fn pause(&self) {
        if let Ok(mut s) = self.slot.lock() {
            s.wanted = false;
            s.picture = None;
        }
    }

    /// Ends the helper.
    pub(crate) fn stop(&self) {
        if let Ok(mut s) = self.slot.lock() {
            s.stop = true;
        }
        self.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use std::sync::atomic::{AtomicU8, Ordering};

    fn picture(v: u8) -> Frame {
        Frame {
            width: 2,
            height: 1,
            bgra: vec![v; 8],
        }
    }

    #[test]
    fn the_next_picture_is_read_while_the_last_one_is_used() {
        let ahead = Ahead::default();
        let counter = AtomicU8::new(0);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                ahead.run(|| Some(Ok(picture(counter.fetch_add(1, Ordering::SeqCst)))));
            });
            let first = ahead.take(Duration::from_secs(5), false).unwrap();
            assert_eq!(first.frame.unwrap().bgra[0], 0);
            // The helper reads the next one without being asked again.
            let start = Instant::now();
            while counter.load(Ordering::SeqCst) < 2 {
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::yield_now();
            }
            let second = ahead.take(Duration::from_secs(5), false).unwrap();
            assert_eq!(second.frame.unwrap().bgra[0], 1);
            ahead.stop();
        });
    }

    #[test]
    fn an_old_picture_is_not_used() {
        let ahead = Ahead::default();
        let counter = AtomicU8::new(0);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                ahead.run(|| Some(Ok(picture(counter.fetch_add(1, Ordering::SeqCst)))));
            });
            let _ = ahead.take(Duration::from_secs(5), false).unwrap();
            std::thread::sleep(Duration::from_millis(60));
            // The picture read ahead is now too old: a fresh one is read.
            let fresh = ahead.take(Duration::from_millis(30), false).unwrap();
            assert!(fresh.frame.unwrap().bgra[0] >= 2);
            ahead.stop();
        });
    }

    #[test]
    fn a_stopped_helper_gives_nothing() {
        let ahead = Ahead::default();
        std::thread::scope(|scope| {
            scope.spawn(|| ahead.run(|| None));
            assert!(ahead.take(Duration::from_secs(5), false).is_none());
        });
    }

    #[test]
    fn pausing_drops_the_picture_read_ahead() {
        let ahead = Ahead::default();
        std::thread::scope(|scope| {
            scope.spawn(|| ahead.run(|| Some(Ok(picture(7)))));
            let _ = ahead.take(Duration::from_secs(5), false).unwrap();
            let start = Instant::now();
            while ahead.slot.lock().unwrap().picture.is_none() {
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::yield_now();
            }
            ahead.pause();
            assert!(ahead.slot.lock().unwrap().picture.is_none());
            ahead.stop();
        });
    }

    #[test]
    fn colours_come_with_the_picture_they_were_made_from() {
        let ahead = Ahead::default();
        let counter = AtomicU8::new(0);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                ahead.run(|| Some(Ok(picture(counter.fetch_add(40, Ordering::SeqCst)))));
            });
            // Asked for before anything was read: every picture has them.
            for _ in 0..5 {
                let read = ahead.take(Duration::from_secs(5), true).unwrap();
                let frame = read.frame.unwrap();
                let colours = read.colours.as_ref().unwrap();
                let mut expected = Vec::new();
                assert!(rdpv_media::encoder_colours(
                    &frame.bgra,
                    frame.width,
                    frame.height,
                    &mut expected
                ));
                assert_eq!(colours.size, (frame.width, frame.height));
                assert_eq!(colours.nv12, expected);
            }
            // Not asked for any more: after the one read already, none.
            let _ = ahead.take(Duration::from_secs(5), false).unwrap();
            let plain = ahead.take(Duration::from_secs(5), false).unwrap();
            assert!(plain.colours.is_none());
            ahead.stop();
        });
    }
}
