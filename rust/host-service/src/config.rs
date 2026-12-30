//! Where the service keeps its settings and sharing password.
//!
//! The service runs as the machine's system account, which cannot read a
//! password saved in your personal Windows vault. So it keeps its **own**
//! sharing password in a machine-wide folder under `ProgramData`. Secrets
//! live in its `secrets` folder, which only Windows itself and administrators
//! can open (see [`crate::secure`]), and are also encrypted with Windows
//! DPAPI. The certificate the viewer pins lives in the main folder.

use std::path::PathBuf;

use anyhow::Context as _;
use rdpv_core::secret::SecretString;

use crate::trusted::Allowed;

/// Default sharing port (same as the in-session Share screen).
pub const DEFAULT_PORT: u16 = 3395;
/// Default viewer sign-in name.
pub const DEFAULT_USERNAME: &str = "cipher";

/// `C:\ProgramData\Cipher Desk\host-service` (created if needed).
pub fn data_dir() -> anyhow::Result<PathBuf> {
    let base = std::env::var_os("ProgramData").context("ProgramData is not set")?;
    let dir = PathBuf::from(base).join("Cipher Desk").join("host-service");
    std::fs::create_dir_all(&dir).context("create the service folder")?;
    Ok(dir)
}

fn secret_file(name: &str) -> anyhow::Result<PathBuf> {
    Ok(crate::secure::secrets_dir(&data_dir()?)?.join(name))
}

fn password_file() -> anyhow::Result<PathBuf> {
    secret_file("password.bin")
}

fn config_file() -> anyhow::Result<PathBuf> {
    Ok(data_dir()?.join("config.txt"))
}

/// The service's settings (not secret; readable by everyone on this PC).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub username: String,
    pub port: u16,
    /// "Ask to connect" (no password; the person here allows it). Off unless
    /// turned on.
    pub ask: bool,
    /// The user of the device in control is asked before another one takes
    /// control. Off unless turned on.
    pub ask_control: bool,
    /// The viewer in control may play this computer's sound. Off unless turned
    /// on.
    pub sound: bool,
    /// Accept connections only over Tailscale (and from this PC itself).
    pub tailnet_only: bool,
    /// Two-step verification is on (the key itself is in `secrets`).
    pub twostep: bool,
    /// Grab the screen with the graphics chip (DXGI) instead of GDI. On unless
    /// turned off; falls back to GDI by itself when it can't be used.
    pub graphics: bool,
    /// Smoother capture: with graphics capture, ask Windows what changed and
    /// wait for changes instead of comparing the whole screen on a timer. On
    /// unless turned off.
    pub smooth: bool,
    /// The graphics chip encoder for the "Video" level, by name; `None`
    /// chooses automatically.
    pub video_encoder: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            username: DEFAULT_USERNAME.to_owned(),
            port: DEFAULT_PORT,
            ask: false,
            ask_control: false,
            sound: false,
            tailnet_only: true,
            twostep: false,
            graphics: true,
            smooth: true,
            video_encoder: None,
        }
    }
}

/// Reads settings from `config.txt`-style text (defaults for anything
/// missing or damaged).
pub fn parse_settings(text: &str) -> Settings {
    let mut s = Settings::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "username" if !value.is_empty() => s.username = value.to_owned(),
            "port" => {
                if let Ok(p) = value.parse::<u16>() {
                    if p != 0 {
                        s.port = p;
                    }
                }
            }
            "ask" => s.ask = value == "on",
            "askcontrol" => s.ask_control = value == "on",
            "sound" => s.sound = value == "on",
            "networks" => s.tailnet_only = value != "any",
            "twostep" => s.twostep = value == "on",
            "graphics" => s.graphics = value != "off",
            "smooth" => s.smooth = value != "off",
            "video" => {
                s.video_encoder = (!value.is_empty() && value != "auto").then(|| value.to_owned());
            }
            _ => {}
        }
    }
    s
}

fn on_off(b: bool) -> &'static str {
    if b {
        "on"
    } else {
        "off"
    }
}

/// The text written to `config.txt`.
pub fn settings_text(s: &Settings) -> String {
    format!(
        "username={}\nport={}\nask={}\naskcontrol={}\nsound={}\nnetworks={}\ntwostep={}\ngraphics={}\nsmooth={}\nvideo={}\n",
        s.username,
        s.port,
        on_off(s.ask),
        on_off(s.ask_control),
        on_off(s.sound),
        if s.tailnet_only { "tailscale" } else { "any" },
        on_off(s.twostep),
        on_off(s.graphics),
        on_off(s.smooth),
        // One line: a name can't hold a line break.
        s.video_encoder
            .as_deref()
            .map_or("auto".to_owned(), |n| n.replace(['\r', '\n'], " ")),
    )
}

