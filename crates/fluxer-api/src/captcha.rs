//! The fork's captcha: an ALTCHA v2 proof of work that the client solves by itself.
//!
//! A gated request without a token is answered 400 `CAPTCHA_REQUIRED`, a rejected token 400
//! `INVALID_CAPTCHA`; both bodies carry `captcha_provider: "altcha"` and a fresh
//! `altcha_challenge` (`fork:fluxer_api/src/api/middleware/CaptchaMiddleware.ts:77-95`).
//! [`ApiClient::execute`](crate::ApiClient) solves it and sends the same request again with
//! the token in [`CAPTCHA_TOKEN_HEADER`], at most [`MAX_SOLVES`] times, as the web app's
//! `CaptchaInterceptor` does for every request (`fork:fluxer_app/src/features/auth/altcha/`).
//!
//! The work (altcha-lib 2.5.0 `pow.js`, as configured by
//! `fork:fluxer_api/pkgs/captcha/src/providers/AltchaProvider.ts`):
//!
//! - the password is the `nonce` bytes followed by the counter as a big-endian `u32`, the salt
//!   is the `salt` bytes, and the key is PBKDF2-HMAC-SHA-256 over them with `cost` iterations
//!   and `keyLength` bytes of output;
//! - the solver tries counters from 0 up until the key starts with `keyPrefix`. The server
//!   picked the counter at random between `max_counter / 2` and `max_counter` and published
//!   the first half of that key as the prefix, so there is exactly one answer to find;
//! - the token is base64 of `{"challenge":{"parameters":…,"signature":…},"solution":{"counter":…,
//!   "derivedKey":…,"time":…}}` with `parameters` and `signature` copied unchanged.
//!
//! Everything here except [`solve_in_background`] is pure and synchronous.

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ring::pbkdf2;
use serde_json::{Map, Value, json};

/// Header that carries the solved token (`fork:packages/constants/src/Headers.ts:27`).
pub const CAPTCHA_TOKEN_HEADER: &str = "X-Captcha-Token";

/// How many challenges one request may solve before the error is surfaced: the web app's
/// `MAX_SOLVES` (`CaptchaInterceptor.ts:76`). The first solve answers the original challenge,
/// the second the fresh one an `INVALID_CAPTCHA` answer carries; so at most three sends.
pub const MAX_SOLVES: u32 = 2;

/// How long one solve may take: the web app's `SOLVE_TIMEOUT_MS` (`AltchaSolver.ts:10`).
pub const SOLVE_TIMEOUT: Duration = Duration::from_secs(60);

/// The web app's `MAX_SOLVER_WORKERS` (`AltchaSolver.ts:9`): up to this many threads search
/// interleaved counters, as its workers do.
const MAX_SOLVER_THREADS: usize = 8;

/// `code` of `CaptchaRequiredError` (`fork:packages/errors/src/CaptchaErrors.ts`).
pub(crate) const CODE_CAPTCHA_REQUIRED: &str = "CAPTCHA_REQUIRED";
/// `code` of `InvalidCaptchaError`: the token was malformed, expired, spent or wrong.
pub(crate) const CODE_INVALID_CAPTCHA: &str = "INVALID_CAPTCHA";

/// `captcha_provider` of an ALTCHA challenge (`fork:packages/constants/src/CaptchaConstants.ts`).
const PROVIDER_ALTCHA: &str = "altcha";

/// Limits on what a challenge may ask, so a hostile or broken server cannot make one key
/// derivation run for minutes (the timeout is only checked between derivations) or make the
/// client allocate much. The fork's largest cost is 20 000 × 2⁶ = 1 280 000
/// (`CaptchaSchemas.ts`, `MAX_CAPTCHA_ESCALATION_STEPS`).
const MAX_COST: u32 = 10_000_000;
const MAX_KEY_LENGTH: usize = 64;
const MAX_INPUT_BYTES: usize = 1024;

