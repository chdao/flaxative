//! 429 handling: how long the server asked the client to wait, and whether the client waits.
//!
//! Policy (Foundation plan, Task 6): an idempotent `GET` that hits 429 waits for
//! `retry-after` once and is sent again; if that also hits 429 the error is surfaced. A
//! non-idempotent call is never repeated and surfaces
//! [`ApiError::RateLimited`](crate::ApiError::RateLimited) right away.

use std::time::Duration;

use reqwest::header::{HeaderMap, RETRY_AFTER};
use serde_json::Value;

/// Longest `retry-after` a `GET` sleeps on before its one retry. A longer wait is surfaced
/// as [`ApiError::RateLimited`](crate::ApiError::RateLimited) so the caller decides.
pub const MAX_RETRY_WAIT: Duration = Duration::from_secs(10);

/// Used when a 429 carries no usable `retry-after`.
const DEFAULT_RETRY_AFTER: Duration = Duration::from_secs(1);

/// The wait a 429 asks for: the `retry-after` header (seconds, may be fractional), else the
/// body's `retry_after`, else one second. Negative, non-finite and absurd values are not
/// trusted.
pub(crate) fn retry_after(headers: &HeaderMap, body: Option<&Value>) -> Duration {
    let from_body = || {
        body.and_then(|b| b.get("retry_after"))
            .and_then(Value::as_f64)
    };
    retry_after_header(headers)
        .or_else(|| from_body().and_then(seconds))
        .unwrap_or(DEFAULT_RETRY_AFTER)
}

/// The `retry-after` header alone (seconds, may be fractional), when it is usable: what a
/// busy 503 names ([`ApiError::Unavailable`](crate::ApiError::Unavailable)).
pub(crate) fn retry_after_header(headers: &HeaderMap) -> Option<Duration> {
    headers
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.trim().parse::<f64>().ok())
        .and_then(seconds)
}

fn seconds(value: f64) -> Option<Duration> {
    // `try_from_secs_f64` rejects negative, NaN, infinite and overflowing values.
    Duration::try_from_secs_f64(value).ok()
}

#[cfg(test)]
mod tests {
    use reqwest::header::HeaderValue;
    use serde_json::json;

    use super::*;

    fn headers(value: &'static str) -> HeaderMap {
        let mut map = HeaderMap::new();
        map.insert(RETRY_AFTER, HeaderValue::from_static(value));
        map
    }

    #[test]
    fn header_wins_over_body() {
        let body = json!({"retry_after": 9.0});
        assert_eq!(
            retry_after(&headers("2"), Some(&body)),
            Duration::from_secs(2)
        );
        assert_eq!(
            retry_after(&headers(" 0.25 "), None),
            Duration::from_millis(250)
        );
    }

    #[test]
    fn unusable_values_fall_through() {
        let body = json!({"retry_after": 3});
        for bad in ["-1", "NaN", "inf", "1e400", "soon", ""] {
            assert_eq!(
                retry_after(&headers(bad), Some(&body)),
                Duration::from_secs(3),
                "header {bad:?}"
            );
        }
        let bad_body = json!({"retry_after": "later"});
        assert_eq!(
            retry_after(&HeaderMap::new(), Some(&bad_body)),
            DEFAULT_RETRY_AFTER
        );
        assert_eq!(retry_after(&HeaderMap::new(), None), DEFAULT_RETRY_AFTER);
    }
}
