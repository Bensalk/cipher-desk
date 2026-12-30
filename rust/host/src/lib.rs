//! Cipher Desk Host: shares this computer's own screen (the "Share screen"
//! connection method).
//!
//! Unlike Windows Remote Desktop, the screen stays visible and usable at the
//! computer while a viewer watches and controls it. The protection is the same
//! as for Remote Desktop connections:
//!
//! - TLS with the Host's own certificate; the viewer checks and pins its
//!   fingerprint on first connection.
//! - Network Level Authentication (CredSSP/NTLM) with a sharing username and
//!   password chosen on the "Share this screen" page (kept in the OS vault).
//! - After 5 failed sign-ins in 10 minutes, new connections are refused for
//!   15 minutes.
//! - One viewer in control at a time, and one more that only watches; the UI
//!   shows a notice while someone is connected.
//!
//! Screen capture and input are platform parts ([`FrameSource`], [`InputSink`]);
//! Windows has real ones, tests use synthetic ones.

mod ahead;
mod beat;
#[cfg(windows)]
pub mod clipboard;
mod consent;
pub mod frames;
mod giveway;
#[cfg(any(windows, test))]
mod glide;
#[cfg_attr(not(windows), allow(dead_code))] // only Windows hosts share files
mod hands;
pub mod identity;
pub mod input;
mod limiter;
pub mod pointer;
mod shared;
mod sharp;
pub mod sound;
mod timing;
mod video;
pub use limiter::is_tailnet_or_local;
pub mod totp;
#[cfg(windows)]
pub mod win;
#[cfg(windows)]
mod win_desktop;
#[cfg(windows)]
pub mod winsecret;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use anyhow::Context as _;
use async_trait::async_trait;
use ironrdp_server::{
    Credentials, DesktopSize, DisplayUpdate, LatecomerAnswer, RdpServer, RdpServerDisplay,
    RdpServerDisplayUpdates,
};
use rdpv_core::secret::SecretString;
use rdpv_core::session::{place_wish, PlaceWish};

pub use frames::{Area, Frame, FrameSource, Grab, NewPicture, NewShot, Shot, SyntheticSource};
pub use input::{Button, Input, InputSink, NoInput, RecordingSink};

/// Shortest time between screen grabs while a viewer is connected (about 30
/// frames a second; video may go up to 60, see [`beat`]). A grab also waits until the previous one has been taken
/// for sending, so a slow link lowers the frame rate instead of queueing old
/// pictures: the viewer always gets the newest screen.
const CAPTURE_INTERVAL: Duration = beat::USUAL;

/// How often the capture thread checks whether the previous grab has gone out.
const SEND_WAIT_STEP: Duration = Duration::from_millis(2);

/// What the Host reports to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostEvent {
    /// Listening for viewers on this port.
    Listening { port: u16 },
    /// A viewer signed in and is now seeing the screen. `address`: the
    /// connecting computer's IP address as this computer sees it.
    ViewerConnected { address: String },
    /// Someone tried to sign in with a wrong user name or password.
    SignInFailed { address: String },
    /// The viewer left (or the connection ended).
    ViewerDisconnected,
    /// Another device sees the screen too, but only watches: it can't use the
    /// mouse, the keyboard, copy and paste or files.
    WatcherConnected { address: String },
    /// That device left. (It may stay after the viewer left.)
    WatcherDisconnected,
    /// Too many wrong passwords: new connections are refused for a while.
    /// `address`: the device that is refused, or "all devices".
    LockedOut { minutes: u64, address: String },
    /// A viewer has signed in and is waiting for the person at this computer to
    /// allow or refuse it (only when "ask before each connection" is on).
    /// Answer with [`HostHandle::approve`].
    /// `address`: the device asking (IP).
    ApprovalRequested { address: String },
    /// A file sent by the viewer finished arriving in the Received folder.
    FileReceived { name: String },
    /// The Host could not start or stopped with an error.
    Failed { message: String },
}

/// Settings for one sharing run.
pub struct HostConfig {
    pub port: u16,
    pub username: String,
    pub password: SecretString,
    /// Folder for the Host certificate (the app's private data folder).
    pub data_dir: PathBuf,
    /// When true, each signed-in viewer must be allowed from this computer
    /// before it sees the screen (attended mode). When false, a correct
    /// password is enough (unattended).
    pub require_approval: bool,
    /// Two-step verification: when set, a viewer that passed the password
    /// also needs a remembered device or a correct authenticator code.
    pub second_factor: Option<Arc<totp::Gate>>,
    /// Accept connections only from the Tailscale network (and this computer
    /// itself); anything else is closed before sign-in.
    pub tailnet_only: bool,
    /// The user of the device in control is asked before another one takes
    /// its place (only without `require_approval`).
    pub ask_control: bool,
    /// This computer's sound, for the viewer in control. `None`: not here.
    pub sound: Option<sound::SoundConfig>,
}

/// How long to wait for the person at the computer to allow a viewer before
/// giving up and refusing the connection.
pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(30);

/// "Ask to connect" (no password): besides the password port, the always-on
/// Host listens on [`request_port`] with these fixed, public sign-in details.
/// They are not a secret: anyone who reaches the port can *ask*, and the
/// screen is only shown after the person at the computer allows it.
pub const REQUEST_USERNAME: &str = "ask";
/// See [`REQUEST_USERNAME`].
pub const REQUEST_PASSWORD: &str = "ask-to-connect";

/// The "ask to connect" port that goes with a sharing port (the next one).
pub fn request_port(port: u16) -> u16 {
    port.checked_add(1).unwrap_or(port - 1)
}

