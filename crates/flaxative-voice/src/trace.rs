//! The clock of the voice lifecycle log: every `info` line about a join says how long after
//! the click it happened (`+<ms>ms`), whichever crate or task writes it.
//!
//! The application starts the clock when the user asks to join ([`join_requested`]); the
//! session, the room and the runtime read it with [`since_join`]. Before the first join the
//! lines say `+0ms`. One process has one voice connection, so one clock is enough.
//!
//! Nothing here is logged with a URL query, a token or a key: callers name hosts only
//! ([`host_of`]).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use url::Url;

static JOIN_REQUESTED: Mutex<Option<Instant>> = Mutex::new(None);

/// Starts the clock: the user asked to join (or move to) a voice channel.
pub fn join_requested() {
    let mut started = JOIN_REQUESTED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *started = Some(Instant::now());
}

/// Time since the last [`join_requested`]; zero before the first.
#[must_use]
pub fn since_join() -> Duration {
    JOIN_REQUESTED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .map_or(Duration::ZERO, |started| started.elapsed())
}

/// [`since_join`] in whole milliseconds, for a log field.
#[must_use]
pub fn ms() -> u64 {
    u64::try_from(since_join().as_millis()).unwrap_or(u64::MAX)
}

/// The host (and port) of an endpoint: what a log line may say about where it connects.
/// Never the path's query, a token or credentials.
#[must_use]
pub fn host_of(url: &Url) -> String {
    match (url.host_str(), url.port()) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        (Some(host), None) => host.to_owned(),
        (None, _) => "<no host>".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_of_names_the_host_only() {
        let url =
            Url::parse("wss://user:pw@media.example:8443/livekit/rtc?access_token=abc.def.ghi")
                .expect("url");
        assert_eq!(host_of(&url), "media.example:8443");
        let url = Url::parse("https://media.example/livekit").expect("url");
        assert_eq!(host_of(&url), "media.example");
    }

    #[test]
    fn the_clock_counts_from_the_last_request() {
        join_requested();
        assert!(since_join() < Duration::from_secs(5));
    }
}
