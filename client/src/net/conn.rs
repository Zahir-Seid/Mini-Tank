//! Connection state machine: ticket -> connect -> open, with capped
//! exponential backoff and a 60 second give-up window.
//!
//! The reducer is the only caller; time is passed in as data so the whole
//! machine stays pure and testable.

/// Backoff sequence: 0.5 s, 1, 2, 4, capped at 8.
pub const BACKOFF_BASE_SECS: f64 = 0.5;
pub const BACKOFF_MAX_SECS: f64 = 8.0;
/// Give up after this long without a connection.
pub const GIVE_UP_AFTER_SECS: f64 = 60.0;

#[derive(Debug, Clone, PartialEq, Default)]
pub enum ConnState {
    /// No session (logged out).
    #[default]
    Disconnected,
    /// Waiting for `POST /auth/ws-ticket`.
    FetchingTicket,
    /// A WebSocket is being opened.
    Connecting,
    Open,
    /// Connection lost: retry at `retry_at`.
    Backoff {
        attempt: u32,
        since: f64,
        retry_at: f64,
    },
    /// The retry window expired.
    GivingUp,
}

impl ConnState {
    pub fn is_open(&self) -> bool {
        matches!(self, ConnState::Open)
    }

    pub fn is_backoff(&self) -> bool {
        matches!(self, ConnState::Backoff { .. })
    }

    /// Deterministic jitter in [1, 1.25) derived from the retry time, so the
    /// state stays a pure function of its inputs.
    fn jitter(now: f64) -> f64 {
        1.0 + 0.25 * (now * 977.0).fract().abs()
    }

    /// Delay for the next attempt.
    pub fn backoff_delay(attempt: u32, now: f64) -> f64 {
        let base = BACKOFF_BASE_SECS * 2f64.powi(attempt.min(8) as i32);
        (base.min(BACKOFF_MAX_SECS) * Self::jitter(now)).min(BACKOFF_MAX_SECS)
    }

    /// The socket closed (or the transport errored). Returns true when a retry
    /// is scheduled; false when the retry window is already exhausted.
    pub fn on_lost(&mut self, now: f64) -> bool {
        let (attempt, since) = match self {
            ConnState::Backoff { attempt, since, .. } => (*attempt, *since),
            _ => (0, now),
        };
        if now - since >= GIVE_UP_AFTER_SECS {
            *self = ConnState::GivingUp;
            return false;
        }
        *self = ConnState::Backoff {
            attempt,
            since,
            retry_at: now + Self::backoff_delay(attempt, now),
        };
        true
    }

    /// Advance the machine. Returns true when a fresh ticket should be
    /// fetched. The retry window (`since`) survives every retry.
    pub fn tick(&mut self, now: f64) -> bool {
        match self {
            ConnState::Backoff {
                attempt,
                since,
                retry_at,
            } if now >= *retry_at => {
                if now - *since >= GIVE_UP_AFTER_SECS {
                    *self = ConnState::GivingUp;
                    return false;
                }
                *attempt += 1;
                *retry_at = now + Self::backoff_delay(*attempt, now);
                true
            }
            _ => false,
        }
    }

    /// Human-readable status for the overlay.
    pub fn label(&self) -> String {
        match self {
            ConnState::Disconnected => "disconnected".to_string(),
            ConnState::FetchingTicket => "fetching ticket".to_string(),
            ConnState::Connecting => "connecting".to_string(),
            ConnState::Open => "open".to_string(),
            ConnState::Backoff {
                attempt, retry_at, ..
            } => format!("backoff #{attempt} (retry at {retry_at:.1})"),
            ConnState::GivingUp => "giving up".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_and_caps() {
        let now = 0.0;
        let d0 = ConnState::backoff_delay(0, now);
        let d1 = ConnState::backoff_delay(1, now);
        let d5 = ConnState::backoff_delay(5, now);
        assert!((BACKOFF_BASE_SECS..BACKOFF_BASE_SECS * 1.25).contains(&d0));
        assert!(d1 > d0);
        assert!(d5 <= BACKOFF_MAX_SECS);
    }

    #[test]
    fn retries_then_gives_up_after_the_window() {
        let mut conn = ConnState::Open;
        assert!(conn.on_lost(0.0));
        assert!(conn.is_backoff());

        // Not ready yet.
        assert!(!conn.tick(0.1));
        // Ready: fetches a new ticket, stays in backoff so the window is kept.
        assert!(conn.tick(10.0));
        assert!(conn.is_backoff());

        // Losing it again keeps the original window start.
        assert!(conn.on_lost(10.0));
        // Past the 60 s window from the first loss.
        assert!(!conn.on_lost(61.0));
        assert_eq!(conn, ConnState::GivingUp);
    }

    #[test]
    fn jitter_is_deterministic() {
        assert_eq!(
            ConnState::backoff_delay(2, 3.5),
            ConnState::backoff_delay(2, 3.5)
        );
    }
}
