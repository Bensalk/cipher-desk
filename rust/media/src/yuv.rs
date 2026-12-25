//! Colour conversion between the screen's BGRA pixels and the NV12 pictures
//! H.264 encoders and decoders work with.
//!
//! The graphics pipeline specifies full-range BT.709 for AVC420 pictures
//! ([MS-RDPEGFX] 3.3.8.3.1), and the viewer converts back with that same
//! transform, so the host must convert with it too.

use ironrdp_egfx::decode::Yuv420Frame;

/// Encoders work on whole 16 x 16 blocks: pictures are padded to this.
pub const BLOCK: u16 = 16;

/// `v` rounded up to a whole number of blocks (at least one block).
#[must_use]
pub fn padded(v: u16) -> u16 {
    v.max(1).div_ceil(BLOCK).saturating_mul(BLOCK)
}

/// Fixed-point (x256) BT.709 full-range coefficients.
const Y_R: i32 = 54;
const Y_G: i32 = 183;
const Y_B: i32 = 19;
const U_R: i32 = -29;
const U_G: i32 = -99;
const U_B: i32 = 128;
const V_R: i32 = 128;
const V_G: i32 = -116;
const V_B: i32 = -12;

fn clamp(v: i32) -> u8 {
    u8::try_from(v.clamp(0, 255)).unwrap_or(u8::MAX)
}

/// Converts a `width` x `height` BGRA picture (4 bytes per pixel, rows
/// packed) into NV12 at the padded size ([`padded`]), into `out`. The
/// padding repeats the last column and row, so the edges stay clean.
///
/// Large pictures are split between the processor's cores (each part is
/// a band of whole row pairs), so a big screen does not hold up the video.
///
/// Returns the padded width and height, or `None` when `bgra` is too short.
pub fn bgra_to_nv12(bgra: &[u8], width: u16, height: u16, out: &mut Vec<u8>) -> Option<(u16, u16)> {
    let (w, h) = (usize::from(width), usize::from(height));
    if w == 0 || h == 0 || bgra.len() < w * h * 4 {
        return None;
    }
    let (pw, ph) = (padded(width), padded(height));
    let (pwu, phu) = (usize::from(pw), usize::from(ph));
    out.clear();
    out.resize(pwu * phu * 3 / 2, 0);
    let (luma, chroma) = out.split_at_mut(pwu * phu);
    let src = bgra.get(..w * h * 4)?;
    let pairs = phu / 2;
    let parts = if pairs >= MIN_PAIRS_PER_PART * 2 {
        std::thread::available_parallelism()
            .map_or(1, std::num::NonZero::get)
            .clamp(1, MAX_PARTS)
    } else {
        1
    };
    let per = pairs.div_ceil(parts).max(1);
    if parts == 1 {
        convert_rows(src, w, h, pwu, 0, luma, chroma);
    } else {
        std::thread::scope(|scope| {
            let bands = luma
                .chunks_mut(per * 2 * pwu)
                .zip(chroma.chunks_mut(per * pwu))
                .enumerate();
            for (i, (l, c)) in bands {
                scope.spawn(move || convert_rows(src, w, h, pwu, i * per, l, c));
            }
        });
    }
    Some((pw, ph))
}

/// At most this many parts work on one picture at the same time.
const MAX_PARTS: usize = 4;
/// Pictures with fewer row pairs than twice this are converted in one part.
const MIN_PAIRS_PER_PART: usize = 64;

