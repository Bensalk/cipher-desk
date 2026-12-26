//! Screen frames and the changes sent to the viewer.
//!
//! A [`FrameSource`] captures the whole screen (Windows: the real desktop;
//! tests: a synthetic picture). [`Differ`] compares each new frame with the
//! previous one in 64×64 tiles and returns the area that changed, so a still
//! screen costs almost nothing to share.
//!
//! All changes of one grab go out as one update (the smallest rectangle that
//! holds every changed tile). The encoder then finds the exact changed parts
//! inside it and sends them together, so the viewer gets a screen change as
//! one piece instead of strip by strip (which showed as stutter: half old,
//! half new picture).
//!
//! A source that knows where the screen changed (the smoother capture, see
//! [`Grab`]) lets [`Differ`] compare only those areas. What the viewer has is
//! kept separately from the newest grab, so a later full comparison still
//! finds anything a source failed to report.

use core::num::{NonZeroU16, NonZeroUsize};

use bytes::Bytes;
use ironrdp_server::{BitmapUpdate, PixelFormat};
use rdpv_media::chip::ChipPicture;

/// One captured screen picture: 4 bytes per pixel in BGRA (or BGRX) order.
#[derive(Clone)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    pub bgra: Vec<u8>,
}

impl Frame {
    /// A copy that reuses a picture's memory given back with [`recycle`]
    /// when one of the right size is there. A fresh block of a few MB for
    /// every picture made the system find and clear new memory each time,
    /// which was slow on a PC with little free memory.
    #[must_use]
    pub fn reuse_copy(&self) -> Self {
        let mut bgra = take_buffer(self.bgra.len());
        bgra.copy_from_slice(&self.bgra);
        Self {
            width: self.width,
            height: self.height,
            bgra,
        }
    }

    fn row(&self, y: usize) -> &[u8] {
        let w = usize::from(self.width) * 4;
        &self.bgra[y * w..(y + 1) * w]
    }
}

/// Picture memory given back, ready for the next picture of the same size.
static SPARE: std::sync::Mutex<Vec<Vec<u8>>> = std::sync::Mutex::new(Vec::new());
/// Most pictures kept spare.
const MAX_SPARE: usize = 3;
/// Smaller pictures are not worth keeping.
const MIN_SPARE_BYTES: usize = 1 << 20;

/// Gives a picture's memory back for [`take_buffer`] to reuse.
pub fn recycle(frame: Frame) {
    let bgra = frame.bgra;
    if bgra.len() < MIN_SPARE_BYTES {
        return;
    }
    if let Ok(mut spare) = SPARE.lock() {
        if spare.len() < MAX_SPARE {
            spare.push(bgra);
        }
    }
}

/// `len` bytes for a picture: memory given back earlier when one of that
/// size is there (its old contents are left; the caller overwrites them),
/// else a new zeroed block.
#[must_use]
pub fn take_buffer(len: usize) -> Vec<u8> {
    if let Ok(mut spare) = SPARE.lock() {
        if let Some(i) = spare.iter().position(|b| b.len() == len) {
            return spare.swap_remove(i);
        }
        // Another size (the screen size changed): those are no use now.
        spare.clear();
    }
    vec![0; len]
}

/// Running count (it wraps) of the new screen pictures Windows made (graphics
/// chip capture only), for the video timing summary and for choosing 30 or 60
/// pictures a second: a video with 24 can't be sent any faster than that.
pub(crate) static SCREEN_PICTURES: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);

/// A rectangle of the screen: `(x, y, width, height)` in pixels.
pub type Area = (usize, usize, usize, usize);

/// What one grab of the screen found.
pub enum Grab {
    /// Nothing changed since the last grab: there is nothing to send.
    Unchanged,
    /// A new picture. `areas`: where it changed, when the source can tell
    /// (only those parts are compared); `None`: compare the whole picture.
    Changed {
        frame: Frame,
        areas: Option<Vec<Area>>,
    },
}

/// A picture from [`FrameSource::capture_new`].
pub struct NewPicture {
    pub frame: Frame,
    /// How long reading it took, without the waiting before it.
    pub took: std::time::Duration,
}

