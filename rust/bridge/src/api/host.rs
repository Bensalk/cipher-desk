//! "Share this screen" (Cipher Desk Host) for the UI. Works on Windows only;
//! elsewhere [`host_supported`] is false and starting reports an error.
//!
//! The sharing password lives in the OS vault, like connection passwords. It is
//! handed to the UI only when the user asks to see it on the Share page.

use rdpv_core::secret::SecretString;
use rdpv_core::vault;

use super::vault::VaultResult;
use crate::frb_generated::StreamSink;

/// Vault entry for the sharing password.
const VAULT_ID: &str = "share-screen-host";

/// What happened, for the Share page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostUpdateKind {
    /// Sharing is on and waiting for a viewer on `port`.
    Listening,
    /// Someone is watching and controlling this screen.
    ViewerConnected,
    /// The viewer left; still sharing.
    ViewerDisconnected,
    /// Too many wrong passwords: refusing connections for `minutes`.
    LockedOut,
    /// A viewer signed in and is waiting to be allowed (attended mode).
    /// Answer with [`ShareHost::approve`].
    ApprovalRequested,
    /// A file sent by the viewer finished arriving (`message` = its name).
    FileReceived,
    /// Sharing stopped or could not start (`message`).
    Failed,
}

/// One update for the Share page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostUpdate {
    pub kind: HostUpdateKind,
    pub port: u16,
    pub minutes: u64,
    pub message: Option<String>,
}

impl HostUpdate {
    fn of(kind: HostUpdateKind) -> Self {
        Self {
            kind,
            port: 0,
            minutes: 0,
            message: None,
        }
    }

    fn failed(message: &str) -> Self {
        Self {
            message: Some(message.into()),
            ..Self::of(HostUpdateKind::Failed)
        }
    }
}

/// True where this app can share its own screen.
#[flutter_rust_bridge::frb(sync)]
pub fn host_supported() -> bool {
    cfg!(windows)
}

/// The identity code of this computer's Host (created on first use), which the
/// viewer shows on first connection. `None` if it could not be created.
#[flutter_rust_bridge::frb(sync)]
pub fn host_fingerprint(data_dir: String) -> Option<String> {
    #[cfg(windows)]
    {
        let dir = std::path::Path::new(&data_dir);
        // The certificate alone is enough (the service keeps its private key
        // where only administrators can read it); make one only if missing.
        rdpv_host::cert_fingerprint(dir)
            .or_else(|_| rdpv_host::fingerprint(dir))
            .ok()
    }
    #[cfg(not(windows))]
    {
        let _ = data_dir;
        None
    }
}

/// Whether a sharing password is saved (`Ok` = yes, `NotFound` = no).
#[flutter_rust_bridge::frb(sync)]
pub fn host_has_password() -> VaultResult {
    super::vault::vault_check_password(VAULT_ID.into())
}

/// Saves a new random sharing password in the vault (replacing the old one).
#[flutter_rust_bridge::frb(sync)]
pub fn host_new_password() -> VaultResult {
    match new_password() {
        Some(p) => vault::save(VAULT_ID, &p).into(),
        None => VaultResult::Unavailable,
    }
}

/// Saves a sharing password the user typed (in-session Share screen). A short
/// one is rejected; the caller (UI) says so before.
#[flutter_rust_bridge::frb(sync)]
pub fn host_set_password(password: String) -> VaultResult {
    if !rdpv_core::policy::sharing_password_ok(&password) {
        return VaultResult::NotFound;
    }
    vault::save(VAULT_ID, &SecretString::new(password)).into()
}

/// The saved sharing password, to show on screen when the user asks.
#[flutter_rust_bridge::frb(sync)]
pub fn host_reveal_password() -> Option<String> {
    vault::load(VAULT_ID).ok().map(|p| p.expose().to_owned())
}

/// Writes a user-chosen password for the **service** to a machine-encrypted
/// "pending" file at `pending_path` (never in the clear, never on a command
/// line). The app then runs the service's `import-password` with that path,
/// with a one-time admin prompt, to store it. Returns false if it couldn't be
/// written (or on non-Windows).
#[flutter_rust_bridge::frb(sync)]
pub fn host_service_stash_password(pending_path: String, password: String) -> bool {
    #[cfg(windows)]
    {
        if !rdpv_core::policy::sharing_password_ok(&password) {
            return false;
        }
        rdpv_host::winsecret::write_pending(std::path::Path::new(&pending_path), &password).is_ok()
    }
    #[cfg(not(windows))]
    {
        let _ = (pending_path, password);
        false
    }
}

#[cfg(windows)]
fn new_password() -> Option<SecretString> {
    rdpv_host::generate_password().ok()
}

#[cfg(not(windows))]
fn new_password() -> Option<SecretString> {
    None
}