/// A running Host. Dropping it (or calling [`HostHandle::stop`]) stops sharing.
pub struct HostHandle {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
    approvals: tokio::sync::mpsc::UnboundedSender<bool>,
    unblock: Arc<std::sync::atomic::AtomicBool>,
    sound: sound::Sound,
    #[cfg(windows)]
    clip: Option<clipboard::ClipHandle>,
}

impl HostHandle {
    /// A handle the person at this computer can use (from another thread) to
    /// let devices blocked after too many wrong passwords try again at once.
    pub fn unblocker(&self) -> Unblocker {
        Unblocker(Arc::clone(&self.unblock))
    }

    /// Allows (`true`) or refuses (`false`) a viewer waiting after
    /// [`HostEvent::ApprovalRequested`]. Ignored if nothing is waiting.
    pub fn approve(&self, allow: bool) {
        let _ = self.approvals.send(allow);
    }

    /// A handle that can answer approvals from another thread (e.g. one
    /// waiting on a popup), without sharing the whole Host handle.
    pub fn approver(&self) -> Approver {
        Approver(self.approvals.clone())
    }

    /// Lets the viewer in control play this computer's sound, or no longer
    /// (also while it is connected).
    pub fn allow_sound(&self, allowed: bool) {
        self.sound.allow(allowed);
    }

    /// Offers these files to the connected viewer, which downloads them. Does
    /// nothing if no viewer is connected or the clipboard channel is not ready.
    #[cfg(windows)]
    pub fn send_files(&self, paths: Vec<PathBuf>) {
        if let Some(c) = &self.clip {
            c.offer_files(paths);
        }
    }

    /// No file sending off Windows (only Windows hosts).
    #[cfg(not(windows))]
    pub fn send_files(&self, _paths: Vec<PathBuf>) {}