/// A screen picture for the video level: in memory, or still on the graphics
/// chip.
#[derive(Clone)]
pub enum Shot {
    Memory(Frame),
    Chip(ChipPicture),
}

impl Shot {
    #[must_use]
    pub fn size(&self) -> (u16, u16) {
        match self {
            Self::Memory(f) => (f.width, f.height),
            Self::Chip(p) => p.size(),
        }
    }

    /// The picture in memory. `None` when the graphics chip lost it.
    #[must_use]
    pub fn into_frame(self) -> Option<Frame> {
        match self {
            Self::Memory(f) => Some(f),
            Self::Chip(p) => {
                let (width, height) = p.size();
                match p.pixels() {
                    Ok(bgra) => Some(Frame {
                        width,
                        height,
                        bgra,
                    }),
                    Err(e) => {
                        tracing::info!(error = %e, "a screen picture could not be read back");
                        None
                    }
                }
            }
        }
    }

    /// The pixels (BGRA, rows packed) of each box. `None` when a box is
    /// outside, or the graphics chip lost the picture.
    pub(crate) fn boxes(&self, boxes: &[Area]) -> Option<Vec<Vec<u8>>> {
        let f = match self {
            Self::Memory(f) => f,
            Self::Chip(p) => return p.read(boxes).ok(),
        };
        let stride = usize::from(f.width) * 4;
        boxes
            .iter()
            .map(|&(x, y, w, h)| {
                let mut out = Vec::with_capacity(w * h * 4);
                for row in y..y + h {
                    let at = row * stride + x * 4;
                    out.extend_from_slice(f.bgra.get(at..at + w * 4)?);
                }
                Some(out)
            })
            .collect()
    }

    /// Gives a picture's memory back for reuse.
    pub(crate) fn recycle(self) {
        if let Self::Memory(f) = self {
            recycle(f);
        }
    }
}

/// A picture from [`FrameSource::next_shot`].
pub struct NewShot {
    pub shot: Shot,
    /// How long reading it took, without the waiting before it.
    pub took: std::time::Duration,
}

/// Something that can capture the screen.
pub trait FrameSource: Send {
    /// Size of the screen in pixels.
    fn size(&mut self) -> (u16, u16);
    /// Captures the screen now.
    fn capture(&mut self) -> anyhow::Result<Frame>;
    /// Waits up to `wait` for the screen to change, then captures it at once.
    /// `None`: it did not change since the last picture this source gave
    /// (with any of its functions). Default, for a source that can't tell: a
    /// capture straight away.
    fn capture_new(&mut self, wait: std::time::Duration) -> anyhow::Result<Option<NewPicture>> {
        let _ = wait;
        let started = std::time::Instant::now();
        let frame = self.capture()?;
        Ok(Some(NewPicture {
            frame,
            took: started.elapsed(),
        }))
    }
    /// The next picture for the video level. `wait`: as in
    /// [`Self::capture_new`]; without it, the screen as it is now, changed or
    /// not. `on_chip`: the picture may stay on the graphics chip, if this
    /// source can do that (the default can't).
    fn next_shot(
        &mut self,
        wait: Option<std::time::Duration>,
        on_chip: bool,
    ) -> anyhow::Result<Option<NewShot>> {
        let _ = on_chip;
        if let Some(wait) = wait {
            return Ok(self.capture_new(wait)?.map(|new| NewShot {
                shot: Shot::Memory(new.frame),
                took: new.took,
            }));
        }
        let started = std::time::Instant::now();
        let frame = self.capture()?;
        Ok(Some(NewShot {
            shot: Shot::Memory(frame),
            took: started.elapsed(),
        }))
    }
    /// The viewer has left: lets go of what other programs, or another
    /// listener of this one, may need (Windows gives a program the graphics
    /// chip's screen capture only once). The next capture gets it back.
    fn release(&mut self) {}
    /// Reads the mouse pointer for a viewer that draws it itself. `None`:
    /// this source can't (the default).
    fn pointer(&self) -> Option<Box<dyn crate::pointer::PointerSource>> {
        None
    }
    /// Whether pictures show the pointer (they do until told otherwise).
    fn pointer_in_picture(&mut self, shown: bool) {
        let _ = shown;
    }
    /// The newest picture, and where it changed when the source can tell.
    /// May wait a little for the screen to change. Default: a full capture.
    fn grab(&mut self) -> anyhow::Result<Grab> {
        Ok(Grab::Changed {
            frame: self.capture()?,
            areas: None,
        })
    }
}

