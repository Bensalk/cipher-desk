//! "Sharp when still" for the "Video" level.
//!
//! H.264 shares each colour between 2 x 2 pixels and loses fine detail, which
//! shows on still text and icons. So the host keeps track, in squares of the
//! screen ([`Tiles`]), of what the viewer has: a square that stopped moving is
//! sent once more as an exact copy (RDP 6.0 Planar, lossless), and video then
//! leaves it alone until it changes again. Small changes (typing) go out as
//! exact copies right away, without H.264.
//!
//! Exact copies wait for room on the line: one batch at a time, sized by how
//! fast the viewer confirms them ([`Batches`]), so typing and video never
//! queue behind them for long.

use std::time::{Duration, Instant};

use ironrdp_egfx::pdu::Avc420Region;
use ironrdp_graphics::rdp6::{BgrAChannels, BitmapStreamEncoder};
use ironrdp_pdu::geometry::ExclusiveRectangle;

use crate::frames::{Area, Shot};

/// Side of a square, in pixels.
const TILE: usize = 64;
/// A square is still once it did not change for this long.
const STILL_AFTER: Duration = Duration::from_millis(250);
/// Pictures given to the encoder after which a change has surely come out as
/// H.264: a graphics chip gives each picture out a little later.
const LAG_PICTURES: u64 = 4;
/// Squares read from a picture at a time for exact copies.
const READ_AT_ONCE: usize = 32;
/// Most rectangles repainted from one video picture; more become one box.
const MAX_REGIONS: usize = 48;
/// A change of at most this many squares may go out as exact copies instead
/// of video, if they are at most [`DIRECT_BYTES`].
pub(crate) const DIRECT_TILES: usize = 8;
pub(crate) const DIRECT_BYTES: usize = 48 * 1024;

#[derive(Clone, Copy)]
struct Tile {
    changed_at: Instant,
    /// The picture given to the encoder that brought the last change, while
    /// H.264 has to paint it.
    picture: Option<u64>,
    /// The viewer has the exact pixels.
    sharp: bool,
}

/// What the viewer has of the screen, square by square.
pub(crate) struct Tiles {
    width: usize,
    height: usize,
    tiles: Vec<Tile>,
    /// Pictures given to the encoder so far.
    pictures: u64,
}

impl Tiles {
    /// Nothing on the viewer yet.
    pub(crate) fn new(width: u16, height: u16, now: Instant) -> Self {
        let (width, height) = (usize::from(width), usize::from(height));
        let soft = Tile {
            changed_at: now,
            picture: None,
            sharp: false,
        };
        Self {
            width,
            height,
            tiles: vec![soft; width.div_ceil(TILE) * height.div_ceil(TILE)],
            pictures: 0,
        }
    }

    pub(crate) fn fits(&self, width: u16, height: u16) -> bool {
        (self.width, self.height) == (usize::from(width), usize::from(height))
    }

    fn columns(&self) -> usize {
        self.width.div_ceil(TILE)
    }

    /// Left, top, right, bottom of a square in pixels (right and bottom
    /// exclusive).
    fn bounds(&self, tile: usize) -> (usize, usize, usize, usize) {
        let (x, y) = (tile % self.columns() * TILE, tile / self.columns() * TILE);
        (
            x,
            y,
            (x + TILE).min(self.width),
            (y + TILE).min(self.height),
        )
    }

    fn rectangle(&self, tile: usize) -> ExclusiveRectangle {
        let (left, top, right, bottom) = self.bounds(tile);
        rectangle(left, top, right, bottom)
    }

    /// Every square.
    pub(crate) fn all(&self) -> Vec<usize> {
        (0..self.tiles.len()).collect()
    }

    /// The squares that differ between two pictures of this size (BGRA).
    /// Pictures of another size differ everywhere.
    pub(crate) fn changed(&self, old: &[u8], new: &[u8]) -> Vec<usize> {
        let stride = self.width * 4;
        if stride == 0 || old.len() != new.len() || new.len() != stride * self.height {
            return self.all();
        }
        let mut changed = Vec::new();
        let band = stride * TILE;
        let mut differs = vec![false; self.columns()];
        for (row, (a, b)) in old.chunks(band).zip(new.chunks(band)).enumerate() {
            differs.fill(false);
            for (a, b) in a.chunks_exact(stride).zip(b.chunks_exact(stride)) {
                if a == b {
                    continue;
                }
                let squares = a.chunks(TILE * 4).zip(b.chunks(TILE * 4));
                for (d, (a, b)) in differs.iter_mut().zip(squares) {
                    *d = *d || a != b;
                }
            }
            let first = row * self.columns();
            changed.extend(
                differs
                    .iter()
                    .enumerate()
                    .filter(|(_, d)| **d)
                    .map(|(i, _)| first + i),
            );
        }
        changed
    }

