//! RDP session engine (Stage 4).
//!
//! Blocking design: [`connect`] performs TCP → TLS (pinned certificate) →
//! NLA/CredSSP → capability exchange; [`Session`] is then driven by one
//! worker thread that calls [`Session::poll`] in a loop and forwards input.
//!
//! Security properties:
//! - NLA (CredSSP) is mandatory and legacy RDP security is never offered (S1).
//! - The server certificate must match the pin; an unknown or changed
//!   certificate stops the connection before any credentials are sent (S2).
//! - Every network step has a timeout (SF-3).
//! - Errors shown to users are mapped to fixed messages
//!   ([`ConnectionError`]); raw library text is only used for classification.

use core::time::Duration;
use std::io::{self, Write as _};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs as _};
use std::path::PathBuf;

use ironrdp_blocking::Framed;
use ironrdp_cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, FileContentsResponse, FileDescriptor,
    OwnedFormatDataResponse,
};
use ironrdp_cliprdr::CliprdrClient;
use ironrdp_connector::connection_activation::{
    ConnectionActivationFactory, ConnectionActivationState,
};
use ironrdp_connector::{
    ClientConnector, ConnectionResult, Credentials, DesktopSize, Sequence as _,
};
use ironrdp_core::WriteBuf;
use ironrdp_dvc::DrdynvcClient;
use ironrdp_egfx::client::{areas_without, GraphicsPipelineClient, GraphicsPipelineHandler};
use ironrdp_egfx::decode::Yuv420Frame;
use ironrdp_graphics::image_processing::PixelFormat;
use ironrdp_input::{Database, MouseButton, MousePosition, Operation, Scancode, WheelRotations};
use ironrdp_pdu::gcc::{ConnectionType, KeyboardType};
use ironrdp_pdu::geometry::ExclusiveRectangle;
use ironrdp_pdu::rdp::capability_sets::MajorPlatformType;
use ironrdp_pdu::rdp::client_info::{PerformanceFlags, TimezoneInfo};
use ironrdp_session::image::DecodedImage;
use ironrdp_session::{
    ActiveStage, ActiveStageBuilder, ActiveStageOutput, GracefulDisconnectReason,
};

use crate::clipboard::{decode_unicode_text, ClipAction, ClipQueue, ClipboardPolicy, QueueBackend};
use crate::input::{Endpoint, Username};
use crate::profiles::Quality;
use crate::secret::SecretString;
use crate::status::ConnectionError;
use crate::tls;
use crate::wire::{Wake, Wire};

type TlsStream = rustls::StreamOwned<rustls::ClientConnection, Wire>;
type RdpFramed = Framed<TlsStream>;

/// How long one [`Session::poll`] call waits for data before returning.
pub const POLL_INTERVAL: Duration = Duration::from_millis(30);

/// Longest time one [`Session::poll`] call keeps processing when data arrives
/// continuously (a busy screen), so the worker can still send input and see
/// stop requests.
pub const POLL_BUDGET: Duration = Duration::from_millis(50);

/// Everything needed to open a connection.
#[derive(Debug)]
pub struct ConnectParams {
    pub endpoint: Endpoint,
    pub username: Username,
    pub password: SecretString,
    /// Requested desktop size; the server may choose another.
    pub desktop_width: u16,
    pub desktop_height: u16,
    /// Pinned certificate fingerprint for this endpoint, if the user approved one.
    pub pinned_fingerprint: Option<String>,
    /// Timeout for connecting and for each read/write during setup.
    pub connect_timeout: Duration,
    /// Text clipboard sharing (off by default). When off, the clipboard
    /// channel is not even offered to the host.
    pub clipboard: ClipboardPolicy,
    /// Folder where files the remote sends are written. `None` turns file
    /// receiving off (sending is still possible if the policy allows).
    pub receive_dir: Option<PathBuf>,
    /// Picture quality: which codecs the viewer offers and how the host
    /// should compress (see [`picture_settings`]).
    pub quality: Quality,
    /// Share screen: this device's id and the authenticator code, for hosts
    /// with two-step verification. `None` for other computers.
    pub second_factor: Option<crate::second_factor::SecondFactor>,
    /// Share screen: what to do if another device is connected there.
    pub place: PlaceWish,
    /// Share screen: where the shared computer's sound goes, once it is
    /// switched on ([`Session::set_sound`]). `None`: no sound channel.
    pub sound: Option<crate::sound::SoundSink>,
}

/// How long [`Session::admitted`] waits (the host gives another device a few
/// seconds to leave).
const ADMIT_WAIT: Duration = Duration::from_secs(20);
/// How long the user of the device in control has to say whether another one
/// may take control. No answer is a no.
pub const ANSWER_WAIT: Duration = Duration::from_secs(30);

/// What a viewer wants when another device is connected to the shared computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaceWish {
    /// Nothing: its user is asked first.
    #[default]
    IfFree,
    /// Its place: the user of this device chose that.
    TakeOver,
    /// This device's own place, after its line broke.
    BackAgain,
    /// Only to see the screen, beside the other device.
    Watch,
    /// To change places with the device in control, which then watches.
    TakeControl,
}

impl PlaceWish {
    /// Added to the build number the viewer gives (older hosts only look
    /// whether that is large enough).
    const fn mark(self) -> u32 {
        match self {
            Self::IfFree => 0,
            Self::TakeOver => 1 << 20,
            Self::BackAgain => 1 << 21,
            Self::Watch => 1 << 22,
            Self::TakeControl => 1 << 23,
        }
    }
}

/// Share screen: what the viewer that announced this wants if somebody else
/// is connected; `None`: it can't say (before build 1269, or another program).
#[must_use]
pub fn place_wish(client_name: &str, client_build: u32) -> Option<PlaceWish> {
    let marks = PlaceWish::TakeOver.mark()
        | PlaceWish::BackAgain.mark()
        | PlaceWish::Watch.mark()
        | PlaceWish::TakeControl.mark();
    if client_name != CLIENT_NAME || (client_build & !marks) < 1269 {
        return None;
    }
    Some(match client_build & marks {
        0 => PlaceWish::IfFree,
        m if m == PlaceWish::TakeOver.mark() => PlaceWish::TakeOver,
        m if m == PlaceWish::Watch.mark() => PlaceWish::Watch,
        m if m == PlaceWish::TakeControl.mark() => PlaceWish::TakeControl,
        _ => PlaceWish::BackAgain,
    })
}

/// Why [`connect`] did not produce a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectFailure {
    /// First connection: show this fingerprint and ask the user to approve it.
    /// Nothing was sent to the host.
    CertificateNeedsApproval { fingerprint: String },
    /// The certificate differs from the pinned one. Nothing was sent to the host.
    CertificateChanged { pinned: String, presented: String },
    /// Any other failure, as a user-facing error.
    Failed(ConnectionError),
}

impl ConnectFailure {
    /// The user-facing error for this failure.
    pub fn error(&self) -> ConnectionError {
        match self {
            Self::CertificateNeedsApproval { .. } => ConnectionError::CertificateUnknown,
            Self::CertificateChanged { .. } => ConnectionError::CertificateChanged,
            Self::Failed(e) => *e,
        }
    }
}

/// A rectangle of the remote screen that changed (inclusive coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    pub left: u16,
    pub top: u16,
    pub right: u16,
    pub bottom: u16,
}

/// Something that happened during a [`Session::poll`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// Part of the screen changed; read it from [`Session::frame`].
    Updated(Region),
    /// The server changed the desktop size (after a reactivation).
    Resized { width: u16, height: u16 },
    /// The session ended. `None` means the user asked to disconnect.
    Ended(Option<ConnectionError>),
    /// Text copied on the host, allowed by the policy, for the local clipboard.
    RemoteClipboardText(String),
    /// Text copied on the host was larger than the policy allows and was dropped.
    RemoteClipboardTooLarge,
    /// Files or a folder copied on the remote started arriving.
    FilesIncoming { files: usize, bytes: u64 },
    /// Files from the remote are arriving: `percent` done, `done` of `total`
    /// bytes (sent every couple of percent).
    FileProgress { percent: u8, done: u64, total: u64 },
    /// Files this device offered are being copied by the remote: `percent`
    /// done, `done` of `total` bytes (sent every couple of percent).
    SendProgress { percent: u8, done: u64, total: u64 },
    /// A file or folder copied on the remote finished arriving in the
    /// receive folder (one event per top-level item). `path` is where it was
    /// saved (the name may have " (1)" added).
    FileReceived { name: String, path: PathBuf },
    /// The remote mouse pointer has a new shape (or is hidden).
    Pointer(PointerShape),
    /// The remote mouse pointer was moved by the remote computer.
    PointerAt { x: u16, y: u16 },
    /// Share screen: this device only watches; another one is in control.
    Watching,
    /// Share screen: another device wants to take control. Ask the user, and
    /// tell the answer with [`Session::answer_control`].
    ControlAsked,
    /// That question is over (nobody waits for an answer any more).
    ControlAskedNoMore,
    /// The host is a Cipher Desk older than this one; `version` if it said so
    /// (hosts before 1.2.67 don't).
    OlderHost { version: Option<String> },
    /// Share screen: the computer lets this device play its sound, or no
    /// longer. See [`Session::set_sound`].
    SoundOffered(bool),
}

/// What the remote mouse pointer looks like.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PointerShape {
    Hidden,
    /// The usual arrow of this device.
    Usual,
    Picture {
        width: u16,
        height: u16,
        /// Where its tip is.
        hot_x: u16,
        hot_y: u16,
        /// RGBA, not premultiplied, rows from the top.
        rgba: Vec<u8>,
    },
}

/// Result of offering this device's clipboard text to the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardOffer {
    /// The host was told new text is available; it is sent when the host pastes.
    Offered,
    /// Sharing from this device to the host is off for this session.
    Disabled,
    /// Larger than the policy allows; not offered.
    TooLarge,
    /// Same text as last time (or text that just came from the host); nothing to do.
    Unchanged,
}

/// Clipboard state for one session.
struct ClipState {
    policy: ClipboardPolicy,
    queue: ClipQueue,
    /// Text this device currently offers to the host.
    local_text: Option<String>,
    /// Last text received from the host, to avoid echoing it straight back.
    last_remote: Option<String>,
    ready: bool,
    /// Where files the remote sends are written (`None` turns receiving off).
    receive_dir: Option<PathBuf>,
    /// Files this device currently offers to the remote, as advertised.
    outgoing: std::sync::Arc<Vec<crate::xfer::Outgoing>>,
    /// Reads the pieces of `outgoing` the remote asks for.
    pieces: crate::xfer::PieceReader,
    /// Files arriving from the remote (one copy at a time, in pieces).
    receiving: Option<crate::xfer::Receiver>,
    /// How far the remote has got copying `outgoing`.
    sending: crate::xfer::SendProgress,
    /// What `outgoing` was made from.
    sent_paths: Vec<PathBuf>,
    /// The address of a Cipher Desk host: a copy goes on after a break.
    goes_on_with: Option<String>,
    /// Since when files can be copied on this connection, until the first
    /// ones are offered.
    connected: Option<std::time::Instant>,
    /// Files offered once more hold back this device's text when it is first
    /// offered: it would end the copy.
    hold_text: bool,
}

/// The copy that was arriving, or being sent, when a connection broke. Kept
/// while the app runs, for [`crate::xfer::KEEP_HALF`].
static HALF_RECEIVED: std::sync::LazyLock<
    std::sync::Arc<std::sync::Mutex<crate::xfer::Unfinished>>,
> = std::sync::LazyLock::new(std::sync::Arc::default);
static HALF_SENT: std::sync::Mutex<Option<crate::xfer::HalfSent>> = std::sync::Mutex::new(None);

/// Cancels a copy that waits for the connection to come back. Returns
/// whether there was one.
pub fn cancel_waiting_copy() -> bool {
    let sent = HALF_SENT.lock().is_ok_and(|mut h| h.take().is_some());
    let received = HALF_RECEIVED.lock().is_ok_and(|mut u| u.cancel());
    if sent || received {
        tracing::info!("clip: the copy that waited for the connection was cancelled");
    }
    sent || received
}

impl ClipState {
    /// Files that were being sent to this host when the connection broke.
    fn half_sent(&self) -> Option<(Vec<PathBuf>, crate::xfer::SendProgress)> {
        let host = self.goes_on_with.as_deref()?;
        if !self.policy.local_to_host {
            return None;
        }
        HALF_SENT.lock().ok()?.take()?.again(host)
    }
}

impl Drop for ClipState {
    fn drop(&mut self) {
        let Some(host) = self.goes_on_with.take() else {
            return;
        };
        if let Some(rx) = self.receiving.take() {
            crate::xfer::keep_for_a_while(&HALF_RECEIVED, rx, &host);
        }
        if let Some(half) = crate::xfer::HalfSent::of(&self.sent_paths, &self.sending, &host) {
            tracing::info!("clip: files were being sent; they go on after connecting again");
            if let Ok(mut h) = HALF_SENT.lock() {
                *h = Some(half);
            }
        }
    }
}

/// An open RDP session.
pub struct Session {
    framed: RdpFramed,
    stage: ActiveStage,
    image: DecodedImage,
    activation_factory: ConnectionActivationFactory,
    input: Database,
    ended: bool,
    clip: Option<ClipState>,
    /// Timing notes for slow picture decoding: when the current one-second
    /// window started and how many notes were written in it.
    slow_notes: (Option<std::time::Instant>, u32),
    /// Something came from the host since the session began.
    heard: bool,
    /// The user is asked whether another device may take control.
    control_asked: bool,
    /// The user wants to hear the shared computer.
    sound_on: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// This device can play it.
    hears: bool,
    /// The shared computer allows it.
    sound_offered: bool,
    /// Another device's user may have to agree first.
    may_wait: bool,
    /// Events from [`Session::admitted`], for the next poll.
    early: Vec<SessionEvent>,
    /// "Video" level only: what video is doing (see [`Session::video_status`]).
    video: Option<VideoWatch>,
    /// Where this device's time goes per video picture (timing summary).
    loop_stats: LoopStats,
    /// Small messages while someone moves the mouse at the host.
    awake: LineAwake,
    /// Which Cipher Desk the host is.
    host_version: HostVersion,
    /// The host's name or address, as it was given.
    address: String,
    /// Writes changes of this device's connection to the log.
    _line: crate::line::Watch,
}