const TILE: usize = 64;

/// Finds what changed between frames.
#[derive(Default)]
pub struct Differ {
    /// The picture the viewer has now.
    previous: Option<Frame>,
}

impl Differ {
    /// The whole picture the viewer should have, sent again (after the viewer
    /// may have lost it). Nothing before the first picture.
    pub fn whole_again(&self) -> Vec<BitmapUpdate> {
        self.previous
            .as_ref()
            .and_then(|f| region(f, 0, 0, usize::from(f.width), usize::from(f.height)))
            .into_iter()
            .collect()
    }

    /// Changed areas of `frame` (everything for the first frame or after a size change).
    pub fn changes(&mut self, frame: Frame) -> Vec<BitmapUpdate> {
        self.changes_in(frame, None)
    }

    /// Like [`Self::changes`], but only looks inside `areas` when given (the
    /// source said nothing else changed). Everything is still compared for
    /// the first frame and after a size change.
    pub fn changes_in(&mut self, frame: Frame, areas: Option<&[Area]>) -> Vec<BitmapUpdate> {
        let full = match &self.previous {
            Some(p) => p.width != frame.width || p.height != frame.height,
            None => true,
        };
        let rect = if full {
            Some((0, 0, usize::from(frame.width), usize::from(frame.height)))
        } else {
            bounding_box(&self.changed_tiles(&frame, areas))
        };
        let updates = rect
            .and_then(|(x, y, w, h)| region(&frame, x, y, w, h))
            .into_iter()
            .collect();
        match (&mut self.previous, areas) {
            // Only part of the picture was compared: the viewer now has the
            // sent rectangle from the new picture and the old one elsewhere.
            (Some(previous), Some(_)) if !full => {
                if let Some((x, y, w, h)) = rect {
                    let stride = usize::from(frame.width) * 4;
                    for row in y..y + h {
                        let at = row * stride + x * 4;
                        previous.bgra[at..at + w * 4].copy_from_slice(&frame.bgra[at..at + w * 4]);
                    }
                }
            }
            // Everything outside the sent rectangle was compared and is equal.
            _ => self.previous = Some(frame),
        }
        updates
    }

    /// Changed tiles, merged into one rectangle per row of tiles. With
    /// `areas`, only tiles touching one of them are compared.
    fn changed_tiles(&self, frame: &Frame, areas: Option<&[Area]>) -> Vec<Area> {
        let Some(prev) = &self.previous else {
            return Vec::new();
        };
        let (w, h) = (usize::from(frame.width), usize::from(frame.height));
        let mut out = Vec::new();
        for ty in (0..h).step_by(TILE) {
            let th = TILE.min(h - ty);
            let mut run: Option<(usize, usize)> = None; // (first x, last x end)
            for tx in (0..w).step_by(TILE) {
                let tw = TILE.min(w - tx);
                let wanted = areas.is_none_or(|areas| {
                    areas.iter().any(|&(ax, ay, aw, ah)| {
                        ax < tx + tw && tx < ax + aw && ay < ty + th && ty < ay + ah
                    })
                });
                let changed = wanted
                    && (ty..ty + th).any(|y| {
                        let a = &prev.row(y)[tx * 4..(tx + tw) * 4];
                        let b = &frame.row(y)[tx * 4..(tx + tw) * 4];
                        a != b
                    });
                run = match (run, changed) {
                    (None, true) => Some((tx, tx + tw)),
                    (Some((start, _)), true) => Some((start, tx + tw)),
                    (Some((start, end)), false) => {
                        out.push((start, ty, end - start, th));
                        None
                    }
                    (None, false) => None,
                };
            }
            if let Some((start, end)) = run {
                out.push((start, ty, end - start, th));
            }
        }
        out
    }
}

