//! Reads the picture size from an H.264 stream and tells the decoder to give
//! out every picture at once.
//!
//! A decoder may hold pictures back in case later ones have to be shown
//! first. The streams here never do that, but few encoders say so, and phone
//! and tablet decoders then wait for several pictures. The stream's own
//! header (SPS, "sequence parameter set") has a field for it:
//! [`shown_at_once`] fills it in. (ITU-T H.264, 7.3.2.1.1 and annex E.)
//!
//! The data comes from the network: everything is bounds-checked, and a
//! header that makes no sense is left as it is.

/// Largest picture side taken for real.
const MOST_PIXELS: u32 = 8192;

/// What the decoder needs to know before it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureSize {
    pub width: u16,
    pub height: u16,
}

/// The NAL units of an Annex B stream, without their start codes.
pub fn units(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = after_start_code(data);
    core::iter::from_fn(move || {
        let now = rest?;
        let end = now
            .windows(3)
            .position(|w| w[0] == 0 && w[1] == 0 && w[2] <= 1)
            .unwrap_or(now.len());
        let (unit, tail) = now.split_at(end);
        rest = after_start_code(tail);
        Some(unit)
    })
    .filter(|u| !u.is_empty())
}

fn after_start_code(data: &[u8]) -> Option<&[u8]> {
    let at = data.windows(3).position(|w| w == [0, 0, 1])?;
    data.get(at + 3..).filter(|d| !d.is_empty())
}

/// The kind of a NAL unit: 7 is the SPS, 8 the PPS, 5 a picture that stands
/// on its own.
pub const SPS: u8 = 7;
pub const PPS: u8 = 8;

pub fn kind(unit: &[u8]) -> u8 {
    unit.first().map_or(0, |b| b & 0x1F)
}

