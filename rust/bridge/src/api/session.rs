//! Remote desktop sessions for the UI (Stage 4).
//!
//! [`RdpSession::start`] runs the connection on a worker thread and streams
//! [`SessionUpdate`]s to Flutter. The [`RdpSession`] handle sends input,
//! answers the certificate prompt and disconnects.
//!
//! Stage 8: if the network drops during a session, the worker reconnects
//! automatically (up to 3 tries, 2 s / 5 s / 10 s apart) to the same computer,
//! which must present the same trusted certificate. It never retries after a
//! password, account or certificate problem (SA-8).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use rdpv_core::clipboard::ClipboardPolicy;
use rdpv_core::input::{parse_endpoint, parse_username};
use rdpv_core::pins::PinStore;
use rdpv_core::policy::{ClipboardDirection, SecurityDefaults};
use rdpv_core::secret::SecretString;
use rdpv_core::session::{
    connect, ConnectFailure, ConnectParams, InputEvent, PlaceWish, PointerButton, PointerShape,
    Region, ScreenPixels, Session, SessionEvent,
};
use rdpv_core::status::ConnectionError;
use rdpv_core::vnc::{connect_vnc, VncParams, VncSession};
use rdpv_core::wire::Wake;

use crate::api::errors::{error_info, ErrorInfo};
use crate::frb_generated::StreamSink;

/// What kind of [`SessionUpdate`] this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateKind {
    /// Status text for the status indicator (`label`, `connected`).
    Status,
    /// First connection to this computer: ask the user to compare and approve
    /// `fingerprint`. Nothing has been sent to the computer.
    CertificateApproval,
    /// The certificate changed since it was approved (`pinned`, `fingerprint` =
    /// presented). The connection was blocked and nothing was sent.
    CertificateChanged,
    /// The desktop size (`width`, `height`), before the first frame and after resizes.
    Resized,
    /// Changed pixels: `rgba` rows for the rectangle (`x`, `y`, `width`, `height`).
    Frame,
    /// The session ended. `error` is `None` when the user disconnected.
    Ended,
    /// Text copied on the remote computer (`text`), for this device's clipboard.
    RemoteClipboard,
    /// Text copied on the remote computer was larger than allowed and was dropped.
    RemoteClipboardTooLarge,
    /// A file sent by the remote finished arriving (`text` = its name).
    FileReceived,
    /// Files copied on the remote started arriving; `text` says how many and
    /// how big (e.g. "3 files, 1.2 GB"). Also sent while they arrive, with
    /// `label` = "progress", `x` = percent done and `text` = "12.0 MB of 1.2 GB".
    FilesIncoming,
    /// The network dropped; reconnect attempt `x` of `y` is under way (`label`).
    /// Input is ignored until `Status` with `connected` arrives again.
    Reconnecting,
    /// A copy of incoming files was cancelled from this side (the partial
    /// file was removed; anything already fully received was kept).
    FilesCancelled,
    /// Changed pixels like `Frame`, still in the video's own colours: `rgba`
    /// holds them as described in `rust/core/src/planes.rs`. Only sent when
    /// the session was started with `chip_colours`.
    VideoFrame,
    /// The remote mouse pointer's shape: `rgba` (`width` x `height`, not
    /// premultiplied) with its tip at `x`, `y`. Without `rgba`: `label`
    /// "hidden", or "usual" for this device's own arrow.
    Pointer,
    /// The remote computer moved its mouse pointer to `x`, `y`.
    PointerAt,
    /// Share screen: the computer has an older Cipher Desk than this device;
    /// `text` = its version, if it said so.
    OlderHost,
    /// Share screen: another device is connected to this computer. Ask the user
    /// whether to take over or to watch, then call
    /// [`RdpSession::approve_certificate`] with the answer, or
    /// [`RdpSession::watch`]. With `label` "no-watching" that was tried, and
    /// isn't possible now; with "declined" the other device's user was asked
    /// and kept control.
    InUse,
    /// Share screen: this device only watches since the last `Status` with
    /// `connected`; what it sends goes nowhere.
    Watching,
    /// Share screen: another device wants to take control. Ask the user, and
    /// call [`RdpSession::approve_certificate`] with the answer within 30
    /// seconds. With `label` "over" the question is no longer open.
    ControlAsked,
    /// Share screen: the computer lets this device play its sound
    /// (`connected`), or no longer. It starts with [`RdpSession::set_sound`].
    SoundOffered,
}

/// Something the UI should show. Only the fields named for its `kind` are set.
#[derive(Debug, Clone)]
pub struct SessionUpdate {
    pub kind: UpdateKind,
    pub label: Option<String>,
    pub connected: bool,
    pub fingerprint: Option<String>,
    pub pinned: Option<String>,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub rgba: Vec<u8>,
    /// For `Frame` and `VideoFrame`: another part of the same picture follows;
    /// they are to be shown together.
    pub more: bool,
    pub error: Option<ErrorInfo>,
    pub text: Option<String>,
}

impl SessionUpdate {
    fn new(kind: UpdateKind) -> Self {
        Self {
            kind,
            label: None,
            connected: false,
            fingerprint: None,
            pinned: None,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            rgba: Vec::new(),
            more: false,
            error: None,
            text: None,
        }
    }

    fn remote_clipboard(text: String) -> Self {
        Self {
            text: Some(text),
            ..Self::new(UpdateKind::RemoteClipboard)
        }
    }

    /// `text` is the file name, `label` the full path it was saved to (so
    /// the UI can put the file on this device's clipboard).
    fn file_received(name: String, path: String) -> Self {
        Self {
            text: Some(name),
            label: Some(path),
            ..Self::new(UpdateKind::FileReceived)
        }
    }

    fn pointer(shape: PointerShape) -> Self {
        let new = Self::new(UpdateKind::Pointer);
        match shape {
            PointerShape::Hidden => Self {
                label: Some("hidden".to_owned()),
                ..new
            },
            PointerShape::Usual => Self {
                label: Some("usual".to_owned()),
                ..new
            },
            PointerShape::Picture {
                width,
                height,
                hot_x,
                hot_y,
                rgba,
            } => Self {
                x: hot_x,
                y: hot_y,
                width,
                height,
                rgba,
                ..new
            },
        }
    }

    fn status(label: &str, connected: bool) -> Self {
        Self {
            label: Some(label.to_owned()),
            connected,
            ..Self::new(UpdateKind::Status)
        }
    }

    /// The "Smooth" level's state for the status line: a `Status` update with
    /// only `text` set (no `label`; it does not change the connection state).
    fn video_note(text: String) -> Self {
        Self {
            text: Some(text),
            ..Self::new(UpdateKind::Status)
        }
    }

    fn reconnecting(attempt: u8, max: u8) -> Self {
        Self {
            label: Some(format!(
                "Connection lost. Reconnecting ({attempt} of {max})…"
            )),
            x: u16::from(attempt),
            y: u16::from(max),
            ..Self::new(UpdateKind::Reconnecting)
        }
    }

    fn approval(fingerprint: String) -> Self {
        Self {
            fingerprint: Some(fingerprint),
            ..Self::new(UpdateKind::CertificateApproval)
        }
    }

    fn changed(pinned: String, presented: String) -> Self {
        Self {
            pinned: Some(pinned),
            fingerprint: Some(presented),
            ..Self::new(UpdateKind::CertificateChanged)
        }
    }

    fn resized(width: u16, height: u16) -> Self {
        Self {
            width,
            height,
            ..Self::new(UpdateKind::Resized)
        }
    }

    fn frame(r: Region, rgba: Vec<u8>) -> Self {
        Self {
            x: r.left,
            y: r.top,
            width: r.right.saturating_sub(r.left).saturating_add(1),
            height: r.bottom.saturating_sub(r.top).saturating_add(1),
            rgba,
            ..Self::new(UpdateKind::Frame)
        }
    }

    /// `pixels` of `r`: in the video's own colours when they are a video
    /// picture and the graphics chip makes the screen colours
    /// (`chip_colours`), else as finished screen colours.
    fn picture(r: Region, pixels: ScreenPixels, chip_colours: bool) -> Self {
        match chip_colours.then(|| pixels.planes()).flatten() {
            Some(planes) => Self {
                kind: UpdateKind::VideoFrame,
                ..Self::frame(r, planes)
            },
            None => Self::frame(r, pixels.into_rgba()),
        }
    }

    fn ended(error: Option<ConnectionError>) -> Self {
        Self {
            error: error.map(error_info),
            ..Self::new(UpdateKind::Ended)
        }
    }
}

enum Command {
    /// Input, and when it was made.
    Input(Vec<InputEvent>, std::time::Instant),
    OfferClipboard(String),
    SendFiles(Vec<String>),
    CancelIncomingFiles,
    ApproveCertificate(bool),
    Watch,
    TakeControl,
    /// The switch for the sound was used ([`RdpSession::set_sound`]).
    Sound,
    /// End the session: `None` = the user disconnected; otherwise the reason
    /// shown (e.g. the Android background grace period ended).
    Disconnect(Option<ConnectionError>),
}

/// Handle to a session. Create it with [`RdpSession::create`], then call
/// [`RdpSession::start`] to connect and receive updates.
pub struct RdpSession {
    tx: Sender<Command>,
    rx: std::sync::Mutex<Option<Receiver<Command>>>,
    /// Input goes out at once, whatever the session waits for.
    wake: Wake,
    /// The user wants to hear the shared computer; also after reconnects.
    sound: std::sync::Arc<AtomicBool>,
}

