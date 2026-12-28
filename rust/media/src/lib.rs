//! Cipher Desk's video picture level ("Video"): H.264 pictures made and shown
//! by the computer's graphics chip (its video engine), through Windows Media
//! Foundation. Graphics chips only: where a computer has none that can do it,
//! video is not offered and the usual pictures are used.
//!
//! - The Share screen host turns screen pictures into H.264 with
//!   [`VideoEncoder`].
//! - The Windows and Android viewers plug [`decoder`] into the graphics
//!   pipeline.
//!
//! Only the system's own encoders and decoders are used (no extra codec
//! library).
//! On other systems nothing is available and both sides keep using the
//! picture levels they always had.

pub mod cpu;
pub mod device;
pub mod yuv;

#[cfg(target_os = "android")]
mod android;
#[cfg(windows)]
pub mod chip;
/// Other systems have no pictures that stay on the graphics chip.
#[cfg(not(windows))]
#[path = "chip_none.rs"]
pub mod chip;
#[cfg(windows)]
mod mf;
// Android's decoder needs it; the tests run everywhere.
#[cfg(any(target_os = "android", test, feature = "fuzzing"))]
#[cfg_attr(all(feature = "fuzzing", not(target_os = "android")), allow(dead_code))]
mod sps;

/// For the fuzzer in `rust/fuzz` only: the video stream's header, which comes
/// from the other computer, is read and written again.
#[cfg(feature = "fuzzing")]
pub fn fuzz_video_header(data: &[u8]) {
    let first = sps::prepare(data);
    if let Some(size) = first.size {
        assert!(size.width > 0 && size.height > 0);
        // What was written is understood, and says the same.
        let again = sps::prepare(&first.data);
        assert_eq!(again.size, first.size);
    }
}

use std::sync::Arc;

use ironrdp_egfx::decode::H264Decoder;

/// Why video could not be used.
#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    /// This computer has no H.264 encoder or decoder we can use.
    #[error("no video encoder or decoder on this computer")]
    Unavailable,
    /// The encoder or decoder failed.
    #[error("video {0}")]
    Failed(String),
}

/// An H.264 encoder found on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncoderInfo {
    /// The name the driver gives it (for example the graphics chip's encoder).
    pub name: String,
    /// True for a graphics chip's video engine, false for the processor.
    pub hardware: bool,
}

/// In test builds only, choosing this encoder name makes the encoder fail on
/// its first picture, after the viewer has prepared for video (like a graphics
/// chip encoder that refuses to work). Ignored in the app.
pub const TEST_FAILING_ENCODER: &str = "test: fails on the first picture";

/// The encoder chosen on the Share screen page (`None`: automatic).
static PREFERRED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Chooses the encoder [`VideoEncoder::open`] tries first, by its name from
/// [`encoders`]; `None` picks automatically. If the chosen one is missing or
/// fails, another graphics chip encoder is used.
pub fn set_preferred_encoder(name: Option<String>) {
    if let Ok(mut p) = PREFERRED.lock() {
        *p = name.filter(|n| !n.trim().is_empty());
    }
}

/// The encoder chosen with [`set_preferred_encoder`], if any.
#[must_use]
pub fn preferred_encoder() -> Option<String> {
    PREFERRED.lock().ok().and_then(|p| p.clone())
}

