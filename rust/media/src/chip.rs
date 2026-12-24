//! Screen pictures that stay on the graphics chip (Share screen host, "Video"
//! level): the chip draws the mouse pointer in, finds what changed, and makes
//! the encoder's colours, and its video engine takes the result directly.
//! Only the squares that are needed as exact pixels are read into memory.
//! Before, every picture was copied to memory and back.
//!
//! Reviewed exception to the "no unsafe code" rule (CONTRIBUTING.md), like
//! `mf.rs`: Direct3D 11 is a COM API and every call into it is `unsafe` in the
//! `windows` crate. Each block has a SAFETY comment. [`Chip::new`] checks the
//! results against the processor's before the chip is used.
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{Interface, PCSTR};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    ID3DBlob, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11ComputeShader, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
    ID3D11PixelShader, ID3D11RenderTargetView, ID3D11Resource, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11UnorderedAccessView, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS, D3D11_BOX,
    D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_READ, D3D11_FORMAT_SUPPORT_RENDER_TARGET,
    D3D11_FORMAT_SUPPORT_TEXTURE2D, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_FLAG_DO_NOT_WAIT,
    D3D11_MAP_READ, D3D11_RENDER_TARGET_VIEW_DESC, D3D11_RESOURCE_MISC_BUFFER_STRUCTURED,
    D3D11_RTV_DIMENSION_TEXTURE2D, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
    D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_R8G8_UNORM,
    DXGI_FORMAT_R8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;

use crate::mf::failed;
use crate::{yuv, MediaError};

/// Side of the squares [`ChipPicture::changed_since`] reports.
pub const SQUARE: usize = 64;

/// How long the chip may take before it counts as broken.
const CHIP_WAIT: Duration = Duration::from_secs(2);
/// Pictures (and pictures in the encoder's colours) kept for reuse.
const MAX_SPARE: usize = 4;

type Made<T> = Result<T, MediaError>;

fn missing(what: &str) -> MediaError {
    MediaError::Failed(format!("{what}: nothing made"))
}

/// The numbers the programs in `chip.hlsl` get.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Numbers {
    at: [i32; 2],
    size: [i32; 2],
    columns: u32,
    unused: [u32; 3],
}

/// A picture's memory on the chip.
struct Slot {
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    target: ID3D11RenderTargetView,
    /// Where the marks of [`Chip::compare`] end up for this picture.
    flags: ID3D11Buffer,
    size: (u16, u16),
}

/// Memory for a picture in the encoder's colours.
struct ColourSlot {
    texture: ID3D11Texture2D,
    luma: ID3D11RenderTargetView,
    chroma: ID3D11RenderTargetView,
    /// The padded size.
    size: (u16, u16),
}

/// The screen's graphics chip, ready to work on pictures.
pub struct Chip {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    lock: ID3D11Multithread,
    everything: ID3D11VertexShader,
    pointer: ID3D11PixelShader,
    luma: ID3D11PixelShader,
    chroma: ID3D11PixelShader,
    compare: ID3D11ComputeShader,
    numbers: ID3D11Buffer,
    /// The marks while a comparison runs, and how many fit.
    marks: Mutex<Option<(ID3D11Buffer, ID3D11UnorderedAccessView, u32)>>,
    /// For reading pixels, and its size.
    reading: Mutex<Option<(ID3D11Texture2D, (u16, u16))>>,
    spare: Mutex<Vec<Slot>>,
    spare_colours: Mutex<Vec<ColourSlot>>,
}

// SAFETY: the device and everything made from it may be used from any thread;
// the context is used by one thread at a time (`Chip::alone` holds the
// device's own lock, turned on in `new`, around each group of calls).
unsafe impl Send for Chip {}
unsafe impl Sync for Chip {}

/// Holds the device's own lock: no other thread's calls (ours or the
/// encoder's) come between a group of calls.
struct Alone<'a>(&'a ID3D11Multithread);

impl Drop for Alone<'_> {
    fn drop(&mut self) {
        // SAFETY: entered in `Chip::alone`, left exactly once here.
        unsafe { self.0.Leave() };
    }
}

fn program(entry: &'static str, target: &'static str) -> Made<Vec<u8>> {
    const SOURCE: &str = include_str!("chip.hlsl");
    let (entry_z, target_z) = (format!("{entry}\0"), format!("{target}\0"));
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    let bytes = |b: &ID3DBlob| {
        // SAFETY: the blob owns that many bytes and outlives the copy.
        unsafe {
            std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize())
                .to_vec()
        }
    };
    // SAFETY: the source is given with its length, the names end in a zero and
    // live for the call; `code` and `errors` receive what was made.
    let made = unsafe {
        D3DCompile(
            SOURCE.as_ptr().cast::<c_void>(),
            SOURCE.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry_z.as_ptr()),
            PCSTR(target_z.as_ptr()),
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    match (made, code) {
        (Ok(()), Some(code)) => Ok(bytes(&code)),
        (made, _) => {
            let why = errors.map_or_else(
                || made.err().map_or_else(String::new, |e| e.to_string()),
                |e| String::from_utf8_lossy(&bytes(&e)).trim().to_owned(),
            );
            Err(MediaError::Failed(format!("chip program {entry}: {why}")))
        }
    }
}