impl RdpSession {
    /// Creates a handle (no connection yet).
    #[flutter_rust_bridge::frb(sync)]
    pub fn create() -> RdpSession {
        let (tx, rx) = mpsc::channel();
        RdpSession {
            tx,
            rx: std::sync::Mutex::new(Some(rx)),
            wake: Wake::default(),
            sound: std::sync::Arc::default(),
        }
    }

    /// Connects on a worker thread; updates arrive on `sink` (a Dart stream).
    /// The password is used for this connection only and never stored here.
    /// `pins_path` is the certificate pin file in the app's private data folder.
    /// Can be called once per handle. `chip_colours`: the UI's graphics chip
    /// turns video pictures into screen colours ([`UpdateKind::VideoFrame`]).
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &self,
        host: String,
        port: u16,
        username: String,
        password: String,
        width: u16,
        height: u16,
        pins_path: String,
        clipboard_direction: ClipboardMode,
        download_dir: String,
        idle_minutes: u32,
        quality: PictureQuality,
        share_screen: bool,
        auth_code: String,
        chip_colours: bool,
        sink: StreamSink<SessionUpdate>,
    ) {
        let target = Target {
            host,
            port,
            username,
            width,
            height,
            pins_path,
            clipboard: clipboard_direction,
            receive_dir: download_dir,
            idle_minutes,
            vnc: false,
            quality,
            share_screen,
            auth_code,
            chip_colours,
        };
        self.spawn(target, Some(SecretString::new(password)), None, sink);
    }

    /// Like [`RdpSession::start`], but reads the saved password from the OS
    /// vault inside Rust, so it never passes through the UI (Windows, Linux).
    /// The caller must have confirmed the user's identity first (S5).
    #[allow(clippy::too_many_arguments)]
    pub fn start_with_saved_password(
        &self,
        connection_id: String,
        host: String,
        port: u16,
        username: String,
        width: u16,
        height: u16,
        pins_path: String,
        clipboard_direction: ClipboardMode,
        download_dir: String,
        idle_minutes: u32,
        quality: PictureQuality,
        share_screen: bool,
        auth_code: String,
        chip_colours: bool,
        sink: StreamSink<SessionUpdate>,
    ) {
        let target = Target {
            host,
            port,
            username,
            width,
            height,
            pins_path,
            clipboard: clipboard_direction,
            receive_dir: download_dir,
            idle_minutes,
            vnc: false,
            quality,
            share_screen,
            auth_code,
            chip_colours,
        };
        self.spawn(target, None, Some(connection_id), sink);
    }

    /// Connects with the VNC method (no username; no clipboard or certificate).
    /// Only addresses on the own network or Tailscale are allowed.
    pub fn start_vnc(
        &self,
        host: String,
        port: u16,
        password: String,
        idle_minutes: u32,
        sink: StreamSink<SessionUpdate>,
    ) {
        let target = Target::vnc(host, port, idle_minutes);
        self.spawn(target, Some(SecretString::new(password)), None, sink);
    }

    /// Like [`RdpSession::start_vnc`], with the password saved in the OS vault.
    pub fn start_vnc_with_saved_password(
        &self,
        connection_id: String,
        host: String,
        port: u16,
        idle_minutes: u32,
        sink: StreamSink<SessionUpdate>,
    ) {
        let target = Target::vnc(host, port, idle_minutes);
        self.spawn(target, None, Some(connection_id), sink);
    }

    fn spawn(
        &self,
        target: Target,
        password: Option<SecretString>,
        saved_id: Option<String>,
        sink: StreamSink<SessionUpdate>,
    ) {
        let rx = self.rx.lock().ok().and_then(|mut g| g.take());
        let Some(rx) = rx else {
            let _ = sink.add(SessionUpdate::ended(Some(ConnectionError::Unexpected)));
            return;
        };
        let wake = self.wake.clone();
        let sound = std::sync::Arc::clone(&self.sound);
        let spawned = std::thread::Builder::new()
            .name("rdp-session".into())
            .spawn(move || {
                let password = match (password, saved_id) {
                    (Some(p), _) => p,
                    (None, Some(id)) => match rdpv_core::vault::load(&id) {
                        Ok(p) => p,
                        Err(_) => {
                            let _ = sink.add(SessionUpdate::ended(Some(
                                ConnectionError::VaultUnavailable,
                            )));
                            return;
                        }
                    },
                    (None, None) => {
                        let _ = sink.add(SessionUpdate::ended(Some(ConnectionError::Unexpected)));
                        return;
                    }
                };
                let send = |u: SessionUpdate| sink.add(u).is_ok();
                run(&target, password, &send, &rx, &wake, &sound);
            });
        if spawned.is_err() {
            tracing::error!("could not start the session thread");
        }
    }

    /// Moves the remote mouse pointer (remote-desktop coordinates).
    #[flutter_rust_bridge::frb(sync)]
    pub fn mouse_move(&self, x: u16, y: u16) {
        self.send(vec![InputEvent::MouseMove { x, y }]);
    }

    /// Presses or releases a mouse button: 0 = left, 1 = right, 2 = middle.
    #[flutter_rust_bridge::frb(sync)]
    pub fn mouse_button(&self, x: u16, y: u16, button: u8, down: bool) {
        let b = match button {
            1 => PointerButton::Right,
            2 => PointerButton::Middle,
            _ => PointerButton::Left,
        };
        let press = if down {
            InputEvent::MouseDown(b)
        } else {
            InputEvent::MouseUp(b)
        };
        self.send(vec![InputEvent::MouseMove { x, y }, press]);
    }

    /// Scrolls; one notch is 120, positive scrolls up.
    #[flutter_rust_bridge::frb(sync)]
    pub fn wheel(&self, vertical: bool, delta: i16) {
        self.send(vec![InputEvent::Wheel { vertical, delta }]);
    }

    /// Presses or releases a key by PC scancode (set 1).
    #[flutter_rust_bridge::frb(sync)]
    pub fn key(&self, scancode: u8, extended: bool, down: bool) {
        let e = if down {
            InputEvent::KeyDown { scancode, extended }
        } else {
            InputEvent::KeyUp { scancode, extended }
        };
        self.send(vec![e]);
    }

    /// Sends the viewer's lock-key state to the host so both keyboards are in
    /// sync. Call once right after the session connects.
    #[flutter_rust_bridge::frb(sync)]
    pub fn sync_lock_keys(&self, caps_lock: bool, num_lock: bool, scroll_lock: bool) {
        self.send(vec![InputEvent::SyncLockKeys {
            caps_lock,
            num_lock,
            scroll_lock,
        }]);
    }

    /// Types text (on-screen keyboards, IMEs, pasted text is NOT sent this way).
    #[flutter_rust_bridge::frb(sync)]
    pub fn type_text(&self, text: String) {
        let events = text
            .chars()
            .filter(|c| !c.is_control())
            .take(256)
            .flat_map(|ch| {
                [
                    InputEvent::Unicode { ch, down: true },
                    InputEvent::Unicode { ch, down: false },
                ]
            })
            .collect();
        self.send(events);
    }

    /// Sends Ctrl+Alt+Del to the remote computer.
    #[flutter_rust_bridge::frb(sync)]
    pub fn ctrl_alt_del(&self) {
        let (ctrl, alt, del) = ((0x1D, false), (0x38, false), (0x53, true));
        let down = |(s, e): (u8, bool)| InputEvent::KeyDown {
            scancode: s,
            extended: e,
        };
        let up = |(s, e): (u8, bool)| InputEvent::KeyUp {
            scancode: s,
            extended: e,
        };
        self.send(vec![
            down(ctrl),
            down(alt),
            down(del),
            up(del),
            up(alt),
            up(ctrl),
        ]);
    }

    /// Offers this device's clipboard text to the remote computer. It is sent
    /// only if clipboard sharing to the remote is allowed for this connection,
    /// and only when the remote pastes.
    #[flutter_rust_bridge::frb(sync)]
    pub fn offer_clipboard_text(&self, text: String) {
        let _ = self.tx.send(Command::OfferClipboard(text));
    }

    /// Sends local files to the remote computer, which downloads them. Sent
    /// only if clipboard sharing to the remote is allowed for this connection.
    #[flutter_rust_bridge::frb(sync)]
    pub fn send_files(&self, paths: Vec<String>) {
        let _ = self.tx.send(Command::SendFiles(paths));
    }

    /// Stops a copy of files arriving from the remote computer right now.
    /// The file still being written is deleted; anything from the same copy
    /// that already finished is kept. Does nothing if nothing is arriving.
    #[flutter_rust_bridge::frb(sync)]
    pub fn cancel_incoming_files(&self) {
        let _ = self.tx.send(Command::CancelIncomingFiles);
    }

    /// Answers the question on the screen: the certificate prompt, or whether
    /// to take over ([`UpdateKind::InUse`]) or to give control to another
    /// device ([`UpdateKind::ControlAsked`]).
    #[flutter_rust_bridge::frb(sync)]
    pub fn approve_certificate(&self, approve: bool) {
        let _ = self.tx.send(Command::ApproveCertificate(approve));
    }

    /// Answers [`UpdateKind::InUse`]: only watch, beside the other device.
    #[flutter_rust_bridge::frb(sync)]
    pub fn watch(&self) {
        let _ = self.tx.send(Command::Watch);
    }

    /// While this device only watches: it takes control, and the device that
    /// had it goes on watching. Both connect once more for that, without
    /// asking anybody to sign in ([`UpdateKind::Reconnecting`]).
    #[flutter_rust_bridge::frb(sync)]
    pub fn take_control(&self) {
        let _ = self.tx.send(Command::TakeControl);
    }

    /// Share screen: plays the shared computer's sound here, or not. It may be
    /// switched on before the computer offers it
    /// ([`UpdateKind::SoundOffered`]): it starts then.
    #[flutter_rust_bridge::frb(sync)]
    pub fn set_sound(&self, play: bool) {
        self.sound.store(play, Ordering::SeqCst);
        let _ = self.tx.send(Command::Sound);
        self.wake.wake();
    }

    /// Disconnects politely.
    #[flutter_rust_bridge::frb(sync)]
    pub fn disconnect(&self) {
        let _ = self.tx.send(Command::Disconnect(None));
    }

    /// Disconnects politely because the app stayed in the background too long
    /// (Android, decision 8). The session ends with that reason, so the UI can
    /// explain it and offer to reconnect.
    #[flutter_rust_bridge::frb(sync)]
    pub fn disconnect_in_background(&self) {
        let _ = self
            .tx
            .send(Command::Disconnect(Some(ConnectionError::AppInBackground)));
    }

    fn send(&self, events: Vec<InputEvent>) {
        if !events.is_empty() {
            let _ = self
                .tx
                .send(Command::Input(events, std::time::Instant::now()));
            self.wake.wake();
        }
    }
}

