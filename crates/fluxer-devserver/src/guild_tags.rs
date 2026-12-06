//! Community tags (#1530): a server that has them and says so (`features.guild_tags`,
//! `guild_tags` in READY's `gateway_features`), the fork's routes and the `tag` keys of its
//! contract (`fixtures/guild_tags/README.md`, vendored from the fork).
//!
//! What the scenario's `[guild_tags]` table names (`file`, a JSON file under `fixtures/`):
//! `{"tags": {guild: GuildTag}, "guilds": {guild: {"name", "icon"}}, "wearing": {user: guild},
//! "manage": [guild]}`. Every JSON the server sends (REST answers, gateway dispatches, READY)
//! passes [`GuildTags::decorate`]: a user object of a wearer gets `tag` (the community's current
//! text and badge), anyone else's loses it (absent = none), the signed-in user's own object
//! always has the key (`null` when none), and a guild object gets its `tag` (`null` when none).
//! The routes:
//!
//! - `PUT /guilds/{g}/tag` (`manage` guilds only, else 403): checks the text with the client's
//!   copy of the rule, stores the tag, answers it and dispatches `GUILD_TAG_UPDATE`;
//! - `DELETE /guilds/{g}/tag`: 204, and `GUILD_TAG_UPDATE` with `tag: null`;
//! - `PUT /users/@me/guild-tag` `{guild_id | null}`: 404 for a guild the user is not in (not in
//!   `manage` nor worn by them in the file: the member guilds are `tags`' keys of `guilds`
//!   entries flagged `member`), 400 for one without a tag; answers `{tag}` and dispatches
//!   `USER_UPDATE`;
//! - `GET /users/@me/guild-tag`, `GET /guild-tags/{g}` (404 `UNKNOWN_GUILD` without a tag).
//!
//! The hide bit (8) is the guilds' `nameplate_flags`, set by `[cosmetics.personal.nameplate_flags]`
//! and the Moderation PATCH (masks 8, 9, 12, 13 are taken); the server strips nothing.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{Path as UrlPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use fluxer_proto::Snowflake;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Error;
use crate::chat::Refused;
use crate::http::{authorize_persona, refused};
use crate::scenario::{Broadcast, World, read_json};

/// The capability's name, in discovery and READY.
pub(crate) const GUILD_TAGS: &str = "guild_tags";

/// `[guild_tags]` of a scenario.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GuildTagsConfig {
    /// The JSON file under `fixtures/` (see the module).
    file: String,
}

/// A community of the file.
#[derive(Clone, Debug, Deserialize)]
struct GuildEntry {
    name: String,
    #[serde(default)]
    icon: Option<String>,
    /// The signed-in user is a member.
    #[serde(default)]
    member: bool,
}

#[derive(Clone, Debug, Deserialize)]
struct TagsFile {
    #[serde(default)]
    tags: HashMap<Snowflake, Value>,
    #[serde(default)]
    guilds: HashMap<Snowflake, GuildEntry>,
    #[serde(default)]
    wearing: HashMap<Snowflake, Snowflake>,
    #[serde(default)]
    manage: HashSet<Snowflake>,
}

#[derive(Debug)]
struct TagState {
    tags: HashMap<Snowflake, Value>,
    wearing: HashMap<Snowflake, Snowflake>,
}

/// The community tags of a world (see the module).
#[derive(Debug)]
pub(crate) struct GuildTags {
    state: Mutex<TagState>,
    guilds: HashMap<Snowflake, GuildEntry>,
    manage: HashSet<Snowflake>,
    /// The signed-in user (the first persona).
    me: Snowflake,
}

/// Reads `[guild_tags]`.
pub(crate) fn load(
    fixtures_dir: &Path,
    config: Option<&GuildTagsConfig>,
    me: Snowflake,
) -> Result<Option<Arc<GuildTags>>, Error> {
    let Some(config) = config else {
        return Ok(None);
    };
    let path = fixtures_dir.join(&config.file);
    let value = read_json(&path)?;
    let file: TagsFile = serde_json::from_value(value).map_err(|error| Error::Fixture {
        path,
        reason: error.to_string(),
    })?;
    Ok(Some(Arc::new(GuildTags {
        state: Mutex::new(TagState {
            tags: file.tags,
            wearing: file.wearing,
        }),
        guilds: file.guilds,
        manage: file.manage,
        me,
    })))
}

/// `features.guild_tags` and `guild_tags` in READY's `gateway_features`.
pub(crate) fn announce(well_known: &mut Value, ready: &mut Value) {
    well_known["features"][GUILD_TAGS] = json!(true);
    announce_in_ready(ready);
}

/// The READY half of [`announce`].
pub(crate) fn announce_in_ready(ready: &mut Value) {
    let Some(ready) = ready.as_object_mut() else {
        return;
    };
    let mut features: Vec<Value> = ready
        .get("gateway_features")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !features.iter().any(|known| known == GUILD_TAGS) {
        features.push(json!(GUILD_TAGS));
    }
    ready.insert("gateway_features".to_owned(), Value::Array(features));
}