struct Programs {
    everything: Vec<u8>,
    pointer: Vec<u8>,
    luma: Vec<u8>,
    chroma: Vec<u8>,
    compare: Vec<u8>,
}

/// Built once per run (Windows builds them for the chip each time a device
/// is opened).
fn programs() -> Made<&'static Programs> {
    static BUILT: OnceLock<Result<Programs, String>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let build = || -> Made<Programs> {
                Ok(Programs {
                    everything: program("everything", "vs_5_0")?,
                    pointer: program("pointer", "ps_5_0")?,
                    luma: program("luma", "ps_5_0")?,
                    chroma: program("chroma", "ps_5_0")?,
                    compare: program("compare", "cs_5_0")?,
                })
            };
            build().map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| MediaError::Failed(e.clone()))
}

fn squares(size: (u16, u16)) -> (u32, u32) {
    let n = |v: u16| u32::try_from(usize::from(v).div_ceil(SQUARE)).unwrap_or(1);
    (n(size.0), n(size.1))
}

fn texture_desc(size: (u16, u16), format: DXGI_FORMAT, bind: i32) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: size.0.into(),
        Height: size.1.into(),
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    }
}

impl Chip {
    /// Gets the chip behind `device` (and its `context`) ready. An error when
    /// it can't do the work, or does it differently from the processor.
    pub fn new(device: &ID3D11Device, context: &ID3D11DeviceContext) -> Made<Arc<Self>> {
        // SAFETY: plain queries of the device.
        let level = unsafe { device.GetFeatureLevel() };
        if level.0 < D3D_FEATURE_LEVEL_11_0.0 {
            return Err(MediaError::Failed("chip: too old".into()));
        }
        // SAFETY: as above.
        let nv12 = unsafe { device.CheckFormatSupport(DXGI_FORMAT_NV12) }
            .map_err(|e| failed("chip: video colours", &e))?;
        let wanted =
            (D3D11_FORMAT_SUPPORT_TEXTURE2D.0 | D3D11_FORMAT_SUPPORT_RENDER_TARGET.0) as u32;
        if nv12 & wanted != wanted {
            return Err(MediaError::Failed("chip: no video colours".into()));
        }
        let lock: ID3D11Multithread = device.cast().map_err(|e| failed("chip lock", &e))?;
        // SAFETY: turns on the device's own locking (the encoder uses the
        // device from its own threads).
        let _ = unsafe { lock.SetMultithreadProtected(true) };

        let programs = programs()?;
        let (mut everything, mut pointer, mut luma, mut chroma, mut compare) =
            (None, None, None, None, None);
        let mut numbers = None;
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<Numbers>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        // SAFETY: the byte code comes from Windows' own compiler; each local
        // receives what was made.
        unsafe {
            device
                .CreateVertexShader(&programs.everything, None, Some(&mut everything))
                .and_then(|()| {
                    device.CreatePixelShader(&programs.pointer, None, Some(&mut pointer))
                })
                .and_then(|()| device.CreatePixelShader(&programs.luma, None, Some(&mut luma)))
                .and_then(|()| device.CreatePixelShader(&programs.chroma, None, Some(&mut chroma)))
                .and_then(|()| {
                    device.CreateComputeShader(&programs.compare, None, Some(&mut compare))
                })
                .and_then(|()| device.CreateBuffer(&desc, None, Some(&mut numbers)))
                .map_err(|e| failed("chip programs", &e))?;
        }
        let chip = Arc::new(Self {
            device: device.clone(),
            context: context.clone(),
            lock,
            everything: everything.ok_or_else(|| missing("chip programs"))?,
            pointer: pointer.ok_or_else(|| missing("chip programs"))?,
            luma: luma.ok_or_else(|| missing("chip programs"))?,
            chroma: chroma.ok_or_else(|| missing("chip programs"))?,
            compare: compare.ok_or_else(|| missing("chip programs"))?,
            numbers: numbers.ok_or_else(|| missing("chip programs"))?,
            marks: Mutex::new(None),
            reading: Mutex::new(None),
            spare: Mutex::new(Vec::new()),
            spare_colours: Mutex::new(Vec::new()),
        });
        chip.check()?;
        // Memory for the small test pictures is no use any more.
        if let Ok(mut s) = chip.spare.lock() {
            s.clear();
        }
        if let Ok(mut s) = chip.spare_colours.lock() {
            s.clear();
        }
        Ok(chip)
    }

    /// Windows' own software renderer in place of a graphics chip, for tests.
    #[cfg(any(test, feature = "test-without-graphics-chip"))]
    pub fn software() -> Made<Arc<Self>> {
        use windows::Win32::Foundation::HMODULE;
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
        use windows::Win32::Graphics::Direct3D11::{
            D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
        };
        use windows::Win32::Graphics::Dxgi::IDXGIAdapter;
        let (mut device, mut context) = (None, None);
        // SAFETY: creates a device; the locals receive it and its context.
        unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map_err(|e| failed("software chip", &e))?;
        match (device, context) {
            (Some(d), Some(c)) => Self::new(&d, &c),
            _ => Err(missing("software chip")),
        }
    }

    pub(crate) fn device(&self) -> &ID3D11Device {
        &self.device
    }

