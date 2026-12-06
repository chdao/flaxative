//! "Import Discord template" on the devserver (#1533), so the flow runs end to end without
//! leaving the machine:
//!
//! - `GET /_templates/{code}`: the devserver's stand-in for the template address
//!   (`--devserver` points the client's lookup here, [`TEMPLATE_PATH`]). Codes:
//!   `flaxdemo` serves `fixtures/templates/study_group.json`; `flaxhostile` a generated
//!   hostile document ([`hostile_template`]); `flaxpartial` and `flaxrefused` the demo with
//!   another source name, which `POST /guilds` builds only in part, or refuses;
//!   `flaxdanger` the demo with powerful permissions for everyone ([`dangerous_template`]);
//!   `flaxhuge` a body past the client's 4 MiB cap; `flaxslow` a 429 with `Retry-After: 30`;
//!   `flaxbroken` a 200 that is not JSON; `flaxmoved` a 302 to another address (which no
//!   client may follow); `flaxdown` a 503. Anything else is the 404 of an unknown template.
//! - `POST /guilds` with a `template` ([`World::template_structure`]): the server's
//!   `buildTemplateEntities`, as far as the client can see it: the same checks (list limits,
//!   name lengths, repeated ids refuse the whole template), `@everyone` from the role named so
//!   or with id `0`, the other roles in order, the channel types the server keeps (stage as
//!   voice), parents only on categories, role overwrites only, the system channel, and a
//!   `general` when no text channel came.

use std::collections::{HashMap, HashSet};

use axum::Router;
use axum::extract::Path;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use fluxer_proto::Snowflake;
use serde_json::{Value, json};

use crate::chat::Refused;
use crate::scenario::Mutable;

/// Where the devserver serves template documents.
pub const TEMPLATE_PATH: &str = "/_templates/";

/// The demo template.
const STUDY_GROUP: &str = include_str!("../../../fixtures/templates/study_group.json");

/// The source name `POST /guilds` builds only in part (`flaxpartial`).
pub const PARTIAL_NAME: &str = "Partly built by the devserver";
/// The source name `POST /guilds` refuses (`flaxrefused`).
pub const REFUSED_NAME: &str = "Refused by the devserver";

/// The routes of the template address.
pub(crate) fn router() -> Router {
    Router::new().route("/_templates/{code}", get(template))
}

async fn template(Path(code): Path<String>) -> Response {
    match code.as_str() {
        "flaxdemo" => json_body(STUDY_GROUP.to_owned()),
        "flaxpartial" => json_body(renamed(PARTIAL_NAME)),
        "flaxrefused" => json_body(renamed(REFUSED_NAME)),
        "flaxdanger" => json_body(dangerous_template().to_string()),
        "flaxhostile" => json_body(hostile_template().to_string()),
        "flaxhuge" => {
            let padding = "x".repeat(5 * 1024 * 1024);
            json_body(format!("{{\"padding\":\"{padding}\"}}"))
        }
        "flaxslow" => {
            let mut response = (
                StatusCode::TOO_MANY_REQUESTS,
                [(header::CONTENT_TYPE, "application/json")],
                r#"{"message":"You are being rate limited.","retry_after":30,"global":false}"#,
            )
                .into_response();
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("30"));
            response
        }
        "flaxbroken" => (StatusCode::OK, "<html>not a template</html>").into_response(),
        "flaxmoved" => (
            StatusCode::FOUND,
            [(header::LOCATION, "http://127.0.0.1:9/elsewhere")],
        )
            .into_response(),
        "flaxdown" => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        _ => (
            StatusCode::NOT_FOUND,
            [(header::CONTENT_TYPE, "application/json")],
            r#"{"message":"Unknown Guild Template","code":10057}"#,
        )
            .into_response(),
    }
}

fn json_body(body: String) -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        body,
    )
        .into_response()
}

