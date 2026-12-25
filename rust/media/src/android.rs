//! Android's own H.264 decoder ("MediaCodec"), so phones and tablets show
//! the "Smooth" level with their graphics chip's video engine.
//!
//! Android's decoder object belongs to one thread, and a decoder that gets
//! stuck must not stop the session: it lives on a thread of its own and is
//! asked for one picture at a time, with a time limit.
//!
//! Before the app asks a host for video at all, the decoder has to show a
//! small built-in film correctly ([`decoder_name`]): right places, right
//! colours, every picture at once. Devices differ in all three.

use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use ironrdp_egfx::decode::{DecodedFrame, DecoderError, DecoderResult, H264Decoder, Yuv420Frame};
use ndk::media::media_codec::{
    DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, MediaCodec, MediaCodecDirection,
};
use ndk::media::media_format::MediaFormat;

use crate::sps::{film, prepare, PictureSize, Prepared};

const H264: &str = "video/avc";

/// Colour layouts Android's decoders give (MediaCodecInfo.CodecCapabilities).
const PLANAR: i32 = 19;
const SEMI_PLANAR: i32 = 21;
/// "Any 4:2:0 layout"; some devices report it for semi-planar pictures.
const FLEXIBLE: i32 = 0x7F42_0888;
/// Qualcomm's names for semi-planar pictures in its own row layout.
const QUALCOMM: [i32; 2] = [0x7FA3_0C00, 0x7FA3_0C04];

/// How long one picture may take. A graphics chip needs a few milliseconds;
/// the first picture takes longer while the chip wakes up.
const ONE_PICTURE: Duration = Duration::from_millis(150);
const FIRST_PICTURE: Duration = Duration::from_millis(1500);
/// How long the session waits for the decoder's thread before giving up on
/// it (longer than the thread's own limits).
const GIVE_UP: Duration = Duration::from_secs(4);
/// Time between two pictures, as told to the decoder (60 a second).
const STEP_US: u64 = 16_667;

/// Whether the processor's decoder may stand in: emulators have no graphics
/// chip. Only in debug builds, never in the app people install.
const PROCESSOR_MAY_STAND_IN: bool = cfg!(any(
    debug_assertions,
    feature = "test-without-graphics-chip"
));

/// The decoder that passed the check, or `None`. Checked once.
pub(crate) fn decoder_name() -> Option<String> {
    static NAME: OnceLock<Option<String>> = OnceLock::new();
    NAME.get_or_init(|| {
        let began = Instant::now();
        match check() {
            Ok(name) => {
                tracing::info!(
                    decoder = %name,
                    "video: this device's graphics chip shows the test film correctly ({} ms)",
                    began.elapsed().as_millis()
                );
                Some(name)
            }
            Err(e) => {
                tracing::info!("video: not used on this device: {e}");
                None
            }
        }
    })
    .clone()
}

/// Shows the film twice over (a decoder must also start afresh) and compares.
fn check() -> Result<String, String> {
    if PROCESSOR_MAY_STAND_IN {
        let codec = MediaCodec::from_decoder_type(H264).ok_or("Android has no H.264 decoder")?;
        if codec.name().is_ok_and(|n| is_the_processor(&n)) {
            return check_the_processors();
        }
    }
    let mut decoder = Decoder::default();
    for _ in 0..2 {
        for (n, data) in film::pictures().iter().enumerate() {
            let picture = decoder.decode_yuv420(data).map_err(|e| {
                format!(
                    "picture {n}: {}",
                    decoder.trouble.take().unwrap_or_else(|| e.to_string())
                )
            })?;
            film::check(&picture, n)?;
        }
    }
    decoder.name.take().ok_or_else(|| "no decoder".to_owned())
}

/// A picture on its way to the decoder's thread, and what comes back.
struct Job {
    data: Vec<u8>,
    answer: SyncSender<Answer>,
}

struct Answer {
    picture: Result<Yuv420Frame, String>,
    /// Said once, when a decoder was opened.
    opened: Option<String>,
    times: Times,
}

/// Where the time for a picture went.
#[derive(Clone, Copy, Default)]
struct Times {
    waiting: Duration,
    copying: Duration,
}

/// The decoder as the session sees it.
#[derive(Default)]
pub(crate) struct Decoder {
    jobs: Option<SyncSender<Job>>,
    name: Option<String>,
    trouble: Option<String>,
    stats: Stats,
}