    fn alone(&self) -> Alone<'_> {
        // SAFETY: left again when the guard drops.
        unsafe { self.lock.Enter() };
        Alone(&self.lock)
    }

    /// Compares the chip's results on a small busy picture with the
    /// processor's, so a chip or driver that works differently is not used.
    fn check(self: &Arc<Self>) -> Made<()> {
        let (w, h) = (150u16, 86u16);
        let mut n = 1u32;
        let mut bgra: Vec<u8> = (0..usize::from(w) * usize::from(h) * 4)
            .map(|_| {
                n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                n.to_be_bytes()[0]
            })
            .collect();
        for px in bgra.chunks_exact_mut(4) {
            px[3] = 255;
        }
        let mut screen = Screen::new(self, w, h)?;
        screen.upload(&bgra)?;
        let before = screen.picture(None)?;
        if before.pixels()? != bgra {
            return Err(MediaError::Failed("chip: pixels differ".into()));
        }
        let mut nv12 = Vec::new();
        let _ = yuv::bgra_to_nv12(&bgra, w, h, &mut nv12);
        if before.colours()?.read()? != nv12 {
            return Err(MediaError::Failed("chip: colours differ".into()));
        }
        // The very last pixel changes: only the last of the 3 x 2 squares.
        if let Some(blue) = bgra.len().checked_sub(4).and_then(|i| bgra.get_mut(i)) {
            *blue ^= 1;
        }
        screen.upload(&bgra)?;
        let after = screen.picture(None)?;
        if after.changed_since(&before)? != [5] || !after.changed_since(&after)?.is_empty() {
            return Err(MediaError::Failed("chip: changes not found".into()));
        }
        Ok(())
    }

    fn texture(&self, desc: &D3D11_TEXTURE2D_DESC) -> Made<ID3D11Texture2D> {
        let mut texture = None;
        // SAFETY: `desc` describes a plain texture; `texture` receives it.
        unsafe {
            self.device
                .CreateTexture2D(desc, None, Some(&mut texture))
                .map_err(|e| failed("chip memory", &e))?;
        }
        texture.ok_or_else(|| missing("chip memory"))
    }

    fn view(&self, texture: &ID3D11Texture2D) -> Made<ID3D11ShaderResourceView> {
        let mut view = None;
        // SAFETY: a view of the whole texture; `view` receives it.
        unsafe {
            self.device
                .CreateShaderResourceView(texture, None, Some(&mut view))
                .map_err(|e| failed("chip view", &e))?;
        }
        view.ok_or_else(|| missing("chip view"))
    }

    fn target(
        &self,
        texture: &ID3D11Texture2D,
        format: DXGI_FORMAT,
    ) -> Made<ID3D11RenderTargetView> {
        let desc = D3D11_RENDER_TARGET_VIEW_DESC {
            Format: format,
            ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut view = None;
        // SAFETY: a view of the texture's first (only) level, in one of the
        // formats Direct3D allows for it; `view` receives it.
        unsafe {
            self.device
                .CreateRenderTargetView(texture, Some(&desc), Some(&mut view))
                .map_err(|e| failed("chip target", &e))?;
        }
        view.ok_or_else(|| missing("chip target"))
    }

    fn buffer(&self, desc: &D3D11_BUFFER_DESC) -> Made<ID3D11Buffer> {
        let mut buffer = None;
        // SAFETY: a plain buffer; `buffer` receives it.
        unsafe {
            self.device
                .CreateBuffer(desc, None, Some(&mut buffer))
                .map_err(|e| failed("chip buffer", &e))?;
        }
        buffer.ok_or_else(|| missing("chip buffer"))
    }

    fn slot(&self, size: (u16, u16)) -> Made<Slot> {
        if let Ok(mut spare) = self.spare.lock() {
            if let Some(i) = spare.iter().position(|s| s.size == size) {
                return Ok(spare.swap_remove(i));
            }
            // Another size (the screen size changed): those are no use now.
            spare.clear();
        }
        let texture = self.texture(&texture_desc(
            size,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0,
        ))?;
        let (columns, rows) = squares(size);
        let flags = self.buffer(&D3D11_BUFFER_DESC {
            ByteWidth: columns * rows * 4,
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        })?;
        Ok(Slot {
            view: self.view(&texture)?,
            target: self.target(&texture, DXGI_FORMAT_B8G8R8A8_UNORM)?,
            texture,
            flags,
            size,
        })
    }

    fn colour_slot(&self, size: (u16, u16)) -> Made<ColourSlot> {
        if let Ok(mut spare) = self.spare_colours.lock() {
            if let Some(i) = spare.iter().position(|s| s.size == size) {
                return Ok(spare.swap_remove(i));
            }
            spare.clear();
        }
        let texture = self.texture(&texture_desc(
            size,
            DXGI_FORMAT_NV12,
            D3D11_BIND_RENDER_TARGET.0,
        ))?;
        Ok(ColourSlot {
            luma: self.target(&texture, DXGI_FORMAT_R8_UNORM)?,
            chroma: self.target(&texture, DXGI_FORMAT_R8G8_UNORM)?,
            texture,
            size,
        })
    }

    fn colours_in(self: &Arc<Self>, slot: ColourSlot) -> Arc<ChipColours> {
        Arc::new(ChipColours {
            chip: Arc::clone(self),
            slot: Some(slot),
        })
    }

    /// A picture already in the encoder's colours (NV12 at the padded size of
    /// `width` x `height`), put on the chip.
    pub(crate) fn colours_from(
        self: &Arc<Self>,
        nv12: &[u8],
        width: u16,
        height: u16,
    ) -> Made<Arc<ChipColours>> {
        let size = (yuv::padded(width), yuv::padded(height));
        if nv12.len() != usize::from(size.0) * usize::from(size.1) * 3 / 2 {
            return Err(MediaError::Failed("picture has the wrong size".into()));
        }
        let slot = self.colour_slot(size)?;
        // SAFETY: the bytes hold the whole picture (checked above): luma rows
        // and then colour rows, `size.0` bytes each. Direct3D copies them
        // before the call returns.
        unsafe {
            self.context.UpdateSubresource(
                &slot.texture,
                0,
                None,
                nv12.as_ptr().cast::<c_void>(),
                size.0.into(),
                0,
            );
        }
        Ok(self.colours_in(slot))
    }

    /// Runs `program` over the box `(left, top, width, height)` of `target`.
    /// The caller holds [`Self::alone`].
    fn draw(
        &self,
        program: &ID3D11PixelShader,
        from: &[Option<ID3D11ShaderResourceView>],
        target: &ID3D11RenderTargetView,
        area: (i32, i32, i32, i32),
        size: (u16, u16),
    ) {
        let numbers = Numbers {
            at: [area.0, area.1],
            size: [size.0.into(), size.1.into()],
            ..Default::default()
        };
        let viewport = D3D11_VIEWPORT {
            TopLeftX: area.0 as f32,
            TopLeftY: area.1 as f32,
            Width: area.2 as f32,
            Height: area.3 as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let nothing = [None, None, None];
        // SAFETY: every object belongs to this device, `numbers` is copied
        // during the call, and the pictures are taken off the pipeline again
        // before the next step uses them another way.
        unsafe {
            let c = &self.context;
            c.UpdateSubresource(
                &self.numbers,
                0,
                None,
                std::ptr::from_ref(&numbers).cast::<c_void>(),
                0,
                0,
            );
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.everything, None);
            c.PSSetShader(program, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.numbers.clone())]));
            c.PSSetShaderResources(0, Some(from));
            c.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            c.RSSetViewports(Some(&[viewport]));
            c.Draw(3, 0);
            c.OMSetRenderTargets(Some(&[None]), None);
            c.PSSetShaderResources(0, Some(&nothing));
        }
    }

    /// Marks the squares in which `a` and `b` (same size) differ, into
    /// `into`. The caller holds [`Self::alone`].
    fn compare(&self, a: &Slot, b: &Slot, into: &ID3D11Buffer) -> Made<()> {
        let (columns, rows) = squares(a.size);
        let count = columns * rows;
        let mut marks = self.marks.lock().map_err(|_| missing("chip marks"))?;
        if marks.as_ref().is_none_or(|(_, _, n)| *n != count) {
            let buffer = self.buffer(&D3D11_BUFFER_DESC {
                ByteWidth: count * 4,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
                MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
                StructureByteStride: 4,
                ..Default::default()
            })?;
            let mut view = None;
            // SAFETY: a view of the whole buffer; `view` receives it.
            unsafe {
                self.device
                    .CreateUnorderedAccessView(&buffer, None, Some(&mut view))
                    .map_err(|e| failed("chip marks", &e))?;
            }
            *marks = Some((buffer, view.ok_or_else(|| missing("chip marks"))?, count));
        }
        let Some((buffer, view, _)) = marks.as_ref() else {
            return Err(missing("chip marks"));
        };
        let numbers = Numbers {
            size: [a.size.0.into(), a.size.1.into()],
            columns,
            ..Default::default()
        };
        // SAFETY: every object belongs to this device; `numbers` is copied
        // during the call; the program only writes marks below `count`, as
        // both pictures have `a.size`; everything is taken off the pipeline
        // again at the end.
        unsafe {
            let c = &self.context;
            c.UpdateSubresource(
                &self.numbers,
                0,
                None,
                std::ptr::from_ref(&numbers).cast::<c_void>(),
                0,
                0,
            );
            c.ClearUnorderedAccessViewUint(view, &[0; 4]);
            c.CSSetShader(&self.compare, None);
            c.CSSetConstantBuffers(0, Some(&[Some(self.numbers.clone())]));
            c.CSSetShaderResources(0, Some(&[Some(a.view.clone()), Some(b.view.clone())]));
            c.CSSetUnorderedAccessViews(0, 1, Some(&Some(view.clone())), None);
            c.Dispatch(
                u32::from(a.size.0).div_ceil(8),
                u32::from(a.size.1).div_ceil(8),
                1,
            );
            c.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            c.CSSetShaderResources(0, Some(&[None, None]));
            c.CopyResource(into, buffer);
        }
        Ok(())
    }

    /// Starts the work asked for so far.
    fn start(&self) {
        // SAFETY: a plain call on our context.
        unsafe { self.context.Flush() };
    }

    /// Waits until the chip has filled `resource` (made for reading), then
    /// gives its bytes to `read`: the address, and the bytes per row. Other
    /// threads can use the chip while this waits.
    fn read<T>(
        &self,
        resource: &ID3D11Resource,
        read: impl FnOnce(*const u8, usize) -> T,
    ) -> Made<T> {
        self.start();
        let until = Instant::now() + CHIP_WAIT;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        loop {
            // SAFETY: `resource` was made for reading; `mapped` receives where
            // its bytes are. It does not block (DO_NOT_WAIT).
            let ready = unsafe {
                self.context.Map(
                    resource,
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut mapped),
                )
            };
            match ready {
                Ok(()) => break,
                Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING && Instant::now() < until => {
                    std::thread::sleep(Duration::from_micros(300));
                }
                Err(e) => return Err(failed("chip read", &e)),
            }
        }
        let out = (!mapped.pData.is_null())
            .then(|| read(mapped.pData.cast::<u8>(), mapped.RowPitch as usize));
        // SAFETY: mapped above, unmapped exactly once; `read` is done.
        unsafe { self.context.Unmap(resource, 0) };
        out.ok_or_else(|| missing("chip read"))
    }

    /// The marked squares in `flags`, `count` of them.
    fn marked(&self, flags: &ID3D11Buffer, size: (u16, u16)) -> Made<Vec<usize>> {
        let (columns, rows) = squares(size);
        let count = (columns * rows) as usize;
        let resource: ID3D11Resource = flags.cast().map_err(|e| failed("chip marks", &e))?;
        self.read(&resource, |at, _| {
            // SAFETY: the buffer holds `count` whole numbers (4 bytes each,
            // aligned: Direct3D aligns mapped memory to 16 bytes).
            let marks = unsafe { std::slice::from_raw_parts(at.cast::<u32>(), count) };
            let marked = marks.iter().enumerate().filter(|(_, m)| **m != 0);
            marked.map(|(i, _)| i).collect()
        })
    }

    /// The pixels (BGRA, rows packed) of each box `(x, y, width, height)` of
    /// `texture`. Boxes must lie inside `size`.
    fn read_boxes(
        &self,
        texture: &ID3D11Texture2D,
        size: (u16, u16),
        boxes: &[(usize, usize, usize, usize)],
    ) -> Made<Vec<Vec<u8>>> {
        let (w, h) = (usize::from(size.0), usize::from(size.1));
        let inside = |&(x, y, bw, bh): &(usize, usize, usize, usize)| {
            bw > 0 && bh > 0 && x + bw <= w && y + bh <= h
        };
        if !boxes.iter().all(inside) {
            return Err(MediaError::Failed("chip read: outside".into()));
        }
        if boxes.is_empty() {
            return Ok(Vec::new());
        }
        // Held until the bytes are out: one reader at a time.
        let mut reading = self.reading.lock().map_err(|_| missing("chip read"))?;
        if reading.as_ref().is_none_or(|(_, s)| *s != size) {
            let desc = D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..texture_desc(size, DXGI_FORMAT_B8G8R8A8_UNORM, 0)
            };
            *reading = Some((self.texture(&desc)?, size));
        }
        let Some((staging, _)) = reading.as_ref() else {
            return Err(missing("chip read"));
        };
        {
            let _alone = self.alone();
            for &(x, y, bw, bh) in boxes {
                let b = D3D11_BOX {
                    left: x as u32,
                    top: y as u32,
                    front: 0,
                    right: (x + bw) as u32,
                    bottom: (y + bh) as u32,
                    back: 1,
                };
                // SAFETY: both textures have `size` and the same format, and
                // the box lies inside them (checked above).
                unsafe {
                    self.context.CopySubresourceRegion(
                        staging,
                        0,
                        b.left,
                        b.top,
                        0,
                        texture,
                        0,
                        Some(&b),
                    );
                }
            }
        }
        let resource: ID3D11Resource = staging.cast().map_err(|e| failed("chip read", &e))?;
        self.read(&resource, |at, pitch| {
            boxes
                .iter()
                .map(|&(x, y, bw, bh)| {
                    let mut out = Vec::with_capacity(bw * bh * 4);
                    for row in y..y + bh {
                        // SAFETY: a mapped texture of `size` has `h` rows of
                        // `pitch` bytes, each at least `w * 4` bytes of
                        // pixels, and the box lies inside `size`.
                        out.extend_from_slice(unsafe {
                            std::slice::from_raw_parts(at.add(row * pitch + x * 4), bw * 4)
                        });
                    }
                    out
                })
                .collect()
        })
    }
}