/// A sharing run. Create it, `start` it, `stop` it (or drop it).
#[flutter_rust_bridge::frb(opaque)]
pub struct ShareHost {
    #[cfg(windows)]
    handle: std::sync::Mutex<Option<rdpv_host::HostHandle>>,
}

impl ShareHost {
    #[flutter_rust_bridge::frb(sync)]
    pub fn create() -> ShareHost {
        ShareHost {
            #[cfg(windows)]
            handle: std::sync::Mutex::new(None),
        }
    }

    /// Starts sharing with the saved password. `data_dir` is the app's private
    /// data folder (the Host certificate is kept there). When `require_approval`
    /// is true, each viewer must be allowed from this computer ([`ShareHost::approve`]).
    pub fn start(
        &self,
        port: u16,
        username: String,
        data_dir: String,
        require_approval: bool,
        sink: StreamSink<HostUpdate>,
    ) {
        #[cfg(windows)]
        self.start_windows(port, username, data_dir, require_approval, sink);
        #[cfg(not(windows))]
        {
            let _ = (port, username, data_dir, require_approval);
            let _ = sink.add(HostUpdate::failed(
                "Sharing this screen works on Windows only.",
            ));
        }
    }

    /// Allows (`true`) or refuses (`false`) a viewer waiting after
    /// [`HostUpdateKind::ApprovalRequested`].
    #[flutter_rust_bridge::frb(sync)]
    pub fn approve(&self, allow: bool) {
        #[cfg(windows)]
        if let Ok(h) = self.handle.lock() {
            if let Some(handle) = h.as_ref() {
                handle.approve(allow);
            }
        }
        #[cfg(not(windows))]
        let _ = allow;
    }

    /// Offers files to the connected viewer, which downloads them. Does nothing
    /// if no viewer is connected.
    #[flutter_rust_bridge::frb(sync)]
    pub fn send_files(&self, paths: Vec<String>) {
        #[cfg(windows)]
        if let Ok(h) = self.handle.lock() {
            if let Some(handle) = h.as_ref() {
                handle.send_files(paths.into_iter().map(std::path::PathBuf::from).collect());
            }
        }
        #[cfg(not(windows))]
        let _ = paths;
    }

    /// Stops sharing and disconnects the viewer.
    #[flutter_rust_bridge::frb(sync)]
    pub fn stop(&self) {
        #[cfg(windows)]
        if let Ok(mut h) = self.handle.lock() {
            if let Some(handle) = h.take() {
                handle.stop();
            }
        }
    }