    /// A picture went to the encoder; `changed` are its new squares.
    pub(crate) fn encoded(&mut self, changed: &[usize], now: Instant) {
        self.pictures += 1;
        for &i in changed {
            if let Some(t) = self.tiles.get_mut(i) {
                *t = Tile {
                    changed_at: now,
                    picture: Some(self.pictures),
                    sharp: false,
                };
            }
        }
    }

    /// The viewer now gets the exact pixels of these squares. H.264 still
    /// inside the encoder is older: it must not paint them any more.
    pub(crate) fn sharpened(&mut self, tiles: impl IntoIterator<Item = usize>) {
        for i in tiles {
            if let Some(t) = self.tiles.get_mut(i) {
                t.picture = None;
                t.sharp = true;
            }
        }
    }

    /// The change of this square may still come out of the encoder.
    fn moving(&self, t: &Tile) -> bool {
        t.picture.is_some_and(|p| self.pictures - p < LAG_PICTURES)
    }

    /// Any square without its exact pixels.
    pub(crate) fn any_soft(&self) -> bool {
        self.tiles.iter().any(|t| !t.sharp)
    }

    /// What the next H.264 picture paints on the viewer: the squares changed
    /// lately, and with `all_soft` every one that is not exact. Never empty
    /// (an empty list would mean the whole screen).
    pub(crate) fn video_regions(&self, all_soft: bool) -> Vec<ExclusiveRectangle> {
        let wanted: Vec<bool> = self
            .tiles
            .iter()
            .map(|t| self.moving(t) || (all_soft && !t.sharp))
            .collect();
        let columns = self.columns().max(1);
        // Runs of squares in a row, joined with an equal run right above.
        let mut boxes: Vec<(usize, usize, usize, usize)> = Vec::new();
        for (row, line) in wanted.chunks(columns).enumerate() {
            let mut at = 0;
            while at < line.len() {
                let run = line[at..].iter().take_while(|w| **w).count();
                if run == 0 {
                    at += 1;
                    continue;
                }
                match boxes
                    .iter_mut()
                    .rev()
                    .find(|b| b.0 == at && b.2 == at + run && b.3 == row)
                {
                    Some(above) => above.3 = row + 1,
                    None => boxes.push((at, row, at + run, row + 1)),
                }
                at += run;
            }
        }
        if boxes.len() > MAX_REGIONS {
            boxes = boxes
                .into_iter()
                .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
                .into_iter()
                .collect();
        }
        if boxes.is_empty() {
            boxes.push((0, 0, 1, 1));
        }
        boxes
            .into_iter()
            .map(|(l, t, r, b)| {
                rectangle(
                    l * TILE,
                    t * TILE,
                    (r * TILE).min(self.width),
                    (b * TILE).min(self.height),
                )
            })
            .collect()
    }

    /// H.264 was painted over these areas: nothing there is exact now.
    pub(crate) fn painted_by_video(&mut self, regions: &[ExclusiveRectangle]) {
        for i in 0..self.tiles.len() {
            let r = self.rectangle(i);
            if regions.iter().any(|v| {
                v.left < r.right && r.left < v.right && v.top < r.bottom && r.top < v.bottom
            }) {
                self.tiles[i].sharp = false;
            }
        }
    }