    /// Stops sharing at once and closes any viewer's connection.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Clears wrong-password blocks; see [`HostHandle::unblocker`]. Only for the
/// person at this computer: never wire it to anything a viewer can reach.
#[derive(Clone)]
pub struct Unblocker(Arc<std::sync::atomic::AtomicBool>);

impl Unblocker {
    /// Every blocked device may try again; the counts start from zero. Takes
    /// effect at the next connection attempt.
    pub fn unblock(&self) {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Answers [`HostEvent::ApprovalRequested`]; see [`HostHandle::approver`].
#[derive(Clone)]
pub struct Approver(tokio::sync::mpsc::UnboundedSender<bool>);

impl Approver {
    /// Allows (`true`) or refuses (`false`) the waiting viewer.
    pub fn approve(&self, allow: bool) {
        let _ = self.0.send(allow);
    }
}

impl Drop for HostHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// A new random sharing password: 4 groups of 4 letters and digits, easy to
/// type on a phone (about 92 bits; look-alike characters left out).
pub fn generate_password() -> anyhow::Result<SecretString> {
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let rng = ring::rand::SystemRandom::new();
    let mut out = String::with_capacity(19);
    let mut i = 0usize;
    while i < 16 {
        let mut b = [0u8; 1];
        ring::rand::SecureRandom::fill(&rng, &mut b)
            .map_err(|_| anyhow::anyhow!("no randomness"))?;
        // Reject values that would make some characters more likely.
        let limit = 256 - 256 % ALPHABET.len();
        if usize::from(b[0]) >= limit {
            continue;
        }
        if i > 0 && i.is_multiple_of(4) {
            out.push('-');
        }
        out.push(char::from(ALPHABET[usize::from(b[0]) % ALPHABET.len()]));
        i += 1;
    }
    Ok(SecretString::new(out))
}

/// Fingerprint of this computer's Host certificate (created if needed), for the UI.
pub fn fingerprint(data_dir: &std::path::Path) -> anyhow::Result<String> {
    Ok(identity::load_or_create(data_dir)?.fingerprint())
}

/// The Host certificate's fingerprint without reading the private key (for
/// someone who may read the certificate but not the key). Errors if the
/// certificate has not been made yet.
pub fn cert_fingerprint(data_dir: &std::path::Path) -> anyhow::Result<String> {
    identity::cert_fingerprint(data_dir)
}

/// Starts sharing: listens on all network interfaces (the firewall decides who
/// can reach it; the app tells users to use it on their own network or a VPN).
pub fn start<S, I>(
    config: HostConfig,
    source: S,
    sink: I,
    events: mpsc::Sender<HostEvent>,
) -> anyhow::Result<HostHandle>
where
    S: FrameSource + Send + 'static,
    I: InputSink + Send + 'static,
{
    start_on(config, Ipv4Addr::UNSPECIFIED.into(), source, sink, events)
}

/// Largest clipboard text accepted from the viewer, in bytes of UTF-16 (1 MiB).
#[cfg(windows)]
const CLIPBOARD_MAX_BYTES: usize = 1024 * 1024;

/// Like [`start`], on a chosen address (tests use 127.0.0.1).
pub fn start_on<S, I>(
    config: HostConfig,
    ip: std::net::IpAddr,
    source: S,
    sink: I,
    events: mpsc::Sender<HostEvent>,
) -> anyhow::Result<HostHandle>
where
    S: FrameSource + Send + 'static,
    I: InputSink + Send + 'static,
{
    if config.username.trim().is_empty() || config.password.expose().is_empty() {
        anyhow::bail!("a sharing username and password are needed");
    }
    let identity = identity::load_or_create(&config.data_dir)?;
    let acceptor = identity.acceptor()?;

    // Bound here so a busy port is reported at once, and viewers can connect
    // as soon as "Listening" is sent.
    let listener = std::net::TcpListener::bind(SocketAddr::new(ip, config.port))
        .context("the sharing port is in use")?;
    listener.set_nonblocking(true).context("listener")?;
    let port = listener
        .local_addr()
        .map(|a| a.port())
        .unwrap_or(config.port);

    // "Video" picture level: only offered when this computer has an H.264
    // encoder (see video.rs); otherwise nothing changes for any viewer.
    let has_video = video::available();
    let video_link = video::VideoLink::default();
    let video_factory = has_video.then(|| video::VideoFactory::new(video_link.clone()));

    // Approval channel: the UI answers ApprovalRequested through HostHandle.
    let (approve_tx, approve_rx) = tokio::sync::mpsc::unbounded_channel::<bool>();
    let peer = limiter::Peer::default();
    let moved_to = pointer::MovedTo::default();
    let goes_on = Arc::new(AtomicBool::new(false));
    #[cfg(windows)]
    let clip_peer = peer.clone();
    let screen = shared::Screen::new(source);
    let give_way = giveway::GiveWay::default();
    let speeds = beat::Speeds::default();
    let consent = consent::Consent::default();
    let sound = sound::Sound::new(config.sound);
    let hands = hands::Hands::default();
    let approvals = Arc::new(tokio::sync::Mutex::new(approve_rx));
    let display = ScreenDisplay {
        source: Arc::new(Mutex::new(screen.in_control())),
        watching: None,
        consent: consent.clone(),
        sound: Some(sound.clone()),
        give_way: give_way.clone(),
        speeds: speeds.clone(),
        captures: Arc::default(),
        events: events.clone(),
        require_approval: config.require_approval,
        approvals: Arc::clone(&approvals),
        peer: peer.clone(),
        viewer_size: None,
        approved_connection: None,
        video: video_link.clone(),
        own_pointer: false,
        goes_on: Arc::clone(&goes_on),
        tell_version: false,
        can_ask: false,
        plays_sound: false,
        moved_to: moved_to.clone(),
    };
    let username = config.username.trim().to_owned();
    let password = config.password;
    let second_factor = config.second_factor;
    let unblock = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let guard = limiter::Guard::new(limiter::Limiter::new(
        events.clone(),
        peer,
        config.tailnet_only,
        Arc::clone(&unblock),
    ));
    // Only where the password alone opens the screen: where the person at this
    // computer decides, nobody else may end what they allowed.
    let others_may_take_over = !config.require_approval;
    let latecomers = Latecomers {
        asks: config.ask_control.then(|| consent.clone()),
    };

    // Text + file clipboard bridge (Windows only). Files the viewer sends land
    // in a "Received" folder beside the app's data; `clip` lets the app offer
    // files to the viewer through [`HostHandle::send_files`]. The concrete
    // factory (which is `Send`) moves into the host thread and is boxed there,
    // since the boxed trait object itself is not `Send`.
    #[cfg(windows)]
    let host_clip = clipboard::HostClipboard::new(
        clipboard::Viewer {
            peer: clip_peer,
            goes_on: Arc::clone(&goes_on),
            hands: hands.clone(),
        },
        events.clone(),
        config.data_dir.join("Received"),
        CLIPBOARD_MAX_BYTES,
    );
    #[cfg(windows)]
    let clip = Some(host_clip.handle());

    // The server's session future is not `Send`, so it runs on its own thread
    // with a single-threaded runtime.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("runtime")?;
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let ev = events;
    let its_sound = sound.clone();
    let thread = std::thread::Builder::new()
        .name("cipher-desk-host".into())
        .spawn(move || {
            let credentials = Credentials {
                username,
                password: password.expose().to_owned(),
                domain: None,
            };
            drop(password);
            let second_factor = second_factor.map(|g| g as Arc<dyn ironrdp_server::CookieCheck>);
            // Signs in other devices while a viewer is connected; one of them
            // may watch. Each door has a thread of its own, so nobody waits
            // for anybody else.
            let entrance =
                others_may_take_over.then(|| ironrdp_server::Entrance::new(Arc::new(latecomers)));
            let mut threads = Vec::new();
            for door in 0..DOORS {
                let Some((_, doors)) = &entrance else { break };
                let doors = doors.clone();
                let watching = Arc::new(AtomicBool::new(false));
                let peer = limiter::Peer::default();
                let door_guard = guard.for_door(peer.clone(), Arc::clone(&watching));
                let video_link = video::VideoLink::default();
                let display = ScreenDisplay {
                    source: Arc::new(Mutex::new(screen.watching(door))),
                    watching: Some(watching),
                    consent: consent::Consent::default(),
                    // (Whoever only watches doesn't get the sound.)
                    sound: None,
                    give_way: give_way.clone(),
                    speeds: speeds.clone(),
                    captures: Arc::default(),
                    events: ev.clone(),
                    require_approval: false,
                    approvals: Arc::clone(&approvals),
                    peer,
                    viewer_size: None,
                    approved_connection: None,
                    video: video_link.clone(),
                    own_pointer: false,
                    goes_on: Arc::default(),
                    tell_version: false,
                    can_ask: false,
                    plays_sound: false,
                    moved_to: pointer::MovedTo::default(),
                };
                let (acceptor, pub_key) = (acceptor.clone(), identity.pub_key.clone());
                let (second_factor, credentials) = (second_factor.clone(), credentials.clone());
                let serve = move || {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build();
                    let runtime = match runtime {
                        Ok(runtime) => runtime,
                        Err(e) => {
                            tracing::warn!(error = %e, "no answers while a viewer is connected");
                            return;
                        }
                    };
                    let factory = has_video.then(|| video::VideoFactory::new(video_link));
                    // No input and no clipboard: whoever is here only watches.
                    let mut server = RdpServer::builder()
                        .with_addr(SocketAddr::new(ip, port))
                        .with_hybrid(acceptor, pub_key)
                        .with_no_input()
                        .with_display_handler(display)
                        .with_connection_handler(Some(Box::new(door_guard)))
                        .with_gfx_factory(
                            factory
                                .map(|f| Box::new(f) as Box<dyn ironrdp_server::GfxServerFactory>),
                        )
                        .build();
                    server.set_cookie_check(second_factor);
                    server.set_credentials(Some(credentials));
                    runtime.block_on(server.serve_door(&doors));
                };
                let started = std::thread::Builder::new()
                    .name("cipher-desk-door".into())
                    .spawn(serve);
                match started {
                    Ok(thread) => threads.push(thread),
                    Err(e) => tracing::warn!(error = %e, "a door did not open"),
                }
            }
            // Built here: some server parts are not `Send`.
            let builder = RdpServer::builder()
                .with_addr(SocketAddr::new(ip, port))
                .with_hybrid(acceptor, identity.pub_key.clone())
                .with_input_handler(input::Handler {
                    sink,
                    moved_to,
                    consent,
                    sound: its_sound.clone(),
                    hands,
                })
                .with_display_handler(display)
                .with_connection_handler(Some(Box::new(guard)));
            // Clipboard and file transfer are Windows-only (only Windows hosts).
            #[cfg(windows)]
            let builder = builder.with_cliprdr_factory(Some(Box::new(host_clip)));
            let builder = builder.with_sound_factory(its_sound.factory());
            let builder = builder.with_gfx_factory(
                video_factory.map(|f| Box::new(f) as Box<dyn ironrdp_server::GfxServerFactory>),
            );
            let mut server = builder.build();
            server.set_cookie_check(second_factor);
            server.set_credentials(Some(credentials));
            if let Some((entrance, _)) = entrance {
                server.set_entrance(entrance);
            }
            runtime.block_on(async move {
                let listener = match tokio::net::TcpListener::from_std(listener) {
                    Ok(l) => l,
                    Err(e) => {
                        tracing::warn!(error = %e, "listener");
                        let _ = ev.send(HostEvent::Failed {
                            message: "Sharing could not start.".into(),
                        });
                        return;
                    }
                };
                let _ = ev.send(HostEvent::Listening { port });
                tokio::select! {
                    result = server.serve(listener) => {
                        if let Err(e) = result {
                            tracing::warn!(error = %e, "Host stopped");
                            let _ = ev.send(HostEvent::Failed {
                                message: "Sharing stopped because of a network error.".into(),
                            });
                        }
                    }
                    _ = stopped => {}
                }
            });
            // (The server is gone now, and with it the entrance.)
            for thread in threads {
                let _ = thread.join();
            }
        })
        .context("host thread")?;
    Ok(HostHandle {
        stop: Some(stop),
        thread: Some(thread),
        approvals: approve_tx,
        unblock,
        sound,
        #[cfg(windows)]
        clip,
    })
}

/// Other devices looked after at the same time while a viewer is connected:
/// one may watch while the next one gets its answer.
const DOORS: usize = 2;

/// What another device gets that signed in while a viewer is connected.
struct Latecomers {
    /// Set when the one in control is asked first.
    asks: Option<consent::Consent>,
}

impl ironrdp_server::LatecomerPolicy for Latecomers {
    fn answer(
        &self,
        client_name: &str,
        client_build: u32,
        peer: SocketAddr,
        served: SocketAddr,
    ) -> LatecomerAnswer {
        let same_device = peer.ip().to_canonical() == served.ip().to_canonical();
        latecomer_answer(place_wish(client_name, client_build), same_device)
    }

    fn agrees(
        &self,
        client_name: &str,
        client_build: u32,
        peer: SocketAddr,
        served: SocketAddr,
    ) -> Option<std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send>>> {
        let asks = self.asks.as_ref()?;
        // (After its own line broke, a device gets its place back unasked.)
        if !matches!(
            place_wish(client_name, client_build),
            Some(PlaceWish::TakeOver | PlaceWish::TakeControl)
        ) {
            return None;
        }
        // An older viewer doesn't wait for an answer.
        if !rdpv_core::session::asks_for_control(client_name, client_build) {
            return Some(Box::pin(std::future::ready(false)));
        }
        let same_device = peer.ip().to_canonical() == served.ip().to_canonical();
        Some(Box::pin(asks.ask(same_device)))
    }

    fn may_watch(&self, client_name: &str, client_build: u32) -> bool {
        rdpv_core::session::changes_places(client_name, client_build)
    }

    fn only_watches(&self, client_name: &str, client_build: u32) -> bool {
        place_wish(client_name, client_build) == Some(PlaceWish::Watch)
    }
}

fn latecomer_answer(wish: Option<PlaceWish>, same_device: bool) -> LatecomerAnswer {
    match wish {
        Some(PlaceWish::Watch) => LatecomerAnswer::Watch,
        Some(PlaceWish::TakeControl) => LatecomerAnswer::Swap,
        // Its user was asked.
        Some(PlaceWish::TakeOver) => LatecomerAnswer::TakeOver,
        // Its line broke, and the old connection hasn't noticed yet.
        Some(PlaceWish::BackAgain) if same_device => LatecomerAnswer::TakeOver,
        Some(PlaceWish::BackAgain | PlaceWish::IfFree) => LatecomerAnswer::InUse,
        // A viewer that can't ask its user. One that comes back after a break
        // connects once more by itself when its connection just ends.
        None if same_device => LatecomerAnswer::TakeOverQuietly,
        None => LatecomerAnswer::Refuse,
    }
}

// ---------------------------------------------------------------- display

struct ScreenDisplay<S: FrameSource> {
    source: Arc<Mutex<S>>,
    /// For a door: whoever sees this only watches. Set while somebody does.
    watching: Option<Arc<AtomicBool>>,
    /// How a watcher gives way to the one in control.
    give_way: giveway::GiveWay,
    /// How fast each device was before.
    speeds: beat::Speeds,
    /// Asks the user of the viewer in control.
    consent: consent::Consent,
    /// This viewer can ask its user.
    can_ask: bool,
    /// Sends this computer's sound to the viewer in control.
    sound: Option<sound::Sound>,
    /// This viewer can play it.
    plays_sound: bool,
    /// Counts the capture threads started, so only the last one lets go of
    /// the screen when it ends.
    captures: Arc<AtomicU32>,
    events: mpsc::Sender<HostEvent>,
    require_approval: bool,
    approvals: Arc<tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<bool>>>,
    /// Address of the connection being served (set when it is accepted).
    peer: limiter::Peer,
    /// The picture size the viewer agreed to for this session, as it
    /// confirmed it to us. The picture starts from this size, so a screen
    /// change while the session was being set up is still sent as a resize.
    viewer_size: Option<DesktopSize>,
    /// The connection the person at this computer already allowed. A screen
    /// size change restarts the picture within the same connection; it must
    /// not ask again or count as a new viewer.
    approved_connection: Option<u64>,
    /// The graphics pipeline of the current connection ("Video" level).
    video: video::VideoLink,
    /// The viewer draws the mouse pointer itself (see [`pointer`]).
    own_pointer: bool,
    /// The viewer goes on with a file copy after the connection broke.
    goes_on: Arc<AtomicBool>,
    /// The viewer wants to be told this version.
    tell_version: bool,
    /// Where the viewer last moved the pointer to.
    moved_to: pointer::MovedTo,
}

#[async_trait]
impl<S: FrameSource + Send + 'static> RdpServerDisplay for ScreenDisplay<S> {
    async fn size(&mut self) -> DesktopSize {
        let (width, height) = self
            .source
            .lock()
            .map(|mut s| s.size())
            .unwrap_or((1024, 768));
        DesktopSize { width, height }
    }

    fn client_is(&mut self, name: &str, build: u32) {
        self.own_pointer = rdpv_core::session::draws_pointer(name, build);
        let goes_on = rdpv_core::session::goes_on_with_copies(name, build);
        self.goes_on.store(goes_on, Ordering::SeqCst);
        self.tell_version = rdpv_core::session::wants_host_version(name, build);
        self.can_ask = rdpv_core::session::asks_for_control(name, build);
        self.plays_sound = rdpv_core::session::plays_sound(name, build);
    }

    async fn request_initial_size(&mut self, client_size: DesktopSize) -> DesktopSize {
        self.viewer_size = Some(client_size);
        self.size().await
    }

    async fn updates(&mut self) -> anyhow::Result<Box<dyn RdpServerDisplayUpdates>> {
        // Called once a viewer has signed in and the session starts, and again
        // within the same connection after a screen size change. In attended
        // mode, ask the person at this computer before showing the screen, once
        // per connection; a wrong answer or no answer refuses this viewer (the
        // host keeps listening for the next).
        let connection = self.peer.connection();
        let restarted = self.approved_connection == Some(connection);
        if self.require_approval && !restarted {
            // Drop any stale answer from an earlier prompt.
            {
                let mut rx = self.approvals.lock().await;
                while rx.try_recv().is_ok() {}
            }
            let _ = self.events.send(HostEvent::ApprovalRequested {
                address: self.peer.ip(),
            });
            let allowed = {
                let mut rx = self.approvals.lock().await;
                matches!(
                    tokio::time::timeout(APPROVAL_TIMEOUT, rx.recv()).await,
                    Ok(Some(true))
                )
            };
            if !allowed {
                let _ = self.events.send(HostEvent::ViewerDisconnected);
                anyhow::bail!("viewer was not allowed");
            }
        }
        if !restarted {
            self.approved_connection = Some(connection);
            let address = self.peer.ip();
            let _ = self.events.send(match &self.watching {
                Some(watching) => {
                    watching.store(true, Ordering::SeqCst);
                    HostEvent::WatcherConnected { address }
                }
                None => HostEvent::ViewerConnected { address },
            });
        }
        let (tx, rx) = tokio::sync::mpsc::channel::<DisplayUpdate>(16);
        let source = Arc::clone(&self.source);
        let captures = Arc::clone(&self.captures);
        let this = captures.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        let video = self.video.clone();
        let around = video::Around {
            give_way: self.give_way.clone(),
            speeds: self.speeds.clone(),
            device: self.peer.ip(),
        };
        self.consent.viewer_is(self.can_ask.then(|| tx.downgrade()));
        if let Some((x, y)) = rdpv_core::session::host_version_place().filter(|_| self.tell_version)
        {
            let place = ironrdp_pdu::pointer::PointerPositionAttribute { x, y };
            let _ = tx.try_send(DisplayUpdate::PointerPosition(place));
        }
        if let Some(sound) = &self.sound {
            sound.viewer_is(self.plays_sound.then(|| tx.downgrade()));
        }
        let watches = self.watching.is_some();
        if watches {
            let (x, y) = rdpv_core::session::WATCHING_PLACE;
            let place = ironrdp_pdu::pointer::PointerPositionAttribute { x, y };
            let _ = tx.try_send(DisplayUpdate::PointerPosition(place));
        }
        self.start_pointer(&tx);
        // Start from the size the viewer has. If the screen is already
        // different, the first grab sends a resize.
        let size = match self.viewer_size.take() {
            Some(size) => size,
            None => self.size().await,
        };
        // Capture on a plain thread: screen capture is blocking work. It ends by
        // itself when the session ends (the receiver is dropped).
        std::thread::Builder::new()
            .name("cipher-desk-capture".into())
            .spawn(move || {
                // For the log: this device (once per viewer), and its
                // connection for as long as the viewer is here.
                if !restarted {
                    about_this_device();
                }
                let _line = rdpv_core::line::watch(None);
                let in_control = (!watches).then(|| around.give_way.in_control());
                capture_loop(&source, &tx, size, video, watches, around);
                drop(in_control);
                // (A change of the screen's size starts a new thread while
                // this one ends: the screen is in use then.)
                if let Ok(mut s) = source.lock() {
                    if captures.load(Ordering::SeqCst) == this {
                        s.release();
                    }
                }
            })
            .context("capture thread")?;
        Ok(Box::new(Updates { rx }))
    }
}

impl<S: FrameSource> ScreenDisplay<S> {
    /// For a viewer that draws the pointer itself: leaves it out of the
    /// picture and tells the viewer its shape instead. If that is not
    /// possible, and for other viewers, the pointer is in the picture.
    fn start_pointer(&self, tx: &tokio::sync::mpsc::Sender<DisplayUpdate>) {
        let Ok(mut source) = self.source.lock() else {
            return;
        };
        let reads = self.own_pointer.then(|| source.pointer()).flatten();
        let started = reads.is_some_and(|reads| {
            let (updates, moved_to) = (tx.downgrade(), self.moved_to.clone());
            std::thread::Builder::new()
                .name("cipher-desk-pointer".into())
                .spawn(move || pointer::run(reads, &moved_to, &updates))
                .map_err(|e| tracing::warn!(error = %e, "pointer thread did not start"))
                .is_ok()
        });
        source.pointer_in_picture(!started);
        tracing::info!(
            "pointer: {}",
            if started {
                "drawn by the viewer"
            } else {
                "in the picture"
            }
        );
    }
}

/// Writes what this device is to the log, beside the session (some of it can
/// take a moment to read).
fn about_this_device() {
    let spawned = std::thread::Builder::new()
        .name("cipher-desk-about".into())
        .spawn(|| {
            for line in rdpv_core::line::about("sharing") {
                tracing::info!("{line}");
            }
        });
    if let Err(e) = spawned {
        tracing::debug!(error = %e, "device details not read");
    }
}

fn capture_loop<S: FrameSource + Send>(
    source: &Mutex<S>,
    tx: &tokio::sync::mpsc::Sender<DisplayUpdate>,
    size: DesktopSize,
    video: video::VideoLink,
    watches: bool,
    around: video::Around,
) {
    // Watching must not slow down the viewer in control.
    let hurry = || {
        #[cfg(windows)]
        if !watches {
            win::hurry_this_thread();
        }
    };
    hurry();
    // (Its lines in the log are marked.)
    let _span = watches.then(|| tracing::info_span!("watcher").entered());
    // While video runs, a helper reads the next screen picture while the
    // last one is being encoded.
    let ahead = ahead::Ahead::default();
    std::thread::scope(|scope| {
        let helper = std::thread::Builder::new()
            .name("cipher-desk-capture-ahead".into())
            .spawn_scoped(scope, || {
                hurry();
                ahead.run(|follows, on_chip| {
                    let mut s = source.lock().ok()?;
                    Some(s.next_shot(follows.then_some(CAPTURE_INTERVAL), on_chip))
                });
            });
        if let Err(e) = &helper {
            tracing::warn!(error = %e, "screen read-ahead thread did not start");
        }
        // Ends the helper however the loop ends (also on a panic).
        let _stop = StopAhead(&ahead);
        let ahead = helper.is_ok().then_some(&ahead);
        capture_pictures(
            source,
            tx,
            size,
            video::VideoSender::new(video, watches, around),
            ahead,
        );
    });
}

/// Ends the read-ahead helper when dropped.
struct StopAhead<'a>(&'a ahead::Ahead);

impl Drop for StopAhead<'_> {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// A picture read ahead is used only if it is at most this old.
const AHEAD_MAX_AGE: std::time::Duration = std::time::Duration::from_millis(100);

fn capture_pictures<S: FrameSource + Send>(
    source: &Mutex<S>,
    tx: &tokio::sync::mpsc::Sender<DisplayUpdate>,
    mut size: DesktopSize,
    mut video: video::VideoSender,
    ahead: Option<&ahead::Ahead>,
) {
    let mut differ = frames::Differ::default();
    // True while pictures go out as video: when that stops, the usual
    // pictures restart with a whole picture.
    let mut was_video = false;
    // After video stopped: when to send the whole screen once more. The
    // viewer may handle the end of video (which can clear its picture) after
    // the first whole screen, as the two travel separately.
    let mut whole_again_at: Option<std::time::Instant> = None;
    let mut slow_log = timing::SlowLog::default();
    let mut pace = Pace::default();
    loop {
        // Fresh pictures only: wait until everything from the last grab has
        // been taken for sending (the encoder takes the next update only after
        // the previous one is written to the network).
        let waiting = std::time::Instant::now();
        while tx.capacity() < tx.max_capacity() {
            if tx.is_closed() {
                return;
            }
            std::thread::sleep(SEND_WAIT_STEP);
        }
        if tx.is_closed() {
            return;
        }
        let waited = waiting.elapsed();
        let started = std::time::Instant::now();
        // While video runs, the read-ahead helper gets the pictures: each one
        // as soon as the screen changes.
        let video_on = video.active();
        let read_ahead = if video_on {
            ahead.and_then(|a| a.take(AHEAD_MAX_AGE, video.wants_colours(), video.wants_chip()))
        } else {
            if let Some(a) = ahead {
                a.pause();
            }
            None
        };
        let (grab, grabbed) = match read_ahead {
            // Read while the last picture was encoded: how long the read
            // itself took is what the timing summary shows.
            Some(read) => {
                video.note_read_ahead(started.elapsed(), read.colours);
                match read.picture {
                    Ok(Some(new)) => (Ok(Some((new.shot, None))), new.took),
                    Ok(None) => (Ok(None), Duration::ZERO),
                    Err(e) => (Err(e), Duration::ZERO),
                }
            }
            None => {
                let grab = match source.lock() {
                    Ok(mut s) if video_on => s
                        .capture()
                        .map(|frame| frames::Grab::Changed { frame, areas: None }),
                    Ok(mut s) => s.grab(),
                    Err(_) => return,
                };
                let grab = grab.map(|g| match g {
                    frames::Grab::Unchanged => None,
                    frames::Grab::Changed { frame, areas } => {
                        Some((frames::Shot::Memory(frame), areas))
                    }
                });
                (grab, started.elapsed())
            }
        };
        if matches!(grab, Ok(Some(_))) {
            video.note_grab(grabbed);
        }
        if whole_again_at.is_some_and(|t| t <= std::time::Instant::now()) {
            whole_again_at = None;
            for update in differ.whole_again() {
                if tx.blocking_send(DisplayUpdate::Bitmap(update)).is_err() {
                    return;
                }
            }
        }
        match grab {
            // The smoother capture found nothing new: nothing to send, except
            // a picture still owed to a video viewer.
            Ok(None) => {
                // A picture owed to a video viewer, or the encoder still
                // holding the last movement (or the regular whole repaint).
                let back = match video.take_pending() {
                    Some((shot, tries)) => match video.send(shot, tries) {
                        video::Sent::NotVideo(frame) => Some(frame),
                        video::Sent::Video | video::Sent::Later => None,
                    },
                    None => video.idle(),
                };
                if let Some(frame) = back {
                    // Video stopped: the whole screen as usual pictures,
                    // so nothing stays empty on the viewer.
                    if video.take_fell_back() {
                        whole_again_at = Some(std::time::Instant::now() + WHOLE_AGAIN_AFTER);
                    }
                    was_video = false;
                    differ = frames::Differ::default();
                    for update in differ.changes_in(frame, None) {
                        if tx.blocking_send(DisplayUpdate::Bitmap(update)).is_err() {
                            return;
                        }
                    }
                } else if video_on {
                    // Parts that stopped moving still turn exact.
                    video.sharpen();
                    // The helper waited for a change already: look again
                    // straight away (with a short stop, should a source
                    // not wait at all).
                    if started.elapsed() < SEND_WAIT_STEP {
                        std::thread::sleep(SEND_WAIT_STEP);
                    }
                    continue;
                }
            }
            Ok(Some((shot, areas))) => {
                // The screen resolution changed: the viewer is told the new size
                // first, then gets the whole new picture.
                let (width, height) = shot.size();
                if (width, height) != (size.width, size.height) {
                    size = DesktopSize { width, height };
                    if tx.blocking_send(DisplayUpdate::Resize(size)).is_err() {
                        return;
                    }
                }
                // "Video" level: the whole picture goes to the encoder.
                let frame = match video.send(shot, 0) {
                    sent @ (video::Sent::Video | video::Sent::Later) => {
                        was_video = true;
                        if matches!(sent, video::Sent::Video) {
                            video.sharpen();
                        }
                        let rest = pace.rest_after(started, video.interval());
                        video.note_rest(rest);
                        continue;
                    }
                    video::Sent::NotVideo(frame) => frame,
                };
                // Video stopped (or never got going after the viewer prepared
                // for it): start again from the whole screen.
                let fell_back = video.take_fell_back();
                if fell_back {
                    whole_again_at = Some(std::time::Instant::now() + WHOLE_AGAIN_AFTER);
                }
                let whole = fell_back || was_video;
                if whole {
                    was_video = false;
                    differ = frames::Differ::default();
                }
                let compare_start = std::time::Instant::now();
                let updates = differ.changes_in(frame, if whole { None } else { areas.as_deref() });
                let compared = compare_start.elapsed();
                let pixels: u64 = updates
                    .iter()
                    .map(|u| u64::from(u.width.get()) * u64::from(u.height.get()))
                    .sum();
                if timing::is_slow(waited + grabbed + compared) && slow_log.allow() {
                    tracing::debug!(
                        "timing host: waited for previous send {} ms, screen read {} ms, compare {} ms, changed {} px of {}x{}",
                        waited.as_millis(),
                        grabbed.as_millis(),
                        compared.as_millis(),
                        pixels,
                        size.width,
                        size.height,
                    );
                }
                for update in updates {
                    if tx.blocking_send(DisplayUpdate::Bitmap(update)).is_err() {
                        return;
                    }
                }
            }
            // The screen can be briefly unavailable (lock screen, UAC prompt):
            // keep the last picture and try again.
            Err(e) => tracing::debug!(error = %e, "capture failed"),
        }
        continue_after(started);
    }
}

/// After video stops, the whole screen goes out at once and again this much
/// later (see `whole_again_at` in [`capture_loop`]).
const WHOLE_AGAIN_AFTER: std::time::Duration = std::time::Duration::from_secs(1);

/// Waits for what is left of the capture interval (grabbing takes time too).
fn continue_after(started: std::time::Instant) {
    if let Some(rest) = CAPTURE_INTERVAL.checked_sub(started.elapsed()) {
        std::thread::sleep(rest);
    }
}

/// Keeps video at one picture per interval on average. A round
/// that began late (its picture came late, or the one before took long) lets
/// the next begin that much earlier, up to one interval: a fixed rest after
/// each picture made a playing video miss every picture that came a little
/// early.
#[derive(Default)]
struct Pace {
    /// When the current round was allowed to begin.
    due: Option<std::time::Instant>,
}

impl Pace {
    /// When the round after the one that began at `started` may begin.
    fn next(&mut self, started: std::time::Instant, interval: Duration) -> std::time::Instant {
        let next = match self.due {
            Some(due) if due + interval > started => due + interval,
            _ => started,
        };
        self.due = Some(next);
        next
    }

