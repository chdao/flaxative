//! The personal name banners capability (personal name banners client plan, Task 3; its
//! Global Constraints' capability rule and lesson c of the game icons build):
//!
//! - `Session::personal_nameplates` is the answer of the **last live READY** (its
//!   `gateway_features` hold `personal_nameplates`): never set by discovery alone or by a cached
//!   READY, kept across a disconnect, `false` before the first READY and after a logout;
//! - `Session::personal_nameplates_live()` is that answer **and** the gateway live on the
//!   connection that gave it (its READY, or a RESUMED of it);
//! - every personal request (`ApiRequest::needs_personal_nameplates`) and every personal field
//!   (`personal_nameplate_id`, `personal_nameplate`, `nameplate_flags`) leaves the store only
//!   while that is true: otherwise a personal request is dropped (its reducer is told it
//!   failed) and a personal field is stripped from the request that carries it.
//!
//! Every instance here is a local one (the devserver's first world, `127.0.0.1:4567`);
//! `flaxative-core` sends nothing itself, and no effect of these tests is carried out.

use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreError, CoreEvent, Effect, GatewayState,
    LocalSettings, MediaUrls, PersistResult, UserAction, strip_personal_fields,
};
use fluxer_proto::models::{
    GuildUpdateRequest, NameplateFlags, Patch, ResetCosmetics, SetCosmetics,
};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MEMBER_WITH_PERSONAL: &str =
    include_str!("../../../fixtures/cosmetics/personal/member_with_personal.json");
const MEMBER_LIST: &str = include_str!("../../../fixtures/gateway/guild_member_list_update.json");
const EFFECT_RS: &str = include_str!("../src/effect.rs");
const FIXTURE_TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";

/// The `READY` guild, owned by the user, and its `#general`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Ada, a member of the guild.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// The personal banner of the shared fixtures, and a community banner.
const PERSONAL: Snowflake = Snowflake(1_445_000_000_000_000_001);
const PLATE: Snowflake = Snowflake(1_560_000_000_000_000_101);

const CAPABLE: &[&str] = &[
    "presence_activities",
    "member_cosmetics",
    "personal_nameplates",
];
const COSMETICS_ONLY: &[&str] = &["presence_activities", "member_cosmetics"];

fn first() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

/// The discovery document of the first world, with `features.member_cosmetics` and
/// `features.personal_nameplates` as given.
fn well_known(personal: bool) -> WellKnown {
    let base = first().as_str().trim_end_matches('/').to_owned();
    let ws = base.replacen("http", "ws", 1);
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", &ws)
        .replace("https://fluxer.forked.io", &base);
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    document["features"]["member_cosmetics"] = json!(true);
    document["features"]["personal_nameplates"] = json!(personal);
    serde_json::from_value(document).expect("well_known document")
}

fn login() -> LoginResponse {
    serde_json::from_str(LOGIN_OK).expect("login fixture")
}

/// The fixture's `READY` payload, of the connection `session`, with `features` as its
/// `gateway_features`.
fn ready_payload(session: &str, features: &[&str]) -> Value {
    let mut d = serde_json::from_str::<Value>(READY).expect("ready fixture")["d"].clone();
    d["session_id"] = json!(session);
    d["gateway_features"] = json!(features);
    d
}

fn dispatch(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("well-formed dispatch"))
}

/// A connection becoming live with `session`'s READY, as the runtime reports it: the state
/// first, then the dispatch.
fn connect(app: &mut App, session: &str, features: &[&str]) -> Vec<Effect> {
    let mut effects = app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: session.to_owned(),
    }));
    effects.extend(app.apply(dispatch("READY", ready_payload(session, features))));
    effects
}

fn state(app: &mut App, state: GatewayState) -> Vec<Effect> {
    app.apply(CoreEvent::GatewayState(state))
}

fn act(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

/// A store logged in on the first world, discovery saying `personal`, before any READY.
fn logged_in(personal: bool) -> App {
    let mut app = App::new(CoreConfig::new(first()));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(personal))));
    app.apply(CoreEvent::Api(ApiResult::Login(login())));
    assert!(app.session.user().is_some(), "logged in");
    app
}

fn requests(effects: &[Effect]) -> Vec<&ApiRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } => Some(req),
            _ => None,
        })
        .collect()
}

