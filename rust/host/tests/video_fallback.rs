//! "Video" level when the host's encoder fails on the first picture, after the
//! viewer has already prepared for video: the viewer must still get the whole
//! screen (as the usual pictures), not an empty picture that only fills in
//! where something changes.
//!
//! In its own test program because it changes the host's encoder choice,
//! which is shared by everything in one program.

// A failing step in a test should stop the test with a clear message.
#![allow(clippy::expect_used, clippy::panic)]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use rdpv_core::input::{parse_endpoint, parse_username};
use rdpv_core::profiles::Quality;
use rdpv_core::secret::SecretString;
use rdpv_core::session::{connect, ConnectParams, SessionEvent};
use rdpv_host::{HostConfig, HostEvent, RecordingSink};

const USER: &str = "viewer";

/// A still picture with detail everywhere, so any part left empty shows.
struct StillPicture {
    width: u16,
    height: u16,
}

impl StillPicture {
    /// Blue, green, red of one pixel.
    fn pixel(x: usize, y: usize) -> [u8; 3] {
        let v = ((x * 29) ^ (y * 13)).to_le_bytes()[0];
        [v, v.wrapping_mul(5), v.wrapping_add(70)]
    }
}

impl rdpv_host::FrameSource for StillPicture {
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

#[test]
fn a_failing_encoder_still_leaves_the_whole_screen_on_the_viewer() {
    rdpv_media::set_preferred_encoder(Some(rdpv_media::TEST_FAILING_ENCODER.to_owned()));
    let (width, height) = (320u16, 192u16);
    let dir = tempfile::tempdir().expect("temp dir");
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .expect("free port");
    // A fresh value per run; never a real password.
    let password = format!("Fallback-{}", std::process::id());
    let (tx, events) = mpsc::channel();
    let _host = rdpv_host::start_on(
        HostConfig {
            port,
            username: USER.into(),
            password: SecretString::new(password.clone()),
            data_dir: dir.path().to_path_buf(),
            require_approval: false,
            second_factor: None,
            tailnet_only: false,
            ask_control: false,
            sound: None,
        },
        "127.0.0.1".parse().expect("ip"),
        StillPicture { width, height },
        RecordingSink::default(),
        tx,
    )
    .expect("host starts");
    assert_eq!(
        events.recv_timeout(Duration::from_secs(5)),
        Ok(HostEvent::Listening { port })
    );
    let fingerprint = rdpv_host::fingerprint(dir.path()).expect("fingerprint");
    let mut s = connect(ConnectParams {
        endpoint: parse_endpoint("127.0.0.1", &port.to_string()).expect("endpoint"),
        username: parse_username(USER).expect("username"),
        password: SecretString::new(password),
        desktop_width: 800,
        desktop_height: 600,
        pinned_fingerprint: Some(fingerprint),
        connect_timeout: Duration::from_secs(10),
        clipboard: rdpv_core::clipboard::ClipboardPolicy::off(),
        receive_dir: None,
        quality: Quality::Video,
        second_factor: None,
        place: rdpv_core::session::PlaceWish::IfFree,
        sound: None,
    })
    .unwrap_or_else(|f| panic!("connect failed: {f:?}"));
    assert_eq!(s.size(), (width, height));

    // Watch for 12 seconds: video starts (and fails) a few seconds after
    // connecting. At the end the picture must be exact, and have stayed exact
    // for the last 3 seconds: the usual pictures are lossless here, like Best.
    let expected: Vec<[u8; 3]> = (0..usize::from(height))
        .flat_map(|y| (0..usize::from(width)).map(move |x| StillPicture::pixel(x, y)))
        .map(|[b, g, r]| [r, g, b])
        .collect();
    let end = Instant::now() + Duration::from_secs(12);
    let mut wrong = usize::MAX;
    let mut exact_since: Option<Instant> = None;
    while Instant::now() < end {
        for e in s.poll().0 {
            if let SessionEvent::Ended(err) = e {
                panic!("session ended: {err:?}");
            }
        }
        let got = s.frame();
        wrong = expected
            .iter()
            .zip(got.chunks_exact(4))
            .filter(|(want, px)| want[..] != px[..3])
            .count();
        if wrong == 0 {
            exact_since.get_or_insert_with(Instant::now);
        } else {
            exact_since = None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        exact_since.is_some_and(|t| t.elapsed() >= Duration::from_secs(3)),
        "the picture was not steady and whole at the end ({wrong} pixels wrong or missing)"
    );
    assert_eq!(
        wrong,
        0,
        "{wrong} of {} pixels are wrong or missing after video gave up",
        expected.len()
    );
    assert!(
        !s.showing_video(),
        "the failing encoder must not show video"
    );
    // The viewer says why there is no video.
    let expected_status = if cfg!(windows) {
        rdpv_core::session::VideoStatus::HostDidNotStart
    } else {
        rdpv_core::session::VideoStatus::NotOnThisDevice
    };
    assert_eq!(s.video_status(), Some(expected_status));
    s.disconnect();
    rdpv_media::set_preferred_encoder(None);
}