    /// Rests until the next round may begin. Returns how long that was.
    fn rest_after(&mut self, started: std::time::Instant, interval: Duration) -> Duration {
        let rest = self
            .next(started, interval)
            .saturating_duration_since(std::time::Instant::now());
        if !rest.is_zero() {
            std::thread::sleep(rest);
        }
        rest
    }
}

struct Updates {
    rx: tokio::sync::mpsc::Receiver<DisplayUpdate>,
}

#[async_trait]
impl RdpServerDisplayUpdates for Updates {
    // Cancel-safe: `recv` loses nothing when another branch wins a select.
    async fn next_update(&mut self) -> anyhow::Result<Option<DisplayUpdate>> {
        Ok(self.rx.recv().await)
    }
}

#[cfg(test)]
mod tests {
    use super::{Pace, CAPTURE_INTERVAL};
    use std::time::{Duration, Instant};

    /// When rounds begin when each picture comes at `pictures` (ms) and
    /// takes `work` ms, at 30 a second.
    fn rounds(pictures: impl Iterator<Item = u64>, work: u64) -> Vec<u64> {
        rounds_every(CAPTURE_INTERVAL, pictures, work)
    }

    fn rounds_every(every: Duration, pictures: impl Iterator<Item = u64>, work: u64) -> Vec<u64> {
        let zero = Instant::now();
        let at = |ms| zero + Duration::from_millis(ms);
        let mut pace = Pace::default();
        let mut free = zero;
        let mut began = Vec::new();
        for ms in pictures {
            let started = free.max(at(ms));
            began.push(started.duration_since(zero).as_millis() as u64);
            free = pace
                .next(started, every)
                .max(started + Duration::from_millis(work));
        }
        began
    }

