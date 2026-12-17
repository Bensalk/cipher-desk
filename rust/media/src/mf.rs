//! Windows Media Foundation H.264 encoder and decoder.
//!
//! Reviewed exception to the "no unsafe code" rule (CONTRIBUTING.md): Media
//! Foundation is a COM API, and every call into it is `unsafe` in the
//! `windows` crate. Each call has a SAFETY comment. Nothing here touches
//! passwords or network data other than the picture bytes it is given.
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use ironrdp_egfx::decode::{DecodedFrame, DecoderError, DecoderResult, H264Decoder, Yuv420Frame};
use windows::core::{Interface, GUID, PWSTR};
use windows::Win32::Media::MediaFoundation::{
    eAVEncCommonRateControlMode_LowDelayVBR, eAVEncH264VProfile_Main, CLSID_MSH264DecoderMFT,
    CODECAPI_AVEncCommonMeanBitRate, CODECAPI_AVEncCommonRateControlMode,
    CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize,
    CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVLowLatencyMode, ICodecAPI, IMFActivate,
    IMFMediaEventGenerator, IMFMediaType, IMFSample, IMFTransform, METransformHaveOutput,
    METransformNeedInput, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFMediaType_Video, MFStartup, MFTEnumEx, MFT_FRIENDLY_NAME_Attribute, MFVideoFormat_H264,
    MFVideoFormat_NV12, MFVideoInterlace_Progressive, MFSTARTUP_LITE, MFT_CATEGORY_VIDEO_ENCODER,
    MFT_ENUM_FLAG, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT,
    MFT_MESSAGE_COMMAND_DRAIN, MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
    MFT_REGISTER_TYPE_INFO, MF_EVENT_FLAG_NO_WAIT, MF_E_NOTACCEPTING, MF_E_NO_EVENTS_AVAILABLE,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_E_TRANSFORM_TYPE_NOT_SET,
    MF_LOW_LATENCY, MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO,
    MF_MT_SUBTYPE, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK, MF_VERSION,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::{VARIANT, VT_UI4};

use crate::MediaError;

/// Pictures per second the encoder is told to expect.
const FRAME_RATE: u32 = 30;
/// One picture's time in Media Foundation units (100 ns).
const FRAME_TIME: i64 = 10_000_000 / FRAME_RATE as i64;
/// How long a graphics chip's encoder may take to ask for a picture.
const INPUT_WAIT: Duration = Duration::from_secs(1);
/// How long to wait for a picture's H.264 before returning (it comes later).
const OUTPUT_WAIT: Duration = Duration::from_millis(150);

fn failed(what: &str, e: &windows::core::Error) -> MediaError {
    MediaError::Failed(format!("{what}: {:#010x}", e.code().0))
}

/// Starts COM (multithreaded) on this thread and Media Foundation once per
/// process. False when Media Foundation is not installed.
fn startup() -> bool {
    // SAFETY: plain COM start for the calling thread; a thread that already
    // started COM in another mode keeps it (the error is ignored on purpose,
    // Media Foundation works in both).
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    static STARTED: OnceLock<bool> = OnceLock::new();
    // SAFETY: MFStartup has no preconditions; it is called once and Media
    // Foundation then stays up for the life of the process.
    *STARTED.get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }.is_ok())
}

// ------------------------------------------------------------ encoders

struct Candidate {
    activate: IMFActivate,
    name: String,
    hardware: bool,
}

fn video_type(subtype: GUID) -> MFT_REGISTER_TYPE_INFO {
    MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: subtype,
    }
}

