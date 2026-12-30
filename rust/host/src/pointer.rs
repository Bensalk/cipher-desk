//! The mouse pointer, sent beside the picture.
//!
//! A viewer that draws the pointer itself gets only its shape: the pointer
//! then moves with the viewer's own mouse, without the way to this computer
//! and back. The picture leaves the pointer out for such a viewer. Any other
//! viewer gets the pointer inside the picture, as before.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ironrdp_pdu::pointer::PointerPositionAttribute;
use ironrdp_server::{DisplayUpdate, RGBAPointer};

/// The largest pointer picture sent, in pixels each way (what the protocol
/// allows for this kind of update).
pub const LARGEST: u16 = 96;

/// A pointer picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PointerPicture {
    pub width: u16,
    pub height: u16,
    /// Where its tip is.
    pub hot_x: u16,
    pub hot_y: u16,
    /// BGRA, not premultiplied, rows from the top.
    pub bgra: Vec<u8>,
}

/// The pointer now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointerNow {
    pub x: i32,
    pub y: i32,
    /// Tells shapes apart; `None` while the pointer is hidden.
    pub shape: Option<usize>,
}

/// Reads the pointer of this computer.
pub trait PointerSource: Send {
    /// `None`: not readable just now.
    fn now(&mut self) -> Option<PointerNow>;
    /// The picture of a shape from [`Self::now`]. `None`: can't be made; the
    /// viewer shows its usual arrow.
    fn picture(&mut self, shape: usize) -> Option<PointerPicture>;
}

/// The last place the viewer moved the pointer to.
#[derive(Clone, Default)]
pub(crate) struct MovedTo(Arc<Mutex<Option<(u16, u16, Instant)>>>);

impl MovedTo {
    pub fn note(&self, x: u16, y: u16) {
        if let Ok(mut last) = self.0.lock() {
            *last = Some((x, y, Instant::now()));
        }
    }

    fn last(&self) -> Option<(u16, u16, Instant)> {
        self.0.lock().ok().and_then(|l| *l)
    }
}

/// How often the pointer is looked at.
const LOOK_EVERY: Duration = Duration::from_millis(8);
/// Programs can change a shape without a new handle: compared this often.
const SHAPE_KEPT: Duration = Duration::from_secs(1);
/// The viewer moved the pointer this recently: it knows better where it is.
const SETTLES: Duration = Duration::from_millis(250);
/// Rounding on the way to Windows and back.
const SAME_PLACE: i32 = 2;

/// Decides when to tell the viewer where the pointer is: only when something
/// other than the viewer moved it.
#[derive(Default)]
struct Places {
    /// Where the viewer takes the pointer to be.
    known: Option<(i32, i32)>,
    /// Someone else moved it there: exactly that place was told.
    told: bool,
    counted: Option<Instant>,
}

impl Places {
    fn tell(
        &mut self,
        at: (i32, i32),
        moved: Option<(u16, u16, Instant)>,
        now: Instant,
    ) -> Option<(u16, u16)> {
        if let Some((x, y, when)) = moved {
            if self.counted != Some(when) {
                self.counted = Some(when);
                self.known = Some((x.into(), y.into()));
                self.told = false;
            }
            if now.saturating_duration_since(when) < SETTLES {
                return None;
            }
        }
        // Every step counts while someone moves the mouse here: slow movements
        // would come in jumps otherwise.
        let near = if self.told { 0 } else { SAME_PLACE };
        let same = self
            .known
            .is_some_and(|(x, y)| (x - at.0).abs() <= near && (y - at.1).abs() <= near);
        if same {
            return None;
        }
        self.known = Some(at);
        self.told = true;
        let on_screen = |v: i32| u16::try_from(v.max(0)).unwrap_or(u16::MAX);
        Some((on_screen(at.0), on_screen(at.1)))
    }
}