fn id_of(value: Option<&Value>) -> Option<Snowflake> {
    value?.as_str()?.parse().ok()
}

impl GuildTags {
    fn lock(&self) -> std::sync::MutexGuard<'_, TagState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The `tag` of a user wearing `guild`'s: its current text and badge.
    fn user_tag(state: &TagState, guild: Snowflake) -> Option<Value> {
        let tag = state.tags.get(&guild)?;
        Some(json!({
            "guild_id": guild.to_string(),
            "text": tag["text"],
            "badge": tag.get("badge").cloned().unwrap_or(Value::Null),
        }))
    }

    /// Writes the contract's `tag` keys into `value` (see the module).
    pub(crate) fn decorate(&self, value: &mut Value) {
        let state = self.lock();
        self.walk(&state, value);
    }

    fn walk(&self, state: &TagState, value: &mut Value) {
        match value {
            Value::Object(object) => {
                let id = id_of(object.get("id"));
                if object.contains_key("username")
                    && object.contains_key("discriminator")
                    && let Some(id) = id
                {
                    let tag = state
                        .wearing
                        .get(&id)
                        .and_then(|guild| Self::user_tag(state, *guild));
                    match (tag, id == self.me) {
                        (Some(tag), _) => {
                            object.insert("tag".to_owned(), tag);
                        }
                        (None, true) => {
                            object.insert("tag".to_owned(), Value::Null);
                        }
                        (None, false) => {
                            object.remove("tag");
                        }
                    }
                } else if object.contains_key("owner_id")
                    && let Some(id) = id
                {
                    object.insert(
                        "tag".to_owned(),
                        state.tags.get(&id).cloned().unwrap_or(Value::Null),
                    );
                }
                for child in object.values_mut() {
                    self.walk(state, child);
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.walk(state, item);
                }
            }
            _ => {}
        }
    }

    fn member(&self, guild: Snowflake) -> bool {
        self.manage.contains(&guild) || self.guilds.get(&guild).is_some_and(|entry| entry.member)
    }
}

fn tags(world: &World) -> Option<&Arc<GuildTags>> {
    world.guild_tags.as_ref()
}

#[expect(
    clippy::result_large_err,
    reason = "the error is the HTTP response to send"
)]
fn caller(world: &World, headers: &HeaderMap) -> Result<Snowflake, Response> {
    let persona = authorize_persona(world, headers)?;
    Ok(world.persona(persona).user_id)
}

fn unknown_guild() -> Refused {
    Refused::new(404, "UNKNOWN_GUILD", "Unknown guild")
}

fn path_guild(raw: &str) -> Result<Snowflake, Refused> {
    raw.parse().map_err(|_| unknown_guild())
}

fn broadcast(world: &World, t: &str, d: Value) {
    let _ = world.dispatches.send(Broadcast {
        t: t.to_owned(),
        d,
        to: None,
        persona: None,
    });
}

/// The routes.
pub(crate) fn routes() -> Router<Arc<World>> {
    Router::new()
        .route(
            "/api/v1/guilds/{guild}/tag",
            put(set_tag).delete(remove_tag),
        )
        .route("/api/v1/users/@me/guild-tag", put(wear).get(worn))
        .route("/api/v1/guild-tags/{guild}", get(card))
}

/// The badge a set request names, as the guild's tag carries it.
fn badge_of(value: Option<&Value>) -> Result<Value, Refused> {
    let Some(badge) = value.filter(|badge| !badge.is_null()) else {
        return Ok(Value::Null);
    };
    let object = badge
        .as_object()
        .ok_or_else(|| Refused::form("badge", "INVALID_FORMAT"))?;
    match (object.get("emoji_id"), object.get("emoji_name")) {
        (Some(_), Some(_)) => Err(Refused::form("badge", "INVALID_FORMAT")),
        (Some(id), None) => Ok(json!({"emoji_id": id, "emoji_name": "badge", "animated": false})),
        (None, Some(name)) => {
            if name
                .as_str()
                .is_some_and(fluxer_proto::models::is_plausible_emoji)
            {
                Ok(json!({"emoji_name": name}))
            } else {
                Err(Refused::form(
                    "badge.emoji_name",
                    "NOT_A_VALID_UNICODE_EMOJI",
                ))
            }
        }
        (None, None) => Ok(Value::Null),
    }
}