/// Clipboard sharing for one connection (S6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardMode {
    Off,
    /// Both directions.
    Both,
    /// Only from this device to the remote computer.
    ToRemoteOnly,
    /// Only from the remote computer to this device.
    FromRemoteOnly,
}

impl ClipboardMode {
    fn policy(self) -> ClipboardPolicy {
        let d = match self {
            Self::Off => ClipboardDirection::Off,
            Self::Both => ClipboardDirection::Both,
            Self::ToRemoteOnly => ClipboardDirection::LocalToHost,
            Self::FromRemoteOnly => ClipboardDirection::HostToLocal,
        };
        ClipboardPolicy::from_direction(d, SecurityDefaults::secure().clipboard_max_bytes)
    }
}

/// Picture quality of a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureQuality {
    /// Exact pixels with Cipher Desk Host; uses the most data.
    Best,
    /// Sharp picture with compression; good for most links.
    Balanced,
    /// Least data and quickest response on slow links.
    Speed,
    /// "Smooth": video made by the graphics chips (Share screen).
    Video,
}

impl PictureQuality {
    pub(crate) fn to_core(self) -> rdpv_core::profiles::Quality {
        use rdpv_core::profiles::Quality;
        match self {
            Self::Best => Quality::Best,
            Self::Balanced => Quality::Balanced,
            Self::Speed => Quality::Speed,
            Self::Video => Quality::Video,
        }
    }

    pub(crate) fn from_core(q: rdpv_core::profiles::Quality) -> Self {
        use rdpv_core::profiles::Quality;
        match q {
            Quality::Best => Self::Best,
            Quality::Balanced => Self::Balanced,
            Quality::Speed => Self::Speed,
            Quality::Video => Self::Video,
        }
    }
}

/// Where to connect (everything except the password).
struct Target {
    host: String,
    port: u16,
    username: String,
    width: u16,
    height: u16,
    pins_path: String,
    clipboard: ClipboardMode,
    /// Folder for files the remote sends; empty turns file receiving off.
    receive_dir: String,
    /// Disconnect after this many minutes without input; 0 = never (S7).
    idle_minutes: u32,
    /// The VNC method (no username, certificate or clipboard).
    vnc: bool,
    /// Picture quality (Remote Desktop and Share screen).
    quality: PictureQuality,
    /// The Share screen method: send this device's id (and `auth_code`) for
    /// hosts with two-step verification.
    share_screen: bool,
    /// The 6-digit authenticator code the user typed, or empty.
    auth_code: String,
    /// The UI's graphics chip turns video pictures into screen colours.
    chip_colours: bool,
}

impl Target {
    fn vnc(host: String, port: u16, idle_minutes: u32) -> Self {
        Self {
            host,
            port,
            username: String::new(),
            width: 0,
            height: 0,
            pins_path: String::new(),
            clipboard: ClipboardMode::Off,
            receive_dir: String::new(),
            idle_minutes,
            vnc: true,
            quality: PictureQuality::Balanced,
            share_screen: false,
            auth_code: String::new(),
            chip_colours: false,
        }
    }
}

/// An open session of either kind; VNC has no clipboard and no certificate.
enum Remote {
    Rdp(Box<Session>),
    Vnc(Box<VncSession>),
}

impl Remote {
    fn size(&self) -> (u16, u16) {
        match self {
            Self::Rdp(s) => s.size(),
            Self::Vnc(s) => s.size(),
        }
    }
    fn poll(&mut self) -> (Vec<SessionEvent>, bool) {
        match self {
            Self::Rdp(s) => s.poll(),
            Self::Vnc(s) => s.poll(),
        }
    }
    fn note_handoff(&mut self, took: Duration, bytes: usize) {
        if let Self::Rdp(s) = self {
            s.note_handoff(took, bytes);
        }
    }
    fn send_input(&mut self, events: Vec<InputEvent>) -> Result<(), ConnectionError> {
        match self {
            Self::Rdp(s) => s.send_input(events),
            Self::Vnc(s) => s.send_input(events),
        }
    }
    fn offer_local_clipboard(&mut self, text: String) -> Result<(), ConnectionError> {
        match self {
            Self::Rdp(s) => s.offer_local_clipboard(text).map(|_| ()),
            Self::Vnc(_) => Ok(()),
        }
    }
    fn send_files(&mut self, paths: Vec<String>) -> Result<(), ConnectionError> {
        match self {
            Self::Rdp(s) => s.send_files(paths.into_iter().map(std::path::PathBuf::from).collect()),
            Self::Vnc(_) => Ok(()),
        }
    }
    /// What the "Smooth" level is doing, as a short line for the user.
    fn video_note(&self) -> Option<String> {
        let Self::Rdp(s) = self else {
            return None;
        };
        Some(video_note_text(&s.video_status()?))
    }

    fn answer_control(&mut self, yes: bool) -> Result<(), ConnectionError> {
        match self {
            Self::Rdp(s) => s.answer_control(yes),
            Self::Vnc(_) => Ok(()),
        }
    }
    fn set_sound(&mut self, on: bool) -> Result<(), ConnectionError> {
        match self {
            Self::Rdp(s) => s.set_sound(on),
            Self::Vnc(_) => Ok(()),
        }
    }
    fn cancel_incoming_files(&mut self) -> bool {
        match self {
            Self::Rdp(s) => s.cancel_incoming_files(),
            Self::Vnc(_) => false,
        }
    }
    fn clamped(&self, r: Region) -> Option<Region> {
        match self {
            Self::Rdp(s) => s.clamped(r),
            Self::Vnc(s) => s.clamped(r),
        }
    }
    fn screen_parts(&self, r: Region) -> ScreenParts {
        match self {
            Self::Rdp(s) => s.screen_parts(r),
            Self::Vnc(_) => vec![(r, self.screen_pixels(r))],
        }
    }
    fn screen_pixels(&self, r: Region) -> ScreenPixels {
        match self {
            Self::Rdp(s) => s.screen_pixels(r),
            Self::Vnc(s) => ScreenPixels::Ready(s.region_pixels(r)),
        }
    }
    fn disconnect(self) {
        match self {
            Self::Rdp(s) => s.disconnect(),
            Self::Vnc(s) => s.disconnect(),
        }
    }
}

/// Sends an update to the UI; `false` means the UI has gone away.
type Send<'a> = &'a (dyn Fn(SessionUpdate) -> bool + Sync);