/// The demo template with another source name.
fn renamed(name: &str) -> String {
    let mut document: Value = serde_json::from_str(STUDY_GROUP).expect("the fixture parses");
    document["serialized_source_guild"]["name"] = json!(name);
    document.to_string()
}

/// The demo template made unsafe (`flaxdanger`): `@everyone` may administer and manage roles,
/// may ban in #welcome through its overwrite, and Moderator is an administrator.
#[must_use]
pub fn dangerous_template() -> Value {
    let mut document: Value = serde_json::from_str(STUDY_GROUP).expect("the fixture parses");
    let source = &mut document["serialized_source_guild"];
    source["name"] = json!("Open house");
    let everyone: u64 = source["roles"][0]["permissions"]
        .as_str()
        .and_then(|bits| bits.parse().ok())
        .unwrap_or(0);
    source["roles"][0]["permissions"] = json!((everyone | (1 << 3) | (1 << 28)).to_string());
    source["roles"][3]["permissions"] = json!((1_u64 << 3).to_string());
    source["channels"][1]["permission_overwrites"][0]["allow"] = json!((1_u64 << 2).to_string());
    document["code"] = json!("flaxdanger");
    document["name"] = json!("Open house");
    document
}

/// A hostile template: 3,000 channels (most of them past the limit) with names of 200
/// characters, unknown and wrong types, parents that point at each other or nowhere, ids
/// repeated or not ids at all, roles past the limit with permissions of every bit, and
/// overwrites by the thousand.
#[must_use]
pub fn hostile_template() -> Value {
    let long = "\u{1F600}".repeat(200);
    let mut channels = Vec::new();
    for index in 0..3000_u64 {
        let kind = match index % 7 {
            0 => json!(4),
            1 => json!(0),
            2 => json!(2),
            3 => json!(99),
            4 => json!("text"),
            5 => json!(13),
            _ => json!(15),
        };
        channels.push(json!({
            "id": if index % 101 == 0 { json!(1) } else { json!(index) },
            "type": kind,
            "name": if index % 3 == 0 { json!(long) } else { json!(format!("c{index}")) },
            "topic": if index % 5 == 0 { json!(long.repeat(2)) } else { json!(null) },
            "position": if index % 11 == 0 { json!(-5) } else { json!(i64::MAX) },
            // A parent cycle: each channel names the next one, the last the first.
            "parent_id": (index + 1) % 3000,
            "rate_limit_per_user": 1_000_000,
            "permission_overwrites": (0..(if index == 1 { 600 } else { 3 }))
                .map(|role: u64| json!({"id": role, "type": role % 3, "allow": "18446744073709551615", "deny": "x"}))
                .collect::<Vec<_>>(),
        }));
    }
    channels.push(json!("not a channel"));
    channels.push(json!({"id": "abc", "type": 0}));
    let mut roles =
        vec![json!({"id": 0, "name": "@everyone", "permissions": "18446744073709551615"})];
    for index in 1..400_u64 {
        roles.push(json!({
            "id": index,
            "name": if index % 2 == 0 { json!(long) } else { json!(null) },
            "color": if index % 3 == 0 { json!(-1) } else { json!(0x1_000_000) },
            "permissions": "99999999999999999999999",
            "hoist": "yes",
        }));
    }
    roles.push(json!({"id": 5, "name": "repeated id"}));
    json!({
        "code": "flaxhostile",
        "name": long,
        "serialized_source_guild": {
            "name": long,
            "system_channel_id": "not an id",
            "roles": roles,
            "channels": channels,
        },
    })
}

/// What a template builds in a new community: its channels and roles (as `GUILD_CREATE`
/// carries them) and its system channel.
pub(crate) struct Built {
    pub(crate) channels: Vec<Value>,
    pub(crate) roles: Vec<Value>,
    pub(crate) everyone_permissions: Option<String>,
    pub(crate) system_channel: Snowflake,
    /// Every channel id made, for the world's channel list.
    pub(crate) channel_ids: Vec<Snowflake>,
}

const MAX_CHANNELS: usize = 500;
const MAX_ROLES: usize = 250;
const NAME_MAX: usize = 100;