/// The saved settings (defaults if the file is missing or damaged).
pub fn load_settings() -> Settings {
    config_file()
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| parse_settings(&t))
        .unwrap_or_default()
}

/// Saves the settings (not secret).
pub fn save_settings(s: &Settings) -> anyhow::Result<()> {
    std::fs::write(config_file()?, settings_text(s)).context("write the service settings")?;
    Ok(())
}

/// Reads the sharing password, if one is set.
pub fn load_password() -> anyhow::Result<Option<SecretString>> {
    let path = password_file()?;
    let Ok(bytes) = std::fs::read(&path) else {
        return Ok(None);
    };
    let plain = rdpv_host::winsecret::machine_unprotect(&bytes)?;
    let text = String::from_utf8(plain).context("the saved password is damaged")?;
    Ok(Some(SecretString::new(text)))
}

/// Notices that the sharing password was changed (by the app, with the
/// administrator prompt) after sharing started.
pub struct PasswordWatch(Option<Vec<u8>>);

impl PasswordWatch {
    /// Call before [`load_password`], so no change is missed.
    pub fn start() -> Self {
        Self(Self::saved())
    }

    /// The encrypted bytes: new ones each time it is saved.
    fn saved() -> Option<Vec<u8>> {
        std::fs::read(password_file().ok()?).ok()
    }

    pub fn changed(&self) -> bool {
        Self::differs(self.0.as_deref(), Self::saved().as_deref())
    }

    /// (A file that can't be read, or is just being written, says nothing.)
    fn differs(before: Option<&[u8]>, now: Option<&[u8]>) -> bool {
        now.is_some_and(|now| !now.is_empty() && before != Some(now))
    }
}

/// Saves (or replaces) the sharing password, machine-encrypted.
pub fn save_password(password: &SecretString) -> anyhow::Result<()> {
    let bytes = rdpv_host::winsecret::machine_protect(password.expose().as_bytes())?;
    // (In one go: the running service reads it meanwhile.)
    rdpv_core::fsutil::write_atomically(&password_file()?, &bytes).context("write the password")?;
    Ok(())
}

/// Makes sure a password exists; returns it, generating a strong one if needed.
pub fn ensure_password() -> anyhow::Result<SecretString> {
    if let Some(p) = load_password()? {
        return Ok(p);
    }
    let p = rdpv_host::generate_password()?;
    save_password(&p)?;
    Ok(p)
}

// ------------------------------------------------- two-step verification

fn twostep_file() -> anyhow::Result<PathBuf> {
    secret_file("twostep.bin")
}

fn twostep_pending_file() -> anyhow::Result<PathBuf> {
    secret_file("twostep-pending.bin")
}

/// Devices remembered after a correct code (hashes and expiry dates only).
pub fn twostep_devices_file() -> anyhow::Result<PathBuf> {
    secret_file("twostep-devices.txt")
}

/// Devices (Tailscale addresses) allowed through "ask to connect" without
/// asking (see [`crate::trusted`]).
fn allowed_devices_file() -> anyhow::Result<PathBuf> {
    secret_file("allowed-devices.txt")
}

/// The "always allow" devices. An error means the file can't be read now, not
/// that there are none.
pub fn allowed_devices() -> anyhow::Result<Vec<Allowed>> {
    match std::fs::read_to_string(allowed_devices_file()?) {
        Ok(text) => Ok(crate::trusted::parse_allowed(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e).context("read the allowed devices"),
    }
}

fn save_allowed_devices(list: &[Allowed]) -> anyhow::Result<()> {
    let text = crate::trusted::allowed_text(list);
    rdpv_core::fsutil::write_atomically(&allowed_devices_file()?, text.as_bytes())
        .context("save the allowed devices")
}

/// Whether `address` was set to "always allow" for ask-to-connect.
pub fn is_allowed_device(address: &str) -> bool {
    allowed_devices().is_ok_and(|l| l.iter().any(|d| d.address == address))
}

/// Remembers `address` as "always allow" for ask-to-connect.
pub fn allow_device(address: &str, name: Option<String>) -> anyhow::Result<()> {
    let mut list = allowed_devices()?;
    if list.iter().any(|d| d.address == address) {
        return Ok(());
    }
    list.push(Allowed {
        address: address.to_owned(),
        added: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs()),
        name,
    });
    save_allowed_devices(&list)
}

