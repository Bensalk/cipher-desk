//! A part of a video picture as the viewer's graphics chip wants it: still in
//! the video's own colours (YUV 4:2:0), all in one block of bytes. That is
//! less than half of what finished screen colours take, and turning it into
//! them is quick work for a graphics chip (`app/shaders/video.frag`).
//!
//! Layout, for a part whose left and top are first rounded down to even
//! numbers (the colours are shared by 2 x 2 pixels), `w` x `h` from there:
//! rows of `stride` bytes ([`stride`]: `w` rounded up to a multiple of 4);
//! first `h` rows of brightness, then `h / 2` (rounded up) rows with U in the
//! first half of the row and V in the second.

use ironrdp_egfx::decode::Yuv420Frame;
use ironrdp_pdu::geometry::ExclusiveRectangle;

/// Bytes per row for a part `w` pixels wide.
#[must_use]
pub fn stride(w: usize) -> usize {
    w.next_multiple_of(4)
}

/// Packs `area` of `picture`. `None` when the area is empty or not inside
/// the picture.
#[must_use]
pub fn pack(picture: &Yuv420Frame, area: &ExclusiveRectangle) -> Option<Vec<u8>> {
    let (left, top) = (usize::from(area.left & !1), usize::from(area.top & !1));
    let (right, bottom) = (usize::from(area.right), usize::from(area.bottom));
    if area.left >= area.right
        || area.top >= area.bottom
        || area.right > picture.width()
        || area.bottom > picture.height()
    {
        return None;
    }
    let (w, h) = (right - left, bottom - top);
    let (stride, half) = (stride(w), stride(w) / 2);
    let (chroma_w, chroma_h) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = Vec::with_capacity(stride * (h + chroma_h));
    for y in top..bottom {
        out.extend_from_slice(picture.luma_row(y)?.get(left..right)?);
        out.resize(out.len().next_multiple_of(stride), 0);
    }
    let columns = left / 2..left / 2 + chroma_w;
    for y in top / 2..top / 2 + chroma_h {
        for row in [picture.u_row(y)?, picture.v_row(y)?] {
            out.extend_from_slice(row.get(columns.clone())?);
            out.resize(out.len().next_multiple_of(half), 0);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn area(left: u16, top: u16, right: u16, bottom: u16) -> ExclusiveRectangle {
        ExclusiveRectangle {
            left,
            top,
            right,
            bottom,
        }
    }

    /// A picture of noise, with rows longer than the picture is wide.
    fn noise(width: u16, height: u16, seed: u32) -> Yuv420Frame {
        let mut x = seed | 1;
        let mut plane = |len: usize| -> Vec<u8> {
            (0..len)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 17;
                    x ^= x << 5;
                    (x >> 8) as u8
                })
                .collect()
        };
        let (w, h) = (usize::from(width), usize::from(height));
        let (luma, chroma) = (w + 7, w.div_ceil(2) + 5);
        let y = plane(luma * h);
        let u = plane(chroma * h.div_ceil(2));
        let v = plane(chroma * h.div_ceil(2));
        Yuv420Frame::new(width, height, y, luma, u, v, chroma).unwrap()
    }

    /// What `video.frag` does, pixel by pixel.
    fn unpack(planes: &[u8], a: &ExclusiveRectangle) -> Vec<u8> {
        let (w, h) = (usize::from(a.right - a.left), usize::from(a.bottom - a.top));
        let (odd_x, odd_y) = (usize::from(a.left % 2), usize::from(a.top % 2));
        let (stride, rows) = (stride(w + odd_x), h + odd_y);
        let mut out = Vec::new();
        for y in odd_y..rows {
            for x in odd_x..w + odd_x {
                let luma = f64::from(planes[y * stride + x]) * 256.0;
                let chroma = (rows + y / 2) * stride + x / 2;
                let u = f64::from(planes[chroma]) - 128.0;
                let v = f64::from(planes[chroma + stride / 2]) - 128.0;
                for c in [
                    luma + 403.0 * v,
                    luma - 48.0 * u - 120.0 * v,
                    luma + 475.0 * u,
                ] {
                    out.push((c / 256.0).floor().clamp(0.0, 255.0) as u8);
                }
                out.push(255);
            }
        }
        out
    }

    #[test]
    fn the_chip_gets_everything_for_the_same_colours() {
        for (width, height) in [(64, 48), (63, 47), (5, 3), (2, 2), (1, 1)] {
            let picture = noise(width, height, u32::from(width) * 977);
            for left in 0..width.min(5) {
                for top in 0..height.min(3) {
                    for (right, bottom) in [
                        (width, height),
                        (left + 1, top + 1),
                        (width.max(4) - 3, height),
                    ] {
                        if right <= left || right > width || bottom > height {
                            continue;
                        }
                        let a = area(left, top, right, bottom);
                        let planes = pack(&picture, &a).unwrap();
                        assert_eq!(unpack(&planes, &a), picture.region_to_rgba(&a), "{a:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_whole_screen_is_less_than_half_the_size() {
        let picture = noise(1920, 1080, 3);
        let planes = pack(&picture, &area(0, 0, 1920, 1080)).unwrap();
        assert_eq!(planes.len(), 1920 * 1080 * 3 / 2);
    }

    #[test]
    fn an_area_outside_the_picture_is_refused() {
        let picture = noise(16, 16, 9);
        for a in [area(0, 0, 17, 16), area(0, 0, 16, 18), area(4, 4, 4, 8)] {
            assert!(pack(&picture, &a).is_none(), "{a:?}");
        }
    }
}