/// The graphics chip H.264 encoders this computer has, best first.
#[must_use]
pub fn encoders() -> Vec<EncoderInfo> {
    #[cfg(windows)]
    {
        mf::encoder_list()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Bits per second a new encoder starts with for `width` x `height`: about
/// 2.5 Mbit/s for a 1920 x 1080 screen. Enough for clear moving pictures
/// without filling an ordinary internet line (the sender lowers or raises it
/// as the line allows, between [`min_bitrate`] and [`max_bitrate`]).
#[must_use]
pub fn start_bitrate(width: u16, height: u16) -> u32 {
    (u32::from(width) * u32::from(height) * 5 / 4)
        .min(5_000_000)
        .clamp(min_bitrate(), max_bitrate(width, height))
}

/// The lowest bits per second the sender goes down to.
#[must_use]
pub const fn min_bitrate() -> u32 {
    500_000
}

/// The highest bits per second the sender goes up to for this size (about
/// 11 Mbit/s for 1920 x 1080, 20 Mbit/s for 2560 x 1440). The sender only
/// gets there on a line with room to spare; it lowers the rate as soon as
/// the line fills.
#[must_use]
pub fn max_bitrate(width: u16, height: u16) -> u32 {
    (u32::from(width) * u32::from(height) * 11 / 2).clamp(2_000_000, 24_000_000)
}

/// The roughest the encoder may make a picture (its largest quantiser) for
/// `bitrate` on a `width` x `height` screen. With plenty of bits, a limit
/// keeps text sharp instead of letting the encoder save bits it was
/// allowed to use; on a slow line the limit goes, so the line is not
/// overrun. 51 means no limit (H.264's largest quantiser).
#[must_use]
pub fn max_quantiser(bitrate: u32, width: u16, height: u16) -> u32 {
    let start = start_bitrate(width, height);
    if bitrate >= start {
        SHARP_QUANTISER
    } else if bitrate >= start / 2 {
        FAIR_QUANTISER
    } else {
        NO_QUANTISER_LIMIT
    }
}

/// Quantiser limits for [`max_quantiser`] (lower is sharper).
const SHARP_QUANTISER: u32 = 23;
const FAIR_QUANTISER: u32 = 29;
pub const NO_QUANTISER_LIMIT: u32 = 51;

/// What one [`VideoEncoder::encode`] call gave back.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Encoded {
    /// H.264 (Annex B) for the finished pictures; empty when none finished.
    pub h264: Vec<u8>,
    /// How many pictures that is. A graphics chip gives each picture out a
    /// little later, so this can be 0 now and 2 on the next call.
    pub pictures: u32,
    /// How long turning the screen picture into the encoder's colours took
    /// (the rest of the call is the encoder itself).
    pub convert: std::time::Duration,
}

/// Turns a `width` x `height` BGRA picture into the encoder's colours, into
/// `nv12` (see [`VideoEncoder::encode_colours`]). False when `bgra` is too
/// short for that size.
#[must_use]
pub fn encoder_colours(bgra: &[u8], width: u16, height: u16, nv12: &mut Vec<u8>) -> bool {
    yuv::bgra_to_nv12(bgra, width, height, nv12).is_some()
}

/// Turns screen pictures of one size into H.264.
pub struct VideoEncoder {
    width: u16,
    height: u16,
    nv12: Vec<u8>,
    /// See [`TEST_FAILING_ENCODER`].
    fail_for_test: bool,
    bitrate: u32,
    /// The graphics chip it takes pictures from without a detour through
    /// memory (see [`Self::move_to_chip`]).
    chip: Option<Arc<chip::Chip>>,
    #[cfg(windows)]
    inner: mf::Encoder,
}

impl core::fmt::Debug for VideoEncoder {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("VideoEncoder")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("name", &self.name())
            .finish_non_exhaustive()
    }
}

impl VideoEncoder {
    /// Opens an encoder for `width` x `height` pictures on a graphics chip:
    /// the chosen one ([`set_preferred_encoder`]) first.
    pub fn open(width: u16, height: u16) -> Result<Self, MediaError> {
        if width < 2 || height < 2 {
            return Err(MediaError::Failed("picture too small".into()));
        }
        #[cfg(windows)]
        {
            let preferred = preferred_encoder();
            let fail_for_test = cfg!(feature = "test-without-graphics-chip")
                && preferred.as_deref() == Some(TEST_FAILING_ENCODER);
            let bitrate = start_bitrate(width, height);
            let inner = mf::Encoder::open(
                yuv::padded(width),
                yuv::padded(height),
                preferred.as_deref(),
                bitrate,
            )?;
            Ok(Self {
                width,
                height,
                nv12: Vec::new(),
                fail_for_test,
                bitrate,
                chip: None,
                inner,
            })
        }
        #[cfg(not(windows))]
        {
            Err(MediaError::Unavailable)
        }
    }

    /// Size of the pictures this encoder takes.
    #[must_use]
    pub fn size(&self) -> (u16, u16) {
        (self.width, self.height)
    }

