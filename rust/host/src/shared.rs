//! One screen for several viewers: the one who controls this computer and one
//! who only watches.
//!
//! Windows gives a program the graphics chip's screen capture only once, and
//! reading the screen twice would be wasted work. So everybody reads through a
//! [`View`] of the same [`Screen`]: a picture one of them read is kept for the
//! others, who take it instead of reading again. A watcher waits for the
//! pictures of the viewer in control and only reads the screen itself while
//! that one doesn't. With a single viewer nothing is kept and nothing changes.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::frames::{Frame, FrameSource, Grab, NewPicture, NewShot, Shot};
use crate::pointer::PointerSource;

/// The view of the viewer in control; all others only watch.
const IN_CONTROL: usize = 0;
/// Views there can be: the one in control and one for each door.
const VIEWS: usize = 1 + crate::DOORS;
/// The viewer in control asked for a picture this recently: it will go on.
const READS_ON: Duration = Duration::from_millis(100);

/// The newest picture, and who looks.
#[derive(Default)]
struct Board {
    size: Option<(u16, u16)>,
    /// Counts the new pictures read by anybody (from 0 when nobody looked).
    count: u64,
    /// The newest one, kept only while several look.
    newest: Option<Shot>,
    looks: [bool; VIEWS],
    /// Whether the pointer belongs in the picture, as each view wants it.
    pointer: [bool; VIEWS],
    /// When the viewer in control asked last, and whether it is reading now.
    asked: Option<Instant>,
    reading: bool,
}

impl Board {
    fn others(&self, me: usize) -> bool {
        (0..VIEWS).any(|v| v != me && self.looks[v])
    }

    /// The viewer in control reads the screen, so a watcher needn't.
    fn is_read(&self) -> bool {
        self.looks[IN_CONTROL]
            && (self.reading || self.asked.is_some_and(|t| t.elapsed() < READS_ON))
    }

    /// Whose wish about the pointer counts.
    fn pointer_shown(&self) -> Option<bool> {
        (0..VIEWS).find(|v| self.looks[*v]).map(|v| self.pointer[v])
    }
}

pub(crate) struct Screen<S> {
    source: Mutex<S>,
    /// Views waiting for `source`: whoever reads all the time lets them in.
    waiting: AtomicU32,
    board: Mutex<Board>,
    news: Condvar,
}

impl<S: FrameSource> Screen<S> {
    pub(crate) fn new(source: S) -> Arc<Self> {
        Arc::new(Self {
            source: Mutex::new(source),
            waiting: AtomicU32::new(0),
            board: Mutex::default(),
            news: Condvar::new(),
        })
    }

    /// For the viewer in control.
    pub(crate) fn in_control(self: &Arc<Self>) -> View<S> {
        self.view(IN_CONTROL)
    }

    /// For a watcher at this door (from 0).
    pub(crate) fn watching(self: &Arc<Self>, door: usize) -> View<S> {
        self.view(1 + door.min(VIEWS - 2))
    }

    fn view(self: &Arc<Self>, me: usize) -> View<S> {
        View {
            screen: Arc::clone(self),
            me,
            seen: 0,
        }
    }

    fn source(&self) -> anyhow::Result<MutexGuard<'_, S>> {
        // (A lock is not fair: the reader could get it again and again.)
        if self.waiting.load(Ordering::SeqCst) > 0 {
            std::thread::sleep(Duration::from_millis(2));
        }
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let source = self.source.lock();
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        source.map_err(|_| anyhow::anyhow!("the screen source failed"))
    }

    fn board(&self) -> anyhow::Result<MutexGuard<'_, Board>> {
        self.board
            .lock()
            .map_err(|_| anyhow::anyhow!("the screen source failed"))
    }
}

/// What a viewer finds that wants a picture newer than its last one.
enum News {
    /// Somebody else read this one (and its number).
    There(Shot, u64),
    /// Nobody did: it reads the screen itself.
    ReadOn,
    /// Somebody else read one it can't get: it needs the screen as it is now.
    Missed,
    /// Somebody else is reading the screen, and it stays as it was.
    Still,
}

/// The screen as one viewer sees it.
pub(crate) struct View<S> {
    screen: Arc<Screen<S>>,
    me: usize,
    /// The number of the newest picture this viewer had (0: none yet).
    seen: u64,
}

impl<S: FrameSource> View<S> {
    /// This viewer looks from now on.
    fn look(&self) -> anyhow::Result<()> {
        let mut board = self.screen.board()?;
        board.looks[self.me] = true;
        if self.me == IN_CONTROL {
            board.asked = Some(Instant::now());
        }
        Ok(())
    }