async fn set_tag(
    State(world): State<Arc<World>>,
    UrlPath(guild): UrlPath<String>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    if let Err(response) = caller(&world, &headers) {
        return response;
    }
    let Some(tags) = tags(&world) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let result = (|| -> Result<Value, Refused> {
        let guild = path_guild(&guild)?;
        if !tags.member(guild) {
            return Err(unknown_guild());
        }
        if !tags.manage.contains(&guild) {
            return Err(Refused::new(
                403,
                "MISSING_PERMISSIONS",
                "Missing permissions",
            ));
        }
        let body: Value =
            serde_json::from_slice(&bytes).map_err(|_| Refused::form("text", "INVALID_FORMAT"))?;
        let text = body["text"]
            .as_str()
            .filter(|text| fluxer_proto::models::check_tag_text(text).is_ok())
            .ok_or_else(|| Refused::form("text", "INVALID_FORMAT"))?;
        let badge = badge_of(body.get("badge"))?;
        let mut tag = json!({"text": text, "badge": badge});
        if let Some(code) = body["invite_code"].as_str() {
            tag["invite_code"] = json!(code);
        }
        tags.lock().tags.insert(guild, tag.clone());
        broadcast(
            &world,
            "GUILD_TAG_UPDATE",
            json!({"guild_id": guild.to_string(), "tag": {"text": tag["text"], "badge": tag["badge"]}}),
        );
        Ok(tag)
    })();
    match result {
        Ok(tag) => Json(tag).into_response(),
        Err(refusal) => refused(refusal),
    }
}

async fn remove_tag(
    State(world): State<Arc<World>>,
    UrlPath(guild): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = caller(&world, &headers) {
        return response;
    }
    let Some(tags) = tags(&world) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let guild = match path_guild(&guild) {
        Ok(guild) => guild,
        Err(refusal) => return refused(refusal),
    };
    if !tags.manage.contains(&guild) {
        return refused(Refused::new(
            403,
            "MISSING_PERMISSIONS",
            "Missing permissions",
        ));
    }
    tags.lock().tags.remove(&guild);
    broadcast(
        &world,
        "GUILD_TAG_UPDATE",
        json!({"guild_id": guild.to_string(), "tag": null}),
    );
    StatusCode::NO_CONTENT.into_response()
}

async fn wear(State(world): State<Arc<World>>, headers: HeaderMap, bytes: Bytes) -> Response {
    let user = match caller(&world, &headers) {
        Ok(user) => user,
        Err(response) => return response,
    };
    let Some(tags) = tags(&world) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let result = match body.get("guild_id") {
        Some(Value::Null) => {
            tags.lock().wearing.remove(&user);
            Ok(Value::Null)
        }
        Some(raw) => match id_of(Some(raw)) {
            Some(guild) if tags.member(guild) => {
                let mut state = tags.lock();
                match GuildTags::user_tag(&state, guild) {
                    Some(tag) => {
                        state.wearing.insert(user, guild);
                        Ok(tag)
                    }
                    None => Err(Refused::form("guild_id", "INVALID_FORMAT")),
                }
            }
            _ => Err(unknown_guild()),
        },
        None => Err(Refused::form("guild_id", "INVALID_FORMAT")),
    };
    match result {
        Ok(tag) => {
            if user == tags.me {
                let mut me = world.me.clone();
                tags.decorate(&mut me);
                broadcast(&world, "USER_UPDATE", me);
            }
            Json(json!({"tag": tag})).into_response()
        }
        Err(refusal) => refused(refusal),
    }
}

async fn worn(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
    let user = match caller(&world, &headers) {
        Ok(user) => user,
        Err(response) => return response,
    };
    let Some(tags) = tags(&world) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let state = tags.lock();
    let tag = state
        .wearing
        .get(&user)
        .and_then(|guild| GuildTags::user_tag(&state, *guild))
        .unwrap_or(Value::Null);
    Json(json!({"tag": tag})).into_response()
}

async fn card(
    State(world): State<Arc<World>>,
    UrlPath(guild): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = caller(&world, &headers) {
        return response;
    }
    let Some(tags) = tags(&world) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(guild) = path_guild(&guild) else {
        return refused(unknown_guild());
    };
    let state = tags.lock();
    let (Some(tag), Some(entry)) = (state.tags.get(&guild), tags.guilds.get(&guild)) else {
        return refused(unknown_guild());
    };
    let mut card = json!({
        "guild_id": guild.to_string(),
        "name": entry.name,
        "icon": entry.icon,
        "tag": {"text": tag["text"], "badge": tag.get("badge").cloned().unwrap_or(Value::Null)},
    });
    if let Some(code) = tag.get("invite_code").filter(|code| code.is_string()) {
        card["invite_code"] = code.clone();
    }
    Json(card).into_response()
}

/// Rewrites a JSON answer with the contract's `tag` keys ([`GuildTags::decorate`]).
pub(crate) async fn decorate_answers(
    State(world): State<Arc<World>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let response = next.run(request).await;
    let Some(tags) = world.guild_tags.clone() else {
        return response;
    };
    let json = response
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|kind| kind.starts_with("application/json"));
    if !json {
        return response;
    }
    let (parts, body) = response.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, 64 * 1024 * 1024).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Ok(mut value) = serde_json::from_slice::<Value>(&bytes) else {
        return Response::from_parts(parts, axum::body::Body::from(bytes));
    };
    tags.decorate(&mut value);
    let bytes = serde_json::to_vec(&value).unwrap_or_default();
    let mut parts = parts;
    parts.headers.remove(axum::http::header::CONTENT_LENGTH);
    Response::from_parts(parts, axum::body::Body::from(bytes))
}
