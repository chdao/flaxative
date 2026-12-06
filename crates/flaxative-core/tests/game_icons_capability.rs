//! The `game_icons` capability (game icons client plan Task 2, spec §5.3): `Session::game_icons`
//! set from discovery and replaced by every READY, cleared on logout; the icon of another
//! user's activity reaches `ActivityView` only while it holds; the icon's media URL; and
//! Charles's rule: without the capability no game icon request and no `steam_app_id`.

use flaxative_core::games::{
    GameKey, GamesAction, GamesEvent, GamesSettingChange, SeenGame, Source,
};
use flaxative_core::media_urls::{GAME_ICON_MAX_SIZE, GAME_ICON_MIN_SIZE, game_icon};
use flaxative_core::notif_settings::Clock;
use flaxative_core::persist::PersistResult;
use flaxative_core::presence;
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, UserAction};
use fluxer_proto::gateway::Opcode;
use fluxer_proto::models::{GameIcon, IconHash, IconSource};
use fluxer_proto::{Endpoints, GatewayEvent, Snowflake, Timestamp, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN_ICONS: &str =
    include_str!("../../../fixtures/instance/well_known_game_icons.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY_ACTIVITIES: &str =
    include_str!("../../../fixtures/gateway/ready_presences_activities.json");
const READY_ICONS: &str = include_str!("../../../fixtures/gateway/ready_game_icons.json");
const PRESENCE_ICON: &str =
    include_str!("../../../fixtures/gateway/presence_update_activity_icon.json");

const HASH: &str = "3f9c0a7d12e4b8a6";
const APP_ID: u32 = 1_000_001;
/// 2026-11-21T19:00:00Z.
const T0: u64 = 1_795_287_600_000;
const SCAN: u64 = 15_000;
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);

fn ts(ms: u64) -> Timestamp {
    Timestamp::from_unix_millis(i64::try_from(ms).expect("in range")).expect("timestamp")
}

fn advance(app: &mut App, ms: u64) {
    let now = u64::try_from(app.notif_settings.now().unix_millis()).expect("after 1970");
    app.notif_settings.set_clock(Clock::Fixed(ts(now + ms)));
}

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

/// The discovery document with `features.game_icons` set to `game_icons`.
fn discovery(game_icons: bool) -> WellKnown {
    let mut doc: Value = serde_json::from_str(WELL_KNOWN_ICONS).expect("fixture");
    doc["features"]["game_icons"] = json!(game_icons);
    serde_json::from_value(doc).expect("discovery")
}

/// Signed in after discovery said `discovered`, before any READY.
fn signed_in(discovered: bool) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(discovery(discovered))));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
    app
}

/// Signed in and READY, the capability on both sides when `game_icons`.
fn ready(game_icons: bool) -> App {
    let mut app = signed_in(game_icons);
    let ready = if game_icons {
        READY_ICONS
    } else {
        READY_ACTIVITIES
    };
    dispatch(&mut app, "READY", payload(ready));
    assert_eq!(app.session.user().map(|user| user.id), Some(ME));
    assert!(app.session.presence_activities);
    assert_eq!(app.session.game_icons, game_icons);
    app
}

fn steam_icon() -> GameIcon {
    GameIcon {
        source: IconSource::Steam,
        hash: IconHash::parse(HASH).expect("hash"),
        cover: None,
    }
}

fn op3_json(effects: &[Effect]) -> Vec<Value> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(envelope) if envelope.op == Opcode::PresenceUpdate => {
                envelope.d.clone()
            }
            _ => None,
        })
        .collect()
}

fn scan(app: &mut App, games: Vec<SeenGame>) -> Vec<Effect> {
    advance(app, SCAN);
    let at_ms = u64::try_from(app.notif_settings.now().unix_millis()).expect("after 1970");
    app.apply(CoreEvent::Games(GamesEvent::Scan { at_ms, games }))
}