/// Reads an SPS (without start code) and returns the picture size and the
/// same SPS saying that no picture is held back. `None` when it can't be
/// understood.
pub fn shown_at_once(sps: &[u8]) -> Option<(PictureSize, Vec<u8>)> {
    if kind(sps) != SPS {
        return None;
    }
    let raw = without_escapes(sps);
    let mut r = Reader { data: &raw, at: 8 };
    let profile = r.bits(8)?;
    r.skip(16)?; // constraint flags and level
    r.ue()?; // id
    let mut chroma = 1;
    let mut separate = false;
    if matches!(
        profile,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma = r.ue()?;
        if chroma == 3 {
            separate = r.flag()?;
        }
        r.ue()?; // bit depth, brightness
        r.ue()?; // ... and colour
        r.skip(1)?;
        if r.flag()? {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if r.flag()? {
                    skip_scaling_list(&mut r, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    r.ue()?; // frame number bits
    match r.ue()? {
        0 => {
            r.ue()?;
        }
        1 => {
            r.skip(1)?;
            r.ue()?;
            r.ue()?;
            let cycle = r.ue()?;
            if cycle > 255 {
                return None;
            }
            for _ in 0..cycle {
                r.ue()?;
            }
        }
        2 => {}
        _ => return None,
    }
    let references = r.ue()?;
    if references > 16 {
        return None;
    }
    r.skip(1)?;
    let wide = r.ue()?.checked_add(1)?.checked_mul(16)?;
    let units_high = r.ue()?.checked_add(1)?;
    let frames_only = r.flag()?;
    if !frames_only {
        r.skip(1)?;
    }
    let high = units_high.checked_mul(if frames_only { 16 } else { 32 })?;
    r.skip(1)?; // direct_8x8_inference
    let (mut cut_x, mut cut_y) = (0u32, 0u32);
    if r.flag()? {
        let (left, right, top, bottom) = (r.ue()?, r.ue()?, r.ue()?, r.ue()?);
        let colour = if separate { 0 } else { chroma };
        let step_x = if matches!(colour, 1 | 2) { 2 } else { 1 };
        let step_y = if colour == 1 { 2 } else { 1 } * if frames_only { 1 } else { 2 };
        cut_x = left.checked_add(right)?.checked_mul(step_x)?;
        cut_y = top.checked_add(bottom)?.checked_mul(step_y)?;
    }
    let width = wide.checked_sub(cut_x)?;
    let height = high.checked_sub(cut_y)?;
    if width == 0 || height == 0 || wide > MOST_PIXELS || high > MOST_PIXELS {
        return None;
    }
    let size = PictureSize {
        width: u16::try_from(width).ok()?,
        height: u16::try_from(height).ok()?,
    };

    // The optional part at the end ("VUI"), up to its last field.
    let mut out = Writer::default();
    if r.flag()? {
        skip_vui(&mut r)?;
        out.copy(&raw, r.at)?;
    } else {
        out.copy(&raw, r.at - 1)?;
        out.bit(true);
        for _ in 0..8 {
            out.bit(false);
        }
    }
    out.bit(true); // the restrictions follow
    out.bit(true);
    for v in [2, 1, 16, 16, 0, references.max(1)] {
        // Sizes and motion as they are when nothing is said; then: pictures
        // held back: none; pictures kept: the references.
        out.ue(v);
    }
    out.bit(true); // end of the unit
    Some((size, with_escapes(&out.done())))
}

fn skip_scaling_list(r: &mut Reader<'_>, entries: u32) -> Option<()> {
    let (mut last, mut next) = (8i64, 8i64);
    for _ in 0..entries {
        if next != 0 {
            next = (last + r.se()? + 256).rem_euclid(256);
        }
        if next != 0 {
            last = next;
        }
    }
    Some(())
}

/// Moves over the optional part, up to and not including the flag for the
/// restrictions.
fn skip_vui(r: &mut Reader<'_>) -> Option<()> {
    if r.flag()? && r.bits(8)? == 255 {
        r.skip(32)?;
    }
    if r.flag()? {
        r.skip(1)?;
    }
    if r.flag()? {
        r.skip(4)?;
        if r.flag()? {
            r.skip(24)?;
        }
    }
    if r.flag()? {
        r.ue()?;
        r.ue()?;
    }
    if r.flag()? {
        r.skip(65)?;
    }
    let mut buffers = false;
    for _ in 0..2 {
        if r.flag()? {
            buffers = true;
            let count = r.ue()?.checked_add(1)?;
            if count > 32 {
                return None;
            }
            r.skip(8)?;
            for _ in 0..count {
                r.ue()?;
                r.ue()?;
                r.skip(1)?;
            }
            r.skip(20)?;
        }
    }
    if buffers {
        r.skip(1)?;
    }
    r.skip(1)
}

/// Takes out the bytes that keep start codes from appearing inside a unit.
fn without_escapes(unit: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(unit.len());
    let mut zeros = 0;
    for &b in unit {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

fn with_escapes(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() + 4);
    let mut zeros = 0;
    for &b in raw {
        if zeros >= 2 && b <= 3 {
            out.push(3);
            zeros = 0;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

struct Reader<'a> {
    data: &'a [u8],
    /// In bits.
    at: usize,
}

impl Reader<'_> {
    fn flag(&mut self) -> Option<bool> {
        let byte = self.data.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(bit == 1)
    }

    fn bits(&mut self, n: u32) -> Option<u32> {
        (0..n).try_fold(0u32, |v, _| Some(v << 1 | u32::from(self.flag()?)))
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        self.at = self.at.checked_add(n)?;
        (self.at <= self.data.len() * 8).then_some(())
    }

    /// A number in "exponential Golomb" form.
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.bits(zeros)?)
    }

    fn se(&mut self) -> Option<i64> {
        let v = i64::from(self.ue()?);
        Some(if v % 2 == 1 { v / 2 + 1 } else { -(v / 2) })
    }
}

#[derive(Default)]
struct Writer {
    out: Vec<u8>,
    bits: usize,
}

impl Writer {
    fn bit(&mut self, on: bool) {
        if self.bits.is_multiple_of(8) {
            self.out.push(0);
        }
        if let Some(last) = self.out.last_mut() {
            *last |= u8::from(on) << (7 - self.bits % 8);
        }
        self.bits += 1;
    }

    fn copy(&mut self, data: &[u8], bits: usize) -> Option<()> {
        let mut r = Reader { data, at: 0 };
        for _ in 0..bits {
            self.bit(r.flag()?);
        }
        Some(())
    }

    fn ue(&mut self, v: u32) {
        let v = v.saturating_add(1);
        let length = 32 - v.leading_zeros();
        for _ in 1..length {
            self.bit(false);
        }
        for i in (0..length).rev() {
            self.bit(v >> i & 1 == 1);
        }
    }

    fn done(self) -> Vec<u8> {
        self.out
    }
}

/// `data` (one picture, Annex B) with every SPS saying that no picture is
/// held back; and the size, SPS and PPS when the picture brings them.
pub struct Prepared {
    pub data: Vec<u8>,
    pub size: Option<PictureSize>,
    /// With start codes, as the decoder wants them at its start.
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
}

pub fn prepare(data: &[u8]) -> Prepared {
    const START: [u8; 4] = [0, 0, 0, 1];
    let mut p = Prepared {
        data: Vec::with_capacity(data.len() + 32),
        size: None,
        sps: Vec::new(),
        pps: Vec::new(),
    };
    for unit in units(data) {
        let new = (kind(unit) == SPS).then(|| shown_at_once(unit)).flatten();
        let unit = match &new {
            Some((size, sps)) => {
                p.size = Some(*size);
                sps.as_slice()
            }
            None => unit,
        };
        match kind(unit) {
            SPS => {
                p.sps.extend_from_slice(&START);
                p.sps.extend_from_slice(unit);
            }
            PPS => {
                p.pps.extend_from_slice(&START);
                p.pps.extend_from_slice(unit);
            }
            _ => {}
        }
        p.data.extend_from_slice(&START);
        p.data.extend_from_slice(unit);
    }
    p
}

/// A small test film: what the graphics chip makes of it is compared with
/// the right answer before the app asks for video ([`check`]).
pub mod film {
    use ironrdp_egfx::decode::Yuv420Frame;

    /// 8 pictures of 656 x 368 pixels, made for this test (H.264, Annex B).
    static FILM: &[u8] = include_bytes!("film.h264");
    pub const WIDTH: u16 = 656;
    pub const HEIGHT: u16 = 368;
    #[cfg(test)]
    pub const PICTURES: usize = 8;

    /// The film, one picture at a time.
    #[must_use]
    pub fn pictures() -> Vec<Vec<u8>> {
        let mut out: Vec<Vec<u8>> = Vec::new();
        let mut open = Vec::new();
        for unit in super::units(FILM) {
            open.extend_from_slice(&[0, 0, 0, 1]);
            open.extend_from_slice(unit);
            // 1 and 5 hold a picture; what else there is comes before it.
            if matches!(super::kind(unit), 1 | 5) {
                out.push(std::mem::take(&mut open));
            }
        }
        out
    }

    /// (x, y, brightness, blue, red) of points in picture `n`: four fields
    /// of different colours, and a field that gets brighter every time.
    fn points(n: usize) -> [(usize, usize, u8, u8, u8); 9] {
        #[allow(clippy::cast_possible_truncation)]
        let step = n as u8 * 20;
        [
            (60, 60, 60, 90, 200),
            (600, 60, 180, 160, 60),
            (60, 300, 120, 200, 110),
            (600, 300, 220, 60, 150),
            (328, 184, 40 + step, 128, 128),
            // Close to the borders between the fields (at 328 and 184): rows
            // counted wrongly show here first.
            (60, 178, 60, 90, 200),
            (60, 190, 120, 200, 110),
            (322, 60, 60, 90, 200),
            (334, 60, 180, 160, 60),
        ]
    }

    /// Whether `picture` is number `n` of the film: right size, right place
    /// and right colours.
    pub fn check(picture: &Yuv420Frame, n: usize) -> Result<(), String> {
        if picture.width() < WIDTH || picture.height() < HEIGHT {
            return Err(format!("size {}x{}", picture.width(), picture.height()));
        }
        for (x, y, luma, blue, red) in points(n) {
            let at = |row: Option<&[u8]>, i: usize| row.and_then(|r| r.get(i)).copied();
            let (cu, cv) = (picture.u_row(y / 2), picture.v_row(y / 2));
            for (what, is, should) in [
                ("brightness", at(picture.luma_row(y), x), luma),
                ("blue", at(cu, x / 2), blue),
                ("red", at(cv, x / 2), red),
            ] {
                if is.is_none_or(|v| v.abs_diff(should) > 8) {
                    return Err(format!(
                        "picture {n}: {what} at {x},{y} is {is:?}, not {should}"
                    ));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn the_film_has_its_pictures_and_size() {
        let pictures = film::pictures();
        assert_eq!(pictures.len(), film::PICTURES);
        let first = prepare(&pictures[0]);
        assert_eq!(
            first.size,
            Some(PictureSize {
                width: film::WIDTH,
                height: film::HEIGHT
            })
        );
        assert_eq!(kind(&first.sps[4..]), SPS);
        assert_eq!(kind(&first.pps[4..]), PPS);
        // The other pictures go through unchanged.
        let next = prepare(&pictures[1]);
        assert!(next.size.is_none() && next.sps.is_empty());
        assert_eq!(next.data, pictures[1]);
    }

    #[test]
    fn the_check_sees_wrong_colours_and_places() {
        // Picture 3 as it should come out, in both layouts a decoder uses.
        let (w, h) = (usize::from(film::WIDTH), usize::from(film::HEIGHT));
        let (stride, rows) = (704, 384);
        let field = |x: usize, y: usize| match (x >= w / 2, y >= h / 2) {
            _ if (264..392).contains(&x) && (120..248).contains(&y) => [100, 128, 128],
            (false, false) => [60, 90, 200],
            (true, false) => [180, 160, 60],
            (false, true) => [120, 200, 110],
            (true, true) => [220, 60, 150],
        };
        let mut two = vec![0u8; stride * rows * 3 / 2];
        let mut three = two.clone();
        for y in 0..h {
            for x in 0..w {
                let [l, b, r] = field(x, y);
                two[y * stride + x] = l;
                three[y * stride + x] = l;
                let (cx, cy) = (x / 2, y / 2);
                two[stride * rows + cy * stride + cx * 2] = b;
                two[stride * rows + cy * stride + cx * 2 + 1] = r;
                let half = stride / 2;
                three[stride * rows + cy * half + cx] = b;
                three[stride * rows + half * rows / 2 + cy * half + cx] = r;
            }
        }
        let (fw, fh, at) = (film::WIDTH, film::HEIGHT, stride * rows);
        let nv12 = |stride, at| crate::yuv::nv12_to_yuv420_at(&two, fw, fh, stride, at).unwrap();
        let i420 = crate::yuv::i420_to_yuv420_at(&three, fw, fh, stride, at, rows).unwrap();
        assert_eq!(film::check(&nv12(stride, at), 3), Ok(()));
        assert_eq!(film::check(&i420, 3), Ok(()));
        // One picture late, a wrong row length, colours in the wrong place.
        assert!(film::check(&i420, 4).is_err());
        assert!(film::check(&nv12(stride - 16, at), 3).is_err());
        assert!(film::check(&nv12(stride, stride * h), 3).is_err());
        let swapped = crate::yuv::nv12_to_yuv420_at(&three, fw, fh, stride, at).unwrap();
        assert!(film::check(&swapped, 3).is_err());
    }

    /// Builds a plain header: baseline, no optional part, as graphics chips
    /// write it.
    fn plain(mbs_wide: u32, mbs_high: u32, cut_bottom: u32, vui: bool) -> Vec<u8> {
        let mut w = Writer::default();
        for b in [0x67u8, 66, 0, 40] {
            for i in (0..8).rev() {
                w.bit(b >> i & 1 == 1);
            }
        }
        for v in [0, 0, 2, 1] {
            w.ue(v); // id, frame number bits, order type 2, one reference
        }
        w.bit(false);
        w.ue(mbs_wide - 1);
        w.ue(mbs_high - 1);
        w.bit(true);
        w.bit(true);
        w.bit(cut_bottom > 0);
        if cut_bottom > 0 {
            for v in [0, 0, 0, cut_bottom] {
                w.ue(v);
            }
        }
        w.bit(vui);
        if vui {
            // Colours only, no restrictions.
            for on in [false, false, true] {
                w.bit(on);
            }
            for _ in 0..3 {
                w.bit(true);
            }
            w.bit(true); // full range
            w.bit(true); // colours follow
            for _ in 0..24 {
                w.bit(false);
            }
            for _ in 0..7 {
                w.bit(false);
            }
        }
        w.bit(true);
        with_escapes(&w.done())
    }

    #[test]
    fn full_hd_is_1080_rows_and_nothing_is_held_back() {
        for vui in [false, true] {
            let sps = plain(120, 68, 4, vui);
            let (size, new) = shown_at_once(&sps).unwrap();
            assert_eq!((size.width, size.height), (1920, 1080), "{vui}");
            assert_ne!(new, sps);
            // Doing it again changes nothing any more.
            let (again, same) = shown_at_once(&new).unwrap();
            assert_eq!((again, &same), (size, &new));
        }
        let (size, _) = shown_at_once(&plain(160, 90, 0, false)).unwrap();
        assert_eq!((size.width, size.height), (2560, 1440));
    }

    #[test]
    fn nonsense_is_left_alone() {
        assert!(shown_at_once(&[]).is_none());
        assert!(shown_at_once(&[0x67]).is_none());
        assert!(shown_at_once(&[0x67, 66, 0, 40]).is_none());
        // Too large to be true.
        assert!(shown_at_once(&plain(9_999, 68, 0, false)).is_none());
        // Whatever comes, no panic; and every byte of a real one cut off.
        let good = plain(120, 68, 4, true);
        for n in 0..good.len() {
            let _ = shown_at_once(&good[..n]);
        }
        let mut seed = 1u32;
        for _ in 0..20_000 {
            let mut bytes = good.clone();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = seed as usize / 7 % bytes.len();
                bytes[at] = (seed >> 11) as u8;
            }
            let _ = prepare(&[&[0, 0, 1], bytes.as_slice()].concat());
        }
    }

    #[test]
    fn units_are_found_with_both_kinds_of_start() {
        let data = [0, 0, 0, 1, 9, 9, 0, 0, 1, 7, 0, 0, 0, 1, 8, 1];
        let found: Vec<&[u8]> = units(&data).collect();
        assert_eq!(found, [&[9u8, 9][..], &[7][..], &[8, 1][..]]);
        assert_eq!(units(&[1, 2, 3]).count(), 0);
    }

    #[test]
    fn numbers_survive_writing_and_reading() {
        let mut w = Writer::default();
        let numbers = [0, 1, 2, 7, 254, 255, 256, 65_535, 1_000_000];
        for n in numbers {
            w.ue(n);
        }
        let out = w.done();
        let mut r = Reader { data: &out, at: 0 };
        for n in numbers {
            assert_eq!(r.ue(), Some(n));
        }
        let raw = [0, 0, 1, 0, 0, 0, 0, 3, 5];
        assert_eq!(without_escapes(&with_escapes(&raw)), raw);
    }
}