/// Why a challenge cannot be solved by this client.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ChallengeError {
    /// `captcha_provider` is missing or not `altcha`.
    #[error("unknown captcha provider {0:?}")]
    UnknownProvider(Option<String>),
    /// `altcha_challenge` is missing or not the ALTCHA v2 shape this client can solve.
    #[error("malformed ALTCHA challenge: {0}")]
    Malformed(&'static str),
    /// A key derivation this client does not implement.
    #[error("unsupported ALTCHA algorithm {0:?}")]
    UnsupportedAlgorithm(String),
}

/// The hash of the PBKDF2 key derivation (`PBKDF2/SHA-256` and its siblings).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hash {
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    fn pbkdf2(self) -> pbkdf2::Algorithm {
        match self {
            Self::Sha256 => pbkdf2::PBKDF2_HMAC_SHA256,
            Self::Sha384 => pbkdf2::PBKDF2_HMAC_SHA384,
            Self::Sha512 => pbkdf2::PBKDF2_HMAC_SHA512,
        }
    }
}

/// The key prefix a solution must start with. An even number of hex digits is compared as
/// bytes; an odd number as text, as altcha-lib does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum KeyPrefix {
    Bytes(Vec<u8>),
    Hex(String),
}

/// An ALTCHA v2 challenge as the server sent it, with the parts the solver needs decoded.
#[derive(Clone, Debug, PartialEq)]
pub struct AltchaChallenge {
    /// `parameters` exactly as received; copied into the token unchanged.
    parameters: Map<String, Value>,
    signature: String,
    hash: Hash,
    nonce: Vec<u8>,
    salt: Vec<u8>,
    cost: NonZeroU32,
    key_length: usize,
    key_prefix: KeyPrefix,
    /// Unix seconds after which the server no longer accepts a solution.
    expires_at: Option<u64>,
}

impl AltchaChallenge {
    /// Reads the challenge of a `CAPTCHA_REQUIRED` or `INVALID_CAPTCHA` error body:
    /// `captcha_provider` must be `altcha` and `altcha_challenge` an ALTCHA v2 challenge
    /// (the web app's `readAltchaChallenge`).
    ///
    /// # Errors
    ///
    /// [`ChallengeError`] when the body does not hold a challenge this client can solve.
    pub fn from_error_body(body: &Value) -> Result<Self, ChallengeError> {
        match body.get("captcha_provider").and_then(Value::as_str) {
            Some(PROVIDER_ALTCHA) => {}
            other => {
                return Err(ChallengeError::UnknownProvider(other.map(str::to_owned)));
            }
        }
        let challenge = body
            .get("altcha_challenge")
            .ok_or(ChallengeError::Malformed("no altcha_challenge"))?;
        Self::from_value(challenge)
    }

