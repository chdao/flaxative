//! The ALTCHA captcha against a `wiremock` server that checks tokens the way the fork does
//! (`fork:fluxer_api/pkgs/captcha/src/providers/AltchaProvider.ts` with altcha-lib 2.5.0):
//! signature over the sorted parameters, key signature over the derived key, cost, expiry,
//! single use. The checker is validated against `fixtures/captcha/altcha_login.json`, which the
//! fork's own provider made. Nothing here talks to a real instance.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fluxer_api::captcha::{self, AltchaChallenge, CAPTCHA_TOKEN_HEADER, MAX_SOLVES};
use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::{LoginRequest, LoginResponse, MfaTotpRequest};
use ring::{hmac, pbkdf2};
use secrecy::SecretString;
use serde_json::{Map, Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const FIXTURE: &str = include_str!("../../../fixtures/captcha/altcha_login.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const USER_ME: &str = include_str!("../../../fixtures/rest/user_me.json");
const INSTALLATION_ID: &str = "7b0c1f0e-58a4-4c55-9d3e-2f6f1f0a9b11";

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("fixture is JSON")
}

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::parse_str(INSTALLATION_ID).expect("installation id"),
    )
}

fn login_request() -> LoginRequest {
    LoginRequest {
        login: "charles@example.com".to_owned(),
        password: "correct horse".to_owned(),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

fn sign(secret: &str, data: &[u8]) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    hex(hmac::sign(&key, data).as_ref())
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs()
}

/// The server half of the fork's ALTCHA: `createChallenge` and `verify`.
struct Altcha {
    signature_secret: String,
    key_signature_secret: String,
    cost: u32,
    spent: Mutex<HashSet<String>>,
    nonces: AtomicU32,
}

impl Altcha {
    fn new(cost: u32) -> Self {
        let fixture = fixture();
        Self {
            signature_secret: fixture["secrets"]["hmac_signature_secret"]
                .as_str()
                .expect("secret")
                .to_owned(),
            key_signature_secret: fixture["secrets"]["hmac_key_signature_secret"]
                .as_str()
                .expect("secret")
                .to_owned(),
            cost,
            spent: Mutex::new(HashSet::new()),
            nonces: AtomicU32::new(1),
        }
    }

    /// altcha-lib `createChallenge` as `AltchaProvider` calls it: the prefix is the first half
    /// of the key at `counter`, the key is signed, then the sorted parameters are.
    fn challenge(&self, counter: u32) -> Value {
        let n = self.nonces.fetch_add(1, Ordering::Relaxed);
        let nonce = hex(&[&n.to_be_bytes()[..], &[0xab; 12]].concat());
        let salt = hex(&[&[0xcd; 12][..], &n.to_be_bytes()[..]].concat());
        let mut password = unhex(&nonce).expect("hex");
        password.extend_from_slice(&counter.to_be_bytes());
        let mut key = [0_u8; 32];
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            self.cost.try_into().expect("cost"),
            &unhex(&salt).expect("hex"),
            &password,
            &mut key,
        );
        let mut parameters = Map::new();
        parameters.insert("algorithm".into(), json!("PBKDF2/SHA-256"));
        parameters.insert("cost".into(), json!(self.cost));
        parameters.insert("expiresAt".into(), json!(now_unix() + 600));
        parameters.insert("keyLength".into(), json!(32));
        parameters.insert("keyPrefix".into(), json!(hex(&key[..16])));
        parameters.insert(
            "keySignature".into(),
            json!(sign(&self.key_signature_secret, &key)),
        );
        parameters.insert("nonce".into(), json!(nonce));
        parameters.insert("salt".into(), json!(salt));
        // `Map` is sorted, so this is `JSON.stringify(sortKeys(parameters))`.
        let signature = sign(
            &self.signature_secret,
            Value::Object(parameters.clone()).to_string().as_bytes(),
        );
        json!({"parameters": parameters, "signature": signature})
    }

    /// `AltchaProvider.verify({token, minCost})`.
    fn verify(&self, token: &str) -> bool {
        if token.len() > 4096 {
            return false;
        }
        let Some(payload) = STANDARD
            .decode(token)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        else {
            return false;
        };
        let parameters = &payload["challenge"]["parameters"];
        let (Some(signature), Some(derived_key), Some(cost), Some(expires_at), Some(key_sig)) = (
            payload["challenge"]["signature"].as_str(),
            payload["solution"]["derivedKey"].as_str(),
            parameters["cost"].as_u64(),
            parameters["expiresAt"].as_u64(),
            parameters["keySignature"].as_str(),
        ) else {
            return false;
        };
        if payload["solution"]["counter"].as_u64().is_none()
            || cost < u64::from(self.cost)
            || expires_at < now_unix()
        {
            return false;
        }
        // `canonicalJSON`: sorted keys, which is how `Map` serializes.
        if sign(&self.signature_secret, parameters.to_string().as_bytes()) != signature {
            return false;
        }
        let Some(key) = unhex(derived_key) else {
            return false;
        };
        if sign(&self.key_signature_secret, &key) != key_sig {
            return false;
        }
        self.spent
            .lock()
            .expect("lock")
            .insert(signature.to_owned())
    }
}

