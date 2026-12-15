//! The current time of the operating system.

use std::time::{SystemTime, UNIX_EPOCH};

/// Is the clock as the rest of gloss sees it.
pub trait Clock {
    /// Returns the current time in nanoseconds since the Unix epoch, as file times are kept.
    fn now_ns(&self) -> i128;
}

/// Is the clock of the operating system.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ns(&self) -> i128 {
        // A clock before the epoch or past the range of `i128` is not a real case.
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|since| i128::try_from(since.as_nanos()).ok())
            .unwrap_or(0)
    }
}