/// The JSON body a request would carry, for the requests that can hold a personal field.
fn body(req: &ApiRequest) -> Option<Value> {
    match req {
        ApiRequest::SetMemberCosmetics { choice, .. }
        | ApiRequest::SetCosmeticsEverywhere(choice) => {
            Some(serde_json::to_value(choice).expect("choice"))
        }
        ApiRequest::ResetMemberCosmetics { reset, .. } => {
            Some(serde_json::to_value(reset).expect("reset"))
        }
        ApiRequest::UpdateGuild { request, .. } => {
            Some(serde_json::to_value(request).expect("guild update"))
        }
        _ => None,
    }
}

const PERSONAL_KEYS: [&str; 3] = [
    "personal_nameplate_id",
    "personal_nameplate",
    "nameplate_flags",
];

/// Personal requests and requests whose body holds a personal field, as their `Debug`.
fn personal_traffic(effects: &[Effect]) -> Vec<String> {
    requests(effects)
        .into_iter()
        .filter(|req| {
            req.needs_personal_nameplates()
                || body(req)
                    .is_some_and(|body| PERSONAL_KEYS.iter().any(|key| body.get(key).is_some()))
        })
        .map(|req| format!("{req:?}"))
        .collect()
}

fn personal_choice() -> SetCosmetics {
    SetCosmetics {
        nameplate_id: Patch::Set(PLATE),
        name_font_id: Patch::Keep,
        personal_nameplate_id: Patch::Set(PERSONAL),
        flag: fluxer_proto::models::Patch::Keep,
        preset: fluxer_proto::models::Patch::Keep,
    }
}

fn personal_only() -> SetCosmetics {
    SetCosmetics {
        personal_nameplate_id: Patch::Set(PERSONAL),
        ..SetCosmetics::default()
    }
}

fn banner_file() -> FileRef {
    FileRef {
        id: 3,
        source: FileSource::Path("/home/someone/banner.png".into()),
        name: "banner.png".to_owned(),
        size: 2_000,
        content_type: "image/png".to_owned(),
    }
}

/// One value of each personal request.
fn personal_variants() -> Vec<ApiRequest> {
    vec![
        ApiRequest::PersonalNameplates,
        ApiRequest::UploadPersonalNameplate {
            file: banner_file(),
        },
        ApiRequest::ReplacePersonalNameplate {
            slot: 0,
            file: banner_file(),
        },
        ApiRequest::DeletePersonalNameplate { slot: 0 },
        ApiRequest::MyGuildCosmetics { guild_id: GUILD },
    ]
}

/// The member of the shared fixture, wearing a personal banner, in the READY guild.
fn member_with_personal(user: Snowflake) -> Value {
    let mut member: Value = serde_json::from_str(MEMBER_WITH_PERSONAL).expect("member fixture");
    member["guild_id"] = json!(GUILD.0.to_string());
    member["user"]["id"] = json!(user.0.to_string());
    member
}

#[test]
fn flag_follows_live_ready_only() {
    // Discovery says yes, and no READY yet: not granted, only reported.
    let mut app = logged_in(true);
    assert!(app.session.personal_nameplates_advertised);
    assert!(!app.session.personal_nameplates);
    assert!(!app.session.personal_nameplates_live());

    // A cached READY that lists the feature (the restore path) grants nothing.
    let mut restored = App::new(CoreConfig::new(first()));
    let mut settings = LocalSettings::new(Uuid::from_u128(1516), "status-token".to_owned());
    settings.instance_url = first();
    let cached: ReadyPayload =
        serde_json::from_value(ready_payload("cached", CAPABLE)).expect("READY payload");
    restored.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: Some(SecretString::from(FIXTURE_TOKEN)),
        settings,
        cached_ready: Some(Box::new(cached.clone())),
    }));
    restored.apply(CoreEvent::Api(ApiResult::Discover(well_known(true))));
    restored.apply(CoreEvent::Api(ApiResult::Me(Box::new(cached.user))));
    assert!(restored.session.user().is_some(), "the stored token works");
    assert!(!restored.guilds.by_id.is_empty(), "the cache was restored");
    assert!(!restored.session.personal_nameplates);
    assert!(!restored.session.personal_nameplates_live());

    // A live READY with it: granted. The next READY without it: taken away.
    connect(&mut app, "s1", CAPABLE);
    assert!(app.session.personal_nameplates);
    assert!(app.session.personal_nameplates_live());
    connect(&mut app, "s2", COSMETICS_ONLY);
    assert!(!app.session.personal_nameplates);
    assert!(!app.session.personal_nameplates_live());

    // Discovery saying no does not stop a live READY from granting it (it is only reported).
    let mut quiet = logged_in(false);
    assert!(!quiet.session.personal_nameplates_advertised);
    connect(&mut quiet, "s1", CAPABLE);
    assert!(quiet.session.personal_nameplates_live());

    // Logout: false.
    connect(&mut app, "s3", CAPABLE);
    assert!(app.session.personal_nameplates);
    act(&mut app, UserAction::Logout);
    assert!(!app.session.personal_nameplates);
    assert!(!app.session.personal_nameplates_live());
}

