//! The shared computer's sound, from a stand-in recorder through the Host and
//! the connection to the viewer: only when both sides switched it on.

#![allow(clippy::expect_used, clippy::panic)]

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use rdpv_core::input::{parse_endpoint, parse_username};
use rdpv_core::profiles::Quality;
use rdpv_core::secret::SecretString;
use rdpv_core::session::{connect, ConnectParams, InputEvent, PlaceWish, Session, SessionEvent};
use rdpv_core::sound::SoundSink;
use rdpv_host::sound::SoundConfig;
use rdpv_host::{HostConfig, HostEvent, Input, RecordingSink, SyntheticSource};
use rdpv_sound::codec::Unpacker;
use rdpv_sound::record::Recorder;
use rdpv_sound::{SoundError, CHANNELS, RATE};

const USER: &str = "viewer";

/// "Plays" a tone; counts how often it was opened and read.
struct Tone {
    since: Instant,
    given: u64,
    reads: Arc<AtomicU32>,
}

impl Recorder for Tone {
    fn read(&mut self, to: &mut Vec<i16>) -> Result<(), SoundError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let ms = u64::try_from(self.since.elapsed().as_millis()).unwrap_or(0);
        let due = ms * u64::from(RATE) / 1000;
        for n in self.given..due {
            let v = if (n / 50) % 2 == 0 { 8000 } else { -8000 };
            to.extend([v; CHANNELS]);
        }
        self.given = due;
        Ok(())
    }
}

/// A picture that can change its size.
struct Picture {
    small: SyntheticSource,
    big: SyntheticSource,
    switched: Arc<AtomicBool>,
}

impl rdpv_host::FrameSource for Picture {
    fn size(&mut self) -> (u16, u16) {
        self.now().size()
    }
    fn capture(&mut self) -> anyhow::Result<rdpv_host::Frame> {
        self.now().capture()
    }
}

impl Picture {
    fn now(&mut self) -> &mut SyntheticSource {
        if self.switched.load(Ordering::SeqCst) {
            &mut self.big
        } else {
            &mut self.small
        }
    }
}

struct Shared {
    host: rdpv_host::HostHandle,
    _events: mpsc::Receiver<HostEvent>,
    inputs: Arc<Mutex<Vec<Input>>>,
    port: u16,
    password: String,
    fingerprint: String,
    opened: Arc<AtomicU32>,
    reads: Arc<AtomicU32>,
    big: Arc<AtomicBool>,
    _dir: tempfile::TempDir,
}

fn share(allowed: bool) -> Shared {
    let dir = tempfile::tempdir().expect("temp dir");
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .expect("free port");
    let password = format!("Sound-{}-{port}", std::process::id());
    let (opened, reads) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
    let (count, its_reads) = (Arc::clone(&opened), Arc::clone(&reads));
    let sound = SoundConfig {
        allowed,
        open: Arc::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(Tone {
                since: Instant::now(),
                given: 0,
                reads: Arc::clone(&its_reads),
            }))
        }),
    };
    let big = Arc::new(AtomicBool::new(false));
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let (tx, events) = mpsc::channel();
    let host = rdpv_host::start_on(
        HostConfig {
            port,
            username: USER.into(),
            password: SecretString::new(password.clone()),
            data_dir: dir.path().to_path_buf(),
            require_approval: false,
            second_factor: None,
            tailnet_only: false,
            ask_control: false,
            sound: Some(sound),
        },
        "127.0.0.1".parse().expect("ip"),
        Picture {
            small: SyntheticSource::new(640, 480),
            big: SyntheticSource::new(800, 600),
            switched: Arc::clone(&big),
        },
        RecordingSink(Arc::clone(&inputs)),
        tx,
    )
    .expect("host starts");
    let fingerprint = rdpv_host::fingerprint(dir.path()).expect("fingerprint");
    Shared {
        host,
        _events: events,
        inputs,
        port,
        password,
        fingerprint,
        opened,
        reads,
        big,
        _dir: dir,
    }
}

type Heard = Arc<Mutex<Vec<(Vec<u8>, u32)>>>;

struct Viewer {
    session: Session,
    heard: Heard,
    offered: Option<bool>,
    resized: bool,
    pictures: u32,
}

impl Viewer {
    fn new(r: &Shared, place: PlaceWish) -> Self {
        let heard = Heard::default();
        let keeps = Arc::clone(&heard);
        let session = connect(ConnectParams {
            endpoint: parse_endpoint("127.0.0.1", &r.port.to_string()).expect("endpoint"),
            username: parse_username(USER).expect("username"),
            password: SecretString::new(r.password.clone()),
            desktop_width: 800,
            desktop_height: 600,
            pinned_fingerprint: Some(r.fingerprint.clone()),
            connect_timeout: Duration::from_secs(10),
            clipboard: rdpv_core::clipboard::ClipboardPolicy::off(),
            receive_dir: None,
            quality: Quality::Balanced,
            second_factor: None,
            place,
            sound: Some(SoundSink(Arc::new(move |piece, at| {
                if let Ok(mut h) = keeps.lock() {
                    h.push((piece, at));
                }
            }))),
        })
        .unwrap_or_else(|f| panic!("connect failed: {f:?}"));
        Self {
            session,
            heard,
            offered: None,
            resized: false,
            pictures: 0,
        }
    }

