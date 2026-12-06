//! `POST /api/v1/auth/register` (#1349) and the scenario's `[registration]` table: the
//! instance's registration settings in the discovery document, and how a form is answered.
//!
//! ```toml
//! [registration]
//! mode = "open"                          # "open" (default), "approval" or "closed"
//! # admin_registration_urls_enabled = true
//! # registration_url_codes = ["…"]      # admin registration link codes a closed instance takes
//! # collect_date_of_birth = false         # `app_public.registration.collect_date_of_birth`
//! # refuse = "errors/register_invalid.json"  # every form is refused with this 400 body
//! ```
//!
//! As on the fork's server (`AuthRegistration.ts`): a closed instance answers 403
//! `REGISTRATION_CLOSED` (`errors/registration_closed.json`), unless the form carries one of
//! `registration_url_codes` as `registration_url_code` (an admin's registration link, #1550:
//! signed in as the open instance does) while `admin_registration_urls_enabled`; any other
//! code is a 400 `REGISTRATION_URL_INVALID` (`errors/registration_url_invalid.json`). An
//! `approval` one
//! `rest/register_pending.json`, an open one signs the form in as the demo user (the login's
//! answer, with `entry: null`). A body that is not a JSON object is a 400 `INVALID_FORM_BODY`.

use std::path::Path;
use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use fluxer_proto::RegisterResponse;
use fluxer_proto::errors::{ApiErrorBody, INVALID_FORM_BODY};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Error;
use crate::http::invalid_form_body;
use crate::scenario::World;

/// `[registration]` of a scenario.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RegistrationConfig {
    #[serde(default)]
    pub(crate) mode: Mode,
    #[serde(default = "default_admin_urls")]
    pub(crate) admin_registration_urls_enabled: bool,
    /// The codes of the admin registration links the instance has issued (#1550).
    #[serde(default)]
    pub(crate) registration_url_codes: Vec<String>,
    #[serde(default)]
    pub(crate) collect_date_of_birth: bool,
    /// A file under `fixtures/` holding the 400 `INVALID_FORM_BODY` body every form gets.
    #[serde(default)]
    pub(crate) refuse: Option<String>,
}

fn default_admin_urls() -> bool {
    true
}

/// `registration.mode` (`RegistrationModes`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Mode {
    #[default]
    Open,
    Approval,
    Closed,
}

impl Mode {
    fn wire(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Approval => "approval",
            Self::Closed => "closed",
        }
    }
}

/// How the server answers a registration, fixed when it starts.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    /// Signed in as the demo user.
    Accept,
    /// `rest/register_pending.json`.
    Pending(Value),
    /// 403 with `errors/registration_closed.json`, unless the form brings one of `codes` (the
    /// admin registration links, when they are enabled); another code is answered 400 with
    /// `invalid` (`errors/registration_url_invalid.json`).
    Closed {
        body: Value,
        codes: Vec<String>,
        invalid: Value,
    },
    /// 400 with the scenario's `refuse` body.
    Refuse(Value),
}

impl Answer {
    /// The answer of `config` (an open instance without one), with its fixtures read and
    /// checked; `config` is also written into `well_known`.
    pub(crate) fn load(
        fixtures_dir: &Path,
        config: Option<&RegistrationConfig>,
        well_known: &mut Value,
    ) -> Result<Self, Error> {
        let Some(config) = config else {
            return Ok(Self::Accept);
        };
        well_known["registration"] = json!({
            "mode": config.mode.wire(),
            "admin_registration_urls_enabled": config.admin_registration_urls_enabled,
        });
        well_known["app_public"]["registration"]["collect_date_of_birth"] =
            json!(config.collect_date_of_birth);
        if let Some(refuse) = &config.refuse {
            let path = fixtures_dir.join(refuse);
            let body = crate::scenario::read_json(&path)?;
            let parsed: ApiErrorBody =
                serde_json::from_value(body.clone()).map_err(|error| Error::Fixture {
                    path: path.clone(),
                    reason: format!("not an API error body: {error}"),
                })?;
            if parsed.code != INVALID_FORM_BODY || parsed.errors.is_empty() {
                return Err(Error::Fixture {
                    path,
                    reason: "`refuse` must be an INVALID_FORM_BODY naming fields".to_owned(),
                });
            }
            return Ok(Self::Refuse(body));
        }
        Ok(match config.mode {
            Mode::Open => Self::Accept,
            Mode::Approval => {
                let path = fixtures_dir.join("rest/register_pending.json");
                let body = crate::scenario::read_json(&path)?;
                check::<RegisterResponse>(&path, &body)?;
                Self::Pending(body)
            }
            Mode::Closed => {
                let path = fixtures_dir.join("errors/registration_closed.json");
                let body = crate::scenario::read_json(&path)?;
                check::<ApiErrorBody>(&path, &body)?;
                let path = fixtures_dir.join("errors/registration_url_invalid.json");
                let invalid = crate::scenario::read_json(&path)?;
                check::<ApiErrorBody>(&path, &invalid)?;
                let codes = if config.admin_registration_urls_enabled {
                    config.registration_url_codes.clone()
                } else {
                    Vec::new()
                };
                Self::Closed {
                    body,
                    codes,
                    invalid,
                }
            }
        })
    }
}

fn check<T: serde::de::DeserializeOwned>(path: &Path, body: &Value) -> Result<(), Error> {
    serde_json::from_value::<T>(body.clone())
        .map(|_| ())
        .map_err(|error| Error::Fixture {
            path: path.to_path_buf(),
            reason: error.to_string(),
        })
}

/// `POST /api/v1/auth/register`.
pub(crate) async fn register(State(world): State<Arc<World>>, body: Bytes) -> Response {
    let Some(form) = serde_json::from_slice::<Value>(&body)
        .ok()
        .filter(Value::is_object)
    else {
        return invalid_form_body("Input Validation Error");
    };
    let accept = || {
        let mut answer = world.login_answer(crate::personas::PersonaId::FIRST);
        answer["entry"] = Value::Null;
        Json(answer).into_response()
    };
    match &world.registration {
        Answer::Accept => accept(),
        Answer::Pending(body) => Json(body.clone()).into_response(),
        Answer::Closed {
            body,
            codes,
            invalid,
        } => match form.get("registration_url_code").and_then(Value::as_str) {
            Some(code) if codes.iter().any(|known| known == code.trim()) => accept(),
            Some(_) => (StatusCode::BAD_REQUEST, Json(invalid.clone())).into_response(),
            None => (StatusCode::FORBIDDEN, Json(body.clone())).into_response(),
        },
        Answer::Refuse(body) => (StatusCode::BAD_REQUEST, Json(body.clone())).into_response(),
    }
}