#[test]
fn live_drops_on_disconnect_and_returns_on_resumed() {
    let mut app = logged_in(true);
    connect(&mut app, "s1", CAPABLE);
    assert!(app.session.personal_nameplates_live());

    // The connection drops: the answer is kept (the card does not flicker), nothing sends.
    state(&mut app, GatewayState::Reconnecting);
    assert!(app.session.personal_nameplates);
    assert!(!app.session.personal_nameplates_live());
    state(&mut app, GatewayState::Connecting);
    state(&mut app, GatewayState::Resuming);
    assert!(!app.session.personal_nameplates_live());

    // RESUMED keeps the READY it resumes: the same session is live again.
    state(
        &mut app,
        GatewayState::Ready {
            session_id: "s1".to_owned(),
        },
    );
    app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
    assert!(app.session.personal_nameplates_live());

    // A new connection: live only once its own READY says so. Between its state and its
    // READY, the earlier answer does not count.
    state(&mut app, GatewayState::Reconnecting);
    state(&mut app, GatewayState::Identifying);
    state(
        &mut app,
        GatewayState::Ready {
            session_id: "s2".to_owned(),
        },
    );
    assert!(app.session.personal_nameplates, "still the last answer");
    assert!(
        !app.session.personal_nameplates_live(),
        "not this connection's"
    );
    app.apply(dispatch("READY", ready_payload("s2", COSMETICS_ONLY)));
    assert!(!app.session.personal_nameplates);
    assert!(!app.session.personal_nameplates_live());
}

/// Charles's rule: "make sure the server emits that capability to the client so that we don't
/// poke servers that don't have it."
#[test]
fn no_personal_request_without_capability() {
    // An instance with member cosmetics but without personal banners; discovery says yes all
    // the same (a mixed deploy), so only the READY decides.
    let mut app = logged_in(true);
    let mut effects = connect(&mut app, "s1", COSMETICS_ONLY);
    assert!(app.cosmetics_supported());
    assert!(!app.session.personal_nameplates_live());

    effects.extend(act(&mut app, UserAction::SelectGuild(Some(GUILD))));
    effects.extend(act(&mut app, UserAction::SelectChannel(GENERAL)));
    // Members wearing a personal banner: in the member list and in member updates.
    let mut list: Value =
        serde_json::from_str::<Value>(MEMBER_LIST).expect("member list fixture")["d"].clone();
    let personal = member_with_personal(ADA)["cosmetics"].clone();
    for op in list["ops"].as_array_mut().expect("ops") {
        for item in op["items"].as_array_mut().into_iter().flatten() {
            if let Some(member) = item.get_mut("member") {
                member["cosmetics"] = personal.clone();
            }
        }
    }
    effects.extend(app.apply(dispatch("GUILD_MEMBER_LIST_UPDATE", list)));
    effects.extend(app.apply(dispatch("GUILD_MEMBER_ADD", member_with_personal(ADA))));
    effects.extend(app.apply(dispatch("GUILD_MEMBER_UPDATE", member_with_personal(ADA))));
    let me = app.session.user().expect("logged in").id;
    effects.extend(app.apply(dispatch("GUILD_MEMBER_UPDATE", member_with_personal(me))));

    // Both picker hosts: the sheet (a community) and Settings → Profile.
    effects.extend(act(&mut app, UserAction::OpenCosmeticsPicker(GUILD)));
    effects.extend(act(
        &mut app,
        UserAction::OpenSettings(Some(flaxative_core::SettingsTab::MyProfile)),
    ));
    effects.extend(act(&mut app, UserAction::CloseSettings));
    // Community settings.
    effects.extend(act(
        &mut app,
        UserAction::Admin(flaxative_core::AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: None,
        }),
    ));
    // Saves that a UI holding a personal draft would send, in the community and everywhere,
    // and a moderator's reset.
    for choice in [personal_choice(), personal_only()] {
        effects.extend(act(
            &mut app,
            UserAction::SaveCosmetics {
                guild: GUILD,
                choice,
            },
        ));
        effects.extend(act(&mut app, UserAction::CosmeticsEverywhere(choice)));
    }
    effects.extend(act(
        &mut app,
        UserAction::ResetMemberCosmetics {
            guild: GUILD,
            user: ADA,
        },
    ));

    assert!(
        requests(&effects).iter().any(|req| req.is_cosmetics()),
        "the store did send cosmetics requests"
    );
    assert_eq!(personal_traffic(&effects), Vec::<String>::new());
    // The community part of the full choice still went out, without its personal part.
    let saves: Vec<Value> = requests(&effects)
        .into_iter()
        .filter(|req| matches!(req, ApiRequest::SetMemberCosmetics { .. }))
        .filter_map(body)
        .collect();
    assert!(
        saves.contains(&json!({"nameplate_id": PLATE.0.to_string()})),
        "{saves:?}"
    );

    // The same save does carry the personal field once a live READY lists the feature: the
    // test above can fail.
    connect(&mut app, "s2", CAPABLE);
    let sent = act(
        &mut app,
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice: personal_choice(),
        },
    );
    assert_eq!(personal_traffic(&sent).len(), 1, "{sent:?}");
}

