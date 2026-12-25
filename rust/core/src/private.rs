//! Keeps private things out of the log files, whoever writes the line: people
//! attach logs to public problem reports.
//!
//! Every line passes [`scrub`] on its way into a log (the "Report Problem"
//! log, the Share screen log and the service's logs):
//! - network addresses become "device 1", "device 2" (the same number for the
//!   same address, so a log still shows who is who),
//! - names of devices in a private network become "device name",
//! - the user's name in folder paths becomes "(user)".
//!
//! Names of copied files are not logged in the first place (counts and sizes
//! only); `scripts/check-policy.sh` looks after that.

use std::borrow::Cow;
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;

/// Addresses met so far; the place in the list is the device's number.
static DEVICES: Mutex<Vec<IpAddr>> = Mutex::new(Vec::new());
/// Names of other computers the user typed in (lower case).
static NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Most entries kept in either list. More devices than this share a number.
const MOST: usize = 500;

/// Endings of names that private networks and home routers give devices.
const NAME_ENDINGS: &[&str] = &[".ts.net", ".local", ".lan", ".home", ".internal"];

/// From now on `host` (a computer's name or address, as typed in) is hidden.
pub fn hide_host(host: &str) {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    // Very short names would hide ordinary words.
    if host.len() < 3 || address(&host).is_some() {
        return;
    }
    if let Ok(mut names) = NAMES.lock() {
        if !names.contains(&host) && names.len() < MOST {
            names.push(host);
        }
    }
}

/// `text` without private things (see the module's description).
#[must_use]
pub fn scrub(text: &str) -> String {
    let text = without_user_folders(text);
    let mut out = String::with_capacity(text.len());
    let mut rest: &str = &text;
    while !rest.is_empty() {
        let end = rest.find(|c| !in_word(c)).unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        out.push_str(&without_device(word));
        // What separates words goes over as it is.
        let next = after.find(in_word).unwrap_or(after.len());
        out.push_str(&after[..next]);
        rest = &after[next..];
    }
    // The clipboard library names files it leaves out; its message comes
    // before the names.
    if out.contains("ironrdp_cliprdr") {
        if let Some(at) = out.find(" name=").or_else(|| out.find(" path=")) {
            let line_end = if out.ends_with('\n') { "\n" } else { "" };
            out.truncate(at);
            out.push_str(line_end);
        }
    }
    out
}

/// Characters that addresses and device names are made of.
fn in_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-' | '_' | '%')
}

fn address(word: &str) -> Option<IpAddr> {
    // (An IPv6 address may end in "%" and the network card's number.)
    let bare = word.split('%').next().unwrap_or(word);
    bare.parse::<IpAddr>()
        .ok()
        .or_else(|| word.parse::<SocketAddr>().ok().map(|a| a.ip()))
}

fn without_device(word: &str) -> Cow<'_, str> {
    // Punctuation at the end of a sentence or before a value.
    let bare = word.trim_end_matches(['.', ':']);
    if bare.len() < 2 {
        return Cow::Borrowed(word);
    }
    let tail = &word[bare.len()..];
    if let Some(ip) = address(bare) {
        // No single device: "any address", and this one itself.
        if ip.is_unspecified() {
            return Cow::Borrowed(word);
        }
        if ip.is_loopback() {
            return Cow::Owned(format!("this device{tail}"));
        }
        let number = DEVICES.lock().map_or(MOST, |mut known| {
            known.iter().position(|k| *k == ip).unwrap_or_else(|| {
                if known.len() < MOST {
                    known.push(ip);
                }
                known.len() - 1
            })
        });
        return Cow::Owned(format!("device {}{tail}", number + 1));
    }
    // "name:port"
    let (name, port) = match bare.rsplit_once(':') {
        Some((n, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (n, p),
        _ => (bare, ""),
    };
    let lower = name.to_ascii_lowercase();
    let private = NAME_ENDINGS
        .iter()
        .any(|e| lower.strip_suffix(e).is_some_and(|n| !n.is_empty()))
        || NAMES.lock().is_ok_and(|n| n.contains(&lower));
    if private {
        let colon = if port.is_empty() { "" } else { ":" };
        return Cow::Owned(format!("device name{colon}{port}{tail}"));
    }
    Cow::Borrowed(word)
}

/// "C:\Users\someone\AppData" becomes "C:\Users\(user)\AppData"; also with
/// doubled backslashes (as quoted text shows them) and Linux' "/home/".
fn without_user_folders(text: &str) -> Cow<'_, str> {
    const FOLDERS: &[&str] = &["\\users\\", "/users/", "/home/"];
    // Same length as `text`, with a marker where a backslash was doubled.
    let lower = text.to_ascii_lowercase().replace("\\\\", "\\\u{1}");
    let mut out = String::new();
    let mut copied = 0;
    let mut from = 0;
    while let Some((at, len)) = FOLDERS
        .iter()
        .flat_map(|f| {
            let doubled = f.replace('\\', "\\\u{1}");
            [(*f).to_owned(), doubled]
        })
        .filter_map(|f| lower[from..].find(&f).map(|i| (from + i, f.len())))
        .min()
    {
        let start = at + len;
        let end = lower[start..]
            .find(['\\', '/', '"', '\'', '\n', '\r'])
            .map_or(lower.len(), |i| start + i);
        out.push_str(&text[copied..start]);
        if end > start && !matches!(&lower[start..end], "public" | "default") {
            out.push_str("(user)");
        } else {
            out.push_str(&text[start..end]);
        }
        copied = end;
        from = end;
    }
    if copied == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[copied..]);
    Cow::Owned(out)
}

