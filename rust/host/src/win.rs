//! Windows screen capture (GDI, or the graphics chip with DXGI desktop duplication) and input (SendInput) for Cipher Desk Host.
//!
//! This is the one module in the project that uses `unsafe`: Win32 calls have
//! no safe wrapper. Every block says why it is sound. Limits that come from
//! Windows itself: the lock screen, UAC prompts and windows of programs running
//! as administrator cannot be captured or controlled by a normal program, and
//! Ctrl+Alt+Del cannot be sent.
#![allow(unsafe_code)]

use core::ffi::c_void;
use std::sync::Arc;

use anyhow::Context as _;
use windows::core::Interface as _;
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BOX,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIDevice, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_MOVE_RECT,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
    GdiFlush, GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    CAPTUREBLT, DIB_RGB_COLORS, HDC, SRCCOPY,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcess, GetCurrentThread, GetCurrentThreadId, SetPriorityClass,
    SetThreadPriority, ABOVE_NORMAL_PRIORITY_CLASS, THREAD_PRIORITY_HIGHEST,
};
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
    GetWindowThreadProcessId, LoadCursorW, CURSORINFO, CURSOR_SHOWING, CURSOR_SUPPRESSED,
    DI_NORMAL, HCURSOR, ICONINFO, IDC_ARROW, SM_CXSCREEN, SM_CYSCREEN, SM_MOUSEPRESENT,
};

use crate::frames::{Area, Frame, FrameSource, Grab, NewPicture, NewShot, Shot};
use crate::input::{Button, Input, InputSink};
use crate::pointer::{PointerNow, PointerPicture, PointerSource};
use rdpv_media::chip::{Chip, ChipPicture, PointerImage, Screen};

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

/// Lets this program go before ordinary ones when the computer is fully busy
/// (it needs little, but needs it in time: input, pictures, answers to the
/// viewer). For the background service. True when Windows agreed.
pub fn go_before_other_programs() -> bool {
    // SAFETY: a plain Win32 call on this process's own pseudo handle.
    unsafe { SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS).is_ok() }
}

/// The same for the calling thread, among this program's own: reading the
/// screen must not wait behind other work. Harmless if Windows refuses.
pub(crate) fn hurry_this_thread() {
    // SAFETY: a plain Win32 call on this thread's own pseudo handle.
    let done = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
    if let Err(e) = done {
        tracing::debug!(error = %e, "thread priority not changed");
    }
}

/// Priority of our small jobs on the graphics chip among those of other
/// programs (-7 to 7, usually 0).
const CHIP_PRIORITY: i32 = 5;

fn screen_size() -> (i32, i32) {
    // SAFETY: GetSystemMetrics only reads system values.
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

/// Captures the main screen with GDI (works on every Windows version, also in
/// a Remote Desktop session and without a graphics driver).
#[derive(Default)]
pub struct ScreenCapture {
    /// Leaves the pointer out (the viewer draws it itself).
    no_pointer: bool,
}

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
            if blit.is_ok() && !self.no_pointer {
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

    fn pointer(&self) -> Option<Box<dyn PointerSource>> {
        Some(Box::new(ScreenPointer::default()))
    }

    fn pointer_in_picture(&mut self, shown: bool) {
        self.no_pointer = !shown;
    }
}

/// Reads the mouse pointer for a viewer that draws it itself.
#[derive(Default)]
struct ScreenPointer {
    /// Follows the input desktop (the background service: sign-in screen).
    follow: bool,
    followed: Option<std::time::Instant>,
}

/// How often [`ScreenPointer`] looks for a change of the input desktop.
const FOLLOW_EVERY: std::time::Duration = std::time::Duration::from_millis(250);

/// [`ScreenPointer`] draws the pointer on a square this large, its tip in the
/// middle.
const POINTER_CANVAS: usize = 2 * crate::pointer::LARGEST as usize;

impl PointerSource for ScreenPointer {
    fn now(&mut self) -> Option<PointerNow> {
        if self.follow && self.followed.is_none_or(|t| t.elapsed() >= FOLLOW_EVERY) {
            let _ = crate::win_desktop::follow_input_desktop();
            self.followed = Some(std::time::Instant::now());
        }
        let mut ci = CURSORINFO {
            cbSize: u32::try_from(core::mem::size_of::<CURSORINFO>()).unwrap_or(0),
            ..Default::default()
        };
        // SAFETY: `ci` is a correctly sized CURSORINFO that Windows fills in.
        if unsafe { GetCursorInfo(&mut ci) }.is_err() {
            // Another desktop is in front: follow it at once.
            self.followed = None;
            return None;
        }
        let showing = ci.flags == CURSOR_SHOWING;
        // Windows also hides the pointer where no mouse is plugged in, or
        // after a touch at the computer. The viewer's mouse needs it.
        // SAFETY: GetSystemMetrics only reads system values.
        let no_mouse = || unsafe { GetSystemMetrics(SM_MOUSEPRESENT) } == 0;
        let shape = if showing || ci.flags == CURSOR_SUPPRESSED || no_mouse() {
            if ci.hCursor.is_invalid() {
                // SAFETY: a system pointer; it is shared and never freed.
                unsafe { LoadCursorW(None, IDC_ARROW) }.ok()
            } else {
                Some(ci.hCursor)
            }
        } else {
            None
        };
        Some(PointerNow {
            x: ci.ptScreenPos.x,
            y: ci.ptScreenPos.y,
            // A name for the shape; Windows checks it wherever it is used.
            shape: shape.map(|s| s.0 as usize),
        })
    }

    fn picture(&mut self, shape: usize) -> Option<PointerPicture> {
        let size = i32::try_from(POINTER_CANVAS).ok()?;
        let on = |shade: u8| {
            on_canvas(
                size,
                size,
                // SAFETY: `dc` is the canvas's own device context.
                |dc| unsafe {
                    draw_shape(dc, HCURSOR(shape as *mut c_void), size / 2, size / 2);
                },
                |pixels| pixels.fill(shade),
            )
        };
        crate::pointer::from_black_and_white(
            &on(0)?,
            &on(255)?,
            POINTER_CANVAS,
            (POINTER_CANVAS / 2, POINTER_CANVAS / 2),
        )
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
            draw_shape(
                dc,
                ci.hCursor,
                ci.ptScreenPos.x - origin_x,
                ci.ptScreenPos.y - origin_y,
            );
        }
    }
}