    #[test]
    fn another_device_is_asked_first_and_an_old_one_gets_only_its_own_place() {
        use super::{latecomer_answer, LatecomerAnswer as A, PlaceWish as W};
        for (wish, same_device, answer) in [
            (Some(W::IfFree), false, A::InUse),
            (Some(W::IfFree), true, A::InUse),
            (Some(W::Watch), false, A::Watch),
            (Some(W::Watch), true, A::Watch),
            (Some(W::TakeControl), false, A::Swap),
            (Some(W::TakeControl), true, A::Swap),
            (Some(W::TakeOver), false, A::TakeOver),
            (Some(W::TakeOver), true, A::TakeOver),
            (Some(W::BackAgain), false, A::InUse),
            (Some(W::BackAgain), true, A::TakeOver),
            (None, false, A::Refuse),
            (None, true, A::TakeOverQuietly),
        ] {
            assert_eq!(
                latecomer_answer(wish, same_device),
                answer,
                "{wish:?} {same_device}"
            );
        }
    }

    #[test]
    fn a_video_keeps_its_own_beat() {
        // 30 pictures a second, each up to 8 ms early or late, 25 ms of work:
        // no picture waits longer than it came early.
        let comes = |n: u64| n * 34 + [0, 8, 3, 8, 0, 5][n as usize % 6];
        let began = rounds((1..200).map(comes), 25);
        for (n, began) in (1..200).zip(began) {
            assert!(began - comes(n) <= 8, "picture {n}: {} {began}", comes(n));
        }
    }

