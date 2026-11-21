//! When to renew a lease, and when to give a task up.
//!
//! A runner that renewed for as long as its harness lived would let a stuck
//! model hold its task forever. The keeper renews only when the session showed
//! activity within the idle timeout, and never past the longest time a session
//! may spend on one task.
//!
//! Times are local [`Instant`]s. The server's `expires_at` and `renew_before`
//! are converted through the duration they span, never by comparing the two
//! clocks, so a skewed local clock changes nothing.

use std::time::Duration;

use chrono::{DateTime, Utc};
use magentos_contracts::ClaimTaskResponse;
use tokio::time::Instant;

use crate::config::LeaseConfig;

/// How close to expiry a renewal that keeps failing is given up.
pub const EXPIRY_MARGIN: Duration = Duration::from_secs(10);

/// One lease as the session holds it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Lease {
    /// The fencing epoch every call on the task needs.
    pub epoch: i64,
    /// When the lease ends unless renewed.
    pub expires_at: Instant,
    /// When to renew it.
    pub renew_at: Instant,
    /// How many renewals were made; it keys the next one.
    pub renewals: u32,
}

impl Lease {
    /// The lease granted by a claim or renewal whose request left at `sent`.
    ///
    /// The duration granted is three times `expires_at - renew_before`; it
    /// counts from `sent`, a little before the server granted it, so the local
    /// expiry is never later than the server's.
    pub fn granted(response: &ClaimTaskResponse, sent: Instant, sent_at: DateTime<Utc>) -> Self {
        let granted = match response.renew_before {
            Some(renew_before) => (response.expires_at - renew_before) * 3,
            None => response.expires_at - sent_at,
        };
        let granted = granted.to_std().unwrap_or_default();
        let expires_at = sent + granted;
        Self {
            epoch: response.lease_epoch,
            expires_at,
            renew_at: expires_at - granted / 3,
            renewals: 0,
        }
    }

    /// The same lease extended by a renewal.
    pub fn renewed(
        self,
        response: &ClaimTaskResponse,
        sent: Instant,
        sent_at: DateTime<Utc>,
    ) -> Self {
        Self {
            renewals: self.renewals + 1,
            ..Self::granted(response, sent, sent_at)
        }
    }
}

/// Why a session gives its task up on its own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StopReason {
    /// Nothing happened for the idle timeout.
    Idle,
    /// The session spent the longest time allowed on the task.
    MaxDuration,
}

/// What the session does next.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    /// Nothing to do before this instant.
    Wait(Instant),
    /// Renew the lease now.
    Renew,
    /// Give the task up.
    Stop(StopReason),
}

/// The keeper's rules, from `[lease]`.
#[derive(Clone, Copy, Debug)]
pub struct Policy {
    /// How often activity is sampled.
    pub heartbeat: Duration,
    /// Longest stretch without activity.
    pub idle_timeout: Duration,
    /// Longest time on one task.
    pub max_duration: Duration,
}

impl From<&LeaseConfig> for Policy {
    fn from(config: &LeaseConfig) -> Self {
        Self {
            heartbeat: config.heartbeat.0,
            idle_timeout: config.idle_timeout.0,
            max_duration: config.max_duration.0,
        }
    }
}

impl Policy {
    /// What to do at `now` for a task claimed at `claimed_at`, whose last
    /// activity was at `last_activity`.
    pub fn decide(
        &self,
        lease: &Lease,
        claimed_at: Instant,
        last_activity: Instant,
        now: Instant,
    ) -> Decision {
        if now.saturating_duration_since(claimed_at) >= self.max_duration {
            return Decision::Stop(StopReason::MaxDuration);
        }
        if now.saturating_duration_since(last_activity) >= self.idle_timeout {
            return Decision::Stop(StopReason::Idle);
        }
        if now >= lease.renew_at {
            return Decision::Renew;
        }
        let next = [
            lease.renew_at,
            now + self.heartbeat,
            claimed_at + self.max_duration,
            last_activity + self.idle_timeout,
        ]
        .into_iter()
        .min()
        .unwrap_or(lease.renew_at);
        Decision::Wait(next)
    }
}

#[cfg(test)]
mod tests {
    use magentos_contracts::TaskId;

    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    fn policy() -> Policy {
        Policy {
            heartbeat: Duration::from_secs(15),
            idle_timeout: 10 * MINUTE,
            max_duration: 60 * MINUTE,
        }
    }

    fn response(granted_seconds: i64, renew: bool, now: DateTime<Utc>) -> ClaimTaskResponse {
        let expires_at = now + chrono::Duration::seconds(granted_seconds);
        ClaimTaskResponse {
            task_id: TaskId(uuid::Uuid::nil()),
            status: "claimed".to_owned(),
            lease_epoch: 2,
            expires_at,
            max_lease_seconds: 300,
            renew_before: renew
                .then(|| magentos_contracts::renew_before(expires_at, granted_seconds as u32)),
        }
    }

    #[test]
    fn a_lease_is_read_through_the_duration_it_spans() {
        let sent = Instant::now();
        let now = Utc::now();
        // The server's clock is an hour ahead: only the span matters.
        let skewed = response(300, true, now + chrono::Duration::hours(1));

        let lease = Lease::granted(&skewed, sent, now);

        assert_eq!(lease.epoch, 2);
        assert_eq!(lease.expires_at, sent + Duration::from_secs(300));
        assert_eq!(lease.renew_at, sent + Duration::from_secs(200));
        let renewed = lease.renewed(&skewed, sent + Duration::from_secs(200), now);
        assert_eq!(renewed.renewals, 1);
        assert_eq!(renewed.expires_at, sent + Duration::from_secs(500));
    }

    #[test]
    fn an_old_response_without_renew_before_uses_the_local_clock() {
        let sent = Instant::now();
        let now = Utc::now();

        let lease = Lease::granted(&response(300, false, now), sent, now);

        assert_eq!(lease.expires_at, sent + Duration::from_secs(300));
    }

    #[test]
    fn the_keeper_renews_only_an_active_session_within_its_time() {
        let start = Instant::now();
        let lease = Lease {
            epoch: 1,
            expires_at: start + 5 * MINUTE,
            renew_at: start + Duration::from_secs(200),
            renewals: 0,
        };
        let policy = policy();
        let at = |seconds: u64| start + Duration::from_secs(seconds);

        // Before renew_before: wait for the next heartbeat.
        assert_eq!(
            policy.decide(&lease, start, start, at(10)),
            Decision::Wait(at(25))
        );
        // A heartbeat never overshoots renew_before.
        assert_eq!(
            policy.decide(&lease, start, at(190), at(190)),
            Decision::Wait(at(200))
        );
        // Due, and active within the idle timeout: renew.
        assert_eq!(
            policy.decide(&lease, start, at(150), at(200)),
            Decision::Renew
        );
        // Due, but idle for ten minutes: give up, even with time left on the lease.
        assert_eq!(
            policy.decide(&lease, start, start, at(600)),
            Decision::Stop(StopReason::Idle)
        );
        // Active, but an hour on the task: give up.
        assert_eq!(
            policy.decide(&lease, start, at(3599), at(3600)),
            Decision::Stop(StopReason::MaxDuration)
        );
        // The idle deadline is a wake-up time too.
        let quiet = Policy {
            heartbeat: 10 * MINUTE,
            ..policy
        };
        assert_eq!(
            quiet.decide(&lease, start, at(0), at(10)),
            Decision::Wait(at(200))
        );
        assert_eq!(quiet.decide(&lease, start, at(0), at(201)), Decision::Renew);
    }
}