    /// Squares that stopped moving and still need their exact copy.
    /// `encoder_empty`: the encoder holds no picture any more.
    pub(crate) fn still(
        &self,
        now: Instant,
        encoder_empty: bool,
    ) -> impl Iterator<Item = usize> + '_ {
        self.tiles.iter().enumerate().filter_map(move |(i, t)| {
            let settled = encoder_empty || !self.moving(t);
            let still = now.saturating_duration_since(t.changed_at) >= STILL_AFTER;
            (!t.sharp && settled && still).then_some(i)
        })
    }

    /// Exact copies of `tiles` from a picture of this size, in order, until
    /// `limit` bytes are reached (always at least one).
    pub(crate) fn copies(
        &self,
        tiles: impl Iterator<Item = usize>,
        picture: &Shot,
        limit: usize,
    ) -> Vec<Copy> {
        let mut copies = Vec::new();
        let mut bytes = 0;
        let tiles: Vec<usize> = tiles.collect();
        // A few at a time: how many fit is only known once they are made.
        for some in tiles.chunks(READ_AT_ONCE) {
            if bytes >= limit {
                break;
            }
            let boxes: Vec<Area> = some
                .iter()
                .map(|tile| {
                    let (left, top, right, bottom) = self.bounds(*tile);
                    (left, top, right - left, bottom - top)
                })
                .collect();
            let Some(pixels) = picture.boxes(&boxes) else {
                break;
            };
            for (tile, pixels) in some.iter().zip(pixels) {
                if bytes >= limit {
                    break;
                }
                let Some(data) = self.exact(*tile, &pixels) else {
                    return copies;
                };
                bytes += data.len();
                copies.push(Copy {
                    tile: *tile,
                    area: self.rectangle(*tile),
                    data,
                });
            }
        }
        copies
    }

    /// The exact copy of a square with these pixels.
    fn exact(&self, tile: usize, pixels: &[u8]) -> Option<Vec<u8>> {
        let (left, top, right, bottom) = self.bounds(tile);
        // Colours that don't repeat grow a little when compressed.
        let mut data = vec![0; pixels.len() * 2 + 1024];
        let len = BitmapStreamEncoder::new(right - left, bottom - top)
            .encode_bitmap::<BgrAChannels>(pixels, &mut data, true)
            .ok()?;
        data.truncate(len);
        Some(data)
    }
}

/// The exact copy of one square.
pub(crate) struct Copy {
    pub(crate) tile: usize,
    pub(crate) area: ExclusiveRectangle,
    pub(crate) data: Vec<u8>,
}

fn rectangle(left: usize, top: usize, right: usize, bottom: usize) -> ExclusiveRectangle {
    let to_u16 = |v: usize| u16::try_from(v).unwrap_or(u16::MAX);
    ExclusiveRectangle {
        left: to_u16(left),
        top: to_u16(top),
        right: to_u16(right),
        bottom: to_u16(bottom),
    }
}

/// The same areas as the pipeline wants them with a video picture.
pub(crate) fn avc_regions(areas: &[ExclusiveRectangle], qp: u8, quality: u8) -> Vec<Avc420Region> {
    areas
        .iter()
        .map(|a| Avc420Region::new(a.left, a.top, a.right, a.bottom, qp, quality))
        .collect()
}

const BATCH_START: usize = 32 * 1024;
const BATCH_MIN: usize = 8 * 1024;
const BATCH_MAX: usize = 256 * 1024;
/// Most bytes in a batch while video plays.
const BATCH_BESIDE_VIDEO: usize = 64 * 1024;
/// A batch confirmed this much later than the line's own round trip may grow
/// (`QUICK`) or must shrink (`SLOW`), in ms.
const QUICK_MS: f32 = 40.0;
const SLOW_MS: f32 = 120.0;
/// A batch never confirmed is forgotten after this long.
const LOST_AFTER: Duration = Duration::from_secs(3);

/// How many bytes of exact copies go out at a time. One batch is on its way
/// at once; the next one's size follows how quickly the viewer confirmed it.
pub(crate) struct Batches {
    limit: usize,
    on_the_way: Option<(u32, Instant)>,
}

impl Default for Batches {
    fn default() -> Self {
        Self {
            limit: BATCH_START,
            on_the_way: None,
        }
    }
}

impl Batches {
    pub(crate) fn sent(&mut self, frame_id: u32, at: Instant) {
        self.on_the_way = Some((frame_id, at));
    }

    /// The viewer confirmed `frame_id`. `line_ms`: the line's own round trip.
    pub(crate) fn confirmed(&mut self, frame_id: u32, at: Instant, line_ms: Option<f32>) {
        let Some((_, sent_at)) = self.on_the_way.filter(|(id, _)| *id == frame_id) else {
            return;
        };
        self.on_the_way = None;
        let took = at.saturating_duration_since(sent_at).as_secs_f32() * 1000.0;
        let extra = took - line_ms.unwrap_or(0.0);
        if extra <= QUICK_MS {
            self.limit = (self.limit * 2).min(BATCH_MAX);
        } else if extra >= SLOW_MS {
            self.limit = (self.limit / 2).max(BATCH_MIN);
        }
    }