impl Decoder {
    fn ask(&mut self, data: &[u8]) -> Result<Yuv420Frame, String> {
        let jobs = match &self.jobs {
            Some(j) => j.clone(),
            None => {
                let (jobs, work) = sync_channel::<Job>(1);
                std::thread::Builder::new()
                    .name("cipher-desk-video".into())
                    .spawn(move || run(&work))
                    .map_err(|e| format!("thread: {e}"))?;
                self.jobs.insert(jobs).clone()
            }
        };
        let (answer, back) = sync_channel(1);
        let job = Job {
            data: data.to_vec(),
            answer,
        };
        if jobs.try_send(job).is_err() {
            self.jobs = None;
            return Err("the decoder's thread is gone".into());
        }
        match back.recv_timeout(GIVE_UP) {
            Ok(a) => {
                if let Some(name) = a.opened {
                    if self.name.as_deref() != Some(name.as_str()) {
                        tracing::info!(decoder = %name, "video decoder ready");
                    }
                    self.name = Some(name);
                }
                self.stats.times.waiting += a.times.waiting;
                self.stats.times.copying += a.times.copying;
                a.picture
            }
            Err(e) => {
                // The thread is stuck inside Android or died: leave it, and
                // start another with the next picture.
                self.jobs = None;
                Err(match e {
                    RecvTimeoutError::Timeout => "the decoder does not answer".into(),
                    RecvTimeoutError::Disconnected => "the decoder's thread ended".into(),
                })
            }
        }
    }
}

impl H264Decoder for Decoder {
    fn decode(&mut self, data: &[u8]) -> DecoderResult<DecodedFrame> {
        Ok(self.decode_yuv420(data)?.to_rgba())
    }

    fn decode_yuv420(&mut self, data: &[u8]) -> DecoderResult<Yuv420Frame> {
        let began = Instant::now();
        let picture = self.ask(data);
        self.stats.note(began.elapsed(), picture.is_ok());
        picture.map_err(|e| {
            // One line per kind of trouble, not one per picture.
            if self.trouble.as_deref() != Some(e.as_str()) {
                tracing::info!("video decoder: {e}");
                self.trouble = Some(e);
            }
            DecoderError::msg("video decoding failed")
        })
    }

    fn supports_yuv420(&self) -> bool {
        true
    }

    fn wait_until_ready(&mut self) -> bool {
        true
    }

    fn reset(&mut self) {
        // The next picture starts a new stream with a new decoder.
        self.jobs = None;
    }
}

/// One line every 5 seconds while video runs, like the Windows viewer's.
#[derive(Default)]
struct Stats {
    since: Option<Instant>,
    pictures: u32,
    failed: u32,
    total: Duration,
    max: Duration,
    times: Times,
}

impl Stats {
    fn note(&mut self, took: Duration, good: bool) {
        let since = *self.since.get_or_insert_with(Instant::now);
        self.pictures += 1;
        self.failed += u32::from(!good);
        self.total += took;
        self.max = self.max.max(took);
        let elapsed = since.elapsed();
        if elapsed < Duration::from_secs(5) {
            return;
        }
        let n = u128::from(self.pictures);
        tracing::info!(
            "video viewer: {:.1} pictures/s unpacked, unpack avg {} ms (max {} ms; waiting for the graphics chip avg {} ms, copying avg {} ms), {} failed",
            f64::from(self.pictures) / elapsed.as_secs_f64(),
            self.total.as_millis() / n,
            self.max.as_millis(),
            self.times.waiting.as_millis() / n,
            self.times.copying.as_millis() / n,
            self.failed,
        );
        *self = Self::default();
    }
}

/// The decoder's thread: until the session lets go of it.
fn run(work: &Receiver<Job>) {
    let mut open: Option<Open> = None;
    while let Ok(job) = work.recv() {
        let mut opened = None;
        let mut times = Times::default();
        let picture = one(&mut open, &job.data, &mut opened, &mut times);
        if picture.is_err() {
            // Whatever it was: a decoder with an error is of no more use. The
            // next picture that stands on its own opens a new one.
            open = None;
        }
        let _ = job.answer.send(Answer {
            picture,
            opened,
            times,
        });
    }
}

fn one(
    open: &mut Option<Open>,
    data: &[u8],
    opened: &mut Option<String>,
    times: &mut Times,
) -> Result<Yuv420Frame, String> {
    let picture = prepare(data);
    // A new size needs a decoder made for it.
    if let Some(size) = picture.size {
        if open.as_ref().is_some_and(|o| o.size != size) {
            *open = None;
        }
    }
    let decoder = match open {
        Some(o) => o,
        None => {
            let size = picture
                .size
                .ok_or("waiting for a picture that stands on its own")?;
            let new = Open::new(size, &picture)?;
            *opened = Some(new.name.clone());
            open.insert(new)
        }
    };
    decoder.decode(&picture.data, times)
}