fn run(
    target: &Target,
    password: SecretString,
    send: Send<'_>,
    rx: &Receiver<Command>,
    wake: &Wake,
    sound: &AtomicBool,
) {
    let Target {
        host,
        port,
        username,
        width,
        height,
        pins_path,
        clipboard,
        receive_dir,
        idle_minutes,
        vnc,
        quality,
        share_screen,
        auth_code,
        chip_colours,
    } = target;
    let (port, width, height) = (*port, *width, *height);
    let fail = |e: ConnectionError| {
        send(SessionUpdate::ended(Some(e)));
    };
    send(SessionUpdate::status("Connecting…", false));
    let idle = (*idle_minutes > 0).then(|| Duration::from_secs(u64::from(*idle_minutes) * 60));
    let policy = SecurityDefaults::secure();

    if *vnc {
        let Ok(endpoint) = parse_endpoint(host, &port.to_string()) else {
            return fail(ConnectionError::Unexpected);
        };
        let connect_again = || {
            connect_vnc(VncParams {
                endpoint: endpoint.clone(),
                password: SecretString::new(password.expose().to_owned()),
                connect_timeout: policy.connect_timeout,
            })
            .map(|s| Remote::Vnc(Box::new(s)))
            .map_err(ConnectFailure::Failed)
        };
        return match connect_again() {
            Ok(session) => keep_running(
                session,
                &connect_again,
                send,
                rx,
                idle,
                policy.max_auto_reconnects,
                false,
                &Role::new(),
                sound,
            ),
            Err(f) => fail(f.error()),
        };
    }

    let (Ok(endpoint), Ok(user)) = (
        parse_endpoint(host, &port.to_string()),
        parse_username(username),
    ) else {
        return fail(ConnectionError::Unexpected);
    };
    let mut pins = match PinStore::open(pins_path) {
        Ok(p) => p,
        Err(_) => return fail(ConnectionError::Unexpected),
    };
    let key = endpoint.display();
    let mut pin = pins.get(&key).map(str::to_owned);
    // Share screen: this device's id (kept beside the pin file) and the code,
    // for hosts with two-step verification.
    let second_factor = if *share_screen {
        std::path::Path::new(pins_path)
            .parent()
            .and_then(|dir| rdpv_core::second_factor::device_id(dir).ok())
            .map(|device| rdpv_core::second_factor::SecondFactor {
                device,
                code: (!auth_code.trim().is_empty()).then(|| auth_code.trim().to_owned()),
            })
    } else {
        None
    };
    // One player for the whole session, also after reconnects. The device's
    // output is only opened when sound arrives.
    let player = (*share_screen)
        .then(rdpv_sound::play::Player::new)
        .flatten()
        .map(|player| {
            rdpv_core::sound::SoundSink(std::sync::Arc::new(move |piece, at| {
                player.play(piece, at);
            }))
        });
    // The password stays in this thread (wiped when dropped) for the whole
    // session, so a dropped network can be reconnected without asking again.
    let params = |pin: Option<String>, place: PlaceWish| ConnectParams {
        endpoint: endpoint.clone(),
        username: user.clone(),
        password: SecretString::new(password.expose().to_owned()),
        desktop_width: width,
        desktop_height: height,
        pinned_fingerprint: pin,
        connect_timeout: policy.connect_timeout,
        clipboard: clipboard.policy(),
        receive_dir: (!receive_dir.is_empty()).then(|| std::path::PathBuf::from(receive_dir)),
        quality: quality.to_core(),
        second_factor: second_factor.clone(),
        place,
        sound: player.clone(),
    };
    let role = Role::new();
    let connect = |pin: Option<String>, place: PlaceWish| {
        in_turn(place, || {
            let mut s = connect(params(pin.clone(), place))?;
            s.woken_by(wake);
            if *share_screen {
                s.host_is_cipher_desk();
                // The other device's user may be asked: this one's can still
                // leave meanwhile.
                let waits = || match pending_disconnect(rx) {
                    Some(reason) => {
                        role.left.set(Some(reason));
                        false
                    }
                    None => true,
                };
                let admitted = s.admitted(&waits);
                if role.left.get().is_some() {
                    s.disconnect();
                    return Err(ConnectFailure::Failed(ConnectionError::Unexpected));
                }
                admitted.map_err(ConnectFailure::Failed)?;
            }
            Ok(s)
        })
    };

    let mut place = PlaceWish::IfFree;
    let session = loop {
        let result = connect(pin.clone(), place);
        if let Some(reason) = role.left.take() {
            send(SessionUpdate::ended(reason));
            return;
        }
        match result {
            Ok(s) => break s,
            Err(ConnectFailure::Failed(
                e @ (ConnectionError::InUse | ConnectionError::ControlDeclined),
            )) => {
                send(SessionUpdate::status("In use by another device", false));
                send(SessionUpdate {
                    label: if e == ConnectionError::ControlDeclined {
                        Some("declined".to_owned())
                    } else {
                        (place == PlaceWish::Watch).then(|| "no-watching".to_owned())
                    },
                    ..SessionUpdate::new(UpdateKind::InUse)
                });
                match wait_for_answer(rx) {
                    Some(Answer::Yes) => {
                        tracing::info!("taking over from the other device");
                        place = PlaceWish::TakeOver;
                        send(SessionUpdate::status(
                            "Taking over… The other device may be asked first.",
                            false,
                        ));
                    }
                    Some(Answer::Watch) => {
                        tracing::info!("watching beside the other device");
                        place = PlaceWish::Watch;
                        send(SessionUpdate::status("Connecting…", false));
                    }
                    Some(Answer::No) => return fail(ConnectionError::InUse),
                    None => {
                        send(SessionUpdate::ended(None));
                        return;
                    }
                }
            }
            Err(ConnectFailure::CertificateNeedsApproval { fingerprint }) => {
                send(SessionUpdate::status("Check computer identity", false));
                send(SessionUpdate::approval(fingerprint.clone()));
                match wait_for_answer(rx) {
                    Some(Answer::Yes) => {
                        if pins.pin(&key, &fingerprint).is_err() {
                            return fail(ConnectionError::Unexpected);
                        }
                        pin = Some(fingerprint);
                        send(SessionUpdate::status("Connecting…", false));
                    }
                    Some(Answer::No | Answer::Watch) => {
                        return fail(ConnectionError::CertificateRejected)
                    }
                    None => {
                        send(SessionUpdate::ended(None));
                        return;
                    }
                }
            }
            Err(ConnectFailure::CertificateChanged { pinned, presented }) => {
                send(SessionUpdate::changed(pinned, presented));
                return fail(ConnectionError::CertificateChanged);
            }
            Err(ConnectFailure::Failed(e)) => return fail(e),
        }
    };
    let connect_again = || connect(pin.clone(), role.next.get()).map(|s| Remote::Rdp(Box::new(s)));
    keep_running(
        Remote::Rdp(Box::new(session)),
        &connect_again,
        send,
        rx,
        idle,
        policy.max_auto_reconnects,
        *chip_colours,
        &role,
        sound,
    );
}

/// Connects; again when the shared computer says that it is free now (another
/// device was disconnected for this one, or left just then). One that only
/// wants to watch hears that too while the place is kept for the device that
/// takes control: it leaves that one time, and tries for longer.
fn in_turn<S>(
    place: PlaceWish,
    mut connect: impl FnMut() -> Result<S, ConnectFailure>,
) -> Result<S, ConnectFailure> {
    let (more, rest) = if place == PlaceWish::Watch {
        (15, WATCHER_RESTS)
    } else {
        (3, Duration::ZERO)
    };
    for _ in 0..more {
        match connect() {
            Err(ConnectFailure::Failed(ConnectionError::FreeNow)) => std::thread::sleep(rest),
            other => return other,
        }
    }
    connect()
}

/// See [`in_turn`].
const WATCHER_RESTS: Duration = Duration::from_millis(700);

/// What this device is to a shared computer that others use too.
struct Role {
    /// It only watches now.
    watching: AtomicBool,
    /// What it wants when it connects the next time.
    next: std::cell::Cell<PlaceWish>,
    /// The user left while this device waited to be let in, and why.
    left: std::cell::Cell<Option<Option<ConnectionError>>>,
}

impl Role {
    fn new() -> Self {
        Self {
            watching: AtomicBool::new(false),
            next: std::cell::Cell::new(PlaceWish::BackAgain),
            left: std::cell::Cell::new(None),
        }
    }
}

/// A device that only watched comes back this much later: if the shared
/// computer's own line broke, the device in control gets its place first.
const WATCHER_COMES_LATER: Duration = Duration::from_secs(3);

/// Runs a session until it ends, reconnecting after network drops and when
/// this device changes places with another one.
#[allow(clippy::too_many_arguments)]
fn keep_running(
    mut session: Remote,
    connect_again: &dyn Fn() -> Result<Remote, ConnectFailure>,
    send: Send<'_>,
    rx: &Receiver<Command>,
    idle: Option<Duration>,
    max_reconnects: u8,
    chip_colours: bool,
    role: &Role,
    sound: &AtomicBool,
) {
    let delay = |attempt| {
        let later = if role.next.get() == PlaceWish::Watch {
            WATCHER_COMES_LATER
        } else {
            Duration::ZERO
        };
        ConnectionError::reconnect_delay(attempt) + later
    };
    loop {
        match drive(session, send, rx, idle, chip_colours, &role.watching, sound) {
            Drive::Ended(err) => {
                send(SessionUpdate::ended(err));
                return;
            }
            Drive::UiGone => return,
            Drive::Change(place) => {
                role.next.set(place);
                match change_places(connect_again, send, rx, max_reconnects, &delay, role) {
                    Reconnect::Connected(s) => session = *s,
                    Reconnect::Stopped => return,
                }
            }
            Drive::Lost(err) => {
                role.next.set(if role.watching.load(Ordering::SeqCst) {
                    PlaceWish::Watch
                } else {
                    PlaceWish::BackAgain
                });
                match reconnect(connect_again, send, rx, max_reconnects, &delay, err) {
                    Reconnect::Connected(s) => session = *s,
                    Reconnect::Stopped => return,
                }
            }
        }
    }
}

/// How [`drive`] finished.
enum Drive {
    /// The session is over: user disconnect (`None`) or a final error.
    Ended(Option<ConnectionError>),
    /// The network dropped; reconnecting is allowed.
    Lost(ConnectionError),
    /// This device changes places with another one: connect again for that.
    Change(PlaceWish),
    /// The UI went away (screen closed); nothing more to send.
    UiGone,
}

