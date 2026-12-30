//! The log of "Share this screen" as a file, for the Report Problem steps.
//!
//! The app has one place where its log goes ([`crate::api::log`]), set up at
//! its start; sharing starts later and only names the file here. (A second
//! log of its own would be refused, and the file would stay empty.)

use std::fs::{File, OpenOptions};
use std::io::{Result, Write};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

/// Started anew above this size.
const LARGEST: u64 = 5 * 1024 * 1024;

static FILE: OnceLock<Mutex<File>> = OnceLock::new();

/// Writes the log to this file from now on. Only the first call counts.
#[cfg_attr(not(windows), allow(dead_code))] // only Windows shares its screen
pub(crate) fn start(path: &Path) {
    if FILE.get().is_some() {
        return;
    }
    let old = std::fs::metadata(path).is_ok_and(|m| m.len() > LARGEST);
    if old {
        let _ = std::fs::remove_file(path);
    }
    if let Ok(file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = FILE.set(Mutex::new(file));
    }
}

/// Writes to the file once there is one.
pub(crate) struct ShareLog;

impl Write for ShareLog {
    fn write(&mut self, buf: &[u8]) -> Result<usize> {
        match FILE.get().and_then(|f| f.lock().ok()) {
            Some(mut file) => file.write(buf),
            None => Ok(buf.len()),
        }
    }

    fn flush(&mut self) -> Result<()> {
        match FILE.get().and_then(|f| f.lock().ok()) {
            Some(mut file) => file.flush(),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_gets_the_log_although_sharing_starts_later() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("cipher-desk-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("share-screen-log.txt");
        crate::api::log::init_logging();
        tracing::info!("before sharing");
        start(&path);
        tracing::info!("share screen started");
        let text = std::fs::read_to_string(&path)?;
        let _ = std::fs::remove_dir_all(&dir);
        assert!(text.contains("share screen started"), "{text:?}");
        assert!(!text.contains("before sharing"));
        Ok(())
    }
}
