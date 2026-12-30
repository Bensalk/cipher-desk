//! Android's sound output (AAudio).

use ndk::audio::{
    AudioContentType, AudioDirection, AudioError, AudioFormat, AudioPerformanceMode,
    AudioSharingMode, AudioStream, AudioStreamBuilder, AudioUsage,
};

use crate::play::{values_in, Output};
use crate::{SoundError, CHANNELS, RATE};

/// Handed over at once.
const STEP_MS: u32 = 10;
/// Kept in the device.
const IN_DEVICE_MS: u32 = 60;
/// The longest wait for room in the device.
const WAIT_NS: i64 = 200_000_000;

fn failed(what: &'static str) -> impl FnOnce(AudioError) -> SoundError {
    move |e| SoundError::System(format!("{what}: {e:?}"))
}

pub(crate) struct Speaker {
    stream: AudioStream,
    step: Vec<i16>,
}

impl Speaker {
    pub(crate) fn open() -> Result<Self, SoundError> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
        let (rate, channels) = (RATE as i32, CHANNELS as i32);
        let stream = AudioStreamBuilder::new()
            .map_err(failed("sound output"))?
            .direction(AudioDirection::Output)
            .sharing_mode(AudioSharingMode::Shared)
            // (The fastest way needs more battery and gains little here.)
            .performance_mode(AudioPerformanceMode::None)
            .usage(AudioUsage::Media)
            .content_type(AudioContentType::Movie)
            .format(AudioFormat::PCM_I16)
            .channel_count(channels)
            .sample_rate(rate)
            .open_stream()
            .map_err(failed("sound output"))?;
        if stream.format() != AudioFormat::PCM_I16
            || stream.channel_count() != channels
            || stream.sample_rate() != rate
        {
            return Err(SoundError::System("another sound format".into()));
        }
        #[allow(clippy::cast_possible_wrap)]
        let in_device = (RATE / 1000 * IN_DEVICE_MS) as i32;
        let least = stream.frames_per_burst().saturating_mul(2);
        // (Only a wish: the device decides.)
        let _ = stream.set_buffer_size_in_frames(in_device.max(least));
        stream.request_start().map_err(failed("sound output"))?;
        Ok(Self {
            stream,
            step: vec![0; values_in(STEP_MS)],
        })
    }
}

impl Output for Speaker {
    fn feed(&mut self, next: &mut dyn FnMut(&mut [i16])) -> Result<(), SoundError> {
        next(&mut self.step);
        let mut from = 0;
        let mut tries = 0;
        while from < self.step.len() {
            let left = &self.step[from..];
            #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
            let frames = (left.len() / CHANNELS) as i32;
            // SAFETY: `left` holds `frames` frames of the stream's format
            // (checked in `open`), and AAudio only reads them during the call.
            let written = unsafe { self.stream.write(left.as_ptr().cast(), frames, WAIT_NS) }
                .map_err(failed("playing"))?;
            from += usize::try_from(written).unwrap_or(0) * CHANNELS;
            tries += 1;
            if written == 0 && tries > 10 {
                return Err(SoundError::System("the output takes nothing".into()));
            }
        }
        Ok(())
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        let _ = self.stream.request_stop();
    }
}
