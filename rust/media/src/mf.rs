//! Windows Media Foundation H.264 encoder and decoder.
//!
//! Reviewed exception to the "no unsafe code" rule (CONTRIBUTING.md): Media
//! Foundation is a COM API, and every call into it is `unsafe` in the
//! `windows` crate. Each call has a SAFETY comment. Nothing here touches
//! passwords or network data other than the picture bytes it is given.
#![allow(unsafe_code)]

use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use ironrdp_egfx::decode::{DecodedFrame, DecoderError, DecoderResult, H264Decoder, Yuv420Frame};
use windows::core::{IUnknown, Interface, GUID, PWSTR};
use windows::Win32::Foundation::{E_NOINTERFACE, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11Multithread, ID3D11Texture2D, ID3D11VideoDevice,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_DECODER_PROFILE_H264_VLD_NOFGT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
};
use windows::Win32::Media::MediaFoundation::{
    eAVEncCommonRateControlMode_LowDelayVBR, eAVEncCommonRateControlMode_UnconstrainedVBR,
    eAVEncH264VProfile_Main, CLSID_MSH264DecoderMFT, CODECAPI_AVEncCommonMeanBitRate,
    CODECAPI_AVEncCommonRateControlMode, CODECAPI_AVEncMPVDefaultBPictureCount,
    CODECAPI_AVEncMPVGOPSize, CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVEncVideoMaxQP,
    CODECAPI_AVLowLatencyMode, ICodecAPI, IMF2DBuffer, IMF2DBuffer2, IMFActivate,
    IMFDXGIDeviceManager, IMFMediaEventGenerator, IMFMediaType, IMFSample, IMFTransform,
    METransformHaveOutput, METransformNeedInput, MF2DBuffer_LockFlags_Read,
    MFCreateDXGIDeviceManager, MFCreateDXGISurfaceBuffer, MFCreateMediaType, MFCreateMemoryBuffer,
    MFCreateSample, MFMediaType_Video, MFStartup, MFTEnumEx, MFT_FRIENDLY_NAME_Attribute,
    MFVideoFormat_H264, MFVideoFormat_NV12, MFVideoInterlace_Progressive, MFSTARTUP_LITE,
    MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER,
    MFT_ENUM_FLAG_SYNCMFT, MFT_MESSAGE_COMMAND_DRAIN, MFT_MESSAGE_COMMAND_FLUSH,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
    MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFT_REGISTER_TYPE_INFO, MF_EVENT_FLAG_NO_WAIT,
    MF_E_NOTACCEPTING, MF_E_NO_EVENTS_AVAILABLE, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_E_TRANSFORM_STREAM_CHANGE, MF_E_TRANSFORM_TYPE_NOT_SET, MF_LOW_LATENCY, MF_MT_AVG_BITRATE,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
    MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE,
    MF_SA_D3D11_AWARE, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK, MF_VERSION,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::{VARIANT, VT_UI4};

use crate::chip::{Chip, ChipColours};
use crate::MediaError;

/// Pictures per second the encoder is told to expect.
const FRAME_RATE: u32 = 30;
/// One picture's time in Media Foundation units (100 ns).
const FRAME_TIME: i64 = 10_000_000 / FRAME_RATE as i64;
/// How long a graphics chip's encoder may take to ask for a picture.
const INPUT_WAIT: Duration = Duration::from_secs(1);
/// How long to wait for a picture's H.264 before returning (it comes later).
const OUTPUT_WAIT: Duration = Duration::from_millis(150);
/// A picture that does not depend on earlier ones at least this often (in
/// pictures: about every 5 seconds), so the viewer's picture heals by itself.
const KEY_FRAME_EVERY: u32 = 150;

/// [`crate::max_quantiser`] for the padded size the encoder works at.
fn max_quantiser_for(bitrate: u32, width: u32, height: u32, slow_line: bool) -> u32 {
    crate::max_quantiser(
        bitrate,
        u16::try_from(width).unwrap_or(u16::MAX),
        u16::try_from(height).unwrap_or(u16::MAX),
        slow_line,
    )
}

pub(crate) fn failed(what: &str, e: &windows::core::Error) -> MediaError {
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

/// Encoders that may be used for video: graphics chips only (the processor's
/// encoder would make the screen slower, not smoother). Each one once (Windows
/// can list the same one twice). Builds for tests may use the processor too,
/// because test machines have no graphics chip.
fn candidates() -> Vec<Candidate> {
    if !startup() {
        return Vec::new();
    }
    let mut list = find_encoders(
        MFT_ENUM_FLAG(MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_SORTANDFILTER.0),
        true,
    );
    if cfg!(feature = "test-without-graphics-chip") {
        list.extend(find_encoders(
            MFT_ENUM_FLAG(MFT_ENUM_FLAG_SYNCMFT.0 | MFT_ENUM_FLAG_SORTANDFILTER.0),
            false,
        ));
    }
    let mut seen = Vec::<String>::new();
    list.retain(|c| {
        if seen.contains(&c.name) {
            false
        } else {
            seen.push(c.name.clone());
            true
        }
    });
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
fn set_codec_value(api: &ICodecAPI, key: &GUID, value: u32) -> bool {
    let mut v = VARIANT::default();
    // SAFETY: writes the type tag and the matching union field of a
    // zero-initialised VARIANT; a VT_UI4 holds no references to release.
    unsafe {
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VT_UI4;
        inner.Anonymous.ulVal = value;
    }
    // SAFETY: `key` and `v` live for the call.
    unsafe { api.SetValue(key, &v) }.is_ok()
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

/// A Media Foundation sample around a picture on the graphics chip.
fn sample_on_chip(texture: &ID3D11Texture2D, time: i64) -> windows::core::Result<IMFSample> {
    // SAFETY: wraps the texture (a single picture, so number 0) without
    // copying it; the buffer keeps the texture alive.
    unsafe {
        let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, texture, 0, false)?;
        let len = buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?;
        buffer.SetCurrentLength(len)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(time)?;
        sample.SetSampleDuration(FRAME_TIME)?;
        Ok(sample)
    }
}

/// Media Foundation's way to share `device` with an encoder or decoder.
fn manager_for(device: &ID3D11Device) -> windows::core::Result<IMFDXGIDeviceManager> {
    let mut token = 0u32;
    let mut manager: Option<IMFDXGIDeviceManager> = None;
    // SAFETY: creates a device manager; `token` and `manager` receive it.
    unsafe { MFCreateDXGIDeviceManager(&mut token, &mut manager) }?;
    let manager = manager.ok_or_else(|| windows::core::Error::from(E_NOINTERFACE))?;
    let unknown: IUnknown = device.cast()?;
    // SAFETY: gives the manager our device with its token.
    unsafe { manager.ResetDevice(&unknown, token) }?;
    Ok(manager)
}

/// Runs `read` on the bytes of a sample (all its buffers in one piece) while
/// its buffer is locked, so a picture can be read straight from it without
/// copying it out first.
fn with_sample_bytes<T>(
    sample: &IMFSample,
    read: impl FnOnce(&[u8]) -> T,
) -> windows::core::Result<T> {
    // SAFETY: the buffer is locked only while `read` looks at its current
    // length; the slice does not outlive the lock.
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut data: *mut u8 = std::ptr::null_mut();
        let mut len = 0u32;
        buffer.Lock(&mut data, None, Some(&mut len as *mut u32))?;
        let out = if data.is_null() {
            read(&[])
        } else {
            read(std::slice::from_raw_parts(data, len as usize))
        };
        buffer.Unlock()?;
        Ok(out)
    }
}

/// A decoded picture's buffer read in place, the way the graphics chip
/// laid it out: `bytes` from the first row, `pitch` bytes per row.
struct Planes<'a> {
    bytes: &'a [u8],
    pitch: usize,
}

/// Runs `read` on a single-buffer sample's picture in its own layout
/// (rows `pitch` apart, spare rows included). Returns `None` when the
/// buffer can't be read that way (the caller then uses
/// [`with_sample_bytes`]). Reading in place skips the second full-picture
/// copy Windows makes when it hands out a graphics chip picture as one
/// plain block.
fn with_sample_planes<T>(
    sample: &IMFSample,
    read: impl FnOnce(Planes<'_>) -> T,
) -> windows::core::Result<Option<T>> {
    // SAFETY: plain queries on the sample.
    let buffer = unsafe {
        if sample.GetBufferCount()? != 1 {
            return Ok(None);
        }
        sample.GetBufferByIndex(0)?
    };
    let Ok(two_d) = buffer.cast::<IMF2DBuffer2>() else {
        return Ok(None);
    };
    let mut scan0: *mut u8 = std::ptr::null_mut();
    let mut pitch = 0i32;
    let mut start: *mut u8 = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: locks the buffer for reading; Windows fills in where its first
    // row is, the row pitch, and the whole buffer's start and length. The
    // slice below stays inside that buffer and is dropped before the unlock.
    unsafe {
        two_d.Lock2DSize(
            MF2DBuffer_LockFlags_Read,
            &mut scan0,
            &mut pitch,
            &mut start,
            &mut len,
        )?;
    }
    let out = if pitch > 0 && !scan0.is_null() && !start.is_null() && scan0 >= start {
        // Top-down rows: everything from the first row to the buffer's end.
        let skip = scan0 as usize - start as usize;
        let total = len as usize;
        if skip < total {
            // SAFETY: `scan0..start + len` lies inside the locked buffer.
            let bytes = unsafe { std::slice::from_raw_parts(scan0, total - skip) };
            Some(read(Planes {
                bytes,
                pitch: pitch as usize,
            }))
        } else {
            None
        }
    } else {
        // Bottom-up or odd buffers: leave them to the plain way.
        None
    };
    // SAFETY: matches the lock above.
    unsafe { two_d.Unlock2D() }?;
    Ok(out)
}

/// One Media Foundation transform (encoder or decoder) and how to read from it.
struct Transform {
    t: IMFTransform,
    provides_samples: bool,
    output_size: u32,
}

enum Pulled {
    /// A finished output sample.
    Data(IMFSample),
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

    fn start_streaming(&self, flush: bool) {
        // SAFETY: standard start messages; failures only mean the transform
        // does not need them.
        unsafe {
            if flush {
                let _ = self.t.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            }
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
                Some(s) => Ok(Pulled::Data(s)),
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
    /// Bits per second asked of the encoder (a fallback encoder gets it too).
    bitrate: u32,
}

// SAFETY: the encoder's COM objects are created in the multithreaded
// apartment (see `startup`) and used by one thread at a time (`&mut self`).
unsafe impl Send for Encoder {}

/// A picture for the encoder, in its own colours (NV12).
#[derive(Clone, Copy)]
pub(crate) enum Picture<'a> {
    Bytes(&'a [u8]),
    OnChip(&'a Arc<ChipColours>),
}

/// The graphics chip an encoder takes its pictures from.
struct Shared {
    _manager: IMFDXGIDeviceManager,
    /// Pictures the encoder may still be reading.
    held: VecDeque<Arc<ChipColours>>,
}

/// Pictures the encoder may look at after their H.264 came out.
const HELD_AFTER: usize = 2;

struct OpenEncoder {
    tf: Transform,
    /// Set when pictures reach the encoder without leaving the graphics chip.
    shared: Option<Shared>,
    /// The H.264 type we asked for, put back if the encoder changes its format.
    out_type: IMFMediaType,
    codec: Option<ICodecAPI>,
    /// Set for a graphics chip's (asynchronous) encoder.
    events: Option<IMFMediaEventGenerator>,
    /// Pictures the asynchronous encoder asked for and has not had yet.
    wanted: u32,
    /// Pictures given to it whose H.264 has not come out.
    inside: u32,
    /// The roughness limit the encoder took (51: none, its own choice).
    max_qp: u32,
    /// The encoder took the steady-quality mode (else the low-delay one).
    steady: bool,
    name: String,
    hardware: bool,
    started: Instant,
    last_time: i64,
}

impl Encoder {
    /// Opens `preferred` (an encoder's name) if it is there and works,
    /// otherwise the first graphics chip encoder that does.
    pub(crate) fn open(
        width: u16,
        height: u16,
        preferred: Option<&str>,
        bitrate: u32,
    ) -> Result<Self, MediaError> {
        let (width, height) = (u32::from(width), u32::from(height));
        let mut list = candidates();
        if list.is_empty() {
            return Err(MediaError::Unavailable);
        }
        if let Some(name) = preferred {
            match list.iter().position(|c| c.name == name) {
                Some(i) => {
                    let chosen = list.remove(i);
                    list.insert(0, chosen);
                }
                None => tracing::info!(
                    encoder = name,
                    "video: the chosen encoder is not on this computer; using another"
                ),
            }
        }
        list.reverse(); // `pop` takes the best first
        let mut last = MediaError::Unavailable;
        while let Some(c) = list.pop() {
            match OpenEncoder::open(&c, width, height, bitrate, None) {
                Ok(current) => {
                    tracing::info!(encoder = %current.name, hardware = current.hardware, width, height, kbps = bitrate / 1000, max_qp = current.max_qp, steady_quality = current.steady, "video encoder ready");
                    return Ok(Self {
                        current,
                        spare: list,
                        width,
                        height,
                        bitrate,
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

    /// Opens the encoder `name` so that it takes pictures straight from
    /// `chip`. Fails when that encoder can't.
    pub(crate) fn open_on_chip(
        width: u16,
        height: u16,
        name: &str,
        bitrate: u32,
        chip: &Chip,
    ) -> Result<Self, MediaError> {
        let (width, height) = (u32::from(width), u32::from(height));
        let c = candidates()
            .into_iter()
            .find(|c| c.name == name)
            .ok_or(MediaError::Unavailable)?;
        let current = OpenEncoder::open(&c, width, height, bitrate, Some(chip))?;
        Ok(Self {
            current,
            spare: Vec::new(),
            width,
            height,
            bitrate,
        })
    }

    pub(crate) fn name(&self) -> &str {
        &self.current.name
    }

    pub(crate) fn hardware(&self) -> bool {
        self.current.hardware
    }

    /// Changes the bits per second while encoding. False when the encoder
    /// does not take a new rate (it keeps the old one).
    pub(crate) fn set_bitrate(&mut self, bitrate: u32, slow_line: bool) -> bool {
        self.bitrate = bitrate;
        let Some(api) = self.current.codec.as_ref() else {
            return false;
        };
        let taken = set_codec_value(api, &CODECAPI_AVEncCommonMeanBitRate, bitrate);
        let qp = max_quantiser_for(bitrate, self.width, self.height, slow_line);
        if qp != self.current.max_qp && set_codec_value(api, &CODECAPI_AVEncVideoMaxQP, qp) {
            self.current.max_qp = qp;
        }
        taken
    }

    /// H.264 for the pictures the encoder finished during this call (which
    /// may be earlier ones: a graphics chip gives each out a little later),
    /// and how many pictures that is.
    pub(crate) fn encode(
        &mut self,
        picture: Picture<'_>,
        key_frame: bool,
    ) -> Result<(Vec<u8>, u32), MediaError> {
        match self
            .current
            .encode(picture, key_frame, self.width, self.height)
        {
            Ok(out) => Ok(out),
            Err(e) => {
                tracing::info!(encoder = %self.current.name, error = %e, "video encoder failed; trying the next one");
                while let Some(c) = self.spare.pop() {
                    let Ok(next) =
                        OpenEncoder::open(&c, self.width, self.height, self.bitrate, None)
                    else {
                        continue;
                    };
                    self.current = next;
                    tracing::info!(encoder = %self.current.name, hardware = self.current.hardware, "video encoder ready");
                    // A new encoder starts with a picture of its own.
                    return self.current.encode(picture, true, self.width, self.height);
                }
                Err(e)
            }
        }
    }
}

impl OpenEncoder {
    fn open(
        c: &Candidate,
        width: u32,
        height: u32,
        bitrate: u32,
        chip: Option<&Chip>,
    ) -> Result<Self, MediaError> {
        // SAFETY: creates the encoder the activation object describes.
        let t: IMFTransform =
            unsafe { c.activate.ActivateObject() }.map_err(|e| failed("start", &e))?;
        let mut is_async = false;
        let mut takes_chip = false;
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
                takes_chip = attrs.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) != 0;
            }
        }
        let shared = match chip {
            // Tests only: a processor encoder is given the bytes instead.
            Some(_) if cfg!(feature = "test-without-graphics-chip") && !c.hardware => None,
            Some(_) if !takes_chip => {
                return Err(MediaError::Failed("takes pictures from memory only".into()));
            }
            Some(chip) => {
                let manager =
                    manager_for(chip.device()).map_err(|e| failed("device manager", &e))?;
                // SAFETY: the encoder keeps its own reference to the manager,
                // which is passed as the pointer this message asks for. An
                // encoder of another graphics chip refuses it.
                unsafe { t.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize) }
                    .map_err(|e| failed("share the graphics chip", &e))?;
                Some(Shared {
                    _manager: manager,
                    held: VecDeque::new(),
                })
            }
            None => None,
        };
        let codec = t.cast::<ICodecAPI>().ok();
        // The encoder's own choice until it takes ours.
        let mut max_qp = crate::NO_QUANTISER_LIMIT;
        let mut steady = false;
        if let Some(api) = &codec {
            let _ = set_codec_value(api, &CODECAPI_AVLowLatencyMode, 1);
            // Steady quality: the low-delay mode lets the encoder make any
            // picture rougher to hit the rate exactly, even with room to
            // spare on the line. Responsiveness is kept by the host itself
            // (the rate it sets, and waiting for the viewer). Encoders that
            // don't offer it keep the low-delay mode.
            steady = set_codec_value(
                api,
                &CODECAPI_AVEncCommonRateControlMode,
                eAVEncCommonRateControlMode_UnconstrainedVBR.0 as u32,
            );
            if !steady {
                let _ = set_codec_value(
                    api,
                    &CODECAPI_AVEncCommonRateControlMode,
                    eAVEncCommonRateControlMode_LowDelayVBR.0 as u32,
                );
            }
            let _ = set_codec_value(api, &CODECAPI_AVEncCommonMeanBitRate, bitrate);
            let qp = max_quantiser_for(bitrate, width, height, false);
            if set_codec_value(api, &CODECAPI_AVEncVideoMaxQP, qp) {
                max_qp = qp;
            }
            let _ = set_codec_value(api, &CODECAPI_AVEncMPVDefaultBPictureCount, 0);
            let _ = set_codec_value(api, &CODECAPI_AVEncMPVGOPSize, KEY_FRAME_EVERY);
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
        tf.start_streaming(false);
        Ok(Self {
            tf,
            shared,
            out_type: out,
            codec,
            events,
            wanted: 0,
            inside: 0,
            max_qp,
            steady,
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

    /// One read from the encoder. True when H.264 came out. After a format
    /// change nothing came out yet: a processor encoder is simply read again,
    /// a graphics chip encoder only after its next "output ready" event
    /// (reading it before that is refused, with E_UNEXPECTED).
    fn read_once(&mut self, out: &mut Vec<u8>, min_size: u32) -> windows::core::Result<Pulled> {
        let ours = self.out_type.clone();
        let mut restore = |t: &IMFTransform| encoder_format_changed(t, &ours);
        let pulled = self.tf.pull(min_size, &mut restore)?;
        if let Pulled::Data(sample) = &pulled {
            with_sample_bytes(sample, |bytes| out.extend_from_slice(bytes))?;
        }
        Ok(pulled)
    }

    /// Reads a processor encoder until it wants more input.
    fn pull_into(&mut self, out: &mut Vec<u8>, min_size: u32) -> windows::core::Result<bool> {
        loop {
            match self.read_once(out, min_size)? {
                Pulled::Data(_) => return Ok(true),
                Pulled::Changed => {}
                Pulled::NeedInput => return Ok(false),
            }
        }
    }

    /// Exactly one read for one "output ready" event of a graphics chip encoder.
    fn pull_event(&mut self, out: &mut Vec<u8>, min_size: u32) -> Result<bool, MediaError> {
        match self.read_once(out, min_size) {
            Ok(Pulled::Data(_)) => Ok(true),
            Ok(Pulled::Changed) => {
                tracing::info!(encoder = %self.name, "video encoder changed its format");
                Ok(false)
            }
            Ok(Pulled::NeedInput) => Ok(false),
            Err(e) => Err(failed("read", &e)),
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
        picture: Picture<'_>,
        key_frame: bool,
        width: u32,
        height: u32,
    ) -> Result<(Vec<u8>, u32), MediaError> {
        let min_size = width * height * 3 / 2;
        if key_frame {
            if let Some(api) = &self.codec {
                set_codec_value(api, &CODECAPI_AVEncVideoForceKeyFrame, 1);
            }
        }
        let time = self.next_time();
        let sample = match (picture, self.shared.as_mut()) {
            (Picture::OnChip(p), Some(shared)) => {
                let sample = sample_on_chip(p.texture()?, time);
                shared.held.push_back(Arc::clone(p));
                sample
            }
            (Picture::Bytes(nv12), None) => sample_from(nv12, time),
            // Tests only (see `open`).
            (Picture::OnChip(p), None) => sample_from(&p.read()?, time),
            (Picture::Bytes(_), Some(_)) => {
                return Err(MediaError::Failed("picture is not on the chip".into()));
            }
        }
        .map_err(|e| failed("picture", &e))?;
        let mut out = Vec::new();
        let mut pictures = 0u32;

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
                        {
                            pictures += 1;
                        }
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
            {
                pictures += 1;
            }
            return Ok((out, pictures));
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
                    if self.pull_event(&mut out, min_size)? {
                        pictures += 1;
                    }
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
                    if self.pull_event(&mut out, min_size)? {
                        got = true;
                        pictures += 1;
                    }
                }
                Some(t) if t == need => self.wanted += 1,
                Some(_) => {}
                None if got || Instant::now() > until => break,
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        if let Some(shared) = self.shared.as_mut() {
            self.inside = (self.inside + 1).saturating_sub(pictures);
            // The memory of older ones may be used again.
            let keep = self.inside as usize + HELD_AFTER;
            while shared.held.len() > keep {
                shared.held.pop_front();
            }
        }
        Ok((out, pictures))
    }
}

/// For an encoder whose output format changed: take what it now offers
/// (usually the same H.264 with its stream settings added); if it refuses
/// that, set the type we asked for at the start again.
fn encoder_format_changed(t: &IMFTransform, ours: &IMFMediaType) -> windows::core::Result<()> {
    // SAFETY: reads the encoder's offered type and sets it, or ours, back.
    unsafe {
        match t
            .GetOutputAvailableType(0, 0)
            .and_then(|offered| t.SetOutputType(0, &offered, 0))
        {
            Ok(()) => Ok(()),
            Err(_) => t.SetOutputType(0, ours, 0),
        }
    }
}

// ------------------------------------------------------------ decoder

/// Windows' H.264 decoder, started on first use.
#[derive(Default)]
pub(crate) struct Decoder {
    inner: Option<OpenDecoder>,
    failed: bool,
    stats: DecodeStats,
}

/// Whether the decoder held a picture back, and how it came out.
#[derive(Clone, Copy)]
enum HeldBack {
    No,
    /// It came out by looking again after this long.
    CameLater(Duration),
    /// It had to be asked for; this long in all.
    Asked(Duration),
}

/// How long the viewer looks again for a held-back picture before asking
/// the decoder for it.
const LOOK_AGAIN_FOR: Duration = Duration::from_millis(4);

/// Counts for the viewer's video timing summary (one line every 5 seconds).
#[derive(Default)]
struct DecodeStats {
    cpu: crate::cpu::CpuMeter,
    since: Option<Instant>,
    pictures: u32,
    total: Duration,
    max: Duration,
    /// Pictures the decoder held back and was asked to hand over.
    held: u32,
    /// Of those, how many came out by looking again (without asking).
    came_later: u32,
    /// Time spent waiting for held-back pictures.
    held_wait: Duration,
    /// Sum of where the time went.
    parts: Parts,
    /// Pictures read in the graphics chip's own row layout.
    in_place: u32,
}

impl DecodeStats {
    fn note(&mut self, took: Duration, wait: HeldBack, parts: Parts) {
        if self.since.is_none() {
            self.cpu.take();
            ironrdp_egfx::decode::take_conversion_time();
        }
        let since = *self.since.get_or_insert_with(Instant::now);
        self.pictures += 1;
        self.parts.input += parts.input;
        self.parts.out += parts.out;
        self.parts.fetch += parts.fetch;
        self.parts.convert += parts.convert;
        self.in_place += u32::from(parts.in_place);
        self.total += took;
        self.max = self.max.max(took);
        match wait {
            HeldBack::No => {}
            HeldBack::CameLater(t) => {
                self.held += 1;
                self.came_later += 1;
                self.held_wait += t;
            }
            HeldBack::Asked(t) => {
                self.held += 1;
                self.held_wait += t;
            }
        }
        if since.elapsed() >= Duration::from_secs(5) {
            let secs = since.elapsed().as_secs_f64();
            let processor = self.cpu.take();
            tracing::info!(
                "video viewer: {:.1} pictures/s unpacked, unpack avg {} ms (max {} ms; giving avg {} ms, taking out avg {} ms, fetching from the graphics chip avg {} ms, rearranging avg {} ms), held back {} of {} ({} came by looking again), waiting for them avg {} ms, read in place {} of {}, turning into screen colours avg {} ms, processor: {}",
                f64::from(self.pictures) / secs,
                self.total.as_millis() / u128::from(self.pictures.max(1)),
                self.max.as_millis(),
                self.parts.input.as_millis() / u128::from(self.pictures.max(1)),
                self.parts.out.as_millis() / u128::from(self.pictures.max(1)),
                self.parts.fetch.as_millis() / u128::from(self.pictures.max(1)),
                self.parts.convert.as_millis() / u128::from(self.pictures.max(1)),
                self.held,
                self.pictures,
                self.came_later,
                self.held_wait.as_millis() / u128::from(self.held.max(1)),
                self.in_place,
                self.pictures,
                ironrdp_egfx::decode::take_conversion_time().as_millis()
                    / u128::from(self.pictures.max(1)),
                processor,
            );
            *self = Self {
                since: Some(Instant::now()),
                cpu: std::mem::take(&mut self.cpu),
                ..Self::default()
            };
        }
    }
}

// SAFETY: as for `Encoder`: created in the multithreaded apartment on the
// thread that first decodes, used by one thread at a time (`&mut self`).
unsafe impl Send for Decoder {}

struct OpenDecoder {
    tf: Transform,
    /// The graphics chip the decoder works on (kept alive as long as it).
    _gpu: Option<Gpu>,
    width: u32,
    height: u32,
    stride: u32,
    last_time: i64,
    /// Where the time of the last picture went.
    parts: Parts,
}

/// Where the time of one viewer picture went.
#[derive(Clone, Copy, Default)]
struct Parts {
    /// Handing the picture to the decoder.
    input: Duration,
    /// Taking the finished picture out of the decoder (from the graphics
    /// chip's memory into the processor's).
    out: Duration,
    /// Getting it readable for the processor: Windows copies it out of the
    /// graphics chip's memory (waiting for the graphics chip to finish it).
    fetch: Duration,
    /// Rearranging it for drawing.
    convert: Duration,
    /// Read in the graphics chip's own row layout (one copy less).
    in_place: bool,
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
    /// Windows' H.264 decoder, working on `gpu` (the graphics chip's video
    /// engine) or, with `None`, on the processor (test builds only).
    fn open(gpu: Option<Gpu>) -> windows::core::Result<Self> {
        // SAFETY: creates Windows' own H.264 decoder in this process.
        let t: IMFTransform =
            unsafe { CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER) }?;
        // SAFETY: attribute and codec setting writes on the new decoder.
        let attrs = unsafe { t.GetAttributes() }.ok();
        if let Some(attrs) = &attrs {
            // SAFETY: as above.
            let _ = unsafe { attrs.SetUINT32(&MF_LOW_LATENCY, 1) };
        }
        if let Some(gpu) = &gpu {
            // SAFETY: attribute read on the decoder.
            let aware = attrs
                .as_ref()
                .is_some_and(|a| unsafe { a.GetUINT32(&MF_SA_D3D11_AWARE) }.unwrap_or(0) != 0);
            if !aware {
                return Err(windows::core::Error::from(E_NOINTERFACE));
            }
            // SAFETY: hands the decoder our graphics chip's device manager
            // (a COM pointer as the message parameter); the decoder keeps its
            // own reference, and we keep ours in `_gpu` as well.
            unsafe {
                t.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, gpu.manager.as_raw() as usize)
            }?;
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
        tf.start_streaming(true);
        Ok(Self {
            tf,
            _gpu: gpu,
            width,
            height,
            stride,
            last_time: 0,
            parts: Parts::default(),
        })
    }

    fn decode(&mut self, data: &[u8]) -> windows::core::Result<(Option<Yuv420Frame>, HeldBack)> {
        self.parts = Parts::default();
        self.last_time += FRAME_TIME;
        let sample = sample_from(data, self.last_time)?;
        let mut picture = None;
        let mut sent = false;
        for _ in 0..3 {
            let started = Instant::now();
            let given = self.tf.input(&sample);
            self.parts.input += started.elapsed();
            match given {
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
        let mut held = HeldBack::No;
        if picture.is_none() && sent {
            let waiting = Instant::now();
            // The graphics chip may just be finishing it: look again for a
            // moment before asking for it (asking makes the decoder hand over
            // everything it holds, which is slow).
            while picture.is_none() && waiting.elapsed() < LOOK_AGAIN_FOR {
                std::thread::sleep(Duration::from_millis(1));
                picture = self.read_pictures()?;
            }
            if picture.is_some() {
                held = HeldBack::CameLater(waiting.elapsed());
            } else {
                // The decoder holds the picture back for later ones: ask for it now.
                // SAFETY: a standard message; the decoder then gives out what it
                // holds and keeps decoding the stream that follows.
                unsafe { self.tf.t.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0) }?;
                picture = self.read_pictures()?;
                held = HeldBack::Asked(waiting.elapsed());
            }
        }
        Ok((picture, held))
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
            let started = Instant::now();
            let pulled = self.tf.pull(min, &mut on_change)?;
            self.parts.out += started.elapsed();
            match pulled {
                Pulled::Data(sample) => {
                    // Read straight from the decoder's buffer (no copy first).
                    // Getting the buffer readable (Windows copies it out of the
                    // graphics chip's memory and waits for it) is timed apart
                    // from rearranging it. In its own row layout if Windows
                    // allows (one copy), else as one plain block (two copies).
                    let started = Instant::now();
                    let mut rearranging = Duration::ZERO;
                    let in_place = with_sample_planes(&sample, |planes| {
                        let t = Instant::now();
                        let f = self.planes_to_frame(&planes);
                        rearranging = t.elapsed();
                        f
                    })?;
                    let frame = match in_place {
                        Some(Some(f)) => {
                            self.parts.in_place = true;
                            Some(f)
                        }
                        _ => with_sample_bytes(&sample, |bytes| {
                            let t = Instant::now();
                            let f = self.to_frame(bytes);
                            rearranging = t.elapsed();
                            f
                        })?,
                    };
                    if let Some(f) = frame {
                        picture = Some(f);
                    }
                    self.parts.convert += rearranging;
                    self.parts.fetch += started.elapsed().saturating_sub(rearranging);
                }
                Pulled::Changed => {}
                Pulled::NeedInput => return Ok(picture),
            }
        }
    }

    /// A decoded picture read in its own row layout, as separate planes.
    /// The colour rows follow the brightness rows, which may include spare
    /// rows (a 1080-row picture is often stored as 1088): the buffer's
    /// length tells how many.
    fn planes_to_frame(&self, planes: &Planes<'_>) -> Option<Yuv420Frame> {
        let (w, h) = (
            u16::try_from(self.width).ok()?,
            u16::try_from(self.height).ok()?,
        );
        let pitch = planes.pitch;
        let rows = planes.bytes.len() / pitch.max(1);
        // NV12 holds 1.5 rows of bytes per brightness row.
        let stored = rows * 2 / 3;
        // A few spare rows at most (graphics chips round up to 16 or 64);
        // anything else is an unknown layout: leave it to the plain way.
        if stored < usize::from(h) || stored > usize::from(h) + 64 || !rows.is_multiple_of(3) {
            return None;
        }
        let luma_rows = stored;
        let frame =
            crate::yuv::nv12_to_yuv420_at(planes.bytes, w, h, pitch, pitch.checked_mul(luma_rows)?);
        if frame.is_none() {
            tracing::debug!(
                w,
                h,
                pitch,
                bytes = planes.bytes.len(),
                "video decoder picture has an unexpected layout"
            );
        }
        frame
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
            match open_decoder() {
                Ok((d, on)) => {
                    tracing::info!(
                        graphics_chip = %on,
                        own_buffers = d.tf.provides_samples,
                        "video decoder ready"
                    );
                    self.inner = Some(d);
                }
                Err(e) => {
                    tracing::info!(error = %e, "video decoder could not start");
                    self.failed = true;
                }
            }
        }
        self.inner.as_mut()
    }
}

/// Opens the decoder on the graphics chip; returns it and what it runs on.
/// Test builds fall back to the processor (test machines have no graphics chip).
fn open_decoder() -> Result<(OpenDecoder, String), MediaError> {
    if !startup() {
        return Err(MediaError::Unavailable);
    }
    let gpu_error = match Gpu::open() {
        Some(gpu) => {
            let name = gpu.name.clone();
            match OpenDecoder::open(Some(gpu)) {
                Ok(d) => return Ok((d, name)),
                Err(e) => failed("decoder on the graphics chip", &e),
            }
        }
        None => MediaError::Failed("no graphics chip that decodes H.264".into()),
    };
    if cfg!(feature = "test-without-graphics-chip") {
        return OpenDecoder::open(None)
            .map(|d| (d, "processor (test build)".to_owned()))
            .map_err(|e| failed("decoder", &e));
    }
    Err(gpu_error)
}

/// What this computer decodes video with (the graphics chip's name), or
/// `None` when it can't. Checked once (it opens a decoder to be sure).
pub(crate) fn decoder_name() -> Option<String> {
    static NAME: OnceLock<Option<String>> = OnceLock::new();
    NAME.get_or_init(|| match open_decoder() {
        Ok((_, name)) => Some(name),
        Err(e) => {
            tracing::info!(error = %e, "video: this computer cannot decode video with its graphics chip");
            None
        }
    })
    .clone()
}

// ------------------------------------------------------------ graphics chip

/// A Direct3D 11 device on a graphics chip that can decode H.264, shared
/// with Media Foundation through its device manager.
struct Gpu {
    manager: IMFDXGIDeviceManager,
    _device: ID3D11Device,
    name: String,
}

impl Gpu {
    /// The first real graphics chip (not Windows' software renderer) whose
    /// video engine decodes H.264.
    fn open() -> Option<Self> {
        // SAFETY: plain DXGI factory creation.
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
        for index in 0..16 {
            // SAFETY: asks for adapter `index`; an error ends the list.
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
                break;
            };
            // SAFETY: reads the adapter's description into a plain struct.
            let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
                continue;
            };
            let name = String::from_utf16_lossy(&desc.Description)
                .trim_end_matches('\0')
                .trim()
                .to_owned();
            // Windows' software renderer (vendor 0x1414) is the processor.
            if desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 || desc.VendorId == 0x1414 {
                continue;
            }
            match Self::on(&adapter, &name) {
                Ok(Some(gpu)) => return Some(gpu),
                Ok(None) => {
                    tracing::info!(adapter = %name, "video: this graphics chip does not decode H.264")
                }
                Err(e) => {
                    tracing::info!(adapter = %name, error = %failed("graphics chip", &e), "video: graphics chip not usable")
                }
            }
        }
        None
    }

    fn on(adapter: &impl Interface, name: &str) -> windows::core::Result<Option<Self>> {
        let adapter: IDXGIAdapter = adapter.cast()?;
        let mut device: Option<ID3D11Device> = None;
        // SAFETY: creates a device on this adapter; `device` receives it.
        unsafe {
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
        }?;
        let Some(device) = device else {
            return Ok(None);
        };
        // The video engine must offer H.264 decoding.
        let video: ID3D11VideoDevice = device.cast()?;
        // SAFETY: plain queries of the device's decoder list.
        let count = unsafe { video.GetVideoDecoderProfileCount() };
        let h264 = (0..count).any(|i| {
            // SAFETY: `i` is below the count the device gave.
            unsafe { video.GetVideoDecoderProfile(i) }
                .is_ok_and(|g| g == D3D11_DECODER_PROFILE_H264_VLD_NOFGT)
        });
        if !h264 {
            return Ok(None);
        }
        // Media Foundation uses the device from its own threads.
        if let Ok(mt) = device.cast::<ID3D11Multithread>() {
            // SAFETY: turns on the device's own locking.
            let _ = unsafe { mt.SetMultithreadProtected(true) };
        }
        Ok(Some(Self {
            manager: manager_for(&device)?,
            _device: device,
            name: name.to_owned(),
        }))
    }
}

impl H264Decoder for Decoder {
    fn decode(&mut self, data: &[u8]) -> DecoderResult<DecodedFrame> {
        Ok(self.decode_yuv420(data)?.to_rgba())
    }

    fn decode_yuv420(&mut self, data: &[u8]) -> DecoderResult<Yuv420Frame> {
        let started = Instant::now();
        let Some(d) = self.ready() else {
            return Err(DecoderError::msg("no video decoder"));
        };
        let result = d.decode(data);
        let held = result.as_ref().map_or(HeldBack::No, |(_, h)| *h);
        let parts = d.parts;
        self.stats.note(started.elapsed(), held, parts);
        match result.map(|(p, _)| p) {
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