/// Converts the row pairs starting at `first_pair` into `luma` (two padded
/// rows per pair) and `chroma` (one interleaved row per pair). `src` holds
/// `w` x `h` BGRA pixels; positions past its edges repeat the last ones.
fn convert_rows(
    src: &[u8],
    w: usize,
    h: usize,
    pw: usize,
    first_pair: usize,
    luma: &mut [u8],
    chroma: &mut [u8],
) {
    let row = |y: usize| -> &[u8] {
        let y = y.min(h - 1);
        src.get(y * w * 4..(y + 1) * w * 4).unwrap_or(&[])
    };
    let pixel = |r: &[u8], x: usize| -> (i32, i32, i32) {
        let i = x.min(w - 1) * 4;
        match r.get(i..i + 3) {
            Some([b, g, rr]) => (i32::from(*rr), i32::from(*g), i32::from(*b)),
            _ => (0, 0, 0),
        }
    };
    let lum = |(r, g, b): (i32, i32, i32)| clamp((Y_R * r + Y_G * g + Y_B * b + 128) >> 8);
    let pairs = luma
        .chunks_exact_mut(2 * pw)
        .zip(chroma.chunks_exact_mut(pw));
    for (k, (lrows, crow)) in pairs.enumerate() {
        let y0 = (first_pair + k) * 2;
        let (r0, r1) = (row(y0), row(y0 + 1));
        let (l0, l1) = lrows.split_at_mut(pw);
        let blocks = l0
            .chunks_exact_mut(2)
            .zip(l1.chunks_exact_mut(2))
            .zip(crow.chunks_exact_mut(2))
            .enumerate();
        for (cx, ((top, bottom), uv)) in blocks {
            let x = cx * 2;
            let p = [
                pixel(r0, x),
                pixel(r0, x + 1),
                pixel(r1, x),
                pixel(r1, x + 1),
            ];
            if let ([t0, t1], [b0, b1]) = (top, bottom) {
                *t0 = lum(p[0]);
                *t1 = lum(p[1]);
                *b0 = lum(p[2]);
                *b1 = lum(p[3]);
            }
            // Average of the 2 x 2 block this chroma sample covers.
            let (r, g, b) = p
                .iter()
                .fold((0, 0, 0), |(r, g, b), q| (r + q.0, g + q.1, b + q.2));
            let u = (U_R * r + U_G * g + U_B * b + 512) >> 10;
            let v = (V_R * r + V_G * g + V_B * b + 512) >> 10;
            if let [pu, pv] = uv {
                *pu = clamp(u + 128);
                *pv = clamp(v + 128);
            }
        }
    }
}

/// Splits an NV12 picture (`stride` bytes per row, luma rows then the
/// interleaved chroma rows) into the separate planes the graphics pipeline
/// converts to RGB.
pub fn nv12_to_yuv420(data: &[u8], width: u16, height: u16, stride: usize) -> Option<Yuv420Frame> {
    nv12_to_yuv420_at(
        data,
        width,
        height,
        stride,
        stride.checked_mul(usize::from(height))?,
    )
}

/// As [`nv12_to_yuv420`], with the colour rows starting at byte
/// `chroma_at` (graphics chips often keep a few spare rows after the
/// brightness rows, e.g. 1088 rows for a 1080-row picture).
pub fn nv12_to_yuv420_at(
    data: &[u8],
    width: u16,
    height: u16,
    stride: usize,
    chroma_at: usize,
) -> Option<Yuv420Frame> {
    let (w, h) = (usize::from(width), usize::from(height));
    if w == 0 || h == 0 || stride < w {
        return None;
    }
    let cw = w.div_ceil(2);
    let ch = h.div_ceil(2);
    let luma_len = stride.checked_mul(h)?;
    if chroma_at < luma_len {
        return None;
    }
    let chroma = data.get(chroma_at..)?;
    if chroma.len() < stride.checked_mul(ch.saturating_sub(1))? + cw * 2 {
        return None;
    }

    let mut y = Vec::with_capacity(w * h);
    for row in data.get(..luma_len)?.chunks(stride).take(h) {
        y.extend_from_slice(row.get(..w)?);
    }
    let mut u = Vec::with_capacity(cw * ch);
    let mut v = Vec::with_capacity(cw * ch);
    for row in chroma.chunks(stride).take(ch) {
        for pair in row.get(..cw * 2)?.chunks_exact(2) {
            u.push(pair[0]);
            v.push(pair[1]);
        }
    }
    Yuv420Frame::new(width, height, y, w, u, v, cw).ok()
}