#[test]
fn no_personal_field_before_this_connections_ready() {
    let mut app = logged_in(true);
    connect(&mut app, "s1", CAPABLE);
    assert!(app.session.personal_nameplates_live());
    // A save in flight finishes, so the next one is not held back.
    let save = |app: &mut App, choice: SetCosmetics| -> Vec<Effect> {
        let effects = act(
            app,
            UserAction::SaveCosmetics {
                guild: GUILD,
                choice,
            },
        );
        for effect in &effects {
            if let Effect::Api { id, .. } = effect {
                app.apply(CoreEvent::EffectFailed {
                    id: *id,
                    error: CoreError::Network("test".to_owned()),
                });
            }
        }
        effects
    };

    // The connection drops and a new one is being made: the flag is still true from s1.
    state(&mut app, GatewayState::Reconnecting);
    let during = save(&mut app, personal_choice());
    assert_eq!(personal_traffic(&during), Vec::<String>::new());
    assert_eq!(
        requests(&during)
            .into_iter()
            .filter_map(body)
            .collect::<Vec<_>>(),
        [json!({"nameplate_id": PLATE.0.to_string()})],
        "the community part leaves alone"
    );
    // A personal-only save does not leave at all, and its outcome says it failed.
    let only = save(&mut app, personal_only());
    assert_eq!(requests(&only).len(), 0, "{only:?}");

    // The new connection's state is live, but its READY has not come yet.
    state(
        &mut app,
        GatewayState::Ready {
            session_id: "s2".to_owned(),
        },
    );
    let before_ready = save(&mut app, personal_choice());
    assert_eq!(personal_traffic(&before_ready), Vec::<String>::new());

    // Its READY lists the feature: the personal field goes with the save.
    app.apply(dispatch("READY", ready_payload("s2", CAPABLE)));
    let after = save(&mut app, personal_choice());
    assert_eq!(
        requests(&after)
            .into_iter()
            .filter_map(body)
            .collect::<Vec<_>>(),
        [
            json!({"nameplate_id": PLATE.0.to_string(), "personal_nameplate_id": PERSONAL.0.to_string()})
        ]
    );
}