/// How the mouse pointer looks, on the chip.
pub struct PointerImage {
    black: ID3D11ShaderResourceView,
    white: ID3D11ShaderResourceView,
    size: (u16, u16),
}

// SAFETY: views of textures that are never written again; Direct3D objects
// other than the context may be used from any thread.
unsafe impl Send for PointerImage {}

/// The desktop as the chip last saw it, without the mouse pointer.
pub struct Screen {
    chip: Arc<Chip>,
    slot: Slot,
    /// It holds a picture.
    filled: bool,
    /// The last picture made from it.
    previous: Option<ChipPicture>,
}

// SAFETY: see `Chip`; the textures in `slot` are only used through it.
unsafe impl Send for Screen {}

impl Screen {
    pub fn new(chip: &Arc<Chip>, width: u16, height: u16) -> Made<Self> {
        Ok(Self {
            slot: chip.slot((width, height))?,
            chip: Arc::clone(chip),
            filled: false,
            previous: None,
        })
    }

    #[must_use]
    pub fn filled(&self) -> bool {
        self.filled
    }

    /// Takes over a desktop picture from Windows. It must have this screen's
    /// size and BGRA pixels.
    pub fn copy_from(&mut self, desktop: &ID3D11Texture2D) -> Made<()> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `desc` receives the texture's description.
        unsafe { desktop.GetDesc(&mut desc) };
        let ours = (u32::from(self.slot.size.0), u32::from(self.slot.size.1));
        if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM || (desc.Width, desc.Height) != ours {
            return Err(MediaError::Failed("screen picture format changed".into()));
        }
        let _alone = self.chip.alone();
        // SAFETY: same size and format, checked above.
        unsafe {
            self.chip.context.CopyResource(&self.slot.texture, desktop);
        }
        self.filled = true;
        Ok(())
    }

    /// Takes over a picture from memory (BGRA, rows packed).
    pub fn upload(&mut self, bgra: &[u8]) -> Made<()> {
        let (w, h) = (usize::from(self.slot.size.0), usize::from(self.slot.size.1));
        if bgra.len() != w * h * 4 {
            return Err(MediaError::Failed("picture has the wrong size".into()));
        }
        // SAFETY: the bytes hold the whole picture (checked above); Direct3D
        // copies them before the call returns.
        unsafe {
            self.chip.context.UpdateSubresource(
                &self.slot.texture,
                0,
                None,
                bgra.as_ptr().cast::<c_void>(),
                (w * 4) as u32,
                0,
            );
        }
        self.filled = true;
        Ok(())
    }

    /// The desktop's pixels, without the pointer (BGRA, rows packed).
    pub fn pixels(&self) -> Made<Vec<u8>> {
        whole(&self.chip, &self.slot)
    }

    /// The pointer as it looks on black and on white (BGRA, rows packed).
    pub fn pointer_image(
        &self,
        width: u16,
        height: u16,
        black: &[u8],
        white: &[u8],
    ) -> Made<PointerImage> {
        let upload = |bgra: &[u8]| -> Made<ID3D11ShaderResourceView> {
            if bgra.len() != usize::from(width) * usize::from(height) * 4 {
                return Err(MediaError::Failed("pointer has the wrong size".into()));
            }
            let texture = self.chip.texture(&texture_desc(
                (width, height),
                DXGI_FORMAT_B8G8R8A8_UNORM,
                D3D11_BIND_SHADER_RESOURCE.0,
            ))?;
            // SAFETY: as in `upload`: all of the picture's bytes are there.
            unsafe {
                self.chip.context.UpdateSubresource(
                    &texture,
                    0,
                    None,
                    bgra.as_ptr().cast::<c_void>(),
                    u32::from(width) * 4,
                    0,
                );
            }
            self.chip.view(&texture)
        };
        Ok(PointerImage {
            black: upload(black)?,
            white: upload(white)?,
            size: (width, height),
        })
    }

    /// The desktop now, with the pointer's image drawn at `(left, top)`.
    pub fn picture(&mut self, pointer: Option<(&PointerImage, i32, i32)>) -> Made<ChipPicture> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let size = self.slot.size;
        let slot = self.chip.slot(size)?;
        let mut from = None;
        {
            let _alone = self.chip.alone();
            // SAFETY: both textures have the same size and format.
            unsafe {
                self.chip
                    .context
                    .CopyResource(&slot.texture, &self.slot.texture);
            }
            if let Some((image, left, top)) = pointer {
                self.chip.draw(
                    &self.chip.pointer,
                    &[
                        Some(self.slot.view.clone()),
                        Some(image.black.clone()),
                        Some(image.white.clone()),
                    ],
                    &slot.target,
                    (left, top, image.size.0.into(), image.size.1.into()),
                    size,
                );
            }
            // What changed since the picture before, ready by the time it is
            // asked for.
            if let Some(previous) = self.previous.as_ref() {
                if let Some(old) = previous.0.slot.as_ref().filter(|s| s.size == size) {
                    self.chip.compare(old, &slot, &slot.flags)?;
                    from = Some(previous.0.id);
                }
            }
        }
        self.chip.start();
        let picture = ChipPicture(Arc::new(Inner {
            chip: Arc::clone(&self.chip),
            slot: Some(slot),
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            from,
            colours: Mutex::new(None),
        }));
        self.previous = Some(picture.clone());
        Ok(picture)
    }
}

