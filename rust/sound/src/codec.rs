//! Opus, one piece at a time.

use crate::{SoundError, CHANNELS, PIECE, RATE};

/// The most bytes one packed piece may have. (At the bit rates used here a
/// piece has 100 to 400.)
pub const LARGEST: usize = 1500;

/// Packs pieces of sound.
pub struct Packer {
    opus: ropus::Encoder,
    bits: u32,
    out: Vec<u8>,
}

impl Packer {
    pub fn new(bits_per_second: u32) -> Result<Self, SoundError> {
        let opus =
            ropus::Encoder::builder(RATE, ropus::Channels::Stereo, ropus::Application::Audio)
                .bitrate(ropus::Bitrate::Bits(bits_per_second))
                .build()
                .map_err(|e| SoundError::System(format!("packing sound: {e:?}")))?;
        Ok(Self {
            opus,
            bits: bits_per_second,
            out: vec![0; LARGEST],
        })
    }

    /// Bits a second from now on.
    pub fn set_bits(&mut self, bits_per_second: u32) -> Result<(), SoundError> {
        if bits_per_second != self.bits {
            *self = Self::new(bits_per_second)?;
        }
        Ok(())
    }

    #[must_use]
    pub fn bits(&self) -> u32 {
        self.bits
    }

    /// Packs one piece ([`PIECE`] values).
    pub fn pack(&mut self, piece: &[i16]) -> Result<Vec<u8>, SoundError> {
        let len = self
            .opus
            .encode(piece, &mut self.out)
            .map_err(|e| SoundError::System(format!("packing sound: {e:?}")))?;
        Ok(self.out.get(..len).unwrap_or_default().to_vec())
    }
}

/// Unpacks pieces of sound. They come from the network: anything that isn't
/// exactly one piece is refused.
pub struct Unpacker {
    opus: ropus::Decoder,
}

impl Unpacker {
    pub fn new() -> Result<Self, SoundError> {
        ropus::Decoder::new(RATE, ropus::Channels::Stereo)
            .map(|opus| Self { opus })
            .map_err(|e| SoundError::System(format!("unpacking sound: {e:?}")))
    }

    pub fn unpack(&mut self, packed: &[u8]) -> Result<Vec<i16>, SoundError> {
        if packed.is_empty() || packed.len() > LARGEST {
            return Err(SoundError::Damaged);
        }
        let mut piece = vec![0_i16; PIECE];
        let samples = self
            .opus
            .decode(packed, &mut piece, ropus::DecodeMode::Normal)
            .map_err(|_| SoundError::Damaged)?;
        if samples * CHANNELS != PIECE {
            return Err(SoundError::Damaged);
        }
        Ok(piece)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// Two tones, one on each side.
    fn tones(from: usize) -> Vec<i16> {
        (0..PIECE / 2)
            .flat_map(|i| {
                #[allow(clippy::cast_precision_loss)]
                let t = (from * PIECE / 2 + i) as f64 / f64::from(RATE) * std::f64::consts::TAU;
                #[allow(clippy::cast_possible_truncation)]
                [(t * 440.0).sin(), (t * 660.0).sin()].map(|v| (v * 9000.0) as i16)
            })
            .collect()
    }

    #[test]
    fn sound_survives_packing() {
        let mut packer = Packer::new(96_000).unwrap();
        let mut unpacker = Unpacker::new().unwrap();
        let (mut bytes, mut out, mut original) = (0, Vec::new(), Vec::new());
        for n in 0..50 {
            let piece = tones(n);
            let packed = packer.pack(&piece).unwrap();
            bytes += packed.len();
            out.extend(unpacker.unpack(&packed).unwrap());
            original.extend(piece);
        }
        // One second: about 12 KB instead of 192.
        assert!(bytes < 16_000, "{bytes}");
        // Opus gives everything 312 samples later.
        let (a, b) = (&original[20_000..60_000], &out[20_624..60_624]);
        let off: i64 = a
            .iter()
            .zip(b)
            .map(|(a, b)| i64::from(a.abs_diff(*b)))
            .sum();
        assert!(off / 40_000 < 400, "off by {}", off / 40_000);
    }

    #[test]
    fn anything_else_is_refused() {
        let mut unpacker = Unpacker::new().unwrap();
        assert!(unpacker.unpack(&[]).is_err());
        assert!(unpacker.unpack(&vec![7; LARGEST + 1]).is_err());
        // A real piece, but of 10 ms.
        let mut short =
            ropus::Encoder::builder(RATE, ropus::Channels::Stereo, ropus::Application::Audio)
                .build()
                .unwrap();
        let mut out = [0; 1500];
        let len = short.encode(&[100; PIECE / 2], &mut out).unwrap();
        assert!(unpacker.unpack(&out[..len]).is_err());
        // Noise neither ends the app nor what comes after it.
        let mut n = 1_u32;
        for len in 1..600_usize {
            let noise: Vec<u8> = (0..len)
                .map(|_| {
                    n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    n.to_be_bytes()[0]
                })
                .collect();
            let _ = unpacker.unpack(&noise);
        }
        let good = Packer::new(64_000).unwrap().pack(&tones(0)).unwrap();
        assert!(unpacker.unpack(&good).is_ok());
    }
}
