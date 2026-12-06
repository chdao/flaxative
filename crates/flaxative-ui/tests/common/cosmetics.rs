//! Member cosmetics on Forked's #general of the `dailyuse` READY (Member cosmetics plan,
//! Task 26): a store logged in to a local instance (`http://127.0.0.1:4567/`, its media on
//! `http://127.0.0.2:4568/media`) whose discovery document and READY advertise
//! `member_cosmetics`, with members wearing the banners of the scenario's catalogue
//! (`fixtures/cosmetics/scenario/catalogue.json`). Nothing here sends a request: the store has
//! no I/O, and every URL it builds is local.

use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::Snowflake;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

use super::dailyuse::DAILYUSE_READY;
use super::{GENERAL, GUILD, LOGIN_OK, WELL_KNOWN, dispatch, user};

/// The local media origin banners are built on.
pub const MEDIA: &str = "http://127.0.0.2:4568/media";
/// The instance banners of the scenario catalogue: id and asset hash.
pub const DUNES: (u64, &str) = (1_560_000_000_000_000_102, "5b6a7988");
pub const TIDE: (u64, &str) = (1_560_000_000_000_000_103, "7c8d9eaf");
pub const AURORA: (u64, &str) = (1_560_000_000_000_000_101, "a_1f2e3d4c");

/// The local instance.
#[must_use]
pub fn instance() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

/// The discovery document, every URL local, with `features.member_cosmetics` as `cosmetics`.
#[must_use]
pub fn well_known(cosmetics: bool) -> Value {
    let text = WELL_KNOWN
        .replace("https://fluxer.forked.io/media", MEDIA)
        .replace("wss://fluxer.forked.io", "ws://127.0.0.1:4567")
        .replace("https://fluxer.forked.io", "http://127.0.0.1:4567");
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    document["features"]["member_cosmetics"] = json!(cosmetics);
    document
}

/// The `dailyuse` READY, `presence_activities` and (when `cosmetics`) `member_cosmetics` in
/// its `gateway_features`, each
/// of `wearing`'s members of Forked (user id, banner) wearing that banner.
#[must_use]
pub fn ready(cosmetics: bool, wearing: &[(u64, (u64, &str))]) -> Value {
    let mut frame: Value = serde_json::from_str(DAILYUSE_READY).expect("dailyuse READY");
    frame["t"] = json!("READY");
    let d = &mut frame["d"];
    let mut features: Vec<Value> = d["gateway_features"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    // As the devserver's `cosmetics` scenario, which extends `activity`.
    features.push(json!("presence_activities"));
    if cosmetics {
        features.push(json!("member_cosmetics"));
    }
    d["gateway_features"] = Value::Array(features);
    let guild = d["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"].as_str().and_then(|id| id.parse::<u64>().ok()) == Some(GUILD.0))
        .expect("Forked");
    for member in guild["members"].as_array_mut().expect("members") {
        let id = member["user"]["id"].as_str().unwrap_or_default().to_owned();
        if let Some((_, (plate, asset))) = wearing.iter().find(|(user, _)| user.to_string() == id) {
            member["cosmetics"] = json!({
                "nameplate": {"id": plate.to_string(), "asset": asset},
                "name_font": null,
            });
        }
    }
    frame
}

/// Logged in to the local instance (advertising cosmetics when `cosmetics`), Forked's
/// #general open with an empty history, `wearing` as [`ready`] says.
#[must_use]
pub fn cosmetics_app_with(cosmetics: bool, wearing: &[(u64, (u64, &str))]) -> App {
    app_from_ready(cosmetics, &ready(cosmetics, wearing))
}

/// Logged in to the local instance (advertising cosmetics when `cosmetics`) with `ready` (a
/// READY frame), Forked's #general open with an empty history.
#[must_use]
pub fn app_from_ready(cosmetics: bool, ready: &Value) -> App {
    let mut app = App::new(CoreConfig::new(instance()));
    log_in(&mut app, cosmetics, ready);
    app
}

/// Logs `app` in as [`app_from_ready`] does.
pub fn log_in(app: &mut App, cosmetics: bool, ready: &Value) {
    let app = &mut *app;
    user(
        app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_value(well_known(cosmetics)).expect("well_known document"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(&ready.to_string())));
    assert_eq!(app.cosmetics_supported(), cosmetics);
    user(app, UserAction::SelectGuild(Some(GUILD)));
    user(app, UserAction::SelectChannel(GENERAL));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: Vec::new(),
    }));
}

/// [`cosmetics_app_with`] on a server that advertises cosmetics.
#[must_use]
pub fn cosmetics_app(wearing: &[(u64, (u64, &str))]) -> App {
    cosmetics_app_with(true, wearing)
}

/// The still frame of banner `plate` at the 1x size (320), as the selectors build it.
#[must_use]
pub fn still_1x(plate: (u64, &str)) -> Url {
    let (id, asset) = plate;
    let hash = asset.strip_prefix("a_").unwrap_or(asset);
    Url::parse(&format!("{MEDIA}/nameplates/{id}/{hash}.webp?size=320")).expect("a URL")
}

/// `user`'s (`username`'s) presence in Forked: `status`, playing `activity` when given.
pub fn presence(app: &mut App, user: u64, username: &str, status: &str, activity: Option<Value>) {
    let frame = json!({
        "op": 0,
        "t": "PRESENCE_UPDATE",
        "s": 9,
        "d": {
            "user": {"id": user.to_string(), "username": username, "discriminator": "0000"},
            "status": status,
            "afk": false,
            "mobile": false,
            "custom_status": null,
            "activities": activity.into_iter().collect::<Vec<_>>(),
            "guild_id": GUILD.0.to_string(),
        },
    });
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
}

/// `user`'s (`username`'s) nickname in Forked set to `nick`, wearing `banner` (a member
/// update carries the member's cosmetics).
pub fn nickname(app: &mut App, user: u64, username: &str, nick: &str, banner: (u64, &str)) {
    app.apply(CoreEvent::Gateway(
        fluxer_proto::GatewayEvent::from_dispatch(
            "GUILD_MEMBER_UPDATE",
            json!({
                "guild_id": GUILD.0.to_string(),
                "user": {"id": user.to_string(), "username": username, "discriminator": "0000"},
                "nick": nick,
                "cosmetics": {"nameplate": {"id": banner.0.to_string(), "asset": banner.1}},
                "roles": [],
                "joined_at": "2026-08-01T10:00:00.000Z",
                "mute": false,
                "deaf": false
            }),
        )
        .expect("GUILD_MEMBER_UPDATE"),
    ));
}

/// The id of a user of the READY.
#[must_use]
pub fn id(user: u64) -> Snowflake {
    Snowflake(user)
}
