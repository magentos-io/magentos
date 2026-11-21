//! Retry schedule for background work that failed.

use std::time::Duration;

/// Exponential backoff with a cap and a limited number of attempts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetryPolicy {
    /// Delay after the first failed attempt.
    pub initial_delay: Duration,
    /// Longest delay between two attempts.
    pub max_delay: Duration,
    /// Attempts allowed in total, the first one included.
    pub max_attempts: u32,
}

/// What to do after an attempt failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetryDecision {
    /// Try again once this delay has passed.
    RetryAfter(Duration),
    /// Every allowed attempt was used: stop retrying.
    GiveUp,
}

impl RetryPolicy {
    /// Decides what follows failed attempt number `attempt`, counted from 1.
    ///
    /// The delay doubles from `initial_delay` with every attempt, up to
    /// `max_delay`. Once `attempt` reaches `max_attempts`, the work gives up.
    pub fn after_failure(&self, attempt: u32) -> RetryDecision {
        if attempt >= self.max_attempts {
            return RetryDecision::GiveUp;
        }
        let factor = 1_u32
            .checked_shl(attempt.saturating_sub(1))
            .unwrap_or(u32::MAX);
        RetryDecision::RetryAfter(
            self.initial_delay
                .saturating_mul(factor)
                .min(self.max_delay),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{RetryDecision, RetryPolicy};

    const POLICY: RetryPolicy = RetryPolicy {
        initial_delay: Duration::from_secs(5),
        max_delay: Duration::from_secs(60),
        max_attempts: 6,
    };

    fn delay(attempt: u32) -> Duration {
        match POLICY.after_failure(attempt) {
            RetryDecision::RetryAfter(delay) => delay,
            RetryDecision::GiveUp => panic!("attempt {attempt} gave up"),
        }
    }

    #[test]
    fn the_delay_doubles_from_the_initial_delay() {
        assert_eq!(delay(1), Duration::from_secs(5));
        assert_eq!(delay(2), Duration::from_secs(10));
        assert_eq!(delay(3), Duration::from_secs(20));
        assert_eq!(delay(4), Duration::from_secs(40));
    }

    #[test]
    fn the_delay_is_capped() {
        assert_eq!(delay(5), Duration::from_secs(60));
    }

    #[test]
    fn gives_up_at_the_last_attempt_and_beyond() {
        for attempt in [6, 7, u32::MAX] {
            assert_eq!(POLICY.after_failure(attempt), RetryDecision::GiveUp);
        }
    }

    #[test]
    fn a_single_attempt_never_retries() {
        let policy = RetryPolicy {
            max_attempts: 1,
            ..POLICY
        };

        assert_eq!(policy.after_failure(1), RetryDecision::GiveUp);
    }

    #[test]
    fn large_attempt_numbers_do_not_overflow() {
        let policy = RetryPolicy {
            max_attempts: u32::MAX,
            ..POLICY
        };

        for attempt in [32, 33, 64, u32::MAX - 1] {
            assert_eq!(
                policy.after_failure(attempt),
                RetryDecision::RetryAfter(Duration::from_secs(60))
            );
        }
    }
}