/// The H.264 encoders taking NV12 that `flags` selects.
fn find_encoders(flags: MFT_ENUM_FLAG, hardware: bool) -> Vec<Candidate> {
    let input = video_type(MFVideoFormat_NV12);
    let output = video_type(MFVideoFormat_H264);
    let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: the type infos live until the call returns; on success `list`
    // is a CoTaskMemAlloc'd array of `count` entries, read and freed below.
    let found = unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            flags,
            Some(&input as *const MFT_REGISTER_TYPE_INFO),
            Some(&output as *const MFT_REGISTER_TYPE_INFO),
            &mut list,
            &mut count,
        )
    };
    let mut out = Vec::new();
    if found.is_err() || list.is_null() {
        return out;
    }
    for i in 0..count as usize {
        // SAFETY: `i < count`, inside the array MFTEnumEx returned. `take`
        // moves each reference out, so freeing the array below releases nothing twice.
        let slot = unsafe { &mut *list.add(i) };
        if let Some(activate) = slot.take() {
            let name = friendly_name(&activate);
            out.push(Candidate {
                activate,
                name,
                hardware,
            });
        }
    }
    // SAFETY: the array came from MFTEnumEx and is freed exactly once.
    unsafe { CoTaskMemFree(Some(list as *const c_void)) };
    out
}

fn friendly_name(activate: &IMFActivate) -> String {
    let mut text = PWSTR::null();
    let mut len = 0u32;
    // SAFETY: on success `text` is a CoTaskMemAlloc'd string, read and freed here.
    let ok =
        unsafe { activate.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut text, &mut len) }
            .is_ok();
    if !ok || text.is_null() {
        return "H.264 encoder".to_owned();
    }
    // SAFETY: `text` is a valid NUL-terminated string from Media Foundation.
    let name = unsafe { text.to_string() }.unwrap_or_default();
    // SAFETY: freed exactly once, as GetAllocatedString requires.
    unsafe { CoTaskMemFree(Some(text.0 as *const c_void)) };
    name
}

fn candidates() -> Vec<Candidate> {
    if !startup() {
        return Vec::new();
    }
    let mut list = find_encoders(
        MFT_ENUM_FLAG(MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_SORTANDFILTER.0),
        true,
    );
    list.extend(find_encoders(
        MFT_ENUM_FLAG(MFT_ENUM_FLAG_SYNCMFT.0 | MFT_ENUM_FLAG_SORTANDFILTER.0),
        false,
    ));
    list
}

pub(crate) fn encoder_list() -> Vec<crate::EncoderInfo> {
    candidates()
        .into_iter()
        .map(|c| crate::EncoderInfo {
            name: c.name,
            hardware: c.hardware,
        })
        .collect()
}

fn pack(hi: u32, lo: u32) -> u64 {
    (u64::from(hi) << 32) | u64::from(lo)
}

fn new_type(subtype: &GUID, width: u32, height: u32) -> windows::core::Result<IMFMediaType> {
    // SAFETY: a fresh media type; the attribute keys and values are plain data.
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        if width > 0 && height > 0 {
            t.SetUINT64(&MF_MT_FRAME_SIZE, pack(width, height))?;
        }
        t.SetUINT64(&MF_MT_FRAME_RATE, pack(FRAME_RATE, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        Ok(t)
    }
}

/// Sets a whole-number codec setting. Not every encoder has every setting:
/// failures are ignored (the encoder keeps its own choice).
fn set_codec_value(api: &ICodecAPI, key: &GUID, value: u32) {
    let mut v = VARIANT::default();
    // SAFETY: writes the type tag and the matching union field of a
    // zero-initialised VARIANT; a VT_UI4 holds no references to release.
    unsafe {
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VT_UI4;
        inner.Anonymous.ulVal = value;
    }
    // SAFETY: `key` and `v` live for the call.
    let _ = unsafe { api.SetValue(key, &v) };
}

/// Copies `bytes` into a new Media Foundation sample.
fn sample_from(bytes: &[u8], time: i64) -> windows::core::Result<IMFSample> {
    let len =
        u32::try_from(bytes.len()).map_err(|_| windows::core::Error::from(MF_E_NOTACCEPTING))?;
    // SAFETY: the buffer is `len` bytes long; it is locked only while the
    // bytes are copied in, then unlocked before it is used.
    unsafe {
        let buffer = MFCreateMemoryBuffer(len)?;
        let mut data: *mut u8 = std::ptr::null_mut();
        buffer.Lock(&mut data, None, None)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(len)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(time)?;
        sample.SetSampleDuration(FRAME_TIME)?;
        Ok(sample)
    }
}

/// The bytes of a sample, all its buffers in one piece.
fn sample_bytes(sample: &IMFSample) -> windows::core::Result<Vec<u8>> {
    // SAFETY: the buffer is locked only while its current length is copied out.
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut data: *mut u8 = std::ptr::null_mut();
        let mut len = 0u32;
        buffer.Lock(&mut data, None, Some(&mut len as *mut u32))?;
        let out = if data.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(data, len as usize).to_vec()
        };
        buffer.Unlock()?;
        Ok(out)
    }
}

