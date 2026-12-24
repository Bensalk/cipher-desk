//! Reading the screen ahead (video level only): while one picture is being
//! encoded, a helper thread already reads the next one, so reading and
//! encoding overlap instead of taking turns. When asked, the helper also
//! turns the picture into the encoder's colours, in the time the picture
//! would otherwise only wait for its turn.
//!
//! The capture thread asks with [`Ahead::take`]; the helper runs
//! [`Ahead::run`] and gets one picture each time one is wanted: as soon as
//! the screen changes, or the word that it did not. So a new picture is never
//! left waiting for a fixed rest to end, and a still screen is not read again
//! and again. A picture read too long ago is never used: a fresh one is read
//! instead.

use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::frames::{Frame, NewShot, Shot};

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

/// What the helper found.
pub(crate) struct Read {
    /// `None`: the screen did not change.
    pub(crate) picture: anyhow::Result<Option<NewShot>>,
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
    /// ... which may stay on the graphics chip.
    on_chip: bool,
    /// The helper gave a picture before and it was used: the next one may
    /// wait for a change. Otherwise the capture thread has nothing to go on,
    /// or missed a picture, and needs the screen as it is now.
    follows: bool,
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
    /// The helper's loop: gets one picture with `read` each time one is
    /// wanted, until [`Self::stop`]. `read` is told whether to wait for a
    /// change (else the screen as it is now is needed) and whether the
    /// picture may stay on the graphics chip, and returns `None`
    /// when the screen source is gone; the helper then ends.
    pub(crate) fn run(
        &self,
        mut read: impl FnMut(bool, bool) -> Option<anyhow::Result<Option<NewShot>>>,
    ) {
        loop {
            let (with_colours, on_chip, follows) = {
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
                (s.with_colours, s.on_chip, s.follows)
            };
            let picture = read(follows, on_chip);
            let at = Instant::now();
            let colours = match &picture {
                Some(Ok(Some(new))) if with_colours => match &new.shot {
                    Shot::Memory(frame) => Colours::of(frame),
                    // The chip starts on them now and the picture keeps them
                    // (on an error the encoder asks again, and handles it).
                    Shot::Chip(picture) => {
                        let _ = picture.colours();
                        None
                    }
                },
                _ => None,
            };
            let Ok(mut s) = self.slot.lock() else {
                return;
            };
            s.reading = false;
            match picture {
                Some(picture) => {
                    s.picture = Some(Read {
                        picture,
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
    /// colours. `on_chip`: they may stay on the graphics chip.
    pub(crate) fn take(
        &self,
        max_age: Duration,
        with_colours: bool,
        on_chip: bool,
    ) -> Option<Read> {
        let deadline = Instant::now() + TAKE_WAIT;
        let mut s = self.slot.lock().ok()?;
        s.with_colours = with_colours;
        s.on_chip = on_chip;
        loop {
            if s.stop {
                return None;
            }
            if let Some(read) = s.picture.take() {
                let fresh = read.at.elapsed() <= max_age;
                s.follows = fresh && read.picture.is_ok();
                if fresh {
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
            s.follows = false;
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

    fn picture(v: u8) -> Option<anyhow::Result<Option<NewShot>>> {
        Some(Ok(Some(NewShot {
            shot: Shot::Memory(Frame {
                width: 2,
                height: 1,
                bgra: vec![v; 8],
            }),
            took: Duration::ZERO,
        })))
    }

    /// The picture's number, or `None` when the screen did not change.
    fn number(read: Read) -> Option<u8> {
        read.picture
            .unwrap()
            .map(|p| p.shot.into_frame().unwrap().bgra[0])
    }

    const LONG: Duration = Duration::from_secs(5);

    #[test]
    fn the_next_picture_is_read_while_the_last_one_is_used() {
        let ahead = Ahead::default();
        let counter = AtomicU8::new(0);
        std::thread::scope(|scope| {
            scope.spawn(|| ahead.run(|_, _| picture(counter.fetch_add(1, Ordering::SeqCst))));
            assert_eq!(number(ahead.take(LONG, false, false).unwrap()), Some(0));
            // The helper reads the next one without being asked again.
            let start = Instant::now();
            while counter.load(Ordering::SeqCst) < 2 {
                assert!(start.elapsed() < LONG);
                std::thread::yield_now();
            }
            assert_eq!(number(ahead.take(LONG, false, false).unwrap()), Some(1));
            ahead.stop();
        });
    }

    #[test]
    fn an_old_picture_is_not_used_and_the_next_does_not_wait_for_a_change() {
        let ahead = Ahead::default();
        let counter = AtomicU8::new(0);
        let asked = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            scope.spawn(|| {
                ahead.run(|follows, _| {
                    asked.lock().unwrap().push(follows);
                    picture(counter.fetch_add(1, Ordering::SeqCst))
                });
            });
            let _ = ahead.take(LONG, false, false).unwrap();
            std::thread::sleep(Duration::from_millis(60));
            // The picture read ahead is now too old: a fresh one is read, and
            // whether or not the screen changed since, or that would be lost.
            let fresh = ahead.take(Duration::from_millis(30), false, false).unwrap();
            assert!(number(fresh).unwrap() >= 2);
            ahead.stop();
        });
        assert_eq!(asked.lock().unwrap()[..3], [false, true, false]);
    }

    /// A screen that changes now and then: every change arrives, soon after
    /// it happened, and in between comes the word that nothing changed.
    #[test]
    fn a_change_arrives_at_once_and_none_is_lost() {
        let ahead = Ahead::default();
        // The screen's picture number and when it last changed.
        let screen = Mutex::new((0u8, Instant::now()));
        let changed = Condvar::new();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut given = 0;
                ahead.run(|follows, _| {
                    let s = screen.lock().unwrap();
                    let s = if follows {
                        changed
                            .wait_timeout_while(s, Duration::from_millis(33), |s| s.0 == given)
                            .unwrap()
                            .0
                    } else {
                        s
                    };
                    if follows && s.0 == given {
                        return Some(Ok(None));
                    }
                    given = s.0;
                    picture(given)
                });
            });
            assert_eq!(number(ahead.take(LONG, false, false).unwrap()), Some(0));
            scope.spawn(|| {
                for n in 1..=10 {
                    std::thread::sleep(Duration::from_millis(70));
                    *screen.lock().unwrap() = (n, Instant::now());
                    changed.notify_all();
                }
            });
            let (mut seen, mut unchanged, mut late) = (0, 0, Vec::new());
            while seen < 10 {
                match number(ahead.take(LONG, false, false).unwrap()) {
                    Some(n) => {
                        assert_eq!(n, seen + 1, "a change was lost");
                        seen = n;
                        late.push(screen.lock().unwrap().1.elapsed());
                    }
                    None => unchanged += 1,
                }
            }
            ahead.stop();
            assert!(unchanged >= 10, "{unchanged}");
            // The middle one, so a busy test computer does not matter.
            late.sort();
            assert!(late[5] < Duration::from_millis(15), "{late:?}");
        });
    }

    #[test]
    fn a_stopped_helper_gives_nothing() {
        let ahead = Ahead::default();
        std::thread::scope(|scope| {
            scope.spawn(|| ahead.run(|_, _| None));
            assert!(ahead.take(LONG, false, false).is_none());
        });
    }

    #[test]
    fn pausing_drops_the_picture_read_ahead() {
        let ahead = Ahead::default();
        std::thread::scope(|scope| {
            scope.spawn(|| ahead.run(|_, _| picture(7)));
            let _ = ahead.take(LONG, false, false).unwrap();
            let start = Instant::now();
            while ahead.slot.lock().unwrap().picture.is_none() {
                assert!(start.elapsed() < LONG);
                std::thread::yield_now();
            }
            ahead.pause();
            let slot = ahead.slot.lock().unwrap();
            assert!(slot.picture.is_none());
            assert!(!slot.follows, "a change may have been missed");
            drop(slot);
            ahead.stop();
        });
    }

    #[test]
    fn colours_come_with_the_picture_they_were_made_from() {
        let ahead = Ahead::default();
        let counter = AtomicU8::new(0);
        std::thread::scope(|scope| {
            scope.spawn(|| ahead.run(|_, _| picture(counter.fetch_add(40, Ordering::SeqCst))));
            // Asked for before anything was read: every picture has them.
            for _ in 0..5 {
                let read = ahead.take(LONG, true, false).unwrap();
                let frame = read.picture.unwrap().unwrap().shot.into_frame().unwrap();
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
            let _ = ahead.take(LONG, false, false).unwrap();
            let plain = ahead.take(LONG, false, false).unwrap();
            assert!(plain.colours.is_none());
            ahead.stop();
        });
    }
}