/// Tells the viewer the pointer's shape and place until the pictures stop.
pub(crate) fn run(
    mut source: Box<dyn PointerSource>,
    moved: &MovedTo,
    updates: &tokio::sync::mpsc::WeakSender<DisplayUpdate>,
) {
    let mut places = Places::default();
    // The shape the viewer has, and when it was last looked at closely.
    let mut shown: Option<Option<usize>> = None;
    let mut sent: Option<PointerPicture> = None;
    let mut checked = Instant::now();
    let mut shapes = 0_u32;
    loop {
        // Gone together with the thread that sends the pictures.
        let Some(tx) = updates.upgrade() else { break };
        if tx.is_closed() {
            break;
        }
        if let Some(now) = source.now() {
            let mut news = Vec::new();
            let changed = shown != Some(now.shape);
            if changed || (now.shape.is_some() && checked.elapsed() >= SHAPE_KEPT) {
                checked = Instant::now();
                shown = Some(now.shape);
                match now.shape {
                    None => news.push(DisplayUpdate::HidePointer),
                    Some(shape) => {
                        let picture = source.picture(shape);
                        if changed || picture != sent {
                            shapes += 1;
                            news.push(
                                picture
                                    .as_ref()
                                    .map_or(DisplayUpdate::DefaultPointer, update),
                            );
                        }
                        sent = picture;
                    }
                }
            }
            if let Some((x, y)) = places.tell((now.x, now.y), moved.last(), Instant::now()) {
                news.push(DisplayUpdate::PointerPosition(PointerPositionAttribute {
                    x,
                    y,
                }));
            }
            for update in news {
                if tx.blocking_send(update).is_err() {
                    return;
                }
            }
        }
        drop(tx);
        std::thread::sleep(LOOK_EVERY);
    }
    tracing::debug!("pointer: {shapes} shapes sent");
}

fn update(p: &PointerPicture) -> DisplayUpdate {
    let row = usize::from(p.width) * 4;
    DisplayUpdate::RGBAPointer(RGBAPointer {
        // Every shape is sent whole; the viewer needs no store of them.
        cache_index: 0,
        width: p.width,
        height: p.height,
        hot_x: p.hot_x,
        hot_y: p.hot_y,
        // The protocol wants the rows from the bottom.
        data: p
            .bgra
            .chunks_exact(row.max(1))
            .rev()
            .flatten()
            .copied()
            .collect(),
    })
}