fn whole(chip: &Chip, slot: &Slot) -> Made<Vec<u8>> {
    let all = (0, 0, usize::from(slot.size.0), usize::from(slot.size.1));
    let mut read = chip.read_boxes(&slot.texture, slot.size, &[all])?;
    read.pop().ok_or_else(|| missing("chip read"))
}

struct Inner {
    chip: Arc<Chip>,
    /// `None` only while dropping.
    slot: Option<Slot>,
    id: u64,
    /// The picture its marks were made against.
    from: Option<u64>,
    colours: Mutex<Option<Arc<ChipColours>>>,
}

// SAFETY: see `Chip`; a picture is not written any more once it is made.
unsafe impl Send for Inner {}
unsafe impl Sync for Inner {}

impl Drop for Inner {
    fn drop(&mut self) {
        if let (Some(slot), Ok(mut spare)) = (self.slot.take(), self.chip.spare.lock()) {
            if spare.len() < MAX_SPARE {
                spare.push(slot);
            }
        }
    }
}

/// A screen picture on the graphics chip. Copies share the same picture.
#[derive(Clone)]
pub struct ChipPicture(Arc<Inner>);

impl ChipPicture {
    fn slot(&self) -> Made<&Slot> {
        self.0.slot.as_ref().ok_or_else(|| missing("chip picture"))
    }