/// The stripping itself, for each request that can carry a personal field, and the personal
/// requests: unchanged while live; stripped, or dropped when nothing else is left, otherwise.
#[test]
fn strip_personal_fields_keeps_the_rest() {
    let reset = |personal: bool, nameplate: bool| ApiRequest::ResetMemberCosmetics {
        guild_id: GUILD,
        user_id: ADA,
        reset: ResetCosmetics {
            nameplate,
            name_font: false,
            personal_nameplate: personal,
            flag: false,
        },
    };
    let update = |flags: Option<u32>, name: Option<&str>| ApiRequest::UpdateGuild {
        guild_id: GUILD,
        request: Box::new(GuildUpdateRequest {
            name: name.map(str::to_owned),
            nameplate_flags: flags.map(NameplateFlags::from_bits),
            ..GuildUpdateRequest::default()
        }),
        icon: None,
        banner: None,
        sudo: None,
    };
    let everywhere = ApiRequest::SetCosmeticsEverywhere(personal_choice());
    let save = ApiRequest::SetMemberCosmetics {
        guild_id: GUILD,
        choice: personal_choice(),
    };
    // Live: nothing changes.
    for req in [
        save.clone(),
        everywhere.clone(),
        reset(true, false),
        update(Some(0b111), None),
    ]
    .into_iter()
    .chain(personal_variants())
    {
        let mut copy = req.clone();
        assert!(strip_personal_fields(&mut copy, true), "{req:?}");
        assert_eq!(format!("{copy:?}"), format!("{req:?}"));
    }
    // Not live: the personal part goes.
    let community = SetCosmetics {
        nameplate_id: Patch::Set(PLATE),
        ..SetCosmetics::default()
    };
    let mut copy = save.clone();
    assert!(strip_personal_fields(&mut copy, false));
    assert!(matches!(copy, ApiRequest::SetMemberCosmetics { choice, .. } if choice == community));
    let mut copy = everywhere.clone();
    assert!(strip_personal_fields(&mut copy, false));
    assert!(matches!(copy, ApiRequest::SetCosmeticsEverywhere(choice) if choice == community));
    let mut copy = reset(true, true);
    assert!(strip_personal_fields(&mut copy, false));
    assert!(matches!(
        copy,
        ApiRequest::ResetMemberCosmetics { reset, .. }
            if reset == ResetCosmetics { nameplate: true, name_font: false, personal_nameplate: false, flag: false }
    ));
    let mut copy = update(Some(1), Some("Renamed"));
    assert!(strip_personal_fields(&mut copy, false));
    assert!(matches!(
        &copy,
        ApiRequest::UpdateGuild { request, .. }
            if request.nameplate_flags.is_none() && request.name.as_deref() == Some("Renamed")
    ));
    // Nothing left once the personal part goes: dropped.
    for req in [
        ApiRequest::SetMemberCosmetics {
            guild_id: GUILD,
            choice: personal_only(),
        },
        ApiRequest::SetCosmeticsEverywhere(personal_only()),
        reset(true, false),
        update(Some(1), None),
    ]
    .into_iter()
    .chain(personal_variants())
    {
        let mut copy = req.clone();
        assert!(!strip_personal_fields(&mut copy, false), "{req:?}");
    }
    // A request that never had a personal part is sent as today, even an empty one.
    for req in [
        ApiRequest::SetMemberCosmetics {
            guild_id: GUILD,
            choice: SetCosmetics::default(),
        },
        update(None, None),
        ApiRequest::Me,
    ] {
        let mut copy = req.clone();
        assert!(strip_personal_fields(&mut copy, false), "{req:?}");
        assert_eq!(format!("{copy:?}"), format!("{req:?}"));
    }
}

/// Lesson (c): what the store remembers and sends again does not outlive the capability. A
/// save the UI built while the feature was there, sent after a READY that drops it, carries
/// only the community fields; no personal request is left waiting.
#[test]
fn personal_draft_dropped_when_a_ready_drops_the_feature() {
    let mut app = logged_in(true);
    connect(&mut app, "s1", CAPABLE);
    assert!(app.session.personal_nameplates_live());
    // A personal-only save on its way when the feature goes: its failure is the store's own.
    let pending = act(
        &mut app,
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice: personal_only(),
        },
    );
    assert_eq!(personal_traffic(&pending).len(), 1);

    // The next READY drops the feature.
    let ready = connect(&mut app, "s2", COSMETICS_ONLY);
    assert_eq!(personal_traffic(&ready), Vec::<String>::new());
    assert!(!app.session.personal_nameplates);
    // The answer to the save sent under s1 arrives; the next Save, built from the same draft,
    // sends only the community fields.
    for effect in &pending {
        if let Effect::Api { id, .. } = effect {
            app.apply(CoreEvent::EffectFailed {
                id: *id,
                error: CoreError::Network("gone".to_owned()),
            });
        }
    }
    let next = act(
        &mut app,
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice: personal_choice(),
        },
    );
    assert_eq!(personal_traffic(&next), Vec::<String>::new());
    assert_eq!(
        requests(&next)
            .into_iter()
            .filter_map(body)
            .collect::<Vec<_>>(),
        [json!({"nameplate_id": PLATE.0.to_string()})]
    );
}