/// What the mock does with a request that carries no token or a rejected one.
#[derive(Clone, Copy)]
enum Gate {
    /// Answers like the fork: a fresh challenge, then the success body for a valid token.
    Fork,
    /// The first challenge is the fork-made fixture.
    ForkFixtureFirst,
    /// The first challenge has a broken signature, so its correct solution is rejected.
    FirstSignatureBroken,
    /// Every challenge has a broken signature: the client can never get through.
    AlwaysBroken,
}

/// A gated endpoint behind the fork's captcha middleware.
struct Gated {
    altcha: Arc<Altcha>,
    gate: Gate,
    success: &'static str,
    issued: AtomicU32,
    accepted: Arc<AtomicBool>,
}

impl Gated {
    fn new(altcha: &Arc<Altcha>, gate: Gate, success: &'static str) -> Self {
        Self {
            altcha: Arc::clone(altcha),
            gate,
            success,
            issued: AtomicU32::new(0),
            accepted: Arc::new(AtomicBool::new(false)),
        }
    }

    fn challenge(&self) -> Value {
        let issued = self.issued.fetch_add(1, Ordering::Relaxed);
        match (self.gate, issued) {
            (Gate::ForkFixtureFirst, 0) => fixture()["error_body"]["altcha_challenge"].clone(),
            (Gate::FirstSignatureBroken, 0) | (Gate::AlwaysBroken, _) => {
                let mut challenge = self.altcha.challenge(37);
                challenge["signature"] = json!("00".repeat(32));
                challenge
            }
            _ => self.altcha.challenge(37),
        }
    }
}

impl Respond for Gated {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let token = request
            .headers
            .get(CAPTCHA_TOKEN_HEADER)
            .and_then(|value| value.to_str().ok());
        let code = match token {
            None => "CAPTCHA_REQUIRED",
            Some(token) if self.altcha.verify(token) => {
                self.accepted.store(true, Ordering::Relaxed);
                return ResponseTemplate::new(200)
                    .set_body_raw(self.success.to_owned(), "application/json");
            }
            Some(_) => "INVALID_CAPTCHA",
        };
        ResponseTemplate::new(400).set_body_json(json!({
            "code": code,
            "message": code,
            "captcha_provider": "altcha",
            "altcha_challenge": self.challenge(),
        }))
    }
}

async fn gated_login(gate: Gate) -> (MockServer, Arc<Altcha>, Arc<AtomicBool>) {
    let server = MockServer::start().await;
    let altcha = Arc::new(Altcha::new(1000));
    let gated = Gated::new(&altcha, gate, LOGIN_OK);
    let accepted = Arc::clone(&gated.accepted);
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/login"))
        .respond_with(gated)
        .mount(&server)
        .await;
    (server, altcha, accepted)
}

/// The tokens sent, in order (`None` for a request without one), after checking that every
/// attempt sent the same body.
async fn tokens_sent(server: &MockServer) -> Vec<Option<String>> {
    let requests = server.received_requests().await.expect("recording is on");
    for request in &requests {
        assert_eq!(
            request.body, requests[0].body,
            "every attempt sends the same body"
        );
    }
    requests
        .iter()
        .map(|request| {
            request
                .headers
                .get(CAPTCHA_TOKEN_HEADER)
                .map(|value| value.to_str().expect("ascii").to_owned())
        })
        .collect()
}