    #[test]
    fn at_60_a_second_a_60_hz_screen_loses_nothing() {
        // 16.7 ms apart, up to 4 ms late, 12 ms of work each.
        let comes = |n: u64| n * 50 / 3 + [0, 4, 1, 3, 0][n as usize % 5];
        let began = rounds_every(Duration::from_millis(16), (1..600).map(comes), 12);
        for (n, began) in (1..600).zip(began) {
            assert!(began - comes(n) <= 5, "picture {n}: {} {began}", comes(n));
        }
    }

    #[test]
    fn never_more_than_the_full_frame_rate_on_average() {
        // New pictures all the time and no work: only the pace holds it back.
        let began = rounds(std::iter::repeat_n(0, 300), 0);
        let least = (300 - 3) * CAPTURE_INTERVAL.as_millis() as u64;
        assert!(began[299] >= least, "{} < {least}", began[299]);
        // After a quiet time, one picture may follow at once, not a burst.
        let began = rounds([0, 5000, 5000, 5000, 5000].into_iter(), 0);
        assert_eq!(began[1..], [5000, 5000, 5033, 5066]);
    }

    #[test]
    fn generated_passwords_are_long_and_different() {
        let a = super::generate_password().map(|p| p.expose().to_owned());
        let b = super::generate_password().map(|p| p.expose().to_owned());
        let (Ok(a), Ok(b)) = (a, b) else {
            panic!("no password");
        };
        assert_eq!(a.len(), 19);
        assert_eq!(a.matches('-').count(), 3);
        assert_ne!(a, b);
    }
}