/// A personal-only save dropped while not live frees the picker: it is not left saving, and
/// says it failed.
#[test]
fn a_dropped_write_is_answered_as_failed() {
    let mut app = logged_in(true);
    connect(&mut app, "s1", CAPABLE);
    state(&mut app, GatewayState::Reconnecting);
    let effects = act(
        &mut app,
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice: personal_only(),
        },
    );
    assert_eq!(requests(&effects).len(), 0, "{effects:?}");
    assert!(!app.cosmetics.picker_saving(), "not left saving");
    assert!(app.cosmetics.picker.error.is_some(), "the save failed");
}

/// The variant names of `ApiRequest`, read from the store's source.
fn api_request_variants() -> Vec<&'static str> {
    let start = EFFECT_RS
        .find("pub enum ApiRequest {")
        .expect("ApiRequest in effect.rs");
    let body = &EFFECT_RS[start..];
    let body = &body[..body.find("\n}\n").expect("the end of ApiRequest")];
    body.lines()
        .filter_map(|line| line.strip_prefix("    "))
        .filter(|line| line.starts_with(|c: char| c.is_ascii_uppercase()))
        .map(|line| {
            let end = line
                .find(|c: char| !c.is_ascii_alphanumeric())
                .unwrap_or(line.len());
            &line[..end]
        })
        .collect()
}

/// The body of `fn name` in `effect.rs`, up to its closing brace at four spaces.
fn method_body(name: &str) -> &'static str {
    let start = EFFECT_RS
        .find(&format!("pub fn {name}(&self) -> bool {{"))
        .unwrap_or_else(|| panic!("{name} in effect.rs"));
    let body = &EFFECT_RS[start..];
    &body[..body.find("\n    }\n").expect("the end of the method")]
}

/// Decision 1: `needs_personal_nameplates` sorts every variant, with no catch-all arm, as
/// `is_cosmetics` does; the personal requests are both.
#[test]
fn needs_personal_is_exhaustive() {
    let variants = api_request_variants();
    assert!(variants.len() > 100, "the enum was read: {variants:?}");
    for method in ["needs_personal_nameplates", "is_cosmetics"] {
        let body = method_body(method);
        assert!(!body.contains("_ =>"), "{method} has a catch-all arm");
        for name in &variants {
            let named = [
                format!("Self::{name} "),
                format!("Self::{name}\n"),
                format!("Self::{name}("),
                format!("Self::{name},"),
            ]
            .iter()
            .any(|pattern| body.contains(pattern.as_str()));
            assert!(named, "{method} does not place ApiRequest::{name}");
        }
    }
    for req in personal_variants() {
        assert!(req.needs_personal_nameplates(), "{req:?}");
        assert!(
            req.is_cosmetics(),
            "{req:?} is gated on member cosmetics too"
        );
    }
    // The requests that carry personal fields are not personal requests themselves.
    for req in [
        ApiRequest::SetMemberCosmetics {
            guild_id: GUILD,
            choice: personal_choice(),
        },
        ApiRequest::SetCosmeticsEverywhere(personal_choice()),
        ApiRequest::CosmeticsCatalogue,
        ApiRequest::Me,
    ] {
        assert!(!req.needs_personal_nameplates(), "{req:?}");
    }
    // Every personal variant is listed above (by name, so a new one cannot slip past).
    let listed: Vec<String> = personal_variants()
        .iter()
        .map(|req| {
            let debug = format!("{req:?}");
            let end = debug
                .find(|c: char| !c.is_ascii_alphanumeric())
                .unwrap_or(debug.len());
            debug[..end].to_owned()
        })
        .collect();
    for name in variants
        .iter()
        .filter(|name| name.contains("Personal") || name.starts_with("MyGuild"))
    {
        assert!(
            listed.iter().any(|listed| listed == name),
            "ApiRequest::{name} is not in personal_variants()"
        );
    }
}