    /// Reads the screen itself.
    fn read<T>(&self, read: impl FnOnce(&mut S) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let tell = |reading| {
            if self.me == IN_CONTROL {
                if let Ok(mut board) = self.screen.board.lock() {
                    board.reading = reading;
                    board.asked = Some(Instant::now());
                }
            }
        };
        tell(true);
        let result = self.screen.source().and_then(|mut s| read(&mut s));
        tell(false);
        result
    }

    /// Looks for a newer picture. A watcher waits up to `wait` for one while
    /// the viewer in control reads the screen.
    fn news(&self, wait: Duration, on_chip: bool) -> anyhow::Result<News> {
        let until = Instant::now() + wait;
        let mut board = self.screen.board()?;
        loop {
            if board.count > self.seen {
                return Ok(match &board.newest {
                    // The viewer in control goes on inside the chip.
                    Some(Shot::Memory(_)) if on_chip && self.me == IN_CONTROL => News::Missed,
                    Some(shot) => News::There(copy(shot), board.count),
                    None => News::Missed,
                });
            }
            if self.me == IN_CONTROL || !board.is_read() {
                return Ok(News::ReadOn);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(News::Still);
            }
            board = self
                .screen
                .news
                .wait_timeout(board, left)
                .map_err(|_| anyhow::anyhow!("the screen source failed"))?
                .0;
        }
    }

    /// This viewer read a new picture of this size; `picture` makes a copy
    /// for the others, if there are any.
    fn had(&mut self, size: (u16, u16), picture: impl FnOnce() -> Shot) -> anyhow::Result<()> {
        let others = self.screen.board()?.others(self.me);
        let kept = others.then(picture);
        let mut board = self.screen.board()?;
        board.size = Some(size);
        board.count += 1;
        self.seen = board.count;
        let before = std::mem::replace(&mut board.newest, kept);
        drop(board);
        self.screen.news.notify_all();
        if let Some(before) = before {
            before.recycle();
        }
        Ok(())
    }

    /// The screen as it is now.
    fn read_now(&mut self, on_chip: bool) -> anyhow::Result<NewShot> {
        let new = self
            .read(|s| s.next_shot(None, on_chip))?
            .ok_or_else(|| anyhow::anyhow!("no picture"))?;
        self.had(new.shot.size(), || copy(&new.shot))?;
        Ok(new)
    }

    /// The newest picture of the viewer in control, for a watcher that needs
    /// the screen as it is now.
    fn newest(&mut self) -> anyhow::Result<Option<Shot>> {
        let board = self.screen.board()?;
        if self.me == IN_CONTROL || !board.is_read() {
            return Ok(None);
        }
        let newest = board.newest.as_ref().map(copy);
        if newest.is_some() {
            self.seen = board.count;
        }
        Ok(newest)
    }
}

fn copy(shot: &Shot) -> Shot {
    match shot {
        Shot::Memory(frame) => Shot::Memory(frame.reuse_copy()),
        Shot::Chip(picture) => Shot::Chip(picture.clone()),
    }
}

/// The picture where the viewer wants it. `None`: the chip lost it.
fn placed(shot: Shot, on_chip: bool) -> Option<Shot> {
    match shot {
        Shot::Chip(_) if !on_chip => shot.into_frame().map(Shot::Memory),
        shot => Some(shot),
    }
}

impl<S: FrameSource> FrameSource for View<S> {
    fn size(&mut self) -> (u16, u16) {
        // Known already while others look.
        if let Ok(board) = self.screen.board.lock() {
            if let Some(size) = board.size.filter(|_| board.others(self.me)) {
                return size;
            }
        }
        self.screen.source().map_or((1024, 768), |mut s| s.size())
    }

    fn capture(&mut self) -> anyhow::Result<Frame> {
        self.look()?;
        if let Some(frame) = self.newest()?.and_then(Shot::into_frame) {
            return Ok(frame);
        }
        let frame = self.read(S::capture)?;
        self.had((frame.width, frame.height), || {
            Shot::Memory(frame.reuse_copy())
        })?;
        Ok(frame)
    }

    fn capture_new(&mut self, wait: Duration) -> anyhow::Result<Option<NewPicture>> {
        let new = self.next_shot(Some(wait), false)?;
        Ok(new.and_then(|new| {
            let took = new.took;
            new.shot
                .into_frame()
                .map(|frame| NewPicture { frame, took })
        }))
    }

    fn next_shot(
        &mut self,
        wait: Option<Duration>,
        on_chip: bool,
    ) -> anyhow::Result<Option<NewShot>> {
        self.look()?;
        // (Reading a picture of somebody else took no time.)
        let theirs = |shot| {
            placed(shot, on_chip).map(|shot| NewShot {
                shot,
                took: Duration::ZERO,
            })
        };
        let Some(wait) = wait else {
            return match self.newest()?.and_then(theirs) {
                Some(new) => Ok(Some(new)),
                None => self.read_now(on_chip).map(Some),
            };
        };
        match self.news(wait, on_chip)? {
            News::There(shot, number) => {
                self.seen = number;
                match theirs(shot) {
                    Some(new) => Ok(Some(new)),
                    None => self.read_now(on_chip).map(Some),
                }
            }
            News::Missed => self.read_now(on_chip).map(Some),
            News::Still => Ok(None),
            News::ReadOn => {
                let new = self.read(|s| s.next_shot(Some(wait), on_chip))?;
                if let Some(new) = &new {
                    self.had(new.shot.size(), || copy(&new.shot))?;
                }
                Ok(new)
            }
        }
    }