/// While this device sends nothing, its Wi-Fi or mobile line rests in between
/// and hands over what arrived all at once, so the pointer someone moves at the
/// host would stop and jump. So this device sends something small meanwhile.
/// Only to a Cipher Desk host (see [`Session::host_is_cipher_desk`]).
#[derive(Default)]
struct LineAwake {
    allowed: bool,
    /// When the host last told where its mouse is.
    moved: Option<std::time::Instant>,
    sent: Option<std::time::Instant>,
    /// For the log: since when, and how many messages.
    since: Option<std::time::Instant>,
    count: u32,
}

impl LineAwake {
    /// Between two messages (the session loop may take a little longer).
    const EVERY: std::time::Duration = std::time::Duration::from_millis(18);
    /// The line may rest this long after the last movement.
    const RESTS: std::time::Duration = std::time::Duration::from_secs(2);

    fn moved(&mut self, now: std::time::Instant) {
        if self.allowed {
            self.moved = Some(now);
            self.since.get_or_insert(now);
        }
    }

    /// Whether a message is due now.
    fn due(&mut self, now: std::time::Instant) -> bool {
        let Some(moved) = self.moved else {
            return false;
        };
        if now.saturating_duration_since(moved) >= Self::RESTS {
            if let Some(since) = self.since.take() {
                tracing::info!(
                    "line kept awake for the mouse of the other computer: {} small messages in {:.1} s",
                    self.count,
                    now.saturating_duration_since(since).as_secs_f64()
                );
            }
            self.moved = None;
            self.count = 0;
            return false;
        }
        if self
            .sent
            .is_some_and(|sent| now.saturating_duration_since(sent) < Self::EVERY)
        {
            return false;
        }
        self.sent = Some(now);
        self.count += 1;
        true
    }
}

/// Where the viewer's time goes while video plays, for a summary line in
/// the log every minute: waiting for data from the network, working
/// through what arrived (unpacking and colour conversion included), and
/// handing the changed area to the screen. Times and counts only.
#[derive(Default)]
struct LoopStats {
    since: Option<std::time::Instant>,
    pictures: u64,
    waiting: std::time::Duration,
    working: std::time::Duration,
    work_max: std::time::Duration,
    messages: u32,
    handoff: std::time::Duration,
    handoffs: u32,
    handoff_bytes: u64,
}

impl LoopStats {
    /// Writes the summary once a minute has passed with video pictures.
    fn maybe_log(&mut self) {
        let Some(since) = self.since else {
            return;
        };
        let elapsed = since.elapsed();
        if elapsed < std::time::Duration::from_secs(60) {
            return;
        }
        if self.pictures > 0 {
            let per = u128::from(self.pictures);
            #[allow(clippy::cast_precision_loss)]
            let rate = self.pictures as f64 / elapsed.as_secs_f64();
            tracing::info!(
                "viewer loop: {:.1} video pictures/s; per picture: waiting for the network avg {} ms, working through what arrived avg {} ms ({} messages, longest {} ms), copying for the screen avg {} ms ({} times, {} KB each)",
                rate,
                self.waiting.as_millis() / per,
                self.working.as_millis() / per,
                self.messages,
                self.work_max.as_millis(),
                self.handoff.as_millis() / per,
                self.handoffs,
                self.handoff_bytes / 1024 / u64::from(self.handoffs.max(1)),
            );
        }
        *self = Self::default();
    }
}

impl core::fmt::Debug for Session {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Session")
            .field("width", &self.image.width())
            .field("height", &self.image.height())
            .field("ended", &self.ended)
            .finish_non_exhaustive()
    }
}

/// Opens a session: TCP, pinned TLS, NLA and capability exchange.
pub fn connect(params: ConnectParams) -> Result<Session, ConnectFailure> {
    let ConnectParams {
        endpoint,
        username,
        password,
        desktop_width,
        desktop_height,
        pinned_fingerprint,
        connect_timeout,
        clipboard,
        receive_dir,
        quality,
        second_factor,
        place,
        sound,
    } = params;

    // The log: about this device on top, and never the other one's name.
    crate::private::hide_host(&endpoint.host);
    crate::session_log::set_about(crate::line::about("viewing"));
    let addr = resolve(&endpoint).map_err(ConnectFailure::Failed)?;
    let tcp = TcpStream::connect_timeout(&addr, connect_timeout)
        .map_err(|e| ConnectFailure::Failed(classify_io(&e)))?;
    set_timeouts(&tcp, Some(connect_timeout))
        .map_err(|e| ConnectFailure::Failed(classify_io(&e)))?;
    let client_addr = tcp
        .local_addr()
        .map_err(|e| ConnectFailure::Failed(classify_io(&e)))?;

    let mut config = connector_config(&username, &password, desktop_width, desktop_height, quality);
    config.client_build |= place.mark();
    // The connector holds its own copy of the password until CredSSP is done.
    drop(password);
    let mut connector = ClientConnector::new(config, client_addr);
    if let Some(f) = &second_factor {
        connector = connector.with_redirection_password_cookie(f.encode());
    }
    // "Video" level: the graphics pipeline with Windows' H.264 decoder on
    // this device's graphics chip.
    let video = matches!(quality, Quality::Video).then(|| VideoWatch {
        seen: std::sync::Arc::default(),
        asked: video_wanted(quality),
        started: std::time::Instant::now(),
    });
    if let Some(watch) = video.as_ref().filter(|w| w.asked) {
        connector = connector.with_static_channel(
            DrdynvcClient::new().with_dynamic_channel(
                GraphicsPipelineClient::new(
                    Box::new(VideoHandler(std::sync::Arc::clone(&watch.seen))),
                    rdpv_media::decoder(),
                )
                .with_late_painting(),
            ),
        );
        tracing::info!("video: asking the host for video pictures");
    }
    let hears = sound.is_some();
    let sound_on = std::sync::Arc::<std::sync::atomic::AtomicBool>::default();
    if let Some(sink) = sound {
        connector = connector.with_static_channel(ironrdp_rdpsnd::client::Rdpsnd::new(Box::new(
            crate::sound::Pieces {
                sink,
                on: std::sync::Arc::clone(&sound_on),
                formats: [crate::sound::format()],
            },
        )));
    }
    let clip = if clipboard.is_enabled() {
        let queue = ClipQueue::default();
        connector = connector.with_static_channel(CliprdrClient::new(Box::new(QueueBackend::new(
            std::sync::Arc::clone(&queue),
        ))));
        tracing::info!(
            local_to_host = clipboard.local_to_host,
            host_to_local = clipboard.host_to_local,
            "clip: session starting with clipboard policy"
        );
        Some(ClipState {
            policy: clipboard,
            queue,
            local_text: None,
            last_remote: None,
            ready: false,
            receive_dir,
            outgoing: std::sync::Arc::default(),
            pieces: crate::xfer::PieceReader::default(),
            sending: crate::xfer::SendProgress::default(),
            receiving: None,
            sent_paths: Vec::new(),
            goes_on_with: None,
            connected: None,
            hold_text: false,
        })
    } else {
        None
    };

    let mut framed = Framed::new(tcp);
    let should_upgrade = ironrdp_blocking::connect_begin(&mut framed, &mut connector)
        .map_err(|e| ConnectFailure::Failed(classify_connector(&e)))?;

    let tcp = framed.into_inner_no_leftover();
    let (tls_stream, server_public_key) = tls_upgrade(tcp, &endpoint.host, pinned_fingerprint)?;
    let upgraded = ironrdp_blocking::mark_as_upgraded(should_upgrade, &mut connector);
    let mut framed = Framed::new(tls_stream);

    let mut network_client = sspi::network_client::reqwest_network_client::ReqwestNetworkClient;
    let result: ConnectionResult = ironrdp_blocking::connect_finalize(
        upgraded,
        connector,
        &mut framed,
        &mut network_client,
        endpoint.host.clone().into(),
        server_public_key,
        None,
    )
    .and_then(ironrdp_connector::ConnectionOutcome::into_connected)
    .map_err(|e| ConnectFailure::Failed(classify_connector(&e)))?;

    // From now on reads return quickly, and at once when input waits (see
    // [`crate::wire`]), so the worker can also handle input and stop requests.
    let wire = &mut framed.get_inner_mut().0.sock;
    set_timeouts(wire.tcp(), None)
        .and_then(|()| wire.take_in_ahead(POLL_INTERVAL))
        .map_err(|e| ConnectFailure::Failed(classify_io(&e)))?;

    check_desktop_size(result.desktop_size.width, result.desktop_size.height)
        .map_err(ConnectFailure::Failed)?;
    let image = DecodedImage::new(
        PixelFormat::RgbA32,
        result.desktop_size.width,
        result.desktop_size.height,
    );
    let activation_factory = result.activation_factory.clone();
    let stage = ActiveStageBuilder {
        static_channels: result.static_channels,
        user_channel_id: result.user_channel_id,
        io_channel_id: result.io_channel_id,
        message_channel_id: result.message_channel_id,
        share_id: result.share_id,
        compression_type: result.compression_type,
        enable_server_pointer: result.enable_server_pointer,
        pointer_software_rendering: result.pointer_software_rendering,
    }
    .build();

    Ok(Session {
        framed,
        stage,
        image,
        activation_factory,
        input: Database::new(),
        ended: false,
        clip,
        slow_notes: (None, 0),
        heard: false,
        control_asked: false,
        sound_on,
        hears,
        sound_offered: false,
        may_wait: matches!(place, PlaceWish::TakeOver | PlaceWish::TakeControl),
        early: Vec::new(),
        loop_stats: LoopStats::default(),
        awake: LineAwake::default(),
        host_version: HostVersion::default(),
        video,
        address: endpoint.display(),
        _line: crate::line::watch(Some(addr.ip())),
    })
}

/// True when this connection asks for video pictures: the "Video" level on a
/// device that can show them. Elsewhere "Video" works like Best quality.
fn video_wanted(quality: Quality) -> bool {
    matches!(quality, Quality::Video) && rdpv_media::decoding_available()
}

/// The graphics chip that shows video here, or `None` ("Smooth" then works
/// like Best quality). The first call can take a moment.
#[must_use]
pub fn video_decoder() -> Option<String> {
    rdpv_media::decoder_name()
}

/// How long the host has to start video before the viewer says it didn't.
const VIDEO_START_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Whether a fast-path message only tells about the mouse pointer, which is
/// not part of the picture. Anything unclear counts as a picture.
fn only_the_pointer(message: &[u8]) -> bool {
    use ironrdp_pdu::fast_path::{FastPathHeader, FastPathUpdatePdu, UpdateCode};
    let mut rest = ironrdp_core::ReadCursor::new(message);
    if ironrdp_core::decode_cursor::<FastPathHeader>(&mut rest).is_err() || rest.is_empty() {
        return false;
    }
    while !rest.is_empty() {
        let pointer =
            ironrdp_core::decode_cursor::<FastPathUpdatePdu<'_>>(&mut rest).is_ok_and(|update| {
                matches!(
                    update.update_code,
                    UpdateCode::HiddenPointer
                        | UpdateCode::DefaultPointer
                        | UpdateCode::PositionPointer
                        | UpdateCode::ColorPointer
                        | UpdateCode::CachedPointer
                        | UpdateCode::NewPointer
                        | UpdateCode::LargePointer
                )
            });
        if !pointer {
            return false;
        }
    }
    true
}

/// Video areas with at least this many pixels are worth handing to the
/// graphics chip unconverted ([`ScreenPixels::planes`]).
const PLANES_FROM_PIXELS: usize = 128 * 128;

/// Pixels of a screen area (see [`Session::screen_pixels`]).
pub enum ScreenPixels {
    /// RGBA rows.
    Ready(Vec<u8>),
    /// `area` of a video picture, not converted yet.
    Video {
        picture: std::sync::Arc<Yuv420Frame>,
        area: ExclusiveRectangle,
    },
}

impl ScreenPixels {
    /// The pixels as RGBA rows (converts a video picture: some milliseconds
    /// for a whole screen).
    pub fn into_rgba(self) -> Vec<u8> {
        match self {
            Self::Ready(rgba) => rgba,
            Self::Video { picture, area } => picture.region_to_rgba(&area),
        }
    }

    /// The area of a video picture in the video's own colours, for a
    /// graphics chip to convert (see [`crate::planes`]). `None` for anything
    /// else, and for areas so small that the chip would not save anything.
    pub fn planes(&self) -> Option<Vec<u8>> {
        let Self::Video { picture, area } = self else {
            return None;
        };
        (pixels_in(area) >= PLANES_FROM_PIXELS)
            .then(|| crate::planes::pack(picture, area))
            .flatten()
    }
}

fn exclusive(r: Region) -> ExclusiveRectangle {
    ExclusiveRectangle {
        left: r.left,
        top: r.top,
        right: r.right.saturating_add(1),
        bottom: r.bottom.saturating_add(1),
    }
}

fn overlap(a: &ExclusiveRectangle, b: &ExclusiveRectangle) -> Option<ExclusiveRectangle> {
    let both = ExclusiveRectangle {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    };
    (both.left < both.right && both.top < both.bottom).then_some(both)
}

/// Back from [`exclusive`] (not for empty areas).
fn inclusive(r: &ExclusiveRectangle) -> Region {
    Region {
        left: r.left,
        top: r.top,
        right: r.right.saturating_sub(1),
        bottom: r.bottom.saturating_sub(1),
    }
}

fn pixels_in(r: &ExclusiveRectangle) -> usize {
    usize::from(r.right.saturating_sub(r.left)) * usize::from(r.bottom.saturating_sub(r.top))
}

/// Most parts beside the video that are handed over one by one (each costs
/// the app a little); more are joined, see [`join_parts`].
const MAX_PARTS: usize = 24;
/// More parts than this are not worth sorting out in time for the picture.
const MAX_JOINED: usize = 128;