/// A running decoder.
struct Open {
    codec: MediaCodec,
    name: String,
    size: PictureSize,
    /// Pictures given to it so far.
    given: u64,
    layout: Option<Layout>,
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = self.codec.stop();
    }
}

/// How the decoder lays a picture out in memory.
#[derive(Clone, Copy, Debug)]
struct Layout {
    colours: i32,
    /// Bytes per row, and rows of brightness before the colours start.
    stride: usize,
    rows: usize,
}

impl Open {
    fn new(size: PictureSize, picture: &Prepared) -> Result<Self, String> {
        // Asking for more than a device knows can be refused: then plainly.
        let mut last = String::new();
        for quick in [true, false] {
            let codec =
                MediaCodec::from_decoder_type(H264).ok_or("Android has no H.264 decoder")?;
            let name = codec.name().map_err(|e| format!("name: {e:?}"))?;
            if is_the_processor(&name) && !PROCESSOR_MAY_STAND_IN {
                return Err(format!("only the processor can decode here ({name})"));
            }
            let format = wanted(size, picture, quick);
            let started = codec
                .configure(&format, None, MediaCodecDirection::Decoder)
                .and_then(|()| codec.start());
            match started {
                Ok(()) => {
                    return Ok(Self {
                        codec,
                        name,
                        size,
                        given: 0,
                        layout: None,
                    })
                }
                Err(e) => last = format!("{name} did not start: {e:?}"),
            }
        }
        Err(last)
    }

    /// One picture in, the same picture out.
    fn decode(&mut self, data: &[u8], times: &mut Times) -> Result<Yuv420Frame, String> {
        let limit = Limit::new(if self.given == 0 {
            FIRST_PICTURE
        } else {
            ONE_PICTURE
        });
        let stamp = self.give(data, 0, &limit)?;
        loop {
            // (An older one that comes first was late, and is out of date.)
            let (picture, of) = self.take(&limit, times)?;
            if of == stamp {
                return Ok(picture);
            }
        }
    }

    /// Hands over the data of one picture; returns its time stamp.
    fn give(&mut self, data: &[u8], flags: u32, limit: &Limit) -> Result<u64, String> {
        let stamp = self.given * STEP_US;
        let mut input = loop {
            match self.codec.dequeue_input_buffer(limit.left()) {
                Ok(DequeuedInputBufferResult::Buffer(b)) => break b,
                Ok(DequeuedInputBufferResult::TryAgainLater) => {
                    if limit.left().is_zero() {
                        return Err("the decoder takes no pictures".into());
                    }
                }
                Err(e) => return Err(format!("input: {e:?}")),
            }
        };
        let Some(room) = input.buffer_mut().get_mut(..data.len()) else {
            return Err(format!("a picture of {} bytes does not fit", data.len()));
        };
        for (to, from) in room.iter_mut().zip(data) {
            to.write(*from);
        }
        self.codec
            .queue_input_buffer(input, 0, data.len(), stamp, flags)
            .map_err(|e| format!("input: {e:?}"))?;
        self.given += 1;
        Ok(stamp)
    }

    /// The next picture that comes out, and its time stamp.
    fn take(&mut self, limit: &Limit, times: &mut Times) -> Result<(Yuv420Frame, u64), String> {
        loop {
            match self.codec.dequeue_output_buffer(limit.left()) {
                Ok(DequeuedOutputBufferInfoResult::Buffer(b)) => {
                    times.waiting = limit.began.elapsed();
                    let copying = Instant::now();
                    let layout = match self.layout {
                        Some(l) => l,
                        None => layout(&b.format(), self.size)?,
                    };
                    self.layout = Some(layout);
                    let info = b.info();
                    let stamp = u64::try_from(info.presentation_time_us()).unwrap_or(u64::MAX);
                    let start = usize::try_from(info.offset()).unwrap_or(0);
                    let len = info.size();
                    // The last row may lack its padding, and some devices
                    // count differently: all there is may be read.
                    let bytes = b.buffer().get(start..).unwrap_or(&[]);
                    let picture = read(bytes, self.size, layout)
                        .ok_or_else(|| format!("unexpected picture: {len} bytes, {layout:?}"));
                    times.copying = copying.elapsed();
                    self.codec
                        .release_output_buffer(b, false)
                        .map_err(|e| format!("output: {e:?}"))?;
                    return picture.map(|p| (p, stamp));
                }
                Ok(DequeuedOutputBufferInfoResult::OutputFormatChanged) => self.layout = None,
                Ok(DequeuedOutputBufferInfoResult::OutputBuffersChanged) => {}
                Ok(DequeuedOutputBufferInfoResult::TryAgainLater) => {
                    if limit.left().is_zero() {
                        return Err(format!("no picture within {} ms", limit.most.as_millis()));
                    }
                }
                Err(e) => return Err(format!("output: {e:?}")),
            }
        }
    }
}

