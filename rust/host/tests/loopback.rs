//! The Host and the Cipher Desk viewer talking to each other on this computer:
//! sign-in, certificate pinning, picture updates, input and the wrong-password
//! lockout. Uses a synthetic picture and records input instead of touching the
//! real screen, so it runs on every system.

// A failing step in a test should stop the test with a clear message.
#![allow(clippy::expect_used, clippy::panic)]

use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use rdpv_core::input::{parse_endpoint, parse_username};
use rdpv_core::profiles::Quality;
use rdpv_core::secret::SecretString;
use rdpv_core::session::{
    connect, ConnectFailure, ConnectParams, InputEvent, PlaceWish, PointerButton, Session,
    SessionEvent,
};
use rdpv_core::status::ConnectionError;
use rdpv_host::{Button, HostConfig, HostEvent, Input, RecordingSink, SyntheticSource};

const USER: &str = "viewer";

fn test_password() -> String {
    // A fresh value per run; never a real password.
    format!(
        "Loopback-{}-{}",
        std::process::id(),
        Instant::now().elapsed().as_nanos()
    )
}

/// Never the right one: the same letters backwards.
fn wrong_password(right: &str) -> String {
    right.chars().rev().collect()
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .expect("free port")
}

fn params(port: u16, password: &str, pin: Option<String>) -> ConnectParams {
    params_with(port, password, pin, Quality::Balanced)
}

fn params_with(port: u16, password: &str, pin: Option<String>, quality: Quality) -> ConnectParams {
    ConnectParams {
        endpoint: parse_endpoint("127.0.0.1", &port.to_string()).expect("endpoint"),
        username: parse_username(USER).expect("username"),
        password: SecretString::new(password.to_owned()),
        desktop_width: 800,
        desktop_height: 600,
        pinned_fingerprint: pin,
        connect_timeout: Duration::from_secs(10),
        clipboard: rdpv_core::clipboard::ClipboardPolicy::off(),
        receive_dir: None,
        quality,
        second_factor: None,
        place: PlaceWish::IfFree,
        sound: None,
    }
}

struct Running {
    _host: rdpv_host::HostHandle,
    events: mpsc::Receiver<HostEvent>,
    inputs: Arc<Mutex<Vec<Input>>>,
    port: u16,
    password: String,
    fingerprint: String,
    _dir: tempfile::TempDir,
}

fn start() -> Running {
    start_with(SyntheticSource::new(640, 480))
}

fn start_with<S: rdpv_host::FrameSource + Send + 'static>(source: S) -> Running {
    start_full(source, false)
}

fn start_full<S: rdpv_host::FrameSource + Send + 'static>(
    source: S,
    require_approval: bool,
) -> Running {
    start_gated(source, require_approval, None)
}

fn start_gated<S: rdpv_host::FrameSource + Send + 'static>(
    source: S,
    require_approval: bool,
    second_factor: Option<Arc<rdpv_host::totp::Gate>>,
) -> Running {
    start_config(source, require_approval, second_factor, false)
}

fn start_config<S: rdpv_host::FrameSource + Send + 'static>(
    source: S,
    require_approval: bool,
    second_factor: Option<Arc<rdpv_host::totp::Gate>>,
    ask_control: bool,
) -> Running {
    let dir = tempfile::tempdir().expect("temp dir");
    let port = free_port();
    let password = test_password();
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let (tx, events) = mpsc::channel();
    let host = rdpv_host::start_on(
        HostConfig {
            port,
            username: USER.into(),
            password: SecretString::new(password.clone()),
            data_dir: dir.path().to_path_buf(),
            require_approval,
            second_factor,
            tailnet_only: false,
            ask_control,
            sound: None,
        },
        "127.0.0.1".parse().expect("ip"),
        source,
        RecordingSink(Arc::clone(&inputs)),
        tx,
    )
    .expect("host starts");
    assert_eq!(
        events.recv_timeout(Duration::from_secs(30)),
        Ok(HostEvent::Listening { port })
    );
    let fingerprint = rdpv_host::fingerprint(dir.path()).expect("fingerprint");
    Running {
        _host: host,
        events,
        inputs,
        port,
        password,
        fingerprint,
        _dir: dir,
    }
}

