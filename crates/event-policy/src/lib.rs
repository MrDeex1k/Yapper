//! Shared rules of the Rust clients for the live event connection and unread channels.

#![forbid(unsafe_code)]

mod unread;

pub use unread::{REPORT_DELAY, Unread, VERIFY_DELAY};

use std::time::{Duration, Instant};

/// How long a new connection may take to deliver its first event.
pub const OPENING_LIMIT: Duration = Duration::from_secs(15);

/// How often a client reloads data as a control while the live connection works.
pub const CONTROL_INTERVAL: Duration = Duration::from_secs(60);

/// How often a client reloads data while the live connection is down.
pub const FALLBACK_INTERVAL: Duration = Duration::from_secs(5);

/// Connections that end sooner keep the growing delay, so a flapping server is not hammered.
const STABLE_CONNECTION: Duration = Duration::from_secs(10);

const FIRST_DELAY: Duration = Duration::from_secs(1);
const LONGEST_DELAY: Duration = Duration::from_secs(30);

/// Returns how long a connection may stay silent when the server sends a heartbeat this often.
///
/// Older servers announce no heartbeat, so their silence proves nothing.
#[must_use]
pub fn silence_limit(heartbeat: Option<Duration>) -> Option<Duration> {
    let limit = heartbeat?.saturating_mul(5) / 2;
    (!limit.is_zero()).then_some(limit)
}

/// Why a connection ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// The connection failed, went silent, or closed without a known reason.
    Lost,
    /// The server announced its restart, so every client returns at once.
    ServerRestart,
}

/// The growing delay between connection attempts.
#[derive(Debug, Clone, Default)]
pub struct Backoff {
    attempt: u32,
    ready_at: Option<Instant>,
}

impl Backoff {
    /// Records that the server confirmed the connection.
    pub fn connected(&mut self, now: Instant) {
        self.ready_at.get_or_insert(now);
    }

    /// Returns the wait before the next attempt, between half and all of a doubling limit.
    ///
    /// `jitter` is a random number that spreads the clients within that range.
    #[must_use]
    pub fn delay(&mut self, now: Instant, ending: Ending, jitter: u32) -> Duration {
        let stable = self
            .ready_at
            .take()
            .is_some_and(|ready| now.saturating_duration_since(ready) >= STABLE_CONNECTION);
        if stable {
            self.attempt = 0;
        }
        if ending == Ending::ServerRestart {
            self.attempt = self.attempt.max(1);
        }
        let ceiling = FIRST_DELAY
            .saturating_mul(2_u32.saturating_pow(self.attempt))
            .min(LONGEST_DELAY);
        self.attempt = self.attempt.saturating_add(1);
        ceiling / 2 + (ceiling / 2).mul_f64(f64::from(jitter) / f64::from(u32::MAX))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn secs(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn delays_double_up_to_the_limit_and_stay_within_their_range() {
        let now = Instant::now();
        let (mut shortest, mut longest) = (Backoff::default(), Backoff::default());
        for ceiling in [1, 2, 4, 8, 16, 30, 30] {
            assert_eq!(shortest.delay(now, Ending::Lost, 0), secs(ceiling) / 2);
            assert_eq!(longest.delay(now, Ending::Lost, u32::MAX), secs(ceiling));
        }
        for _ in 0..100 {
            assert_eq!(longest.delay(now, Ending::Lost, u32::MAX), secs(30));
        }
    }

    #[test]
    fn only_a_stable_connection_shortens_the_delay_again() {
        let start = Instant::now();
        let mut backoff = Backoff::default();
        for _ in 0..3 {
            let _ = backoff.delay(start, Ending::Lost, 0);
        }
        backoff.connected(start);
        assert_eq!(
            backoff.delay(start + secs(9), Ending::Lost, u32::MAX),
            secs(8)
        );
        backoff.connected(start);
        assert_eq!(
            backoff.delay(start + secs(10), Ending::Lost, u32::MAX),
            secs(1)
        );
    }

    #[test]
    fn a_server_restart_spreads_the_returning_clients() {
        let start = Instant::now();
        let mut backoff = Backoff::default();
        backoff.connected(start);
        let delay = backoff.delay(start + secs(60), Ending::ServerRestart, u32::MAX);
        assert_eq!(delay, secs(2));
    }

    #[test]
    fn silence_is_limited_only_when_the_server_announces_heartbeats() {
        assert_eq!(silence_limit(Some(secs(20))), Some(secs(50)));
        assert_eq!(silence_limit(Some(Duration::ZERO)), None);
        assert_eq!(silence_limit(None), None);
    }
}