/// Draws a pointer picture with its tip at `(x, y)`.
///
/// # Safety
/// `dc` must be a valid device context the caller may draw into. A pointer
/// handle Windows does not know (any more) draws nothing.
unsafe fn draw_shape(dc: HDC, shape: HCURSOR, x: i32, y: i32) {
    // SAFETY (caller + here): the handle is only drawn, not destroyed; the
    // bitmaps GetIconInfo makes are freed.
    unsafe {
        // The pointer's tip (hotspot) is at the position, not its corner.
        let mut info = ICONINFO::default();
        let (hx, hy) = if GetIconInfo(shape.into(), &mut info).is_ok() {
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
        let _ = DrawIconEx(dc, x - hx, y - hy, shape.into(), 0, 0, 0, None, DI_NORMAL);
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

/// Where the mouse pointer is and which pointer picture it shows.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PointerState {
    x: i32,
    y: i32,
    shape: usize,
}

/// The pointer now (`None`: hidden or not readable).
fn pointer_state() -> Option<PointerState> {
    let mut ci = CURSORINFO {
        cbSize: u32::try_from(core::mem::size_of::<CURSORINFO>()).unwrap_or(0),
        ..Default::default()
    };
    // SAFETY: `ci` is a correctly sized CURSORINFO that Windows fills in.
    let showing = unsafe { GetCursorInfo(&mut ci).is_ok() } && ci.flags == CURSOR_SHOWING;
    showing.then_some(PointerState {
        x: ci.ptScreenPos.x,
        y: ci.ptScreenPos.y,
        // Only compared, never used as a handle.
        shape: ci.hCursor.0 as usize,
    })
}

/// [`pointer_state`], or nothing for a viewer that draws the pointer itself.
fn pointer_unless(left_out: bool) -> Option<PointerState> {
    if left_out {
        None
    } else {
        pointer_state()
    }
}

/// The square `(left, top, width, height)` the pointer is drawn into, inside
/// a `w` × `h` picture.
fn pointer_box(p: PointerState, w: i32, h: i32) -> Option<(i32, i32, i32, i32)> {
    let bw = POINTER_BOX.min(w);
    let bh = POINTER_BOX.min(h);
    if bw <= 0 || bh <= 0 {
        return None;
    }
    let left = (p.x - POINTER_BOX / 3).clamp(0, w - bw);
    let top = (p.y - POINTER_BOX / 3).clamp(0, h - bh);
    Some((left, top, bw, bh))
}

/// [`pointer_box`] as an area of the picture.
fn pointer_area(p: PointerState, w: u16, h: u16) -> Option<crate::frames::Area> {
    let (left, top, bw, bh) = pointer_box(p, i32::from(w), i32::from(h))?;
    Some((
        usize::try_from(left).ok()?,
        usize::try_from(top).ok()?,
        usize::try_from(bw).ok()?,
        usize::try_from(bh).ok()?,
    ))
}

/// Draws the mouse pointer into a picture grabbed by the graphics chip (it
/// leaves the pointer out). Only the square around the pointer goes through
/// GDI, so this stays cheap.
fn draw_pointer_at(frame: &mut Frame, pointer: Option<PointerState>) {
    let (w, h) = (i32::from(frame.width), i32::from(frame.height));
    let Some(p) = pointer else {
        return;
    };
    let Some((left, top, bw, bh)) = pointer_box(p, w, h) else {
        return;
    };
    let (bwu, bhu) = (bw as usize, bh as usize);
    let (lu, tu, fw) = (left as usize, top as usize, usize::from(frame.width));
    on_canvas(
        bw,
        bh,
        // SAFETY: `dc` is the canvas's own device context.
        |dc| unsafe { draw_cursor(dc, left, top) },
        |pixels| {
            for row in 0..bhu {
                let src = ((tu + row) * fw + lu) * 4;
                pixels[row * bwu * 4..(row + 1) * bwu * 4]
                    .copy_from_slice(&frame.bgra[src..src + bwu * 4]);
            }
        },
    )
    .into_iter()
    .for_each(|pixels| {
        for (row, line) in pixels.chunks_exact(bwu * 4).enumerate() {
            let dst = ((tu + row) * fw + lu) * 4;
            frame.bgra[dst..dst + bwu * 4].copy_from_slice(line);
        }
    });
}

/// Lets GDI draw on a small picture in memory: `fill` prepares its pixels
/// (`w` x `h`, BGRA, rows packed), `draw` draws, and the result comes back.
fn on_canvas(
    w: i32,
    h: i32,
    draw: impl FnOnce(HDC),
    fill: impl FnOnce(&mut [u8]),
) -> Option<Vec<u8>> {
    let len = usize::try_from(w).ok()? * usize::try_from(h).ok()? * 4;
    let info = BITMAPINFO {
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
    let mut out = None;
    // SAFETY: every handle made here is checked and released before the block
    // ends. `bits` points to the DIB section's own w × h × 4 bytes (32-bit,
    // top-down, no row padding at 32 bits per pixel) and is only used while
    // the DIB exists.
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let mem = CreateCompatibleDC(Some(screen));
        let mut bits: *mut c_void = core::ptr::null_mut();
        let dib = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        if let Ok(dib) = dib {
            if !bits.is_null() {
                let old = SelectObject(mem, dib.into());
                fill(core::slice::from_raw_parts_mut(bits.cast::<u8>(), len));
                draw(mem);
                let _ = GdiFlush();
                out = Some(core::slice::from_raw_parts(bits.cast::<u8>(), len).to_vec());
                SelectObject(mem, old);
            }
            let _ = DeleteObject(dib.into());
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
    }
    out
}

/// The pointer's picture on the graphics chip, kept while its shape and its
/// place in the box around it stay the same.
struct PointerOnChip {
    image: PointerImage,
    /// Shape, the pointer's place in the box, and the box's size.
    key: (usize, i32, i32, i32, i32),
    /// Programs can change a shape without a new handle: drawn anew after
    /// [`POINTER_KEPT`].
    made: std::time::Instant,
}

const POINTER_KEPT: std::time::Duration = std::time::Duration::from_secs(1);

/// The pointer `p` as Windows draws it on black and on white, for `screen`.
fn pointer_on_chip(
    screen: &Screen,
    p: PointerState,
    (left, top, bw, bh): (i32, i32, i32, i32),
) -> Option<PointerOnChip> {
    let (x, y) = (p.x - left, p.y - top);
    let on = |shade: u8| {
        on_canvas(
            bw,
            bh,
            // SAFETY: `dc` is the canvas's own device context.
            |dc| unsafe { draw_shape(dc, HCURSOR(p.shape as *mut c_void), x, y) },
            |pixels| pixels.fill(shade),
        )
    };
    let (w, h) = (u16::try_from(bw).ok()?, u16::try_from(bh).ok()?);
    Some(PointerOnChip {
        image: screen
            .pointer_image(w, h, &on(0)?, &on(255)?)
            .map_err(|e| tracing::debug!(error = %e, "pointer picture"))
            .ok()?,
        key: (p.shape, x, y, bw, bh),
        made: std::time::Instant::now(),
    })
}

/// One open "desktop duplication" of the main screen.
struct Duplicator {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    staging: ID3D11Texture2D,
    width: u16,
    height: u16,
    /// The copy texture holds a whole picture, so only changed parts need
    /// copying into it from now on.
    staging_full: bool,
    /// How long the last [`Self::next_into`] waited for the screen to change.
    waited: std::time::Duration,
}

impl Duplicator {
    /// Opens the screen at desktop position (0, 0), the same one GDI grabs.
    fn open() -> anyhow::Result<Self> {
        // SAFETY: plain Direct3D/DXGI calls; every out-pointer is a local
        // Option the call fills in, and each result is checked before use.
        unsafe {
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            let mut open = |flags| {
                D3D11CreateDevice(
                    None::<&IDXGIAdapter>,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    flags,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            };
            // With its video engine if it has one, so pictures can go straight
            // to the encoder.
            open(D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT)
                .or_else(|_| open(D3D11_CREATE_DEVICE_BGRA_SUPPORT))
                .context("graphics device")?;
            let device = device.context("no graphics device")?;
            let context = context.context("no graphics device context")?;
            let on_dxgi = device.cast::<IDXGIDevice>()?;
            // Only a wish: a driver may refuse it.
            if let Err(e) = on_dxgi.SetGPUThreadPriority(CHIP_PRIORITY) {
                tracing::debug!(error = %e, "graphics chip priority not changed");
            }
            let adapter = on_dxgi.GetAdapter()?;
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
                device,
                context,
                duplication,
                staging: staging.context("no copy texture")?,
                width,
                height,
                staging_full: false,
                waited: std::time::Duration::ZERO,
            })
        }
    }

    /// Brings `last` up to date with the newest screen picture: `Ok(false)`
    /// if nothing changed since the last one (or only the pointer moved, as
    /// it is drawn in separately). An error means this duplication can't be
    /// used any more (screen mode change, desktop switch, ...): open a new
    /// one.
    fn grab_into(&mut self, last: &mut Option<Frame>) -> anyhow::Result<bool> {
        Ok(self.next_into(0, last)?.is_some())
    }

    /// Waits up to `wait_ms` for the screen to change, then brings `last` up
    /// to date (copying only what changed) and returns where it changed
    /// (`None` inside: unknown). `Ok(None)`: no new picture (nothing
    /// changed, or only the pointer moved; without a picture in `last` yet,
    /// a pointer-only change still copies one). An error means this
    /// duplication can't be used any more.
    fn next_into(
        &mut self,
        wait_ms: u32,
        last: &mut Option<Frame>,
    ) -> anyhow::Result<Option<Option<Vec<Area>>>> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        let waiting = std::time::Instant::now();
        // SAFETY: `info` and `resource` are locals the call fills in.
        let acquired = unsafe {
            self.duplication
                .AcquireNextFrame(wait_ms, &mut info, &mut resource)
        };
        self.waited = waiting.elapsed();
        match acquired {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
            Err(e) => return Err(anyhow::Error::new(e).context("next screen picture")),
        }
        if info.LastPresentTime != 0 {
            crate::frames::SCREEN_PICTURES
                .fetch_add(info.AccumulatedFrames, std::sync::atomic::Ordering::Relaxed);
        }
        let need_picture = last.is_none() || !self.staging_full;
        // A picture of its own only when the desktop was redrawn; otherwise
        // just the pointer moved, and the last picture is still right.
        let result = if info.LastPresentTime == 0 && !need_picture {
            Ok(None)
        } else {
            let areas = self.changed_areas(&info);
            self.copy_into(resource, last, areas.as_deref())
                .map(|()| Some(areas))
        };
        if result.is_err() {
            self.staging_full = false;
        }
        // SAFETY: a frame was acquired above and is released exactly once.
        let _ = unsafe { self.duplication.ReleaseFrame() };
        result
    }

    /// Brings `screen` up to date with the newest screen picture without
    /// waiting and without leaving the graphics chip. False: the desktop was
    /// not redrawn. The outer error means this duplication can't be used any
    /// more, the inner one that the chip can't do its part.
    fn next_on_chip(
        &mut self,
        screen: &mut Screen,
    ) -> anyhow::Result<Result<bool, rdpv_media::MediaError>> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        // SAFETY: `info` and `resource` are locals the call fills in. It never
        // waits (0 ms), so it can't keep the encoder from using the chip.
        let acquired = unsafe {
            self.duplication
                .AcquireNextFrame(0, &mut info, &mut resource)
        };
        match acquired {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(Ok(false)),
            Err(e) => return Err(anyhow::Error::new(e).context("next screen picture")),
        }
        if info.LastPresentTime != 0 {
            crate::frames::SCREEN_PICTURES
                .fetch_add(info.AccumulatedFrames, std::sync::atomic::Ordering::Relaxed);
        }
        let result = if info.LastPresentTime == 0 && screen.filled() {
            // Only the pointer moved.
            Ok(Ok(false))
        } else {
            resource
                .context("no screen picture")
                .and_then(|r| r.cast::<ID3D11Texture2D>().context("screen picture"))
                .map(|texture| screen.copy_from(&texture).map(|()| true))
        };
        // SAFETY: a frame was acquired above and is released exactly once.
        let _ = unsafe { self.duplication.ReleaseFrame() };
        result
    }

    /// Where the acquired picture changed: moved parts (where they came
    /// from and where they went) and redrawn parts. `None` if Windows didn't
    /// say; then the whole picture is compared.
    fn changed_areas(&self, info: &DXGI_OUTDUPL_FRAME_INFO) -> Option<Vec<Area>> {
        let size = usize::try_from(info.TotalMetadataBufferSize).ok()?;
        if size == 0 {
            return None;
        }
        let (w, h) = (i32::from(self.width), i32::from(self.height));
        let mut areas = Vec::new();

        let move_size = core::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>();
        let mut moves = vec![DXGI_OUTDUPL_MOVE_RECT::default(); size / move_size + 1];
        let mut used = 0u32;
        let bytes = u32::try_from(moves.len() * move_size).ok()?;
        // SAFETY: `moves` is a local buffer of the byte size passed; Windows
        // writes at most that many bytes and says how many in `used`.
        let read = unsafe {
            self.duplication
                .GetFrameMoveRects(bytes, moves.as_mut_ptr(), &mut used)
        };
        read.ok()?;
        let count = (usize::try_from(used).ok()? / move_size).min(moves.len());
        for m in &moves[..count] {
            let d = m.DestinationRect;
            areas.extend(screen_area(d.left, d.top, d.right, d.bottom, w, h));
            let (sx, sy) = (m.SourcePoint.x, m.SourcePoint.y);
            areas.extend(screen_area(
                sx,
                sy,
                sx.saturating_add(d.right - d.left),
                sy.saturating_add(d.bottom - d.top),
                w,
                h,
            ));
        }

        let rect_size = core::mem::size_of::<RECT>();
        let mut dirty = vec![RECT::default(); size / rect_size + 1];
        let mut used = 0u32;
        let bytes = u32::try_from(dirty.len() * rect_size).ok()?;
        // SAFETY: as above, for the redrawn rectangles.
        let read = unsafe {
            self.duplication
                .GetFrameDirtyRects(bytes, dirty.as_mut_ptr(), &mut used)
        };
        read.ok()?;
        let count = (usize::try_from(used).ok()? / rect_size).min(dirty.len());
        for r in &dirty[..count] {
            areas.extend(screen_area(r.left, r.top, r.right, r.bottom, w, h));
        }
        Some(areas)
    }

    /// Copies the acquired picture into `last`. When `last` already holds
    /// the previous picture, only `areas` (where Windows said the screen
    /// changed) are copied, on the graphics chip and then into memory; else
    /// the whole picture, into `last`'s own memory when the size still fits.
    /// Copying the whole 2560 x 1440 screen (15 MB) for every picture was
    /// the slowest part of video on a busy PC.
    fn copy_into(
        &mut self,
        resource: Option<IDXGIResource>,
        last: &mut Option<Frame>,
        areas: Option<&[Area]>,
    ) -> anyhow::Result<()> {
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
        let len = w * h * 4;
        let fits = last.as_ref().is_some_and(|f| {
            f.width == self.width && f.height == self.height && f.bgra.len() == len
        });
        let parts = if fits && self.staging_full {
            areas
        } else {
            None
        };
        if !fits {
            if let Some(old) = last.take() {
                crate::frames::recycle(old);
            }
            *last = Some(Frame {
                width: self.width,
                height: self.height,
                bgra: crate::frames::take_buffer(len),
            });
        }
        let Some(frame) = last.as_mut() else {
            anyhow::bail!("no picture to copy into");
        };
        if parts.is_some_and(<[Area]>::is_empty) {
            return Ok(());
        }
        let boxes: Vec<Area> = parts
            .map(|p| {
                p.iter()
                    .copied()
                    .filter(|&(x, y, aw, ah)| aw > 0 && ah > 0 && x + aw <= w && y + ah <= h)
                    .collect()
            })
            .unwrap_or_default();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: the staging texture has the same size and format as the
        // screen picture (checked above), and every box lies inside it
        // (filtered above). While it is mapped, `pData` points to `RowPitch`
        // bytes per row for `h` rows, and each row holds at least `w × 4`
        // bytes, so every slice read here is inside the mapping; every
        // slice written lies inside `frame`, which is `w × h × 4` bytes. It
        // is unmapped before the block ends.
        unsafe {
            if parts.is_some() {
                for &(x, y, aw, ah) in &boxes {
                    let b = D3D11_BOX {
                        left: x as u32,
                        top: y as u32,
                        front: 0,
                        right: (x + aw) as u32,
                        bottom: (y + ah) as u32,
                        back: 1,
                    };
                    self.context.CopySubresourceRegion(
                        &self.staging,
                        0,
                        x as u32,
                        y as u32,
                        0,
                        &texture,
                        0,
                        Some(&b),
                    );
                }
            } else {
                self.context.CopyResource(&self.staging, &texture);
            }
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .context("read screen picture")?;
            let pitch = mapped.RowPitch as usize;
            let base = mapped.pData.cast::<u8>().cast_const();
            let readable = !base.is_null() && pitch >= w * 4;
            if readable {
                if parts.is_some() {
                    for &(x, y, aw, ah) in &boxes {
                        for row in y..y + ah {
                            let src =
                                core::slice::from_raw_parts(base.add(row * pitch + x * 4), aw * 4);
                            let d = (row * w + x) * 4;
                            frame.bgra[d..d + aw * 4].copy_from_slice(src);
                        }
                    }
                } else {
                    for row in 0..h {
                        let src = core::slice::from_raw_parts(base.add(row * pitch), w * 4);
                        frame.bgra[row * w * 4..(row + 1) * w * 4].copy_from_slice(src);
                    }
                }
            }
            self.context.Unmap(&self.staging, 0);
            if !readable {
                anyhow::bail!("screen picture could not be read");
            }
        }
        self.staging_full = true;
        Ok(())
    }
}