enum Reconnect {
    Connected(Box<Remote>),
    /// Gave up or the user disconnected; the final update was sent.
    Stopped,
}

/// Connects again at once, to take control or to go on watching
/// ([`Role::next`]).
fn change_places(
    connect_again: &dyn Fn() -> Result<Remote, ConnectFailure>,
    send: Send<'_>,
    rx: &Receiver<Command>,
    max: u8,
    delay: &dyn Fn(u8) -> Duration,
    role: &Role,
) -> Reconnect {
    let stop = |err: Option<ConnectionError>| {
        send(SessionUpdate::ended(err));
        Reconnect::Stopped
    };
    let mut declined = false;
    loop {
        let takes = role.next.get() == PlaceWish::TakeControl;
        tracing::info!(takes, "changing places with the other device");
        let told = send(SessionUpdate {
            label: Some(
                if takes {
                    "Taking control… The other device may be asked first."
                } else if declined {
                    "The other device kept control. You will go on watching…"
                } else {
                    "Another device takes control. You will go on watching…"
                }
                .to_owned(),
            ),
            text: declined.then(|| "declined".to_owned()),
            ..SessionUpdate::new(UpdateKind::Reconnecting)
        });
        if !told {
            return Reconnect::Stopped;
        }
        // The one that takes control goes first.
        let first = if takes { Duration::ZERO } else { WATCHER_RESTS };
        if let Some(reason) = pause(rx, first) {
            return stop(reason);
        }
        let result = connect_again();
        if let Some(reason) = role.left.take().or_else(|| pending_disconnect(rx)) {
            if let Ok(s) = result {
                s.disconnect();
            }
            return stop(reason);
        }
        match result {
            Ok(s) => return Reconnect::Connected(Box::new(s)),
            Err(ConnectFailure::Failed(e)) if e.auto_reconnect_allowed() => {
                return reconnect(connect_again, send, rx, max, delay, e);
            }
            // It isn't possible (an older Cipher Desk there), or the other
            // device keeps control: back to watching.
            Err(ConnectFailure::Failed(
                e @ (ConnectionError::InUse
                | ConnectionError::FreeNow
                | ConnectionError::ControlDeclined),
            )) if takes => {
                declined = e == ConnectionError::ControlDeclined;
                role.next.set(PlaceWish::Watch);
            }
            Err(ConnectFailure::CertificateChanged { pinned, presented }) => {
                send(SessionUpdate::changed(pinned, presented));
                return stop(Some(ConnectionError::CertificateChanged));
            }
            Err(ConnectFailure::CertificateNeedsApproval { .. }) => {
                return stop(Some(ConnectionError::CertificateUnknown));
            }
            Err(ConnectFailure::Failed(e)) => return stop(Some(e)),
        }
    }
}

/// Reconnects after a network drop (F13, SA-8): up to `max` attempts with
/// growing pauses. The computer must present the trusted certificate (the
/// connection is pinned); a changed certificate or any password/account error
/// stops at once. The user can disconnect during the pauses.
fn reconnect(
    connect_again: &dyn Fn() -> Result<Remote, ConnectFailure>,
    send: Send<'_>,
    rx: &Receiver<Command>,
    max: u8,
    delay: &dyn Fn(u8) -> Duration,
    first: ConnectionError,
) -> Reconnect {
    let stop = |err: Option<ConnectionError>| {
        send(SessionUpdate::ended(err));
        Reconnect::Stopped
    };
    tracing::info!(reason = ?first, "connection lost; reconnecting");
    for attempt in 1..=max {
        if !send(SessionUpdate::reconnecting(attempt, max)) {
            return Reconnect::Stopped;
        }
        if let Some(reason) = pause(rx, delay(attempt)) {
            return stop(reason);
        }
        match connect_again() {
            Ok(s) => {
                // A disconnect pressed while connecting still wins.
                if let Some(reason) = pending_disconnect(rx) {
                    s.disconnect();
                    return stop(reason);
                }
                return Reconnect::Connected(Box::new(s));
            }
            Err(ConnectFailure::CertificateChanged { pinned, presented }) => {
                send(SessionUpdate::changed(pinned, presented));
                return stop(Some(ConnectionError::CertificateChanged));
            }
            Err(ConnectFailure::CertificateNeedsApproval { .. }) => {
                // Cannot happen with a pinned certificate; never prompt silently.
                return stop(Some(ConnectionError::CertificateUnknown));
            }
            Err(ConnectFailure::Failed(e)) if e.auto_reconnect_allowed() => {}
            // Wrong password, account locked, etc.: stop at once (SA-8).
            Err(ConnectFailure::Failed(e)) => return stop(Some(e)),
        }
    }
    // Out of attempts: report the drop itself, whose advice says what to check.
    stop(Some(ConnectionError::ConnectionLost))
}

/// Waits `d`, dropping input. Returns `Some(reason)` if a disconnect was
/// requested (or the UI went away) meanwhile.
fn pause(rx: &Receiver<Command>, d: Duration) -> Option<Option<ConnectionError>> {
    let until = std::time::Instant::now() + d;
    loop {
        let left = until.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return None;
        }
        match rx.recv_timeout(left) {
            Ok(Command::Disconnect(reason)) => return Some(reason),
            Err(RecvTimeoutError::Disconnected) => return Some(None),
            Err(RecvTimeoutError::Timeout) => return None,
            Ok(Command::CancelIncomingFiles) => {
                rdpv_core::session::cancel_waiting_copy();
            }
            // Typing, clicks and clipboard offers during the outage are dropped.
            Ok(_) => {}
        }
    }
}

/// A disconnect request already waiting in the queue, if any.
fn pending_disconnect(rx: &Receiver<Command>) -> Option<Option<ConnectionError>> {
    loop {
        match rx.try_recv() {
            Ok(Command::Disconnect(reason)) => return Some(reason),
            Ok(Command::CancelIncomingFiles) => {
                rdpv_core::session::cancel_waiting_copy();
            }
            Ok(_) => {}
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => return Some(None),
        }
    }
}

/// The user's answer to a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Yes,
    No,
    Watch,
}

/// Waits for the user's answer. `None` means disconnect was requested.
fn wait_for_answer(rx: &Receiver<Command>) -> Option<Answer> {
    loop {
        match rx.recv() {
            Ok(Command::ApproveCertificate(true)) => return Some(Answer::Yes),
            Ok(Command::ApproveCertificate(false)) => return Some(Answer::No),
            Ok(Command::Watch) => return Some(Answer::Watch),
            Ok(Command::Disconnect(_)) | Err(_) => return None,
            // Input, clipboard and file offers before the session exists are dropped.
            Ok(
                Command::Input(..)
                | Command::OfferClipboard(_)
                | Command::SendFiles(_)
                | Command::TakeControl
                | Command::Sound
                | Command::CancelIncomingFiles,
            ) => {}
        }
    }
}

fn drive(
    s: Remote,
    send: Send<'_>,
    rx: &Receiver<Command>,
    idle_limit: Option<Duration>,
    chip_colours: bool,
    watching: &AtomicBool,
    sound: &AtomicBool,
) -> Drive {
    // Updates go to the screen from a helper thread, in order, so this loop
    // never waits while a big picture is handed over: it goes straight back
    // to reading and confirming the next pictures. One picture is handed
    // over at a time; changes that arrive meanwhile are gathered and sent
    // as one picture when the helper is free. The helper also turns video
    // pictures into screen colours, so only pictures that are shown are;
    // or it hands them over as they are, when the graphics chip does that.
    let (tx, updates) = std::sync::mpsc::channel::<Handover>();
    let busy = std::sync::atomic::AtomicBool::new(false);
    let gone = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        let helper = std::thread::Builder::new()
            .name("rdp-screen".into())
            .spawn_scoped(scope, || {
                let mut timing = HandoverTiming::new();
                for handover in updates {
                    let started = std::time::Instant::now();
                    let parts = match handover {
                        Handover::Update(update) => {
                            if !send(update) {
                                gone.store(true, std::sync::atomic::Ordering::Release);
                            }
                            continue;
                        }
                        Handover::Picture(parts) => parts,
                    };
                    let (mut colours, mut bytes, mut for_chip) = (Duration::ZERO, 0, false);
                    let mut left = parts.len();
                    for (r, pixels) in parts {
                        let converting = std::time::Instant::now();
                        let mut update = SessionUpdate::picture(r, pixels, chip_colours);
                        colours += converting.elapsed();
                        bytes += update.rgba.len();
                        for_chip |= matches!(update.kind, UpdateKind::VideoFrame);
                        left -= 1;
                        update.more = left > 0;
                        if !send(update) {
                            gone.store(true, std::sync::atomic::Ordering::Release);
                            break;
                        }
                    }
                    timing.chip += u32::from(for_chip);
                    timing.add(started.elapsed(), colours, bytes);
                    busy.store(false, std::sync::atomic::Ordering::Release);
                }
            });
        if helper.is_err() {
            // No helper thread: hand over directly, as before.
            return drive_loop(s, send, None, rx, idle_limit, &busy, false, watching, sound);
        }
        let queue = |handover: Handover| {
            !gone.load(std::sync::atomic::Ordering::Acquire) && tx.send(handover).is_ok()
        };
        let forward = |update: SessionUpdate| queue(Handover::Update(update));
        let frame = |parts: ScreenParts| queue(Handover::Picture(parts));
        let out = drive_loop(
            s,
            &forward,
            Some(&frame),
            rx,
            idle_limit,
            &busy,
            chip_colours,
            watching,
            sound,
        );
        drop(tx);
        out
    })
}