/// Splits `area` into one box around the video shown in it (`shown`) and the
/// parts to draw over and around it afterwards: everything that is not video.
/// Many small still parts are joined to a few boxes, which then hold some
/// video as well. `None` when there is too little video, or it is too
/// scattered, for that to pay off.
fn split_video(
    area: &ExclusiveRectangle,
    shown: &[ExclusiveRectangle],
) -> Option<(ExclusiveRectangle, Vec<ExclusiveRectangle>)> {
    let shown: Vec<_> = shown.iter().filter_map(|s| overlap(s, area)).collect();
    let video = shown.iter().cloned().reduce(|a, b| around(&a, &b))?;
    if pixels_in(&video) < PLANES_FROM_PIXELS {
        return None;
    }
    let gaps = areas_without(std::slice::from_ref(&video), &shown);
    let beside = areas_without(std::slice::from_ref(area), std::slice::from_ref(&video));
    let empty: usize = gaps.iter().map(pixels_in).sum();
    if empty * 2 > pixels_in(&video) {
        return None;
    }
    let parts: Vec<_> = beside.into_iter().chain(gaps).collect();
    if parts.len() <= MAX_PARTS {
        return Some((video, parts));
    }
    if parts.len() > MAX_JOINED {
        return None;
    }
    let parts = join_parts(parts);
    // The processor makes the colours of the joined boxes: with more than
    // that it may as well make the whole picture.
    let finished: usize = parts.iter().map(pixels_in).sum();
    (finished * 2 <= pixels_in(area)).then_some((video, parts))
}

