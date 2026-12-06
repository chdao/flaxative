//! The devserver's `dailyuse` scenario (`fixtures/scenarios/dailyuse.toml`) as the UI tests
//! need it: its READY, #general's invite links from `dailyuse/history.json`, and the
//! answers of `GET /invites/{code}` for its `[[dailyuse.invite]]`s, in the shape
//! `fluxer-devserver`'s `invites.rs` (`invite_json`) serves them.

use flaxative_core::{ApiRequest, ApiResult, App, CoreError, CoreEvent, Effect, InviteAction};
use flaxative_core::{CoreConfig, UserAction};
use fluxer_proto::models::InviteResponse;
use fluxer_proto::{Message, Snowflake, errors};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

use super::{GENERAL, GUILD, LOGIN_OK, WELL_KNOWN, dispatch, user};

pub const DAILYUSE_READY: &str = include_str!("../../../../fixtures/gateway/dailyuse_ready.json");
pub const HISTORY: &str = include_str!("../../../../fixtures/dailyuse/history.json");
pub const LOUNGE_GUILD: &str = include_str!("../../../../fixtures/dailyuse/lounge_guild.json");

/// The guild "Lounge" the `lounge` invite joins (not in READY).
pub const LOUNGE: Snowflake = Snowflake(1_554_245_914_976_059_410);
/// #welcome of Lounge.
pub const LOUNGE_WELCOME: Snowflake = Snowflake(1_554_245_923_565_994_010);
/// The group DM "Weekend plans", which the user is in.
pub const WEEKEND: Snowflake = Snowflake(1_554_246_065_299_914_760);

/// The messages of #general in `dailyuse/history.json` whose content has `needle`.
#[must_use]
pub fn history_with(needle: &str) -> Vec<Message> {
    let history: Value = serde_json::from_str(HISTORY).expect("the history fixture");
    history["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|message| message["channel_id"] == GENERAL.to_string())
        .filter(|message| {
            message["content"]
                .as_str()
                .is_some_and(|content| content.contains(needle))
        })
        .map(|message| serde_json::from_value(message.clone()).expect("a message"))
        .collect()
}

/// Logged in to the `dailyuse` READY with #general of "Forked" open and `history` (oldest
/// first) as its last page.
#[must_use]
pub fn dailyuse_app(history: Vec<Message>) -> App {
    dailyuse_app_live(history, None)
}

/// [`dailyuse_app`] on a live connection whose READY lists `features` in its
/// `gateway_features` (session `"dailyuse-live"`), when `features` is given.
#[must_use]
pub fn dailyuse_app_live(history: Vec<Message>, features: Option<&[&str]>) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    match features {
        None => {
            app.apply(CoreEvent::Gateway(dispatch(DAILYUSE_READY)));
        }
        Some(features) => {
            let mut ready: Value = serde_json::from_str(DAILYUSE_READY).expect("dailyuse READY");
            ready["d"]["session_id"] = json!("dailyuse-live");
            ready["d"]["gateway_features"] = json!(features);
            app.apply(CoreEvent::GatewayState(
                flaxative_core::GatewayState::Ready {
                    session_id: "dailyuse-live".to_owned(),
                },
            ));
            app.apply(CoreEvent::Gateway(dispatch(&ready.to_string())));
        }
    }
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: history.into_iter().rev().collect(),
    }));
    app
}

fn ada() -> Value {
    json!({
        "id": "1554240000000000002",
        "username": "ada",
        "discriminator": "0000",
        "global_name": "Ada L.",
        "avatar": "2b7c9e1f0a3d4c56",
        "avatar_color": 15_548_997,
        "flags": 0
    })
}

fn guild_partial(
    id: &str,
    name: &str,
    icon: Option<&str>,
    splash: Option<&str>,
    features: &Value,
) -> Value {
    json!({
        "id": id,
        "name": name,
        "icon": icon,
        "banner": null,
        "banner_width": null,
        "banner_height": null,
        "splash": splash,
        "splash_width": null,
        "splash_height": null,
        "embed_splash": null,
        "embed_splash_width": null,
        "embed_splash_height": null,
        "splash_card_alignment": 0,
        "features": features,
        "badge_ids": []
    })
}