    fn release(&mut self) {
        self.seen = 0;
        let Ok(mut board) = self.screen.board.lock() else {
            return;
        };
        board.looks[self.me] = false;
        let looking = board.looks.iter().filter(|l| **l).count();
        if looking < 2 {
            board.newest = None;
        }
        if looking == 0 {
            // The next one starts from the beginning.
            board.count = 0;
            board.size = None;
        }
        let shown = board.pointer_shown();
        drop(board);
        if let Ok(mut source) = self.screen.source() {
            match shown {
                // As whoever still looks wants it.
                Some(shown) => source.pointer_in_picture(shown),
                None => source.release(),
            }
        }
    }

    fn pointer(&self) -> Option<Box<dyn PointerSource>> {
        self.screen.source().ok()?.pointer()
    }

    fn pointer_in_picture(&mut self, shown: bool) {
        // (Told when the pictures for a viewer start, also anew after a change
        // of the screen's size: it has none yet.)
        self.seen = 0;
        let Ok(mut board) = self.screen.board.lock() else {
            return;
        };
        board.pointer[self.me] = shown;
        board.looks[self.me] = true;
        let shown = board.pointer_shown().unwrap_or(shown);
        drop(board);
        if let Ok(mut source) = self.screen.source() {
            source.pointer_in_picture(shown);
        }
    }

