use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::error::ApiError;

pub(crate) const DEFAULT_INITIAL_BACKOFF: Duration = Duration::from_secs(1);
pub(crate) const DEFAULT_MAX_BACKOFF: Duration = Duration::from_secs(128);
pub(crate) const DEFAULT_MAX_RETRIES: u32 = 8;

/// Process-wide counter that guarantees distinct jitter samples even when
/// the system clock resolution is coarser than consecutive retry sleeps.
static JITTER_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) async fn send_with_retry<T, F, Fut>(
    max_retries: u32,
    initial_backoff: Duration,
    max_backoff: Duration,
    mut execute_attempt: F,
) -> Result<T, ApiError>
where
    F: FnMut(u32) -> Fut,
    Fut: Future<Output = Result<T, ApiError>>,
{
    let mut attempts = 0;

    let last_error = loop {
        attempts += 1;
        match execute_attempt(attempts).await {
            Ok(value) => return Ok(value),
            Err(error) if error.is_retryable() => {
                if attempts > max_retries {
                    break error;
                }
                let delay = error.retry_after().map_or_else(
                    || jittered_backoff_for_attempt(initial_backoff, max_backoff, attempts),
                    Ok,
                )?;
                tokio::time::sleep(delay).await;
            }
            Err(error) => return Err(error),
        }
    };

    Err(ApiError::RetriesExhausted {
        attempts,
        last_error: Box::new(last_error),
    })
}

pub(crate) fn backoff_for_attempt(
    initial_backoff: Duration,
    max_backoff: Duration,
    attempt: u32,
) -> Result<Duration, ApiError> {
    let Some(multiplier) = 1_u32.checked_shl(attempt.saturating_sub(1)) else {
        return Err(ApiError::BackoffOverflow {
            attempt,
            base_delay: initial_backoff,
        });
    };
    Ok(initial_backoff
        .checked_mul(multiplier)
        .map_or(max_backoff, |delay| delay.min(max_backoff)))
}

pub(crate) fn jittered_backoff_for_attempt(
    initial_backoff: Duration,
    max_backoff: Duration,
    attempt: u32,
) -> Result<Duration, ApiError> {
    let base = backoff_for_attempt(initial_backoff, max_backoff, attempt)?;
    Ok(base + jitter_for_base(base))
}

/// Returns a random additive jitter in `[0, base]` to decorrelate retries
/// from multiple concurrent clients. Entropy is drawn from the nanosecond
/// wall clock mixed with a monotonic counter and run through a splitmix64
/// finalizer; adequate for retry jitter (no cryptographic requirement).
fn jitter_for_base(base: Duration) -> Duration {
    let base_nanos = u64::try_from(base.as_nanos()).unwrap_or(u64::MAX);
    if base_nanos == 0 {
        return Duration::ZERO;
    }
    let raw_nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX)
        });
    let tick = JITTER_COUNTER.fetch_add(1, Ordering::Relaxed);
    // splitmix64 finalizer — mixes the low bits so large bases still see
    // jitter across their full range instead of being clamped to subsec nanos.
    let mut mixed = raw_nanos
        .wrapping_add(tick)
        .wrapping_add(0x9E37_79B9_7F4A_7C15);
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    mixed ^= mixed >> 31;
    // Inclusive upper bound: jitter may equal `base`, matching "up to base".
    let jitter_nanos = mixed % base_nanos.saturating_add(1);
    Duration::from_nanos(jitter_nanos)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    use super::{backoff_for_attempt, jittered_backoff_for_attempt, send_with_retry};
    use crate::error::ApiError;

    fn retryable_error(retry_after: Option<Duration>) -> ApiError {
        ApiError::Api {
            status: reqwest::StatusCode::TOO_MANY_REQUESTS,
            error_type: Some("rate_limit_error".to_string()),
            message: Some("slow down".to_string()),
            request_id: None,
            body: String::new(),
            retryable: true,
            suggested_action: None,
            retry_after: retry_after.map(Box::new),
        }
    }

    fn non_retryable_error() -> ApiError {
        ApiError::Api {
            status: reqwest::StatusCode::BAD_REQUEST,
            error_type: Some("invalid_request_error".to_string()),
            message: Some("bad request".to_string()),
            request_id: None,
            body: String::new(),
            retryable: false,
            suggested_action: None,
            retry_after: None,
        }
    }

    #[test]
    fn backoff_doubles_caps_and_detects_overflow() {
        let init = Duration::from_secs(1);
        let max = Duration::from_secs(4);
        assert_eq!(
            backoff_for_attempt(init, max, 1).unwrap(),
            Duration::from_secs(1)
        );
        assert_eq!(
            backoff_for_attempt(init, max, 2).unwrap(),
            Duration::from_secs(2)
        );
        assert_eq!(
            backoff_for_attempt(init, max, 3).unwrap(),
            Duration::from_secs(4)
        );
        assert_eq!(
            backoff_for_attempt(init, max, 4).unwrap(),
            Duration::from_secs(4)
        );
        assert!(matches!(
            backoff_for_attempt(init, max, 33),
            Err(ApiError::BackoffOverflow { attempt: 33, .. })
        ));
    }

    #[test]
    fn jittered_backoff_stays_within_additive_bounds() {
        let init = Duration::from_millis(200);
        let max = Duration::from_secs(1);
        assert_eq!(
            jittered_backoff_for_attempt(Duration::ZERO, Duration::ZERO, 1).unwrap(),
            Duration::ZERO
        );
        for _ in 0..16 {
            let delay = jittered_backoff_for_attempt(init, max, 1).unwrap();
            assert!(delay >= init && delay <= init * 2);
        }
    }

    #[tokio::test]
    async fn send_with_retry_succeeds_after_transient_errors() {
        let calls = AtomicU32::new(0);
        let value = send_with_retry(3, Duration::ZERO, Duration::ZERO, |attempt| {
            let calls = &calls;
            async move {
                assert_eq!(attempt, calls.fetch_add(1, Ordering::SeqCst) + 1);
                if attempt < 3 {
                    Err(retryable_error(None))
                } else {
                    Ok("ok")
                }
            }
        })
        .await
        .expect("should succeed on third attempt");

        assert_eq!(value, "ok");
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn send_with_retry_fails_fast_on_non_retryable_error() {
        let calls = AtomicU32::new(0);
        let err = send_with_retry(3, Duration::ZERO, Duration::ZERO, |_attempt| {
            let calls = &calls;
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Err::<(), ApiError>(non_retryable_error())
            }
        })
        .await
        .expect_err("non-retryable error must not retry");

        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(matches!(
            err,
            ApiError::Api {
                retryable: false,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn send_with_retry_returns_exhausted_after_max_retries() {
        let calls = AtomicU32::new(0);
        let err = send_with_retry(2, Duration::ZERO, Duration::ZERO, |_attempt| {
            let calls = &calls;
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Err::<(), ApiError>(retryable_error(Some(Duration::ZERO)))
            }
        })
        .await
        .expect_err("retries should exhaust");

        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert!(matches!(
            err,
            ApiError::RetriesExhausted { attempts: 3, .. }
        ));
    }
}