fn invalid() -> Refused {
    Refused::new(400, "GUILD_TEMPLATE_INVALID", "The template is invalid.")
}

fn key(value: &Value) -> Option<String> {
    match value {
        Value::Number(number) => number.as_u64().map(|id| id.to_string()),
        Value::String(id) if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) => {
            Some(id.clone())
        }
        _ => None,
    }
}

fn name_ok(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(name) => name.encode_utf16().count() <= NAME_MAX,
        _ => false,
    }
}

fn bits(value: &Value) -> Result<String, Refused> {
    match value {
        Value::Null => Ok("0".to_owned()),
        Value::Number(number) => number.as_u64().map(|n| n.to_string()).ok_or_else(invalid),
        Value::String(bits) => bits
            .parse::<u64>()
            .map(|n| n.to_string())
            .map_err(|_| invalid()),
        _ => Err(invalid()),
    }
}

/// `buildTemplateEntities` of `template` for the guild `guild`, with ids from `new_id`.
///
/// # Errors
///
/// `GUILD_TEMPLATE_INVALID` (400) for what the server's schema or checks refuse, and for the
/// [`REFUSED_NAME`] test template.
pub(crate) fn build(
    guild: Snowflake,
    template: &Value,
    mutable: &mut Mutable,
    new_id: fn(&mut Mutable) -> Snowflake,
) -> Result<Built, Refused> {
    let source_name = template["name"].as_str().ok_or_else(invalid)?;
    if source_name == REFUSED_NAME {
        return Err(invalid());
    }
    let (Some(roles), Some(channels)) = (
        template["roles"].as_array(),
        template["channels"].as_array(),
    ) else {
        return Err(invalid());
    };
    if roles.len() > MAX_ROLES || channels.len() > MAX_CHANNELS {
        return Err(invalid());
    }
    // Roles: `@everyone` is the guild's id; the others get new ids, in order.
    let everyone = roles
        .iter()
        .find(|role| role["name"] == "@everyone")
        .or_else(|| {
            roles
                .iter()
                .find(|role| key(&role["id"]).as_deref() == Some("0"))
        });
    let everyone_key = everyone.and_then(|role| key(&role["id"]));
    let mut role_ids: HashMap<String, Snowflake> = HashMap::new();
    role_ids.insert("0".to_owned(), guild);
    if let Some(everyone_key) = &everyone_key {
        role_ids.insert(everyone_key.clone(), guild);
    }
    let mut seen = HashSet::new();
    let mut built_roles = Vec::new();
    let mut position = 1;
    for role in roles {
        let role_key = key(&role["id"]).ok_or_else(invalid)?;
        if !seen.insert(role_key.clone()) || !name_ok(&role["name"]) {
            return Err(invalid());
        }
        let permissions = bits(&role["permissions"])?;
        if Some(&role_key) == everyone_key.as_ref() || role_key == "0" {
            continue;
        }
        let id = new_id(mutable);
        role_ids.insert(role_key, id);
        let name = role["name"]
            .as_str()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or("new role");
        built_roles.push(json!({
            "id": id.to_string(),
            "name": name,
            "color": role["color"].as_u64().unwrap_or(0),
            "position": position,
            "hoist_position": null,
            "permissions": permissions,
            "hoist": role["hoist"] == true,
            "mentionable": role["mentionable"] == true,
            "icon": null,
            "unicode_emoji": role["unicode_emoji"].as_str(),
        }));
        position += 1;
    }
    let everyone_permissions = everyone
        .map(|role| bits(&role["permissions"]))
        .transpose()?;

    // Channels: the kept types, in order.
    let partial = source_name == PARTIAL_NAME;
    let mut seen = HashSet::new();
    let mut kept: Vec<(&Value, u64, Snowflake, String)> = Vec::new();
    for channel in channels {
        let channel_key = key(&channel["id"]).ok_or_else(invalid)?;
        if !seen.insert(channel_key.clone()) || !name_ok(&channel["name"]) {
            return Err(invalid());
        }
        if channel["topic"]
            .as_str()
            .is_some_and(|t| t.encode_utf16().count() > 4096)
            || channel["rate_limit_per_user"]
                .as_u64()
                .is_some_and(|s| s > 21_600)
        {
            return Err(invalid());
        }
        let kind = match channel["type"].as_u64() {
            Some(kind @ (0 | 2 | 4 | 5 | 15 | 16)) => kind,
            Some(13) => 2,
            Some(_) => continue,
            None => return Err(invalid()),
        };
        kept.push((channel, kind, new_id(mutable), channel_key));
    }
    // The test template that is built only in part: the second half of its channels never
    // arrives, as if the server had stopped halfway.
    if partial {
        kept.truncate(kept.len() / 2);
    }
    let kinds: HashMap<&str, (u64, Snowflake)> = kept
        .iter()
        .map(|(_, kind, id, key)| (key.as_str(), (*kind, *id)))
        .collect();
    let mut built_channels = Vec::new();
    let mut channel_ids = Vec::new();
    let mut first_text = None;
    for (channel, kind, id, _) in &kept {
        let parent = key(&channel["parent_id"])
            .and_then(|parent| kinds.get(parent.as_str()).copied())
            .filter(|(parent_kind, _)| *parent_kind == 4 && *kind != 4)
            .map(|(_, parent_id)| parent_id.to_string());
        let overwrites: Vec<Value> = channel["permission_overwrites"]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter(|overwrite| overwrite["type"] == 0 || overwrite["type"] == "role")
                    .filter_map(|overwrite| {
                        let target = role_ids.get(&key(&overwrite["id"])?)?;
                        Some(json!({
                            "id": target.to_string(),
                            "type": 0,
                            "allow": bits(&overwrite["allow"]).ok()?,
                            "deny": bits(&overwrite["deny"]).ok()?,
                        }))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let fallback = match kind {
            4 => "Text channels",
            2 => "General",
            _ => "general",
        };
        let name = channel["name"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(fallback);
        let mut built = json!({
            "id": id.to_string(),
            "guild_id": guild.to_string(),
            "name": name,
            "topic": channel["topic"].as_str(),
            "type": kind,
            "position": channel["position"].as_u64().unwrap_or(0),
            "parent_id": parent,
            "last_message_id": null,
            "last_pin_timestamp": null,
            "permission_overwrites": overwrites,
            "nsfw": channel["nsfw"] == true,
            "rate_limit_per_user": channel["rate_limit_per_user"].as_u64().unwrap_or(0),
        });
        if *kind == 2 {
            built["bitrate"] = json!(channel["bitrate"].as_u64().unwrap_or(64_000));
            built["user_limit"] = json!(channel["user_limit"].as_u64().unwrap_or(0).min(99));
        }
        if matches!(kind, 0 | 5) && first_text.is_none() {
            first_text = Some(*id);
        }
        built_channels.push(built);
        channel_ids.push(*id);
    }
    let system_channel = key(&template["system_channel_id"])
        .and_then(|system| kinds.get(system.as_str()).copied())
        .filter(|(kind, _)| matches!(kind, 0 | 5))
        .map(|(_, id)| id)
        .or(first_text);
    let system_channel = match system_channel {
        Some(id) => id,
        None => {
            let id = new_id(mutable);
            built_channels.push(json!({
                "id": id.to_string(),
                "guild_id": guild.to_string(),
                "name": "general",
                "topic": null,
                "type": 0,
                "position": 0,
                "parent_id": null,
                "last_message_id": null,
                "last_pin_timestamp": null,
                "permission_overwrites": [],
                "nsfw": false,
                "rate_limit_per_user": 0,
            }));
            channel_ids.push(id);
            id
        }
    };
    Ok(Built {
        channels: built_channels,
        roles: built_roles,
        everyone_permissions,
        system_channel,
        channel_ids,
    })
}