/// A screen rectangle from Windows (`left, top, right, bottom`), kept inside
/// a `w` × `h` screen. `None` if nothing of it is on screen.
fn screen_area(left: i32, top: i32, right: i32, bottom: i32, w: i32, h: i32) -> Option<Area> {
    let (l, t) = (left.clamp(0, w), top.clamp(0, h));
    let (r, b) = (right.clamp(0, w), bottom.clamp(0, h));
    if r <= l || b <= t {
        return None;
    }
    Some((
        usize::try_from(l).ok()?,
        usize::try_from(t).ok()?,
        usize::try_from(r - l).ok()?,
        usize::try_from(b - t).ok()?,
    ))
}

/// How long one smoother-capture grab waits for the screen to change.
const SMOOTH_WAIT_MS: u32 = 50;

/// How often the smoother capture still compares the whole picture, in case
/// Windows left something out of what it said changed.
const SMOOTH_FULL_CHECK: std::time::Duration = std::time::Duration::from_secs(2);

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
    /// Smoother capture: the pointer drawn into the last picture sent.
    pointer: Option<PointerState>,
    /// Smoother capture: when to compare the whole picture next.
    full_check_at: Option<std::time::Instant>,
    /// Pictures that stay on the graphics chip (see [`Self::next_on_chip`]):
    /// the duplication's chip, ready for that work ...
    chip: Option<Arc<Chip>>,
    /// ... and the desktop on it. While this is there, `last` is not.
    on_chip: Option<Screen>,
    pointer_on_chip: Option<PointerOnChip>,
    /// The chip can't do that work: not tried again.
    chip_failed: bool,
    /// Leaves the pointer out (the viewer draws it itself).
    no_pointer: bool,
}