/// The smallest rectangle `(x, y, w, h)` that holds all of `rects`.
fn bounding_box(rects: &[(usize, usize, usize, usize)]) -> Option<(usize, usize, usize, usize)> {
    let (mut left, mut top) = (usize::MAX, usize::MAX);
    let (mut right, mut bottom) = (0, 0);
    for &(x, y, w, h) in rects {
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + w);
        bottom = bottom.max(y + h);
    }
    (right > left && bottom > top).then(|| (left, top, right - left, bottom - top))
}

/// Copies one rectangle of the frame into an update.
fn region(frame: &Frame, x: usize, y: usize, w: usize, h: usize) -> Option<BitmapUpdate> {
    if w == 0 || h == 0 {
        return None;
    }
    let mut data = Vec::with_capacity(w * h * 4);
    for row in y..y + h {
        data.extend_from_slice(&frame.row(row)[x * 4..(x + w) * 4]);
    }
    Some(BitmapUpdate {
        x: u16::try_from(x).ok()?,
        y: u16::try_from(y).ok()?,
        width: NonZeroU16::new(u16::try_from(w).ok()?)?,
        height: NonZeroU16::new(u16::try_from(h).ok()?)?,
        format: PixelFormat::BgrX32,
        data: Bytes::from(data),
        stride: NonZeroUsize::new(w * 4)?,
    })
}

/// A moving test picture, for tests and for trying the Host without a real screen.
pub struct SyntheticSource {
    pub width: u16,
    pub height: u16,
    tick: u32,
}

impl SyntheticSource {
    pub fn new(width: u16, height: u16) -> Self {
        Self {
            width,
            height,
            tick: 0,
        }
    }
}

impl FrameSource for SyntheticSource {
    fn size(&mut self) -> (u16, u16) {
        (self.width, self.height)
    }

