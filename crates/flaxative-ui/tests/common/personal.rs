//! Personal name banners (personal name banners client plan, Tasks 8 and 9): the `dailyuse`
//! READY of [`super::cosmetics`] on a server that also advertises `personal_nameplates`, as
//! the devserver's `cosmetics_personal` scenario does: "Forked" with `nameplate_flags` 0b100
//! (an unknown bit only), "Quiet Room" (`fixtures/cosmetics/scenario/personal/quiet_room.json`)
//! hiding members' own banners (bit 0). The READY arrives on a live connection, so the
//! capability is live. Nothing here sends a request: the store has no I/O, and every URL it
//! builds is local.

use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, GatewayState, UserAction};
use fluxer_proto::Snowflake;
use fluxer_proto::models::{MyGuildCosmetics, PersonalNameplates};
use secrecy::SecretString;
use serde_json::{Value, json};

use super::cosmetics::{instance, ready, well_known};
use super::{GENERAL, GUILD, LOGIN_OK, dispatch, user};

/// "Quiet Room": ada's community, the user a member; it hides members' own banners.
pub const QUIET_ROOM: Snowflake = Snowflake(1_554_245_914_976_059_410);
/// Forked's flags in the scenario: bit 2, unknown to the client, only.
pub const FORKED_FLAGS: u32 = 0b100;
/// The user's own banner: id and asset (animated) in slot 0. Made up, as the devserver's.
pub const MY_BANNER: (u64, &str) = (1_446_000_000_000_000_001, "a_c0ffee01");
/// ada's own banner in the scenario.
pub const ADA_BANNER: (u64, &str) = (1_446_000_000_000_000_011, "a_ada0c0de");
/// The live connection's session.
pub const SESSION: &str = "s1";

const QUIET_ROOM_JSON: &str =
    include_str!("../../../../fixtures/cosmetics/scenario/personal/quiet_room.json");

/// The READY of [`super::cosmetics::ready`] with `personal_nameplates` in its
/// `gateway_features` (when `personal`), Forked's `nameplate_flags` as `forked_flags`, and
/// "Quiet Room" (flags 1) after it.
#[must_use]
pub fn personal_ready(personal: bool, forked_flags: u32, wearing: &[(u64, (u64, &str))]) -> Value {
    let mut frame = ready(true, wearing);
    let d = &mut frame["d"];
    d["session_id"] = json!(SESSION);
    if personal {
        d["gateway_features"]
            .as_array_mut()
            .expect("gateway_features")
            .push(json!("personal_nameplates"));
    }
    let guilds = d["guilds"].as_array_mut().expect("guilds");
    for guild in guilds.iter_mut() {
        if guild["id"].as_str().and_then(|id| id.parse::<u64>().ok()) == Some(GUILD.0) {
            guild["properties"]["nameplate_flags"] = json!(forked_flags);
        }
    }
    let quiet: Value = serde_json::from_str(QUIET_ROOM_JSON).expect("quiet room");
    let mut quiet = quiet["guild"].clone();
    quiet["properties"]["nameplate_flags"] = json!(1);
    guilds.push(quiet);
    frame
}

/// Logged in to the local instance with `ready` on a live connection, Forked's #general
/// open with an empty history.
#[must_use]
pub fn app_from(ready: &Value) -> App {
    let mut app = App::new(CoreConfig::new(instance()));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_value(well_known(true)).expect("well_known document"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: SESSION.to_owned(),
    }));
    app.apply(CoreEvent::Gateway(dispatch(&ready.to_string())));
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: Vec::new(),
    }));
    app.apply(CoreEvent::User(UserAction::WindowFocus(true)));
    app
}

/// [`app_from`] of [`personal_ready`] with the capability.
#[must_use]
pub fn personal_app(wearing: &[(u64, (u64, &str))]) -> App {
    let app = app_from(&personal_ready(true, FORKED_FLAGS, wearing));
    assert!(app.personal_nameplates_live());
    app
}

/// The user's banner list as the server answers it: `banner` in slot 0 (or none), the
/// limit `max`.
pub fn list(app: &mut App, banner: Option<(u64, &str)>, max: u8) {
    let nameplates: Vec<Value> = banner
        .into_iter()
        .map(|(id, asset)| {
            json!({"id": id.to_string(), "asset": asset, "animated": asset.starts_with("a_"),
                   "slot": 0, "worn_in_count": 1})
        })
        .collect();
    let answer: PersonalNameplates = serde_json::from_value(json!({
        "nameplates": nameplates,
        "limits": {"max_personal_nameplates": max, "upload_max_bytes": 4_194_304}
    }))
    .expect("list");
    app.apply(CoreEvent::User(UserAction::LoadPersonalNameplates));
    app.apply(CoreEvent::Api(ApiResult::PersonalNameplates(answer)));
}

/// The user's own choices in `guild` as the server answers them.
pub fn mine(
    app: &mut App,
    guild: Snowflake,
    nameplate: Option<u64>,
    personal: Option<u64>,
    displayed: bool,
) {
    let cosmetics: MyGuildCosmetics = serde_json::from_value(json!({
        "nameplate_id": nameplate.map(|id| id.to_string()),
        "personal_nameplate_id": personal.map(|id| id.to_string()),
        "name_font_id": null,
        "personal_displayed": displayed
    }))
    .expect("mine");
    let effects = app.apply(CoreEvent::User(UserAction::LoadMyGuildCosmetics { guild }));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: flaxative_core::ApiRequest::MyGuildCosmetics { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("asked for");
    app.apply(CoreEvent::Api(ApiResult::MyGuildCosmetics {
        id,
        guild_id: guild,
        cosmetics,
    }));
}