/// How long something may take.
struct Limit {
    began: Instant,
    most: Duration,
}

impl Limit {
    fn new(most: Duration) -> Self {
        Self {
            began: Instant::now(),
            most,
        }
    }

    fn left(&self) -> Duration {
        self.most.saturating_sub(self.began.elapsed())
    }
}

/// Debug builds on an emulator only: Android's processor decoder always gives
/// a picture out one picture late, which a graphics chip must not. So the
/// whole film goes in, then the "end of stream" mark; every picture must come
/// out right. Checks everything but the delay.
fn check_the_processors() -> Result<String, String> {
    const END_OF_STREAM: u32 = 4;
    let film = film::pictures();
    let first = prepare(&film[0]);
    let size = first.size.ok_or("the film has no size")?;
    let mut open = Open::new(size, &first)?;
    let limit = Limit::new(Duration::from_secs(10));
    let mut out = Vec::new();
    for (n, data) in film.iter().enumerate() {
        let last = n + 1 == film.len();
        let flags = if last { END_OF_STREAM } else { 0 };
        open.give(&prepare(data).data, flags, &limit)?;
        // What is ready goes out, or the decoder runs out of room.
        let soon = Limit::new(Duration::from_millis(100));
        out.extend(open.take(&soon, &mut Times::default()));
    }
    while out.len() < film.len() {
        out.push(open.take(&limit, &mut Times::default())?);
    }
    for (n, (picture, stamp)) in out.iter().enumerate() {
        if *stamp != n as u64 * STEP_US {
            return Err(format!("picture {n} came out as {stamp}"));
        }
        film::check(picture, n)?;
    }
    Ok(open.name.clone())
}

/// Android's own decoders work on the processor.
fn is_the_processor(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("omx.google.") || n.starts_with("c2.android.") || n.contains(".sw.")
}

/// What the decoder is asked for. `quick`: also not to hold pictures back and
/// to run at full speed; devices that don't know these ignore them.
fn wanted(size: PictureSize, picture: &Prepared, quick: bool) -> MediaFormat {
    let mut f = MediaFormat::new();
    f.set_str("mime", H264);
    f.set_i32("width", i32::from(size.width));
    f.set_i32("height", i32::from(size.height));
    f.set_i32("color-format", SEMI_PLANAR);
    // A whole sharp picture can be large.
    let pixels = i32::from(size.width) * i32::from(size.height);
    f.set_i32("max-input-size", (pixels * 3 / 2).max(1024 * 1024));
    f.set_buffer("csd-0", &picture.sps);
    f.set_buffer("csd-1", &picture.pps);
    if quick {
        f.set_i32("low-latency", 1);
        f.set_i32("priority", 0);
        f.set_i32("vendor.qti-ext-dec-low-latency.enable", 1);
        f.set_i32("vendor.qti-ext-dec-picture-order.enable", 1);
    }
    f
}

fn layout(format: &MediaFormat, size: PictureSize) -> Result<Layout, String> {
    let number = |key: &str| {
        format
            .i32(key)
            .and_then(|v| usize::try_from(v).ok())
            .filter(|v| *v > 0)
    };
    let colours = format.i32("color-format").unwrap_or(0);
    if !(colours == PLANAR
        || colours == SEMI_PLANAR
        || colours == FLEXIBLE
        || QUALCOMM.contains(&colours))
    {
        return Err(format!("unknown colour layout {colours:#x}"));
    }
    let stride = number("stride")
        .or_else(|| number("width"))
        .unwrap_or(0)
        .max(usize::from(size.width));
    let rows = number("slice-height")
        .or_else(|| number("height"))
        .unwrap_or(0)
        .max(usize::from(size.height));
    let l = Layout {
        colours,
        stride,
        rows,
    };
    tracing::debug!(layout = ?l, "video picture layout");
    Ok(l)
}

fn read(bytes: &[u8], size: PictureSize, l: Layout) -> Option<Yuv420Frame> {
    let chroma_at = l.stride.checked_mul(l.rows)?;
    if l.colours == PLANAR {
        crate::yuv::i420_to_yuv420_at(bytes, size.width, size.height, l.stride, chroma_at, l.rows)
    } else {
        crate::yuv::nv12_to_yuv420_at(bytes, size.width, size.height, l.stride, chroma_at)
    }
}
