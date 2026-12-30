//! Share screen: the shared computer's sound, on its way to this device.
//!
//! The channel is there from the start of a session, but nothing comes
//! through it until the user switches the sound on here *and* the person at
//! the shared computer allows it there. There is no way for sound from this
//! device (a microphone) to the other one.

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use ironrdp_rdpsnd::client::RdpsndClientHandler;
pub use ironrdp_rdpsnd::pdu::AudioFormat;
use ironrdp_rdpsnd::pdu::{PitchPdu, VolumePdu, WaveFormat};

/// Takes each packed piece and the time it was recorded (milliseconds). It
/// must not wait: the picture comes the same way.
#[derive(Clone)]
pub struct SoundSink(pub Arc<dyn Fn(Vec<u8>, u32) + Send + Sync>);

impl core::fmt::Debug for SoundSink {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("SoundSink")
    }
}

/// The only kind of sound sent: Opus, 48 kHz, two channels.
#[must_use]
pub fn format() -> AudioFormat {
    AudioFormat {
        format: WaveFormat::OPUS,
        n_channels: 2,
        n_samples_per_sec: 48_000,
        n_avg_bytes_per_sec: 12_000,
        n_block_align: 4,
        bits_per_sample: 16,
        data: None,
    }
}

/// Larger pieces than this are no pieces of ours.
const LARGEST: usize = 1500;

/// The viewer's end of the sound channel.
pub(crate) struct Pieces {
    pub sink: SoundSink,
    /// The user has it switched on.
    pub on: Arc<AtomicBool>,
    pub formats: [AudioFormat; 1],
}

impl core::fmt::Debug for Pieces {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Pieces")
    }
}

impl RdpsndClientHandler for Pieces {
    fn get_formats(&self) -> &[AudioFormat] {
        &self.formats
    }

    fn wave(&mut self, _: &AudioFormat, at: u32, piece: Cow<'_, [u8]>) {
        if self.on.load(Ordering::SeqCst) && !piece.is_empty() && piece.len() <= LARGEST {
            (self.sink.0)(piece.into_owned(), at);
        }
    }

    // This device's own volume keys are for that.
    fn set_volume(&mut self, _: VolumePdu) {}
    fn set_pitch(&mut self, _: PitchPdu) {}
    fn close(&mut self) {}
}