/// Writes through [`scrub`]. For log files: each write must be whole lines,
/// as `tracing-subscriber` does it.
pub struct Scrubbed<W>(pub W);

impl<W: std::io::Write> std::io::Write for Scrubbed<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .write_all(scrub(&String::from_utf8_lossy(buf)).as_bytes())?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn addresses_become_numbers_that_stay_the_same() {
        let a = scrub("viewer connected door=Password address=192.0.2.10");
        assert!(a.starts_with("viewer connected door=Password address=device "));
        assert!(!a.contains("192.0.2"), "{a}");
        // The same device again, in other shapes.
        let number = a.rsplit('=').next().unwrap().to_owned();
        assert_eq!(scrub("peer=192.0.2.10:51234"), format!("peer={number}"));
        assert_eq!(scrub("from 192.0.2.10."), format!("from {number}."));
        assert_eq!(scrub("(192.0.2.10)"), format!("({number})"));
        // Another one.
        let b = scrub("address=192.0.2.11");
        assert_ne!(b, format!("address={number}"));
        let six = scrub("peer=[2001:db8::7]:3395 and 2001:db8::7");
        assert!(!six.contains("db8"), "{six}");
        assert_eq!(scrub("127.0.0.1:3395"), "this device");
        assert_eq!(scrub("on 0.0.0.0"), "on 0.0.0.0");
    }

    #[test]
    fn names_of_devices_go() {
        assert_eq!(scrub("to desk.tail1234.ts.net:3395"), "to device name:3395");
        assert_eq!(scrub("name=Laptop.local"), "name=device name");
        hide_host("Reception-PC");
        assert_eq!(
            scrub("could not find reception-pc."),
            "could not find device name."
        );
        // Not a name worth hiding: it would blank ordinary words.
        hide_host("pc");
        assert_eq!(scrub("whole pc 40%"), "whole pc 40%");
    }

    #[test]
    fn the_user_name_leaves_paths() {
        for (from, to) in [
            (
                r#"dir=Some("C:\\Users\\Some One\\AppData\\Roaming")"#,
                r#"dir=Some("C:\\Users\\(user)\\AppData\\Roaming")"#,
            ),
            (
                r"to C:\Users\someone\x and D:\users\b",
                r"to C:\Users\(user)\x and D:\users\(user)",
            ),
            ("/home/someone/.local/share", "/home/(user)/.local/share"),
            (r"C:\Users\Public\x", r"C:\Users\Public\x"),
            ("no folder here", "no folder here"),
            (r"C:\Users\Zoë ü\x", r"C:\Users\(user)\x"),
        ] {
            assert_eq!(scrub(from), to);
        }
    }

    #[test]
    fn everything_else_stays() {
        for line in [
            "2026-12-25T08:28:51.545297Z  INFO rdpv_host::video: video: up to 60 pictures a second",
            "video encoder ready encoder=Intel® Quick Sync Video H.264 Encoder MFT width=1920 height=1088",
            "error=next screen picture: The keyed mutex was abandoned. (0x887A0026)",
            "system: Windows 11 25H2 (build 26200.7462)",
            "timing host: encode 46 ms, network write 274 ms, 1277 KB for a 1920x1080 area",
            "Cipher Desk v1.2.52 — session log",
            "rdpv_core::session f::1x ::",
            "",
        ] {
            assert_eq!(scrub(line), line);
        }
    }

    #[test]
    fn names_of_files_the_clipboard_library_skips_go() {
        assert_eq!(
            scrub("WARN ironrdp_cliprdr: Skipping file with absolute path name=salary.xlsx path=Some(\"x\")\n"),
            "WARN ironrdp_cliprdr: Skipping file with absolute path\n"
        );
    }

    #[test]
    fn a_log_file_gets_clean_lines() {
        use std::io::Write as _;
        let mut file = Vec::new();
        let line = b"INFO viewer address=192.0.2.99 dir=C:\\Users\\me\\x\n";
        assert_eq!(Scrubbed(&mut file).write(line).unwrap(), line.len());
        let text = String::from_utf8(file).unwrap();
        assert!(!text.contains("192.0.2.99") && !text.contains("\\me\\"));
        assert!(text.ends_with('\n'));
    }
}