/// How often [`GraphicsCapture::next_on_chip`] looks for a change.
const CHIP_LOOK_EVERY: std::time::Duration = std::time::Duration::from_millis(2);

impl GraphicsCapture {
    fn note(&mut self, e: &anyhow::Error) {
        let message = format!("{e:#}");
        if self.last_error.as_deref() != Some(message.as_str()) {
            tracing::info!(error = %message, "graphics screen capture not available; using GDI");
            self.last_error = Some(message);
        }
    }

    /// Closes the duplication and forgets everything made from it.
    fn close(&mut self) {
        self.duplicator = None;
        self.last = None;
        self.chip = None;
        self.on_chip = None;
        self.pointer_on_chip = None;
    }

    /// Brings the desktop back into memory if it is only on the graphics
    /// chip: the usual ways to capture continue from there.
    fn leave_chip(&mut self) {
        let Some(screen) = self.on_chip.take() else {
            return;
        };
        self.last = None;
        if let Some(d) = self.duplicator.as_mut() {
            d.staging_full = false;
            if screen.filled() {
                self.last = screen.pixels().ok().map(|bgra| Frame {
                    width: d.width,
                    height: d.height,
                    bgra,
                });
            }
        }
    }

    /// The desktop on the graphics chip, brought there if it is in memory.
    /// `None` when the chip can't be used that way.
    fn enter_chip(&mut self) -> Option<()> {
        if self.on_chip.is_some() {
            return Some(());
        }
        let d = self.duplicator.as_ref().filter(|_| !self.chip_failed)?;
        let start = || {
            let chip = match &self.chip {
                Some(chip) => Arc::clone(chip),
                None => Chip::new(&d.device, &d.context)?,
            };
            let mut screen = Screen::new(&chip, d.width, d.height)?;
            if let Some(last) = &self.last {
                screen.upload(&last.bgra)?;
            }
            Ok::<_, rdpv_media::MediaError>((chip, screen))
        };
        match start() {
            Ok((chip, screen)) => {
                self.chip = Some(chip);
                self.on_chip = Some(screen);
                if let Some(last) = self.last.take() {
                    crate::frames::recycle(last);
                }
                Some(())
            }
            Err(e) => {
                self.chip_trouble(&e);
                None
            }
        }
    }