/// `strip_personal_fields` has a catch-all arm: what keeps it honest is that a personal field
/// lives only in `SetCosmetics`, `ResetCosmetics` and `GuildUpdateRequest`, and every
/// `ApiRequest` variant holding one of them is matched there by name.
#[test]
fn every_request_that_can_carry_a_personal_field_is_stripped() {
    let start = EFFECT_RS
        .find("pub enum ApiRequest {")
        .expect("ApiRequest in effect.rs");
    let body = &EFFECT_RS[start..];
    let body = &body[..body.find("\n}\n").expect("the end of ApiRequest")];
    let strip_start = EFFECT_RS
        .find("pub fn strip_personal_fields(")
        .expect("strip_personal_fields in effect.rs");
    let strip = &EFFECT_RS[strip_start..];
    let strip = &strip[..strip.find("\n}\n").expect("its end")];
    // Each variant's text runs from its name to the next variant's.
    let mut carriers = Vec::new();
    let mut current: Option<(&str, String)> = None;
    for line in body.lines().skip(1) {
        if let Some(rest) = line.strip_prefix("    ")
            && rest.starts_with(|c: char| c.is_ascii_uppercase())
        {
            if let Some(done) = current.take() {
                carriers.push(done);
            }
            let end = rest
                .find(|c: char| !c.is_ascii_alphanumeric())
                .unwrap_or(rest.len());
            current = Some((&rest[..end], String::from(rest)));
        } else if let Some((_, text)) = current.as_mut()
            && !line.trim_start().starts_with("///")
        {
            text.push_str(line);
        }
    }
    carriers.extend(current);
    let holding: Vec<&str> = carriers
        .iter()
        .filter(|(_, text)| {
            ["SetCosmetics", "ResetCosmetics", "GuildUpdateRequest"]
                .iter()
                .any(|ty| text.contains(ty))
        })
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(
        holding,
        [
            "UpdateGuild",
            "SetMemberCosmetics",
            "SetCosmeticsEverywhere",
            "ResetMemberCosmetics"
        ],
        "the requests that can carry a personal field"
    );
    for name in holding {
        assert!(
            strip.contains(&format!("ApiRequest::{name}")),
            "strip_personal_fields does not match ApiRequest::{name}"
        );
    }
}

/// Lesson (b): forgetting media names no URL in `Debug`.
#[test]
fn forget_media_debug_prints_a_count() {
    let urls = vec![
        Url::parse("https://media.example/nameplates/1445000000000000001/5d41402a.webp?size=320")
            .expect("url"),
        Url::parse("https://media.example/nameplates/1445000000000000001/a_5d41402a.webp")
            .expect("url"),
    ];
    let effect = Effect::ForgetMedia(MediaUrls(urls));
    let printed = format!("{effect:?}");
    assert_eq!(printed, "ForgetMedia(2 urls)");
    for secret in ["1445000000000000001", "5d41402a", "http", "media.example"] {
        assert!(!printed.contains(secret), "{printed}");
    }
    assert_eq!(
        format!("{:?}", Effect::ForgetMedia(MediaUrls(Vec::new()))),
        "ForgetMedia(0 urls)"
    );
}

/// The personal requests' `Debug` names no banner, hash or URL (the file is a local one).
#[test]
fn personal_requests_and_answers_debug_names_no_banner() {
    let list: fluxer_proto::models::PersonalNameplates = serde_json::from_str(include_str!(
        "../../../fixtures/cosmetics/personal/my_nameplates.json"
    ))
    .expect("fixture");
    let mine: fluxer_proto::models::MyGuildCosmetics = serde_json::from_str(include_str!(
        "../../../fixtures/cosmetics/personal/my_guild_cosmetics.json"
    ))
    .expect("fixture");
    let answers = [
        ApiResult::PersonalNameplates(list.clone()),
        ApiResult::PersonalNameplateUploaded {
            id: flaxative_core::EffectId(1),
            nameplate: list.nameplates[0].clone(),
        },
        ApiResult::PersonalNameplateReplaced {
            id: flaxative_core::EffectId(2),
            nameplate: list.nameplates[0].clone(),
        },
        ApiResult::PersonalNameplateDeleted {
            id: flaxative_core::EffectId(3),
            slot: 0,
        },
        ApiResult::MyGuildCosmetics {
            id: flaxative_core::EffectId(4),
            guild_id: GUILD,
            cosmetics: mine,
        },
    ];
    let printed: Vec<String> = personal_variants()
        .iter()
        .map(|req| format!("{req:?}"))
        .chain(answers.iter().map(|answer| format!("{answer:?}")))
        .collect();
    for text in &printed {
        for secret in [
            "1445000000000000001",
            "1445000000000000002",
            "5d41402a",
            "7c4a8d09",
            "http",
        ] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }
}
