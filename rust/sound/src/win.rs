//! Windows' sound interface (WASAPI): recording what the computer plays, and
//! playing. Both always follow the output chosen in Windows' settings.

use std::time::{Duration, Instant};

use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioCaptureClient, IAudioClient, IAudioRenderClient, IMMDevice,
    IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX, WAVE_FORMAT_PCM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};

use crate::play::Output;
use crate::record::Recorder;
use crate::{SoundError, CHANNELS, RATE};

/// How often the chosen output is looked up again.
const LOOK_AGAIN: Duration = Duration::from_secs(2);
/// Kept in the device while playing (it takes what it needs every 10 ms).
const IN_DEVICE_MS: u32 = 40;
/// The device's own buffer, in units of 100 ns.
const BUFFER_100NS: i64 = 200 * 10_000;

fn failed(what: &'static str) -> impl FnOnce(windows::core::Error) -> SoundError {
    move |e| SoundError::System(format!("{what}: {:#010x}", e.code().0))
}

/// COM for this thread, for as long as this lives.
struct Com(bool);

impl Com {
    fn start() -> Self {
        // SAFETY: plain call; the matching CoUninitialize is in `drop`, on the
        // same thread (whoever holds this stays on its thread).
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches the successful CoInitializeEx in `start`.
            unsafe { CoUninitialize() };
        }
    }
}

/// The output chosen in Windows' settings, and its name inside Windows.
fn output() -> Result<(IMMDevice, String), SoundError> {
    // SAFETY: COM is started on this thread (`Com`); the interfaces are
    // released by their wrappers; the name's memory is freed once, here.
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(failed("sound devices"))?;
        let device = all
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|_| SoundError::NoDevice)?;
        let name = device.GetId().map_err(failed("sound device"))?;
        let id = name.to_string().unwrap_or_default();
        CoTaskMemFree(Some(name.0.cast()));
        Ok((device, id))
    }
}

/// Opens the chosen output; Windows converts between its own format and ours.
fn client(extra_flags: u32) -> Result<(IAudioClient, String), SoundError> {
    let (device, id) = output()?;
    #[allow(clippy::cast_possible_truncation)]
    let channels = CHANNELS as u16;
    let format = WAVEFORMATEX {
        #[allow(clippy::cast_possible_truncation)]
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: channels,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * u32::from(channels) * 2,
        nBlockAlign: channels * 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    // SAFETY: `format` is a complete WAVEFORMATEX that lives during the call.
    unsafe {
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(failed("sound device"))?;
        client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
                    | extra_flags,
                BUFFER_100NS,
                0,
                &raw const format,
                None,
            )
            .map_err(failed("sound format"))?;
        Ok((client, id))
    }
}

/// Follows the output chosen in Windows' settings.
struct Chosen {
    id: String,
    looked: Instant,
}

impl Chosen {
    fn new(id: String) -> Self {
        Self {
            id,
            looked: Instant::now(),
        }
    }

    /// An error once another output is chosen.
    fn still(&mut self) -> Result<(), SoundError> {
        if self.looked.elapsed() < LOOK_AGAIN {
            return Ok(());
        }
        self.looked = Instant::now();
        if output()?.1 == self.id {
            Ok(())
        } else {
            Err(SoundError::System("another output was chosen".into()))
        }
    }
}

/// Records what the computer plays ("loopback").
pub(crate) struct Loopback(Option<Open>);

/// What belongs to the recording thread.
struct Open {
    // (Dropped in this order: COM last.)
    capture: IAudioCaptureClient,
    client: IAudioClient,
    chosen: Chosen,
    _com: Com,
}

// SAFETY: `Loopback` is made and used on one thread only (the host's sound
// thread opens it itself); the interfaces are free-threaded (COM's
// multithreaded apartment), so they may also be released elsewhere.
unsafe impl Send for Loopback {}

impl Loopback {
    pub(crate) fn open() -> Result<Self, SoundError> {
        let com = Com::start();
        let (client, id) = client(AUDCLNT_STREAMFLAGS_LOOPBACK)?;
        // SAFETY: `client` was initialised above, for recording.
        let capture = unsafe {
            let capture: IAudioCaptureClient = client.GetService().map_err(failed("recording"))?;
            client.Start().map_err(failed("recording"))?;
            capture
        };
        Ok(Self(Some(Open {
            capture,
            client,
            chosen: Chosen::new(id),
            _com: com,
        })))
    }
}

impl Recorder for Loopback {
    fn read(&mut self, to: &mut Vec<i16>) -> Result<(), SoundError> {
        let open = self.0.as_mut().ok_or(SoundError::NoDevice)?;
        open.chosen.still()?;
        loop {
            // SAFETY: the buffer Windows hands out holds `frames` frames of
            // the format asked for (2 x 16 bit) until ReleaseBuffer; it is
            // copied before that. A null buffer comes with no frames.
            unsafe {
                if open
                    .capture
                    .GetNextPacketSize()
                    .map_err(failed("recording"))?
                    == 0
                {
                    return Ok(());
                }
                let mut data = core::ptr::null_mut::<u8>();
                let (mut frames, mut flags) = (0_u32, 0_u32);
                open.capture
                    .GetBuffer(&raw mut data, &raw mut frames, &raw mut flags, None, None)
                    .map_err(failed("recording"))?;
                let values = frames as usize * CHANNELS;
                #[allow(clippy::cast_sign_loss)]
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    to.resize(to.len() + values, 0);
                } else {
                    #[allow(clippy::cast_ptr_alignment)] // 16-bit samples, aligned by Windows
                    to.extend_from_slice(core::slice::from_raw_parts(data.cast::<i16>(), values));
                }
                open.capture
                    .ReleaseBuffer(frames)
                    .map_err(failed("recording"))?;
            }
        }
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        if let Some(open) = self.0.take() {
            // SAFETY: a started client.
            let _ = unsafe { open.client.Stop() };
        }
    }
}