    fn chip_trouble(&mut self, e: &rdpv_media::MediaError) {
        tracing::info!(error = %e, "screen pictures can't stay on the graphics chip; they come through memory");
        self.chip_failed = true;
    }

    /// The desktop with the pointer now, as a picture on the chip.
    fn chip_picture(
        &mut self,
        pointer: Option<PointerState>,
    ) -> Result<ChipPicture, rdpv_media::MediaError> {
        let (Some(screen), Some(d)) = (self.on_chip.as_mut(), self.duplicator.as_ref()) else {
            return Err(rdpv_media::MediaError::Unavailable);
        };
        let place =
            pointer.and_then(|p| Some((p, pointer_box(p, d.width.into(), d.height.into())?)));
        let Some((p, (left, top, bw, bh))) = place else {
            return screen.picture(None);
        };
        let key = (p.shape, p.x - left, p.y - top, bw, bh);
        let kept = self
            .pointer_on_chip
            .as_ref()
            .is_some_and(|c| c.key == key && c.made.elapsed() < POINTER_KEPT);
        if !kept {
            self.pointer_on_chip = pointer_on_chip(screen, p, (left, top, bw, bh));
        }
        let image = self.pointer_on_chip.as_ref();
        screen.picture(image.map(|c| (&c.image, left, top)))
    }