#[test]
fn the_mock_checks_tokens_like_the_fork() {
    let fixture = fixture();
    let altcha = Altcha::new(1000);
    let token = fixture["token_with_time_12_5"].as_str().expect("token");
    let mut wrong_key = fixture.clone();
    let key = fixture["solution"]["derivedKey"].as_str().expect("key");
    wrong_key["solution"]["derivedKey"] = json!(format!("{}00", &key[..key.len() - 2]));
    let challenge = &fixture["error_body"]["altcha_challenge"];
    let forged = STANDARD
        .encode(json!({"challenge": challenge, "solution": wrong_key["solution"]}).to_string());

    assert!(!altcha.verify(&forged), "a wrong key is rejected");
    assert!(altcha.verify(token), "the fork's own token is accepted");
    assert!(!altcha.verify(token), "a token works once");
    assert!(
        !Altcha::new(2000).verify(fixture["token_without_time"].as_str().expect("token")),
        "a cheaper challenge than asked is rejected"
    );
}

#[tokio::test]
async fn login_solves_the_captcha_and_sends_the_same_request_again() {
    let (server, _, accepted) = gated_login(Gate::ForkFixtureFirst).await;

    let response = client(&server)
        .login(&login_request())
        .await
        .expect("login");

    assert!(matches!(response, LoginResponse::Ok(_)), "got {response:?}");
    assert!(accepted.load(Ordering::Relaxed));
    let tokens = tokens_sent(&server).await;
    assert_eq!(tokens.len(), 2);
    assert_eq!(tokens[0], None);
    assert!(tokens[1].is_some());
}

#[tokio::test]
async fn a_rejected_token_is_followed_by_the_fresh_challenge() {
    let (server, _, accepted) = gated_login(Gate::FirstSignatureBroken).await;

    let response = client(&server)
        .login(&login_request())
        .await
        .expect("login");

    assert!(matches!(response, LoginResponse::Ok(_)), "got {response:?}");
    assert!(accepted.load(Ordering::Relaxed));
    let tokens = tokens_sent(&server).await;
    assert_eq!(
        tokens.len(),
        3,
        "no token, the rejected one, the accepted one"
    );
    assert_ne!(tokens[1], tokens[2]);
}

#[tokio::test]
async fn gives_up_after_the_web_clients_number_of_solves() {
    let (server, _, accepted) = gated_login(Gate::AlwaysBroken).await;

    let err = client(&server)
        .login(&login_request())
        .await
        .expect_err("captcha");

    assert!(
        matches!(err, ApiError::CaptchaRequired { site_key: None }),
        "got {err:?}"
    );
    assert!(!accepted.load(Ordering::Relaxed));
    let tokens = tokens_sent(&server).await;
    assert_eq!(tokens.len(), 1 + MAX_SOLVES as usize);
    assert!(tokens[1..].iter().all(Option::is_some));
}

#[tokio::test]
async fn login_totp_solves_the_captcha_too() {
    let server = MockServer::start().await;
    let altcha = Arc::new(Altcha::new(1000));
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/login/mfa/totp"))
        .respond_with(Gated::new(&altcha, Gate::Fork, LOGIN_OK))
        .mount(&server)
        .await;

    let session = client(&server)
        .login_totp(&MfaTotpRequest {
            code: "123456".to_owned(),
            ticket: "fixture-mfa-ticket-0001".to_owned(),
        })
        .await
        .expect("login_totp");

    assert_eq!(session.token, "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0");
    assert_eq!(tokens_sent(&server).await.len(), 2);
}

/// Registration sits behind the fork's escalating captcha (#1349); the client solves it as
/// for a login and sends the same form again.
#[tokio::test]
async fn register_solves_the_captcha_too() {
    let server = MockServer::start().await;
    let altcha = Arc::new(Altcha::new(1000));
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/register"))
        .respond_with(Gated::new(
            &altcha,
            Gate::Fork,
            include_str!("../../../fixtures/rest/register_ok.json"),
        ))
        .mount(&server)
        .await;

    let outcome = client(&server)
        .register(&fluxer_proto::RegisterRequest {
            email: Some("ada@example.com".to_owned()),
            password: Some("correct horse battery staple".to_owned()),
            consent: true,
            ..fluxer_proto::RegisterRequest::default()
        })
        .await
        .expect("register");

    assert!(matches!(
        outcome,
        fluxer_api::RegisterOutcome::Answered(fluxer_proto::RegisterResponse::Ok(_))
    ));
    assert_eq!(tokens_sent(&server).await.len(), 2);
}