/// The box around both.
fn around(a: &ExclusiveRectangle, b: &ExclusiveRectangle) -> ExclusiveRectangle {
    ExclusiveRectangle {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

/// Joins `parts` to at most [`MAX_PARTS`] boxes that cover all of them, each
/// time the two whose common box adds the fewest pixels.
fn join_parts(mut parts: Vec<ExclusiveRectangle>) -> Vec<ExclusiveRectangle> {
    while parts.len() > MAX_PARTS {
        let mut best: Option<(usize, usize, usize)> = None;
        for (i, a) in parts.iter().enumerate() {
            for (j, b) in parts.iter().enumerate().skip(i + 1) {
                let extra = pixels_in(&around(a, b)).saturating_sub(pixels_in(a) + pixels_in(b));
                if best.is_none_or(|(least, _, _)| extra < least) {
                    best = Some((extra, i, j));
                }
            }
        }
        let Some((_, i, j)) = best else { break };
        let joined = around(&parts[i], &parts[j]);
        parts.retain(|p| overlap(p, &joined).as_ref() != Some(p));
        parts.push(joined);
    }
    parts
}

/// What the "Video" level is doing in a session (shown on the viewer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoStatus {
    /// Waiting for the host to start video.
    Starting,
    /// Pictures arrive as video, decoded by this graphics chip.
    On { graphics_chip: String },
    /// This device has no graphics chip that can decode video: the usual
    /// pictures (like Best) are shown.
    NotOnThisDevice,
    /// The host did not start video (it has no graphics chip encoder, or it
    /// failed): the usual pictures are shown.
    HostDidNotStart,
    /// Video ran, then the host stopped it: the usual pictures are shown.
    Stopped,
}

/// What the graphics pipeline told us (shared with its handler).
#[derive(Default)]
struct VideoSeen {
    /// Video surfaces the host has on this viewer now.
    surfaces: u32,
    /// Video pictures finished so far (the host's "end of frame").
    pictures_done: u64,
}

struct VideoWatch {
    seen: std::sync::Arc<std::sync::Mutex<VideoSeen>>,
    /// The host was asked for video (this device can decode it).
    asked: bool,
    started: std::time::Instant,
}

/// The graphics pipeline tells us about surfaces and frames; the pictures
/// themselves are painted into the screen picture by the session.
struct VideoHandler(std::sync::Arc<std::sync::Mutex<VideoSeen>>);

impl GraphicsPipelineHandler for VideoHandler {
    fn on_capabilities_confirmed(&mut self, caps: &ironrdp_egfx::pdu::CapabilitySet) {
        tracing::info!(version = ?caps.version(), "video: host confirmed video pictures");
    }

    fn on_surface_created(&mut self, _surface: &ironrdp_egfx::client::Surface) {
        if let Ok(mut s) = self.0.lock() {
            s.surfaces += 1;
        }
    }

    fn on_surface_deleted(&mut self, _surface_id: u16) {
        if let Ok(mut s) = self.0.lock() {
            s.surfaces = s.surfaces.saturating_sub(1);
        }
        tracing::info!("video: the host removed its video surface");
    }

    fn on_frame_complete(&mut self, _frame_id: u32) {
        if let Ok(mut s) = self.0.lock() {
            s.pictures_done += 1;
        }
    }
}

impl Session {
    /// Video pictures finished so far (0 without video).
    fn video_pictures_done(&self) -> u64 {
        self.video
            .as_ref()
            .and_then(|w| w.seen.lock().ok().map(|s| s.pictures_done))
            .unwrap_or(0)
    }

    /// Current desktop size.
    pub fn size(&self) -> (u16, u16) {
        (self.image.width(), self.image.height())
    }

    /// The whole remote screen as RGBA pixels, row by row.
    pub fn frame(&self) -> Vec<u8> {
        let (w, h) = self.size();
        self.region_pixels(Region {
            left: 0,
            top: 0,
            right: w.saturating_sub(1),
            bottom: h.saturating_sub(1),
        })
    }

    /// What the "Video" level is doing; `None` for the other levels.
    pub fn video_status(&self) -> Option<VideoStatus> {
        let watch = self.video.as_ref()?;
        if !watch.asked {
            return Some(VideoStatus::NotOnThisDevice);
        }
        let surfaces = watch.seen.lock().map(|s| s.surfaces).unwrap_or(0);
        let decoded = self.showing_video();
        Some(match (surfaces > 0, decoded) {
            (true, true) => VideoStatus::On {
                graphics_chip: rdpv_media::decoder_name().unwrap_or_default(),
            },
            (false, true) => VideoStatus::Stopped,
            _ if watch.started.elapsed() >= VIDEO_START_WAIT => VideoStatus::HostDidNotStart,
            _ => VideoStatus::Starting,
        })
    }

    /// True once pictures arrive as video ("Video" level). The session
    /// paints them into the screen picture like any other update.
    pub fn showing_video(&self) -> bool {
        self.stage
            .get_dvc::<GraphicsPipelineClient>()
            .is_some_and(|g| g.processor().total_frames_decoded() > 0)
    }

    /// Video pictures can set a new desktop size without the usual
    /// reactivation (the graphics pipeline's reset): report it the same way.
    fn notice_video_resize(&mut self, before: (u16, u16), events: &mut Vec<SessionEvent>) {
        let now = self.size();
        if now != before
            && !events
                .iter()
                .any(|e| matches!(e, SessionEvent::Resized { .. }))
        {
            events.push(SessionEvent::Resized {
                width: now.0,
                height: now.1,
            });
        }
    }

    /// Copies one region out of the frame as tightly packed RGBA rows.
    /// `r` limited to the desktop, or `None` if nothing of it is on screen.
    /// Servers may report regions partly outside the desktop.
    pub fn clamped(&self, r: Region) -> Option<Region> {
        let (w, h) = self.size();
        if w == 0 || h == 0 {
            return None;
        }
        let c = Region {
            left: r.left.min(w - 1),
            right: r.right.min(w - 1),
            top: r.top.min(h - 1),
            bottom: r.bottom.min(h - 1),
        };
        (c.right >= c.left && c.bottom >= c.top).then_some(c)
    }

    /// RGBA pixels of `r` (clamped to the desktop, see [`Session::clamped`]),
    /// row by row.
    pub fn region_pixels(&self, r: Region) -> Vec<u8> {
        self.screen_pixels(r).into_rgba()
    }

    /// The pixels of `r` like [`Session::region_pixels`]. An area showing one
    /// video picture comes as that picture, still to be converted: the caller
    /// can do that on another thread.
    pub fn screen_pixels(&self, r: Region) -> ScreenPixels {
        let Some(r) = self.clamped(r) else {
            return ScreenPixels::Ready(Vec::new());
        };
        let area = exclusive(r);
        let gfx = self.stage.get_dvc::<GraphicsPipelineClient>();
        let Some((picture, shown)) = gfx.as_ref().and_then(|g| g.processor().late_picture()) else {
            return ScreenPixels::Ready(self.image_pixels(r));
        };
        if shown
            .iter()
            .any(|s| overlap(s, &area).as_ref() == Some(&area))
        {
            return ScreenPixels::Video {
                picture: std::sync::Arc::clone(picture),
                area,
            };
        }
        // Partly video: the video parts go over the rest of the screen.
        let mut out = self.image_pixels(r);
        let line = usize::from(area.right - area.left) * 4;
        for part in shown.iter().filter_map(|s| overlap(s, &area)) {
            let width = usize::from(part.right - part.left) * 4;
            let start =
                usize::from(part.top - area.top) * line + usize::from(part.left - area.left) * 4;
            for (i, row) in picture
                .region_to_rgba(&part)
                .chunks_exact(width)
                .enumerate()
            {
                let at = start + i * line;
                if let Some(to) = out.get_mut(at..at + width) {
                    to.copy_from_slice(row);
                }
            }
        }
        ScreenPixels::Ready(out)
    }

    /// The pixels of `r` in parts, to be drawn in this order and shown
    /// together: the video in one part, still in its own colours
    /// ([`ScreenPixels::planes`]), then everything around it and every gap in
    /// it. For a graphics chip that makes the colours: a few squares that are
    /// not video don't send the whole picture back to the processor.
    pub fn screen_parts(&self, r: Region) -> Vec<(Region, ScreenPixels)> {
        let Some(r) = self.clamped(r) else {
            return Vec::new();
        };
        let area = exclusive(r);
        let gfx = self.stage.get_dvc::<GraphicsPipelineClient>();
        let split = gfx.as_ref().and_then(|g| {
            let (picture, shown) = g.processor().late_picture()?;
            let (video, rest) = split_video(&area, shown)?;
            Some((std::sync::Arc::clone(picture), video, rest))
        });
        let Some((picture, video, rest)) = split else {
            return vec![(r, self.screen_pixels(r))];
        };
        let first = (
            inclusive(&video),
            ScreenPixels::Video {
                picture,
                area: video,
            },
        );
        let rest = rest.iter().map(|part| {
            let r = inclusive(part);
            // (A box of joined parts can hold some video too.)
            (r, ScreenPixels::Ready(self.screen_pixels(r).into_rgba()))
        });
        std::iter::once(first).chain(rest).collect()
    }

    /// Paints a video picture that is only kept so far into the screen
    /// picture: something else is about to draw there.
    fn paint_kept_video(&mut self) {
        let Some(mut gfx) = self.stage.get_dvc_mut::<GraphicsPipelineClient>() else {
            return;
        };
        let gfx = gfx.processor_mut();
        if gfx.late_picture().is_none() {
            return;
        }
        gfx.paint_late();
        if let Err(e) = ironrdp_session::composite_graphics_pipeline(gfx, &mut self.image) {
            tracing::warn!(error = %e.report(), "could not paint the last video picture");
        }
    }

    /// `r` (inside the desktop) copied from the screen picture.
    fn image_pixels(&self, r: Region) -> Vec<u8> {
        let w = usize::from(self.size().0);
        let (left, right) = (usize::from(r.left), usize::from(r.right));
        let (top, bottom) = (usize::from(r.top), usize::from(r.bottom));
        let data = self.image.data();
        let stride = w * 4;
        let mut out = Vec::with_capacity((right - left + 1) * (bottom - top + 1) * 4);
        for y in top..=bottom {
            let start = y * stride + left * 4;
            let end = y * stride + (right + 1) * 4;
            if let Some(row) = data.get(start..end) {
                out.extend_from_slice(row);
            }
        }
        out
    }

    /// True once the session has ended.
    pub fn is_ended(&self) -> bool {
        self.ended
    }

    /// Reads and processes what the server sent. Returns after about
    /// [`POLL_INTERVAL`] when nothing arrives, or after [`POLL_BUDGET`] when
    /// data keeps arriving.
    ///
    /// The second value says whether the server has gone quiet (`true`) or
    /// was cut off mid-stream by [`POLL_BUDGET`] while more was still
    /// arriving (`false`). A caller that paints a picture from the pixels
    /// this touches should wait for `true` where it can, so a big update
    /// (e.g. a lossless frame) is shown whole instead of in visible bands.
    ///
    /// It also returns at once when [`Wake::wake`] was called (see
    /// [`Self::woken_by`]), so input is sent without waiting for the host.
    pub fn poll(&mut self) -> (Vec<SessionEvent>, bool) {
        let mut events = std::mem::take(&mut self.early);
        if self.ended {
            return (events, true);
        }
        let started = std::time::Instant::now();
        if self.awake.due(started) {
            if let Err(err) = self.send_sign_of_life() {
                self.end(&mut events, Some(err));
                return (events, true);
            }
        }
        let mut caught_up = false;
        let pictures_before = self.video_pictures_done();
        while started.elapsed() < POLL_BUDGET {
            let read_start = std::time::Instant::now();
            let read = self.framed.read_pdu();
            self.loop_stats.waiting += read_start.elapsed();
            let (action, payload) = match read {
                Ok(pdu) => pdu,
                Err(e) if is_idle_read(&e) => {
                    // Input that waits ends the round early: only a really
                    // quiet moment means that the host has sent everything.
                    let wire = &self.framed.get_inner().0.sock;
                    caught_up = !wire.take_woken() || wire.is_quiet();
                    break;
                }
                Err(e) => {
                    tracing::info!(kind = ?e.kind(), "session read failed");
                    // During a session every network failure is a lost connection,
                    // including keepalive time-outs (it then reconnects, F13).
                    let err = match classify_io(&e) {
                        ConnectionError::Timeout => ConnectionError::ConnectionLost,
                        other => other,
                    };
                    self.end(&mut events, Some(err));
                    caught_up = true;
                    break;
                }
            };
            self.heard = true;
            let size_before = self.size();
            let decode_start = std::time::Instant::now();
            // The usual pictures arrive this way: they go over the video.
            if matches!(action, ironrdp_pdu::Action::FastPath) && !only_the_pointer(&payload) {
                self.paint_kept_video();
            }
            let processed = self.stage.process(
                &mut self.image,
                action,
                &payload,
                self.framed.last_read_at(),
            );
            let took = decode_start.elapsed();
            self.note_slow_decode(took, payload.len());
            self.loop_stats.working += took;
            self.loop_stats.work_max = self.loop_stats.work_max.max(took);
            self.loop_stats.messages += 1;
            let outputs = match processed {
                Ok(o) => o,
                Err(e) => {
                    tracing::warn!(error = %e.report(), "session processing failed");
                    self.end(&mut events, Some(ConnectionError::Unexpected));
                    caught_up = true;
                    break;
                }
            };
            if let Err(err) = self.handle_outputs(outputs, &mut events) {
                self.end(&mut events, Some(err));
                caught_up = true;
                break;
            }
            self.notice_video_resize(size_before, &mut events);
            if let Some(d) = self
                .stage
                .get_dvc_mut::<GraphicsPipelineClient>()
                .and_then(|mut g| g.processor_mut().take_late_damage())
            {
                events.push(SessionEvent::Updated(Region {
                    left: d.left,
                    top: d.top,
                    right: d.right.saturating_sub(1),
                    bottom: d.bottom.saturating_sub(1),
                }));
            }
            if self.ended {
                caught_up = true;
                break;
            }
            // File pieces and clipboard requests are answered between the
            // pictures, not only once a round ends: a slow picture (a big
            // screen on a slow graphics chip) no longer slows a copy down.
            if let Err(err) = self.service_clipboard(&mut events) {
                self.end(&mut events, Some(err));
                caught_up = true;
                break;
            }
            // A whole video picture is ready: show it now. Video keeps
            // arriving, so waiting for a quiet moment (or the budget) would
            // hand only every fourth or fifth picture to the screen.
            if self.video_pictures_done() != pictures_before {
                caught_up = true;
                break;
            }
            // Someone moved the mouse at the remote computer: shown at once.
            // Its places arrive every few milliseconds, so waiting for a quiet
            // moment would show them in bunches and the pointer would jerk.
            if matches!(events.last(), Some(SessionEvent::PointerAt { .. })) {
                self.awake.moved(std::time::Instant::now());
                break;
            }
            // The mouse moved or a key was pressed: that goes out first.
            if self.framed.get_inner().0.sock.take_woken() {
                break;
            }
        }
        if !self.ended {
            if let Err(err) = self.service_clipboard(&mut events) {
                self.end(&mut events, Some(err));
            }
        }
        let picture = events.iter().any(|e| matches!(e, SessionEvent::Updated(_)));
        if self
            .host_version
            .keeps_quiet(picture, std::time::Instant::now())
        {
            events.push(SessionEvent::OlderHost { version: None });
        }
        let new_pictures = self.video_pictures_done().saturating_sub(pictures_before);
        if new_pictures > 0 {
            self.loop_stats.since.get_or_insert(started);
            self.loop_stats.pictures += new_pictures;
        }
        self.loop_stats.maybe_log();
        (events, caught_up)
    }

    /// The host is a Cipher Desk host. It may get small messages that keep this
    /// device's line awake while someone moves the mouse there (other hosts
    /// could answer each with a whole new picture), and a file copy goes on
    /// when the connection broke and is back.
    pub fn host_is_cipher_desk(&mut self) {
        self.awake.allowed = true;
        self.host_version.asked = true;
        if let Some(clip) = self.clip.as_mut() {
            clip.goes_on_with = Some(self.address.clone());
            clip.hold_text = HALF_SENT.lock().is_ok_and(|h| h.is_some());
        }
    }

    /// Share screen: after signing in, waits until it is clear whether this
    /// device gets the screen (any other message comes first then) or another
    /// one has it. Nothing is lost: the next [`Session::poll`] has it all.
    /// The other device's user may be asked first. `waits`: whether this
    /// device's user still does; when not, the session is of no use.
    pub fn admitted(&mut self, waits: &dyn Fn() -> bool) -> Result<(), ConnectionError> {
        let started = std::time::Instant::now();
        let most = if self.may_wait {
            ADMIT_WAIT + ANSWER_WAIT
        } else {
            ADMIT_WAIT
        };
        while !self.heard && !self.ended && started.elapsed() < most && waits() {
            let (events, _) = self.poll();
            self.early = events;
        }
        let answer = self.early.iter().find_map(|e| match e {
            SessionEvent::Ended(Some(
                e @ (ConnectionError::InUse
                | ConnectionError::FreeNow
                | ConnectionError::ControlDeclined),
            )) => Some(*e),
            _ => None,
        });
        answer.map_or(Ok(()), Err)
    }

    /// How many of those messages went out since the mouse there last rested.
    #[must_use]
    pub fn signs_of_life(&self) -> u32 {
        self.awake.count
    }

    /// Tells the host to go on sending pictures, which it does anyway: hosts of
    /// every version take it without doing anything, and it isn't input.
    fn send_sign_of_life(&mut self) -> Result<(), ConnectionError> {
        let message = self
            .stage
            .encode_suppress_output(Some(self.size()))
            .map_err(|_| ConnectionError::Unexpected)?;
        self.write(&message)
    }

    /// From now on `wake` ends the waiting in [`Self::poll`].
    pub fn woken_by(&self, wake: &Wake) {
        self.framed.get_inner().0.sock.woken_by(wake);
    }

    /// Counts one hand-over of changed pixels to the screen (copying them out
    /// and passing them on) for the timing summary.
    pub fn note_handoff(&mut self, took: std::time::Duration, bytes: usize) {
        if self.loop_stats.since.is_some() {
            self.loop_stats.handoff += took;
            self.loop_stats.handoffs += 1;
            self.loop_stats.handoff_bytes += bytes as u64;
        }
    }

    /// Writes a timing note when one message from the host took 40 ms or more
    /// to decode and draw (at most 5 notes a second). Sizes and times only.
    fn note_slow_decode(&mut self, took: std::time::Duration, bytes: usize) {
        if took < std::time::Duration::from_millis(40) {
            return;
        }
        let now = std::time::Instant::now();
        match self.slow_notes.0 {
            Some(start) if now.duration_since(start) < std::time::Duration::from_secs(1) => {
                self.slow_notes.1 += 1;
            }
            _ => self.slow_notes = (Some(now), 1),
        }
        if self.slow_notes.1 <= 5 {
            tracing::debug!(
                "timing viewer: decoding and drawing took {} ms for {} KB",
                took.as_millis(),
                bytes / 1024
            );
        }
    }

    /// Offers this device's clipboard text to the host (if the policy allows).
    /// The text itself is only sent when the host pastes.
    pub fn offer_local_clipboard(
        &mut self,
        text: String,
    ) -> Result<ClipboardOffer, ConnectionError> {
        let Some(clip) = self.clip.as_mut() else {
            return Ok(ClipboardOffer::Disabled);
        };
        if !clip.policy.local_to_host {
            return Ok(ClipboardOffer::Disabled);
        }
        if text.is_empty() {
            return Ok(ClipboardOffer::Unchanged);
        }
        if !clip.policy.fits(&text) {
            return Ok(ClipboardOffer::TooLarge);
        }
        if clip.local_text.as_deref() == Some(text.as_str())
            || clip.last_remote.as_deref() == Some(text.as_str())
        {
            return Ok(ClipboardOffer::Unchanged);
        }
        clip.local_text = Some(text);
        if std::mem::take(&mut clip.hold_text) {
            return Ok(ClipboardOffer::Unchanged);
        }
        if clip.ready {
            self.advertise_local()?;
        }
        Ok(ClipboardOffer::Offered)
    }

    /// Offers files to the remote computer, which downloads them. Does nothing
    /// if clipboard sharing to the remote is off for this connection, or if no
    /// path is a readable file within the size limit.
    /// Stops a copy in progress right now, in either direction.
    ///
    /// Arriving from the remote: the file being written here is removed.
    /// Going to the remote: the files are no longer offered, so the remote's
    /// next request for a piece gets an error and it throws away the file it
    /// was writing. In both cases anything already fully copied is left
    /// alone. Returns whether a copy was stopped (nothing happens if it had
    /// already finished just before this call).
    pub fn cancel_incoming_files(&mut self) -> bool {
        let Some(clip) = self.clip.as_mut() else {
            return false;
        };
        let stopped = clip.receiving.take();
        let was_receiving = stopped.is_some();
        if let Some(rx) = stopped {
            copy_is_over(clip, &rx);
            tracing::info!("clip: file receive cancelled from this side");
        }
        let was_sending = clip.sending.in_progress();
        if was_sending {
            clip.outgoing = std::sync::Arc::default();
            clip.sent_paths.clear();
            clip.sending = crate::xfer::SendProgress::new(&[]);
            tracing::info!("clip: file send cancelled from this side");
        }
        // Just connected again, and the rest not offered yet.
        let was_waiting = clip.goes_on_with.is_some() && cancel_waiting_copy();
        was_receiving || was_sending || was_waiting
    }

    pub fn send_files(&mut self, paths: Vec<PathBuf>) -> Result<(), ConnectionError> {
        self.send_files_from(paths, None)
    }

    /// `before`: how far these files had got when the connection broke.
    fn send_files_from(
        &mut self,
        paths: Vec<PathBuf>,
        before: Option<crate::xfer::SendProgress>,
    ) -> Result<(), ConnectionError> {
        tracing::info!(count = paths.len(), "send_files: viewer→host file copy");
        let descriptors = {
            let Some(clip) = self.clip.as_mut() else {
                tracing::info!("send_files: no clip state, skipping");
                return Ok(());
            };
            if !clip.policy.local_to_host {
                tracing::info!("send_files: local_to_host disabled, skipping");
                return Ok(());
            }
            let files = crate::xfer::offer(&paths);
            if files.is_empty() {
                tracing::info!(count = paths.len(), "send_files: offer() produced no files");
                return Ok(());
            }
            tracing::info!(offered = files.len(), "send_files: files offered");
            let descriptors: Vec<FileDescriptor> =
                files.iter().map(|o| o.descriptor.clone()).collect();
            clip.sending = crate::xfer::SendProgress::new(&files);
            if let Some(before) = before {
                clip.sending.go_on_from(before);
            }
            clip.sent_paths = paths;
            clip.outgoing = std::sync::Arc::new(files);
            descriptors
        };
        let result = self
            .stage
            .get_svc_processor_mut::<CliprdrClient>()
            .ok_or(ConnectionError::Unexpected)
            .and_then(|c| {
                c.initiate_file_copy(descriptors).map_err(|e| {
                    tracing::error!(?e, "send_files: initiate_file_copy failed");
                    ConnectionError::Unexpected
                })
            });
        match result {
            Ok(msgs) => {
                tracing::info!("send_files: initiate_file_copy ok, sending FormatList");
                self.send_svc(msgs)
            }
            Err(e) => Err(e),
        }
    }

    /// Carries out a step of receiving files: ask for the next piece, or
    /// report the finished items.
    fn receive_step(
        &mut self,
        step: crate::xfer::Step,
        events: &mut Vec<SessionEvent>,
    ) -> Result<(), ConnectionError> {
        match step {
            crate::xfer::Step::Request(reqs) => {
                for req in reqs {
                    let msgs = self
                        .stage
                        .get_svc_processor_mut::<CliprdrClient>()
                        .ok_or(ConnectionError::Unexpected)?
                        .request_file_contents(req)
                        .map_err(|_| ConnectionError::Unexpected)?;
                    self.send_svc(msgs)?;
                }
                Ok(())
            }
            crate::xfer::Step::Done(top_level) => {
                tracing::info!(
                    count = top_level.len(),
                    "clip: file receive done, writing to events"
                );
                if let Some(clip) = self.clip.as_mut() {
                    if let Some(rx) = clip.receiving.take() {
                        copy_is_over(clip, &rx);
                    }
                }
                for path in top_level {
                    if path.exists() {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        tracing::info!("clip: a received file or folder is ready");
                        events.push(SessionEvent::FileReceived { name, path });
                    } else {
                        tracing::warn!("clip: a received file does not exist");
                    }
                }
                Ok(())
            }
        }
    }

    /// Tells the host which formats this device offers (plain text or nothing).
    fn advertise_local(&mut self) -> Result<(), ConnectionError> {
        let offer_text = self
            .clip
            .as_ref()
            .is_some_and(|c| c.policy.local_to_host && c.local_text.is_some());
        let formats = if offer_text {
            vec![ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)]
        } else {
            Vec::new()
        };
        let msgs = self
            .stage
            .get_svc_processor_mut::<CliprdrClient>()
            .ok_or(ConnectionError::Unexpected)?
            .initiate_copy(&formats)
            .map_err(|_| ConnectionError::Unexpected)?;
        self.send_svc(msgs)
    }

    fn send_svc(
        &mut self,
        msgs: ironrdp_cliprdr::CliprdrSvcMessages<ironrdp_cliprdr::Client>,
    ) -> Result<(), ConnectionError> {
        let frame = self
            .stage
            .process_svc_processor_messages(msgs)
            .map_err(|_| ConnectionError::Unexpected)?;
        if !frame.is_empty() {
            self.write(&frame)?;
        }
        Ok(())
    }

    /// Acts on what the clipboard channel reported, applying the policy.
    /// A clipboard protocol problem is logged and skipped; only a network
    /// failure ends the session.
    fn service_clipboard(&mut self, events: &mut Vec<SessionEvent>) -> Result<(), ConnectionError> {
        let actions: Vec<ClipAction> = match self.clip.as_ref() {
            Some(c) => c
                .queue
                .lock()
                .map(|mut q| std::mem::take(&mut *q))
                .unwrap_or_default(),
            None => return Ok(()),
        };
        for action in actions {
            match self.handle_clip_action(action, events) {
                Ok(()) | Err(ConnectionError::Unexpected) => {}
                Err(e) => return Err(e),
            }
        }
        self.send_ready_pieces(events)
    }

    /// Sends the file pieces the helper thread has read, in the order the
    /// host asked for them. A piece goes out as soon as it is read, between
    /// the pictures, so a copy runs at the line's speed.
    fn send_ready_pieces(&mut self, events: &mut Vec<SessionEvent>) -> Result<(), ConnectionError> {
        let ready = match self.clip.as_mut() {
            Some(clip) if clip.pieces.waiting() > 0 => clip.pieces.ready(),
            _ => return Ok(()),
        };
        for (request, answer) in ready {
            let response = {
                let Some(clip) = self.clip.as_mut() else {
                    return Ok(());
                };
                match answer {
                    Some(crate::xfer::FileContentsAnswer::Size(size)) => {
                        FileContentsResponse::new_size_response(request.stream_id, size)
                    }
                    Some(crate::xfer::FileContentsAnswer::Data(bytes)) => {
                        let taken = usize::try_from(request.index).ok().and_then(|i| {
                            clip.sending
                                .on_piece(i, request.position, bytes.len() as u64)
                        });
                        if let Some((percent, done, total)) = taken {
                            events.push(SessionEvent::SendProgress {
                                percent,
                                done,
                                total,
                            });
                        }
                        FileContentsResponse::new_data_response(request.stream_id, bytes)
                    }
                    None => FileContentsResponse::new_error(request.stream_id),
                }
            };
            let msgs = match self
                .stage
                .get_svc_processor_mut::<CliprdrClient>()
                .map(|c| c.submit_file_contents(response))
            {
                Some(Ok(msgs)) => msgs,
                _ => continue,
            };
            self.send_svc(msgs)?;
        }
        Ok(())
    }

    fn handle_clip_action(
        &mut self,
        action: ClipAction,
        events: &mut Vec<SessionEvent>,
    ) -> Result<(), ConnectionError> {
        {
            let Some(clip) = self.clip.as_mut() else {
                return Ok(());
            };
            let policy = clip.policy;
            match action {
                ClipAction::AdvertiseLocal => {
                    clip.ready = true;
                    self.advertise_local()?;
                }
                ClipAction::Ready => {
                    clip.connected = Some(std::time::Instant::now());
                    let half = clip.half_sent();
                    clip.hold_text &= half.is_some();
                    match half {
                        Some((paths, before)) => {
                            tracing::info!("clip: offering the files of the broken copy again");
                            self.send_files_from(paths, Some(before))?;
                        }
                        None => self.advertise_local()?,
                    }
                }
                ClipAction::RemoteChanged { has_text } => {
                    tracing::info!(
                        has_text,
                        host_to_local = policy.host_to_local,
                        "clip: host clipboard changed (RemoteChanged)"
                    );
                    if has_text && policy.host_to_local {
                        let msgs = self
                            .stage
                            .get_svc_processor_mut::<CliprdrClient>()
                            .ok_or(ConnectionError::Unexpected)?
                            .initiate_paste(ClipboardFormatId::CF_UNICODETEXT)
                            .map_err(|_| ConnectionError::Unexpected)?;
                        tracing::info!("clip: sent FormatDataRequest for text");
                        self.send_svc(msgs)?;
                    }
                }
                ClipAction::DataRequested(format) => {
                    let text = clip.local_text.clone().filter(|_| policy.local_to_host);
                    let response = match text {
                        Some(t) if format == ClipboardFormatId::CF_UNICODETEXT => {
                            OwnedFormatDataResponse::new_unicode_string(&t)
                        }
                        _ => OwnedFormatDataResponse::new_error(),
                    };
                    let msgs = self
                        .stage
                        .get_svc_processor_mut::<CliprdrClient>()
                        .ok_or(ConnectionError::Unexpected)?
                        .submit_format_data(response)
                        .map_err(|_| ConnectionError::Unexpected)?;
                    self.send_svc(msgs)?;
                }
                ClipAction::DataReceived(Some(bytes)) if policy.host_to_local => {
                    tracing::info!(bytes = bytes.len(), "clip: received format data from host");
                    if bytes.len() > policy.max_bytes + 2 {
                        events.push(SessionEvent::RemoteClipboardTooLarge);
                        return Ok(());
                    }
                    if let Some(text) = decode_unicode_text(&bytes) {
                        if !text.is_empty() {
                            clip.last_remote = Some(text.clone());
                            events.push(SessionEvent::RemoteClipboardText(text));
                        } else {
                            tracing::warn!("clip: received format data decoded to empty text");
                        }
                    } else {
                        tracing::warn!("clip: received format data but unicode decode failed");
                    }
                }
                ClipAction::DataReceived(None) if policy.host_to_local => {
                    tracing::warn!(
                        "clip: host returned error for FormatDataRequest (DataReceived None)"
                    );
                }
                ClipAction::DataReceived(_) => {}
                ClipAction::RemoteFiles(format) => {
                    tracing::info!(
                        ?format,
                        host_to_local = policy.host_to_local,
                        "clip: host offered files (RemoteFiles)"
                    );
                    if policy.host_to_local {
                        let msgs = self
                            .stage
                            .get_svc_processor_mut::<CliprdrClient>()
                            .ok_or(ConnectionError::Unexpected)?
                            .initiate_paste(format)
                            .map_err(|_| ConnectionError::Unexpected)?;
                        tracing::info!("clip: sent FormatDataRequest for file list");
                        self.send_svc(msgs)?;
                    }
                }
                ClipAction::FileList {
                    files,
                    clip_data_id,
                } => {
                    tracing::info!(
                        file_count = files.len(),
                        ?clip_data_id,
                        can_receive = clip.receive_dir.is_some(),
                        host_to_local = policy.host_to_local,
                        "clip: got FileList from host"
                    );
                    if policy.host_to_local {
                        if let Some(dir) = clip.receive_dir.clone() {
                            // A new copy replaces one still arriving, and
                            // the files of earlier copies.
                            clip.receiving = None;
                            let begin = HALF_RECEIVED
                                .lock()
                                .map_err(|_| ConnectionError::Unexpected)?
                                .begin(
                                    files,
                                    clip_data_id,
                                    &dir,
                                    clip.goes_on_with.as_deref(),
                                    clip.connected.take(),
                                );
                            let (rx, step) = match begin {
                                crate::xfer::Begin::New(rx, step) => (rx, step),
                                crate::xfer::Begin::Rest(rx, step) => {
                                    clip.receiving = Some(rx);
                                    return self.receive_step(step, events);
                                }
                                crate::xfer::Begin::Over => return Ok(()),
                            };
                            let count = rx.file_count();
                            tracing::info!(
                                count,
                                total_bytes = rx.total_bytes,
                                "clip: starting file receive"
                            );
                            if count > 0 {
                                events.push(SessionEvent::FilesIncoming {
                                    files: count,
                                    bytes: rx.total_bytes,
                                });
                            }
                            clip.receiving = Some(rx);
                            self.receive_step(step, events)?;
                        } else {
                            tracing::warn!(
                                "clip: FileList received but receive_dir is None, cannot receive"
                            );
                        }
                    }
                }
                ClipAction::FileRequest(request) => {
                    tracing::debug!(
                        stream_id = request.stream_id,
                        index = request.index,
                        outgoing_count = clip.outgoing.len(),
                        local_to_host = policy.local_to_host,
                        "clip: host requesting file data (FileRequest)"
                    );
                    // Read on the helper thread; sent by `send_ready_pieces`.
                    let offered = if policy.local_to_host {
                        std::sync::Arc::clone(&clip.outgoing)
                    } else {
                        std::sync::Arc::default()
                    };
                    clip.pieces.ask(offered, request);
                }
                ClipAction::FileData { stream_id, bytes } => {
                    let mut progress = None;
                    let step = clip.receiving.as_mut().and_then(|rx| {
                        let step = rx.on_data(stream_id, bytes.as_deref());
                        progress = rx.progress();
                        step
                    });
                    if let Some((percent, done, total)) = progress {
                        events.push(SessionEvent::FileProgress {
                            percent,
                            done,
                            total,
                        });
                    }
                    if let Some(step) = step {
                        self.receive_step(step, events)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn handle_outputs(
        &mut self,
        outputs: Vec<ActiveStageOutput>,
        events: &mut Vec<SessionEvent>,
    ) -> Result<(), ConnectionError> {
        for out in outputs {
            match out {
                ActiveStageOutput::ResponseFrame(frame) => self.write(&frame)?,
                ActiveStageOutput::GraphicsUpdate(r) => {
                    events.push(SessionEvent::Updated(Region {
                        left: r.left,
                        top: r.top,
                        right: r.right,
                        bottom: r.bottom,
                    }))
                }
                ActiveStageOutput::Terminate(reason) => {
                    tracing::info!(reason = %reason, "server ended the session");
                    let err = match reason {
                        GracefulDisconnectReason::UserInitiated => None,
                        _ => Some(classify_disconnect_reason(&reason.description())),
                    };
                    self.end(events, err);
                    return Ok(());
                }
                ActiveStageOutput::DeactivateAll => self.reactivate(events).inspect_err(|e| {
                    tracing::info!(error = ?e, "session reactivation failed");
                })?,
                ActiveStageOutput::ServerRedirection(_) => {
                    // Redirection (RD Connection Broker) is not supported yet.
                    return Err(ConnectionError::Unexpected);
                }
                ActiveStageOutput::PointerHidden => {
                    events.push(SessionEvent::Pointer(PointerShape::Hidden));
                }
                ActiveStageOutput::PointerDefault => {
                    events.push(SessionEvent::Pointer(PointerShape::Usual));
                }
                ActiveStageOutput::PointerPosition { x: NOT_A_PLACE, y } => {
                    if let Some(version) = self.host_version.said(y) {
                        events.push(SessionEvent::OlderHost {
                            version: Some(version),
                        });
                    }
                }
                ActiveStageOutput::PointerPosition { x, y } if (x, y) == WATCHING_PLACE => {
                    events.push(SessionEvent::Watching);
                }
                ActiveStageOutput::PointerPosition { x, y } if (x, y) == ASKED_PLACE => {
                    self.control_asked = true;
                    events.push(SessionEvent::ControlAsked);
                }
                ActiveStageOutput::PointerPosition { x, y } if (x, y) == NOT_ASKED_PLACE => {
                    self.control_asked = false;
                    events.push(SessionEvent::ControlAskedNoMore);
                }
                ActiveStageOutput::PointerPosition { x, y } if (x, y) == SOUND_PLACE => {
                    self.sound_offered = self.hears;
                    if !self.hears {
                        continue;
                    }
                    if self.sound_on.load(std::sync::atomic::Ordering::SeqCst) {
                        self.say(SOUND_ON_PLACE)?;
                    }
                    events.push(SessionEvent::SoundOffered(true));
                }
                ActiveStageOutput::PointerPosition { x, y } if (x, y) == NO_SOUND_PLACE => {
                    if std::mem::take(&mut self.sound_offered) {
                        events.push(SessionEvent::SoundOffered(false));
                    }
                }
                ActiveStageOutput::PointerPosition { x, y } => {
                    events.push(SessionEvent::PointerAt { x, y });
                }
                ActiveStageOutput::PointerBitmap(p) => {
                    events.push(SessionEvent::Pointer(pointer_shape(&p)));
                }
                // Monitor layout, auto-reconnect cookies and other
                // notifications are not used by this client yet.
                _ => {}
            }
        }
        Ok(())
    }

    /// Runs the Deactivation-Reactivation Sequence (MS-RDPBCGR 1.3.1.3), which
    /// servers use for example when the desktop size changes.
    fn reactivate(&mut self, events: &mut Vec<SessionEvent>) -> Result<(), ConnectionError> {
        tracing::debug!("server requested reactivation");
        let mut seq = self.activation_factory.create();
        let mut buf = WriteBuf::new();
        loop {
            buf.clear();
            let written = if let Some(hint) = seq.next_pdu_hint() {
                let pdu = read_by_hint_blocking(&mut self.framed, hint)?;
                seq.step(&pdu, self.framed.last_read_at(), &mut buf)
            } else {
                seq.step_no_input(&mut buf)
            }
            .map_err(|e| classify_connector(&e))?;
            if written.size().is_some() {
                self.write(buf.filled())?;
            }
            match seq.connection_activation_state() {
                ConnectionActivationState::Finalized {
                    desktop_size,
                    share_id,
                    static_channel_chunk_size,
                    enable_server_pointer,
                    pointer_software_rendering,
                    ..
                } => {
                    check_desktop_size(desktop_size.width, desktop_size.height)?;
                    self.paint_kept_video();
                    self.image = DecodedImage::new(
                        PixelFormat::RgbA32,
                        desktop_size.width,
                        desktop_size.height,
                    );
                    if !self.stage.reactivate(
                        seq.io_channel_id(),
                        seq.user_channel_id(),
                        share_id,
                        enable_server_pointer,
                        pointer_software_rendering,
                        static_channel_chunk_size,
                    ) {
                        return Err(ConnectionError::Unexpected);
                    }
                    events.push(SessionEvent::Resized {
                        width: desktop_size.width,
                        height: desktop_size.height,
                    });
                    return Ok(());
                }
                ConnectionActivationState::Redirected { .. } => {
                    return Err(ConnectionError::Unexpected)
                }
                _ => {}
            }
        }
    }

    /// Sends keyboard/mouse input to the server.
    pub fn send_input(&mut self, ops: Vec<InputEvent>) -> Result<(), ConnectionError> {
        if self.ended {
            return Err(ConnectionError::ConnectionLost);
        }
        let (w, h) = self.size();

        // SyncLockKeys is handled separately: it produces a Synchronize PDU
        // directly rather than going through the input Database.
        let mut extra: Vec<ironrdp_pdu::input::fast_path::FastPathInputEvent> = Vec::new();
        let regular: Vec<_> = ops
            .into_iter()
            .filter(|op| {
                if let InputEvent::SyncLockKeys {
                    caps_lock,
                    num_lock,
                    scroll_lock,
                } = *op
                {
                    extra.push(ironrdp_input::synchronize_event(
                        scroll_lock,
                        num_lock,
                        caps_lock,
                        false, // kana_lock — not used
                    ));
                    false
                } else {
                    true
                }
            })
            .collect();

        // Send the Synchronize PDU first so the host aligns its lock state
        // before it receives any keystrokes.
        if !extra.is_empty() {
            let outputs = self
                .stage
                .process_fastpath_input(&mut self.image, &extra)
                .map_err(|_| ConnectionError::Unexpected)?;
            let mut ignored = Vec::new();
            self.handle_outputs(outputs, &mut ignored)?;
        }

        let ops = regular.into_iter().filter_map(|op| op.into_operation(w, h));
        let events = self.input.apply(ops);
        if events.is_empty() {
            return Ok(());
        }
        let outputs = self
            .stage
            .process_fastpath_input(&mut self.image, &events)
            .map_err(|_| ConnectionError::Unexpected)?;
        let mut ignored = Vec::new();
        self.handle_outputs(outputs, &mut ignored)
    }

    /// Tells the host what the user said after [`SessionEvent::ControlAsked`].
    /// Does nothing when nobody asks (any more).
    pub fn answer_control(&mut self, yes: bool) -> Result<(), ConnectionError> {
        if self.ended || !std::mem::take(&mut self.control_asked) {
            return Ok(());
        }
        self.say(if yes { YES_PLACE } else { NO_PLACE })
    }

    /// Share screen: switches the shared computer's sound on or off here. It
    /// may be on before the host offers it ([`SessionEvent::SoundOffered`]):
    /// it starts then.
    pub fn set_sound(&mut self, on: bool) -> Result<(), ConnectionError> {
        self.sound_on.store(on, std::sync::atomic::Ordering::SeqCst);
        if self.ended || !self.sound_offered {
            return Ok(());
        }
        self.say(if on { SOUND_ON_PLACE } else { SOUND_OFF_PLACE })
    }

    /// Tells the host something with a place a mouse can't move to.
    fn say(&mut self, (x_position, y_position): (u16, u16)) -> Result<(), ConnectionError> {
        use ironrdp_pdu::input::fast_path::{FastPathInput, FastPathInputEvent};
        use ironrdp_pdu::input::mouse::{MousePdu, PointerFlags};

        // (Not through `send_input`, which would take it for the mouse's.)
        let event = FastPathInputEvent::MouseEvent(MousePdu {
            flags: PointerFlags::MOVE,
            number_of_wheel_rotation_units: 0,
            x_position,
            y_position,
        });
        let input = FastPathInput::new(vec![event]).map_err(|_| ConnectionError::Unexpected)?;
        let message = ironrdp_core::encode_vec(&input).map_err(|_| ConnectionError::Unexpected)?;
        self.write(&message)
    }

    /// Ends the session politely: releases held keys/buttons, asks the server to
    /// shut down, then closes the connection.
    pub fn disconnect(mut self) {
        if self.ended {
            return;
        }
        let release = self.input.release_all();
        if !release.is_empty() {
            if let Ok(outputs) = self.stage.process_fastpath_input(&mut self.image, &release) {
                let mut ignored = Vec::new();
                let _ = self.handle_outputs(outputs, &mut ignored);
            }
        }
        if let Ok(outputs) = self.stage.graceful_shutdown() {
            for out in outputs {
                if let ActiveStageOutput::ResponseFrame(frame) = out {
                    let _ = self.write(&frame);
                }
            }
        }
        let (stream, _) = self.framed.get_inner_mut();
        stream.conn.send_close_notify();
        let _ = stream.flush();
        let _ = stream.sock.tcp().shutdown(std::net::Shutdown::Both);
        self.ended = true;
    }

    fn write(&mut self, frame: &[u8]) -> Result<(), ConnectionError> {
        self.framed.write_all(frame).map_err(|e| {
            tracing::info!(kind = ?e.kind(), bytes = frame.len(), "session write failed");
            classify_io(&e)
        })
    }

    fn end(&mut self, events: &mut Vec<SessionEvent>, err: Option<ConnectionError>) {
        if !self.ended {
            self.ended = true;
            events.push(SessionEvent::Ended(err));
        }
    }
}

/// Input from the UI, in remote-desktop coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
    MouseMove {
        x: u16,
        y: u16,
    },
    MouseDown(PointerButton),
    MouseUp(PointerButton),
    /// Positive = away from the user (scroll up). One notch is 120.
    Wheel {
        vertical: bool,
        delta: i16,
    },
    /// PC/AT set-1 scancode; `extended` for keys such as arrows and right Ctrl.
    KeyDown {
        scancode: u8,
        extended: bool,
    },
    KeyUp {
        scancode: u8,
        extended: bool,
    },
    /// Text typed with an on-screen keyboard or IME.
    Unicode {
        ch: char,
        down: bool,
    },
    /// Sends the viewer's lock-key state to the host so it can align its own
    /// keyboard (CapsLock, NumLock, ScrollLock). Called once at session start.
    SyncLockKeys {
        caps_lock: bool,
        num_lock: bool,
        scroll_lock: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerButton {
    Left,
    Right,
    Middle,
}

impl InputEvent {
    fn into_operation(self, width: u16, height: u16) -> Option<Operation> {
        let button = |b: PointerButton| match b {
            PointerButton::Left => MouseButton::Left,
            PointerButton::Right => MouseButton::Right,
            PointerButton::Middle => MouseButton::Middle,
        };
        Some(match self {
            Self::MouseMove { x, y } => Operation::MouseMove(MousePosition {
                x: x.min(width.saturating_sub(1)),
                y: y.min(height.saturating_sub(1)),
            }),
            Self::MouseDown(b) => Operation::MouseButtonPressed(button(b)),
            Self::MouseUp(b) => Operation::MouseButtonReleased(button(b)),
            Self::Wheel { vertical, delta } => {
                if delta == 0 {
                    return None;
                }
                Operation::WheelRotations(WheelRotations {
                    is_vertical: vertical,
                    rotation_units: delta,
                })
            }
            Self::KeyDown { scancode, extended } => {
                Operation::KeyPressed(Scancode::from_u8(extended, scancode))
            }
            Self::KeyUp { scancode, extended } => {
                Operation::KeyReleased(Scancode::from_u8(extended, scancode))
            }
            Self::Unicode { ch, down: true } => Operation::UnicodeKeyPressed(ch),
            Self::Unicode { ch, down: false } => Operation::UnicodeKeyReleased(ch),
            // Handled before this call in send_input; never reaches here.
            Self::SyncLockKeys { .. } => return None,
        })
    }
}

// ---------------------------------------------------------------------------
// Connection helpers

/// What a quality setting asks of the host: the connection type (Windows
/// Remote Desktop tunes its own compression by it), the codecs offered, the
/// colour depth and which visual effects to leave out.
///
/// - Best: also offers the lossless QOIZ codec, which Cipher Desk Host
///   prefers (exact pixels). Windows Remote Desktop ignores it and uses RemoteFX.
/// - Balanced: RemoteFX, 32-bit colour; Cipher Desk Host then uses its
///   sharpest RemoteFX setting.
/// - Speed: RemoteFX and 16-bit colour (Cipher Desk Host then uses the usual
///   RemoteFX values instead of its sharpest), and no wallpaper, themes or animations on Windows Remote Desktop.
fn picture_settings(
    quality: Quality,
) -> (
    ConnectionType,
    ironrdp_connector::BitmapConfig,
    PerformanceFlags,
) {
    let (connection_type, codec_list, color_depth, effects): (_, &[&str], u32, _) = match quality {
        Quality::Best | Quality::Video => (
            ConnectionType::Lan,
            &["qoiz:on", "qoi:on", "remotefx:on"],
            32,
            PerformanceFlags::default(),
        ),
        Quality::Balanced => (
            ConnectionType::BroadbandHigh,
            &["qoiz:off", "qoi:off", "remotefx:on"],
            32,
            PerformanceFlags::default(),
        ),
        Quality::Speed => (
            ConnectionType::BroadbandLow,
            &["qoiz:off", "qoi:off", "remotefx:on"],
            16,
            PerformanceFlags::DISABLE_WALLPAPER
                | PerformanceFlags::DISABLE_FULLWINDOWDRAG
                | PerformanceFlags::DISABLE_MENUANIMATIONS
                | PerformanceFlags::DISABLE_THEMING
                | PerformanceFlags::DISABLE_CURSOR_SHADOW,
        ),
    };
    let codecs = ironrdp_pdu::rdp::capability_sets::client_codecs_capabilities(codec_list)
        .unwrap_or_else(|_| ironrdp_pdu::rdp::capability_sets::BitmapCodecs(Vec::new()));
    let bitmap = ironrdp_connector::BitmapConfig {
        lossy_compression: !matches!(quality, Quality::Best | Quality::Video),
        color_depth,
        codecs,
        // Drawing orders are for servers without the graphics pipeline: off, as before.
        drawing_orders: false,
    };
    (connection_type, bitmap, effects)
}

#[allow(deprecated)] // enable_audio_playback: still set (off) for clarity; audio_playback_mode is None
fn connector_config(
    username: &Username,
    password: &SecretString,
    width: u16,
    height: u16,
    quality: Quality,
) -> ironrdp_connector::Config {
    let (connection_type, bitmap, performance_flags) = picture_settings(quality);
    // DOMAIN\user -> user + domain; user@domain (UPN) and plain names are passed as typed.
    let (user, domain) = match (&username.domain, username.upn) {
        (Some(d), false) => (username.user.clone(), Some(d.clone())),
        (Some(d), true) => (format!("{}@{}", username.user, d), None),
        (None, _) => (username.user.clone(), None),
    };
    ironrdp_connector::Config {
        credentials: Credentials::UsernamePassword {
            username: user,
            password: password.expose().to_owned(),
        },
        domain,
        // S1: TLS + NLA only; legacy RDP security is never offered.
        enable_tls: false,
        enable_credssp: true,
        enable_standard_rdp_security: false,
        keyboard_type: KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_layout: 0,
        keyboard_functional_keys_count: 12,
        connection_type,
        ime_file_name: String::new(),
        dig_product_id: String::new(),
        desktop_size: DesktopSize {
            width: width.max(200),
            height: height.max(200),
        },
        monitor_layout: None,
        desktop_scale_factor: 0,
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: None,
        monitor_extended_layout: None,
        relative_mouse_input: false,
        // RemoteFX or lossless QOIZ: compact updates instead of large plain
        // bitmaps. Falls back to bitmaps if the host offers neither.
        bitmap: Some(bitmap),
        // Tells a sharing computer that this viewer draws the pointer itself.
        client_build: CLIENT_BUILD,
        // Privacy: a fixed name, so the device's own name is not sent to the host.
        client_name: CLIENT_NAME.to_owned(),
        client_dir: String::new(),
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: ironrdp_pdu::rdp::capability_sets::RailSupportLevel::empty(),
        platform: platform(),
        hardware_id: None,
        request_data: None,
        autologon: false,
        // S3: no sound from other computers, and never this one's microphone.
        // (Share screen has its own switch, see `crate::sound`.)
        enable_audio_playback: false,
        // None: follows enable_audio_playback (off), as before.
        audio_playback_mode: None,
        // The same version the older connector announced.
        rdp_version: ironrdp_pdu::gcc::RdpVersion::V5_PLUS,
        enable_audio_capture: false,
        performance_flags,
        license_cache: None,
        timezone_info: TimezoneInfo::default(),
        compression_type: None,
        // The pointer's shape comes beside the picture; the app draws it.
        enable_server_pointer: true,
        pointer_software_rendering: false,
        multitransport_flags: None,
        // "Video" level only: ask for the graphics pipeline (H.264).
        support_dyn_vc_gfx_protocol: video_wanted(quality),
    }
}

/// A pointer picture from the server, checked before the app uses it.
fn pointer_shape(p: &ironrdp_graphics::pointer::DecodedPointer) -> PointerShape {
    let pixels = usize::from(p.width) * usize::from(p.height);
    if pixels == 0 || p.bitmap_data.chunks_exact(4).all(|px| px[3] == 0) {
        return PointerShape::Hidden;
    }
    if pixels * 4 != p.bitmap_data.len() || p.width > 384 || p.height > 384 {
        return PointerShape::Usual;
    }
    PointerShape::Picture {
        width: p.width,
        height: p.height,
        hot_x: p.hotspot_x.min(p.width - 1),
        hot_y: p.hotspot_y.min(p.height - 1),
        rgba: p.bitmap_data.clone(),
    }
}

/// A pointer place that means something else: the host's version.
const NOT_A_PLACE: u16 = u16::MAX;

/// What a host tells a device that only watches: again a pointer place that
/// can't be one.
pub const WATCHING_PLACE: (u16, u16) = (NOT_A_PLACE - 1, 1);
/// ... and the one in control: its user is asked whether another device may
/// take control, and is no longer asked.
pub const ASKED_PLACE: (u16, u16) = (NOT_A_PLACE - 1, 2);
pub const NOT_ASKED_PLACE: (u16, u16) = (NOT_A_PLACE - 1, 3);
/// The answers: places a mouse can't move to. (Only sent when asked, so only
/// to hosts that know them.)
pub const YES_PLACE: (u16, u16) = (NOT_A_PLACE - 1, 1);
pub const NO_PLACE: (u16, u16) = (NOT_A_PLACE - 1, 2);
/// The host's sound can be heard, or no longer (see [`plays_sound`]).
pub const SOUND_PLACE: (u16, u16) = (NOT_A_PLACE - 1, 4);
pub const NO_SOUND_PLACE: (u16, u16) = (NOT_A_PLACE - 1, 5);
/// The viewer's user switched it on or off. (Only sent once it was offered.)
pub const SOUND_ON_PLACE: (u16, u16) = (NOT_A_PLACE - 1, 3);
pub const SOUND_OFF_PLACE: (u16, u16) = (NOT_A_PLACE - 1, 4);

/// A Cipher Desk version in 16 bits: three for the first number, five for the
/// second, eight for the third.
fn version_code(version: &str) -> Option<u16> {
    let mut parts = version.split('.').map(str::parse::<u16>);
    let mut next = |most: u16| parts.next()?.ok().filter(|n| *n <= most);
    Some((next(7)? << 13) | (next(31)? << 8) | next(255)?)
}

/// What a host tells first a viewer that asks for its version (see
/// [`wants_host_version`]): a pointer place that can't be one.
#[must_use]
pub fn host_version_place() -> Option<(u16, u16)> {
    version_code(env!("CARGO_PKG_VERSION")).map(|code| (NOT_A_PLACE, code))
}

/// Finds out whether the host is an older Cipher Desk.
#[derive(Default)]
struct HostVersion {
    /// It is a Cipher Desk host, and its answer is not known yet.
    asked: bool,
    first_picture: Option<std::time::Instant>,
}

impl HostVersion {
    /// A host that tells its version does so before its first picture.
    const PATIENCE: std::time::Duration = std::time::Duration::from_secs(3);

    /// The host told its version; returned if it is older than this one.
    fn said(&mut self, code: u16) -> Option<String> {
        if !std::mem::take(&mut self.asked) {
            return None;
        }
        let version = format!("{}.{}.{}", code >> 13, (code >> 8) & 31, code & 255);
        tracing::info!(%version, "the shared computer's Cipher Desk");
        let older = version_code(env!("CARGO_PKG_VERSION")).is_some_and(|own| code < own);
        older.then_some(version)
    }

    /// Whether it is clear now (once) that the host won't tell: it is older
    /// than the first version that does.
    fn keeps_quiet(&mut self, picture: bool, now: std::time::Instant) -> bool {
        if !self.asked {
            return false;
        }
        if picture {
            self.first_picture.get_or_insert(now);
        }
        let quiet = self
            .first_picture
            .is_some_and(|t| now.saturating_duration_since(t) >= Self::PATIENCE);
        if quiet {
            self.asked = false;
            tracing::info!("the shared computer has a Cipher Desk before 1.2.67");
        }
        quiet
    }
}

/// The copy `rx` is over: finished, or cancelled here.
fn copy_is_over(clip: &ClipState, rx: &crate::xfer::Receiver) {
    if let Some(host) = &clip.goes_on_with {
        if let Ok(mut u) = HALF_RECEIVED.lock() {
            u.over(rx.items().to_vec(), host);
        }
    }
}

/// The name every viewer gives.
const CLIENT_NAME: &str = "rdpv";
/// The build number this viewer gives: the version it last changed with.
const CLIENT_BUILD: u32 = 1400;
/// The build number of a viewer that draws the mouse pointer itself (older
/// viewers say 0).
const POINTER_BUILD: u32 = 1258;

/// Share screen: whether the viewer that announced this draws the mouse
/// pointer itself, so the picture must not show it.
pub fn draws_pointer(client_name: &str, client_build: u32) -> bool {
    client_name == CLIENT_NAME && client_build >= POINTER_BUILD
}

/// Share screen: whether the viewer that announced this goes on with a file
/// copy after the connection broke (since build 1266).
pub fn goes_on_with_copies(client_name: &str, client_build: u32) -> bool {
    client_name == CLIENT_NAME && client_build >= 1266
}

/// Share screen: whether the viewer that announced this asks its user before
/// another device takes control, and waits for such an answer (since build
/// 1274).
pub fn asks_for_control(client_name: &str, client_build: u32) -> bool {
    client_name == CLIENT_NAME && (client_build & 0xFFFF) >= 1274
}

/// Share screen: whether the viewer that announced this knows what
/// [`SOUND_PLACE`] means (since build 1400).
pub fn plays_sound(client_name: &str, client_build: u32) -> bool {
    client_name == CLIENT_NAME && (client_build & 0xFFFF) >= 1400
}

/// Share screen: whether the viewer that announced this goes on watching by
/// itself when another device takes control (since build 1273).
pub fn changes_places(client_name: &str, client_build: u32) -> bool {
    client_name == CLIENT_NAME && client_build >= 1273
}

/// Share screen: whether the viewer that announced this wants to be told the
/// host's version (since build 1267).
pub fn wants_host_version(client_name: &str, client_build: u32) -> bool {
    client_name == CLIENT_NAME && client_build >= 1267
}

const fn platform() -> MajorPlatformType {
    if cfg!(windows) {
        MajorPlatformType::WINDOWS
    } else if cfg!(target_os = "android") {
        MajorPlatformType::ANDROID
    } else {
        MajorPlatformType::UNIX
    }
}

fn resolve(endpoint: &Endpoint) -> Result<SocketAddr, ConnectionError> {
    (endpoint.host.as_str(), endpoint.port)
        .to_socket_addrs()
        .map_err(|_| ConnectionError::HostNotFound)?
        .next()
        .ok_or(ConnectionError::HostNotFound)
}

fn set_timeouts(tcp: &TcpStream, t: Option<Duration>) -> io::Result<()> {
    tcp.set_read_timeout(t)?;
    tcp.set_write_timeout(Some(Duration::from_secs(10)))?;
    tcp.set_nodelay(true)?;
    set_keepalive(tcp)
}

/// Detects a network that disappears silently (Wi-Fi off, cable out, NAT
/// dropped, a private network link restarting): after 5 s without traffic
/// the system probes every 2 s, and after 3 unanswered probes (about 11 s)
/// reads fail, the session ends with `ConnectionLost` and the app
/// reconnects (F13).
const KEEPALIVE_IDLE: Duration = Duration::from_secs(5);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(2);
const KEEPALIVE_PROBES: u32 = 3;
/// How long data typed into a connection may wait for an answer before the
/// connection counts as lost (Linux and Android; slow mobile lines can stall
/// for a while, so this stays longer than the idle check).
#[cfg(any(target_os = "linux", target_os = "android"))]
const UNANSWERED_DATA_LIMIT: Duration = Duration::from_secs(30);

fn set_keepalive(tcp: &TcpStream) -> io::Result<()> {
    let ka = socket2::TcpKeepalive::new()
        .with_time(KEEPALIVE_IDLE)
        .with_interval(KEEPALIVE_INTERVAL)
        .with_retries(KEEPALIVE_PROBES);
    let sock = socket2::SockRef::from(tcp);
    sock.set_tcp_keepalive(&ka)?;
    // Keepalive only runs while nothing is waiting to be sent. If input was
    // typed into a dead connection, this limits how long unacknowledged data
    // is retried before the connection is declared lost (Linux and Android).
    #[cfg(any(target_os = "linux", target_os = "android"))]
    sock.set_tcp_user_timeout(Some(UNANSWERED_DATA_LIMIT))?;
    Ok(())
}

fn tls_upgrade(
    tcp: TcpStream,
    host: &str,
    pinned: Option<String>,
) -> Result<(TlsStream, Vec<u8>), ConnectFailure> {
    let (config, observed) = tls::client_config(pinned.clone())
        .map_err(|_| ConnectFailure::Failed(ConnectionError::Unexpected))?;
    let name = rustls::pki_types::ServerName::try_from(host.to_owned())
        .map_err(|_| ConnectFailure::Failed(ConnectionError::HostNotFound))?;
    let conn = rustls::ClientConnection::new(std::sync::Arc::new(config), name)
        .map_err(|_| ConnectFailure::Failed(ConnectionError::SecurityNotSupported))?;
    let mut stream = rustls::StreamOwned::new(conn, Wire::new(tcp));

    // Drive the handshake to completion before anything else is sent.
    while stream.conn.is_handshaking() {
        if let Err(e) = stream.conn.complete_io(&mut stream.sock) {
            let presented = observed.lock().ok().and_then(|o| o.fingerprint.clone());
            return Err(match (pinned, presented) {
                (None, Some(fp)) => ConnectFailure::CertificateNeedsApproval { fingerprint: fp },
                (Some(p), Some(fp)) if p != fp => ConnectFailure::CertificateChanged {
                    pinned: p,
                    presented: fp,
                },
                _ if is_timeout(&e) => ConnectFailure::Failed(ConnectionError::Timeout),
                _ => ConnectFailure::Failed(ConnectionError::SecurityNotSupported),
            });
        }
    }
    let cert = stream
        .conn
        .peer_certificates()
        .and_then(|c| c.first())
        .ok_or(ConnectFailure::Failed(
            ConnectionError::SecurityNotSupported,
        ))?;
    let key = server_public_key(cert.as_ref()).ok_or(ConnectFailure::Failed(
        ConnectionError::SecurityNotSupported,
    ))?;
    Ok((stream, key))
}

/// The certificate's subject public key, which CredSSP binds to (MS-CSSP).
pub(crate) fn server_public_key(cert_der: &[u8]) -> Option<Vec<u8>> {
    use x509_cert::der::Decode as _;
    let cert = x509_cert::Certificate::from_der(cert_der).ok()?;
    cert.tbs_certificate()
        .subject_public_key_info()
        .subject_public_key
        .as_bytes()
        .map(<[u8]>::to_vec)
}

fn read_by_hint_blocking(
    framed: &mut RdpFramed,
    hint: &dyn ironrdp_pdu::PduHint,
) -> Result<bytes::Bytes, ConnectionError> {
    // Reads during reactivation may span several poll intervals.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        match framed.read_by_hint(hint) {
            Ok(pdu) => return Ok(pdu),
            Err(e) if is_idle_read(&e) && std::time::Instant::now() < deadline => continue,
            Err(e) => return Err(classify_io(&e)),
        }
    }
}

/// Largest desktop accepted from a server: 8K (7680 × 4320 pixels, about
/// 133 MB as RGBA), and no side over 8192, the RDP maximum. A hostile or broken
/// server could otherwise announce 65535 × 65535 and make the app try to
/// allocate 17 GB, which would crash it.
pub const MAX_DESKTOP_PIXELS: u32 = 7680 * 4320;
pub const MAX_DESKTOP_SIDE: u16 = 8192;

pub(crate) fn check_desktop_size(width: u16, height: u16) -> Result<(), ConnectionError> {
    let ok = (1..=MAX_DESKTOP_SIDE).contains(&width)
        && (1..=MAX_DESKTOP_SIDE).contains(&height)
        && u32::from(width) * u32::from(height) <= MAX_DESKTOP_PIXELS;
    if ok {
        Ok(())
    } else {
        tracing::warn!(width, height, "server announced an unusable desktop size");
        Err(ConnectionError::Unexpected)
    }
}

/// Any kind of time-out (used while connecting, where both mean "no answer").
fn is_timeout(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

/// A read during the session that simply found no data within the read timeout.
///
/// On Unix a read timeout is reported as `WouldBlock`; `TimedOut` there means
/// the keepalive probes went unanswered, i.e. the connection is dead. Windows
/// reports read timeouts as `TimedOut` (WSAETIMEDOUT) and keepalive failure as
/// a reset or abort, which are classified as `ConnectionLost`.
fn is_idle_read(e: &io::Error) -> bool {
    if cfg!(windows) {
        is_timeout(e)
    } else {
        e.kind() == io::ErrorKind::WouldBlock
    }
}

// ---------------------------------------------------------------------------
// Error classification (internal text -> fixed user-facing error)

fn classify_io(e: &io::Error) -> ConnectionError {
    use io::ErrorKind as K;
    match e.kind() {
        K::ConnectionRefused => ConnectionError::HostRefused,
        K::TimedOut | K::WouldBlock => ConnectionError::Timeout,
        K::HostUnreachable | K::NetworkUnreachable => ConnectionError::Timeout,
        K::ConnectionReset
        | K::ConnectionAborted
        | K::BrokenPipe
        | K::UnexpectedEof
        | K::NotConnected
        | K::NetworkDown => ConnectionError::ConnectionLost,
        _ => ConnectionError::Unexpected,
    }
}

fn classify_connector(e: &ironrdp_connector::ConnectorError) -> ConnectionError {
    use ironrdp_connector::ConnectorErrorKind as K;
    match e.kind() {
        K::Negotiation(_) => ConnectionError::SecurityNotSupported,
        K::AccessDenied => ConnectionError::AccountProblem,
        _ => {
            // Find an underlying I/O error first (timeouts, resets).
            let mut src: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(e);
            while let Some(s) = src {
                if let Some(io) = s.downcast_ref::<io::Error>() {
                    return classify_io(io);
                }
                src = s.source();
            }
            let text = format!("{}", e.report());
            classify_text(&text)
        }
    }
}

/// Classifies authentication/negotiation failures from library error text,
/// using Windows NTSTATUS codes. The text itself is never shown to users.
pub(crate) fn classify_text(text: &str) -> ConnectionError {
    let t = text.to_ascii_lowercase();
    const ACCOUNT: &[&str] = &[
        "c0000234", // STATUS_ACCOUNT_LOCKED_OUT
        "c0000072", // STATUS_ACCOUNT_DISABLED
        "c0000193", // STATUS_ACCOUNT_EXPIRED
        "c0000071", // STATUS_PASSWORD_EXPIRED
        "c0000224", // STATUS_PASSWORD_MUST_CHANGE
        "c000006e", // STATUS_ACCOUNT_RESTRICTION
        "c000006f", // STATUS_INVALID_LOGON_HOURS
        "c0000070", // STATUS_INVALID_WORKSTATION
        "c000015b", // STATUS_LOGON_TYPE_NOT_GRANTED
    ];
    // Wrong username/password: STATUS_LOGON_FAILURE (Windows), SEC_E_LOGON_DENIED and the
    // variant some servers send with a Win32 facility (e.g. IronRDP-based hosts).
    if t.contains("c000006d")
        || t.contains("8009030c")
        || t.contains("c007030c")
        || t.contains("logon_failure")
        || t.contains("logon failure")
        || t.contains("logon_denied")
    {
        ConnectionError::WrongCredentials
    } else if ACCOUNT.iter().any(|c| t.contains(c)) {
        ConnectionError::AccountProblem
    } else if t.contains("negotiation")
        || t.contains("hybrid_required")
        || t.contains("ssl_not_allowed")
        // The host offered only legacy security, which this client never accepts (S1).
        || t.contains("but server selected")
        || t.contains("standard_rdp_security")
    {
        ConnectionError::SecurityNotSupported
    } else if t.contains("timed out") || t.contains("timeout") {
        ConnectionError::Timeout
    } else {
        ConnectionError::Unexpected
    }
}

/// Maps a server disconnect reason to a user-facing error.
pub(crate) fn classify_disconnect_reason(text: &str) -> ConnectionError {
    let t = text.to_ascii_lowercase();
    if t.contains("no available endpoints") {
        ConnectionError::InUse
    } else if t.contains("connection was being redirected") {
        ConnectionError::FreeNow
    } else if t.contains("disconnecting from the connection broker") {
        ConnectionError::ControlTaken
    } else if t.contains("connection has been canceled") {
        ConnectionError::ControlDeclined
    } else if t.contains("idle") {
        ConnectionError::IdleTimeout
    } else if t.contains("another") || t.contains("replaced") || t.contains("other connection") {
        ConnectionError::SessionTakenOver
    } else if t.contains("denied the connection") {
        ConnectionError::AccessDeclined
    } else if t.contains("enter their credentials") {
        ConnectionError::CodeNeeded
    } else {
        ConnectionError::DisconnectedByHost
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_wish_for_the_place_travels_with_the_build_number() {
        for wish in [
            PlaceWish::IfFree,
            PlaceWish::TakeOver,
            PlaceWish::BackAgain,
            PlaceWish::Watch,
            PlaceWish::TakeControl,
        ] {
            let build = CLIENT_BUILD | wish.mark();
            assert_eq!(place_wish(CLIENT_NAME, build), Some(wish));
            // Hosts since 1.2.58 still see a viewer that is new enough.
            assert!(draws_pointer(CLIENT_NAME, build));
            assert!(goes_on_with_copies(CLIENT_NAME, build));
            assert!(wants_host_version(CLIENT_NAME, build));
        }
        assert_eq!(place_wish(CLIENT_NAME, 1267), None);
        assert_eq!(place_wish("other", CLIENT_BUILD), None);
    }

    #[test]
    fn only_best_quality_offers_the_lossless_codec() {
        use ironrdp_pdu::rdp::capability_sets::CodecProperty;
        let offers = |q: Quality| {
            let (_, bitmap, _) = picture_settings(q);
            let has =
                |f: fn(&CodecProperty) -> bool| bitmap.codecs.0.iter().any(|c| f(&c.property));
            (
                has(|p| matches!(p, CodecProperty::QoiZ)),
                has(|p| matches!(p, CodecProperty::RemoteFx(_))),
                bitmap.color_depth,
            )
        };
        assert_eq!(offers(Quality::Best), (true, true, 32));
        assert_eq!(offers(Quality::Balanced), (false, true, 32));
        assert_eq!(offers(Quality::Speed), (false, true, 16));
        // Smooth asks the host for exactly what Best asks for.
        assert_eq!(offers(Quality::Video), offers(Quality::Best));
    }

    #[test]
    fn a_video_with_still_squares_is_split_without_missing_anything() {
        use super::{areas_without, overlap, pixels_in, split_video, ExclusiveRectangle};
        let rect = |left, top, right, bottom| ExclusiveRectangle {
            left,
            top,
            right,
            bottom,
        };
        let screen = rect(0, 0, 1920, 1080);
        // A video with two still squares in it, beside a still margin.
        let video = rect(100, 50, 1800, 1000);
        let still = [rect(640, 320, 704, 384), rect(1728, 936, 1800, 1000)];
        let shown = areas_without(std::slice::from_ref(&video), &still);
        let (found, rest) = split_video(&screen, &shown).unwrap_or_else(|| panic!("not split"));
        assert_eq!(found, video);
        // The rest is exactly what is not video, each pixel once.
        let sum: usize = rest.iter().map(pixels_in).sum();
        let shown_sum: usize = shown.iter().map(pixels_in).sum();
        assert_eq!(sum + shown_sum, pixels_in(&screen));
        for (i, a) in rest.iter().enumerate() {
            assert!(shown
                .iter()
                .chain(&rest[..i])
                .all(|b| overlap(a, b).is_none()));
        }
        // Only the asked area counts.
        let (found, rest) =
            split_video(&rect(200, 100, 600, 300), &shown).unwrap_or_else(|| panic!("not split"));
        assert_eq!((found, rest.len()), (rect(200, 100, 600, 300), 0));
        // Not worth it: no video there, very little, or very scattered.
        assert!(split_video(&rect(0, 0, 90, 1080), &shown).is_none());
        assert!(split_video(&screen, &[rect(0, 0, 64, 64)]).is_none());
        assert!(split_video(&screen, &[rect(0, 0, 64, 64), rect(1800, 900, 1900, 1000)]).is_none());
        let dots: Vec<_> = (0..30).map(|i| rect(i * 64, 0, i * 64 + 30, 600)).collect();
        assert!(split_video(&screen, &dots).is_none());
    }

    #[test]
    fn many_still_squares_beside_a_video_are_joined_to_a_few_parts() {
        use super::{areas_without, overlap, pixels_in, split_video, ExclusiveRectangle};
        let rect = |left, top, right, bottom| ExclusiveRectangle {
            left,
            top,
            right,
            bottom,
        };
        let screen = rect(0, 0, 2560, 1440);
        // Groups of still squares all over a video that fills the screen.
        let still: Vec<_> = (0..44u16)
            .map(|i| {
                let (x, y) = (i * 7 % 39 * 64, i * 5 % 21 * 64);
                rect(x, y, x + 128, y + 64)
            })
            .collect();
        let shown = areas_without(std::slice::from_ref(&screen), &still);
        let (video, parts) = split_video(&screen, &shown).unwrap_or_else(|| panic!("not split"));
        assert_eq!(video, screen);
        assert!(parts.len() <= 24, "{} parts", parts.len());
        // Every still square is drawn after the video, and most of the
        // screen stays with the graphics chip.
        assert!(areas_without(&still, &parts).is_empty());
        let finished: usize = parts.iter().map(pixels_in).sum();
        assert!(finished * 2 <= pixels_in(&screen));
        assert!(parts
            .iter()
            .all(|p| overlap(p, &screen).as_ref() == Some(p)));
    }

    #[test]
    fn an_older_host_is_noticed_once() {
        use super::{version_code, HostVersion};
        use std::time::{Duration, Instant};
        assert!(version_code("1.2.67") < version_code("1.2.100"));
        assert!(version_code("1.2.255") < version_code("1.3.0"));
        assert!(version_code("1.31.9") < version_code("2.0.0"));
        assert_eq!(version_code("1.2.256"), None);
        let code = |v| version_code(v).unwrap_or_else(|| panic!("{v} does not fit"));
        let own = code(env!("CARGO_PKG_VERSION"));
        let asked = || HostVersion {
            asked: true,
            ..HostVersion::default()
        };
        assert_eq!(asked().said(own), None);
        assert_eq!(asked().said(own + 1), None, "a newer one");
        let before = code("1.2.66");
        assert_eq!(asked().said(before).as_deref(), Some("1.2.66"));

        let t = Instant::now();
        let mut v = asked();
        // Somebody there may still have to allow the connection.
        assert!(!v.keeps_quiet(false, t + Duration::from_secs(60)));
        assert!(!v.keeps_quiet(true, t + Duration::from_secs(60)));
        assert!(!v.keeps_quiet(false, t + Duration::from_secs(62)));
        assert!(v.keeps_quiet(false, t + Duration::from_secs(63)));
        assert!(!v.keeps_quiet(true, t + Duration::from_secs(99)), "once");
        let mut v = asked();
        v.said(own);
        v.keeps_quiet(true, t);
        assert!(!v.keeps_quiet(true, t + Duration::from_secs(9)));
        assert!(!HostVersion::default().keeps_quiet(true, t), "another host");
    }

    #[test]
    fn the_line_is_kept_awake_only_while_the_mouse_there_moves() {
        use super::LineAwake;
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut awake = LineAwake::default();
        awake.moved(at(0));
        assert!(!awake.due(at(0)), "another kind of host");
        awake.allowed = true;
        assert!(!awake.due(at(0)), "nobody moved it");
        awake.moved(at(0));
        let sent = (0..5000).filter(|ms| awake.due(at(*ms))).count();
        assert!((100..=112).contains(&sent), "{sent} in two seconds");
        assert!(!awake.due(at(6000)));
        awake.moved(at(7000));
        assert!(awake.due(at(7000)));
    }

    #[test]
    fn pointer_messages_leave_the_kept_video_alone() {
        use super::only_the_pointer;
        // Header, length, then updates: code, size (2 bytes), data.
        let place = [0x00, 0x09, 0x08, 0x04, 0x00, 0x40, 0x01, 0xc8, 0x00];
        let hidden = [0x00, 0x05, 0x05, 0x00, 0x00];
        let picture = [0x00, 0x05, 0x01, 0x00, 0x00];
        let both = [0x00, 0x08, 0x05, 0x00, 0x00, 0x01, 0x00, 0x00];
        assert!(only_the_pointer(&place));
        assert!(only_the_pointer(&hidden));
        assert!(!only_the_pointer(&picture));
        assert!(!only_the_pointer(&both));
        assert!(!only_the_pointer(&place[..7]));
        assert!(!only_the_pointer(&[]));
    }

    #[test]
    fn desktop_size_limits() {
        use super::check_desktop_size as ok;
        assert!(ok(1024, 768).is_ok());
        assert!(ok(3840, 2160).is_ok());
        assert!(ok(7680, 4320).is_ok());
        assert!(ok(8192, 4050).is_ok());
        assert!(ok(0, 768).is_err());
        assert!(ok(1024, 0).is_err());
        assert!(ok(8193, 100).is_err());
        assert!(ok(8192, 8192).is_err(), "over the pixel budget");
        assert!(ok(u16::MAX, u16::MAX).is_err());
    }

    use super::*;

    #[test]
    fn classifies_logon_errors() {
        // Text seen in the Stage 1 spike for a wrong password.
        let wrong = "[CredSSP] CredSSP: InvalidToken: CredSSP server returned an error status; status is STATUS_LOGON_FAILURE [0xc000006d]";
        assert_eq!(classify_text(wrong), ConnectionError::WrongCredentials);
        // Text seen from an IronRDP-based host for a wrong password.
        assert_eq!(
            classify_text("[CredSSP] CredSSP, caused by: InvalidToken: CredSSP server returned an error status; status is NSTATUS code 0xc007030c"),
            ConnectionError::WrongCredentials
        );
        assert_eq!(
            classify_text("SEC_E_LOGON_DENIED (0x8009030C)"),
            ConnectionError::WrongCredentials
        );
        assert_eq!(
            classify_text("status is STATUS_ACCOUNT_LOCKED_OUT [0xC0000234]"),
            ConnectionError::AccountProblem
        );
        assert_eq!(
            classify_text("negotiation failure: SSL_NOT_ALLOWED_BY_SERVER"),
            ConnectionError::SecurityNotSupported
        );
        // Text seen from xrdp, which does not support NLA.
        assert_eq!(
            classify_text("[Initiation] reason: client advertised HYBRID | HYBRID_EX, but server selected STANDARD_RDP_SECURITY"),
            ConnectionError::SecurityNotSupported
        );
        assert_eq!(classify_text("something else"), ConnectionError::Unexpected);
    }

    #[test]
    fn classifies_io_errors() {
        let e = |k| io::Error::new(k, "x");
        assert_eq!(
            classify_io(&e(io::ErrorKind::ConnectionRefused)),
            ConnectionError::HostRefused
        );
        assert_eq!(
            classify_io(&e(io::ErrorKind::TimedOut)),
            ConnectionError::Timeout
        );
        assert_eq!(
            classify_io(&e(io::ErrorKind::ConnectionReset)),
            ConnectionError::ConnectionLost
        );
        assert_eq!(
            classify_io(&e(io::ErrorKind::UnexpectedEof)),
            ConnectionError::ConnectionLost
        );
    }

    #[test]
    fn classifies_disconnect_reasons() {
        assert_eq!(
            classify_disconnect_reason("idle timeout"),
            ConnectionError::IdleTimeout
        );
        assert_eq!(
            classify_disconnect_reason("another user connected to the session"),
            ConnectionError::SessionTakenOver
        );
        assert_eq!(
            classify_disconnect_reason("server initiated disconnect"),
            ConnectionError::DisconnectedByHost
        );
        assert_eq!(
            classify_disconnect_reason(
                "[Protocol independent error] The server denied the connection"
            ),
            ConnectionError::AccessDeclined
        );
        assert_eq!(
            classify_disconnect_reason(
                "[Protocol independent error] The server does not accept saved user credentials \
                 and requires that the user enter their credentials for each connection"
            ),
            ConnectionError::CodeNeeded
        );
    }

    #[test]
    fn input_is_clamped_to_the_desktop() {
        let op = InputEvent::MouseMove { x: 5000, y: 5000 }.into_operation(800, 600);
        assert!(matches!(
            op,
            Some(Operation::MouseMove(MousePosition { x: 799, y: 599 }))
        ));
        let wheel = InputEvent::Wheel {
            vertical: true,
            delta: 0,
        };
        assert!(wheel.into_operation(800, 600).is_none());
    }

    #[test]
    fn config_is_nla_only_and_sends_no_device_name() {
        let user = Username {
            user: "alice".into(),
            domain: Some("CORP".into()),
            upn: false,
        };
        let pw = SecretString::new(["a", "b", "c", "1"].concat());
        let c = connector_config(&user, &pw, 1024, 768, Quality::Balanced);
        assert!(c.enable_credssp);
        assert!(!c.enable_standard_rdp_security);
        assert_eq!(
            c.audio_playback_mode(),
            ironrdp_connector::AudioPlaybackMode::Disabled
        );
        assert!(!c.enable_audio_capture);
        assert_eq!(c.client_name, "rdpv");
        assert_eq!(c.domain.as_deref(), Some("CORP"));
        let upn = Username {
            user: "alice".into(),
            domain: Some("example.com".into()),
            upn: true,
        };
        let c = connector_config(&upn, &pw, 1024, 768, Quality::Balanced);
        assert!(c.domain.is_none());
        assert!(
            matches!(c.credentials, Credentials::UsernamePassword { ref username, .. } if username == "alice@example.com")
        );
    }
}