    /// [`FrameSource::next_shot`] with pictures that stay on the graphics
    /// chip. `Ok(None)` inside: nothing changed. `None`: this can't be done
    /// (now); the picture has to come the usual way.
    fn next_on_chip(&mut self, wait: Option<std::time::Duration>) -> Option<Option<NewShot>> {
        let started = std::time::Instant::now();
        let until = started + wait.unwrap_or_default();
        self.open_if_due(started);
        self.enter_chip()?;
        loop {
            let looked = std::time::Instant::now();
            let (d, screen) = (self.duplicator.as_mut()?, self.on_chip.as_mut()?);
            let new = match d.next_on_chip(screen) {
                Ok(Ok(new)) => new,
                Ok(Err(e)) => {
                    self.chip_trouble(&e);
                    return None;
                }
                Err(e) => {
                    self.note(&e);
                    self.close();
                    self.pointer = None;
                    self.retry_at = Some(looked + std::time::Duration::from_secs(1));
                    return None;
                }
            };
            if !screen.filled() {
                // No picture from the graphics chip yet.
                return None;
            }
            let pointer = pointer_unless(self.no_pointer);
            if new || wait.is_none() || pointer != self.pointer {
                match self.chip_picture(pointer) {
                    Ok(picture) => {
                        self.pointer = pointer;
                        return Some(Some(NewShot {
                            shot: Shot::Chip(picture),
                            took: looked.elapsed(),
                        }));
                    }
                    Err(e) => {
                        self.chip_trouble(&e);
                        return None;
                    }
                }
            }
            if looked >= until {
                return Some(None);
            }
            std::thread::sleep(CHIP_LOOK_EVERY);
        }
    }

    /// Stops using the graphics chip until the next [`Self::capture`] (e.g.
    /// on the sign-in screen, where it isn't allowed).
    fn pause(&mut self) {
        self.close();
        self.retry_at = None;
        self.pointer = None;
        self.full_check_at = None;
    }

    /// Opens the duplication if it isn't open and it's time to (re)try.
    fn open_if_due(&mut self, now: std::time::Instant) {
        if self.duplicator.is_none() && self.retry_at.is_none_or(|t| now >= t) {
            match Duplicator::open() {
                Ok(d) => {
                    if self.last_error.take().is_some() || self.retry_at.is_none() {
                        tracing::info!("screen capture with the graphics chip");
                    }
                    self.close();
                    self.duplicator = Some(d);
                }
                Err(e) => {
                    self.note(&e);
                    self.retry_at = Some(now + std::time::Duration::from_secs(5));
                }
            }
        }
    }