    /// Reads an `altcha_challenge` object (`{"parameters": {…}, "signature": "…"}`).
    ///
    /// # Errors
    ///
    /// [`ChallengeError`] when it is not an ALTCHA v2 challenge this client can solve.
    pub fn from_value(challenge: &Value) -> Result<Self, ChallengeError> {
        use ChallengeError::Malformed;

        let parameters = challenge
            .get("parameters")
            .and_then(Value::as_object)
            .ok_or(Malformed("parameters is not an object"))?;
        let signature = challenge
            .get("signature")
            .and_then(Value::as_str)
            .ok_or(Malformed("signature is not a string"))?;
        let text = |name: &'static str| parameters.get(name).and_then(Value::as_str);
        let algorithm_name = text("algorithm").ok_or(Malformed("no algorithm"))?;
        let hash = match algorithm_name {
            "PBKDF2/SHA-256" => Hash::Sha256,
            "PBKDF2/SHA-384" => Hash::Sha384,
            "PBKDF2/SHA-512" => Hash::Sha512,
            other => return Err(ChallengeError::UnsupportedAlgorithm(other.to_owned())),
        };
        let nonce = hex_bytes(text("nonce").ok_or(Malformed("no nonce"))?)
            .ok_or(Malformed("nonce is not hex"))?;
        let salt = hex_bytes(text("salt").ok_or(Malformed("no salt"))?)
            .ok_or(Malformed("salt is not hex"))?;
        if nonce.len() > MAX_INPUT_BYTES || salt.len() > MAX_INPUT_BYTES {
            return Err(Malformed("nonce or salt too long"));
        }
        let cost = parameters
            .get("cost")
            .and_then(Value::as_u64)
            .and_then(|cost| u32::try_from(cost).ok())
            .filter(|cost| *cost <= MAX_COST)
            .and_then(NonZeroU32::new)
            .ok_or(Malformed("cost is not a usable iteration count"))?;
        let key_length = parameters
            .get("keyLength")
            .and_then(Value::as_u64)
            .and_then(|length| usize::try_from(length).ok())
            .filter(|length| (1..=MAX_KEY_LENGTH).contains(length))
            .ok_or(Malformed("keyLength is not a usable length"))?;
        let prefix = text("keyPrefix").ok_or(Malformed("no keyPrefix"))?;
        if prefix.is_empty() || prefix.len() > key_length * 2 {
            return Err(Malformed("keyPrefix does not fit the key"));
        }
        let key_prefix = if prefix.len().is_multiple_of(2) {
            KeyPrefix::Bytes(hex_bytes(prefix).ok_or(Malformed("keyPrefix is not hex"))?)
        } else if prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
            // The key is compared as lowercase hex, so an uppercase prefix never matches;
            // altcha-lib behaves the same.
            KeyPrefix::Hex(prefix.to_owned())
        } else {
            return Err(Malformed("keyPrefix is not hex"));
        };
        Ok(Self {
            parameters: parameters.clone(),
            signature: signature.to_owned(),
            hash,
            nonce,
            salt,
            cost,
            key_length,
            key_prefix,
            expires_at: parameters.get("expiresAt").and_then(Value::as_u64),
        })
    }

    /// The PBKDF2 iteration count the challenge asks for.
    #[must_use]
    pub fn cost(&self) -> u32 {
        self.cost.get()
    }

    /// The derived key for `counter`.
    fn derive(&self, password: &mut Vec<u8>, counter: u32, key: &mut [u8]) {
        password.truncate(self.nonce.len());
        password.extend_from_slice(&counter.to_be_bytes());
        pbkdf2::derive(self.hash.pbkdf2(), self.cost, &self.salt, password, key);
    }

    fn matches(&self, key: &[u8]) -> bool {
        match &self.key_prefix {
            KeyPrefix::Bytes(prefix) => key.starts_with(prefix),
            KeyPrefix::Hex(prefix) => to_hex(key).starts_with(prefix.as_str()),
        }
    }

    /// When solving has to stop: [`SOLVE_TIMEOUT`] after `now`, or earlier when the
    /// challenge expires sooner by this computer's clock (`now_unix`, Unix seconds). An
    /// `expiresAt` that is already past locally is taken for clock skew and ignored: the
    /// server decides, and the web app does not look at it either.
    #[must_use]
    pub fn deadline(&self, now: Instant, now_unix: u64) -> Instant {
        let until_expiry = self
            .expires_at
            .and_then(|expires_at| expires_at.checked_sub(now_unix))
            .filter(|seconds| *seconds > 0)
            .map(Duration::from_secs);
        now + until_expiry.map_or(SOLVE_TIMEOUT, |left| left.min(SOLVE_TIMEOUT))
    }
}

/// A found solution: the counter and its derived key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AltchaSolution {
    /// The counter whose key starts with the prefix.
    pub counter: u32,
    /// That key, lowercase hex.
    pub derived_key: String,
    /// How long the search took; sent as `time` (milliseconds, one decimal), which the
    /// server ignores.
    pub elapsed: Duration,
}

impl AltchaSolution {
    /// The `X-Captcha-Token` value: base64 of the JSON the web app builds with
    /// `btoa(JSON.stringify({challenge: {parameters, signature}, solution}))`
    /// (`AltchaSolver.ts:38-40`), byte for byte. The keys come out in the same order as
    /// there: `serde_json`'s map sorts them, and both objects were written in sorted order.
    #[must_use]
    pub fn token(&self, challenge: &AltchaChallenge) -> String {
        let payload = json!({
            "challenge": {
                "parameters": challenge.parameters,
                "signature": challenge.signature,
            },
            "solution": {
                "counter": self.counter,
                "derivedKey": self.derived_key,
                "time": js_millis(self.elapsed),
            },
        });
        STANDARD.encode(payload.to_string())
    }
}