    #[cfg(windows)]
    fn start_windows(
        &self,
        port: u16,
        username: String,
        data_dir: String,
        require_approval: bool,
        sink: StreamSink<HostUpdate>,
    ) {
        init_host_log(&data_dir);
        let fail = |sink: &StreamSink<HostUpdate>, message: &str| {
            let _ = sink.add(HostUpdate::failed(message));
        };
        let password = match vault::load(VAULT_ID) {
            Ok(p) => p,
            Err(_) => return fail(&sink, "Create a sharing password first."),
        };
        let Ok(mut slot) = self.handle.lock() else {
            return fail(&sink, "Sharing could not start.");
        };
        if let Some(old) = slot.take() {
            old.stop();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let config = rdpv_host::HostConfig {
            port,
            username,
            password,
            data_dir: data_dir.into(),
            require_approval,
            // Two-step verification is set up for always-on sharing only.
            second_factor: None,
            // Manual sharing: the person chose to start it, on any network.
            tailnet_only: false,
        };
        match rdpv_host::start(
            config,
            rdpv_host::win::ScreenCapture::default(),
            rdpv_host::win::SendInputSink,
            tx,
        ) {
            Ok(handle) => *slot = Some(handle),
            Err(e) => {
                tracing::warn!(error = %e, "sharing did not start");
                // The always-on background service usually holds the port.
                let service_on = std::env::var_os("ProgramData").is_some_and(|d| {
                    std::path::Path::new(&d)
                        .join("Cipher Desk")
                        .join("host-service")
                        .join("version.txt")
                        .exists()
                });
                let message = if !format!("{e:#}").contains("port") {
                    "Sharing could not start."
                } else if service_on {
                    "This computer is already shared by Cipher Desk's background sharing \
                     (always on). Connect to it from the other device, or choose another \
                     port here."
                } else {
                    "The sharing port is already in use. Choose another port."
                };
                return fail(&sink, message);
            }
        }
        // Forward Host events to the page until sharing stops.
        let spawned = std::thread::Builder::new()
            .name("cipher-desk-host-events".into())
            .spawn(move || {
                let mut seen = Seen::default();
                for event in rx {
                    use rdpv_host::HostEvent as E;
                    let Some(event) = seen.by(event) else {
                        continue;
                    };
                    let update = match event {
                        E::Listening { port } => HostUpdate {
                            port,
                            ..HostUpdate::of(HostUpdateKind::Listening)
                        },
                        E::ViewerConnected { .. } => {
                            HostUpdate::of(HostUpdateKind::ViewerConnected)
                        }
                        E::ViewerDisconnected => HostUpdate::of(HostUpdateKind::ViewerDisconnected),
                        // Already shown as a disconnect; the app page needs no more.
                        E::SignInFailed { .. }
                        | E::WatcherConnected { .. }
                        | E::WatcherDisconnected => continue,
                        E::LockedOut { minutes, .. } => HostUpdate {
                            minutes,
                            ..HostUpdate::of(HostUpdateKind::LockedOut)
                        },
                        // The device asking, in `message`.
                        E::ApprovalRequested { address } => HostUpdate {
                            message: Some(address),
                            ..HostUpdate::of(HostUpdateKind::ApprovalRequested)
                        },
                        E::FileReceived { name } => HostUpdate {
                            message: Some(name),
                            ..HostUpdate::of(HostUpdateKind::FileReceived)
                        },
                        E::Failed { message } => HostUpdate::failed(&message),
                    };
                    if sink.add(update).is_err() {
                        return;
                    }
                }
            });
        if spawned.is_err() {
            tracing::warn!("event thread did not start");
        }
    }
}

/// Who sees the screen. The page shows only whether somebody does: also while
/// a device that only watches stays after the other one left.
#[cfg(windows)]
#[derive(Default)]
struct Seen {
    viewer: bool,
    watcher: bool,
}

#[cfg(windows)]
impl Seen {
    /// The event for the page: that somebody sees the screen now, or that
    /// nobody does any more.
    fn by(&mut self, event: rdpv_host::HostEvent) -> Option<rdpv_host::HostEvent> {
        use rdpv_host::HostEvent as E;
        match event {
            E::ViewerConnected { address } => {
                self.viewer = true;
                Some(E::ViewerConnected { address })
            }
            E::WatcherConnected { address } => {
                self.watcher = true;
                Some(E::ViewerConnected { address })
            }
            E::ViewerDisconnected => {
                self.viewer = false;
                (!self.watcher).then_some(E::ViewerDisconnected)
            }
            E::WatcherDisconnected => {
                self.watcher = false;
                (!self.viewer).then_some(E::ViewerDisconnected)
            }
            other => Some(other),
        }
    }
}

/// Writes the Share-screen host's log to `share-screen-log.txt` in the app data
/// folder (Windows), so connection and input diagnostics can be inspected. The
/// log never contains passwords, keystrokes or screen content; `sspi`/`picky`
/// are silenced by the logging policy. Safe to call more than once.
#[cfg(windows)]
fn init_host_log(data_dir: &str) {
    use std::sync::{Arc, Mutex, OnceLock};

    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return; // already initialised this run
    }
    let path = std::path::Path::new(data_dir).join("share-screen-log.txt");
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    else {
        return;
    };

    #[derive(Clone)]
    struct FileWriter(Arc<Mutex<std::fs::File>>);
    impl std::io::Write for FileWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .map(|mut f| std::io::Write::write(&mut *f, buf))
                .unwrap_or(Ok(0))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.0
                .lock()
                .map(|mut f| std::io::Write::flush(&mut *f))
                .unwrap_or(Ok(()))
        }
    }

    let writer = FileWriter(Arc::new(Mutex::new(file)));
    let _ = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_env_filter(rdpv_core::logging::env_filter("info"))
        .with_writer(move || rdpv_core::private::Scrubbed(writer.clone()))
        .try_init();
    tracing::info!("share screen started");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn the_page_says_connected_until_nobody_sees_the_screen() {
        use rdpv_host::HostEvent as E;
        let address = String::from("192.0.2.1");
        let came = || E::ViewerConnected {
            address: "192.0.2.1".into(),
        };
        let watches = E::WatcherConnected { address };
        let mut seen = Seen::default();
        assert_eq!(seen.by(came()), Some(came()));
        assert_eq!(seen.by(watches.clone()), Some(came()));
        assert_eq!(seen.by(E::ViewerDisconnected), None);
        assert_eq!(seen.by(E::WatcherDisconnected), Some(E::ViewerDisconnected));
        assert_eq!(seen.by(watches), Some(came()));
        assert_eq!(seen.by(came()), Some(came()));
        assert_eq!(seen.by(E::WatcherDisconnected), None);
        assert_eq!(seen.by(E::ViewerDisconnected), Some(E::ViewerDisconnected));
    }

    #[test]
    fn support_matches_the_platform() {
        assert_eq!(host_supported(), cfg!(windows));
    }

    #[test]
    fn vault_id_is_valid() {
        // Vault ids allow letters, digits, '-' and '_' only.
        assert!(VAULT_ID
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    }
}
