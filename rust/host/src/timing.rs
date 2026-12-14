//! Timing notes for picture updates that take long (shutter on big
//! changes). Only slow moments are written, at most a few per second, so the
//! log stays small; nothing about the picture itself is logged.

use std::time::{Duration, Instant};

/// A step that takes longer than this is written to the log.
pub const SLOW: Duration = Duration::from_millis(40);

/// At most this many timing notes per second.
const PER_SECOND: u32 = 5;

pub fn is_slow(took: Duration) -> bool {
    took >= SLOW
}

/// Keeps timing notes to a few per second.
#[derive(Default)]
pub struct SlowLog {
    window: Option<Instant>,
    count: u32,
}

impl SlowLog {
    pub fn allow(&mut self) -> bool {
        let now = Instant::now();
        match self.window {
            Some(start) if now.duration_since(start) < Duration::from_secs(1) => {}
            _ => {
                self.window = Some(now);
                self.count = 0;
            }
        }
        self.count += 1;
        self.count <= PER_SECOND
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_few_notes_per_second() {
        let mut log = SlowLog::default();
        let allowed = (0..20).filter(|_| log.allow()).count();
        assert_eq!(allowed, PER_SECOND as usize);
    }

    #[test]
    fn quick_steps_are_not_slow() {
        assert!(!is_slow(Duration::from_millis(10)));
        assert!(is_slow(Duration::from_millis(40)));
    }
}