    /// Name of the encoder in use (shown in the log).
    #[must_use]
    pub fn name(&self) -> &str {
        #[cfg(windows)]
        {
            self.inner.name()
        }
        #[cfg(not(windows))]
        {
            ""
        }
    }

    /// Bits per second the encoder aims for now.
    #[must_use]
    pub fn bitrate(&self) -> u32 {
        self.bitrate
    }

    /// Changes the bits per second from the next picture on (kept between
    /// [`min_bitrate`] and [`max_bitrate`]). False when the encoder can't
    /// change it while running.
    pub fn set_bitrate(&mut self, bitrate: u32) -> bool {
        let bitrate = bitrate.clamp(min_bitrate(), max_bitrate(self.width, self.height));
        self.bitrate = bitrate;
        #[cfg(windows)]
        {
            self.inner.set_bitrate(bitrate)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// True when a graphics chip does the work.
    #[must_use]
    pub fn hardware(&self) -> bool {
        #[cfg(windows)]
        {
            self.inner.hardware()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// The graphics chip this encoder takes pictures from directly, if it does.
    #[must_use]
    pub fn chip(&self) -> Option<&Arc<chip::Chip>> {
        self.chip.as_ref()
    }

    /// Starts the same encoder again so that it takes pictures straight from
    /// `chip` ([`Self::encode_on_chip`]). Pictures inside the old one are
    /// lost: the next must be a key frame. On an error nothing changed.
    pub fn move_to_chip(&mut self, chip: &Arc<chip::Chip>) -> Result<(), MediaError> {
        #[cfg(windows)]
        {
            self.inner = mf::Encoder::open_on_chip(
                yuv::padded(self.width),
                yuv::padded(self.height),
                self.inner.name(),
                self.bitrate,
                chip,
            )?;
            // The rate and the quality limit that goes with it.
            let _ = self.set_bitrate(self.bitrate);
            self.chip = Some(Arc::clone(chip));
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = chip;
            Err(MediaError::Unavailable)
        }
    }

    /// Goes back to pictures from memory (after [`Self::encode_on_chip`]
    /// failed). The next picture must be a key frame.
    pub fn leave_chip(&mut self) -> Result<(), MediaError> {
        let (bitrate, fail_for_test) = (self.bitrate, self.fail_for_test);
        *self = Self::open(self.width, self.height)?;
        self.fail_for_test = fail_for_test;
        let _ = self.set_bitrate(bitrate);
        Ok(())
    }

    /// [`Self::encode`] for a picture on [`Self::chip`].
    pub fn encode_on_chip(
        &mut self,
        picture: &chip::ChipPicture,
        key_frame: bool,
    ) -> Result<Encoded, MediaError> {
        #[cfg(windows)]
        {
            if self.fail_for_test {
                return Err(MediaError::Failed("read: failure for a test".into()));
            }
            let ours = self
                .chip
                .as_ref()
                .is_some_and(|c| Arc::ptr_eq(c, picture.chip()));
            if !ours || picture.size() != (self.width, self.height) {
                return Err(MediaError::Failed("picture is somewhere else".into()));
            }
            let colours = picture.colours()?;
            let (h264, pictures) = self
                .inner
                .encode(mf::Picture::OnChip(&colours), key_frame)?;
            Ok(Encoded {
                h264,
                pictures,
                convert: core::time::Duration::ZERO,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = (picture, key_frame);
            Err(MediaError::Unavailable)
        }
    }

    /// Encodes one BGRA picture of [`Self::size`]. Returns the H.264 of the
    /// pictures finished so far, which can be none while the encoder is still
    /// working; what it finishes later comes with a later call. `key_frame`
    /// asks for a picture that does not depend on earlier ones.
    pub fn encode(&mut self, bgra: &[u8], key_frame: bool) -> Result<Encoded, MediaError> {
        let started = std::time::Instant::now();
        let mut nv12 = core::mem::take(&mut self.nv12);
        let converted = encoder_colours(bgra, self.width, self.height, &mut nv12);
        let convert = started.elapsed();
        let encoded = if converted {
            self.encode_colours(&nv12, key_frame)
        } else {
            Err(MediaError::Failed("picture has the wrong size".into()))
        };
        self.nv12 = nv12;
        encoded.map(|e| Encoded { convert, ..e })
    }

    /// [`Self::encode`] for a picture whose colours were made already with
    /// [`encoder_colours`], at [`Self::size`].
    pub fn encode_colours(&mut self, nv12: &[u8], key_frame: bool) -> Result<Encoded, MediaError> {
        if self.fail_for_test {
            return Err(MediaError::Failed("read: failure for a test".into()));
        }
        let (w, h) = (yuv::padded(self.width), yuv::padded(self.height));
        if nv12.len() != usize::from(w) * usize::from(h) * 3 / 2 {
            return Err(MediaError::Failed("picture has the wrong size".into()));
        }
        #[cfg(windows)]
        {
            let on_chip = match &self.chip {
                Some(chip) => Some(chip.colours_from(nv12, self.width, self.height)?),
                None => None,
            };
            let picture = on_chip
                .as_ref()
                .map_or(mf::Picture::Bytes(nv12), mf::Picture::OnChip);
            let (h264, pictures) = self.inner.encode(picture, key_frame)?;
            Ok(Encoded {
                h264,
                pictures,
                convert: core::time::Duration::ZERO,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = key_frame;
            Err(MediaError::Unavailable)
        }
    }
}

/// The graphics chip this computer decodes video with (on Android the name of
/// its decoder), or `None` when it can't (then the viewer does not ask for
/// video). Checked once; that can take a moment.
#[must_use]
pub fn decoder_name() -> Option<String> {
    #[cfg(windows)]
    {
        mf::decoder_name()
    }
    #[cfg(target_os = "android")]
    {
        android::decoder_name()
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        None
    }
}

/// True when this computer can show video pictures (with its graphics chip).
#[must_use]
pub fn decoding_available() -> bool {
    decoder_name().is_some()
}

/// A decoder for the graphics pipeline, or `None` where there is none.
/// Media Foundation is started on the thread that first decodes.
#[must_use]
pub fn decoder() -> Option<Box<dyn H264Decoder>> {
    #[cfg(windows)]
    {
        Some(Box::new(mf::Decoder::default()))
    }
    #[cfg(target_os = "android")]
    {
        Some(Box::new(android::Decoder::default()))
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_choice_means_automatic() {
        set_preferred_encoder(Some("  ".into()));
        assert_eq!(preferred_encoder(), None);
        set_preferred_encoder(Some("Example encoder".into()));
        assert_eq!(preferred_encoder().as_deref(), Some("Example encoder"));
        set_preferred_encoder(None);
        assert_eq!(preferred_encoder(), None);
    }

    #[test]
    fn bit_rates_suit_the_screen_size() {
        // A full HD screen starts near 2.5 Mbit/s and may go up to about 11.
        assert_eq!(start_bitrate(1920, 1080), 2_592_000);
        assert_eq!(max_bitrate(1920, 1080), 11_404_800);
        assert_eq!(max_bitrate(2560, 1440), 20_275_200);
        // A small screen still gets a usable rate; a huge one is capped.
        assert_eq!(start_bitrate(320, 200), min_bitrate());
        assert_eq!(max_bitrate(7680, 4320), 24_000_000);
        assert_eq!(start_bitrate(3840, 2160), 5_000_000);
    }

    #[test]
    fn the_quality_limit_follows_the_rate() {
        let (w, h) = (2560, 1440);
        let start = start_bitrate(w, h);
        assert_eq!(max_quantiser(max_bitrate(w, h), w, h), 23);
        assert_eq!(max_quantiser(start, w, h), 23);
        assert_eq!(max_quantiser(start / 2, w, h), 29);
        // A slow line: no limit, so the encoder can stay within the line.
        assert_eq!(max_quantiser(min_bitrate(), w, h), NO_QUANTISER_LIMIT);
    }

    #[test]
    fn tiny_pictures_are_refused() {
        assert!(VideoEncoder::open(1, 100).is_err());
    }

    #[cfg(not(any(windows, target_os = "android")))]
    #[test]
    fn nothing_is_available_elsewhere() {
        assert!(encoders().is_empty());
        assert!(decoder().is_none());
        assert!(!decoding_available());
        assert!(decoder_name().is_none());
        assert!(matches!(
            VideoEncoder::open(64, 64),
            Err(MediaError::Unavailable)
        ));
    }
}