fn quest() -> SeenGame {
    SeenGame {
        key: GameKey::Steam(APP_ID),
        name: "Example Quest".to_owned(),
        source: Source::Steam,
        pids: vec![7],
        started_ms: None,
    }
}

#[test]
fn game_icons_flag_follows_discovery_then_ready() {
    let app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    assert!(!app.session.game_icons, "false before discovery");

    // Discovery says yes; a READY without the feature says no.
    let mut app = signed_in(true);
    assert!(app.session.game_icons, "discovery says yes");
    dispatch(&mut app, "READY", payload(READY_ACTIVITIES));
    assert!(!app.session.game_icons, "READY without the feature");
    // The next READY lists it.
    dispatch(&mut app, "READY", payload(READY_ICONS));
    assert!(app.session.game_icons);
    // Discovery says no, READY says yes: READY wins.
    let mut app = signed_in(false);
    assert!(!app.session.game_icons);
    dispatch(&mut app, "READY", payload(READY_ICONS));
    assert!(app.session.game_icons);
    // Logout clears it.
    user(&mut app, UserAction::Logout);
    assert!(!app.session.game_icons, "false after logout");
}

#[test]
fn activity_of_ignores_icon_without_capability() {
    let mut app = ready(false);
    dispatch(&mut app, "PRESENCE_UPDATE", payload(PRESENCE_ICON));
    let view = presence::activity_of(&app, ADA).expect("ada plays");
    assert_eq!(view.name, "Example Quest");
    assert_eq!(view.icon, None);

    let mut app = ready(true);
    dispatch(&mut app, "PRESENCE_UPDATE", payload(PRESENCE_ICON));
    let view = presence::activity_of(&app, ADA).expect("ada plays");
    assert_eq!(view.icon, Some(steam_icon()));
    // The view's `Debug` names neither the game nor the hash.
    let printed = format!("{view:?}");
    assert!(
        !printed.contains(HASH) && !printed.contains("Example Quest"),
        "{printed}"
    );
}

#[test]
fn ready_presences_carry_the_icon_with_the_capability() {
    let app = ready(true);
    let view = presence::activity_of(&app, ADA).expect("ada plays");
    // The fixture's icon also carries its cover picture (#1523), which the view keeps.
    assert_eq!(
        view.icon,
        Some(steam_icon().with_cover(IconHash::parse("6a1e5c3b9d07f24e").expect("hash")))
    );
    assert!(!format!("{view:?}").contains("6a1e5c3b9d07f24e"));
}

#[test]
fn game_icon_url_shape() {
    let endpoints: Endpoints = discovery(true).endpoints;
    let url = game_icon(&endpoints, &steam_icon(), 32).expect("a media endpoint");
    assert_eq!(
        url.as_str(),
        "https://fluxer.forked.io/media/game-icons/steam/3f9c0a7d12e4b8a6.webp?size=32"
    );
    assert_eq!(
        game_icon(&endpoints, &steam_icon(), 64)
            .expect("url")
            .as_str(),
        "https://fluxer.forked.io/media/game-icons/steam/3f9c0a7d12e4b8a6.webp?size=64"
    );
    // The server serves 16 to 64: a size outside is clamped into it.
    assert_eq!((GAME_ICON_MIN_SIZE, GAME_ICON_MAX_SIZE), (16, 64));
    for (asked, sent) in [
        (0, 16),
        (8, 16),
        (16, 16),
        (65, 64),
        (128, 64),
        (u32::MAX, 64),
    ] {
        let url = game_icon(&endpoints, &steam_icon(), asked).expect("url");
        assert_eq!(
            url.query(),
            Some(format!("size={sent}").as_str()),
            "{asked}"
        );
    }
    // A trailing slash on the media endpoint makes no double slash.
    let mut slashed = endpoints.clone();
    slashed.media = "https://fluxer.forked.io/media/".to_owned();
    assert_eq!(
        game_icon(&slashed, &steam_icon(), 32),
        game_icon(&endpoints, &steam_icon(), 32)
    );
    // Without a media endpoint: none.
    let mut none = endpoints.clone();
    none.media = String::new();
    assert_eq!(game_icon(&none, &steam_icon(), 32), None);
    // The path never holds anything but the 16 hex digits.
    for bytes in [
        [0u8; 8],
        [0xff; 8],
        [0x3f, 0x9c, 0x0a, 0x7d, 0x12, 0xe4, 0xb8, 0xa6],
    ] {
        let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        let icon = GameIcon {
            source: IconSource::Steam,
            hash: IconHash::parse(&hex).expect("hash"),
            cover: None,
        };
        let url = game_icon(&endpoints, &icon, 32).expect("url");
        assert_eq!(url.path(), format!("/media/game-icons/steam/{hex}.webp"));
        assert_eq!(url.host_str(), Some("fluxer.forked.io"));
    }
}