/// `GET /invites/{code}` of the scenario's invites (`forked`, `w33kend`, `lounge`); `None`
/// for any other code (the devserver answers 404 `UNKNOWN_INVITE`).
#[must_use]
pub fn invite_json(code: &str) -> Option<Value> {
    match code {
        "forked" => Some(json!({
            "code": "forked",
            "type": 0,
            "inviter": ada(),
            "expires_at": "2026-11-21T09:30:00.000Z",
            "temporary": false,
            "guild": guild_partial(
                "1554245914976059392",
                "Forked",
                Some("a_8e1f2d3c4b5a6978"),
                None,
                &json!([]),
            ),
            "channel": {"id": "1554245923565993984", "name": "general", "type": 0},
            "member_count": 6,
            "presence_count": 2
        })),
        "w33kend" => Some(json!({
            "code": "w33kend",
            "type": 1,
            "inviter": ada(),
            "expires_at": null,
            "temporary": false,
            "channel": {
                "id": "1554246065299914760",
                "name": "Weekend plans",
                "type": 3,
                "recipients": [{"username": "charlie"}, {"username": "ada"}, {"username": "grace"}]
            },
            "member_count": 3
        })),
        "lounge" => {
            let lounge: Value = serde_json::from_str(LOUNGE_GUILD).expect("the Lounge fixture");
            let guild = &lounge["guild"];
            let properties = &guild["properties"];
            Some(json!({
                "code": "lounge",
                "type": 0,
                "inviter": ada(),
                "expires_at": null,
                "temporary": false,
                "guild": guild_partial(
                    guild["id"].as_str().expect("id"),
                    properties["name"].as_str().expect("name"),
                    properties["icon"].as_str(),
                    properties["splash"].as_str(),
                    &properties["features"],
                ),
                "channel": {"id": "1554245923565994010", "name": "welcome", "type": 0},
                "member_count": guild["member_count"],
                "presence_count": guild["online_count"]
            }))
        }
        _ => None,
    }
}

/// `invite_json(code)` as the store's type.
#[must_use]
pub fn invite(code: &str) -> Option<InviteResponse> {
    invite_json(code).map(|json| serde_json::from_value(json).expect("an invite"))
}

/// Has the store fetch `code` and answers as the devserver does: the invite, or a 404
/// `UNKNOWN_INVITE`.
pub fn resolve(app: &mut App, code: &str) {
    let effects = app.apply(CoreEvent::User(UserAction::Invite(InviteAction::Resolve(
        code.to_owned(),
    ))));
    answer_fetches(app, &effects);
}

/// Answers the `GET /invites/{code}` among `effects`.
pub fn answer_fetches(app: &mut App, effects: &[Effect]) {
    for effect in effects {
        let Effect::Api {
            id,
            req: ApiRequest::FetchInvite { code },
        } = effect
        else {
            continue;
        };
        match invite(code) {
            Some(invite) => {
                app.apply(CoreEvent::Api(ApiResult::Invite {
                    code: code.clone(),
                    invite: Box::new(invite),
                }));
            }
            None => {
                app.apply(CoreEvent::EffectFailed {
                    id: *id,
                    error: CoreError::Http {
                        status: 404,
                        code: Some(errors::UNKNOWN_INVITE.to_owned()),
                        message: "Unknown invite".to_owned(),
                    },
                });
            }
        }
    }
}

/// The Moderators role of Forked, which the user has, in the `dailyuse` READY.
pub const MODERATORS: Snowflake = Snowflake(1_554_245_932_155_928_576);
/// "Lobby", the first category of Forked.
pub const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);

/// Gives the Moderators role `MANAGE_CHANNELS` as a `GUILD_ROLE_UPDATE` would (#663): in the
/// `dailyuse` READY the user only moderates voice.
pub fn grant_manage_channels(app: &mut App) {
    let ready: Value = serde_json::from_str(DAILYUSE_READY).expect("the dailyuse READY");
    let mut role = ready["d"]["guilds"][0]["roles"]
        .as_array()
        .expect("roles")
        .iter()
        .find(|role| role["id"] == MODERATORS.to_string())
        .expect("Moderators")
        .clone();
    let bits: u64 = role["permissions"]
        .as_str()
        .and_then(|bits| bits.parse().ok())
        .expect("permissions");
    role["permissions"] =
        json!((bits | fluxer_proto::Permissions::MANAGE_CHANNELS.bits()).to_string());
    app.apply(CoreEvent::Gateway(
        fluxer_proto::GatewayEvent::GuildRoleUpdate {
            guild_id: GUILD,
            role: serde_json::from_value(role).expect("a role"),
        },
    ));
}