    #[must_use]
    pub fn size(&self) -> (u16, u16) {
        self.0.slot.as_ref().map_or((0, 0), |s| s.size)
    }

    #[must_use]
    pub fn chip(&self) -> &Arc<Chip> {
        &self.0.chip
    }

    /// The 64 x 64 squares (counted row by row) that differ from an `older`
    /// picture of the same chip and size.
    pub fn changed_since(&self, older: &Self) -> Made<Vec<usize>> {
        if Arc::ptr_eq(&self.0, &older.0) {
            return Ok(Vec::new());
        }
        let (slot, old) = (self.slot()?, older.slot()?);
        if !Arc::ptr_eq(&self.0.chip, &older.0.chip) || slot.size != old.size {
            return Err(MediaError::Failed("chip: other pictures".into()));
        }
        let chip = &self.0.chip;
        if self.0.from == Some(older.0.id) {
            return chip.marked(&slot.flags, slot.size);
        }
        // Not the picture right before this one (some were passed over).
        let spare = chip.slot(slot.size)?;
        {
            let _alone = chip.alone();
            chip.compare(old, slot, &spare.flags)?;
        }
        let marked = chip.marked(&spare.flags, slot.size);
        if let Ok(mut s) = chip.spare.lock() {
            s.push(spare);
        }
        marked
    }

