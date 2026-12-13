//! Windows screen capture (GDI, or the graphics chip with DXGI desktop duplication) and input (SendInput) for Cipher Desk Host.
//!
//! This is the one module in the project that uses `unsafe`: Win32 calls have
//! no safe wrapper. Every block says why it is sound. Limits that come from
//! Windows itself: the lock screen, UAC prompts and windows of programs running
//! as administrator cannot be captured or controlled by a normal program, and
//! Ctrl+Alt+Del cannot be sent.
#![allow(unsafe_code)]

use core::ffi::c_void;

use anyhow::Context as _;
use windows::core::Interface as _;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIDevice, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
    GdiFlush, GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    CAPTUREBLT, DIB_RGB_COLORS, HDC, SRCCOPY,
};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
    KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY, VK_CAPITAL,
    VK_NUMLOCK, VK_SCROLL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DrawIconEx, GetCursorInfo, GetForegroundWindow, GetIconInfo, GetSystemMetrics,
    GetWindowThreadProcessId, CURSORINFO, CURSOR_SHOWING, DI_NORMAL, ICONINFO, SM_CXSCREEN,
    SM_CYSCREEN,
};

use crate::frames::{Frame, FrameSource};
use crate::input::{Button, Input, InputSink};

/// Makes this program aware of Windows display scaling (125 %, 150 %, ...).
///
/// Without it, Windows tells the program a smaller "scaled" screen size while
/// the screen grab and the mouse still work in real pixels: the shared picture
/// is cut off (the taskbar goes missing) and clicks land in the wrong place.
/// Call once at start-up, before the first screen grab. The Cipher Desk app
/// itself already declares this in its manifest; the background service has
/// no manifest, so it calls this. A second call, or an older Windows without
/// this setting, is harmless.
pub fn make_dpi_aware() {
    // SAFETY: a plain Win32 call that only changes this process's own DPI
    // mode; it takes no pointers and fails harmlessly if the mode is set.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn screen_size() -> (i32, i32) {
    // SAFETY: GetSystemMetrics only reads system values.
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

/// Captures the main screen with GDI (works on every Windows version, also in
/// a Remote Desktop session and without a graphics driver).
#[derive(Default)]
pub struct ScreenCapture;

impl FrameSource for ScreenCapture {
    fn size(&mut self) -> (u16, u16) {
        let (w, h) = screen_size();
        (
            u16::try_from(w).unwrap_or(1024),
            u16::try_from(h).unwrap_or(768),
        )
    }

    fn capture(&mut self) -> anyhow::Result<Frame> {
        let (w, h) = screen_size();
        let width = u16::try_from(w).context("screen width")?;
        let height = u16::try_from(h).context("screen height")?;
        if width == 0 || height == 0 {
            anyhow::bail!("no screen");
        }
        let mut bgra = vec![0u8; usize::from(width) * usize::from(height) * 4];
        // SAFETY: every handle created here is checked, used only inside this
        // block and released before it ends; `bgra` is large enough for the
        // top-down 32-bit bitmap GetDIBits writes (width × height × 4 bytes).
        unsafe {
            let screen = GetDC(None);
            if screen.is_invalid() {
                anyhow::bail!("no screen device context");
            }
            let mem = CreateCompatibleDC(Some(screen));
            let bitmap = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(mem, bitmap.into());
            let blit = BitBlt(mem, 0, 0, w, h, Some(screen), 0, 0, SRCCOPY | CAPTUREBLT);
            if blit.is_ok() {
                draw_cursor(mem, 0, 0);
            }
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: u32::try_from(core::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(40),
                    biWidth: w,
                    biHeight: -h, // negative: rows from the top
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let lines = if blit.is_ok() {
                GetDIBits(
                    mem,
                    bitmap,
                    0,
                    u32::try_from(h).unwrap_or(0),
                    Some(bgra.as_mut_ptr().cast::<c_void>()),
                    &mut info,
                    DIB_RGB_COLORS,
                )
            } else {
                0
            };
            SelectObject(mem, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            blit.context("screen copy")?;
            if lines != h {
                anyhow::bail!("screen copy incomplete");
            }
        }
        Ok(Frame {
            width,
            height,
            bgra,
        })
    }
}

/// Draws the mouse pointer into the captured picture (GDI copies leave it out).
/// `dc` holds the part of the screen whose top-left corner is at
/// (`origin_x`, `origin_y`) on the screen.
///
/// # Safety
/// `dc` must be a valid memory device context.
unsafe fn draw_cursor(dc: HDC, origin_x: i32, origin_y: i32) {
    let mut ci = CURSORINFO {
        cbSize: u32::try_from(core::mem::size_of::<CURSORINFO>()).unwrap_or(0),
        ..Default::default()
    };
    // SAFETY (caller + here): `ci` is a correctly sized CURSORINFO; the cursor
    // handle comes from Windows and is only drawn, not destroyed.
    unsafe {
        if GetCursorInfo(&mut ci).is_ok() && ci.flags == CURSOR_SHOWING {
            // The pointer's tip (hotspot) is at the position, not its corner.
            let mut info = ICONINFO::default();
            let (hx, hy) = if GetIconInfo(ci.hCursor.into(), &mut info).is_ok() {
                // GetIconInfo makes copies of the pointer's bitmaps; free them.
                if !info.hbmMask.is_invalid() {
                    let _ = DeleteObject(info.hbmMask.into());
                }
                if !info.hbmColor.is_invalid() {
                    let _ = DeleteObject(info.hbmColor.into());
                }
                (
                    i32::try_from(info.xHotspot).unwrap_or(0),
                    i32::try_from(info.yHotspot).unwrap_or(0),
                )
            } else {
                (0, 0)
            };
            let _ = DrawIconEx(
                dc,
                ci.ptScreenPos.x - hx - origin_x,
                ci.ptScreenPos.y - hy - origin_y,
                ci.hCursor.into(),
                0,
                0,
                0,
                None,
                DI_NORMAL,
            );
        }
    }
}

/// Performs the viewer's keyboard and mouse input with SendInput.
#[derive(Default)]
pub struct SendInputSink;

fn send(inputs: &[INPUT]) -> u32 {
    // SAFETY: `inputs` is a valid slice of fully initialised INPUT values and
    // the size argument is the size of one INPUT, as SendInput requires.
    let sent = unsafe {
        SendInput(
            inputs,
            i32::try_from(core::mem::size_of::<INPUT>()).unwrap_or(0),
        )
    };
    if sent as usize != inputs.len() {
        // SAFETY: reads the thread's last-error code only.
        let err = unsafe { windows::Win32::Foundation::GetLastError() };
        // Once Windows refuses input it usually refuses all of it; log the first
        // refusal and then a running count, not one line per key and mouse move.
        use std::sync::atomic::{AtomicU64, Ordering};
        static REJECTED: AtomicU64 = AtomicU64::new(0);
        let total = REJECTED.fetch_add(1, Ordering::Relaxed) + 1;
        if total == 1 || total.is_multiple_of(200) {
            tracing::warn!(sent, wanted = inputs.len(), error = ?err, total, "SendInput rejected input");
        }
    }
    sent
}

fn key(scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Returns `true` when a toggle key is currently on (low bit of `GetKeyState`).
///
/// A thread's key state only changes as that thread reads its own keyboard
/// messages, and the input thread reads none, so on its own it reports an old
/// state. The thread that owns the window in front does read the keyboard, so
/// this thread borrows its key state for a moment (`AttachThreadInput`). If
/// that is not possible (no window in front, e.g. the sign-in screen), a
/// brand-new thread is asked instead, which starts from the current state.
fn lock_active(vk: VIRTUAL_KEY) -> bool {
    fn read(vk: VIRTUAL_KEY) -> bool {
        // SAFETY: GetKeyState is always safe to call.
        (unsafe { GetKeyState(i32::from(vk.0)) } & 1) != 0
    }
    // SAFETY: plain Win32 queries; a null window gives thread id 0, checked.
    let (me, front) = unsafe {
        let me = GetCurrentThreadId();
        let window = GetForegroundWindow();
        let front = if window.is_invalid() {
            0
        } else {
            GetWindowThreadProcessId(window, None)
        };
        (me, front)
    };
    // SAFETY: attaching to another thread's input only shares key state; it
    // is undone straight after the read.
    if front != 0 && front != me && unsafe { AttachThreadInput(me, front, true) }.as_bool() {
        let on = read(vk);
        // SAFETY: as above.
        unsafe {
            let _ = AttachThreadInput(me, front, false);
        }
        return on;
    }
    std::thread::spawn(move || read(vk))
        .join()
        .unwrap_or_else(|_| read(vk))
}

/// Toggles a lock key (press + release) to flip its state.
///
/// Sent by its virtual-key code, the documented way to switch a lock key with
/// SendInput, so Windows always knows which key it is. (Until v1.2.1 Num Lock
/// was sent as an "extended" scancode, which Windows did not take as Num Lock,
/// so the host's Num Lock never changed.) Num Lock carries the extended flag
/// as in Microsoft's own example; Caps and Scroll Lock do not.
fn toggle_lock(vk: VIRTUAL_KEY) {
    let (scan, extended) = match vk {
        VK_CAPITAL => (0x3A_u16, false),
        VK_NUMLOCK => (0x45_u16, true),
        VK_SCROLL => (0x46_u16, false),
        _ => return,
    };
    let ext = if extended {
        KEYEVENTF_EXTENDEDKEY
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    send(&[
        vk_key(vk, scan, ext),
        vk_key(vk, scan, KEYEVENTF_KEYUP | ext),
    ]);
}

fn vk_key(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Syncs one lock key: if `want` differs from the current state, toggle it.
/// Returns what it found (on/off) and whether it pressed the key.
fn sync_lock(vk: VIRTUAL_KEY, want: bool) -> (bool, bool) {
    let was = lock_active(vk);
    if was != want {
        toggle_lock(vk);
    }
    (was, was != want)
}

fn mouse(dx: i32, dy: i32, data: i32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                // Wheel distance is a signed value carried in an unsigned field.
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Diagnostic: logs once the first time each kind of input reaches injection,
/// so we can tell "input arrived at the host" apart from "nothing arrived".
/// No key values or positions are logged (privacy).
fn note_first(mouse: bool) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static MOUSE: AtomicBool = AtomicBool::new(false);
    static KEY: AtomicBool = AtomicBool::new(false);
    let flag = if mouse { &MOUSE } else { &KEY };
    if !flag.swap(true, Ordering::Relaxed) {
        tracing::info!(
            kind = if mouse { "mouse" } else { "keyboard" },
            "host: first input event reached injection"
        );
    }
}

impl InputSink for SendInputSink {
    fn send(&mut self, input: Input) {
        note_first(!matches!(input, Input::Key { .. } | Input::Unicode { .. }));
        match input {
            Input::Key {
                scancode,
                extended,
                down,
            } => {
                let mut flags = KEYEVENTF_SCANCODE;
                if extended {
                    flags |= KEYEVENTF_EXTENDEDKEY;
                }
                if !down {
                    flags |= KEYEVENTF_KEYUP;
                }
                send(&[key(u16::from(scancode), flags)]);
            }
            Input::Unicode { unit, down } => {
                let mut flags = KEYEVENTF_UNICODE;
                if !down {
                    flags |= KEYEVENTF_KEYUP;
                }
                send(&[key(unit, flags)]);
            }
            Input::MoveTo { x, y } => {
                let (w, h) = screen_size();
                // Absolute positions are 0..=65535 across the main screen.
                let nx = i32::from(x) * 65535 / (w - 1).max(1);
                let ny = i32::from(y) * 65535 / (h - 1).max(1);
                send(&[mouse(nx, ny, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE)]);
            }
            Input::Button { button, down } => {
                let flags = match (button, down) {
                    (Button::Left, true) => MOUSEEVENTF_LEFTDOWN,
                    (Button::Left, false) => MOUSEEVENTF_LEFTUP,
                    (Button::Right, true) => MOUSEEVENTF_RIGHTDOWN,
                    (Button::Right, false) => MOUSEEVENTF_RIGHTUP,
                    (Button::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
                    (Button::Middle, false) => MOUSEEVENTF_MIDDLEUP,
                };
                send(&[mouse(0, 0, 0, flags)]);
            }
            Input::Wheel { delta } => {
                send(&[mouse(0, 0, i32::from(delta), MOUSEEVENTF_WHEEL)]);
            }
            Input::SyncLockKeys {
                caps_lock,
                num_lock,
                scroll_lock,
            } => {
                let caps = sync_lock(VK_CAPITAL, caps_lock);
                let num = sync_lock(VK_NUMLOCK, num_lock);
                let scroll = sync_lock(VK_SCROLL, scroll_lock);
                // Read the locks again after a moment, so the log shows
                // whether a press really changed the lock (diagnostic only;
                // nothing is pressed again, so a slow read can't flip a lock
                // twice).
                let pressed = caps.1 || num.1 || scroll.1;
                if pressed {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                let now =
                    |vk, before: (bool, bool)| if pressed { lock_active(vk) } else { before.0 };
                let (caps_now, num_now, scroll_now) = (
                    now(VK_CAPITAL, caps),
                    now(VK_NUMLOCK, num),
                    now(VK_SCROLL, scroll),
                );
                // Only on/off states (no key values), to show in the host log
                // whether this computer followed the viewer's lock keys.
                tracing::info!(
                    caps_wanted = caps_lock,
                    caps_was = caps.0,
                    caps_pressed = caps.1,
                    num_wanted = num_lock,
                    num_was = num.0,
                    num_pressed = num.1,
                    scroll_wanted = scroll_lock,
                    scroll_was = scroll.0,
                    scroll_pressed = scroll.1,
                    caps_now,
                    num_now,
                    scroll_now,
                    "host: lock keys synced"
                );
            }
        }
    }
}

// -------- Screen capture with the graphics chip (DXGI Desktop Duplication) --------

/// The pointer is drawn into this square around its position (big enough for
/// large accessibility pointers).
const POINTER_BOX: i32 = 192;

/// Draws the mouse pointer into a picture grabbed by the graphics chip (it
/// leaves the pointer out). Only the square around the pointer goes through
/// GDI, so this stays cheap.
fn draw_pointer_into(frame: &mut Frame) {
    let (w, h) = (i32::from(frame.width), i32::from(frame.height));
    let mut ci = CURSORINFO {
        cbSize: u32::try_from(core::mem::size_of::<CURSORINFO>()).unwrap_or(0),
        ..Default::default()
    };
    // SAFETY: `ci` is a correctly sized CURSORINFO that Windows fills in.
    let showing = unsafe { GetCursorInfo(&mut ci).is_ok() } && ci.flags == CURSOR_SHOWING;
    if !showing {
        return;
    }
    let bw = POINTER_BOX.min(w);
    let bh = POINTER_BOX.min(h);
    if bw <= 0 || bh <= 0 {
        return;
    }
    let left = (ci.ptScreenPos.x - POINTER_BOX / 3).clamp(0, w - bw);
    let top = (ci.ptScreenPos.y - POINTER_BOX / 3).clamp(0, h - bh);
    let (bwu, bhu) = (bw as usize, bh as usize);
    let (lu, tu, fw) = (left as usize, top as usize, usize::from(frame.width));
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: u32::try_from(core::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(40),
            biWidth: bw,
            biHeight: -bh, // negative: rows from the top
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: every handle made here is checked and released before the block
    // ends. `bits` points to the DIB section's own bw × bh × 4 bytes (32-bit,
    // top-down, no row padding at 32 bits per pixel) and is only used while
    // the DIB exists; the frame rows read and written lie inside the frame
    // because the box was clamped to the frame size above.
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return;
        }
        let mem = CreateCompatibleDC(Some(screen));
        let mut bits: *mut c_void = core::ptr::null_mut();
        let dib = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        if let Ok(dib) = dib {
            if !bits.is_null() {
                let old = SelectObject(mem, dib.into());
                let pixels = core::slice::from_raw_parts_mut(bits.cast::<u8>(), bwu * bhu * 4);
                for row in 0..bhu {
                    let src = ((tu + row) * fw + lu) * 4;
                    pixels[row * bwu * 4..(row + 1) * bwu * 4]
                        .copy_from_slice(&frame.bgra[src..src + bwu * 4]);
                }
                draw_cursor(mem, left, top);
                let _ = GdiFlush();
                for row in 0..bhu {
                    let dst = ((tu + row) * fw + lu) * 4;
                    frame.bgra[dst..dst + bwu * 4]
                        .copy_from_slice(&pixels[row * bwu * 4..(row + 1) * bwu * 4]);
                }
                SelectObject(mem, old);
            }
            let _ = DeleteObject(dib.into());
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
    }
}

/// One open "desktop duplication" of the main screen.
struct Duplicator {
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    staging: ID3D11Texture2D,
    width: u16,
    height: u16,
}

impl Duplicator {
    /// Opens the screen at desktop position (0, 0), the same one GDI grabs.
    fn open() -> anyhow::Result<Self> {
        // SAFETY: plain Direct3D/DXGI calls; every out-pointer is a local
        // Option the call fills in, and each result is checked before use.
        unsafe {
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .context("graphics device")?;
            let device = device.context("no graphics device")?;
            let context = context.context("no graphics device context")?;
            let adapter = device.cast::<IDXGIDevice>()?.GetAdapter()?;
            let mut index = 0;
            let output = loop {
                let output = adapter
                    .EnumOutputs(index)
                    .context("the main screen is not on this graphics chip")?;
                let desc = output.GetDesc()?;
                if desc.DesktopCoordinates.left == 0 && desc.DesktopCoordinates.top == 0 {
                    break output;
                }
                index += 1;
            };
            let duplication = output
                .cast::<IDXGIOutput1>()?
                .DuplicateOutput(&device)
                .context("screen duplication")?;
            let desc = duplication.GetDesc();
            if desc.Rotation != DXGI_MODE_ROTATION_IDENTITY
                && desc.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED
            {
                anyhow::bail!("the screen is rotated");
            }
            let width = u16::try_from(desc.ModeDesc.Width).context("screen width")?;
            let height = u16::try_from(desc.ModeDesc.Height).context("screen height")?;
            let texture = D3D11_TEXTURE2D_DESC {
                Width: desc.ModeDesc.Width,
                Height: desc.ModeDesc.Height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: u32::try_from(D3D11_CPU_ACCESS_READ.0).unwrap_or(0x20000),
                MiscFlags: 0,
            };
            let mut staging: Option<ID3D11Texture2D> = None;
            device
                .CreateTexture2D(&texture, None, Some(&mut staging))
                .context("copy texture")?;
            Ok(Self {
                context,
                duplication,
                staging: staging.context("no copy texture")?,
                width,
                height,
            })
        }
    }

    /// The newest screen picture, or `None` if nothing changed since the last
    /// one. An error means this duplication can't be used any more (screen
    /// mode change, desktop switch, ...): open a new one.
    fn grab(&mut self) -> anyhow::Result<Option<Frame>> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        // SAFETY: `info` and `resource` are locals the call fills in.
        let acquired = unsafe {
            self.duplication
                .AcquireNextFrame(0, &mut info, &mut resource)
        };
        match acquired {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
            Err(e) => return Err(anyhow::Error::new(e).context("next screen picture")),
        }
        let frame = self.copy(resource);
        // SAFETY: a frame was acquired above and is released exactly once.
        let _ = unsafe { self.duplication.ReleaseFrame() };
        frame.map(Some)
    }

    fn copy(&mut self, resource: Option<IDXGIResource>) -> anyhow::Result<Frame> {
        let texture = resource
            .context("no screen picture")?
            .cast::<ID3D11Texture2D>()
            .context("screen picture")?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `desc` is a local the call fills in.
        unsafe { texture.GetDesc(&mut desc) };
        if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
            || desc.Width != u32::from(self.width)
            || desc.Height != u32::from(self.height)
        {
            anyhow::bail!("screen picture format changed");
        }
        let (w, h) = (usize::from(self.width), usize::from(self.height));
        let mut bgra = vec![0u8; w * h * 4];
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: the staging texture has the same size and format as the
        // screen picture (checked above). While it is mapped, `pData` points
        // to `RowPitch` bytes per row for `h` rows, and each row holds at
        // least `w × 4` bytes, so every slice read here is inside the mapping.
        // It is unmapped before the block ends.
        unsafe {
            self.context.CopyResource(&self.staging, &texture);
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .context("read screen picture")?;
            let pitch = mapped.RowPitch as usize;
            let base = mapped.pData.cast::<u8>().cast_const();
            if !base.is_null() && pitch >= w * 4 {
                for row in 0..h {
                    let src = core::slice::from_raw_parts(base.add(row * pitch), w * 4);
                    bgra[row * w * 4..(row + 1) * w * 4].copy_from_slice(src);
                }
            }
            self.context.Unmap(&self.staging, 0);
            if base.is_null() || pitch < w * 4 {
                anyhow::bail!("screen picture could not be read");
            }
        }
        Ok(Frame {
            width: self.width,
            height: self.height,
            bgra,
        })
    }
}

/// Screen capture with the graphics chip (Windows "desktop duplication"). Only
/// changed screens are copied, and the copy is done by the graphics chip, so a
/// busy screen costs the processor less than GDI. Falls back to GDI by itself
/// whenever it can't be used (sign-in screen, some drivers, a screen mode
/// change), and tries again a little later.
#[derive(Default)]
pub struct GraphicsCapture {
    duplicator: Option<Duplicator>,
    /// The last picture without the pointer (reused while nothing changes).
    last: Option<Frame>,
    retry_at: Option<std::time::Instant>,
    last_error: Option<String>,
}

impl GraphicsCapture {
    fn note(&mut self, e: &anyhow::Error) {
        let message = format!("{e:#}");
        if self.last_error.as_deref() != Some(message.as_str()) {
            tracing::info!(error = %message, "graphics screen capture not available; using GDI");
            self.last_error = Some(message);
        }
    }

    /// Stops using the graphics chip until the next [`Self::capture`] (e.g.
    /// on the sign-in screen, where it isn't allowed).
    fn pause(&mut self) {
        self.duplicator = None;
        self.last = None;
        self.retry_at = None;
    }

    fn capture(&mut self, gdi: &mut ScreenCapture) -> anyhow::Result<Frame> {
        let now = std::time::Instant::now();
        if self.duplicator.is_none() && self.retry_at.is_none_or(|t| now >= t) {
            match Duplicator::open() {
                Ok(d) => {
                    if self.last_error.take().is_some() || self.retry_at.is_none() {
                        tracing::info!("screen capture with the graphics chip");
                    }
                    self.duplicator = Some(d);
                    self.last = None;
                }
                Err(e) => {
                    self.note(&e);
                    self.retry_at = Some(now + std::time::Duration::from_secs(5));
                }
            }
        }
        if let Some(d) = self.duplicator.as_mut() {
            match d.grab() {
                Ok(Some(frame)) => self.last = Some(frame),
                Ok(None) => {}
                Err(e) => {
                    self.note(&e);
                    self.duplicator = None;
                    self.last = None;
                    self.retry_at = Some(now + std::time::Duration::from_secs(1));
                }
            }
            if let Some(last) = &self.last {
                let mut frame = last.clone();
                draw_pointer_into(&mut frame);
                return Ok(frame);
            }
        }
        gdi.capture()
    }
}

// -------- Host service: capture and input that follow the input desktop --------

/// Screen capture for the Host **service** worker: before each grab it attaches
/// the thread to the current input desktop, so it also shows the sign-in and
/// lock screens. Falls back to a plain grab if the desktop can't be followed.
/// With `graphics` on, the normal desktop is grabbed with the graphics chip
/// ([`GraphicsCapture`]); the sign-in and lock screens always use GDI.
#[derive(Default)]
pub struct ServiceScreenCapture {
    gdi: ScreenCapture,
    graphics: Option<GraphicsCapture>,
}

impl ServiceScreenCapture {
    pub fn new(graphics: bool) -> Self {
        Self {
            gdi: ScreenCapture,
            graphics: graphics.then(GraphicsCapture::default),
        }
    }
}

impl FrameSource for ServiceScreenCapture {
    fn size(&mut self) -> (u16, u16) {
        let _ = crate::win_desktop::follow_input_desktop();
        self.gdi.size()
    }

    fn capture(&mut self) -> anyhow::Result<Frame> {
        // A desktop switch (login → desktop, UAC) is normal; keep going even if
        // this attach momentarily fails.
        let desktop = crate::win_desktop::follow_input_desktop();
        if let Err(e) = &desktop {
            tracing::debug!(error = %e, "could not follow the input desktop");
        }
        match (&mut self.graphics, desktop) {
            (Some(g), Ok(name)) if name.eq_ignore_ascii_case("Default") => g.capture(&mut self.gdi),
            (Some(g), _) => {
                g.pause();
                self.gdi.capture()
            }
            (None, _) => self.gdi.capture(),
        }
    }
}

/// Input for the Host **service** worker. Keys and clicks are performed on a
/// thread of their own that attaches to the current input desktop before each
/// event (normal desktop, lock or sign-in screen), the same way screen capture
/// does, instead of on the server's network thread.
pub struct ServiceSendInputSink {
    tx: Option<std::sync::mpsc::Sender<Input>>,
}

impl Default for ServiceSendInputSink {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<Input>();
        let spawned = std::thread::Builder::new()
            .name("cipher-desk-input".into())
            .spawn(move || service_input_loop(&rx));
        match spawned {
            Ok(_) => Self { tx: Some(tx) },
            Err(e) => {
                tracing::warn!(error = %e, "input thread did not start");
                Self { tx: None }
            }
        }
    }
}

impl InputSink for ServiceSendInputSink {
    fn send(&mut self, input: Input) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(input);
        }
    }
}

/// Performs input until the sink is dropped (the viewer disconnected).
/// Logs which desktop input goes to when it changes, and why switching failed
/// (once per distinct error), so a log shows where keys and clicks went.
fn service_input_loop(rx: &std::sync::mpsc::Receiver<Input>) {
    let mut sink = SendInputSink;
    let mut desktop: Option<String> = None;
    let mut last_error: Option<String> = None;
    for input in rx {
        match crate::win_desktop::follow_input_desktop() {
            Ok(name) => {
                last_error = None;
                if desktop.as_deref() != Some(name.as_str()) {
                    tracing::info!(desktop = %name, "input: attached to desktop");
                    desktop = Some(name);
                }
            }
            Err(e) => {
                let message = format!("{e:#}");
                if last_error.as_deref() != Some(message.as_str()) {
                    tracing::warn!(error = %message, "input: could not attach to the screen's desktop");
                    last_error = Some(message);
                }
            }
        }
        sink.send(input);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Verifies the INPUT structures we build are well-formed enough that
    // Windows accepts them (SendInput returns the number inserted). This runs
    // on the CI Windows runner. The events are harmless: a zero-distance
    // relative mouse move and a key-up for a key that was never pressed.
    #[test]
    fn send_input_accepts_our_events() {
        let mouse_move = mouse(0, 0, 0, MOUSEEVENTF_MOVE);
        assert_eq!(send(&[mouse_move]), 1, "SendInput rejected a mouse event");

        let key_up = key(0x39, KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP); // space, up
        assert_eq!(send(&[key_up]), 1, "SendInput rejected a keyboard event");
    }
}
