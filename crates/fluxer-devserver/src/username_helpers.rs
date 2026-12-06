//! The registration form's username helpers (#1351): `POST /api/v1/auth/username-suggestions`
//! and `GET /api/v1/auth/username-availability`; and the username change's tag check (#1093):
//! `GET /api/v1/users/check-tag?username=&discriminator=`, taken when a user of the scenario
//! (the signed-in one too) has that name (without regard to case) and tag.
//!
//! As the fork's server (`AuthController.ts`): the suggestions are made from the display name
//! (here one: its letters and digits in lower case, other runs as one underscore, cut to 32,
//! and none for a name without any); the availability is answered only on an instance where
//! people sign in with a username (`[recovery] account_identity = "username"`, where usernames
//! are unique), else 400 `USERNAME_AVAILABILITY_UNAVAILABLE`. A username is taken when any
//! user of the scenario (the signed-in one too) or `[profile] taken_usernames` holds it,
//! compared without regard to case. No captcha, no rate limit.

use std::collections::HashMap;
use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::chat::Refused;
use crate::scenario::World;

/// The suggestion made from `global_name`, if it has a letter or a digit.
fn suggestion(global_name: &str) -> Option<String> {
    let mut name = String::new();
    for character in global_name.trim().chars() {
        if character.is_ascii_alphanumeric() {
            name.push(character.to_ascii_lowercase());
        } else if !name.is_empty() && !name.ends_with('_') {
            name.push('_');
        }
    }
    let name: String = name.trim_end_matches('_').chars().take(32).collect();
    (!name.is_empty()).then_some(name)
}

/// `POST /api/v1/auth/username-suggestions`.
pub(crate) async fn suggestions(bytes: Bytes) -> Response {
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let Some(global_name) = body["global_name"].as_str() else {
        return crate::http::refused(Refused::form_message(
            "global_name",
            "INVALID_FORM_BODY",
            "Required.",
        ));
    };
    let suggestions: Vec<String> = suggestion(global_name).into_iter().collect();
    Json(json!({ "suggestions": suggestions })).into_response()
}

/// `GET /api/v1/auth/username-availability?username=`.
pub(crate) async fn availability(
    State(world): State<Arc<World>>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if !world.recovery.username_sign_in() {
        return crate::http::refused(Refused::new(
            400,
            "USERNAME_AVAILABILITY_UNAVAILABLE",
            "Username availability is only available on instances with unique usernames.",
        ));
    }
    let username = query
        .get("username")
        .map(|name| name.trim())
        .unwrap_or_default();
    if username.is_empty() {
        return crate::http::refused(Refused::form_message(
            "username",
            "INVALID_FORM_BODY",
            "Required.",
        ));
    }
    let mine = world.me["username"]
        .as_str()
        .is_some_and(|me| me.eq_ignore_ascii_case(username));
    let available = !mine && !world.username_taken(username);
    Json(json!({ "available": available })).into_response()
}

/// Whether a user of `world` holds `username#discriminator`.
pub(crate) fn tag_taken(world: &World, username: &str, discriminator: &str) -> bool {
    world
        .users
        .values()
        .chain(std::iter::once(&world.me))
        .any(|user| {
            user["username"]
                .as_str()
                .is_some_and(|name| name.eq_ignore_ascii_case(username))
                && user["discriminator"].as_str() == Some(discriminator)
        })
}

/// `GET /api/v1/users/check-tag?username=&discriminator=`.
pub(crate) async fn check_tag(
    State(world): State<Arc<World>>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let (Some(username), Some(discriminator)) = (query.get("username"), query.get("discriminator"))
    else {
        return crate::http::refused(Refused::form_message(
            "username",
            "INVALID_FORM_BODY",
            "Required.",
        ));
    };
    Json(json!({ "taken": tag_taken(&world, username.trim(), discriminator) })).into_response()
}

#[cfg(test)]
mod tests {
    use super::suggestion;

    #[test]
    fn suggestions_are_made_from_the_display_name() {
        assert_eq!(suggestion("Charlie D.").as_deref(), Some("charlie_d"));
        assert_eq!(suggestion("  Ada  ").as_deref(), Some("ada"));
        assert_eq!(suggestion("¡¿!"), None);
        assert_eq!(suggestion(&"x".repeat(40)).map(|name| name.len()), Some(32));
    }
}