/// Makes a pointer picture from how Windows draws it on black and on white
/// (BGRA, `size` x `size`, its tip at `tip`): the difference is how much shows
/// through. Pixels that invert what is under them (the text pointer) become
/// black with a white edge, so they can be seen on everything. Empty edges
/// are cut off. `None`: nothing drawn, or too large.
pub fn from_black_and_white(
    black: &[u8],
    white: &[u8],
    size: usize,
    tip: (usize, usize),
) -> Option<PointerPicture> {
    let len = size * size * 4;
    if size == 0 || black.len() != len || white.len() != len || tip.0 >= size || tip.1 >= size {
        return None;
    }
    let mut out = vec![0_u8; len];
    let mut inverts = vec![false; size * size];
    for (i, ((b, w), o)) in black
        .chunks_exact(4)
        .zip(white.chunks_exact(4))
        .zip(out.chunks_exact_mut(4))
        .enumerate()
    {
        // Seen through: on white by so much lighter than on black.
        let through = (0..3)
            .map(|c| i32::from(w[c]) - i32::from(b[c]))
            .max()
            .unwrap_or(0);
        if through < -64 {
            inverts[i] = true;
            o[3] = 255;
            continue;
        }
        let alpha = 255 - through.clamp(0, 255);
        if alpha == 0 {
            continue;
        }
        for c in 0..3 {
            o[c] = u8::try_from((i32::from(b[c]) * 255 / alpha).min(255)).unwrap_or(255);
        }
        o[3] = u8::try_from(alpha).unwrap_or(255);
    }
    // The white edge.
    for y in 0..size {
        for x in 0..size {
            let i = y * size + x;
            if inverts[i] || out[i * 4 + 3] != 0 {
                continue;
            }
            let beside = (y.saturating_sub(1)..=(y + 1).min(size - 1)).any(|ny| {
                (x.saturating_sub(1)..=(x + 1).min(size - 1)).any(|nx| inverts[ny * size + nx])
            });
            if beside {
                out[i * 4..i * 4 + 4].fill(255);
            }
        }
    }
    // Only what is drawn, and the tip.
    let (mut left, mut top, mut right, mut bottom) = (tip.0, tip.1, tip.0, tip.1);
    let mut any = false;
    for (i, p) in out.chunks_exact(4).enumerate() {
        if p[3] != 0 {
            any = true;
            let (x, y) = (i % size, i / size);
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
        }
    }
    let (width, height) = (right - left + 1, bottom - top + 1);
    if !any || width > usize::from(LARGEST) || height > usize::from(LARGEST) {
        return None;
    }
    let mut bgra = Vec::with_capacity(width * height * 4);
    for y in top..=bottom {
        let from = (y * size + left) * 4;
        bgra.extend_from_slice(&out[from..from + width * 4]);
    }
    Some(PointerPicture {
        width: u16::try_from(width).ok()?,
        height: u16::try_from(height).ok()?,
        hot_x: u16::try_from(tip.0 - left).ok()?,
        hot_y: u16::try_from(tip.1 - top).ok()?,
        bgra,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pointer_picture_is_made_from_black_and_white() {
        let size = 8;
        let (mut black, mut white) = (vec![0_u8; 256], vec![255_u8; 256]);
        let mut put = |x: usize, y: usize, b: [u8; 3], w: [u8; 3]| {
            let i = (y * size + x) * 4;
            black[i..i + 3].copy_from_slice(&b);
            white[i..i + 3].copy_from_slice(&w);
        };
        // Solid red, half see-through white, at the right of the tip.
        put(3, 2, [0, 0, 200], [0, 0, 200]);
        put(4, 2, [128; 3], [255; 3]);
        let Some(p) = from_black_and_white(&black, &white, size, (2, 2)) else {
            panic!("no picture");
        };
        assert_eq!((p.width, p.height, p.hot_x, p.hot_y), (3, 1, 0, 0));
        assert_eq!(p.bgra[..8], [0, 0, 0, 0, 0, 0, 200, 255]);
        assert_eq!(p.bgra[8..], [255, 255, 255, 128]);
    }

    #[test]
    fn inverted_pixels_get_a_white_edge() {
        let (mut black, mut white) = (vec![0_u8; 256], vec![255_u8; 256]);
        let i = (3 * 8 + 3) * 4;
        black[i..i + 3].fill(255);
        white[i..i + 3].fill(0);
        let Some(p) = from_black_and_white(&black, &white, 8, (3, 3)) else {
            panic!("no picture");
        };
        assert_eq!((p.width, p.height, p.hot_x, p.hot_y), (3, 3, 1, 1));
        assert_eq!(p.bgra[16..20], [0, 0, 0, 255]);
        assert_eq!(p.bgra.iter().filter(|v| **v == 255).count(), 8 * 4 + 1);
    }

    #[test]
    fn nothing_drawn_is_no_picture() {
        assert_eq!(
            from_black_and_white(&[0; 256], &[255; 256], 8, (0, 0)),
            None
        );
    }

    #[test]
    fn only_movements_by_others_are_told() {
        let zero = Instant::now();
        let at = |ms| zero + Duration::from_millis(ms);
        let mut p = Places::default();
        // Where it is at the start, once.
        assert_eq!(p.tell((10, 20), None, at(0)), Some((10, 20)));
        assert_eq!(p.tell((10, 20), None, at(8)), None);
        // The viewer moves it: not told, also while Windows is still behind.
        let moved = Some((100, 100, at(16)));
        assert_eq!(p.tell((10, 20), moved, at(20)), None);
        assert_eq!(p.tell((101, 99), moved, at(400)), None);
        // Someone at this computer moves it.
        assert_eq!(p.tell((300, -5), moved, at(408)), Some((300, 0)));
        assert_eq!(p.tell((300, -5), moved, at(416)), None);
        // Slowly: every step.
        assert_eq!(p.tell((301, -5), moved, at(424)), Some((301, 0)));
        assert_eq!(p.tell((301, 4), moved, at(432)), Some((301, 4)));
        // The viewer again, to where it was before.
        let moved = Some((100, 100, at(500)));
        assert_eq!(p.tell((301, 4), moved, at(510)), None);
        assert_eq!(p.tell((100, 100), moved, at(800)), None);
    }
}
