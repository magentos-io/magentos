//! Retrying a call whose outcome is uncertain.
//!
//! A mutation is retried with the key it first ran under, so the API replays
//! the first outcome instead of acting twice. The caller's closure carries the
//! key; this module only decides whether and when to call it again.

use std::{future::Future, time::Duration};

use magentos_client::ApiError;
use tokio::time::{Instant, sleep};

/// Most calls made for one operation.
pub const MAX_ATTEMPTS: u32 = 8;
/// Longest wait between two calls, whatever the API asked.
pub const MAX_DELAY: Duration = Duration::from_secs(60);

/// The wait before call `attempt + 1`: what the API asked, or 1, 2, 4… seconds
/// up to 30.
pub fn delay(attempt: u32, retry_after_seconds: Option<u64>) -> Duration {
    let wait = match retry_after_seconds {
        Some(seconds) => Duration::from_secs(seconds),
        None => Duration::from_secs(1u64 << attempt.min(5)).min(Duration::from_secs(30)),
    };
    wait.min(MAX_DELAY)
}

/// Calls `call` until it succeeds, fails for good, or the next wait would end
/// after `deadline`; returns the last outcome.
pub async fn retry<T, F, Fut>(deadline: Option<Instant>, mut call: F) -> Result<T, ApiError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, ApiError>>,
{
    let mut attempt = 0;
    loop {
        let error = match call().await {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };
        attempt += 1;
        if !error.retryable || attempt >= MAX_ATTEMPTS {
            return Err(error);
        }
        let wait = delay(attempt - 1, error.retry_after_seconds);
        if deadline.is_some_and(|deadline| Instant::now() + wait > deadline) {
            return Err(error);
        }
        sleep(wait).await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    fn error(retryable: bool, retry_after_seconds: Option<u64>) -> ApiError {
        ApiError {
            code: "X".to_owned(),
            message: "x".to_owned(),
            retryable,
            http_status: Some(503),
            retry_after_seconds,
            idempotency_key: None,
        }
    }

    #[test]
    fn the_delay_doubles_and_honours_the_api() {
        assert_eq!(delay(0, None), Duration::from_secs(1));
        assert_eq!(delay(3, None), Duration::from_secs(8));
        assert_eq!(delay(9, None), Duration::from_secs(30));
        assert_eq!(delay(0, Some(7)), Duration::from_secs(7));
        assert_eq!(delay(0, Some(3600)), MAX_DELAY);
    }

    #[tokio::test(start_paused = true)]
    async fn a_retryable_failure_is_retried_with_the_same_key() {
        let keys = Arc::new(Mutex::new(Vec::new()));
        let key = "runner-propose:t:1:abc".to_owned();

        let outcome = retry(None, || {
            let keys = keys.clone();
            let key = key.clone();
            async move {
                let mut keys = keys.lock().unwrap();
                keys.push(key);
                if keys.len() < 3 {
                    Err(error(true, None))
                } else {
                    Ok("done")
                }
            }
        })
        .await;

        assert_eq!(outcome, Ok("done"));
        assert_eq!(keys.lock().unwrap().len(), 3);
        assert!(keys.lock().unwrap().iter().all(|sent| *sent == key));
    }

    #[tokio::test(start_paused = true)]
    async fn a_final_failure_or_a_deadline_stops_the_retries() {
        let calls = Arc::new(Mutex::new(0));
        let count = || {
            let calls = calls.clone();
            async move {
                *calls.lock().unwrap() += 1;
                Err::<(), _>(error(false, None))
            }
        };
        assert!(retry(None, count).await.is_err());
        assert_eq!(*calls.lock().unwrap(), 1);

        *calls.lock().unwrap() = 0;
        let deadline = Instant::now() + Duration::from_secs(5);
        let slow = || {
            let calls = calls.clone();
            async move {
                *calls.lock().unwrap() += 1;
                Err::<(), _>(error(true, Some(10)))
            }
        };
        assert!(retry(Some(deadline), slow).await.is_err());
        assert_eq!(*calls.lock().unwrap(), 1);
    }
}