/// One Media Foundation transform (encoder or decoder) and how to read from it.
struct Transform {
    t: IMFTransform,
    provides_samples: bool,
    output_size: u32,
}

enum Pulled {
    /// A finished output sample.
    Data(Vec<u8>),
    /// The output format changed and was taken up; read again.
    Changed,
    /// Nothing until more input.
    NeedInput,
}

impl Transform {
    fn update_output_info(&mut self) -> windows::core::Result<()> {
        // SAFETY: plain query of stream 0.
        let info = unsafe { self.t.GetOutputStreamInfo(0) }?;
        self.provides_samples = info.dwFlags
            & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0)
                as u32
            != 0;
        self.output_size = info.cbSize;
        Ok(())
    }

    fn start_streaming(&self) {
        // SAFETY: standard start messages; failures only mean the transform
        // does not need them.
        unsafe {
            let _ = self.t.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self.t.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
            let _ = self.t.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
        }
    }

    fn input(&self, sample: &IMFSample) -> windows::core::Result<()> {
        // SAFETY: the sample is valid for the call; the transform keeps its own reference.
        unsafe { self.t.ProcessInput(0, sample, 0) }
    }

    /// Reads one output sample. `on_change` picks the new output type when
    /// the transform says its format changed.
    fn pull(
        &mut self,
        min_size: u32,
        on_change: &mut dyn FnMut(&IMFTransform) -> windows::core::Result<()>,
    ) -> windows::core::Result<Pulled> {
        let ours = if self.provides_samples {
            None
        } else {
            let size = self.output_size.max(min_size).max(4096);
            // SAFETY: a new empty sample with a `size`-byte buffer for the transform to fill.
            let sample = unsafe {
                let s = MFCreateSample()?;
                s.AddBuffer(&MFCreateMemoryBuffer(size)?)?;
                s
            };
            Some(sample)
        };
        let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: ManuallyDrop::new(ours),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        }];
        let mut status = 0u32;
        // SAFETY: `buffers` lives for the call; the transform fills it in.
        let result = unsafe { self.t.ProcessOutput(0, &mut buffers, &mut status) };
        // SAFETY: each field is taken back exactly once, so the references the
        // sample and event collection hold are released when they drop here.
        let (sample, _events) = unsafe {
            (
                ManuallyDrop::take(&mut buffers[0].pSample),
                ManuallyDrop::take(&mut buffers[0].pEvents),
            )
        };
        match result {
            Ok(()) => match sample {
                Some(s) => Ok(Pulled::Data(sample_bytes(&s)?)),
                None => Ok(Pulled::NeedInput),
            },
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(Pulled::NeedInput),
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                on_change(&self.t)?;
                self.update_output_info()?;
                Ok(Pulled::Changed)
            }
            Err(e) => Err(e),
        }
    }
}

/// The encoder in use, and the others to fall back to if it fails.
pub(crate) struct Encoder {
    current: OpenEncoder,
    spare: Vec<Candidate>,
    width: u32,
    height: u32,
}

// SAFETY: the encoder's COM objects are created in the multithreaded
// apartment (see `startup`) and used by one thread at a time (`&mut self`).
unsafe impl Send for Encoder {}

struct OpenEncoder {
    tf: Transform,
    codec: Option<ICodecAPI>,
    /// Set for a graphics chip's (asynchronous) encoder.
    events: Option<IMFMediaEventGenerator>,
    /// Pictures the asynchronous encoder asked for and has not had yet.
    wanted: u32,
    name: String,
    hardware: bool,
    started: Instant,
    last_time: i64,
}