#[test]
fn no_game_icon_request_without_capability() {
    // Charles's rule: on a server without `game_icons`, a Steam game broadcast for five
    // minutes and presences with icons arriving make no game icon request and no
    // `steam_app_id`.
    let mut app = ready(false);
    let mut effects = user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Detect(true))),
    );
    let mut shown = false;
    for round in 0..(300_000 / SCAN) {
        effects.extend(scan(&mut app, vec![quest()]));
        if round % 4 == 0 {
            effects.extend(dispatch(
                &mut app,
                "PRESENCE_UPDATE",
                payload(PRESENCE_ICON),
            ));
        }
        shown |= op3_json(&effects).iter().any(|frame| {
            frame["activities"]
                .as_array()
                .is_some_and(|entries| !entries.is_empty())
        });
    }
    assert!(shown, "the game was broadcast");
    for effect in &effects {
        let printed = format!("{effect:?}");
        assert!(
            !printed.contains("OwnGameIcon") && !printed.contains("game-icons"),
            "{printed}"
        );
    }
    for frame in op3_json(&effects) {
        assert!(!frame.to_string().contains("steam_app_id"), "{frame}");
    }
    assert!(
        presence::own_frame(&app)
            .activities
            .expect("the key")
            .iter()
            .all(|activity| activity.steam_app_id.is_none())
    );
    assert_eq!(
        presence::activity_of(&app, ADA).expect("ada plays").icon,
        None
    );
}

/// #1523: the cover's URL is the icon's path with the cover's hash, clamped to the cover's
/// sizes (16 to 128); an icon without a cover has none.
#[test]
fn game_cover_url_shape() {
    use flaxative_core::media_urls::{GAME_COVER_MAX_SIZE, GAME_COVER_MIN_SIZE, game_cover};
    let endpoints: Endpoints = discovery(true).endpoints;
    assert_eq!(game_cover(&endpoints, &steam_icon(), 80), None, "no cover");
    let icon = steam_icon().with_cover(IconHash::parse("6a1e5c3b9d07f24e").expect("hash"));
    for (asked, sent) in [
        (80, 80),
        (128, 128),
        (0, 16),
        (8, 16),
        (129, 128),
        (u32::MAX, 128),
    ] {
        let url = game_cover(&endpoints, &icon, asked).expect("a media endpoint");
        assert_eq!(
            url.as_str(),
            format!(
                "https://fluxer.forked.io/media/game-icons/steam/6a1e5c3b9d07f24e.webp?size={sent}"
            ),
            "{asked}"
        );
    }
    assert_eq!((GAME_COVER_MIN_SIZE, GAME_COVER_MAX_SIZE), (16, 128));
    // The icon's own URL is unchanged by a cover.
    assert_eq!(
        game_icon(&endpoints, &icon, 64),
        game_icon(&endpoints, &steam_icon(), 64)
    );
    let mut none = endpoints.clone();
    none.media = String::new();
    assert_eq!(game_cover(&none, &icon, 80), None);
}