    fn capture(&mut self) -> anyhow::Result<Frame> {
        let (w, h) = (usize::from(self.width), usize::from(self.height));
        let mut bgra = vec![0x30u8; w * h * 4];
        // A small square that moves one tile every capture.
        let pos = (self.tick as usize * TILE) % w.max(1);
        for y in 0..TILE.min(h) {
            for x in pos..(pos + TILE).min(w) {
                let i = (y * w + x) * 4;
                bgra[i..i + 4].copy_from_slice(&[0x40, 0xC0, 0x20, 0xFF]);
            }
        }
        self.tick = self.tick.wrapping_add(1);
        Ok(Frame {
            width: self.width,
            height: self.height,
            bgra,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_memory_is_reused() {
        let big = Frame {
            width: 1024,
            height: 1024,
            bgra: vec![7; 1024 * 1024 * 4],
        };
        let copy = big.reuse_copy();
        assert_eq!(copy.bgra, big.bgra);
        let ptr = copy.bgra.as_ptr();
        recycle(copy);
        let again = big.reuse_copy();
        assert_eq!(again.bgra.as_ptr(), ptr, "the same memory came back");
        assert_eq!(again.bgra, big.bgra);
        // A different size is a fresh block.
        assert_eq!(take_buffer(16).len(), 16);
    }

    fn solid(w: u16, h: u16, v: u8) -> Frame {
        Frame {
            width: w,
            height: h,
            bgra: vec![v; usize::from(w) * usize::from(h) * 4],
        }
    }

    #[test]
    fn the_whole_picture_can_be_sent_again() {
        let mut d = Differ::default();
        assert!(
            d.whole_again().is_empty(),
            "nothing before the first picture"
        );
        d.changes(solid(200, 100, 1));
        assert!(d.changes(solid(200, 100, 1)).is_empty());
        let again = d.whole_again();
        assert_eq!(again.len(), 1);
        assert_eq!((again[0].x, again[0].y), (0, 0));
        assert_eq!((again[0].width.get(), again[0].height.get()), (200, 100));
    }

    #[test]
    fn first_frame_is_sent_whole_then_only_changes() {
        let mut d = Differ::default();
        let first = d.changes(solid(200, 100, 1));
        assert_eq!(first.len(), 1);
        assert_eq!((first[0].width.get(), first[0].height.get()), (200, 100));

        // Nothing changed: nothing sent.
        assert!(d.changes(solid(200, 100, 1)).is_empty());

        // One pixel changes in the second tile of the second tile row.
        let mut f = solid(200, 100, 1);
        let i = (70 * 200 + 70) * 4;
        f.bgra[i] = 9;
        let u = d.changes(f);
        assert_eq!(u.len(), 1);
        assert_eq!((u[0].x, u[0].y), (64, 64));
        assert_eq!((u[0].width.get(), u[0].height.get()), (64, 36));
        assert_eq!(u[0].data.len(), 64 * 36 * 4);
    }

    #[test]
    fn changes_in_one_grab_go_out_as_one_update() {
        let mut d = Differ::default();
        let _ = d.changes(solid(256, 256, 1));
        // Two pixels far apart: top-left tile and bottom-right tile.
        let mut f = solid(256, 256, 1);
        f.bgra[0] = 9;
        let i = (250 * 256 + 250) * 4;
        f.bgra[i] = 9;
        let u = d.changes(f);
        assert_eq!(u.len(), 1);
        assert_eq!((u[0].x, u[0].y), (0, 0));
        assert_eq!((u[0].width.get(), u[0].height.get()), (256, 256));
    }

    #[test]
    fn only_reported_areas_are_compared() {
        let mut d = Differ::default();
        let _ = d.changes(solid(256, 256, 1));
        // Two changes, but the source only reported the first one.
        let mut f = solid(256, 256, 1);
        f.bgra[(10 * 256 + 10) * 4] = 9; // tile (0, 0): reported
        f.bgra[(200 * 256 + 200) * 4] = 9; // tile (192, 192): not reported
        let u = d.changes_in(f, Some(&[(0, 0, 20, 20)]));
        assert_eq!(u.len(), 1);
        assert_eq!((u[0].x, u[0].y), (0, 0));
        assert_eq!((u[0].width.get(), u[0].height.get()), (64, 64));
    }

    #[test]
    fn a_full_check_still_finds_what_was_not_reported() {
        let mut d = Differ::default();
        let _ = d.changes(solid(256, 256, 1));
        let mut f = solid(256, 256, 1);
        f.bgra[(200 * 256 + 200) * 4] = 9;
        // Reported as unchanged: nothing goes out.
        assert!(d.changes_in(f.clone(), Some(&[])).is_empty());
        // The next full comparison sees the viewer still has the old picture.
        let u = d.changes_in(f.clone(), None);
        assert_eq!(u.len(), 1);
        assert_eq!((u[0].x, u[0].y), (192, 192));
        // And once sent, it is not sent again.
        assert!(d.changes_in(f, None).is_empty());
    }

    #[test]
    fn reported_areas_keep_what_the_viewer_has() {
        let mut d = Differ::default();
        let _ = d.changes(solid(256, 256, 1));
        let mut f = solid(256, 256, 1);
        f.bgra[(10 * 256 + 10) * 4] = 9;
        assert_eq!(d.changes_in(f.clone(), Some(&[(0, 0, 64, 64)])).len(), 1);
        // The same picture again, fully compared: already sent, nothing new.
        assert!(d.changes_in(f, None).is_empty());
    }

    #[test]
    fn a_size_change_is_sent_whole_even_with_areas() {
        let mut d = Differ::default();
        let _ = d.changes(solid(100, 100, 1));
        let u = d.changes_in(solid(120, 100, 1), Some(&[]));
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].width.get(), 120);
    }

    #[test]
    fn bounding_box_of_nothing_is_nothing() {
        assert_eq!(bounding_box(&[]), None);
        assert_eq!(
            bounding_box(&[(64, 0, 64, 64), (0, 128, 64, 10)]),
            Some((0, 0, 128, 138))
        );
    }

    #[test]
    fn size_change_sends_everything() {
        let mut d = Differ::default();
        let _ = d.changes(solid(100, 100, 1));
        let u = d.changes(solid(120, 100, 1));
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].width.get(), 120);
    }

    #[test]
    fn synthetic_source_moves() -> anyhow::Result<()> {
        let mut s = SyntheticSource::new(256, 128);
        let mut d = Differ::default();
        let _ = d.changes(s.capture()?);
        assert!(!d.changes(s.capture()?).is_empty());
        Ok(())
    }
}