/// Forgets one "always allow" device.
pub fn forget_allowed_device(address: &str) -> anyhow::Result<()> {
    let mut list = allowed_devices()?;
    list.retain(|d| d.address != address);
    save_allowed_devices(&list)
}

/// Forgets every "always allow" device.
pub fn forget_allowed_devices() -> anyhow::Result<()> {
    remove_if_there(&allowed_devices_file()?).context("forget the allowed devices")
}

/// Forgets every device remembered after a two-step code.
pub fn forget_twostep_devices() -> anyhow::Result<()> {
    remove_if_there(&twostep_devices_file()?).context("forget the remembered devices")
}

fn remove_if_there(path: &std::path::Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Records in the (readable) settings whether two-step is on, so the app can
/// show it without opening the secrets.
fn set_twostep_flag(on: bool) -> anyhow::Result<()> {
    let mut s = load_settings();
    s.twostep = on;
    save_settings(&s)
}

fn load_secret(path: &std::path::Path) -> Option<rdpv_host::totp::Totp> {
    let bytes = std::fs::read(path).ok()?;
    let plain = rdpv_host::winsecret::machine_unprotect(&bytes).ok()?;
    Some(rdpv_host::totp::Totp::new(plain))
}

fn save_secret(path: &std::path::Path, totp: &rdpv_host::totp::Totp) -> anyhow::Result<()> {
    let bytes = rdpv_host::winsecret::machine_protect(totp.secret())?;
    std::fs::write(path, bytes).context("write the two-step secret")
}

/// The active two-step secret, if two-step verification is on.
pub fn load_twostep() -> Option<rdpv_host::totp::Totp> {
    twostep_file().ok().and_then(|p| load_secret(&p))
}

/// A secret being set up (shown to the user, not yet confirmed with a code).
pub fn load_twostep_pending() -> Option<rdpv_host::totp::Totp> {
    twostep_pending_file().ok().and_then(|p| load_secret(&p))
}

pub fn save_twostep_pending(totp: &rdpv_host::totp::Totp) -> anyhow::Result<()> {
    save_secret(&twostep_pending_file()?, totp)
}

/// Makes the pending secret the active one; forgets remembered devices.
pub fn activate_twostep(totp: &rdpv_host::totp::Totp) -> anyhow::Result<()> {
    save_secret(&twostep_file()?, totp)?;
    let _ = std::fs::remove_file(twostep_pending_file()?);
    let _ = std::fs::remove_file(twostep_devices_file()?);
    set_twostep_flag(true)
}

/// Turns two-step verification off and forgets remembered devices.
pub fn remove_twostep() -> anyhow::Result<()> {
    for f in [
        twostep_file()?,
        twostep_pending_file()?,
        twostep_devices_file()?,
    ] {
        let _ = std::fs::remove_file(f);
    }
    set_twostep_flag(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_files_get_the_safe_defaults() {
        let s = parse_settings("username=bob\nport=4000\n");
        assert_eq!(s.username, "bob");
        assert_eq!(s.port, 4000);
        assert!(!s.ask, "ask to connect is off unless turned on");
        assert!(!s.sound, "no sound unless turned on");
        assert!(s.tailnet_only, "Tailscale only unless turned off");
        assert!(
            s.graphics,
            "graphics screen grabbing is on unless turned off"
        );
        assert!(s.smooth, "smoother capture is on unless turned off");
        assert_eq!(
            s.video_encoder, None,
            "video encoder is automatic unless chosen"
        );
    }

    #[test]
    fn a_changed_password_is_noticed() {
        let differs = PasswordWatch::differs;
        assert!(!differs(Some(b"old"), Some(b"old")));
        assert!(differs(Some(b"old"), Some(b"new")));
        assert!(differs(None, Some(b"new")));
        assert!(!differs(Some(b"old"), None), "can't be read just now");
        assert!(!differs(Some(b"old"), Some(b"")), "being written");
    }

    #[test]
    fn settings_round_trip() {
        let s = Settings {
            username: "x".into(),
            port: 5000,
            ask: true,
            ask_control: true,
            sound: true,
            tailnet_only: false,
            twostep: true,
            graphics: false,
            smooth: false,
            video_encoder: Some("Example® H.264 Encoder MFT".into()),
        };
        assert_eq!(parse_settings(&settings_text(&s)), s);
        let auto = Settings {
            video_encoder: None,
            ..s
        };
        assert_eq!(parse_settings(&settings_text(&auto)), auto);
    }
}