/// What the session loop passes to the helper thread of [`drive`].
enum Handover {
    Update(SessionUpdate),
    /// Changed pixels of an area of the screen, in parts shown together.
    Picture(ScreenParts),
}

type ScreenParts = Vec<(Region, ScreenPixels)>;

/// Timing of the screen pictures the helper thread hands to the app, logged
/// about every minute while pictures are handed over (measurement only).
struct HandoverTiming {
    since: std::time::Instant,
    count: u32,
    /// Of those, handed over for the graphics chip to colour.
    chip: u32,
    total: Duration,
    longest: Duration,
    colours: Duration,
    bytes: usize,
}

impl HandoverTiming {
    const EVERY: Duration = Duration::from_secs(60);

    fn new() -> Self {
        Self {
            since: std::time::Instant::now(),
            count: 0,
            chip: 0,
            total: Duration::ZERO,
            longest: Duration::ZERO,
            colours: Duration::ZERO,
            bytes: 0,
        }
    }

    /// `took` in all, `colours` of it for turning a video picture into
    /// screen colours.
    fn add(&mut self, took: Duration, colours: Duration, bytes: usize) {
        self.count += 1;
        self.total += took;
        self.colours += colours;
        self.longest = self.longest.max(took);
        self.bytes += bytes;
        let elapsed = self.since.elapsed();
        if elapsed >= Self::EVERY {
            tracing::info!("{}", self.line(elapsed));
            *self = Self::new();
        }
    }

    fn line(&self, elapsed: Duration) -> String {
        let count = self.count.max(1);
        format!(
            "screen hand-over: {:.1} pictures/s handed to the app, avg {} ms each (longest {} ms, screen colours avg {} ms), {} KB each, {} coloured by the graphics chip",
            f64::from(self.count) / elapsed.as_secs_f64().max(0.001),
            (self.total / count).as_millis(),
            self.longest.as_millis(),
            (self.colours / count).as_millis(),
            self.bytes / count as usize / 1000,
            self.chip,
        )
    }
}

/// How long input waited here before it was sent, logged about every
/// minute while there is some (counts and times only).
struct InputTiming {
    since: std::time::Instant,
    count: u32,
    total: Duration,
    longest: Duration,
}

impl InputTiming {
    fn new() -> Self {
        Self {
            since: std::time::Instant::now(),
            count: 0,
            total: Duration::ZERO,
            longest: Duration::ZERO,
        }
    }

    fn add(&mut self, waited: Duration) {
        if self.count == 0 {
            self.since = std::time::Instant::now();
        }
        self.count += 1;
        self.total += waited;
        self.longest = self.longest.max(waited);
        if self.since.elapsed() >= HandoverTiming::EVERY {
            tracing::info!("{}", self.line());
            *self = Self::new();
        }
    }

    fn line(&self) -> String {
        format!(
            "input: {} mouse and key events in {:.1} s, waited here avg {:.1} ms (longest {} ms) before they were sent",
            self.count,
            self.since.elapsed().as_secs_f64(),
            self.total.as_secs_f64() * 1000.0 / f64::from(self.count.max(1)),
            self.longest.as_millis(),
        )
    }
}

/// The session loop of [`drive`]: `send` passes updates on in order,
/// `frame` (when there is a helper thread) passes on a screen picture and
/// marks `busy` until the helper has handed it over.
#[allow(clippy::too_many_arguments)]
fn drive_loop(
    mut s: Remote,
    send: Send<'_>,
    frame: Option<&(dyn Fn(ScreenParts) -> bool + Sync)>,
    rx: &Receiver<Command>,
    idle_limit: Option<Duration>,
    busy: &std::sync::atomic::AtomicBool,
    in_parts: bool,
    watching: &AtomicBool,
    sound: &AtomicBool,
) -> Drive {
    // (Told right after the start.)
    watching.store(false, Ordering::SeqCst);
    let (w, h) = s.size();
    send(SessionUpdate::resized(w, h));
    if !send(SessionUpdate::status("Connected", true)) {
        s.disconnect();
        return Drive::UiGone;
    }
    if let Err(e) = s.set_sound(sound.load(Ordering::SeqCst)) {
        tracing::debug!(?e, "sound");
    }
    let mut last_input = std::time::Instant::now();
    let mut input_timing = InputTiming::new();
    // Changed screen area not yet sent, and when pixels were last sent: at most
    // ~30 updates a second, so a busy screen (video, scrolling) cannot queue up
    // more pixels than the UI can draw, which would make the session lag.
    // The whole picture first: what arrived while connecting (VNC) or after
    // a reconnect has not been sent yet.
    let mut dirty: Option<Region> = (w > 0 && h > 0).then(|| Region {
        left: 0,
        top: 0,
        right: w - 1,
        bottom: h - 1,
    });
    let mut last_frame = std::time::Instant::now()
        .checked_sub(FRAME_INTERVAL)
        .unwrap_or_else(std::time::Instant::now);
    // When the oldest unsent change arrived. Changes are held until the host
    // has finished sending (so a big update appears whole, not in bands), but
    // never longer than MAX_FRAME_DELAY (so a busy screen keeps moving).
    let mut dirty_since: Option<std::time::Instant> = dirty.map(|_| std::time::Instant::now());
    // "Smooth" level: the status line last sent, and when it was checked.
    let mut video_note: Option<String> = None;
    let mut video_checked = std::time::Instant::now();
    // A session error: network drops may be reconnected, the rest end it.
    let ended = |err: ConnectionError| {
        if err == ConnectionError::ControlTaken {
            Drive::Change(PlaceWish::Watch)
        } else if err.auto_reconnect_allowed() {
            Drive::Lost(err)
        } else {
            Drive::Ended(Some(err))
        }
    };

    loop {
        // Input and control commands first, so typing stays responsive.
        loop {
            match rx.recv_timeout(Duration::ZERO) {
                Ok(Command::Input(events, made)) => {
                    input_timing.add(made.elapsed());
                    last_input = std::time::Instant::now();
                    if watching.load(Ordering::SeqCst) {
                        continue;
                    }
                    if let Err(e) = s.send_input(events) {
                        return ended(e);
                    }
                }
                // Nothing goes there while this device only watches.
                Ok(Command::OfferClipboard(_) | Command::SendFiles(_))
                    if watching.load(Ordering::SeqCst) => {}
                Ok(Command::OfferClipboard(text)) => {
                    // Copying on this device is not user input to the session.
                    if let Err(e) = s.offer_local_clipboard(text) {
                        return ended(e);
                    }
                }
                Ok(Command::SendFiles(paths)) => {
                    if let Err(e) = s.send_files(paths) {
                        return ended(e);
                    }
                }
                Ok(Command::CancelIncomingFiles) => {
                    if s.cancel_incoming_files() {
                        send(SessionUpdate::new(UpdateKind::FilesCancelled));
                    }
                }
                Ok(Command::TakeControl) if watching.load(Ordering::SeqCst) => {
                    s.disconnect();
                    return Drive::Change(PlaceWish::TakeControl);
                }
                // (Only when asked; else it does nothing.)
                Ok(Command::ApproveCertificate(yes)) => {
                    if let Err(e) = s.answer_control(yes) {
                        return ended(e);
                    }
                }
                Ok(Command::Sound) => {
                    if let Err(e) = s.set_sound(sound.load(Ordering::SeqCst)) {
                        return ended(e);
                    }
                }
                Ok(Command::Watch | Command::TakeControl) => {}
                Ok(Command::Disconnect(reason)) => {
                    s.disconnect();
                    return Drive::Ended(reason);
                }
                Err(RecvTimeoutError::Disconnected) => {
                    s.disconnect();
                    return Drive::UiGone;
                }
                Err(RecvTimeoutError::Timeout) => break,
            }
        }

        // S7: idle disconnect.
        if idle_limit.is_some_and(|limit| last_input.elapsed() >= limit) {
            s.disconnect();
            return Drive::Ended(Some(ConnectionError::IdleTimeout));
        }

        if video_checked.elapsed() >= VIDEO_NOTE_INTERVAL {
            video_checked = std::time::Instant::now();
            let note = s.video_note();
            if note.is_some() && note != video_note {
                video_note.clone_from(&note);
                if let Some(text) = note {
                    tracing::info!(note = %text, "video status");
                    send(SessionUpdate::video_note(text));
                }
            }
        }

        let (events, caught_up) = s.poll();
        for ev in events {
            match ev {
                SessionEvent::Updated(r) => {
                    dirty = Some(union(dirty, r));
                    dirty_since.get_or_insert_with(std::time::Instant::now);
                }
                SessionEvent::Resized { width, height } => {
                    if !send(SessionUpdate::resized(width, height)) {
                        s.disconnect();
                        return Drive::UiGone;
                    }
                    let full = Region {
                        left: 0,
                        top: 0,
                        right: width.saturating_sub(1),
                        bottom: height.saturating_sub(1),
                    };
                    dirty = Some(full);
                    dirty_since.get_or_insert_with(std::time::Instant::now);
                }
                SessionEvent::RemoteClipboardText(text) => {
                    send(SessionUpdate::remote_clipboard(text));
                }
                SessionEvent::RemoteClipboardTooLarge => {
                    send(SessionUpdate::new(UpdateKind::RemoteClipboardTooLarge));
                }
                SessionEvent::FilesIncoming { files, bytes } => {
                    send(SessionUpdate {
                        text: Some(describe_files(files, bytes)),
                        ..SessionUpdate::new(UpdateKind::FilesIncoming)
                    });
                }
                SessionEvent::SendProgress {
                    percent,
                    done,
                    total,
                } => {
                    // Same update kind as receiving; the label tells the UI
                    // the files go the other way.
                    send(SessionUpdate {
                        label: Some("send-progress".to_owned()),
                        x: u16::from(percent),
                        text: Some(format!(
                            "{} of {}",
                            describe_size(done),
                            describe_size(total)
                        )),
                        ..SessionUpdate::new(UpdateKind::FilesIncoming)
                    });
                }
                SessionEvent::FileProgress {
                    percent,
                    done,
                    total,
                } => {
                    send(SessionUpdate {
                        label: Some("progress".to_owned()),
                        x: u16::from(percent),
                        text: Some(format!(
                            "{} of {}",
                            describe_size(done),
                            describe_size(total)
                        )),
                        ..SessionUpdate::new(UpdateKind::FilesIncoming)
                    });
                }
                SessionEvent::FileReceived { name, path } => {
                    send(SessionUpdate::file_received(
                        name,
                        path.to_string_lossy().into_owned(),
                    ));
                }
                SessionEvent::Pointer(shape) => {
                    send(SessionUpdate::pointer(shape));
                }
                SessionEvent::PointerAt { x, y } => {
                    send(SessionUpdate {
                        x,
                        y,
                        ..SessionUpdate::new(UpdateKind::PointerAt)
                    });
                }
                SessionEvent::Watching => {
                    if !watching.swap(true, Ordering::SeqCst) {
                        tracing::info!("this device only watches");
                    }
                    send(SessionUpdate::new(UpdateKind::Watching));
                }
                SessionEvent::ControlAsked => {
                    send(SessionUpdate::new(UpdateKind::ControlAsked));
                }
                SessionEvent::ControlAskedNoMore => {
                    send(SessionUpdate {
                        label: Some("over".to_owned()),
                        ..SessionUpdate::new(UpdateKind::ControlAsked)
                    });
                }
                SessionEvent::SoundOffered(offered) => {
                    send(SessionUpdate {
                        connected: offered,
                        ..SessionUpdate::new(UpdateKind::SoundOffered)
                    });
                }
                SessionEvent::OlderHost { version } => {
                    send(SessionUpdate {
                        text: version,
                        ..SessionUpdate::new(UpdateKind::OlderHost)
                    });
                }
                SessionEvent::Ended(None) => return Drive::Ended(None),
                SessionEvent::Ended(Some(err)) => return ended(err),
            }
        }
        // The rectangle sent to the UI is the one the pixels were copied from.
        // The helper is still handing over the last picture: keep gathering
        // changes (they go out together once it is free).
        let helper_busy = busy.load(std::sync::atomic::Ordering::Acquire);
        if !helper_busy
            && frame_ready(
                dirty.is_some(),
                caught_up,
                last_frame.elapsed(),
                dirty_since.map(|t| t.elapsed()),
            )
        {
            dirty_since = None;
            if let Some(r) = dirty.take().and_then(|r| s.clamped(r)) {
                last_frame = std::time::Instant::now();
                let parts = if in_parts {
                    s.screen_parts(r)
                } else {
                    vec![(r, s.screen_pixels(r))]
                };
                let bytes =
                    (usize::from(r.right - r.left) + 1) * (usize::from(r.bottom - r.top) + 1) * 4;
                s.note_handoff(last_frame.elapsed(), bytes);
                let delivered = match frame {
                    Some(f) => {
                        busy.store(true, std::sync::atomic::Ordering::Release);
                        f(parts)
                    }
                    None => parts
                        .into_iter()
                        .all(|(r, pixels)| send(SessionUpdate::frame(r, pixels.into_rgba()))),
                };
                // The UI went away: end the session.
                if !delivered {
                    s.disconnect();
                    return Drive::UiGone;
                }
            }
        }
    }
}