    fn capture(&mut self, gdi: &mut ScreenCapture) -> anyhow::Result<Frame> {
        let now = std::time::Instant::now();
        self.leave_chip();
        self.open_if_due(now);
        if let Some(d) = self.duplicator.as_mut() {
            if let Err(e) = d.grab_into(&mut self.last) {
                self.note(&e);
                self.close();
                self.retry_at = Some(now + std::time::Duration::from_secs(1));
            }
            if let Some(last) = &self.last {
                let mut frame = last.reuse_copy();
                self.pointer = pointer_unless(self.no_pointer);
                draw_pointer_at(&mut frame, self.pointer);
                return Ok(frame);
            }
        }
        gdi.capture()
    }

    /// [`FrameSource::capture_new`]: Windows wakes this up as soon as the
    /// screen changes. Falls back to GDI (straight away) like
    /// [`Self::capture`].
    fn capture_new(
        &mut self,
        gdi: &mut ScreenCapture,
        wait: std::time::Duration,
    ) -> anyhow::Result<Option<NewPicture>> {
        let until = std::time::Instant::now() + wait;
        self.leave_chip();
        loop {
            let started = std::time::Instant::now();
            self.open_if_due(started);
            let Some(d) = self.duplicator.as_mut() else {
                return gdi.capture_new(wait);
            };
            let left = until.saturating_duration_since(started);
            let left_ms = u32::try_from(left.as_millis()).unwrap_or(u32::MAX);
            let new = match d.next_into(left_ms, &mut self.last) {
                Ok(areas) => areas.is_some(),
                Err(e) => {
                    self.note(&e);
                    self.close();
                    self.pointer = None;
                    self.retry_at = Some(started + std::time::Duration::from_secs(1));
                    return gdi.capture_new(wait);
                }
            };
            let waited = d.waited;
            let Some(last) = &self.last else {
                // No picture from the graphics chip yet.
                return gdi.capture_new(wait);
            };
            let pointer = pointer_unless(self.no_pointer);
            if new || pointer != self.pointer {
                let mut frame = last.reuse_copy();
                draw_pointer_at(&mut frame, pointer);
                self.pointer = pointer;
                return Ok(Some(NewPicture {
                    frame,
                    took: started.elapsed().saturating_sub(waited),
                }));
            }
            // Time is up, or Windows woke us for something that doesn't show.
            if left_ms == 0 {
                return Ok(None);
            }
        }
    }

    /// Smoother capture: waits for Windows to report a change instead of
    /// grabbing on a timer, and passes on where the screen changed so only
    /// those parts are compared. Says "unchanged" when neither the picture
    /// nor the pointer changed. Every [`SMOOTH_FULL_CHECK`] the whole picture
    /// is compared anyway. Falls back to GDI (whole picture) like
    /// [`Self::capture`].
    fn grab_smooth(&mut self, gdi: &mut ScreenCapture) -> anyhow::Result<Grab> {
        let now = std::time::Instant::now();
        self.leave_chip();
        self.open_if_due(now);
        let Some(d) = self.duplicator.as_mut() else {
            self.pointer = None;
            self.full_check_at = None;
            return Ok(Grab::Changed {
                frame: gdi.capture()?,
                areas: None,
            });
        };
        let mut areas = match d.next_into(SMOOTH_WAIT_MS, &mut self.last) {
            Ok(Some(areas)) => areas,
            Ok(None) => Some(Vec::new()),
            Err(e) => {
                self.note(&e);
                self.close();
                self.pointer = None;
                self.full_check_at = None;
                self.retry_at = Some(now + std::time::Duration::from_secs(1));
                return Ok(Grab::Changed {
                    frame: gdi.capture()?,
                    areas: None,
                });
            }
        };
        let Some(last) = &self.last else {
            // No picture from the graphics chip yet.
            return Ok(Grab::Changed {
                frame: gdi.capture()?,
                areas: None,
            });
        };
        let pointer = pointer_unless(self.no_pointer);
        let full_check = self.full_check_at.is_none_or(|t| now >= t);
        let nothing_new = areas.as_ref().is_some_and(Vec::is_empty);
        if nothing_new && pointer == self.pointer && !full_check {
            return Ok(Grab::Unchanged);
        }
        if full_check {
            areas = None;
            self.full_check_at = Some(now + SMOOTH_FULL_CHECK);
        } else if let Some(areas) = areas.as_mut() {
            // Where the pointer was and where it is now.
            for p in [self.pointer, pointer].into_iter().flatten() {
                areas.extend(pointer_area(p, last.width, last.height));
            }
        }
        let mut frame = last.reuse_copy();
        draw_pointer_at(&mut frame, pointer);
        self.pointer = pointer;
        Ok(Grab::Changed { frame, areas })
    }
}

// -------- Host service: capture and input that follow the input desktop --------

/// Screen capture for the Host **service** worker: before each grab it attaches
/// the thread to the current input desktop, so it also shows the sign-in and
/// lock screens. Falls back to a plain grab if the desktop can't be followed.
/// With `graphics` on, the normal desktop is grabbed with the graphics chip
/// ([`GraphicsCapture`]); the sign-in and lock screens always use GDI.
/// With `smooth` on as well, the graphics chip is used the smoother way
/// ([`GraphicsCapture::grab_smooth`]).
#[derive(Default)]
pub struct ServiceScreenCapture {
    gdi: ScreenCapture,
    graphics: Option<GraphicsCapture>,
    smooth: bool,
}