impl Encoder {
    pub(crate) fn open(width: u16, height: u16) -> Result<Self, MediaError> {
        let (width, height) = (u32::from(width), u32::from(height));
        let mut list = candidates();
        if list.is_empty() {
            return Err(MediaError::Unavailable);
        }
        list.reverse(); // `pop` takes the best first
        let mut last = MediaError::Unavailable;
        while let Some(c) = list.pop() {
            match OpenEncoder::open(&c, width, height) {
                Ok(current) => {
                    tracing::info!(encoder = %current.name, hardware = current.hardware, width, height, "video encoder ready");
                    return Ok(Self {
                        current,
                        spare: list,
                        width,
                        height,
                    });
                }
                Err(e) => {
                    tracing::info!(encoder = %c.name, error = %e, "video encoder could not start");
                    last = e;
                }
            }
        }
        Err(last)
    }

    pub(crate) fn name(&self) -> &str {
        &self.current.name
    }

    pub(crate) fn hardware(&self) -> bool {
        self.current.hardware
    }

    pub(crate) fn encode(&mut self, nv12: &[u8], key_frame: bool) -> Result<Vec<u8>, MediaError> {
        match self
            .current
            .encode(nv12, key_frame, self.width, self.height)
        {
            Ok(out) => Ok(out),
            Err(e) => {
                tracing::info!(encoder = %self.current.name, error = %e, "video encoder failed; trying the next one");
                while let Some(c) = self.spare.pop() {
                    let Ok(next) = OpenEncoder::open(&c, self.width, self.height) else {
                        continue;
                    };
                    self.current = next;
                    tracing::info!(encoder = %self.current.name, hardware = self.current.hardware, "video encoder ready");
                    // A new encoder starts with a picture of its own.
                    return self.current.encode(nv12, true, self.width, self.height);
                }
                Err(e)
            }
        }
    }
}

