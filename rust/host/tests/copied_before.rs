//! Files copied on the shared computer before a viewer connects were copied
//! for something else: they aren't sent by themselves. (Windows only, and in a
//! file of its own: the clipboard's stand-in is one for the whole program.)

#![cfg(windows)]
#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use rdpv_core::input::{parse_endpoint, parse_username};
use rdpv_core::profiles::Quality;
use rdpv_core::secret::SecretString;
use rdpv_core::session::{connect, ConnectParams, PlaceWish, SessionEvent};
use rdpv_host::{HostConfig, RecordingSink, SyntheticSource};

static COPIED: Mutex<Option<Vec<PathBuf>>> = Mutex::new(None);

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .expect("free port")
}

/// Changes what is on the clipboard (only its number counts here).
fn somebody_copies(file: PathBuf) {
    use std::io::Write as _;
    let mut clip = std::process::Command::new("clip.exe")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("clip.exe");
    clip.stdin
        .take()
        .expect("stdin")
        .write_all(b"copied")
        .expect("write");
    assert!(clip.wait().expect("clip.exe").success());
    *COPIED.lock().expect("lock") = Some(vec![file]);
}

#[test]
fn only_what_is_copied_from_the_first_connection_on_is_sent() {
    rdpv_host::clipboard::set_copied_files_source(Box::new(|| COPIED.lock().ok()?.clone()));
    let dir = tempfile::tempdir().expect("dir");
    let file = |name: &str| {
        let f = dir.path().join(name);
        std::fs::write(&f, name).expect("file");
        f
    };
    somebody_copies(file("before.txt"));

    let port = free_port();
    let password = format!("Copied-{}-{port}", std::process::id());
    let (tx, _events) = mpsc::channel();
    let _host = rdpv_host::start_on(
        HostConfig {
            port,
            username: "viewer".into(),
            password: SecretString::new(password.clone()),
            data_dir: dir.path().join("host"),
            require_approval: false,
            second_factor: None,
            tailnet_only: false,
            ask_control: false,
            sound: None,
        },
        "127.0.0.1".parse().expect("ip"),
        SyntheticSource::new(640, 480),
        RecordingSink(Arc::new(Mutex::new(Vec::new()))),
        tx,
    )
    .expect("host starts");
    let fingerprint = rdpv_host::fingerprint(&dir.path().join("host")).expect("fingerprint");
    // What arrives within `long` seconds of a connection.
    let arrives = |long: u64| {
        let mut s = connect(ConnectParams {
            endpoint: parse_endpoint("127.0.0.1", &port.to_string()).expect("endpoint"),
            username: parse_username("viewer").expect("username"),
            password: SecretString::new(password.clone()),
            desktop_width: 800,
            desktop_height: 600,
            pinned_fingerprint: Some(fingerprint.clone()),
            connect_timeout: Duration::from_secs(10),
            clipboard: rdpv_core::clipboard::ClipboardPolicy {
                local_to_host: true,
                host_to_local: true,
                max_bytes: 1024 * 1024,
            },
            receive_dir: Some(dir.path().join("Received")),
            quality: Quality::Balanced,
            second_factor: None,
            place: PlaceWish::IfFree,
            sound: None,
        })
        .unwrap_or_else(|f| panic!("connect failed: {f:?}"));
        // (As the app does: it then knows what it already has.)
        s.host_is_cipher_desk();
        let end = Instant::now() + Duration::from_secs(long);
        while Instant::now() < end {
            for e in s.poll().0 {
                match e {
                    SessionEvent::FileReceived { name, .. } => return Some(name),
                    SessionEvent::Ended(why) => panic!("ended: {why:?}"),
                    _ => {}
                }
            }
        }
        None
    };
    assert_eq!(arrives(6), None, "copied before the viewer connected");
    // The line is gone for a moment; somebody copies meanwhile.
    std::thread::sleep(Duration::from_secs(3));
    somebody_copies(file("meanwhile.txt"));
    assert_eq!(arrives(30).as_deref(), Some("meanwhile.txt"));
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(arrives(6), None, "already sent");
}