/// altcha-lib's `timeDuration`: milliseconds floored to one decimal, written as JavaScript
/// writes a number (`12`, not `12.0`).
fn js_millis(elapsed: Duration) -> Value {
    let tenths = u64::try_from(elapsed.as_micros() / 100).unwrap_or(u64::MAX);
    if tenths.is_multiple_of(10) {
        Value::from(tenths / 10)
    } else {
        // `tenths` is far below 2⁵³, so this is exact, and serde_json prints the shortest
        // representation, as JavaScript does.
        #[allow(clippy::cast_precision_loss)]
        Value::from(tenths as f64 / 10.0)
    }
}

/// Searches for the solution of `challenge` on up to `threads` threads (counter `i`,
/// `i + threads`, … on thread `i`, like altcha-lib's workers). Returns `None` when `deadline`
/// passes, `cancel` is set, or the counter space runs out. Blocks the calling thread.
#[must_use]
pub fn solve(
    challenge: &AltchaChallenge,
    deadline: Instant,
    cancel: &AtomicBool,
    threads: usize,
) -> Option<AltchaSolution> {
    let start = Instant::now();
    let threads = u32::try_from(threads.clamp(1, MAX_SOLVER_THREADS)).unwrap_or(1);
    let found: Mutex<Option<(u32, Vec<u8>)>> = Mutex::new(None);
    let done = AtomicBool::new(false);
    let search = |first: u32| {
        let mut password = challenge.nonce.clone();
        let mut key = vec![0; challenge.key_length];
        let mut counter = first;
        loop {
            if done.load(Ordering::Relaxed)
                || cancel.load(Ordering::Relaxed)
                || Instant::now() >= deadline
            {
                return;
            }
            challenge.derive(&mut password, counter, &mut key);
            if challenge.matches(&key) {
                let mut best = found.lock().unwrap_or_else(PoisonError::into_inner);
                // Should two counters match, report the smallest, as one thread would.
                if best.as_ref().is_none_or(|(other, _)| counter < *other) {
                    *best = Some((counter, key.clone()));
                }
                done.store(true, Ordering::Relaxed);
                return;
            }
            let Some(next) = counter.checked_add(threads) else {
                return;
            };
            counter = next;
        }
    };
    if threads == 1 {
        search(0);
    } else {
        std::thread::scope(|scope| {
            for first in 0..threads {
                let search = &search;
                scope.spawn(move || search(first));
            }
        });
    }
    let (counter, key) = found.into_inner().unwrap_or_else(PoisonError::into_inner)?;
    Some(AltchaSolution {
        counter,
        derived_key: to_hex(&key),
        elapsed: start.elapsed(),
    })
}

/// Solves `challenge` off the async runtime's threads (`spawn_blocking`, then
/// [`solve`] on as many threads as the web app would use) and returns the token, or `None`
/// when it could not be solved in time. Dropping the future stops the search.
pub(crate) async fn solve_in_background(challenge: AltchaChallenge) -> Option<String> {
    /// Stops the search when the request is abandoned.
    struct CancelOnDrop(Arc<AtomicBool>);
    impl Drop for CancelOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    let cancel = Arc::new(AtomicBool::new(false));
    let _guard = CancelOnDrop(Arc::clone(&cancel));
    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let deadline = challenge.deadline(Instant::now(), now_unix);
    // `navigator.hardwareConcurrency || 2`, capped at `MAX_SOLVER_WORKERS`.
    let threads = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .clamp(1, MAX_SOLVER_THREADS);
    tracing::info!(
        cost = challenge.cost(),
        threads,
        "solving the instance's captcha"
    );
    let task = tokio::task::spawn_blocking(move || {
        let solution = solve(&challenge, deadline, &cancel, threads)?;
        Some((
            solution.token(&challenge),
            solution.elapsed,
            solution.counter,
        ))
    });
    match task.await {
        Ok(Some((token, elapsed, counter))) => {
            tracing::info!(?elapsed, counter, "captcha solved");
            Some(token)
        }
        Ok(None) => {
            tracing::warn!("captcha not solved before the deadline");
            None
        }
        Err(error) => {
            tracing::warn!(%error, "captcha solver failed");
            None
        }
    }
}