/// As [`nv12_to_yuv420_at`] for pictures whose colours are two planes of
/// half-width rows ("I420"): blue from byte `chroma_at`, then red. `rows`:
/// rows of brightness kept, spare ones included.
pub fn i420_to_yuv420_at(
    data: &[u8],
    width: u16,
    height: u16,
    stride: usize,
    chroma_at: usize,
    rows: usize,
) -> Option<Yuv420Frame> {
    let (w, h) = (usize::from(width), usize::from(height));
    if w == 0 || h == 0 || stride < w || rows < h || chroma_at < stride.checked_mul(h)? {
        return None;
    }
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let chroma_stride = stride.div_ceil(2);
    let plane = |from: usize, step: usize, wide: usize, high: usize| {
        let mut out = Vec::with_capacity(wide * high);
        for row in 0..high {
            let start = from.checked_add(step.checked_mul(row)?)?;
            out.extend_from_slice(data.get(start..start.checked_add(wide)?)?);
        }
        Some(out)
    };
    let red_at = chroma_at.checked_add(chroma_stride.checked_mul(rows.div_ceil(2))?)?;
    let y = plane(0, stride, w, h)?;
    let u = plane(chroma_at, chroma_stride, cw, ch)?;
    let v = plane(red_at, chroma_stride, cw, ch)?;
    Yuv420Frame::new(width, height, y, w, u, v, cw).ok()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use ironrdp_pdu::geometry::ExclusiveRectangle;

    fn picture(w: u16, h: u16) -> Vec<u8> {
        let mut bgra = Vec::new();
        for y in 0..usize::from(h) {
            for x in 0..usize::from(w) {
                // Smooth gradients (H.264-friendly) in all three colours.
                let b = u8::try_from((x * 255) / usize::from(w)).unwrap();
                let g = u8::try_from((y * 255) / usize::from(h)).unwrap();
                let r = u8::try_from(((x + y) * 255) / usize::from(w + h)).unwrap();
                bgra.extend_from_slice(&[b, g, r, 0xFF]);
            }
        }
        bgra
    }

    /// The earlier, one-pixel-at-a-time conversion (the new one must match it).
    /// Converts a `width` x `height` BGRA picture (4 bytes per pixel, rows
    /// packed) into NV12 at the padded size ([`padded`]), into `out`. The
    /// padding repeats the last column and row, so the edges stay clean.
    ///
    /// Returns the padded width and height, or `None` when `bgra` is too short.
    fn reference_nv12(
        bgra: &[u8],
        width: u16,
        height: u16,
        out: &mut Vec<u8>,
    ) -> Option<(u16, u16)> {
        let (w, h) = (usize::from(width), usize::from(height));
        if w == 0 || h == 0 || bgra.len() < w * h * 4 {
            return None;
        }
        let (pw, ph) = (padded(width), padded(height));
        let (pwu, phu) = (usize::from(pw), usize::from(ph));
        out.clear();
        out.resize(pwu * phu * 3 / 2, 0);
        let (luma, chroma) = out.split_at_mut(pwu * phu);

        // Source pixel for padded coordinates (edges repeated).
        let px = |x: usize, y: usize| -> (i32, i32, i32) {
            let i = (y.min(h - 1) * w + x.min(w - 1)) * 4;
            match bgra.get(i..i + 3) {
                Some([b, g, r]) => (i32::from(*r), i32::from(*g), i32::from(*b)),
                _ => (0, 0, 0),
            }
        };

        for (y, row) in luma.chunks_exact_mut(pwu).enumerate() {
            for (x, out_px) in row.iter_mut().enumerate() {
                let (r, g, b) = px(x, y);
                *out_px = clamp((Y_R * r + Y_G * g + Y_B * b + 128) >> 8);
            }
        }
        for (cy, row) in chroma.chunks_exact_mut(pwu).enumerate() {
            for (cx, pair) in row.chunks_exact_mut(2).enumerate() {
                // Average of the 2 x 2 block this chroma sample covers.
                let (mut r, mut g, mut b) = (0, 0, 0);
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (pr, pg, pb) = px(cx * 2 + dx, cy * 2 + dy);
                    r += pr;
                    g += pg;
                    b += pb;
                }
                let u = (U_R * r + U_G * g + U_B * b + 512) >> 10;
                let v = (V_R * r + V_G * g + V_B * b + 512) >> 10;
                if let [pu, pv] = pair {
                    *pu = clamp(u + 128);
                    *pv = clamp(v + 128);
                }
            }
        }
        Some((pw, ph))
    }

    #[test]
    fn the_split_conversion_matches_the_simple_one() {
        for (w, h) in [
            (70, 37),
            (16, 16),
            (1920, 1080),
            (2560, 1440),
            (1366, 768),
            (33, 300),
        ] {
            let bgra = picture(w, h);
            let (mut fast, mut simple) = (Vec::new(), Vec::new());
            assert_eq!(
                bgra_to_nv12(&bgra, w, h, &mut fast),
                reference_nv12(&bgra, w, h, &mut simple)
            );
            assert!(fast == simple, "{w}x{h} differs");
        }
    }

    #[test]
    fn sizes_are_padded_to_whole_blocks() {
        assert_eq!(padded(1920), 1920);
        assert_eq!(padded(1080), 1088);
        assert_eq!(padded(1366), 1376);
        assert_eq!(padded(1), 16);
        assert_eq!(padded(0), 16);
    }

    #[test]
    fn colours_survive_the_round_trip_through_nv12() {
        let (w, h) = (70, 37); // odd sizes on purpose: padding and edge chroma
        let bgra = picture(w, h);
        let mut nv12 = Vec::new();
        let (pw, ph) = bgra_to_nv12(&bgra, w, h, &mut nv12).unwrap();
        assert_eq!((pw, ph), (80, 48));
        assert_eq!(nv12.len(), 80 * 48 * 3 / 2);

        let frame = nv12_to_yuv420(&nv12, pw, ph, usize::from(pw)).unwrap();
        let rgba = frame.to_rgba();
        assert_eq!((rgba.width(), rgba.height()), (80, 48));
        let data = rgba.data();
        let mut worst = 0u8;
        for y in 0..usize::from(h) {
            for x in 0..usize::from(w) {
                let src = &bgra[(y * usize::from(w) + x) * 4..][..3];
                let got = &data[(y * usize::from(pw) + x) * 4..][..3];
                // src is BGR, got is RGB.
                for (a, b) in [(src[2], got[0]), (src[1], got[1]), (src[0], got[2])] {
                    worst = worst.max(a.abs_diff(b));
                }
            }
        }
        // Chroma is shared by 2 x 2 pixels, so a few steps of difference are expected.
        assert!(worst <= 12, "colour changed too much: {worst}");
    }

    #[test]
    fn grey_stays_grey() {
        let bgra = [128u8, 128, 128, 255].repeat(16 * 16);
        let mut nv12 = Vec::new();
        bgra_to_nv12(&bgra, 16, 16, &mut nv12).unwrap();
        assert!(nv12[..256].iter().all(|&v| v == 128));
        assert!(nv12[256..].iter().all(|&v| v == 128));
    }

    #[test]
    fn short_or_empty_input_is_refused() {
        let mut out = Vec::new();
        assert!(bgra_to_nv12(&[0; 12], 2, 2, &mut out).is_none());
        assert!(bgra_to_nv12(&[], 0, 0, &mut out).is_none());
        assert!(nv12_to_yuv420(&[0; 10], 16, 16, 16).is_none());
        assert!(nv12_to_yuv420(&[0; 384], 16, 16, 8).is_none());
    }

    #[test]
    fn nv12_with_spare_rows_reads_colour_after_them() {
        // 4x2 picture, stride 4, stored with 4 brightness rows (2 spare).
        let mut data = vec![10u8; 4 * 4];
        data.extend_from_slice(&[1, 2, 3, 4]); // one colour row: U V U V
        data.extend_from_slice(&[0; 4]); // spare colour row
        let f = nv12_to_yuv420_at(&data, 4, 2, 4, 16).unwrap();
        assert_eq!(f.u_row(0).unwrap(), &[1, 3]);
        assert_eq!(f.v_row(0).unwrap(), &[2, 4]);
        // Reading right after the picture's rows would hit the spare
        // brightness rows (10) instead.
        let g = nv12_to_yuv420(&data, 4, 2, 4).unwrap();
        assert_eq!(g.u_row(0).unwrap(), &[10, 10]);
        assert!(nv12_to_yuv420_at(&data, 4, 2, 4, 4).is_none());
    }

    #[test]
    fn strides_wider_than_the_picture_are_skipped() {
        let (w, h, stride) = (16u16, 16u16, 32usize);
        let mut data = vec![0u8; stride * 16 * 3 / 2];
        for row in 0..16 {
            data[row * stride..row * stride + 16].fill(200);
        }
        for row in 0..8 {
            let start = 16 * stride + row * stride;
            data[start..start + 16].copy_from_slice(&[90, 160].repeat(8));
        }
        let f = nv12_to_yuv420(&data, w, h, stride).unwrap();
        assert!(f.luma_row(3).unwrap().iter().all(|&v| v == 200));
        assert!(f.u_row(2).unwrap().iter().all(|&v| v == 90));
        assert!(f.v_row(2).unwrap().iter().all(|&v| v == 160));
    }

    /// The viewer's colour conversion (our copy of ironrdp-egfx, converting
    /// in blocks and on several cores) gives exactly the pixels of the
    /// transform MS-RDPEGFX specifies, one pixel at a time.
    #[test]
    fn fast_colour_conversion_matches_the_specified_transform() {
        fn channel(v: i32) -> u8 {
            u8::try_from(v.clamp(0, 255)).unwrap()
        }
        fn reference(f: &Yuv420Frame, r: &ExclusiveRectangle) -> Vec<u8> {
            let right = usize::from(r.right.min(f.width()));
            let bottom = usize::from(r.bottom.min(f.height()));
            let mut out = Vec::new();
            for row in usize::from(r.top)..bottom {
                let (y, u, v) = (
                    f.luma_row(row).unwrap(),
                    f.u_row(row / 2).unwrap(),
                    f.v_row(row / 2).unwrap(),
                );
                for col in usize::from(r.left)..right {
                    let l = 256 * i32::from(y[col]);
                    let cu = i32::from(u[col / 2]) - 128;
                    let cv = i32::from(v[col / 2]) - 128;
                    out.extend_from_slice(&[
                        channel((l + 403 * cv) >> 8),
                        channel((l - 48 * cu - 120 * cv) >> 8),
                        channel((l + 475 * cu) >> 8),
                        0xFF,
                    ]);
                }
            }
            out
        }
        let mut seed = 7u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            u8::try_from(seed >> 24).unwrap()
        };
        for (w, h) in [(1u16, 1u16), (3, 5), (17, 9), (640, 480), (1921, 1081)] {
            let (wu, hu) = (usize::from(w), usize::from(h));
            let (cw, ch) = (wu.div_ceil(2), hu.div_ceil(2));
            let y: Vec<u8> = (0..wu * hu).map(|_| next()).collect();
            let u: Vec<u8> = (0..cw * ch).map(|_| next()).collect();
            let v: Vec<u8> = (0..cw * ch).map(|_| next()).collect();
            let f = Yuv420Frame::new(w, h, y, wu, u, v, cw).unwrap();
            let whole = ExclusiveRectangle {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            let odd = ExclusiveRectangle {
                left: (w / 3) | 1,
                top: h / 4,
                right: w - w / 5,
                bottom: h,
            };
            let past = ExclusiveRectangle {
                left: w / 2,
                top: h / 2,
                right: w + 40,
                bottom: h + 40,
            };
            for r in [&whole, &odd, &past] {
                assert_eq!(f.region_to_rgba(r), reference(&f, r), "{w}x{h} {r:?}");
            }
            assert_eq!(f.to_rgba().data(), reference(&f, &whole).as_slice());
        }
    }
}