#[test]
fn viewer_sees_the_shared_screen_and_controls_it() {
    let r = start();

    // First contact: the viewer is asked to approve the Host's certificate,
    // and it is the one the Host page shows.
    match connect(params(r.port, &r.password, None)) {
        Err(ConnectFailure::CertificateNeedsApproval { fingerprint }) => {
            assert_eq!(fingerprint, r.fingerprint);
        }
        other => panic!("expected certificate approval, got {:?}", other.err()),
    }

    let mut s = connect(params(r.port, &r.password, Some(r.fingerprint.clone())))
        .unwrap_or_else(|f| panic!("connect failed: {f:?}"));
    assert_eq!(s.size(), (640, 480), "the Host's screen size is used");

    // Picture updates arrive (the synthetic square moves every capture).
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut updates = 0;
    while updates < 3 && Instant::now() < deadline {
        for e in s.poll().0 {
            match e {
                SessionEvent::Updated(_) => updates += 1,
                SessionEvent::Ended(err) => panic!("session ended: {err:?}"),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(updates >= 3, "only {updates} picture updates");
    assert!(
        s.frame().chunks_exact(4).any(|p| p[1] == 0xC0),
        "the shared picture is visible"
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match r.events.recv_timeout(Duration::from_millis(200)) {
            Ok(HostEvent::ViewerConnected { .. }) => break,
            _ => assert!(Instant::now() < deadline, "no viewer-connected event"),
        }
    }

    // Input reaches the Host.
    s.send_input(vec![
        InputEvent::MouseMove { x: 100, y: 50 },
        InputEvent::MouseDown(PointerButton::Left),
        InputEvent::MouseUp(PointerButton::Left),
        InputEvent::KeyDown {
            scancode: 0x1E,
            extended: false,
        },
        InputEvent::KeyUp {
            scancode: 0x1E,
            extended: false,
        },
    ])
    .expect("send input");
    let wanted = [
        Input::MoveTo { x: 100, y: 50 },
        Input::Button {
            button: Button::Left,
            down: true,
        },
        Input::Button {
            button: Button::Left,
            down: false,
        },
        Input::Key {
            scancode: 0x1E,
            extended: false,
            down: true,
        },
        Input::Key {
            scancode: 0x1E,
            extended: false,
            down: false,
        },
    ];
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let _ = s.poll();
        let got = r.inputs.lock().map(|v| v.clone()).unwrap_or_default();
        if wanted.iter().all(|w| got.contains(w)) {
            break;
        }
        assert!(Instant::now() < deadline, "input not received: {got:?}");
        std::thread::sleep(Duration::from_millis(20));
    }

    s.disconnect();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match r.events.recv_timeout(Duration::from_millis(200)) {
            Ok(HostEvent::ViewerDisconnected) => break,
            _ => assert!(Instant::now() < deadline, "no disconnect event"),
        }
    }
}

#[test]
fn wrong_passwords_lock_the_host_for_a_while() {
    let r = start();
    let pin = Some(r.fingerprint.clone());
    // Generated, so no fixed password is in the code.
    let wrong = format!("{}x", r.password);
    for _ in 0..5 {
        match connect(params(r.port, &wrong, pin.clone())) {
            Err(f) => assert_eq!(f.error(), ConnectionError::WrongCredentials),
            Ok(_) => panic!("a wrong password was accepted"),
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut warned = 0;
    loop {
        match r.events.recv_timeout(Duration::from_millis(200)) {
            Ok(HostEvent::SignInFailed { address }) => {
                // The person at the Host is told who tried.
                assert_eq!(address, "127.0.0.1");
                warned += 1;
            }
            Ok(HostEvent::LockedOut { minutes, address }) => {
                assert_eq!(minutes, 15);
                assert_eq!(address, "127.0.0.1");
                break;
            }
            _ => assert!(Instant::now() < deadline, "no lockout event"),
        }
    }
    assert_eq!(warned, 5, "each wrong password is reported");
    // Even the right password is refused while locked.
    assert!(connect(params(r.port, &r.password, pin)).is_err());
}

/// A picture whose size changes when the test says so (a resolution change).
struct Resizable {
    small: SyntheticSource,
    big: SyntheticSource,
    switched: Arc<std::sync::atomic::AtomicBool>,
}

impl rdpv_host::FrameSource for Resizable {
    fn size(&mut self) -> (u16, u16) {
        self.current().size()
    }
    fn capture(&mut self) -> anyhow::Result<rdpv_host::Frame> {
        self.current().capture()
    }
}

impl Resizable {
    fn current(&mut self) -> &mut SyntheticSource {
        if self.switched.load(std::sync::atomic::Ordering::SeqCst) {
            &mut self.big
        } else {
            &mut self.small
        }
    }
}

#[test]
fn a_resolution_change_resizes_the_viewer() {
    let switched = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let r = start_with(Resizable {
        small: SyntheticSource::new(640, 480),
        big: SyntheticSource::new(800, 600),
        switched: Arc::clone(&switched),
    });
    let mut s = connect(params(r.port, &r.password, Some(r.fingerprint.clone())))
        .unwrap_or_else(|f| panic!("connect failed: {f:?}"));
    assert_eq!(s.size(), (640, 480));
    switched.store(true, std::sync::atomic::Ordering::SeqCst);
    // The host sends the new size (a deactivation/reactivation round-trip). We
    // check the viewer adopts it; the exact timing of the first repaint after
    // reactivation depends on the RDP stack, so a post-resize frame is awaited
    // best-effort rather than asserted.
    let deadline = Instant::now() + Duration::from_secs(45);
    let mut resized = false;
    let mut updated_after = false;
    while Instant::now() < deadline && !(resized && updated_after) {
        for e in s.poll().0 {
            match e {
                SessionEvent::Resized { width, height } => {
                    assert_eq!((width, height), (800, 600));
                    resized = true;
                }
                SessionEvent::Updated(_) if resized => updated_after = true,
                SessionEvent::Ended(err) => panic!("session ended: {err:?}"),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(resized, "the viewer was not told the new size");
    assert_eq!(
        s.size(),
        (800, 600),
        "the viewer did not adopt the new size"
    );
    // The session is still healthy after the resize.
    assert!(!s.is_ended(), "session ended after the resize");
    s.disconnect();
}

/// Counts how often the Host lets go of the screen.
struct LetsGo {
    picture: SyntheticSource,
    released: Arc<std::sync::atomic::AtomicU32>,
}

impl rdpv_host::FrameSource for LetsGo {
    fn size(&mut self) -> (u16, u16) {
        self.picture.size()
    }
    fn capture(&mut self) -> anyhow::Result<rdpv_host::Frame> {
        self.picture.capture()
    }
    fn release(&mut self) {
        self.released
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Windows gives a program the graphics chip's screen capture only once, so a
/// viewer that left must not keep it from the next one (the service has two
/// listeners, each with its own capture).
#[test]
fn the_screen_is_let_go_when_the_viewer_leaves() {
    let released = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let count = || released.load(std::sync::atomic::Ordering::SeqCst);
    let r = start_with(LetsGo {
        picture: SyntheticSource::new(640, 480),
        released: Arc::clone(&released),
    });
    for visit in 1..=2 {
        let mut s = connect(params(r.port, &r.password, Some(r.fingerprint.clone())))
            .unwrap_or_else(|f| panic!("connect failed: {f:?}"));
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut seen = false;
        while !seen && Instant::now() < deadline {
            seen = s
                .poll()
                .0
                .iter()
                .any(|e| matches!(e, SessionEvent::Updated(_)));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(seen, "no picture on visit {visit}");
        assert_eq!(count(), visit - 1, "let go while in use");
        s.disconnect();
        let deadline = Instant::now() + Duration::from_secs(30);
        while count() < visit && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(count(), visit, "not let go after visit {visit}");
    }
}

/// "Ask to connect" with a resolution change while the person at the computer
/// is still deciding: the viewer was set up at the old size, so once allowed
/// it must be told the new one (and not just be sent a bigger picture).
#[test]
fn a_resolution_change_while_asking_still_resizes_the_viewer() {
    let switched = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let r = start_full(
        Resizable {
            small: SyntheticSource::new(640, 480),
            big: SyntheticSource::new(800, 600),
            switched: Arc::clone(&switched),
        },
        true,
    );
    let approver = r._host.approver();
    let events = r.events;
    let flip = Arc::clone(&switched);
    // The screen changes while the question is on the screen, then the person
    // allows the viewer.
    let answered = std::thread::spawn(move || loop {
        match events.recv_timeout(Duration::from_secs(20)) {
            Ok(HostEvent::ApprovalRequested { .. }) => {
                flip.store(true, std::sync::atomic::Ordering::SeqCst);
                approver.approve(true);
                return true;
            }
            Ok(_) => {}
            Err(_) => return false,
        }
    });
    let mut s = connect(params(r.port, &r.password, Some(r.fingerprint.clone())))
        .unwrap_or_else(|f| panic!("connect failed: {f:?}"));
    assert_eq!(s.size(), (640, 480));
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut resized = false;
    while Instant::now() < deadline && !resized {
        for e in s.poll().0 {
            match e {
                SessionEvent::Resized { width, height } => {
                    assert_eq!((width, height), (800, 600));
                    resized = true;
                }
                SessionEvent::Ended(err) => panic!("session ended: {err:?}"),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        answered.join().expect("answer thread"),
        "the Host never asked"
    );
    assert!(resized, "the viewer was not told the new size");
    assert_eq!(s.size(), (800, 600));
    assert!(!s.is_ended(), "session ended after the resize");
    s.disconnect();
}

/// With "Ask to connect", the person allows the viewer once. A screen size
/// change later in the same session resizes the viewer's picture; it must not
/// ask again (the picture would stay black until someone answers, and "No" or
/// no answer would throw out a viewer that was already allowed).
#[test]
fn a_resolution_change_after_allowing_does_not_ask_again() {
    let switched = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let r = start_full(
        Resizable {
            small: SyntheticSource::new(640, 480),
            big: SyntheticSource::new(800, 600),
            switched: Arc::clone(&switched),
        },
        true,
    );
    let approver = r._host.approver();
    let events = r.events;
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let connected = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (asks, joins) = (Arc::clone(&asked), Arc::clone(&connected));
    // Allow the first question; refuse any later one, as a person who is not
    // there (or says No) would.
    let watcher = std::thread::spawn(move || {
        while let Ok(e) = events.recv_timeout(Duration::from_secs(30)) {
            match e {
                HostEvent::ApprovalRequested { .. } => {
                    let first = asks.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
                    approver.approve(first);
                }
                HostEvent::ViewerConnected { .. } => {
                    joins.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                HostEvent::ViewerDisconnected => return,
                _ => {}
            }
        }
    });
    let mut s = connect(params(r.port, &r.password, Some(r.fingerprint.clone())))
        .unwrap_or_else(|f| panic!("connect failed: {f:?}"));
    assert_eq!(s.size(), (640, 480));
    // Wait until the session shows a picture, then change the screen size.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut shown = false;
    while Instant::now() < deadline && !shown {
        for e in s.poll().0 {
            match e {
                SessionEvent::Updated(_) => shown = true,
                SessionEvent::Ended(err) => panic!("session ended: {err:?}"),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(shown, "no picture before the resize");
    switched.store(true, std::sync::atomic::Ordering::SeqCst);
    // The viewer gets the new size, and pictures keep coming after it.
    let deadline = Instant::now() + Duration::from_secs(20);
    let (mut resized, mut shown_after) = (false, false);
    while Instant::now() < deadline && !(resized && shown_after) {
        for e in s.poll().0 {
            match e {
                SessionEvent::Resized { width, height } => {
                    assert_eq!((width, height), (800, 600));
                    resized = true;
                }
                SessionEvent::Updated(_) if resized => shown_after = true,
                SessionEvent::Ended(err) => panic!("session ended after the resize: {err:?}"),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(resized, "the viewer was not told the new size");
    assert!(
        shown_after,
        "no picture after the resize (still waiting for a second Allow?)"
    );
    // Keep the session open a little longer: a second question would have
    // been refused by now and ended it.
    let settle = Instant::now() + Duration::from_secs(2);
    while Instant::now() < settle {
        for e in s.poll().0 {
            if let SessionEvent::Ended(err) = e {
                panic!("session ended after the resize: {err:?}");
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        asked.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "asked again after a resize"
    );
    assert_eq!(
        connected.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "a resize counted as a new viewer"
    );
    assert!(!s.is_ended(), "session ended after the resize");
    s.disconnect();
    let _ = watcher.join();
}

/// A still picture with fine detail everywhere (like small text), so lossy
/// compression shows up as differences.
struct DetailedPicture {
    width: u16,
    height: u16,
}

impl DetailedPicture {
    /// The picture as the viewer stores it: red, green, blue per pixel.
    fn rgb(&self) -> Vec<[u8; 3]> {
        let (w, h) = (usize::from(self.width), usize::from(self.height));
        (0..h)
            .flat_map(|y| (0..w).map(move |x| Self::pixel(x, y)))
            .map(|[b, g, r]| [r, g, b])
            .collect()
    }

    /// Blue, green, red of one pixel.
    fn pixel(x: usize, y: usize) -> [u8; 3] {
        let v = ((x * 31) ^ (y * 17)).to_le_bytes()[0];
        [v, v.wrapping_mul(3), v.wrapping_add(90)]
    }
}

impl rdpv_host::FrameSource for DetailedPicture {
    fn size(&mut self) -> (u16, u16) {
        (self.width, self.height)
    }

    fn capture(&mut self) -> anyhow::Result<rdpv_host::Frame> {
        let (w, h) = (usize::from(self.width), usize::from(self.height));
        let mut bgra = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                bgra.extend_from_slice(&Self::pixel(x, y));
                bgra.push(0xFF);
            }
        }
        Ok(rdpv_host::Frame {
            width: self.width,
            height: self.height,
            bgra,
        })
    }
}

/// Connects with `quality` to a Host sharing [`DetailedPicture`] and returns
/// the average difference per colour value (0 = exact) once the picture has
/// arrived.
fn picture_error(quality: Quality) -> f64 {
    picture_error_and_path(quality).0
}

/// Log lines about video from every host and viewer in this test run, for
/// failure messages (the host logs from its own threads): the last ones.
fn video_log() -> String {
    let lines = video_lines();
    lines[lines.len().saturating_sub(30)..].join("\n")
}

/// All of them. (The tests run side by side, so a line of one test can be far
/// up when it is looked for.)
fn video_lines() -> Vec<String> {
    use std::sync::OnceLock;
    static LOG: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    #[derive(Clone)]
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if let Ok(mut l) = self.0.lock() {
                l.extend_from_slice(buf);
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let log = LOG.get_or_init(|| {
        let log = Arc::new(Mutex::new(Vec::new()));
        let sink = Sink(Arc::clone(&log));
        let _ = tracing_subscriber::fmt()
            .with_writer(move || sink.clone())
            .with_ansi(false)
            .with_env_filter("info,rdpv_media=debug,ironrdp_egfx::client=debug")
            .try_init();
        log
    });
    let text = log
        .lock()
        .map(|l| String::from_utf8_lossy(&l).into_owned())
        .unwrap_or_default();
    text.lines()
        .filter(|l| {
            let l = l.to_lowercase();
            [
                "video",
                "gfx",
                "h264",
                "h.264",
                "avc",
                "dvc",
                "surface",
                "capabilit",
            ]
            .iter()
            .any(|k| l.contains(k))
        })
        .map(str::to_owned)
        .collect()
}

/// Like [`picture_error`], and also whether the picture came as video.
fn picture_error_and_path(quality: Quality) -> (f64, bool) {
    video_log(); // starts collecting
    let picture = DetailedPicture {
        width: 320,
        height: 192,
    };
    let expected = picture.rgb();
    let r = start_with(picture);
    let mut s = connect(params_with(
        r.port,
        &r.password,
        Some(r.fingerprint.clone()),
        quality,
    ))
    .unwrap_or_else(|f| panic!("connect failed ({quality:?}): {f:?}"));
    assert_eq!(s.size(), (320, 192));
    // Video pictures replace the first usual picture once the pipeline is up.
    if matches!(quality, Quality::Video) && cfg!(windows) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline && !s.showing_video() {
            for e in s.poll().0 {
                if let SessionEvent::Ended(err) = e {
                    panic!("session ended ({quality:?}): {err:?}");
                }
            }
        }
    }

    // Updates keep arriving until the whole picture is in; take the error once
    // it stops changing.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut last = f64::MAX;
    let mut steady = 0;
    // (On a busy machine the first picture can take a while: a screen that is
    // still empty doesn't count as steady.)
    let mut any = false;
    while Instant::now() < deadline && steady < 5 {
        for e in s.poll().0 {
            match e {
                SessionEvent::Ended(err) => panic!("session ended ({quality:?}): {err:?}"),
                SessionEvent::Updated(_) => any = true,
                _ => {}
            }
        }
        if !any && !s.showing_video() {
            continue;
        }
        let got = s.frame();
        let total: u64 = expected
            .iter()
            .zip(got.chunks_exact(4))
            .flat_map(|(want, px)| (0..3).map(move |c| u64::from(want[c].abs_diff(px[c]))))
            .sum();
        #[allow(clippy::cast_precision_loss)]
        let error = total as f64 / (expected.len() * 3) as f64;
        steady = if (error - last).abs() < f64::EPSILON {
            steady + 1
        } else {
            0
        };
        last = error;
        std::thread::sleep(Duration::from_millis(50));
    }
    let video = s.showing_video();
    s.disconnect();
    (last, video)
}

#[test]
fn best_quality_arrives_pixel_for_pixel() {
    let error = picture_error(Quality::Best);
    assert!(error == 0.0, "Best must be lossless, average error {error}");
}

/// Average difference per colour value that 4:2:0 colour sharing alone
/// causes on `picture` (no H.264 involved).
fn colour_sharing_error(picture: &DetailedPicture) -> f64 {
    let (w, h) = (picture.width, picture.height);
    let expected = picture.rgb();
    let bgra: Vec<u8> = expected
        .iter()
        .flat_map(|[r, g, b]| [*b, *g, *r, 0xFF])
        .collect();
    let mut nv12 = Vec::new();
    let (pw, ph) = rdpv_media::yuv::bgra_to_nv12(&bgra, w, h, &mut nv12).expect("nv12");
    let rgba = rdpv_media::yuv::nv12_to_yuv420(&nv12, pw, ph, usize::from(pw))
        .expect("planes")
        .to_rgba();
    let (w, pw) = (usize::from(w), usize::from(pw));
    let total: u64 = expected
        .iter()
        .enumerate()
        .map(|(i, want)| {
            let got = &rgba.data()[((i / w) * pw + i % w) * 4..][..3];
            (0..3)
                .map(|c| u64::from(want[c].abs_diff(got[c])))
                .sum::<u64>()
        })
        .sum();
    #[allow(clippy::cast_precision_loss)]
    let error = total as f64 / (expected.len() * 3) as f64;
    error
}

/// "Video" level: on Windows the picture comes as H.264 (Windows' own
/// encoder and decoder) and is close to the original; elsewhere it works
/// exactly like Best.
#[test]
fn video_level_shows_the_picture_on_every_system() {
    let (error, video) = picture_error_and_path(Quality::Video);
    if cfg!(windows) {
        assert!(
            !rdpv_media::encoders().is_empty(),
            "this Windows has no H.264 encoder"
        );
        assert!(
            video,
            "the Video level did not use video pictures. Log:\n{}",
            video_log()
        );
        // Video shares colour between 2 x 2 pixels (4:2:0), which alone
        // costs a lot on this deliberately hard picture of coloured noise;
        // H.264 itself may only add a little on top.
        let floor = colour_sharing_error(&DetailedPicture {
            width: 320,
            height: 192,
        });
        assert!(
            error < floor + 6.0,
            "video picture too far off: {error} (colour sharing alone: {floor})"
        );
    } else {
        assert!(!video, "no video pictures expected here");
        assert!(
            error == 0.0,
            "without video, Video must work like Best: {error}"
        );
    }
}

/// "Video" level, a still screen: a moment later the viewer has every pixel
/// exactly, colours included (on Windows; elsewhere it is Best anyway).
#[test]
fn video_level_turns_exact_when_the_screen_is_still() {
    video_log(); // starts collecting
    let picture = DetailedPicture {
        width: 320,
        height: 192,
    };
    let expected = picture.rgb();
    let r = start_with(picture);
    let mut s = connect(params_with(
        r.port,
        &r.password,
        Some(r.fingerprint.clone()),
        Quality::Video,
    ))
    .unwrap_or_else(|f| panic!("connect failed: {f:?}"));
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut wrong = usize::MAX;
    while Instant::now() < deadline && (wrong > 0 || (cfg!(windows) && !s.showing_video())) {
        for e in s.poll().0 {
            if let SessionEvent::Ended(err) = e {
                panic!("session ended: {err:?}");
            }
        }
        wrong = expected
            .iter()
            .zip(s.frame().chunks_exact(4))
            .filter(|(want, px)| want[..] != px[..3])
            .count();
    }
    let video = s.showing_video();
    s.disconnect();
    assert_eq!(video, cfg!(windows), "Log:\n{}", video_log());
    assert_eq!(wrong, 0, "pixels still differ. Log:\n{}", video_log());
}

/// A screen that says itself when it changed, like the graphics chip capture
/// on Windows: [`DetailedPicture`], upside down after each switch.
struct TellsChanges {
    picture: DetailedPicture,
    switches: Arc<std::sync::atomic::AtomicUsize>,
    given: Option<usize>,
}

impl rdpv_host::FrameSource for TellsChanges {
    fn size(&mut self) -> (u16, u16) {
        self.picture.size()
    }

    fn capture(&mut self) -> anyhow::Result<rdpv_host::Frame> {
        let now = self.switches.load(std::sync::atomic::Ordering::SeqCst);
        self.given = Some(now);
        let mut frame = self.picture.capture()?;
        if now % 2 == 1 {
            let row = usize::from(frame.width) * 4;
            frame.bgra = frame
                .bgra
                .chunks_exact(row)
                .rev()
                .flatten()
                .copied()
                .collect();
        }
        Ok(frame)
    }

    fn capture_new(&mut self, wait: Duration) -> anyhow::Result<Option<rdpv_host::NewPicture>> {
        let until = Instant::now() + wait;
        while self.given == Some(self.switches.load(std::sync::atomic::Ordering::SeqCst)) {
            if Instant::now() >= until {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(Some(rdpv_host::NewPicture {
            frame: self.capture()?,
            took: Duration::ZERO,
        }))
    }
}

/// The same screen, but its pictures stay on the graphics chip (in tests
/// Windows' software renderer). The chip is opened anew after every second
/// change, as after a change of screen mode.
#[cfg(windows)]
struct OnChip {
    memory: TellsChanges,
    screen: Option<rdpv_media::chip::Screen>,
    used: usize,
}

#[cfg(windows)]
impl rdpv_host::FrameSource for OnChip {
    fn size(&mut self) -> (u16, u16) {
        self.memory.size()
    }

    fn capture(&mut self) -> anyhow::Result<rdpv_host::Frame> {
        self.memory.capture()
    }

    fn capture_new(&mut self, wait: Duration) -> anyhow::Result<Option<rdpv_host::NewPicture>> {
        self.memory.capture_new(wait)
    }

    fn next_shot(
        &mut self,
        wait: Option<Duration>,
        on_chip: bool,
    ) -> anyhow::Result<Option<rdpv_host::NewShot>> {
        let frame = match wait {
            Some(wait) => match self.memory.capture_new(wait)? {
                Some(new) => new.frame,
                None => return Ok(None),
            },
            None => self.memory.capture()?,
        };
        let shot = if on_chip {
            self.used += 1;
            if self.used.is_multiple_of(3) {
                self.screen = None;
            }
            if self.screen.is_none() {
                let chip = rdpv_media::chip::Chip::software()?;
                self.screen = Some(rdpv_media::chip::Screen::new(
                    &chip,
                    frame.width,
                    frame.height,
                )?);
            }
            let screen = self.screen.as_mut().expect("just made");
            screen.upload(&frame.bgra)?;
            rdpv_host::Shot::Chip(screen.picture(None)?)
        } else {
            rdpv_host::Shot::Memory(frame)
        };
        Ok(Some(rdpv_host::NewShot {
            shot,
            took: Duration::ZERO,
        }))
    }
}

/// A screen that is still for long stretches: each change reaches the viewer
/// and turns exact, though the Host is told "nothing changed" in between.
#[test]
fn video_level_follows_a_screen_that_tells_its_changes() {
    follows_changes(|memory| memory);
}

/// The same with pictures that never leave the graphics chip.
#[cfg(windows)]
#[test]
fn video_level_follows_pictures_that_stay_on_the_graphics_chip() {
    follows_changes(|memory| OnChip {
        memory,
        screen: None,
        used: 0,
    });
    let said = |what: &str| video_lines().iter().any(|l| l.contains(what));
    assert!(
        said("pictures stay on the graphics chip"),
        "not used. Log:\n{}",
        video_log()
    );
    assert!(
        !said("come through memory"),
        "gave up. Log:\n{}",
        video_log()
    );
}

fn follows_changes<S: rdpv_host::FrameSource + Send + 'static>(
    source: impl FnOnce(TellsChanges) -> S,
) {
    video_log(); // starts collecting
    let picture = DetailedPicture {
        width: 320,
        height: 192,
    };
    let upright = picture.rgb();
    let upside_down: Vec<_> = upright.chunks_exact(320).rev().flatten().copied().collect();
    let switches = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let r = start_with(source(TellsChanges {
        picture,
        switches: Arc::clone(&switches),
        given: None,
    }));
    let come = |place| {
        let mut p = params_with(
            r.port,
            &r.password,
            Some(r.fingerprint.clone()),
            Quality::Video,
        );
        p.place = place;
        connect(p).unwrap_or_else(|f| panic!("connect failed: {f:?}"))
    };
    let mut all = vec![come(PlaceWish::IfFree)];
    for round in 0..5 {
        let turned = switches.load(std::sync::atomic::Ordering::SeqCst) % 2 == 1;
        let expected = if turned { &upside_down } else { &upright };
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut wrong = usize::MAX;
        while Instant::now() < deadline
            && (wrong > 0 || (cfg!(windows) && all.iter().any(|s| !s.showing_video())))
        {
            wrong = 0;
            for s in &mut all {
                for e in s.poll().0 {
                    if let SessionEvent::Ended(err) = e {
                        panic!("session ended: {err:?}");
                    }
                }
                wrong += expected
                    .iter()
                    .zip(s.frame().chunks_exact(4))
                    .filter(|(want, px)| want[..] != px[..3])
                    .count();
            }
        }
        assert_eq!(
            wrong,
            0,
            "change {round}: pixels still differ for {} viewers. Log:\n{}",
            all.len(),
            video_log()
        );
        // Still for a while, then the next change.
        let quiet = Instant::now() + Duration::from_millis(400);
        while Instant::now() < quiet {
            for s in &mut all {
                s.poll();
            }
        }
        match round {
            // Another device watches, coming to a still screen.
            1 => {
                all.push(come(PlaceWish::Watch));
                continue;
            }
            // It stays alone.
            3 => {
                all.remove(0).disconnect();
            }
            _ => {}
        }
        switches.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
    for s in all {
        s.disconnect();
    }
}

/// "Video" level and a resolution change: the viewer gets the new size and,
/// on Windows, video pictures again.
#[test]
fn video_level_survives_a_resolution_change() {
    video_log(); // starts collecting
    let switched = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let r = start_with(Resizable {
        small: SyntheticSource::new(640, 480),
        big: SyntheticSource::new(800, 600),
        switched: Arc::clone(&switched),
    });
    let mut s = connect(params_with(
        r.port,
        &r.password,
        Some(r.fingerprint.clone()),
        Quality::Video,
    ))
    .unwrap_or_else(|f| panic!("connect failed: {f:?}"));
    assert_eq!(s.size(), (640, 480));
    let wait_for_video = |s: &mut rdpv_core::session::Session| {
        // Only Windows has video pictures to wait for.
        let wait = if cfg!(windows) { 20 } else { 0 };
        let deadline = Instant::now() + Duration::from_secs(wait);
        while Instant::now() < deadline && !s.showing_video() {
            for e in s.poll().0 {
                if let SessionEvent::Ended(err) = e {
                    panic!("session ended: {err:?}");
                }
            }
        }
        s.showing_video()
    };
    let video_before = wait_for_video(&mut s);
    switched.store(true, std::sync::atomic::Ordering::SeqCst);
    let deadline = Instant::now() + Duration::from_secs(45);
    while Instant::now() < deadline && s.size() != (800, 600) {
        for e in s.poll().0 {
            if let SessionEvent::Ended(err) = e {
                panic!("session ended: {err:?}");
            }
        }
    }
    assert_eq!(
        s.size(),
        (800, 600),
        "the viewer did not adopt the new size"
    );
    let video_after = wait_for_video(&mut s);
    assert_eq!(
        video_before,
        cfg!(windows),
        "video before the change. Log:\n{}",
        video_log()
    );
    assert_eq!(video_after, cfg!(windows), "video after the change");
    assert!(!s.is_ended(), "session ended after the resize");
    s.disconnect();
}

#[test]
fn balanced_is_sharper_than_speed() {
    let balanced = picture_error(Quality::Balanced);
    let speed = picture_error(Quality::Speed);
    // Measured on this deliberately hard picture: about 2.5 and 17.
    assert!(balanced < 6.0, "Balanced picture too far off: {balanced}");
    assert!(speed < 30.0, "Speed picture too far off: {speed}");
    assert!(
        balanced < speed,
        "Balanced ({balanced}) should be sharper than Speed ({speed})"
    );
}

/// What the Share screen page does after a new password: sharing starts again
/// on the same port, also while a viewer is connected.
#[test]
fn a_new_password_counts_at_once_and_the_old_one_no_longer() {
    let r = start();
    let mut s = connect(params(r.port, &r.password, Some(r.fingerprint.clone())))
        .unwrap_or_else(|f| panic!("connect failed: {f:?}"));
    sees_pictures(&mut s, 1);
    let Running {
        _host: host,
        port,
        password: old,
        fingerprint,
        _dir: dir,
        ..
    } = r;
    host.stop();
    // (`test_password` twice can give the same one: Windows' clock is coarse.)
    let new = format!("New-{old}");
    let (tx, events) = mpsc::channel();
    let _host = rdpv_host::start_on(
        HostConfig {
            port,
            username: USER.into(),
            password: SecretString::new(new.clone()),
            data_dir: dir.path().to_path_buf(),
            require_approval: false,
            second_factor: None,
            tailnet_only: false,
            ask_control: false,
            sound: None,
        },
        "127.0.0.1".parse().expect("ip"),
        SyntheticSource::new(640, 480),
        RecordingSink(Arc::default()),
        tx,
    )
    .expect("starts again on the same port");
    assert_eq!(
        events.recv_timeout(Duration::from_secs(30)),
        Ok(HostEvent::Listening { port })
    );
    assert!(ends(&mut s).is_some(), "the old connection goes on");
    let refused = connect(params(port, &old, Some(fingerprint.clone())));
    assert!(refused.is_err(), "the old password still works");
    let mut s = connect(params(port, &new, Some(fingerprint)))
        .unwrap_or_else(|f| panic!("the new password is refused: {f:?}"));
    sees_pictures(&mut s, 1);
}

/// "Ask to connect": the viewer signs in, the Host asks the person at the
/// computer, and the answer decides. Returns how the viewer's session went.
fn ask_and_answer(allow: bool) -> Result<usize, Option<ConnectionError>> {
    let r = start_full(SyntheticSource::new(640, 480), true);
    let approver = r._host.approver();
    let events = r.events;
    // The person at the computer answers once asked.
    let answered = std::thread::spawn(move || loop {
        match events.recv_timeout(Duration::from_secs(20)) {
            Ok(HostEvent::ApprovalRequested { .. }) => {
                approver.approve(allow);
                return true;
            }
            Ok(_) => {}
            Err(_) => return false,
        }
    });
    let mut s = connect(params(r.port, &r.password, Some(r.fingerprint.clone())))
        .unwrap_or_else(|f| panic!("connect failed: {f:?}"));
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut updates = 0;
    let outcome = loop {
        if Instant::now() > deadline {
            break Ok(updates);
        }
        for e in s.poll().0 {
            match e {
                SessionEvent::Updated(_) => updates += 1,
                SessionEvent::Ended(err) => return Err(err),
                _ => {}
            }
        }
        if updates >= 3 {
            break Ok(updates);
        }
    };
    assert!(
        answered.join().expect("answer thread"),
        "the Host never asked"
    );
    outcome
}

#[test]
fn an_allowed_request_shows_the_screen() {
    let updates = ask_and_answer(true).unwrap_or_else(|e| panic!("ended: {e:?}"));
    assert!(updates >= 3, "only {updates} picture updates");
}

#[test]
fn a_declined_request_is_reported_as_declined() {
    match ask_and_answer(false) {
        Err(Some(ConnectionError::AccessDeclined)) => {}
        other => panic!("expected AccessDeclined, got {other:?}"),
    }
    // Declined is final: the viewer must not reconnect (and ask again) by itself.
    assert!(!ConnectionError::AccessDeclined.auto_reconnect_allowed());
}

/// Two-step verification end to end: the right password alone is refused
/// with "code needed"; with the right code it connects; afterwards the same
/// device is remembered and needs no code; another device still does.
#[test]
fn two_step_verification_asks_once_per_device() {
    use rdpv_core::second_factor::SecondFactor;
    use rdpv_host::totp::{Gate, Totp};

    let gate_dir = tempfile::tempdir().expect("dir");
    let totp = Totp::generate().expect("secret");
    let gate = Arc::new(Gate::new(totp.clone(), gate_dir.path().join("devices.txt")));
    let r = start_gated(SyntheticSource::new(640, 480), false, Some(gate));

    let attempt = |device: u8, code: Option<String>| {
        let mut p = params(r.port, &r.password, Some(r.fingerprint.clone()));
        p.second_factor = Some(SecondFactor {
            device: [device; rdpv_core::second_factor::DEVICE_ID_LEN],
            code,
        });
        let mut s = connect(p).unwrap_or_else(|f| panic!("connect failed: {f:?}"));
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut updates = 0;
        while Instant::now() < deadline && updates < 2 {
            for e in s.poll().0 {
                match e {
                    SessionEvent::Updated(_) => updates += 1,
                    SessionEvent::Ended(err) => return Err(err),
                    _ => {}
                }
            }
        }
        Ok(updates)
    };
    let now_code = || {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        totp.code_at_step(secs / 30)
    };

    assert_eq!(attempt(1, None), Err(Some(ConnectionError::CodeNeeded)));
    assert!(
        matches!(attempt(1, Some(now_code())), Ok(n) if n >= 2),
        "right code connects"
    );
    assert!(
        matches!(attempt(1, None), Ok(n) if n >= 2),
        "the device is remembered"
    );
    assert_eq!(
        attempt(2, None),
        Err(Some(ConnectionError::CodeNeeded)),
        "other device"
    );
    assert!(!ConnectionError::CodeNeeded.auto_reconnect_allowed());
}

/// Many short connect-and-disconnect cycles against one Host in a row — the
/// kind of load a flaky phone connection or someone repeatedly reopening the
/// app would produce. Nothing should leak, hang, or start failing partway
/// through; each cycle should behave exactly like the first.
#[test]
fn many_connect_disconnect_cycles_in_a_row_all_behave_the_same() {
    let r = start();
    let pin = Some(r.fingerprint.clone());
    for round in 0..20 {
        let mut s = connect(params(r.port, &r.password, pin.clone()))
            .unwrap_or_else(|f| panic!("round {round}: connect failed: {f:?}"));
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut updates = 0;
        while updates < 1 && Instant::now() < deadline {
            for e in s.poll().0 {
                match e {
                    SessionEvent::Updated(_) => updates += 1,
                    SessionEvent::Ended(err) => panic!("round {round}: session ended: {err:?}"),
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(updates >= 1, "round {round}: no picture update");
        s.disconnect();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match r.events.recv_timeout(Duration::from_millis(200)) {
                Ok(HostEvent::ViewerDisconnected) => break,
                Ok(_) => {}
                Err(_) => assert!(
                    Instant::now() < deadline,
                    "round {round}: no disconnect event"
                ),
            }
        }
    }
}

/// Several "devices" try to connect to the same Host at the same moment.
/// Cipher Desk allows one viewer at a time, so exactly one of these must
/// get in; the rest must be refused cleanly (no panic, no hang, no two
/// viewers both thinking they are connected).
#[test]
fn several_devices_connecting_at_once_only_one_gets_in() {
    let r = start();
    let (port, password, pin) = (r.port, r.password.clone(), Some(r.fingerprint.clone()));
    let mut handles = Vec::new();
    for _ in 0..6 {
        let password = password.clone();
        let pin = pin.clone();
        handles.push(std::thread::spawn(move || {
            let mut s = connect(params(port, &password, pin)).map_err(|f| f.error())?;
            s.host_is_cipher_desk();
            s.admitted(&|| true).map(|()| s)
        }));
    }
    let results: Vec<_> = handles
        .into_iter()
        .map(|h| h.join().expect("thread"))
        .collect();
    // (One that came while another was still signing in may try again.)
    for e in results.iter().filter_map(|r| r.as_ref().err()) {
        assert!(
            matches!(
                e,
                ConnectionError::InUse | ConnectionError::FreeNow | ConnectionError::Timeout
            ),
            "{e:?}"
        );
    }
    let mut sessions: Vec<_> = results.into_iter().filter_map(Result::ok).collect();
    assert_eq!(
        sessions.len(),
        1,
        "exactly one viewer should get in at once"
    );
    // The one that got in must still work normally.
    let s = &mut sessions[0];
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut updates = 0;
    while updates < 1 && Instant::now() < deadline {
        for e in s.poll().0 {
            if let SessionEvent::Updated(_) = e {
                updates += 1;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(updates >= 1, "the one viewer that connected got no picture");
}

/// Waits until the Host reports the viewer gone (so the next one is a new viewer).
fn wait_for_disconnect(r: &Running, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match r.events.recv_timeout(Duration::from_millis(200)) {
            Ok(HostEvent::ViewerDisconnected) => break,
            Ok(_) => {}
            Err(_) => assert!(Instant::now() < deadline, "{what}: no disconnect event"),
        }
    }
}

/// Stress: many sessions in a row switching between Video and the other
/// levels, then one long busy session with a moving picture and constant
/// mouse input. Every session must keep showing pictures, take input and end
/// cleanly; on Windows the Video sessions must really be video.
#[test]
fn video_level_stress_switching_and_a_long_busy_session() {
    video_log(); // starts collecting
    let r = start(); // a picture that changes on every capture
    let pin = Some(r.fingerprint.clone());
    let levels = [
        Quality::Video,
        Quality::Best,
        Quality::Video,
        Quality::Balanced,
        Quality::Video,
        Quality::Speed,
        Quality::Video,
        Quality::Video,
        Quality::Best,
        Quality::Video,
    ];
    for (round, quality) in levels.into_iter().enumerate() {
        let what = format!("round {round} ({quality:?})");
        let mut s = connect(params_with(r.port, &r.password, pin.clone(), quality))
            .unwrap_or_else(|f| panic!("{what}: connect failed: {f:?}"));
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut updates = 0u32;
        while Instant::now() < deadline {
            for e in s.poll().0 {
                match e {
                    SessionEvent::Updated(_) => updates += 1,
                    SessionEvent::Ended(err) => panic!("{what}: session ended: {err:?}"),
                    _ => {}
                }
            }
        }
        assert!(updates >= 5, "{what}: only {updates} picture updates");
        if matches!(quality, Quality::Video) {
            assert_eq!(
                s.showing_video(),
                cfg!(windows),
                "{what}: video pictures. Log:\n{}",
                video_log()
            );
        } else {
            assert!(!s.showing_video(), "{what}: video without asking for it");
        }
        s.disconnect();
        wait_for_disconnect(&r, &what);
    }

    // One long busy session: 20 seconds of a moving picture and mouse moves.
    let mut s = connect(params_with(r.port, &r.password, pin, Quality::Video))
        .unwrap_or_else(|f| panic!("long session: connect failed: {f:?}"));
    let before = r.inputs.lock().map(|v| v.len()).unwrap_or_default();
    let end = Instant::now() + Duration::from_secs(20);
    let (mut updates, mut moves) = (0u32, 0u16);
    while Instant::now() < end {
        for e in s.poll().0 {
            match e {
                SessionEvent::Updated(_) => updates += 1,
                SessionEvent::Ended(err) => panic!("long session ended: {err:?}"),
                _ => {}
            }
        }
        moves += 1;
        s.send_input(vec![InputEvent::MouseMove {
            x: moves % 600,
            y: moves % 400,
        }])
        .expect("send input");
    }
    // Input keeps flowing while video is busy.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let _ = s.poll();
        let got = r.inputs.lock().map(|v| v.len()).unwrap_or_default() - before;
        if got >= usize::from(moves) * 9 / 10 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "only {got} of {moves} mouse moves arrived"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // About 30 pictures a second are captured; even a slow test machine
    // shows several per second.
    assert!(
        updates >= 60,
        "long session: only {updates} picture updates"
    );
    assert_eq!(s.showing_video(), cfg!(windows), "long session: video");
    assert!(!s.is_ended(), "long session ended");
    s.disconnect();
    wait_for_disconnect(&r, "long session");
}

/// The mouse moves for a second beside a busy screen: how long each movement
/// takes to the Host's mouse, on average (ms).
fn mouse_delay(wakes: bool) -> f64 {
    let r = start();
    let mut s = connect(params(r.port, &r.password, Some(r.fingerprint.clone())))
        .unwrap_or_else(|f| panic!("connect failed: {f:?}"));
    let wake = rdpv_core::wire::Wake::default();
    s.woken_by(&wake);
    let (tx, rx) = mpsc::channel::<Option<InputEvent>>();
    // The session's own thread, as in the app.
    let session = std::thread::spawn(move || loop {
        while let Ok(event) = rx.try_recv() {
            let Some(event) = event else {
                s.disconnect();
                return;
            };
            s.send_input(vec![event]).expect("send input");
        }
        let _ = s.poll();
    });
    std::thread::sleep(Duration::from_millis(500));
    let mut total = Duration::ZERO;
    let moves = 100_u16;
    for x in 1..=moves {
        let made = Instant::now();
        tx.send(Some(InputEvent::MouseMove { x, y: 7 }))
            .expect("session runs");
        if wakes {
            wake.wake();
        }
        while !r
            .inputs
            .lock()
            .expect("inputs")
            .contains(&Input::MoveTo { x, y: 7 })
        {
            assert!(made.elapsed() < Duration::from_secs(10), "movement lost");
            std::thread::sleep(Duration::from_micros(200));
        }
        total += made.elapsed();
        std::thread::sleep(Duration::from_millis(u64::from(x % 7) + 3));
    }
    let _ = tx.send(None);
    session.join().expect("session thread");
    total.as_secs_f64() * 1000.0 / f64::from(moves)
}

#[test]
fn mouse_movements_do_not_wait_for_the_next_picture() {
    let (before, now) = (mouse_delay(false), mouse_delay(true));
    assert!(now < before / 2.0, "{now:.1} ms, was {before:.1} ms");
}

/// A still picture with a mouse pointer the test moves and reshapes.
struct WithPointer {
    picture: SyntheticSource,
    pointer: Arc<Mutex<rdpv_host::pointer::PointerNow>>,
    in_picture: Arc<std::sync::atomic::AtomicBool>,
}

struct TestPointer(Arc<Mutex<rdpv_host::pointer::PointerNow>>);

impl rdpv_host::pointer::PointerSource for TestPointer {
    fn now(&mut self) -> Option<rdpv_host::pointer::PointerNow> {
        self.0.lock().ok().map(|p| *p)
    }
    fn picture(&mut self, shape: usize) -> Option<rdpv_host::pointer::PointerPicture> {
        // 96 x 96 pixels (sent in several pieces), the first row blue.
        let shade = u8::try_from(shape).ok()?;
        let mut bgra = [10, 20, shade, 128].repeat(96 * 96);
        for px in bgra[..96 * 4].chunks_exact_mut(4) {
            px.copy_from_slice(&[255, 0, 0, 255]);
        }
        (shape != 99).then_some(rdpv_host::pointer::PointerPicture {
            width: 96,
            height: 96,
            hot_x: 5,
            hot_y: 6,
            bgra,
        })
    }
}

impl rdpv_host::FrameSource for WithPointer {
    fn size(&mut self) -> (u16, u16) {
        self.picture.size()
    }
    fn capture(&mut self) -> anyhow::Result<rdpv_host::Frame> {
        self.picture.capture()
    }
    fn pointer(&self) -> Option<Box<dyn rdpv_host::pointer::PointerSource>> {
        Some(Box::new(TestPointer(Arc::clone(&self.pointer))))
    }
    fn pointer_in_picture(&mut self, shown: bool) {
        self.in_picture
            .store(shown, std::sync::atomic::Ordering::SeqCst);
    }
}

#[test]
fn the_viewer_gets_the_pointer_beside_the_picture() {
    use rdpv_core::session::PointerShape;
    let pointer = Arc::new(Mutex::new(rdpv_host::pointer::PointerNow {
        x: 30,
        y: 40,
        shape: Some(1),
    }));
    let in_picture = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let r = start_with(WithPointer {
        picture: SyntheticSource::new(640, 480),
        pointer: Arc::clone(&pointer),
        in_picture: Arc::clone(&in_picture),
    });
    let mut s = connect(params(r.port, &r.password, Some(r.fingerprint.clone())))
        .unwrap_or_else(|f| panic!("connect failed: {f:?}"));
    s.host_is_cipher_desk();
    let wait_for = |s: &mut rdpv_core::session::Session, what: &str, n: usize| {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut got = Vec::new();
        while got.len() < n {
            assert!(Instant::now() < deadline, "{what}: only {got:?}");
            got.extend(s.poll().0.into_iter().filter(|e| {
                matches!(e, SessionEvent::Pointer(_) | SessionEvent::PointerAt { .. })
            }));
        }
        got
    };
    let set = |x, y, shape| {
        *pointer.lock().expect("pointer") = rdpv_host::pointer::PointerNow { x, y, shape };
    };

    let first = wait_for(&mut s, "start", 2);
    assert!(!in_picture.load(std::sync::atomic::Ordering::SeqCst));
    let [SessionEvent::Pointer(PointerShape::Picture {
        width: 96,
        height: 96,
        hot_x: 5,
        hot_y: 6,
        rgba,
    }), SessionEvent::PointerAt { x: 30, y: 40 }] = first.as_slice()
    else {
        panic!("start: {first:?}");
    };
    assert_eq!(rgba[..4], [0, 0, 255, 255], "the first row is on top");
    assert_eq!(rgba[96 * 4..96 * 4 + 4], [1, 20, 10, 128]);

    // Moved by the viewer: not told back. Then by someone else.
    s.send_input(vec![InputEvent::MouseMove { x: 200, y: 100 }])
        .expect("send input");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !r
        .inputs
        .lock()
        .expect("inputs")
        .contains(&Input::MoveTo { x: 200, y: 100 })
    {
        assert!(Instant::now() < deadline, "movement lost");
        let _ = s.poll();
    }
    set(200, 100, Some(1));
    std::thread::sleep(Duration::from_millis(400));
    set(300, 100, Some(1));
    assert_eq!(
        wait_for(&mut s, "moved", 1),
        [SessionEvent::PointerAt { x: 300, y: 100 }]
    );
    // While it goes on, small messages keep the viewer's line awake: they are
    // no input, and the session goes on as before.
    let before = r.inputs.lock().expect("inputs").len();
    for step in 1..=60 {
        set(300 + step, 100, Some(1));
        assert_eq!(
            wait_for(&mut s, "on its way", 1).last(),
            Some(&SessionEvent::PointerAt {
                x: 300 + u16::try_from(step).expect("small"),
                y: 100
            })
        );
        std::thread::sleep(Duration::from_millis(15));
    }
    set(300, 100, Some(1));
    wait_for(&mut s, "back", 1);
    assert!(s.signs_of_life() > 20, "{}", s.signs_of_life());
    assert_eq!(r.inputs.lock().expect("inputs").len(), before);
    set(300, 100, None);
    assert_eq!(
        wait_for(&mut s, "hidden", 1),
        [SessionEvent::Pointer(PointerShape::Hidden)]
    );
    set(300, 100, Some(99));
    assert_eq!(
        wait_for(&mut s, "no picture", 1),
        [SessionEvent::Pointer(PointerShape::Usual)]
    );
    // The Host has told its version by now, and it isn't older.
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until {
        for e in s.poll().0 {
            assert!(!matches!(e, SessionEvent::OlderHost { .. }), "{e:?}");
        }
    }
    s.disconnect();
}

#[test]
fn only_viewers_that_draw_the_pointer_get_it_beside_the_picture() {
    use rdpv_core::session::draws_pointer;
    assert!(draws_pointer("rdpv", 1258));
    // Older versions, and other programs.
    assert!(!draws_pointer("rdpv", 0));
    assert!(!draws_pointer("PC", 22631));
}

#[test]
fn every_place_of_the_hosts_own_mouse_is_shown_at_once() {
    let pointer = Arc::new(Mutex::new(rdpv_host::pointer::PointerNow {
        x: 0,
        y: 0,
        shape: Some(1),
    }));
    let r = start_with(WithPointer {
        picture: SyntheticSource::new(640, 480),
        pointer: Arc::clone(&pointer),
        in_picture: Arc::new(std::sync::atomic::AtomicBool::new(true)),
    });
    let mut s = connect(params(r.port, &r.password, Some(r.fingerprint.clone())))
        .unwrap_or_else(|f| panic!("connect failed: {f:?}"));
    // Someone at the host moves the mouse for two seconds.
    let mover = std::thread::spawn(move || {
        for x in 0..400 {
            pointer.lock().expect("pointer").x = x * 5;
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    let (mut places, mut last) = (0, 0);
    while last != 399 * 5 {
        assert!(Instant::now() < deadline, "stopped at {last}");
        let now: Vec<u16> = s
            .poll()
            .0
            .iter()
            .filter_map(|e| match e {
                SessionEvent::PointerAt { x, .. } => Some(*x),
                _ => None,
            })
            .collect();
        assert!(now.len() <= 1, "handed over in a bunch: {now:?}");
        places += now.len();
        last = now.last().copied().unwrap_or(last);
    }
    mover.join().expect("mover");
    assert!(places > 20, "only {places} places");
    s.disconnect();
}

/// A screen that changes its size while someone moves the mouse there.
struct ResizableWithPointer {
    screen: Resizable,
    pointer: Arc<Mutex<rdpv_host::pointer::PointerNow>>,
}

impl rdpv_host::FrameSource for ResizableWithPointer {
    fn size(&mut self) -> (u16, u16) {
        self.screen.size()
    }
    fn capture(&mut self) -> anyhow::Result<rdpv_host::Frame> {
        self.screen.capture()
    }
    fn pointer(&self) -> Option<Box<dyn rdpv_host::pointer::PointerSource>> {
        Some(Box::new(TestPointer(Arc::clone(&self.pointer))))
    }
    fn pointer_in_picture(&mut self, _: bool) {}
}

/// The viewer's small messages that keep its line awake are on the way when the
/// Host announces the new size. They must not end the connection.
#[test]
fn a_resolution_change_survives_messages_already_on_the_way() {
    let switched = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let pointer = Arc::new(Mutex::new(rdpv_host::pointer::PointerNow {
        x: 0,
        y: 0,
        shape: Some(1),
    }));
    let r = start_with(ResizableWithPointer {
        screen: Resizable {
            small: SyntheticSource::new(640, 480),
            big: SyntheticSource::new(800, 600),
            switched: Arc::clone(&switched),
        },
        pointer: Arc::clone(&pointer),
    });
    let mut s = connect(params(r.port, &r.password, Some(r.fingerprint.clone())))
        .unwrap_or_else(|f| panic!("connect failed: {f:?}"));
    s.host_is_cipher_desk();
    for round in 0..4u16 {
        // Someone moves the mouse there, so this device keeps its line awake.
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut x = 0;
        while s.signs_of_life() < 3 {
            assert!(Instant::now() < deadline, "no signs of life");
            x = (x + 5) % 600;
            pointer.lock().expect("pointer").x = x;
            for e in s.poll().0 {
                assert!(!matches!(e, SessionEvent::Ended(_)), "ended: {e:?}");
            }
        }
        // The size changes while this device isn't reading: its next message
        // goes out before it knows.
        let big = round % 2 == 0;
        switched.store(big, std::sync::atomic::Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(600));
        let wanted = if big { (800, 600) } else { (640, 480) };
        let (mut resized, mut updated) = (false, false);
        while !(resized && updated) {
            assert!(Instant::now() < deadline, "round {round}: no new size");
            for e in s.poll().0 {
                match e {
                    SessionEvent::Resized { width, height } => {
                        assert_eq!((width, height), wanted);
                        resized = true;
                    }
                    SessionEvent::Updated(_) if resized => updated = true,
                    SessionEvent::Ended(err) => panic!("round {round}: ended: {err:?}"),
                    _ => {}
                }
            }
        }
    }
    s.disconnect();
}

/// A line between the viewer and the Host that a test can cut.
#[cfg(windows)]
struct Line {
    port: u16,
    now: Arc<Mutex<Vec<std::net::TcpStream>>>,
    /// Bytes to the Host and to the viewer since the last cut.
    moved: [Arc<std::sync::atomic::AtomicU64>; 2],
}

#[cfg(windows)]
impl Line {
    fn to(host: u16) -> Self {
        use std::io::{Read as _, Write as _};
        use std::net::{Shutdown, TcpListener, TcpStream};
        let listener = TcpListener::bind("127.0.0.1:0").expect("line");
        let port = listener.local_addr().expect("address").port();
        let now = Arc::new(Mutex::new(Vec::new()));
        let moved: [Arc<std::sync::atomic::AtomicU64>; 2] = [Arc::default(), Arc::default()];
        let (streams, counts) = (Arc::clone(&now), moved.clone());
        std::thread::spawn(move || {
            for viewer in listener.incoming().flatten() {
                let Ok(host) = TcpStream::connect(("127.0.0.1", host)) else {
                    continue;
                };
                let copy = |s: &TcpStream| s.try_clone().expect("clone");
                streams
                    .lock()
                    .expect("streams")
                    .extend([copy(&viewer), copy(&host)]);
                let ways = [(copy(&viewer), copy(&host)), (host, viewer)];
                for ((mut from, mut to), count) in ways.into_iter().zip(counts.clone()) {
                    std::thread::spawn(move || {
                        let mut buf = [0; 16 * 1024];
                        while let Ok(n @ 1..) = from.read(&mut buf) {
                            count.fetch_add(n as u64, std::sync::atomic::Ordering::SeqCst);
                            if to.write_all(&buf[..n]).is_err() {
                                break;
                            }
                        }
                        let _ = to.shutdown(Shutdown::Both);
                    });
                }
            }
        });
        Self { port, now, moved }
    }

    fn cut(&self) {
        for s in self.now.lock().expect("streams").drain(..) {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
        for m in &self.moved {
            m.store(0, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

/// Files go on where they stopped when the connection breaks half-way, in
/// both directions; a copy cancelled meanwhile does not come back.
#[cfg(windows)]
#[test]
fn a_file_copy_goes_on_after_the_connection_broke() {
    use rdpv_core::session::Session;
    const SIZE: usize = 60_000_000;
    let r = start();
    let line = Line::to(r.port);
    let here = tempfile::tempdir().expect("dir");
    let received = here.path().join("Received");
    let bytes: Vec<u8> = (0..SIZE as u32).map(|i| (i / 7 % 253) as u8).collect();
    let file = here.path().join("big.bin");
    std::fs::write(&file, &bytes).expect("file");
    let open = || {
        let mut p = params(line.port, &r.password, Some(r.fingerprint.clone()));
        p.clipboard = rdpv_core::clipboard::ClipboardPolicy {
            local_to_host: true,
            host_to_local: true,
            max_bytes: 1024 * 1024,
        };
        p.receive_dir = Some(received.clone());
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            match connect(p) {
                Ok(mut s) => {
                    s.host_is_cipher_desk();
                    return s;
                }
                Err(f) => assert!(Instant::now() < deadline, "connect failed: {f:?}"),
            }
            std::thread::sleep(Duration::from_millis(300));
            p = params(line.port, &r.password, Some(r.fingerprint.clone()));
            p.clipboard = rdpv_core::clipboard::ClipboardPolicy {
                local_to_host: true,
                host_to_local: true,
                max_bytes: 1024 * 1024,
            };
            p.receive_dir = Some(received.clone());
        }
    };
    let wait = |s: &mut Session, what: &str, done: &mut dyn FnMut(&SessionEvent) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            assert!(Instant::now() < deadline, "{what}: never happened");
            for e in s.poll().0 {
                if done(&e) {
                    return;
                }
                assert!(!matches!(e, SessionEvent::Ended(_)), "{what}: ended");
            }
        }
    };
    let quiet = |s: &mut Session, long: u64| {
        let until = Instant::now() + Duration::from_secs(long);
        let mut got = Vec::new();
        while Instant::now() < until {
            got.extend(s.poll().0.into_iter().filter(|e| {
                !matches!(
                    e,
                    SessionEvent::Updated(_)
                        | SessionEvent::Pointer(_)
                        | SessionEvent::PointerAt { .. }
                        | SessionEvent::RemoteClipboardText(_)
                )
            }));
        }
        got
    };
    let moved = |way: usize| line.moved[way].load(std::sync::atomic::Ordering::SeqCst);
    let half = |p: u8| (30..90).contains(&p);

    // To the Host.
    let mut s = open();
    quiet(&mut s, 2);
    s.send_files(vec![file.clone()]).expect("send");
    wait(
        &mut s,
        "half sent",
        &mut |e| matches!(e, SessionEvent::SendProgress { percent, .. } if half(*percent)),
    );
    line.cut();
    drop(s);
    let mut s = open();
    // The app offers this device's text right after connecting: it must not
    // end the copy.
    s.offer_local_clipboard("some text".into()).expect("text");
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        assert!(Instant::now() < deadline, "never arrived at the Host");
        s.poll();
        if let Ok(HostEvent::FileReceived { name }) = r.events.try_recv() {
            assert_eq!(name, "big.bin");
            break;
        }
    }
    let there = r._dir.path().join("Received").join("big.bin");
    assert!(std::fs::read(&there).expect("arrived") == bytes, "differs");
    assert!(moved(0) < SIZE as u64 * 8 / 10, "sent again: {}", moved(0));

    // To the viewer.
    r._host.send_files(vec![file.clone()]);
    wait(
        &mut s,
        "half received",
        &mut |e| matches!(e, SessionEvent::FileProgress { percent, .. } if half(*percent)),
    );
    line.cut();
    drop(s);
    let mut s = open();
    let mut arrived = None;
    wait(&mut s, "the rest", &mut |e| {
        if let SessionEvent::FileReceived { path, .. } = e {
            arrived = Some(path.clone());
        }
        arrived.is_some()
    });
    let path = arrived.expect("path");
    assert!(std::fs::read(path).expect("arrived") == bytes, "differs");
    assert!(moved(1) < SIZE as u64 * 8 / 10, "sent again: {}", moved(1));

    // Cancelled while the connection is gone, both ways.
    r._host.send_files(vec![file.clone()]);
    wait(
        &mut s,
        "half received again",
        &mut |e| matches!(e, SessionEvent::FileProgress { percent, .. } if half(*percent)),
    );
    line.cut();
    drop(s);
    assert!(rdpv_core::session::cancel_waiting_copy());
    let mut s = open();
    let after = quiet(&mut s, 5);
    assert!(after.is_empty(), "came back: {after:?}");
    s.send_files(vec![file]).expect("send");
    wait(
        &mut s,
        "half sent again",
        &mut |e| matches!(e, SessionEvent::SendProgress { percent, .. } if half(*percent)),
    );
    line.cut();
    drop(s);
    assert!(rdpv_core::session::cancel_waiting_copy());
    let mut s = open();
    let after = quiet(&mut s, 5);
    assert!(after.is_empty(), "sent again: {after:?}");
    s.disconnect();
}

/// Signs in like the app does: `Err` is the host's answer.
fn come(r: &Running, place: PlaceWish) -> Result<Session, ConnectionError> {
    let mut p = params(r.port, &r.password, Some(r.fingerprint.clone()));
    p.place = place;
    let mut s = connect(p).map_err(|f| f.error())?;
    s.host_is_cipher_desk();
    s.admitted(&|| true)?;
    Ok(s)
}

/// Like [`come`], and again when the computer is free now.
fn come_in(r: &Running, place: PlaceWish) -> Result<Session, ConnectionError> {
    for _ in 0..3 {
        match come(r, place) {
            Err(ConnectionError::FreeNow) => {}
            other => return other,
        }
    }
    come(r, place)
}

/// Polls until there were `wanted` pictures. (Loading Windows' video parts for
/// the first time can hold up every thread of the tests for many seconds.)
fn sees_pictures(s: &mut Session, wanted: usize) {
    sees(s, wanted, "it");
}

fn sees(s: &mut Session, wanted: usize, who: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut pictures = 0;
    while pictures < wanted {
        assert!(
            Instant::now() < deadline,
            "{who}: only {pictures} pictures. Log:\n{}",
            video_log()
        );
        for e in s.poll().0 {
            match e {
                SessionEvent::Updated(_) => pictures += 1,
                SessionEvent::Ended(e) => panic!("ended: {e:?}"),
                _ => {}
            }
        }
    }
}

/// Polls until the session ends; how it ended.
fn ends(s: &mut Session) -> Option<ConnectionError> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        for e in s.poll().0 {
            if let SessionEvent::Ended(e) = e {
                return e;
            }
        }
        assert!(Instant::now() < deadline, "the session goes on");
    }
}

#[test]
fn another_device_is_told_the_computer_is_in_use_and_can_take_over() {
    let r = start();
    let mut first = come(&r, PlaceWish::IfFree).expect("first device");
    sees_pictures(&mut first, 3);

    // The second one signs in, is told, and the first goes on undisturbed.
    let watching = std::thread::spawn(move || {
        sees_pictures(&mut first, 60);
        first
    });
    for _ in 0..2 {
        assert_eq!(
            come(&r, PlaceWish::IfFree).err(),
            Some(ConnectionError::InUse)
        );
    }
    let mut first = watching.join().expect("the first device goes on");

    // Its user chooses to take over: the first is told why it ended (which
    // it doesn't answer by connecting again), the second gets the screen.
    let told = std::thread::spawn(move || ends(&mut first));
    let mut second = come_in(&r, PlaceWish::TakeOver).expect("takes over");
    assert_eq!(
        told.join().expect("first"),
        Some(ConnectionError::SessionTakenOver)
    );
    assert!(!ConnectionError::SessionTakenOver.auto_reconnect_allowed());
    sees_pictures(&mut second, 3);
    second
        .send_input(vec![InputEvent::MouseMove { x: 9, y: 8 }])
        .expect("input");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !r
        .inputs
        .lock()
        .expect("inputs")
        .contains(&Input::MoveTo { x: 9, y: 8 })
    {
        assert!(Instant::now() < deadline, "no input");
        let _ = second.poll();
    }

    // What the person at the computer is told: one viewer after the other.
    let shown: Vec<_> = r
        .events
        .try_iter()
        .filter(|e| !matches!(e, HostEvent::Listening { .. }))
        .collect();
    let connected = |e: &HostEvent| matches!(e, HostEvent::ViewerConnected { .. });
    assert_eq!(
        shown.iter().filter(|e| connected(e)).count(),
        2,
        "{shown:?}"
    );
    assert_eq!(shown.len(), 3, "{shown:?}");
    assert_eq!(shown[1], HostEvent::ViewerDisconnected, "{shown:?}");
    second.disconnect();
}

#[test]
fn only_the_right_password_learns_that_the_computer_is_in_use() {
    let r = start();
    let mut first = come(&r, PlaceWish::IfFree).expect("first device");
    sees_pictures(&mut first, 1);
    let staying = std::thread::spawn(move || {
        sees_pictures(&mut first, 90);
        first
    });
    let mut p = params(
        r.port,
        &wrong_password(&r.password),
        Some(r.fingerprint.clone()),
    );
    p.place = PlaceWish::TakeOver;
    match connect(p) {
        Err(f) => assert_eq!(f.error(), ConnectionError::WrongCredentials),
        Ok(_) => panic!("a wrong password got in"),
    }
    let mut first = staying.join().expect("the first device stays");
    let events: Vec<_> = r.events.try_iter().collect();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, HostEvent::SignInFailed { .. })),
        "{events:?}"
    );
    assert!(
        !events.contains(&HostEvent::ViewerDisconnected),
        "{events:?}"
    );
    // An "is it online?" check is no trouble either.
    drop(std::net::TcpStream::connect(("127.0.0.1", r.port)).expect("online"));
    sees_pictures(&mut first, 5);
    first.disconnect();
}

#[test]
fn a_device_whose_line_broke_gets_its_place_back_at_once() {
    let r = start();
    let mut old = come(&r, PlaceWish::IfFree).expect("first");
    sees_pictures(&mut old, 1);
    // The old connection is still open, but nobody reads it any more.
    let started = Instant::now();
    let mut back = come_in(&r, PlaceWish::BackAgain).expect("back again");
    assert!(
        started.elapsed() < Duration::from_secs(12),
        "{:?}",
        started.elapsed()
    );
    sees_pictures(&mut back, 3);
    drop(old);
    back.disconnect();
}

#[test]
fn nobody_takes_over_what_the_person_at_the_computer_allowed() {
    let r = start_full(SyntheticSource::new(640, 480), true);
    let mut p = params(r.port, &r.password, Some(r.fingerprint.clone()));
    let mut first = connect(p).expect("first");
    r._host.approve(true);
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut pictures = 0;
    while pictures < 2 {
        assert!(Instant::now() < deadline);
        r._host.approve(true);
        pictures += first
            .poll()
            .0
            .iter()
            .filter(|e| matches!(e, SessionEvent::Updated(_)))
            .count();
    }
    p = params(r.port, &r.password, Some(r.fingerprint.clone()));
    p.place = PlaceWish::TakeOver;
    p.connect_timeout = Duration::from_secs(3);
    let second = std::thread::spawn(move || connect(p).err().map(|f| f.error()));
    sees_pictures(&mut first, 60);
    assert!(
        second.join().expect("second").is_some(),
        "it waits, as before"
    );
    first.disconnect();
}

/// Another device that watches, once it is told so.
fn watch(r: &Running) -> Session {
    let mut s = come(r, PlaceWish::Watch).expect("may watch");
    let deadline = Instant::now() + Duration::from_secs(10);
    let (mut told, mut pictures) = (false, 0);
    while !told || pictures < 3 {
        assert!(
            Instant::now() < deadline,
            "told {told}, {pictures} pictures"
        );
        for e in s.poll().0 {
            match e {
                SessionEvent::Watching => told = true,
                SessionEvent::Updated(_) => pictures += 1,
                SessionEvent::Ended(e) => panic!("ended: {e:?}"),
                _ => {}
            }
        }
    }
    s
}

fn happened(r: &Running, wanted: impl Fn(&HostEvent) -> bool) -> Vec<HostEvent> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut all = Vec::new();
    while !all.iter().any(&wanted) {
        assert!(Instant::now() < deadline, "{all:?}");
        all.extend(r.events.recv_timeout(Duration::from_millis(100)));
    }
    all
}

#[test]
fn a_second_device_watches_while_the_first_one_stays_in_control() {
    let r = start();
    let mut first = come(&r, PlaceWish::IfFree).expect("first device");
    sees_pictures(&mut first, 3);
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let going_on = std::thread::spawn({
        let stop = Arc::clone(&stop);
        move || {
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                for e in first.poll().0 {
                    assert!(
                        !matches!(e, SessionEvent::Ended(_) | SessionEvent::Watching),
                        "{e:?}"
                    );
                }
            }
            first
        }
    });

    let mut second = watch(&r);
    sees_pictures(&mut second, 20);
    // What it sends goes nowhere.
    let _ = second.send_input(vec![
        InputEvent::MouseMove { x: 9, y: 8 },
        InputEvent::MouseDown(PointerButton::Left),
    ]);
    sees_pictures(&mut second, 20);

    // Only one watches; everybody else still gets an answer meanwhile, and a
    // wrong password is still counted.
    let watching = std::thread::spawn(move || {
        sees_pictures(&mut second, 100);
        second
    });
    assert_eq!(
        come(&r, PlaceWish::IfFree).err(),
        Some(ConnectionError::InUse)
    );
    match connect(params(
        r.port,
        &wrong_password(&r.password),
        Some(r.fingerprint.clone()),
    )) {
        Err(f) => assert_eq!(f.error(), ConnectionError::WrongCredentials),
        Ok(_) => panic!("a wrong password got in"),
    }
    let mut second = watching.join().expect("goes on watching");

    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let mut first = going_on.join().expect("the first device goes on");
    first
        .send_input(vec![InputEvent::MouseMove { x: 5, y: 6 }])
        .expect("input");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let inputs = r.inputs.lock().expect("inputs").clone();
        if inputs.contains(&Input::MoveTo { x: 5, y: 6 }) {
            assert!(
                !inputs.contains(&Input::MoveTo { x: 9, y: 8 }),
                "{inputs:?}"
            );
            assert!(
                !inputs.iter().any(|i| matches!(i, Input::Button { .. })),
                "{inputs:?}"
            );
            break;
        }
        assert!(Instant::now() < deadline, "no input");
        let _ = first.poll();
    }

    // The first one leaves: the second goes on watching, and the place is free.
    first.disconnect();
    let events = happened(&r, |e| *e == HostEvent::ViewerDisconnected);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, HostEvent::WatcherConnected { .. }))
            .count(),
        1,
        "{events:?}"
    );
    assert!(
        !events.contains(&HostEvent::WatcherDisconnected),
        "{events:?}"
    );
    sees_pictures(&mut second, 20);
    let mut third = come_in(&r, PlaceWish::IfFree).expect("the place is free");
    sees_pictures(&mut third, 5);
    sees_pictures(&mut second, 5);
    second.disconnect();
    happened(&r, |e| *e == HostEvent::WatcherDisconnected);
    sees_pictures(&mut third, 5);
    third.disconnect();
}

#[test]
fn a_watcher_whose_line_broke_comes_back_and_stays_when_another_takes_over() {
    let r = start();
    let mut first = come(&r, PlaceWish::IfFree).expect("first device");
    sees_pictures(&mut first, 1);
    let first = std::thread::spawn(move || ends(&mut first));
    let old = watch(&r);
    // (All devices here have the same address, so this is the same one.)
    let mut back = watch(&r);
    drop(old);
    let back = std::thread::spawn(move || {
        sees_pictures(&mut back, 90);
        back
    });
    let mut third = come_in(&r, PlaceWish::TakeOver).expect("takes over");
    assert_eq!(
        first.join().expect("first"),
        Some(ConnectionError::SessionTakenOver)
    );
    sees_pictures(&mut third, 5);
    let mut back = back.join().expect("goes on watching");
    sees_pictures(&mut back, 5);
    // Sharing stops: at once, for both.
    let stopping = Instant::now();
    r._host.stop();
    assert!(stopping.elapsed() < Duration::from_secs(5));
}

/// Waits until the mouse place `at` from `s` arrives (or doesn't).
fn moves_the_mouse(r: &Running, s: &mut Session, at: (u16, u16)) -> bool {
    let _ = s.send_input(vec![InputEvent::MouseMove { x: at.0, y: at.1 }]);
    let deadline = Instant::now() + Duration::from_secs(3);
    let wanted = Input::MoveTo { x: at.0, y: at.1 };
    while Instant::now() < deadline {
        if r.inputs.lock().expect("inputs").contains(&wanted) {
            return true;
        }
        let _ = s.poll();
    }
    false
}

#[test]
fn two_devices_change_places_back_and_forth() {
    let r = start();
    let mut in_control = come(&r, PlaceWish::IfFree).expect("first device");
    sees_pictures(&mut in_control, 3);
    let mut watcher = watch(&r);
    for round in 0..4u16 {
        // The watcher leaves its place and takes control; the other one is
        // told that it can go on watching.
        let told = std::thread::spawn(move || ends(&mut in_control));
        watcher.disconnect();
        let mut new = come_in(&r, PlaceWish::TakeControl).expect("takes control");
        assert_eq!(
            told.join().expect("told"),
            Some(ConnectionError::ControlTaken),
            "round {round}"
        );
        sees_pictures(&mut new, 3);
        assert!(moves_the_mouse(&r, &mut new, (20 + round, 7)), "{round}");
        let going_on = std::thread::spawn(move || {
            sees_pictures(&mut new, 30);
            new
        });
        watcher = watch(&r);
        assert!(!moves_the_mouse(&r, &mut watcher, (90 + round, 7)));
        in_control = going_on.join().expect("goes on");
    }
    // The one in control leaves: control doesn't jump to the watcher, but it
    // can take it.
    in_control.disconnect();
    happened(&r, |e| *e == HostEvent::ViewerDisconnected);
    assert!(!moves_the_mouse(&r, &mut watcher, (200, 7)));
    watcher.disconnect();
    let mut last = come_in(&r, PlaceWish::TakeControl).expect("takes control");
    assert!(moves_the_mouse(&r, &mut last, (201, 7)));
    last.disconnect();
}

#[test]
fn the_place_is_kept_for_the_one_that_takes_control() {
    let r = start();
    let mut first = come(&r, PlaceWish::IfFree).expect("first device");
    sees_pictures(&mut first, 3);
    let told = std::thread::spawn(move || ends(&mut first));
    // It gets the answer "connect again", and is slow to do that.
    assert_eq!(
        come(&r, PlaceWish::TakeControl).err(),
        Some(ConnectionError::FreeNow)
    );
    assert_eq!(
        told.join().expect("told"),
        Some(ConnectionError::ControlTaken)
    );
    // The first one is quicker, but only wants to watch now.
    assert_eq!(
        come(&r, PlaceWish::Watch).err(),
        Some(ConnectionError::FreeNow)
    );
    let mut second = come_in(&r, PlaceWish::TakeControl).expect("takes control");
    sees_pictures(&mut second, 3);
    let going_on = std::thread::spawn(move || sees_pictures(&mut second, 30));
    watch(&r).disconnect();
    going_on.join().expect("goes on");
}

/// The one in control goes on until it is asked, and answers (or not).
fn asked(
    mut s: Session,
    answer: Option<bool>,
) -> std::thread::JoinHandle<(Session, Vec<SessionEvent>)> {
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut seen = Vec::new();
        loop {
            assert!(Instant::now() < deadline, "{seen:?}");
            for e in s.poll().0 {
                match e {
                    SessionEvent::ControlAsked => {
                        seen.push(e);
                        if let Some(yes) = answer {
                            s.answer_control(yes).expect("answers");
                        }
                        if answer == Some(false) {
                            return (s, seen);
                        }
                    }
                    SessionEvent::ControlAskedNoMore | SessionEvent::Ended(_) => {
                        seen.push(e);
                        return (s, seen);
                    }
                    _ => {}
                }
            }
        }
    })
}

#[test]
fn the_one_in_control_is_asked_when_the_computer_says_so() {
    let r = start_config(SyntheticSource::new(640, 480), false, None, true);
    let mut first = come(&r, PlaceWish::IfFree).expect("first device");
    sees_pictures(&mut first, 3);
    // Watching needs no question, and a second device still hears about it.
    let staying = std::thread::spawn(move || {
        sees_pictures(&mut first, 60);
        first
    });
    watch(&r).disconnect();
    let mut first = staying.join().expect("stays");

    // No: it stays in control, whichever way the other one asks.
    for wish in [PlaceWish::TakeControl, PlaceWish::TakeOver] {
        let answers = asked(first, Some(false));
        assert_eq!(
            come(&r, wish).err(),
            Some(ConnectionError::ControlDeclined),
            "{wish:?}"
        );
        first = answers.join().expect("answers").0;
    }
    assert!(moves_the_mouse(&r, &mut first, (33, 44)));

    // Whoever asked goes away: the question is taken back.
    let waits = asked(first, None);
    let mut p = params(r.port, &r.password, Some(r.fingerprint.clone()));
    p.place = PlaceWish::TakeControl;
    let mut asks = connect(p).expect("signs in");
    asks.host_is_cipher_desk();
    let started = Instant::now();
    let _ = asks.admitted(&|| started.elapsed() < Duration::from_secs(2));
    asks.disconnect();
    let (first, seen) = waits.join().expect("waits");
    assert_eq!(
        seen,
        [SessionEvent::ControlAsked, SessionEvent::ControlAskedNoMore]
    );

    // Yes: they change places.
    let answers = asked(first, Some(true));
    let mut second = come_in(&r, PlaceWish::TakeControl).expect("takes control");
    let (_, seen) = answers.join().expect("answers");
    assert_eq!(
        seen,
        [
            SessionEvent::ControlAsked,
            SessionEvent::Ended(Some(ConnectionError::ControlTaken))
        ]
    );
    assert!(moves_the_mouse(&r, &mut second, (34, 45)));
    // The answers never became mouse movements.
    let inputs = r.inputs.lock().expect("inputs").clone();
    assert!(
        !inputs
            .iter()
            .any(|i| matches!(i, Input::MoveTo { x, .. } if *x > 60_000)),
        "{inputs:?}"
    );
    second.disconnect();
}

#[test]
fn watching_a_free_computer_is_an_ordinary_connection() {
    let r = start();
    let mut only = come(&r, PlaceWish::Watch).expect("comes in");
    sees_pictures(&mut only, 3);
    happened(&r, |e| matches!(e, HostEvent::ViewerConnected { .. }));
    only.disconnect();
}

#[test]
fn video_level_for_a_watcher_too_with_a_resolution_change() {
    let switched = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let r = start_with(Resizable {
        small: SyntheticSource::new(640, 480),
        big: SyntheticSource::new(800, 600),
        switched: Arc::clone(&switched),
    });
    let mut p = params_with(
        r.port,
        &r.password,
        Some(r.fingerprint.clone()),
        Quality::Video,
    );
    video_log(); // starts collecting
    let mut first = connect(p).unwrap_or_else(|f| panic!("first: {f:?}\n{}", video_log()));
    sees(&mut first, 3, "first");
    let going_on = std::thread::spawn(move || {
        sees(&mut first, 60, "first goes on");
        first
    });
    p = params_with(
        r.port,
        &r.password,
        Some(r.fingerprint.clone()),
        Quality::Video,
    );
    p.place = PlaceWish::Watch;
    let mut second = connect(p).expect("second device");
    second.host_is_cipher_desk();
    second.admitted(&|| true).expect("may watch");
    sees(&mut second, 10, "second");
    let first = going_on.join().expect("goes on");
    switched.store(true, std::sync::atomic::Ordering::SeqCst);
    let first = std::thread::spawn(move || {
        let mut first = first;
        while first.size() != (800, 600) {
            let _ = first.poll();
        }
        sees(&mut first, 10, "first, new size");
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    while second.size() != (800, 600) {
        assert!(Instant::now() < deadline, "still {:?}", second.size());
        let _ = second.poll();
    }
    sees(&mut second, 5, "second, new size");
    first.join().expect("first");
    second.disconnect();
}