/// Plays on the chosen output.
pub(crate) struct Speaker {
    // (Dropped in this order: COM last.)
    render: IAudioRenderClient,
    client: IAudioClient,
    size: u32,
    chosen: Chosen,
    _com: Com,
}

impl Speaker {
    pub(crate) fn open() -> Result<Self, SoundError> {
        let com = Com::start();
        let (client, id) = client(0)?;
        // SAFETY: `client` was initialised above, for playing.
        unsafe {
            let size = client.GetBufferSize().map_err(failed("playing"))?;
            let render: IAudioRenderClient = client.GetService().map_err(failed("playing"))?;
            client.Start().map_err(failed("playing"))?;
            Ok(Self {
                render,
                client,
                size,
                chosen: Chosen::new(id),
                _com: com,
            })
        }
    }
}

impl Output for Speaker {
    fn feed(&mut self, next: &mut dyn FnMut(&mut [i16])) -> Result<(), SoundError> {
        self.chosen.still()?;
        let wanted = (RATE / 1000 * IN_DEVICE_MS).min(self.size);
        // SAFETY: a started client.
        let there = unsafe { self.client.GetCurrentPadding() }.map_err(failed("playing"))?;
        let frames = wanted.saturating_sub(there);
        // (Less than 5 ms: not worth it.)
        if frames < RATE / 200 {
            std::thread::sleep(Duration::from_millis(5));
            return Ok(());
        }
        let mut sound = vec![0_i16; frames as usize * CHANNELS];
        next(&mut sound);
        // SAFETY: GetBuffer gives room for `frames` frames of the format
        // asked for (2 x 16 bit), which is exactly what `sound` holds; it is
        // written before ReleaseBuffer and not used afterwards.
        unsafe {
            let to = self.render.GetBuffer(frames).map_err(failed("playing"))?;
            core::ptr::copy_nonoverlapping(sound.as_ptr().cast::<u8>(), to, sound.len() * 2);
            self.render
                .ReleaseBuffer(frames, 0)
                .map_err(failed("playing"))?;
        }
        Ok(())
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        // SAFETY: a started client.
        let _ = unsafe { self.client.Stop() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Computers without sound (such as test machines) get a clear answer;
    /// with sound, both ways open.
    #[test]
    fn opens_or_says_why_not() {
        match Speaker::open() {
            Ok(mut speaker) => {
                let mut asked = 0;
                for _ in 0..20 {
                    let fed = speaker.feed(&mut |out| asked += out.len());
                    assert!(fed.is_ok(), "{fed:?}");
                }
                assert!(asked > 0);
                let mut recorded = Vec::new();
                let read = Loopback::open().and_then(|mut l| {
                    std::thread::sleep(Duration::from_millis(100));
                    l.read(&mut recorded)
                });
                assert!(read.is_ok(), "{read:?}");
            }
            Err(e) => assert!(matches!(e, SoundError::NoDevice), "{e}"),
        }
    }

    /// What is played is recorded, as it is. (By hand: it is heard.)
    #[test]
    #[ignore = "needs a sound output, and plays a tone"]
    fn records_what_is_played() {
        let playing = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let goes_on = std::sync::Arc::clone(&playing);
        let speaker = std::thread::spawn(move || {
            let mut speaker = Speaker::open()?;
            let mut n = 0_usize;
            while goes_on.load(std::sync::atomic::Ordering::SeqCst) {
                speaker.feed(&mut |out| {
                    for v in out.iter_mut() {
                        *v = if (n / 100).is_multiple_of(2) {
                            6000
                        } else {
                            -6000
                        };
                        n += 1;
                    }
                })?;
            }
            Ok::<_, SoundError>(n)
        });
        std::thread::sleep(Duration::from_millis(1500));
        let mut recorded = Vec::new();
        let started = Instant::now();
        let read = Loopback::open().and_then(|mut recorder| {
            while started.elapsed() < Duration::from_secs(3) {
                recorder.read(&mut recorded)?;
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(())
        });
        playing.store(false, std::sync::atomic::Ordering::SeqCst);
        let played = speaker.join();
        assert!(read.is_ok(), "{read:?}");
        assert!(matches!(played, Ok(Ok(n)) if n > 0), "{played:?}");
        let ms = recorded.len() / CHANNELS * 1000 / RATE as usize;
        assert!((2500..=3300).contains(&ms), "{ms} ms recorded in 3 s");
        let loud = recorded.iter().filter(|v| v.unsigned_abs() > 3000).count();
        assert!(
            loud * 10 > recorded.len() * 8,
            "{loud} of {}",
            recorded.len()
        );
    }
}