/// Lowercase hex, as altcha-lib's `bufferToHex`.
fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// A non-empty, even-length hex string as bytes.
fn hex_bytes(text: &str) -> Option<Vec<u8>> {
    // `from_str_radix` alone would also take a sign (`+1`).
    if text.is_empty()
        || !text.len().is_multiple_of(2)
        || !text.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../../fixtures/captcha/altcha_login.json");

    fn fixture() -> Value {
        serde_json::from_str(FIXTURE).expect("fixture is JSON")
    }

    fn far_deadline() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    #[test]
    fn solves_the_forks_vector_on_one_and_several_threads() {
        let fixture = fixture();
        let challenge = AltchaChallenge::from_error_body(&fixture["error_body"]).expect("parse");
        for threads in [1, 3, 8] {
            let solution = solve(&challenge, far_deadline(), &AtomicBool::new(false), threads)
                .expect("solved");
            assert_eq!(
                u64::from(solution.counter),
                fixture["solution"]["counter"].as_u64().expect("counter"),
                "threads {threads}"
            );
            assert_eq!(
                solution.derived_key, fixture["solution"]["derivedKey"],
                "threads {threads}"
            );
        }
    }

    #[test]
    fn token_matches_the_web_clients_encoding_byte_for_byte() {
        let fixture = fixture();
        let challenge = AltchaChallenge::from_error_body(&fixture["error_body"]).expect("parse");
        let solution = AltchaSolution {
            counter: u32::try_from(fixture["solution"]["counter"].as_u64().expect("counter"))
                .expect("u32"),
            derived_key: fixture["solution"]["derivedKey"]
                .as_str()
                .expect("key")
                .to_owned(),
            elapsed: Duration::from_micros(12_500),
        };
        assert_eq!(solution.token(&challenge), fixture["token_with_time_12_5"]);
    }

    #[test]
    fn time_is_written_like_javascript() {
        assert_eq!(js_millis(Duration::from_micros(12_500)).to_string(), "12.5");
        assert_eq!(js_millis(Duration::from_micros(12_599)).to_string(), "12.5");
        assert_eq!(js_millis(Duration::from_millis(2_065)).to_string(), "2065");
        assert_eq!(js_millis(Duration::ZERO).to_string(), "0");
        assert_eq!(js_millis(Duration::from_micros(100)).to_string(), "0.1");
    }

    /// A challenge made here, with the prefix taken from the key at `counter`.
    fn made_challenge(counter: u32, prefix_hex_digits: usize) -> AltchaChallenge {
        let mut challenge = AltchaChallenge::from_value(&json!({
            "parameters": {
                "algorithm": "PBKDF2/SHA-256", "cost": 10, "keyLength": 32,
                "keyPrefix": "00", "nonce": "0011223344556677", "salt": "8899aabbccddeeff",
            },
            "signature": "",
        }))
        .expect("parse");
        let mut key = vec![0; 32];
        challenge.derive(&mut challenge.nonce.clone(), counter, &mut key);
        let prefix = to_hex(&key)[..prefix_hex_digits].to_owned();
        challenge.key_prefix = if prefix_hex_digits.is_multiple_of(2) {
            KeyPrefix::Bytes(hex_bytes(&prefix).expect("hex"))
        } else {
            KeyPrefix::Hex(prefix)
        };
        challenge
    }

    #[test]
    fn odd_length_prefixes_compare_as_text() {
        let challenge = made_challenge(41, 31);
        let solution =
            solve(&challenge, far_deadline(), &AtomicBool::new(false), 2).expect("solved");
        assert_eq!(solution.counter, 41);
    }

    #[test]
    fn stops_at_the_deadline_and_on_cancel() {
        // A 32-byte prefix that no key will ever start with.
        let mut challenge = made_challenge(0, 2);
        challenge.key_prefix = KeyPrefix::Bytes(vec![0; 32]);
        let started = Instant::now();
        let deadline = started + Duration::from_millis(200);
        assert_eq!(
            solve(&challenge, deadline, &AtomicBool::new(false), 4),
            None
        );
        // A hang bound (no key ever matches), generous for a loaded or parallel CI runner.
        assert!(started.elapsed() < Duration::from_secs(60));
        assert_eq!(
            solve(&challenge, far_deadline(), &AtomicBool::new(true), 4),
            None
        );
    }

    #[test]
    fn deadline_is_the_timeout_or_the_expiry() {
        let mut challenge = made_challenge(0, 2);
        let now = Instant::now();
        challenge.expires_at = None;
        assert_eq!(challenge.deadline(now, 1_000), now + SOLVE_TIMEOUT);
        challenge.expires_at = Some(1_010);
        assert_eq!(
            challenge.deadline(now, 1_000),
            now + Duration::from_secs(10)
        );
        challenge.expires_at = Some(1_000 + 3_600);
        assert_eq!(challenge.deadline(now, 1_000), now + SOLVE_TIMEOUT);
        // Already expired by the local clock: clock skew, the server decides.
        challenge.expires_at = Some(900);
        assert_eq!(challenge.deadline(now, 1_000), now + SOLVE_TIMEOUT);
    }

    #[test]
    fn unsolvable_bodies_are_errors_not_panics() {
        let good = fixture()["error_body"].clone();
        let with = |pointer: &str, value: Value| {
            let mut body = good.clone();
            *body.pointer_mut(pointer).expect("pointer") = value;
            AltchaChallenge::from_error_body(&body)
        };
        assert!(AltchaChallenge::from_error_body(&good).is_ok());
        assert_eq!(
            with("/captcha_provider", json!("hcaptcha")),
            Err(ChallengeError::UnknownProvider(Some("hcaptcha".to_owned())))
        );
        assert_eq!(
            with("/captcha_provider", json!(null)),
            Err(ChallengeError::UnknownProvider(None))
        );
        assert_eq!(
            with("/altcha_challenge/parameters/algorithm", json!("SHA-256")),
            Err(ChallengeError::UnsupportedAlgorithm("SHA-256".to_owned()))
        );
        for (pointer, value) in [
            ("/altcha_challenge", json!(null)),
            ("/altcha_challenge", json!("c0ffee")),
            ("/altcha_challenge/parameters", json!([])),
            ("/altcha_challenge/signature", json!(1)),
            ("/altcha_challenge/parameters/nonce", json!("abc")),
            ("/altcha_challenge/parameters/nonce", json!("zz")),
            ("/altcha_challenge/parameters/nonce", json!("é1")),
            ("/altcha_challenge/parameters/salt", json!("")),
            ("/altcha_challenge/parameters/cost", json!(0)),
            ("/altcha_challenge/parameters/cost", json!(-5)),
            ("/altcha_challenge/parameters/cost", json!(1.5)),
            (
                "/altcha_challenge/parameters/cost",
                json!(4_000_000_000_u64),
            ),
            ("/altcha_challenge/parameters/keyLength", json!(0)),
            ("/altcha_challenge/parameters/keyLength", json!(1_000_000)),
            ("/altcha_challenge/parameters/keyPrefix", json!("")),
            ("/altcha_challenge/parameters/keyPrefix", json!("x")),
            (
                "/altcha_challenge/parameters/keyPrefix",
                json!("0".repeat(66)),
            ),
        ] {
            assert!(
                matches!(
                    with(pointer, value.clone()),
                    Err(ChallengeError::Malformed(_))
                ),
                "{pointer} = {value}"
            );
        }
        // The old ALTCHA v1 shape: no `parameters`.
        assert!(matches!(
            AltchaChallenge::from_error_body(&json!({
                "captcha_provider": "altcha",
                "altcha_challenge": {"algorithm": "SHA-256", "challenge": "c0ffee", "salt": "s"}
            })),
            Err(ChallengeError::Malformed(_))
        ));
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(hex_bytes("00ff10"), Some(vec![0, 255, 16]));
        assert_eq!(hex_bytes("0F"), Some(vec![15]));
        assert_eq!(to_hex(&[0, 255, 16]), "00ff10");
        assert_eq!(hex_bytes("+1"), None);
    }
}