/// The status line for the "Smooth" level.
fn video_note_text(status: &rdpv_core::session::VideoStatus) -> String {
    use rdpv_core::session::VideoStatus;
    match status {
        VideoStatus::Starting => "Smooth: starting…".to_owned(),
        VideoStatus::On { graphics_chip } if graphics_chip.is_empty() => {
            "Smooth: on, graphics chip".to_owned()
        }
        VideoStatus::On { graphics_chip } => format!("Smooth: on, graphics chip ({graphics_chip})"),
        VideoStatus::NotOnThisDevice => {
            "Smooth: off, this device's graphics chip can't show video; using Best".to_owned()
        }
        VideoStatus::HostDidNotStart => {
            "Smooth: off, the other computer could not start it; using Best".to_owned()
        }
        VideoStatus::Stopped => "Smooth: stopped by the other computer; using Best".to_owned(),
    }
}

/// How often the "Smooth" status line is checked.
const VIDEO_NOTE_INTERVAL: Duration = Duration::from_secs(1);

/// "1 file, 12 KB" / "3 files, 1.2 GB".
fn describe_files(files: usize, bytes: u64) -> String {
    let count = if files == 1 {
        "1 file".to_owned()
    } else {
        format!("{files} files")
    };
    format!("{count}, {}", describe_size(bytes))
}

/// "1.2 GB", "12.0 MB", "40 KB".
fn describe_size(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else {
        format!("{} KB", bytes.div_ceil(1000))
    }
}

/// Shortest time between two screen updates sent to the UI. Video at 60
/// pictures a second arrives every ~17 ms on average, but over Wi-Fi often two
/// at once: they are then ready as fast as they can be unpacked (~8 ms), and
/// a longer gap here would show the two as one.
const FRAME_INTERVAL: Duration = Duration::from_millis(5);

/// Longest a change is held back while the host is still sending more. Long
/// enough for a big update (a window opening in lossless quality) to arrive
/// whole, short enough that video and scrolling keep moving.
const MAX_FRAME_DELAY: Duration = Duration::from_millis(150);

/// Whether to paint now: something changed, the last paint was at least
/// [`FRAME_INTERVAL`] ago, and either the host has finished sending or the
/// oldest change has waited [`MAX_FRAME_DELAY`].
fn frame_ready(
    has_changes: bool,
    host_caught_up: bool,
    since_last_frame: Duration,
    oldest_change_age: Option<Duration>,
) -> bool {
    has_changes
        && since_last_frame >= FRAME_INTERVAL
        && (host_caught_up || oldest_change_age.is_some_and(|age| age >= MAX_FRAME_DELAY))
}

#[cfg(test)]
mod frame_pacing_tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn paints_once_the_host_has_finished_sending() {
        assert!(frame_ready(true, true, MS(40), Some(MS(10))));
    }

    #[test]
    fn holds_a_change_while_more_is_still_arriving() {
        // Half of a big update is in: painting now would show it in bands.
        assert!(!frame_ready(true, false, MS(40), Some(MS(60))));
    }

    #[test]
    fn a_busy_screen_still_moves() {
        // Video or scrolling never goes quiet: paint anyway after the cap.
        assert!(frame_ready(true, false, MS(40), Some(MAX_FRAME_DELAY)));
    }

    #[test]
    fn never_faster_than_the_frame_interval() {
        assert!(!frame_ready(true, true, MS(4), Some(MS(500))));
    }

    #[test]
    fn two_pictures_that_arrive_at_once_are_both_shown() {
        // The second one is unpacked 8 ms after the first was handed over.
        assert!(frame_ready(true, true, MS(8), Some(MS(0))));
    }

    #[test]
    fn nothing_to_paint() {
        assert!(!frame_ready(false, true, MS(500), None));
    }
}