impl ServiceScreenCapture {
    pub fn new(graphics: bool, smooth: bool) -> Self {
        Self {
            gdi: ScreenCapture::default(),
            graphics: graphics.then(GraphicsCapture::default),
            smooth: graphics && smooth,
        }
    }
}

impl FrameSource for ServiceScreenCapture {
    fn size(&mut self) -> (u16, u16) {
        let _ = crate::win_desktop::follow_input_desktop();
        self.gdi.size()
    }

    fn release(&mut self) {
        if let Some(g) = self.graphics.as_mut() {
            g.pause();
        }
    }

    fn pointer(&self) -> Option<Box<dyn PointerSource>> {
        Some(Box::new(ScreenPointer {
            follow: true,
            followed: None,
        }))
    }

    fn pointer_in_picture(&mut self, shown: bool) {
        self.gdi.pointer_in_picture(shown);
        if let Some(g) = self.graphics.as_mut() {
            g.no_pointer = !shown;
        }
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

    fn capture_new(&mut self, wait: std::time::Duration) -> anyhow::Result<Option<NewPicture>> {
        let desktop = crate::win_desktop::follow_input_desktop();
        if let Err(e) = &desktop {
            tracing::debug!(error = %e, "could not follow the input desktop");
        }
        match (&mut self.graphics, desktop) {
            (Some(g), Ok(name)) if name.eq_ignore_ascii_case("Default") => {
                g.capture_new(&mut self.gdi, wait)
            }
            (Some(g), _) => {
                g.pause();
                self.gdi.capture_new(wait)
            }
            (None, _) => self.gdi.capture_new(wait),
        }
    }

    fn next_shot(
        &mut self,
        wait: Option<std::time::Duration>,
        on_chip: bool,
    ) -> anyhow::Result<Option<NewShot>> {
        if on_chip {
            if let Some(g) = self.graphics.as_mut() {
                let desktop = crate::win_desktop::follow_input_desktop();
                if desktop.is_ok_and(|name| name.eq_ignore_ascii_case("Default")) {
                    if let Some(shot) = g.next_on_chip(wait) {
                        return Ok(shot);
                    }
                }
            }
        }
        if let Some(wait) = wait {
            return Ok(self.capture_new(wait)?.map(|new| NewShot {
                shot: Shot::Memory(new.frame),
                took: new.took,
            }));
        }
        let started = std::time::Instant::now();
        let frame = self.capture()?;
        Ok(Some(NewShot {
            shot: Shot::Memory(frame),
            took: started.elapsed(),
        }))
    }

    fn grab(&mut self) -> anyhow::Result<Grab> {
        if !self.smooth {
            return Ok(Grab::Changed {
                frame: self.capture()?,
                areas: None,
            });
        }
        let desktop = crate::win_desktop::follow_input_desktop();
        if let Err(e) = &desktop {
            tracing::debug!(error = %e, "could not follow the input desktop");
        }
        match (&mut self.graphics, desktop) {
            (Some(g), Ok(name)) if name.eq_ignore_ascii_case("Default") => {
                g.grab_smooth(&mut self.gdi)
            }
            (Some(g), _) => {
                g.pause();
                Ok(Grab::Changed {
                    frame: self.gdi.capture()?,
                    areas: None,
                })
            }
            (None, _) => Ok(Grab::Changed {
                frame: self.gdi.capture()?,
                areas: None,
            }),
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
    // Movements without a button held go in smooth steps (see `glide`).
    let mut glide = crate::glide::Glide::default();
    let mut held = [false; 3];
    let mut told = false;
    loop {
        let input = if glide.going() {
            match rx.try_recv() {
                Ok(input) => input,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    std::thread::sleep(crate::glide::STEP);
                    if let Some((x, y)) = glide.step(std::time::Instant::now()) {
                        sink.send(Input::MoveTo { x, y });
                    }
                    continue;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(input) => input,
                Err(_) => return,
            }
        };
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
        match input {
            Input::MoveTo { x, y } if held == [false; 3] => {
                if let Some((x, y)) = glide.moved(x, y, std::time::Instant::now()) {
                    sink.send(Input::MoveTo { x, y });
                } else if !std::mem::replace(&mut told, true) {
                    tracing::info!("input: mouse movements go in smooth steps");
                }
                continue;
            }
            // A drag keeps its exact path.
            Input::MoveTo { x, y } => {
                glide.jump(x, y);
            }
            // Anything else happens exactly where the pointer belongs.
            _ => {
                if let Some((x, y)) = glide.finish() {
                    sink.send(Input::MoveTo { x, y });
                }
                if let Input::Button { button, down } = input {
                    held[button as usize] = down;
                }
            }
        }
        sink.send(input);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrow_becomes_a_picture() {
        // SAFETY: a system pointer; it is shared and never freed.
        let arrow = unsafe { LoadCursorW(None, IDC_ARROW) }.map(|c| c.0 as usize);
        let picture = arrow
            .ok()
            .and_then(|a| ScreenPointer::default().picture(a))
            .unwrap_or_else(|| panic!("no picture"));
        assert!(picture.width >= 8 && picture.height >= 12, "{picture:?}");
        assert!(picture.hot_x < 8 && picture.hot_y < 8, "{picture:?}");
        assert!(picture.bgra.chunks_exact(4).any(|p| p[3] == 255));
    }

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