    /// The pixels (BGRA, rows packed) of each box `(x, y, width, height)`.
    pub fn read(&self, boxes: &[(usize, usize, usize, usize)]) -> Made<Vec<Vec<u8>>> {
        let slot = self.slot()?;
        self.0.chip.read_boxes(&slot.texture, slot.size, boxes)
    }

    /// All pixels (BGRA, rows packed).
    pub fn pixels(&self) -> Made<Vec<u8>> {
        whole(&self.0.chip, self.slot()?)
    }

    /// The picture in the encoder's colours, made on the chip the first time
    /// this is asked for. Does not wait for the chip.
    pub fn colours(&self) -> Made<Arc<ChipColours>> {
        let mut made = self.0.colours.lock().map_err(|_| missing("chip colours"))?;
        if let Some(c) = made.as_ref() {
            return Ok(Arc::clone(c));
        }
        let (chip, slot) = (&self.0.chip, self.slot()?);
        let size = (yuv::padded(slot.size.0), yuv::padded(slot.size.1));
        let to = chip.colour_slot(size)?;
        let (w, h) = (i32::from(size.0), i32::from(size.1));
        let from = [Some(slot.view.clone())];
        {
            let _alone = chip.alone();
            chip.draw(&chip.luma, &from, &to.luma, (0, 0, w, h), slot.size);
            chip.draw(
                &chip.chroma,
                &from,
                &to.chroma,
                (0, 0, w / 2, h / 2),
                slot.size,
            );
        }
        chip.start();
        let colours = chip.colours_in(to);
        *made = Some(Arc::clone(&colours));
        Ok(colours)
    }
}

/// A picture in the encoder's colours (NV12 at the padded size) on the chip.
pub struct ChipColours {
    chip: Arc<Chip>,
    /// `None` only while dropping.
    slot: Option<ColourSlot>,
}

// SAFETY: as for `Inner`.
unsafe impl Send for ChipColours {}
unsafe impl Sync for ChipColours {}

impl Drop for ChipColours {
    fn drop(&mut self) {
        if let (Some(slot), Ok(mut spare)) = (self.slot.take(), self.chip.spare_colours.lock()) {
            if spare.len() < MAX_SPARE {
                spare.push(slot);
            }
        }
    }
}

impl ChipColours {
    pub(crate) fn texture(&self) -> Made<&ID3D11Texture2D> {
        let slot = self.slot.as_ref();
        slot.map(|s| &s.texture).ok_or_else(|| missing("colours"))
    }