fn union(a: Option<Region>, b: Region) -> Region {
    match a {
        None => b,
        Some(a) => Region {
            left: a.left.min(b.left),
            top: a.top.min(b.top),
            right: a.right.max(b.right),
            bottom: a.bottom.max(b.bottom),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_handed_over_with_the_same_bytes() {
        use crate::frb_generated::SseEncode;
        let mut s = flutter_rust_bridge::for_generated::SseSerializer::new();
        7u8.sse_encode(&mut s);
        let pixels: Vec<u8> = (0..=255u8).cycle().take(1000).collect();
        pixels.clone().sse_encode(&mut s);
        let mut expected = vec![7u8];
        expected.extend_from_slice(&1000i32.to_ne_bytes());
        expected.extend_from_slice(&pixels);
        assert_eq!(s.cursor.into_inner(), expected);
    }

    #[test]
    fn handover_timing_line_reads_well() {
        let mut t = HandoverTiming::new();
        t.chip += 1;
        t.add(
            Duration::from_millis(10),
            Duration::from_millis(4),
            8_100_000,
        );
        t.add(
            Duration::from_millis(30),
            Duration::from_millis(8),
            8_100_000,
        );
        let line = t.line(Duration::from_secs(1));
        assert_eq!(
            line,
            "screen hand-over: 2.0 pictures/s handed to the app, avg 20 ms each (longest 30 ms, screen colours avg 6 ms), 8100 KB each, 1 coloured by the graphics chip"
        );
    }

    #[test]
    fn video_status_lines_say_where_video_comes_from() {
        use rdpv_core::session::VideoStatus;
        let on = video_note_text(&VideoStatus::On {
            graphics_chip: "Example graphics".into(),
        });
        assert!(on.starts_with("Smooth: on"), "{on}");
        assert!(on.contains("Example graphics"), "{on}");
        for off in [
            VideoStatus::NotOnThisDevice,
            VideoStatus::HostDidNotStart,
            VideoStatus::Stopped,
        ] {
            let text = video_note_text(&off);
            assert!(text.starts_with("Smooth: "), "{text}");
            assert!(!text.starts_with("Smooth: on"), "{text}");
            assert!(text.ends_with("using Best"), "{text}");
        }
        assert!(video_note_text(&VideoStatus::Starting).starts_with("Smooth: starting"));
    }

    #[test]
    fn union_covers_both_regions() {
        let a = Region {
            left: 10,
            top: 10,
            right: 20,
            bottom: 20,
        };
        let b = Region {
            left: 5,
            top: 15,
            right: 30,
            bottom: 18,
        };
        assert_eq!(
            union(Some(a), b),
            Region {
                left: 5,
                top: 10,
                right: 30,
                bottom: 20
            }
        );
        assert_eq!(union(None, b), b);
    }

    // ------------------------------------------------ reconnect rules (F13, SA-8)

    use std::cell::{Cell, RefCell};

    struct Run {
        updates: Vec<SessionUpdate>,
        attempts: u32,
        stopped: bool,
    }

    /// Runs `reconnect` with a fake connector that fails with `results` in turn.
    fn try_reconnect(results: Vec<ConnectFailure>, before: impl FnOnce(&Sender<Command>)) -> Run {
        let (tx, rx) = mpsc::channel();
        before(&tx);
        let updates = std::sync::Mutex::new(Vec::new());
        let send = |u: SessionUpdate| {
            if let Ok(mut list) = updates.lock() {
                list.push(u);
            }
            true
        };
        let attempts = Cell::new(0u32);
        let results = RefCell::new(results.into_iter());
        let connect_again = || {
            attempts.set(attempts.get() + 1);
            Err(results
                .borrow_mut()
                .next()
                .unwrap_or(ConnectFailure::Failed(ConnectionError::Timeout)))
        };
        let out = reconnect(
            &connect_again,
            &send,
            &rx,
            3,
            &|_| Duration::from_millis(1),
            ConnectionError::ConnectionLost,
        );
        drop(tx);
        Run {
            updates: updates.into_inner().unwrap_or_default(),
            attempts: attempts.get(),
            stopped: matches!(out, Reconnect::Stopped),
        }
    }

    /// Runs `change_places` with a fake connector: what it was asked for, and
    /// the last update.
    fn try_to_change(results: Vec<ConnectionError>) -> (Vec<PlaceWish>, Option<String>) {
        let (_tx, rx) = mpsc::channel();
        let last = std::sync::Mutex::new(None);
        let send = |u: SessionUpdate| {
            if let Ok(mut l) = last.lock() {
                *l = u.error.map(|e| e.id);
            }
            true
        };
        let role = Role::new();
        role.next.set(PlaceWish::TakeControl);
        let asked = RefCell::new(Vec::new());
        let results = RefCell::new(results.into_iter());
        let connect_again = || {
            asked.borrow_mut().push(role.next.get());
            Err(fail(
                results
                    .borrow_mut()
                    .next()
                    .unwrap_or(ConnectionError::AccessDeclined),
            ))
        };
        let quick = |_| Duration::from_millis(1);
        let out = change_places(&connect_again, &send, &rx, 3, &quick, &role);
        assert!(matches!(out, Reconnect::Stopped));
        (asked.into_inner(), last.into_inner().unwrap_or_default())
    }

    #[test]
    fn a_device_that_cannot_take_control_goes_back_to_watching() {
        use PlaceWish::{TakeControl, Watch};
        let (asked, last) = try_to_change(vec![ConnectionError::InUse, ConnectionError::InUse]);
        assert_eq!(asked, [TakeControl, Watch]);
        assert!(last.is_some());
        // The network fails: it still wants control when it is back.
        let (asked, _) = try_to_change(vec![ConnectionError::Timeout]);
        assert_eq!(asked, [TakeControl, TakeControl]);
        // The other device's user said no.
        let (asked, _) = try_to_change(vec![ConnectionError::ControlDeclined]);
        assert_eq!(asked, [TakeControl, Watch]);
        let (asked, _) = try_to_change(vec![ConnectionError::WrongCredentials]);
        assert_eq!(asked, [TakeControl]);
    }

    #[test]
    fn a_watcher_waits_longer_for_its_turn_than_others() {
        for (place, tries) in [(PlaceWish::TakeOver, 4), (PlaceWish::Watch, 6)] {
            let mut n = 0;
            let out = in_turn(place, || {
                n += 1;
                if n < 6 {
                    Err(fail(ConnectionError::FreeNow))
                } else {
                    Ok(())
                }
            });
            assert_eq!((n, out.is_ok()), (tries, place == PlaceWish::Watch));
        }
    }

    fn final_error(r: &Run) -> Option<String> {
        let Some(last) = r.updates.last() else {
            panic!("no updates were sent");
        };
        assert_eq!(last.kind, UpdateKind::Ended);
        last.error.as_ref().map(|e| e.id.clone())
    }

    fn fail(e: ConnectionError) -> ConnectFailure {
        ConnectFailure::Failed(e)
    }

    #[test]
    fn wrong_password_while_reconnecting_stops_at_once() {
        let r = try_reconnect(vec![fail(ConnectionError::WrongCredentials)], |_| {});
        assert!(r.stopped);
        assert_eq!(
            r.attempts, 1,
            "a wrong password must never be retried (SA-8)"
        );
        assert_eq!(final_error(&r).as_deref(), Some("WrongCredentials"));
    }

    #[test]
    fn account_problem_while_reconnecting_stops_at_once() {
        let r = try_reconnect(vec![fail(ConnectionError::AccountProblem)], |_| {});
        assert_eq!(r.attempts, 1);
        assert_eq!(final_error(&r).as_deref(), Some("AccountProblem"));
    }

    #[test]
    fn network_errors_are_retried_up_to_the_limit() {
        let r = try_reconnect(
            vec![
                fail(ConnectionError::Timeout),
                fail(ConnectionError::HostRefused),
                fail(ConnectionError::HostNotFound),
            ],
            |_| {},
        );
        assert_eq!(r.attempts, 3);
        let shown: Vec<_> = r
            .updates
            .iter()
            .filter(|u| u.kind == UpdateKind::Reconnecting)
            .map(|u| (u.x, u.y))
            .collect();
        assert_eq!(shown, [(1, 3), (2, 3), (3, 3)]);
        assert_eq!(final_error(&r).as_deref(), Some("ConnectionLost"));
    }

    #[test]
    fn changed_certificate_while_reconnecting_is_blocked() {
        let r = try_reconnect(
            vec![ConnectFailure::CertificateChanged {
                pinned: "AA".into(),
                presented: "BB".into(),
            }],
            |_| {},
        );
        assert_eq!(r.attempts, 1);
        assert!(r
            .updates
            .iter()
            .any(|u| u.kind == UpdateKind::CertificateChanged));
        assert_eq!(final_error(&r).as_deref(), Some("CertificateChanged"));
    }

    #[test]
    fn unpinned_certificate_while_reconnecting_never_prompts() {
        let r = try_reconnect(
            vec![ConnectFailure::CertificateNeedsApproval {
                fingerprint: "AA".into(),
            }],
            |_| {},
        );
        assert!(!r
            .updates
            .iter()
            .any(|u| u.kind == UpdateKind::CertificateApproval));
        assert_eq!(final_error(&r).as_deref(), Some("CertificateUnknown"));
    }

    #[test]
    fn user_can_disconnect_while_waiting() {
        let r = try_reconnect(vec![], |tx| {
            let _ = tx.send(Command::Input(
                vec![InputEvent::MouseMove { x: 1, y: 1 }],
                std::time::Instant::now(),
            ));
            let _ = tx.send(Command::Disconnect(None));
        });
        assert_eq!(
            r.attempts, 0,
            "no connection attempt after the user disconnected"
        );
        assert_eq!(final_error(&r), None);
    }

    #[test]
    fn background_disconnect_while_waiting_keeps_its_reason() {
        let r = try_reconnect(vec![], |tx| {
            let _ = tx.send(Command::Disconnect(Some(ConnectionError::AppInBackground)));
        });
        assert_eq!(r.attempts, 0);
        assert_eq!(final_error(&r).as_deref(), Some("AppInBackground"));
    }

    #[test]
    fn reconnect_messages_contain_no_user_data() {
        let u = SessionUpdate::reconnecting(2, 3);
        assert_eq!(
            u.label.as_deref(),
            Some("Connection lost. Reconnecting (2 of 3)…")
        );
    }
}

#[cfg(test)]
mod live_tests;