impl OpenEncoder {
    fn open(c: &Candidate, width: u32, height: u32) -> Result<Self, MediaError> {
        // SAFETY: creates the encoder the activation object describes.
        let t: IMFTransform =
            unsafe { c.activate.ActivateObject() }.map_err(|e| failed("start", &e))?;
        let mut is_async = false;
        // SAFETY: attribute reads and writes on the new encoder.
        if let Ok(attrs) = unsafe { t.GetAttributes() } {
            unsafe {
                if attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0 {
                    attrs
                        .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
                        .map_err(|e| failed("unlock", &e))?;
                    is_async = true;
                }
                let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            }
        }
        let bitrate = (width * height * 6).clamp(2_000_000, 40_000_000);
        let codec = t.cast::<ICodecAPI>().ok();
        if let Some(api) = &codec {
            set_codec_value(api, &CODECAPI_AVLowLatencyMode, 1);
            set_codec_value(
                api,
                &CODECAPI_AVEncCommonRateControlMode,
                eAVEncCommonRateControlMode_LowDelayVBR.0 as u32,
            );
            set_codec_value(api, &CODECAPI_AVEncCommonMeanBitRate, bitrate);
            set_codec_value(api, &CODECAPI_AVEncMPVDefaultBPictureCount, 0);
            set_codec_value(api, &CODECAPI_AVEncMPVGOPSize, 600);
        }
        // Encoders take their output type first, then the input type.
        let out =
            new_type(&MFVideoFormat_H264, width, height).map_err(|e| failed("output type", &e))?;
        // SAFETY: attribute writes on our own media type, then handing it to the encoder.
        unsafe {
            out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)
                .map_err(|e| failed("bitrate", &e))?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)
                .map_err(|e| failed("profile", &e))?;
            t.SetOutputType(0, &out, 0)
                .map_err(|e| failed("output type", &e))?;
        }
        let input =
            new_type(&MFVideoFormat_NV12, width, height).map_err(|e| failed("input type", &e))?;
        // SAFETY: hands our media type to the encoder.
        unsafe { t.SetInputType(0, &input, 0) }.map_err(|e| failed("input type", &e))?;

        let events = if is_async {
            Some(
                t.cast::<IMFMediaEventGenerator>()
                    .map_err(|e| failed("events", &e))?,
            )
        } else {
            None
        };
        let mut tf = Transform {
            t,
            provides_samples: false,
            output_size: 0,
        };
        tf.update_output_info()
            .map_err(|e| failed("output info", &e))?;
        tf.start_streaming();
        Ok(Self {
            tf,
            codec,
            events,
            wanted: 0,
            name: c.name.clone(),
            hardware: c.hardware,
            started: Instant::now(),
            last_time: -1,
        })
    }

    fn next_time(&mut self) -> i64 {
        let elapsed = i64::try_from(self.started.elapsed().as_nanos() / 100).unwrap_or(i64::MAX);
        // Times must keep increasing even for pictures taken in the same instant.
        self.last_time = elapsed.max(self.last_time + 1);
        self.last_time
    }

    fn pull_into(&mut self, out: &mut Vec<u8>, min_size: u32) -> windows::core::Result<bool> {
        loop {
            match self.tf.pull(min_size, &mut keep_first_type)? {
                Pulled::Data(bytes) => {
                    out.extend_from_slice(&bytes);
                    return Ok(true);
                }
                Pulled::Changed => {}
                Pulled::NeedInput => return Ok(false),
            }
        }
    }

    /// The next event of an asynchronous encoder, if one is waiting.
    fn next_event(&self) -> windows::core::Result<Option<u32>> {
        let Some(gen) = &self.events else {
            return Ok(None);
        };
        // SAFETY: non-blocking event read; the event is released when it drops.
        match unsafe { gen.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
            Ok(ev) => Ok(Some(unsafe { ev.GetType() }?)),
            Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn encode(
        &mut self,
        nv12: &[u8],
        key_frame: bool,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, MediaError> {
        let min_size = width * height * 3 / 2;
        if key_frame {
            if let Some(api) = &self.codec {
                set_codec_value(api, &CODECAPI_AVEncVideoForceKeyFrame, 1);
            }
        }
        let time = self.next_time();
        let sample = sample_from(nv12, time).map_err(|e| failed("picture", &e))?;
        let mut out = Vec::new();

        if self.events.is_none() {
            // Processor encoder: in, then read until it wants more.
            let mut sent = false;
            for _ in 0..2 {
                match self.tf.input(&sample) {
                    Ok(()) => {
                        sent = true;
                        break;
                    }
                    // Still holding output: read it, then try again.
                    Err(e) if e.code() == MF_E_NOTACCEPTING => {
                        while self
                            .pull_into(&mut out, min_size)
                            .map_err(|e| failed("read", &e))?
                        {}
                    }
                    Err(e) => return Err(failed("write", &e)),
                }
            }
            if !sent {
                return Err(MediaError::Failed("encoder does not take pictures".into()));
            }
            while self
                .pull_into(&mut out, min_size)
                .map_err(|e| failed("read", &e))?
            {}
            return Ok(out);
        }

        // Graphics chip encoder: it says when it wants a picture and when
        // H.264 is ready.
        let need = METransformNeedInput.0 as u32;
        let have = METransformHaveOutput.0 as u32;
        let deadline = Instant::now() + INPUT_WAIT;
        while self.wanted == 0 {
            match self.next_event().map_err(|e| failed("event", &e))? {
                Some(t) if t == need => self.wanted += 1,
                Some(t) if t == have => {
                    self.pull_into(&mut out, min_size)
                        .map_err(|e| failed("read", &e))?;
                }
                Some(_) => {}
                None if Instant::now() > deadline => {
                    return Err(MediaError::Failed(
                        "encoder did not ask for a picture".into(),
                    ))
                }
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        self.tf.input(&sample).map_err(|e| failed("write", &e))?;
        self.wanted -= 1;

        let until = Instant::now() + OUTPUT_WAIT;
        let mut got = false;
        loop {
            match self.next_event().map_err(|e| failed("event", &e))? {
                Some(t) if t == have => {
                    got |= self
                        .pull_into(&mut out, min_size)
                        .map_err(|e| failed("read", &e))?;
                }
                Some(t) if t == need => self.wanted += 1,
                Some(_) => {}
                None if got || Instant::now() > until => break,
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        Ok(out)
    }
}

/// For an encoder whose output format changed: take its first offer.
fn keep_first_type(t: &IMFTransform) -> windows::core::Result<()> {
    // SAFETY: reads the encoder's offered type and sets it back.
    unsafe {
        let offered = t.GetOutputAvailableType(0, 0)?;
        t.SetOutputType(0, &offered, 0)
    }
}

// ------------------------------------------------------------ decoder

/// Windows' H.264 decoder, started on first use.
#[derive(Default)]
pub(crate) struct Decoder {
    inner: Option<OpenDecoder>,
    failed: bool,
}

// SAFETY: as for `Encoder`: created in the multithreaded apartment on the
// thread that first decodes, used by one thread at a time (`&mut self`).
unsafe impl Send for Decoder {}

struct OpenDecoder {
    tf: Transform,
    width: u32,
    height: u32,
    stride: u32,
    last_time: i64,
}

/// Picks the decoder's NV12 output and returns its size and row stride.
fn choose_nv12(t: &IMFTransform) -> windows::core::Result<(u32, u32, u32)> {
    for i in 0.. {
        // SAFETY: reads the decoder's offers one by one until NV12 or the end.
        let offered = unsafe { t.GetOutputAvailableType(0, i) }?;
        // SAFETY: attribute read on the offered type.
        if unsafe { offered.GetGUID(&MF_MT_SUBTYPE) }? != MFVideoFormat_NV12 {
            continue;
        }
        // SAFETY: sets the offered type back on the decoder, then reads it.
        unsafe { t.SetOutputType(0, &offered, 0) }?;
        let size = unsafe { offered.GetUINT64(&MF_MT_FRAME_SIZE) }.unwrap_or(0);
        let (width, height) = ((size >> 32) as u32, (size & 0xFFFF_FFFF) as u32);
        let stride = unsafe { offered.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
            .ok()
            .map(|s| (s as i32).unsigned_abs())
            .filter(|&s| s >= width)
            .unwrap_or(width);
        return Ok((width, height, stride));
    }
    Err(windows::core::Error::from(MF_E_TRANSFORM_STREAM_CHANGE))
}

impl OpenDecoder {
    fn open() -> windows::core::Result<Self> {
        // SAFETY: creates Windows' own H.264 decoder in this process.
        let t: IMFTransform =
            unsafe { CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER) }?;
        // SAFETY: attribute and codec setting writes on the new decoder.
        unsafe {
            if let Ok(attrs) = t.GetAttributes() {
                let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            }
        }
        if let Ok(api) = t.cast::<ICodecAPI>() {
            set_codec_value(&api, &CODECAPI_AVLowLatencyMode, 1);
        }
        // A size to start with; the decoder announces the real one (a
        // format change) when the first picture says otherwise.
        let input = new_type(&MFVideoFormat_H264, 1920, 1088)?;
        // SAFETY: hands our media type to the decoder.
        unsafe { t.SetInputType(0, &input, 0) }?;
        let (width, height, stride) = choose_nv12(&t)?;
        let mut tf = Transform {
            t,
            provides_samples: false,
            output_size: 0,
        };
        tf.update_output_info()?;
        tf.start_streaming();
        Ok(Self {
            tf,
            width,
            height,
            stride,
            last_time: 0,
        })
    }

    fn decode(&mut self, data: &[u8]) -> windows::core::Result<Option<Yuv420Frame>> {
        self.last_time += FRAME_TIME;
        let sample = sample_from(data, self.last_time)?;
        let mut picture = None;
        let mut sent = false;
        for _ in 0..3 {
            match self.tf.input(&sample) {
                Ok(()) => sent = true,
                // Still holding pictures: read them, then try again.
                Err(e) if e.code() == MF_E_NOTACCEPTING => {}
                Err(e) if e.code() == MF_E_TRANSFORM_TYPE_NOT_SET => {
                    (self.width, self.height, self.stride) = choose_nv12(&self.tf.t)?;
                    self.tf.update_output_info()?;
                }
                Err(e) => return Err(e),
            }
            if let Some(p) = self.read_pictures()? {
                picture = Some(p);
            }
            if sent {
                break;
            }
        }
        if picture.is_none() && sent {
            // The decoder holds the picture back for later ones: ask for it now.
            // SAFETY: a standard message; the decoder then gives out what it
            // holds and keeps decoding the stream that follows.
            unsafe { self.tf.t.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0) }?;
            picture = self.read_pictures()?;
        }
        Ok(picture)
    }

    /// Reads every finished picture; returns the newest.
    fn read_pictures(&mut self) -> windows::core::Result<Option<Yuv420Frame>> {
        let mut picture = None;
        loop {
            let min = self.stride.max(16) * self.height.max(16) * 3 / 2;
            let (w, h, s) = (&mut self.width, &mut self.height, &mut self.stride);
            let mut on_change = |t: &IMFTransform| -> windows::core::Result<()> {
                (*w, *h, *s) = choose_nv12(t)?;
                Ok(())
            };
            match self.tf.pull(min, &mut on_change)? {
                Pulled::Data(bytes) => {
                    if let Some(f) = self.to_frame(&bytes) {
                        picture = Some(f);
                    }
                }
                Pulled::Changed => {}
                Pulled::NeedInput => return Ok(picture),
            }
        }
    }

    /// An NV12 output buffer as separate planes.
    fn to_frame(&self, bytes: &[u8]) -> Option<Yuv420Frame> {
        let (w, h) = (
            u16::try_from(self.width).ok()?,
            u16::try_from(self.height).ok()?,
        );
        // Rows may be wider than the picture: the buffer holds exactly
        // 1.5 x height rows, which gives their length.
        let rows = usize::from(h) * 3 / 2;
        let derived = bytes.len() / rows.max(1);
        let stride = if derived >= usize::from(w) && derived * rows == bytes.len() {
            derived
        } else {
            self.stride as usize
        };
        let frame = crate::yuv::nv12_to_yuv420(bytes, w, h, stride);
        if frame.is_none() {
            tracing::debug!(
                w,
                h,
                stride,
                bytes = bytes.len(),
                "video decoder output has an unexpected size"
            );
        }
        frame
    }
}

impl Decoder {
    fn ready(&mut self) -> Option<&mut OpenDecoder> {
        if self.inner.is_none() && !self.failed {
            if startup() {
                match OpenDecoder::open() {
                    Ok(d) => {
                        tracing::info!("video decoder ready");
                        self.inner = Some(d);
                    }
                    Err(e) => {
                        tracing::info!(error = %failed("decoder", &e), "video decoder could not start");
                        self.failed = true;
                    }
                }
            } else {
                self.failed = true;
            }
        }
        self.inner.as_mut()
    }
}

impl H264Decoder for Decoder {
    fn decode(&mut self, data: &[u8]) -> DecoderResult<DecodedFrame> {
        Ok(self.decode_yuv420(data)?.to_rgba())
    }

    fn decode_yuv420(&mut self, data: &[u8]) -> DecoderResult<Yuv420Frame> {
        let Some(d) = self.ready() else {
            return Err(DecoderError::msg("no video decoder"));
        };
        match d.decode(data) {
            Ok(Some(frame)) => Ok(frame),
            Ok(None) => {
                tracing::debug!(bytes = data.len(), "video decode gave no picture");
                Err(DecoderError::msg("no picture yet"))
            }
            Err(e) => {
                let code = format!("{:#010x}", e.code().0);
                tracing::debug!(code = %code, "video decode failed");
                Err(DecoderError::msg(format!("decode failed: {code}")))
            }
        }
    }

    fn supports_yuv420(&self) -> bool {
        true
    }

    fn wait_until_ready(&mut self) -> bool {
        self.ready().is_some()
    }

    fn reset(&mut self) {
        if let Some(d) = &self.inner {
            // SAFETY: flushing drops the decoder's held pictures; the next
            // picture starts a fresh stream.
            let _ = unsafe { d.tf.t.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0) };
        }
    }
}