    /// The bytes, as [`yuv::bgra_to_nv12`] makes them (for checks and tests).
    pub(crate) fn read(&self) -> Made<Vec<u8>> {
        let slot = self.slot.as_ref().ok_or_else(|| missing("colours"))?;
        let desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..texture_desc(slot.size, DXGI_FORMAT_NV12, 0)
        };
        let staging = self.chip.texture(&desc)?;
        // SAFETY: same size and format.
        unsafe { self.chip.context.CopyResource(&staging, &slot.texture) };
        let resource: ID3D11Resource = staging.cast().map_err(|e| failed("chip read", &e))?;
        let (w, h) = (usize::from(slot.size.0), usize::from(slot.size.1));
        self.chip.read(&resource, |at, pitch| {
            let mut out = Vec::with_capacity(w * h * 3 / 2);
            for row in 0..h * 3 / 2 {
                // SAFETY: a mapped NV12 texture holds its `h` brightness rows
                // and right after them `h / 2` colour rows, `pitch` bytes
                // apart, each with at least `w` bytes.
                out.extend_from_slice(unsafe {
                    std::slice::from_raw_parts(at.add(row * pitch), w)
                });
            }
            out
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn picture(w: u16, h: u16, seed: u32) -> Vec<u8> {
        let mut n = seed;
        (0..usize::from(w) * usize::from(h))
            .flat_map(|_| {
                n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let [b, g, r, _] = n.to_be_bytes();
                [b, g, r, 255]
            })
            .collect()
    }

    // `Chip::new` itself checks colours, pixels and changes on one small
    // picture; here come other sizes and the rest.
    #[test]
    fn a_screen_size_picture_is_the_same_as_the_processors() {
        let chip = Chip::software().unwrap();
        for (w, h) in [(1366, 768), (1920, 1080), (64, 64), (2, 2)] {
            let bgra = picture(w, h, 7);
            let mut screen = Screen::new(&chip, w, h).unwrap();
            assert!(!screen.filled());
            screen.upload(&bgra).unwrap();
            let p = screen.picture(None).unwrap();
            assert_eq!(p.size(), (w, h));
            assert!(p.pixels().unwrap() == bgra);
            assert!(screen.pixels().unwrap() == bgra);
            let mut nv12 = Vec::new();
            yuv::bgra_to_nv12(&bgra, w, h, &mut nv12).unwrap();
            assert!(p.colours().unwrap().read().unwrap() == nv12, "{w}x{h}");
            let put = chip.colours_from(&nv12, w, h).unwrap();
            assert!(put.read().unwrap() == nv12, "{w}x{h}");
        }
    }

    #[test]
    fn changes_are_found_against_any_earlier_picture() {
        let chip = Chip::software().unwrap();
        let (w, h) = (200u16, 100u16); // 4 x 2 squares
        let mut bgra = picture(w, h, 3);
        let mut screen = Screen::new(&chip, w, h).unwrap();
        screen.upload(&bgra).unwrap();
        let first = screen.picture(None).unwrap();
        bgra[(10 * 200 + 70) * 4 + 2] ^= 1; // second square
        screen.upload(&bgra).unwrap();
        let second = screen.picture(None).unwrap();
        bgra[(99 * 200 + 199) * 4] ^= 255; // last square
        screen.upload(&bgra).unwrap();
        let third = screen.picture(None).unwrap();
        assert_eq!(second.changed_since(&first).unwrap(), [1]);
        assert_eq!(third.changed_since(&second).unwrap(), [7]);
        assert_eq!(third.changed_since(&first).unwrap(), [1, 7]);
        assert!(third.changed_since(&third.clone()).unwrap().is_empty());
        // Only some boxes, in order.
        let read = third.read(&[(190, 90, 10, 10), (0, 0, 1, 2)]).unwrap();
        assert_eq!(read[0].len(), 400);
        assert_eq!(read[0][396..], bgra[bgra.len() - 4..]);
        assert_eq!(read[1], [&bgra[..4], &bgra[800..804]].concat());
        assert!(third.read(&[(191, 0, 10, 1)]).is_err());
    }

    #[test]
    fn the_pointer_is_drawn_like_windows_does() {
        let chip = Chip::software().unwrap();
        let (w, h) = (40u16, 30u16);
        let bgra = picture(w, h, 5);
        let mut screen = Screen::new(&chip, w, h).unwrap();
        screen.upload(&bgra).unwrap();
        // Four pixels: see-through, red, half-way green, and the colours
        // under it turned round.
        let black = [
            [0, 0, 0, 0],
            [0, 0, 255, 0],
            [0, 128, 0, 0],
            [255, 255, 255, 0],
        ];
        let white = [
            [255, 255, 255, 0],
            [0, 0, 255, 0],
            [127, 255, 127, 0],
            [0, 0, 0, 0],
        ];
        let image = screen
            .pointer_image(2, 2, black.as_flattened(), white.as_flattened())
            .unwrap();
        let drawn = screen.picture(Some((&image, 38, 28))).unwrap();
        let read = drawn.pixels().unwrap();
        let at = |x: usize, y: usize| (y * 40 + x) * 4;
        let under = |x, y| &bgra[at(x, y)..at(x, y) + 3];
        assert_eq!(&read[at(38, 28)..at(38, 28) + 3], under(38, 28));
        assert_eq!(read[at(39, 28)..at(39, 28) + 3], [0, 0, 255]);
        for (c, (got, was)) in read[at(38, 29)..].iter().zip(under(38, 29)).enumerate() {
            let plus = if c == 1 { 128 } else { 0 };
            let want = i32::from(*was) * 127 / 255 + plus;
            assert!((i32::from(*got) - want).abs() <= 1, "{c}: {got} {want}");
        }
        let turned: Vec<u8> = under(39, 29).iter().map(|v| 255 - v).collect();
        assert_eq!(read[at(39, 29)..at(39, 29) + 3], turned);
        // Everything else, and the desktop itself, stay as they were.
        assert!(read[..at(0, 28)] == bgra[..at(0, 28)]);
        assert!(screen.pixels().unwrap() == bgra);
    }
}