    fn poll(&mut self) {
        for e in self.session.poll().0 {
            match e {
                SessionEvent::SoundOffered(yes) => self.offered = Some(yes),
                SessionEvent::Resized { .. } => self.resized = true,
                SessionEvent::Updated(_) => self.pictures += 1,
                SessionEvent::Ended(why) => panic!("session ended: {why:?}"),
                _ => {}
            }
        }
    }

    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(45);
        while !done(self) {
            assert!(Instant::now() < end, "{what}");
            self.poll();
        }
    }

    fn for_ms(&mut self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            self.poll();
        }
    }

    fn pieces(&self) -> usize {
        self.heard.lock().map_or(0, |h| h.len())
    }

    fn forget(&self) {
        if let Ok(mut h) = self.heard.lock() {
            h.clear();
        }
    }

    fn until_heard(&mut self, more: usize) {
        self.forget();
        self.until("no sound", |v| v.pieces() >= more);
    }

    /// Lets what is under way arrive, then nothing more may come.
    fn stays_silent(&mut self) {
        self.for_ms(700);
        self.forget();
        self.for_ms(700);
        assert_eq!(self.pieces(), 0, "sound came though it is off");
    }
}

#[test]
fn sound_comes_only_while_both_sides_want_it() {
    let r = share(false);
    let mut v = Viewer::new(&r, PlaceWish::IfFree);
    // Wanted here, not allowed there: nothing is even recorded.
    v.session.set_sound(true).expect("set");
    v.until("no picture", |v| v.pictures > 2);
    v.stays_silent();
    assert_eq!((v.offered, r.opened.load(Ordering::SeqCst)), (None, 0));
    // Allowed now: it starts by itself.
    r.host.allow_sound(true);
    v.until_heard(30);
    assert_eq!(v.offered, Some(true));
    // It is the tone.
    let mut unpacker = Unpacker::new().expect("unpacker");
    let pieces = v.heard.lock().map(|h| h.clone()).unwrap_or_default();
    let mut loud = 0;
    for (piece, _) in &pieces {
        let values = unpacker.unpack(piece).expect("a whole piece");
        loud += usize::from(values.iter().any(|v| v.unsigned_abs() > 4000));
    }
    assert!(loud + 3 > pieces.len(), "{loud} of {}", pieces.len());
    assert!(pieces.windows(2).all(|w| w[0].1 < w[1].1), "in order");
    // Off here: the recording stops too.
    v.session.set_sound(false).expect("set");
    v.stays_silent();
    let reads = r.reads.load(Ordering::SeqCst);
    v.for_ms(300);
    assert_eq!(r.reads.load(Ordering::SeqCst), reads, "still recording");
    // On again, then no longer allowed there.
    v.session.set_sound(true).expect("set");
    v.until_heard(10);
    r.host.allow_sound(false);
    v.until("not told", |v| v.offered == Some(false));
    v.stays_silent();
    let reads = r.reads.load(Ordering::SeqCst);
    v.for_ms(300);
    assert_eq!(r.reads.load(Ordering::SeqCst), reads, "still recording");
    // None of that moved the mouse.
    v.session
        .send_input(vec![InputEvent::MouseMove { x: 100, y: 50 }])
        .expect("input");
    v.for_ms(500);
    let inputs = r.inputs.lock().map(|i| i.clone()).unwrap_or_default();
    assert_eq!(inputs, [Input::MoveTo { x: 100, y: 50 }]);
}

#[test]
fn sound_goes_on_after_a_resolution_change() {
    let r = share(true);
    let mut v = Viewer::new(&r, PlaceWish::IfFree);
    v.session.set_sound(true).expect("set");
    v.until_heard(10);
    r.big.store(true, Ordering::SeqCst);
    v.until("no new size", |v| v.resized);
    v.for_ms(500);
    v.until_heard(50);
    assert!(v.pictures > 0);
}

#[test]
fn the_next_viewer_starts_without_sound() {
    let r = share(true);
    let mut first = Viewer::new(&r, PlaceWish::IfFree);
    first.session.set_sound(true).expect("set");
    first.until_heard(10);
    first.session.disconnect();
    std::thread::sleep(Duration::from_millis(500));
    let mut next = Viewer::new(&r, PlaceWish::IfFree);
    next.until("not offered", |v| v.offered == Some(true));
    next.stays_silent();
    next.session.set_sound(true).expect("set");
    next.until_heard(10);
}

#[test]
fn a_device_that_only_watches_gets_no_sound() {
    let r = share(true);
    let mut v = Viewer::new(&r, PlaceWish::IfFree);
    v.session.set_sound(true).expect("set");
    v.until_heard(5);
    let mut watcher = Viewer::new(&r, PlaceWish::Watch);
    watcher.session.set_sound(true).expect("set");
    let end = Instant::now() + Duration::from_secs(4);
    while Instant::now() < end {
        v.poll();
        watcher.poll();
    }
    assert!(watcher.pictures > 0, "it sees the screen");
    assert_eq!((watcher.offered, watcher.pieces()), (None, 0));
    v.until_heard(10);
}
