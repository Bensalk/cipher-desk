//! What the logs say about this device and its connection (see
//! [`rdpv_media::device`]): once when a session starts, and again when the
//! connection changes. Hardware facts only, no names, no addresses.

use std::net::IpAddr;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;

/// How often the connection is looked at while a session is open.
const LOOK_EVERY: Duration = Duration::from_secs(30);

/// Looks at the connection until dropped.
#[derive(Debug)]
pub struct Watch {
    /// Nothing is ever sent: closing it ends the thread.
    _open: Sender<()>,
}

/// Lines about this device for the top of a log. `role`: "viewing" or
/// "sharing".
#[must_use]
pub fn about(role: &str) -> Vec<String> {
    let mut lines = vec![format!(
        "this device is {role}, Cipher Desk {}",
        env!("CARGO_PKG_VERSION")
    )];
    lines.extend(rdpv_media::device::about());
    if let Some(c) = rdpv_media::device::connection() {
        lines.push(format!("connection: {}", c.text()));
    }
    lines
}

/// Writes changes of this device's connection to the log until the result is
/// dropped. `other`: the computer at the other end, to say whether a private
/// network reaches it directly. Works on its own thread, as the answers can
/// take a moment.
#[must_use]
pub fn watch(other: Option<IpAddr>) -> Watch {
    let (open, closed) = channel::<()>();
    let spawned = std::thread::Builder::new()
        .name("cipher-desk-line".into())
        .spawn(move || {
            let (mut last, mut last_route) = (None, None);
            // The private network may start relayed and find the direct way a
            // little later.
            let mut wait = Duration::from_secs(5);
            let mut first = true;
            loop {
                let now = rdpv_media::device::connection();
                if let Some(c) = &now {
                    let changed = last
                        .as_ref()
                        .is_none_or(|l: &rdpv_media::device::Connection| c.differs_from(l));
                    if changed {
                        // (The first one is in the lines of `about` already.)
                        if !first {
                            tracing::info!("connection: {}", c.text());
                        }
                        last = now;
                    }
                }
                first = false;
                let route = other.and_then(route);
                if route.is_some() && route != last_route {
                    if let Some(r) = &route {
                        tracing::info!("private network: {r}");
                    }
                    last_route = route;
                }
                match closed.recv_timeout(wait) {
                    Err(RecvTimeoutError::Timeout) => wait = LOOK_EVERY,
                    _ => return,
                }
            }
        });
    if let Err(e) = spawned {
        tracing::debug!(error = %e, "connection watch did not start");
    }
    Watch { _open: open }
}

/// "direct" or "relayed", as Tailscale's own status says it, for an address in
/// its network; `None` elsewhere or when it can't be asked.
fn route(other: IpAddr) -> Option<String> {
    if !in_tailscale_range(other) {
        return None;
    }
    route_in(&tailscale_status()?, other).map(str::to_owned)
}

/// Tailscale's own address ranges.
const fn in_tailscale_range(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 100 && (o[1] & 0xC0) == 64
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0
        }
    }
}

/// What the status (JSON) says about the way to `other`.
fn route_in(status: &[u8], other: IpAddr) -> Option<&'static str> {
    let status: serde_json::Value = serde_json::from_slice(status).ok()?;
    let other = other.to_string();
    let peer = status.get("Peer")?.as_object()?.values().find(|p| {
        p.get("TailscaleIPs")
            .and_then(|ips| ips.as_array())
            .is_some_and(|ips| ips.iter().any(|ip| ip.as_str() == Some(&other)))
    })?;
    let filled = |name: &str| {
        peer.get(name)
            .and_then(|v| v.as_str())
            .is_some_and(|v| !v.is_empty())
    };
    if filled("CurAddr") {
        Some("direct to the other computer")
    } else if filled("Relay") {
        Some("relayed, not direct (slower)")
    } else {
        None
    }
}

/// Runs Tailscale's own program from its fixed place (never one found on the
/// search path).
#[cfg(windows)]
fn tailscale_status() -> Option<Vec<u8>> {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new(r"C:\Program Files\Tailscale\tailscale.exe")
        .args(["status", "--json"])
        .stdin(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

#[cfg(not(windows))]
const fn tailscale_status() -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn says_direct_or_relayed() {
        let status = br#"{"Self":{"TailscaleIPs":["100.64.0.9"],"CurAddr":"","Relay":"x"},
            "Peer":{"k1":{"TailscaleIPs":["100.64.0.1"],"CurAddr":"192.0.2.1:41641","Relay":"x"},
                    "k2":{"TailscaleIPs":["100.64.0.2","fd7a::2"],"CurAddr":"","Relay":"x"},
                    "k3":{"TailscaleIPs":["100.64.0.3"],"CurAddr":"","Relay":""}}}"#;
        let ask = |ip: &str| route_in(status, ip.parse().unwrap());
        assert_eq!(ask("100.64.0.1"), Some("direct to the other computer"));
        assert_eq!(ask("100.64.0.2"), Some("relayed, not direct (slower)"));
        assert_eq!(ask("100.64.0.3"), None);
        assert_eq!(ask("100.64.0.9"), None);
        assert_eq!(route_in(b"not json", "100.64.0.1".parse().unwrap()), None);
        // Outside that network nothing is asked.
        assert_eq!(route("192.0.2.1".parse().unwrap()), None);
    }

    #[test]
    fn the_top_of_the_log_has_role_and_version_but_no_names() {
        let lines = about("viewing");
        assert!(lines[0].starts_with("this device is viewing, Cipher Desk "));
        for name in ["HOSTNAME", "COMPUTERNAME", "USERNAME"] {
            let Ok(v) = std::env::var(name) else { continue };
            // (Short ones can be part of an ordinary word.)
            if v.len() > 4 {
                assert!(!lines.iter().any(|l| l.contains(&v)), "{lines:?}");
            }
        }
    }

    #[test]
    fn the_watch_ends_when_dropped() {
        let w = watch(None);
        drop(w);
    }
}
