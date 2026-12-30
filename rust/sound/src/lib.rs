//! Sound of a shared computer on the viewer (Share screen).
//!
//! The shared computer records what it plays ([`record`]), packs it with Opus
//! and sends it in pieces of 20 ms; the viewer unpacks and plays them
//! ([`play`]). One direction only: no microphone is ever opened.
//!
//! Everything here works with 48000 samples a second, two channels, 16 bit.

pub mod codec;
pub mod play;
pub mod record;
mod waiting;

#[cfg(target_os = "android")]
#[allow(unsafe_code)] // see the SAFETY comments; reviewed exception (Cargo.toml)
mod android;
#[cfg(windows)]
#[allow(unsafe_code)] // see the SAFETY comments; reviewed exception (Cargo.toml)
mod win;

/// Samples a second, for each channel.
pub const RATE: u32 = 48_000;
/// Left and right.
pub const CHANNELS: usize = 2;
/// One piece of sound, in milliseconds.
pub const PIECE_MS: u32 = 20;
/// Values in one piece (both channels).
pub const PIECE: usize = (RATE / 1000 * PIECE_MS) as usize * CHANNELS;

/// Something with the sound didn't work. The session goes on without it.
#[derive(Debug, thiserror::Error)]
pub enum SoundError {
    #[error("this device has no sound output")]
    NoDevice,
    #[error("{0}")]
    System(String),
    #[error("a piece of sound could not be read")]
    Damaged,
}

/// Whether this device can play a shared computer's sound.
#[must_use]
pub const fn can_play() -> bool {
    cfg!(any(windows, target_os = "android"))
}

/// Whether this computer can record what it plays.
#[must_use]
pub const fn can_record() -> bool {
    cfg!(windows)
}
