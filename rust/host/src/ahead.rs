//! Reading the screen ahead (video level only): while one picture is being
//! encoded, a helper thread already reads the next one, so reading and
//! encoding overlap instead of taking turns.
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

/// One picture read by the helper.
pub(crate) struct Read {
    pub(crate) frame: anyhow::Result<Frame>,
    /// How long reading it took.
    pub(crate) took: Duration,
    /// When it was read.
    at: Instant,
}

#[derive(Default)]
struct Slot {
    /// The capture thread wants a picture.
    wanted: bool,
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
            {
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
            }
            let started = Instant::now();
            let frame = read();
            let Ok(mut s) = self.slot.lock() else {
                return;
            };
            s.reading = false;
            match frame {
                Some(frame) => {
                    s.picture = Some(Read {
                        frame,
                        took: started.elapsed(),
                        at: Instant::now(),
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
    pub(crate) fn take(&self, max_age: Duration) -> Option<Read> {
        let deadline = Instant::now() + TAKE_WAIT;
        let mut s = self.slot.lock().ok()?;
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
            let first = ahead.take(Duration::from_secs(5)).unwrap();
            assert_eq!(first.frame.unwrap().bgra[0], 0);
            // The helper reads the next one without being asked again.
            let start = Instant::now();
            while counter.load(Ordering::SeqCst) < 2 {
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::yield_now();
            }
            let second = ahead.take(Duration::from_secs(5)).unwrap();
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
            let _ = ahead.take(Duration::from_secs(5)).unwrap();
            std::thread::sleep(Duration::from_millis(60));
            // The picture read ahead is now too old: a fresh one is read.
            let fresh = ahead.take(Duration::from_millis(30)).unwrap();
            assert!(fresh.frame.unwrap().bgra[0] >= 2);
            ahead.stop();
        });
    }

    #[test]
    fn a_stopped_helper_gives_nothing() {
        let ahead = Ahead::default();
        std::thread::scope(|scope| {
            scope.spawn(|| ahead.run(|| None));
            assert!(ahead.take(Duration::from_secs(5)).is_none());
        });
    }

    #[test]
    fn pausing_drops_the_picture_read_ahead() {
        let ahead = Ahead::default();
        std::thread::scope(|scope| {
            scope.spawn(|| ahead.run(|| Some(Ok(picture(7)))));
            let _ = ahead.take(Duration::from_secs(5)).unwrap();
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
}