    fn grab(&mut self) -> anyhow::Result<Grab> {
        self.look()?;
        // (Where it changed is only known against the picture before, which
        // this viewer may not have had.)
        let whole = |frame| Grab::Changed { frame, areas: None };
        match self.news(crate::CAPTURE_INTERVAL, false)? {
            News::There(shot, number) => {
                self.seen = number;
                match shot.into_frame() {
                    Some(frame) => Ok(whole(frame)),
                    None => self.capture().map(whole),
                }
            }
            News::Missed => self.capture().map(whole),
            News::Still => Ok(Grab::Unchanged),
            News::ReadOn => {
                let grab = self.read(S::grab)?;
                if let Grab::Changed { frame, .. } = &grab {
                    self.had((frame.width, frame.height), || {
                        Shot::Memory(frame.reuse_copy())
                    })?;
                }
                Ok(grab)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// A screen that changes when told to.
    #[derive(Default)]
    struct Told {
        now: Arc<AtomicU32>,
        given: Option<u32>,
        reads: Arc<AtomicU32>,
        pointer: Arc<Mutex<Vec<bool>>>,
        released: Arc<AtomicU32>,
    }

    impl FrameSource for Told {
        fn size(&mut self) -> (u16, u16) {
            (2, 1)
        }

        fn capture(&mut self) -> anyhow::Result<Frame> {
            let now = self.now.load(Ordering::SeqCst);
            self.given = Some(now);
            self.reads.fetch_add(1, Ordering::SeqCst);
            Ok(Frame {
                width: 2,
                height: 1,
                bgra: vec![now as u8; 8],
            })
        }

        fn capture_new(&mut self, wait: Duration) -> anyhow::Result<Option<NewPicture>> {
            let until = Instant::now() + wait;
            while self.given == Some(self.now.load(Ordering::SeqCst)) {
                if Instant::now() >= until {
                    return Ok(None);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(Some(NewPicture {
                frame: self.capture()?,
                took: Duration::ZERO,
            }))
        }

        fn grab(&mut self) -> anyhow::Result<Grab> {
            if self.given == Some(self.now.load(Ordering::SeqCst)) {
                return Ok(Grab::Unchanged);
            }
            Ok(Grab::Changed {
                frame: self.capture()?,
                areas: Some(vec![(0, 0, 2, 1)]),
            })
        }

        fn release(&mut self) {
            self.given = None;
            self.released.fetch_add(1, Ordering::SeqCst);
        }

        fn pointer_in_picture(&mut self, shown: bool) {
            self.pointer.lock().unwrap().push(shown);
        }
    }

    fn grabbed(view: &mut View<Told>) -> Option<(u8, bool)> {
        match view.grab().unwrap() {
            Grab::Unchanged => None,
            Grab::Changed { frame, areas } => Some((frame.bgra[0], areas.is_some())),
        }
    }

    fn next(view: &mut View<Told>, wait: Option<u64>) -> Option<u8> {
        let shot = view.next_shot(wait.map(Duration::from_millis), false);
        shot.unwrap()
            .map(|new| new.shot.into_frame().unwrap().bgra[0])
    }

    #[test]
    fn one_viewer_alone_reads_as_before() {
        let source = Told::default();
        let (now, reads) = (Arc::clone(&source.now), Arc::clone(&source.reads));
        let screen = Screen::new(source);
        let mut view = screen.in_control();
        for _ in 0..2 {
            assert_eq!(
                grabbed(&mut view),
                Some((now.load(Ordering::SeqCst) as u8, true))
            );
            assert_eq!(grabbed(&mut view), None);
            now.fetch_add(1, Ordering::SeqCst);
            assert_eq!(
                next(&mut view, Some(5)),
                Some(now.load(Ordering::SeqCst) as u8)
            );
            assert_eq!(next(&mut view, Some(5)), None);
            assert!(next(&mut view, None).is_some(), "as it is now");
            assert!(screen.board().unwrap().newest.is_none(), "nothing is kept");
            view.release();
        }
        assert_eq!(reads.load(Ordering::SeqCst), 6);
    }

    #[test]
    fn a_watcher_gets_every_picture_without_reading_the_screen_again() {
        let source = Told::default();
        let (now, reads) = (Arc::clone(&source.now), Arc::clone(&source.reads));
        let screen = Screen::new(source);
        let (mut main, mut watcher) = (screen.in_control(), screen.watching(1));
        assert_eq!(grabbed(&mut main), Some((0, true)));
        // It comes later, to a still screen: it gets the picture all the same,
        // and the other one goes on as before.
        assert_eq!(grabbed(&mut watcher), Some((0, false)));
        assert_eq!(grabbed(&mut main), Some((0, false)), "read by the watcher");
        assert_eq!(grabbed(&mut main), None);
        let before = reads.load(Ordering::SeqCst);
        for n in 1..20 {
            now.store(n, Ordering::SeqCst);
            assert_eq!(next(&mut main, Some(50)), Some(n as u8));
            assert_eq!(next(&mut watcher, Some(50)), Some(n as u8));
            assert_eq!(grabbed(&mut watcher), None);
        }
        assert_eq!(reads.load(Ordering::SeqCst) - before, 19);
    }

    #[test]
    fn a_watcher_reads_itself_when_the_other_one_does_not() {
        let source = Told::default();
        let (now, released) = (Arc::clone(&source.now), Arc::clone(&source.released));
        let screen = Screen::new(source);
        let (mut main, mut watcher) = (screen.in_control(), screen.watching(0));
        assert_eq!(next(&mut main, None), Some(0));
        assert_eq!(next(&mut watcher, None), Some(0));
        // Its line is slow just now.
        std::thread::sleep(READS_ON + Duration::from_millis(20));
        now.store(1, Ordering::SeqCst);
        assert_eq!(next(&mut watcher, Some(20)), Some(1));
        now.store(2, Ordering::SeqCst);
        assert_eq!(next(&mut watcher, Some(20)), Some(2));
        // It gets the newest one, once.
        assert_eq!(next(&mut main, Some(5)), Some(2));
        assert_eq!(next(&mut main, Some(5)), None);
        // It leaves; the watcher stays.
        main.release();
        now.store(3, Ordering::SeqCst);
        assert_eq!(next(&mut watcher, Some(20)), Some(3));
        assert_eq!(released.load(Ordering::SeqCst), 0);
        // Somebody comes to a still screen.
        assert_eq!(grabbed(&mut main), Some((3, false)));
        main.release();
        watcher.release();
        assert_eq!(released.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_picture_wakes_a_waiting_watcher() {
        let source = Told::default();
        let now = Arc::clone(&source.now);
        let screen = Screen::new(source);
        let (mut main, mut watcher) = (screen.in_control(), screen.watching(0));
        assert_eq!(next(&mut main, None), Some(0));
        assert_eq!(next(&mut watcher, None), Some(0));
        assert_eq!(next(&mut main, Some(1)), Some(0));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                now.store(1, Ordering::SeqCst);
                assert_eq!(next(&mut main, Some(1000)), Some(1));
            });
            assert_eq!(next(&mut watcher, Some(2000)), Some(1));
        });
    }

    #[test]
    fn the_pointer_is_shown_as_the_one_in_control_needs_it() {
        let source = Told::default();
        let pointer = Arc::clone(&source.pointer);
        let screen = Screen::new(source);
        let (mut main, mut watcher) = (screen.in_control(), screen.watching(0));
        watcher.pointer_in_picture(false);
        main.pointer_in_picture(true);
        watcher.pointer_in_picture(false);
        main.release();
        watcher.release();
        assert_eq!(*pointer.lock().unwrap(), [false, true, true, false]);
    }
}