/// `POST /auth/recover` (#1350) sits behind the same `CaptchaMiddleware` as the login: the
/// challenge is solved and the same body (the recovery key and the new password) sent again.
#[tokio::test]
async fn recover_solves_the_captcha_too() {
    let server = MockServer::start().await;
    let altcha = Arc::new(Altcha::new(1000));
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/recover"))
        .respond_with(Gated::new(
            &altcha,
            Gate::Fork,
            include_str!("../../../fixtures/rest/recover_ok.json"),
        ))
        .mount(&server)
        .await;

    let outcome = client(&server)
        .recover_account(&fluxer_proto::RecoverAccountRequest {
            login: "charles".to_owned(),
            recovery_key: "RKQA-TEST-BBBB-CCCC-DDDD-EEEE-FFFF-0001".to_owned(),
            password: "correct horse battery staple".to_owned(),
        })
        .await
        .expect("recover");

    let fluxer_api::FormOutcome::Answered(answer) = outcome else {
        panic!("expected an answer, got {outcome:?}");
    };
    assert_eq!(
        answer.recovery_key,
        "RKQB-TEST-BBBB-CCCC-DDDD-EEEE-FFFF-0002"
    );
    assert_eq!(tokens_sent(&server).await.len(), 2);
}

/// The web app's interceptor sits under every request, so this client's does too.
#[tokio::test]
async fn any_request_is_covered() {
    let server = MockServer::start().await;
    let altcha = Arc::new(Altcha::new(1000));
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me"))
        .respond_with(Gated::new(&altcha, Gate::Fork, USER_ME))
        .mount(&server)
        .await;

    client(&server)
        .with_token(SecretString::from(
            "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0",
        ))
        .me()
        .await
        .expect("me");

    assert_eq!(tokens_sent(&server).await.len(), 2);
}

#[tokio::test]
async fn an_unknown_provider_is_not_retried() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/login"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "code": "CAPTCHA_REQUIRED",
            "message": "CAPTCHA_REQUIRED",
            "captcha_provider": "hcaptcha",
            "altcha_challenge": fixture()["error_body"]["altcha_challenge"],
        })))
        .expect(1)
        .mount(&server)
        .await;

    let err = client(&server)
        .login(&login_request())
        .await
        .expect_err("captcha");

    assert!(
        matches!(err, ApiError::CaptchaRequired { .. }),
        "got {err:?}"
    );
}

/// An `INVALID_CAPTCHA` without a challenge is still a captcha failure: the core must not
/// read the 400 as wrong credentials.
#[tokio::test]
async fn invalid_captcha_without_a_challenge_is_captcha_required() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/login"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "code": "INVALID_CAPTCHA",
            "message": "INVALID_CAPTCHA",
        })))
        .expect(1)
        .mount(&server)
        .await;

    let err = client(&server)
        .login(&login_request())
        .await
        .expect_err("captcha");

    assert!(
        matches!(err, ApiError::CaptchaRequired { site_key: None }),
        "got {err:?}"
    );
}

/// How long a solve takes at the fork's default cost (5000) and `max_counter` (1000): the
/// server's counter is uniform in 500..=1000, so 750 is the mean and 1000 the worst case
/// before cost escalation. A measurement, not a check: it does nothing unless `FLUXER_MEASURE=1`
/// (the CI's pass of the `#[ignore]`d tests ran it, unoptimised, for 89 s). Run with
/// `FLUXER_MEASURE=1 cargo test --release -p fluxer-api --test captcha -- --ignored --nocapture`.
#[test]
#[ignore = "timing; run in release mode with FLUXER_MEASURE=1"]
fn solve_time_at_the_default_cost() {
    if std::env::var_os("FLUXER_MEASURE").is_none() {
        println!("FLUXER_MEASURE is not set: skipped");
        return;
    }
    let altcha = Altcha::new(5000);
    // What the client uses: the CPU count, at most the web app's 8 workers.
    let threads = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .min(8);
    for counter in [500, 750, 1000] {
        let challenge = AltchaChallenge::from_value(&altcha.challenge(counter)).expect("parse");
        for threads in [1, threads] {
            let start = Instant::now();
            let solution = captcha::solve(
                &challenge,
                Instant::now() + Duration::from_secs(120),
                &AtomicBool::new(false),
                threads,
            )
            .expect("solved");
            assert_eq!(solution.counter, counter);
            println!(
                "counter {counter}, {threads} thread(s): {:?}",
                start.elapsed()
            );
        }
    }
}