    /// A batch is still on its way.
    pub(crate) fn busy(&self, now: Instant) -> bool {
        self.on_the_way
            .is_some_and(|(_, at)| now.saturating_duration_since(at) < LOST_AFTER)
    }

    /// Bytes the next batch may have.
    pub(crate) fn limit(&self, video_plays: bool) -> usize {
        if video_plays {
            self.limit.min(BATCH_BESIDE_VIDEO)
        } else {
            self.limit
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn changes_are_found_square_by_square() {
        let t = Tiles::new(200, 100, Instant::now());
        let a = vec![7u8; 200 * 100 * 4];
        assert!(t.changed(&a, &a).is_empty());
        let mut b = a.clone();
        b[(99 * 200 + 199) * 4] = 9; // last pixel: last square
        b[(10 * 200 + 70) * 4 + 2] = 9; // second square
        assert_eq!(t.changed(&a, &b), [1, 7]);
        // Another size: everything.
        assert_eq!(t.changed(&a[4..], &b).len(), 8);
    }

    fn in_memory(width: u16, height: u16, bgra: &[u8]) -> Shot {
        Shot::Memory(crate::frames::Frame {
            width,
            height,
            bgra: bgra.to_vec(),
        })
    }

    #[test]
    fn exact_copies_are_exact() {
        // Noise, the hardest case for compression, and a size that is no
        // multiple of the squares.
        let (w, h) = (150usize, 70usize);
        let mut n = 1u32;
        let bgra: Vec<u8> = (0..w * h * 4)
            .map(|_| {
                n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                n.to_be_bytes()[0]
            })
            .collect();
        let t = Tiles::new(150, 70, Instant::now());
        let copies = t.copies(0..6, &in_memory(150, 70, &bgra), usize::MAX);
        assert_eq!(copies.len(), 6);
        for c in copies {
            let (cw, ch) = (
                usize::from(c.area.right - c.area.left),
                usize::from(c.area.bottom - c.area.top),
            );
            let mut rgb = Vec::new();
            ironrdp_graphics::rdp6::BitmapStreamDecoder::default()
                .decode_bitmap_stream_to_rgb24(&c.data, &mut rgb, cw, ch)
                .expect("decodes");
            for y in 0..ch {
                for x in 0..cw {
                    let at = ((usize::from(c.area.top) + y) * w + usize::from(c.area.left) + x) * 4;
                    let got = &rgb[(y * cw + x) * 3..][..3];
                    assert_eq!([got[2], got[1], got[0]], bgra[at..at + 3]);
                }
            }
        }
    }

    #[test]
    fn a_batch_stops_at_its_limit_but_is_never_empty() {
        let picture = in_memory(640, 64, &vec![0u8; 640 * 64 * 4]);
        let t = Tiles::new(640, 64, Instant::now());
        assert_eq!(t.copies(0..10, &picture, 1).len(), 1);
        assert_eq!(t.copies(0..10, &picture, usize::MAX).len(), 10);
    }

    #[test]
    fn the_batch_size_follows_the_line() {
        let t0 = Instant::now();
        let mut b = Batches::default();
        let mut run = |ms: u64| {
            b.sent(1, t0);
            assert!(b.busy(at(t0, 10)));
            b.confirmed(1, at(t0, ms), Some(50.0));
            assert!(!b.busy(at(t0, ms)));
            b.limit(false)
        };
        assert_eq!(run(80), BATCH_START * 2);
        assert_eq!(run(150), BATCH_START * 2);
        assert_eq!(run(400), BATCH_START);
        for _ in 0..10 {
            run(400);
        }
        assert_eq!(run(400), BATCH_MIN);
        for _ in 0..10 {
            run(60);
        }
        assert_eq!(run(60), BATCH_MAX);
        assert_eq!(b.limit(true), BATCH_BESIDE_VIDEO);
        // One that is never confirmed does not stop the rest for good.
        b.sent(2, t0);
        assert!(!b.busy(at(t0, 5000)));
    }

    #[test]
    fn many_scattered_changes_become_one_box() {
        let t0 = Instant::now();
        let mut t = Tiles::new(1920, 1080, t0);
        // A chessboard.
        let some: Vec<usize> = (0..t.tiles.len())
            .filter(|i| (i / 30 + i % 30) % 2 == 0)
            .collect();
        t.encoded(&some, t0);
        assert_eq!(t.video_regions(false).len(), 1);
        // A video window: one box for all its rows.
        let mut t = Tiles::new(1920, 1080, t0);
        let window: Vec<usize> = (3..9)
            .flat_map(|y| (5..15).map(move |x| y * 30 + x))
            .collect();
        t.encoded(&window, t0);
        assert_eq!(t.video_regions(false), [rectangle(320, 192, 960, 576)]);
    }

    /// A made-up host, encoder and viewer: random squares change, the encoder
    /// gives pictures out late, and the viewer is painted as told. Whatever
    /// is marked exact must be exact at every moment, and a screen left alone
    /// must become exact everywhere.
    #[test]
    fn what_counts_as_sharp_is_exactly_the_screen() {
        const N: usize = 6 * 4;
        let mut n = 7u32;
        let mut random = move |below: usize| {
            n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            usize::try_from(n >> 16).unwrap_or(0) % below
        };
        for run in 0..400 {
            let lag = run % 4;
            let t0 = Instant::now();
            let mut tiles = Tiles::new(6 * 64, 4 * 64, t0);
            // Content number of each square; the viewer's is exact or soft.
            let mut screen = [0u32; N];
            let mut last = [0u32; N];
            let mut viewer = [(u32::MAX, false); N];
            let mut encoder: std::collections::VecDeque<[u32; N]> = Default::default();
            let mut first = true;
            for step in 0..260u64 {
                let now = at(t0, step * 33);
                // Busy for a while, then left alone.
                if step < 150 && random(3) > 0 {
                    let most = if random(4) == 0 { N } else { 3 };
                    for _ in 0..=random(most) {
                        screen[random(N)] += 1;
                    }
                }
                let changed: Vec<usize> =
                    (0..N).filter(|&i| first || screen[i] != last[i]).collect();
                let whole = first || (step % 60 == 0 && tiles.any_soft());
                if !first
                    && encoder.is_empty()
                    && !changed.is_empty()
                    && changed.len() <= DIRECT_TILES
                    && random(2) == 0
                {
                    for &i in &changed {
                        viewer[i] = (screen[i], true);
                    }
                    tiles.sharpened(changed);
                    last = screen;
                } else if !changed.is_empty() || !encoder.is_empty() || whole {
                    tiles.encoded(&changed, now);
                    last = screen;
                    encoder.push_back(screen);
                    let idle = changed.is_empty();
                    // Late pictures come out; without changes it runs empty.
                    let mut out = Vec::new();
                    while encoder.len() > lag || (idle && !encoder.is_empty()) {
                        out.extend(encoder.pop_front());
                        if !idle {
                            break;
                        }
                    }
                    if let Some(picture) = out.last() {
                        let areas = if first {
                            vec![rectangle(0, 0, 6 * 64, 4 * 64)]
                        } else {
                            tiles.video_regions(whole)
                        };
                        for (i, v) in viewer.iter_mut().enumerate() {
                            let r = tiles.rectangle(i);
                            if areas.iter().any(|a| {
                                a.left <= r.left
                                    && a.right >= r.right
                                    && a.top <= r.top
                                    && a.bottom >= r.bottom
                            }) {
                                *v = (picture[i], false);
                            }
                        }
                        tiles.painted_by_video(&areas);
                        first = false;
                    }
                }
                if !first {
                    let some: Vec<usize> = tiles
                        .still(now, encoder.is_empty())
                        .take(1 + random(5))
                        .collect();
                    for &i in &some {
                        viewer[i] = (last[i], true);
                    }
                    tiles.sharpened(some);
                }
                for (i, t) in tiles.tiles.iter().enumerate() {
                    assert!(
                        !t.sharp || viewer[i] == (last[i], true),
                        "run {run}, step {step}, square {i}: not exact"
                    );
                }
            }
            assert!(!tiles.any_soft(), "run {run}: not everything became sharp");
            assert!(viewer.iter().zip(screen).all(|(v, s)| *v == (s, true)));
        }
    }
}
