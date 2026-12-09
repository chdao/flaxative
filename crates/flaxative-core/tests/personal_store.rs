//! The personal name banner store (personal name banners client plan, Task 4; spec §8.1,
//! §8.2, §8.4; Decisions 2–5): the list and limits, the user's choices per community, the
//! upload, replace and delete with their checks and refusals, the save's personal field,
//! "everywhere"'s hidden count, forgetting a member's own banner that was replaced or
//! removed, and the community switch's `nameplate_flags`.
//!
//! Every instance here is a local one (the devserver's address, `127.0.0.1:4567`);
//! `flaxative-core` sends nothing itself, and no effect of these tests is carried out.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flaxative_core::admin::{FieldEdit, FormAction};
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::cosmetics::personal::{PERSONAL_BUSY, PersonalState};
use flaxative_core::cosmetics::{CosmeticsError, EverywhereResult};
use flaxative_core::media_urls::{nameplate_animated, nameplate_still};
use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::cosmetics::{BANNER_REQUEST_SIZE, BANNER_REQUEST_SIZE_1X};
use flaxative_core::{
    AdminAction, ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect,
    EffectId, GatewayState, UserAction,
};
use fluxer_proto::models::{
    AssetHash, EverywhereAccepted, GuildMember, MyGuildCosmetics, NameplateFlags, NameplateRef,
    Patch, PersonalNameplate, PersonalNameplates, SetCosmetics,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Snowflake, Timestamp, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MY_NAMEPLATES: &str = include_str!("../../../fixtures/cosmetics/personal/my_nameplates.json");
const MY_GUILD: &str = include_str!("../../../fixtures/cosmetics/personal/my_guild_cosmetics.json");
const MEMBER_WITH_PERSONAL: &str =
    include_str!("../../../fixtures/cosmetics/personal/member_with_personal.json");
const EVERYWHERE: &str =
    include_str!("../../../fixtures/cosmetics/personal/everywhere_answer.json");

/// The `READY` guild ("Forked"), owned by the user.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The logged-in user and a member of the guild.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// The shared fixtures' personal banners (slot 0 animated, slot 1 still).
const PERSONAL: Snowflake = Snowflake(1_445_000_000_000_000_001);
const PERSONAL_ASSET: &str = "a_5d41402a";
/// A community banner.
const PLATE: Snowflake = Snowflake(1_560_000_000_000_000_101);

const CAPABLE: &[&str] = &[
    "presence_activities",
    "member_cosmetics",
    "personal_nameplates",
];
/// The client's clock: 2026-11-28T12:00:00Z.
const T0: i64 = 1_795_867_200_000;

fn instance() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

fn well_known() -> WellKnown {
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", "ws://127.0.0.1:4567")
        .replace("https://fluxer.forked.io", "http://127.0.0.1:4567");
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    document["features"]["member_cosmetics"] = json!(true);
    document["features"]["personal_nameplates"] = json!(true);
    serde_json::from_value(document).expect("well_known document")
}

fn dispatch(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("well-formed dispatch"))
}

/// The `READY` payload of connection `session`, the guild's `nameplate_flags` as given.
fn ready(session: &str, features: &[&str], flags: u32) -> Value {
    let mut d = serde_json::from_str::<Value>(READY).expect("ready fixture")["d"].clone();
    d["session_id"] = json!(session);
    d["gateway_features"] = json!(features);
    d["guilds"][0]["properties"]["nameplate_flags"] = json!(flags);
    d
}

fn connect(app: &mut App, session: &str, features: &[&str], flags: u32) -> Vec<Effect> {
    let mut effects = app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: session.to_owned(),
    }));
    effects.extend(app.apply(dispatch("READY", ready(session, features, flags))));
    effects
}

/// A store after a live `READY` that lists `personal_nameplates`.
fn app() -> App {
    app_with_flags(0)
}

fn app_with_flags(flags: u32) -> App {
    let mut app = App::new(CoreConfig::new(instance()));
    Arc::make_mut(&mut app.machine).clock =
        Clock::Fixed(Timestamp::from_unix_millis(T0).expect("timestamp"));
    app.notif_settings.set_clock(Clock::Fixed(
        Timestamp::from_unix_millis(T0).expect("timestamp"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login fixture");
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    connect(&mut app, "s1", CAPABLE, flags);
    assert_eq!(app.session.user().map(|user| user.id), Some(ME));
    assert!(app.personal_nameplates_live());
    app
}

fn act(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn requests(effects: &[Effect]) -> Vec<(EffectId, ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req.clone())),
            _ => None,
        })
        .collect()
}

fn count(effects: &[Effect], wanted: impl Fn(&ApiRequest) -> bool) -> usize {
    requests(effects)
        .iter()
        .filter(|(_, req)| wanted(req))
        .count()
}

fn lists(effects: &[Effect]) -> usize {
    count(effects, |req| matches!(req, ApiRequest::PersonalNameplates))
}

fn forgotten(effects: &[Effect]) -> Vec<BTreeSet<Url>> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::ForgetMedia(urls) => Some(urls.0.iter().cloned().collect()),
            _ => None,
        })
        .collect()
}

fn my_nameplates() -> PersonalNameplates {
    serde_json::from_str(MY_NAMEPLATES).expect("my_nameplates fixture")
}

fn png(size: u64) -> FileRef {
    FileRef {
        id: 7,
        source: FileSource::Path("/home/someone/banner.png".into()),
        name: "banner.png".to_owned(),
        size,
        content_type: "image/png".to_owned(),
    }
}

fn personal(slot: u8, asset: &str) -> PersonalNameplate {
    serde_json::from_value(json!({
        "id": PERSONAL.0.to_string(),
        "asset": asset,
        "animated": asset.starts_with("a_"),
        "slot": slot,
        "worn_in_count": 1
    }))
    .expect("personal nameplate")
}

/// The list fetched and answered with the shared fixture.
fn loaded(app: &mut App) {
    let effects = act(app, UserAction::LoadPersonalNameplates);
    assert_eq!(lists(&effects), 1, "{effects:?}");
    app.apply(CoreEvent::Api(ApiResult::PersonalNameplates(
        my_nameplates(),
    )));
    assert!(matches!(
        app.cosmetics.personal,
        PersonalState::Loaded { .. }
    ));
}

/// The one request of `effects` matching `wanted`, by effect id.
fn one(effects: &[Effect], wanted: impl Fn(&ApiRequest) -> bool) -> EffectId {
    let found: Vec<EffectId> = requests(effects)
        .into_iter()
        .filter(|(_, req)| wanted(req))
        .map(|(id, _)| id)
        .collect();
    assert_eq!(found.len(), 1, "{effects:?}");
    found[0]
}

fn fail(app: &mut App, id: EffectId, error: CoreError) {
    app.apply(CoreEvent::EffectFailed { id, error });
}

fn member(user: Snowflake, nameplate: Option<Value>) -> Value {
    let mut member: Value = serde_json::from_str(MEMBER_WITH_PERSONAL).expect("member fixture");
    member["guild_id"] = json!(GUILD.0.to_string());
    member["user"]["id"] = json!(user.0.to_string());
    member["cosmetics"]["nameplate"] = nameplate.unwrap_or(Value::Null);
    member
}

fn personal_ref(asset: &str) -> Value {
    json!({"id": PERSONAL.0.to_string(), "asset": asset, "personal": true})
}

fn community_ref(asset: &str) -> Value {
    json!({"id": PLATE.0.to_string(), "asset": asset})
}

/// The URLs a view asks for a banner at: the still and the animation, at both sizes.
fn urls_of(app: &App, plate: &NameplateRef) -> BTreeSet<Url> {
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        panic!("logged in");
    };
    [BANNER_REQUEST_SIZE, BANNER_REQUEST_SIZE_1X]
        .into_iter()
        .flat_map(|size| {
            [
                nameplate_still(endpoints, plate, size),
                nameplate_animated(endpoints, plate, size),
            ]
        })
        .flatten()
        .collect()
}

fn old_ref() -> NameplateRef {
    NameplateRef {
        id: PERSONAL,
        asset: AssetHash::new(PERSONAL_ASSET).expect("hash"),
        personal: true,
    }
}

#[test]
fn opening_the_picker_loads_once() {
    let mut app = app();
    assert_eq!(app.cosmetics.personal, PersonalState::Unknown);
    let first = act(&mut app, UserAction::LoadPersonalNameplates);
    assert_eq!(lists(&first), 1);
    assert_eq!(app.cosmetics.personal, PersonalState::Loading);
    // A second while it is on its way: none.
    assert_eq!(lists(&act(&mut app, UserAction::LoadPersonalNameplates)), 0);
    app.apply(CoreEvent::Api(ApiResult::PersonalNameplates(
        my_nameplates(),
    )));
    let PersonalState::Loaded { nameplates, limits } = &app.cosmetics.personal else {
        panic!("loaded");
    };
    assert_eq!(nameplates.len(), 2);
    assert_eq!(limits.max_personal_nameplates, 2);
    // Known: none until READY or a write answer.
    assert_eq!(lists(&act(&mut app, UserAction::LoadPersonalNameplates)), 0);
    // A READY forgets it and asks again (the card was in use).
    let ready = connect(&mut app, "s2", CAPABLE, 0);
    assert_eq!(lists(&ready), 1, "{ready:?}");
    assert_eq!(app.cosmetics.personal, PersonalState::Loading);

    // A failure: Failed, and asked again at the next showing.
    let mut failing = app_with_flags(0);
    let effects = act(&mut failing, UserAction::LoadPersonalNameplates);
    let id = one(&effects, |req| {
        matches!(req, ApiRequest::PersonalNameplates)
    });
    fail(&mut failing, id, CoreError::Network("down".to_owned()));
    assert_eq!(failing.cosmetics.personal, PersonalState::Failed);
    assert_eq!(
        lists(&act(&mut failing, UserAction::LoadPersonalNameplates)),
        1
    );

    // Not live (the connection dropped): nothing is asked for.
    let mut offline = app_with_flags(0);
    offline.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    assert!(requests(&act(&mut offline, UserAction::LoadPersonalNameplates)).is_empty());
    assert_eq!(offline.cosmetics.personal, PersonalState::Unknown);
}

#[test]
fn sheet_loads_my_guild_cosmetics_once_per_open() {
    let mut app = app();
    let is_mine = |req: &ApiRequest| matches!(req, ApiRequest::MyGuildCosmetics { guild_id } if *guild_id == GUILD);
    let first = act(&mut app, UserAction::LoadMyGuildCosmetics { guild: GUILD });
    assert_eq!(count(&first, is_mine), 1);
    let asked = one(&first, is_mine);
    assert_eq!(
        count(
            &act(&mut app, UserAction::LoadMyGuildCosmetics { guild: GUILD }),
            is_mine
        ),
        0,
        "on its way"
    );
    let mine: MyGuildCosmetics = serde_json::from_str(MY_GUILD).expect("fixture");
    app.apply(CoreEvent::Api(ApiResult::MyGuildCosmetics {
        id: asked,
        guild_id: GUILD,
        cosmetics: mine.clone(),
    }));
    assert_eq!(app.cosmetics.my_guild.get(&GUILD), Some(&mine));
    assert_eq!(
        count(
            &act(&mut app, UserAction::LoadMyGuildCosmetics { guild: GUILD }),
            is_mine
        ),
        0,
        "known"
    );
    // A community the account is not in: nothing.
    let elsewhere = Snowflake(1_533_494_601_170_563_073);
    assert!(
        requests(&act(
            &mut app,
            UserAction::LoadMyGuildCosmetics { guild: elsewhere }
        ))
        .is_empty()
    );
    // A save there forgets it and asks again.
    let save = act(
        &mut app,
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice: SetCosmetics {
                personal_nameplate_id: Patch::Set(PERSONAL),
                ..SetCosmetics::default()
            },
        },
    );
    let id = one(&save, |req| {
        matches!(req, ApiRequest::SetMemberCosmetics { .. })
    });
    let member: GuildMember =
        serde_json::from_value(member(ME, Some(personal_ref(PERSONAL_ASSET)))).expect("member");
    let answer = app.apply(CoreEvent::Api(ApiResult::MemberCosmeticsSaved {
        id,
        guild_id: GUILD,
        member: Box::new(member),
    }));
    assert!(!app.cosmetics.my_guild.contains_key(&GUILD));
    assert_eq!(count(&answer, is_mine), 1, "{answer:?}");
    // READY forgets every community's.
    app.apply(CoreEvent::Api(ApiResult::MyGuildCosmetics {
        id: one(&answer, is_mine),
        guild_id: GUILD,
        cosmetics: mine,
    }));
    connect(&mut app, "s2", CAPABLE, 0);
    assert!(app.cosmetics.my_guild.is_empty());
}

#[test]
fn upload_replace_delete_refresh_the_list() {
    let mut app = app();
    loaded(&mut app);

    let upload = act(
        &mut app,
        UserAction::UploadPersonalNameplate { file: png(2_000) },
    );
    let id = one(&upload, |req| {
        matches!(req, ApiRequest::UploadPersonalNameplate { .. })
    });
    assert!(app.cosmetics.personal_busy());
    let answer = app.apply(CoreEvent::Api(ApiResult::PersonalNameplateUploaded {
        id,
        nameplate: personal(0, PERSONAL_ASSET),
    }));
    assert_eq!(lists(&answer), 1, "{answer:?}");
    assert!(!app.cosmetics.personal_busy());

    let replace = act(
        &mut app,
        UserAction::ReplacePersonalNameplate {
            slot: 0,
            file: png(2_000),
        },
    );
    let id = one(&replace, |req| {
        matches!(req, ApiRequest::ReplacePersonalNameplate { slot: 0, .. })
    });
    let answer = app.apply(CoreEvent::Api(ApiResult::PersonalNameplateReplaced {
        id,
        nameplate: personal(0, "a_99887766"),
    }));
    // The refresh sent after the upload is still on its way: this answer asks again once
    // that one comes, so the list ends up fresh.
    assert_eq!(lists(&answer), 0, "{answer:?}");
    let after = app.apply(CoreEvent::Api(ApiResult::PersonalNameplates(
        my_nameplates(),
    )));
    assert_eq!(lists(&after), 1, "{after:?}");
    app.apply(CoreEvent::Api(ApiResult::PersonalNameplates(
        my_nameplates(),
    )));

    let delete = act(&mut app, UserAction::DeletePersonalNameplate { slot: 1 });
    let id = one(&delete, |req| {
        matches!(req, ApiRequest::DeletePersonalNameplate { slot: 1 })
    });
    let answer = app.apply(CoreEvent::Api(ApiResult::PersonalNameplateDeleted {
        id,
        slot: 1,
    }));
    assert_eq!(lists(&answer), 1, "{answer:?}");
    let PersonalState::Loaded { nameplates, .. } = &app.cosmetics.personal else {
        panic!("loaded");
    };
    assert!(
        nameplates.iter().all(|plate| plate.slot != 1),
        "kept in step"
    );
}

/// #1546: the upload's body progress is the card's, as bytes of the picked file; another
/// request's is not; it never goes back; it ends with the answer.
#[test]
fn upload_progress_is_in_bytes_of_the_file() {
    let mut app = app();
    loaded(&mut app);
    assert!(app.cosmetics.personal_progress().is_none());
    let upload = act(
        &mut app,
        UserAction::UploadPersonalNameplate { file: png(3_000) },
    );
    let id = one(&upload, |req| {
        matches!(req, ApiRequest::UploadPersonalNameplate { .. })
    });
    assert_eq!(app.cosmetics.personal_progress(), Some((0, 3_000)));
    // The body is the file's `data:` URI: 4_000 bytes for 3_000.
    app.apply(CoreEvent::RequestProgress {
        id,
        sent: 2_000,
        total: 4_000,
    });
    assert_eq!(app.cosmetics.personal_progress(), Some((1_500, 3_000)));
    app.apply(CoreEvent::RequestProgress {
        id: EffectId(id.0 + 1_000),
        sent: 4_000,
        total: 4_000,
    });
    assert_eq!(app.cosmetics.personal_progress(), Some((1_500, 3_000)));
    app.apply(CoreEvent::RequestProgress {
        id,
        sent: 1_000,
        total: 4_000,
    });
    assert_eq!(
        app.cosmetics.personal_progress(),
        Some((1_500, 3_000)),
        "never back"
    );
    app.apply(CoreEvent::RequestProgress {
        id,
        sent: 4_000,
        total: 4_000,
    });
    assert_eq!(app.cosmetics.personal_progress(), Some((3_000, 3_000)));
    app.apply(CoreEvent::Api(ApiResult::PersonalNameplateUploaded {
        id,
        nameplate: personal(0, PERSONAL_ASSET),
    }));
    assert!(app.cosmetics.personal_progress().is_none(), "answered");
    // A failure ends it too.
    let replace = act(
        &mut app,
        UserAction::ReplacePersonalNameplate {
            slot: 0,
            file: png(2_000),
        },
    );
    let id = one(&replace, |req| {
        matches!(req, ApiRequest::ReplacePersonalNameplate { .. })
    });
    assert_eq!(app.cosmetics.personal_progress(), Some((0, 2_000)));
    fail(&mut app, id, CoreError::Network("offline".to_owned()));
    assert!(app.cosmetics.personal_progress().is_none(), "failed");
}

#[test]
fn one_write_at_a_time() {
    let mut app = app();
    loaded(&mut app);
    let first = act(&mut app, UserAction::DeletePersonalNameplate { slot: 0 });
    assert_eq!(requests(&first).len(), 1);
    let second = act(&mut app, UserAction::DeletePersonalNameplate { slot: 1 });
    assert!(requests(&second).is_empty(), "busy");
}

/// Every upload, replace and delete the store takes is counted, sent, refused or ignored
/// (personal name banners client plan, Task 8): the card notes the count at its press, and
/// a snapshot that has not counted that press yet closes or reopens nothing.
#[test]
fn personal_writes_count_every_write_action() {
    let mut app = app();
    loaded(&mut app);
    let start = app.cosmetics.personal_writes();
    act(&mut app, UserAction::DeletePersonalNameplate { slot: 0 });
    assert_eq!(app.cosmetics.personal_writes(), start + 1);
    // Busy: ignored, still counted.
    act(
        &mut app,
        UserAction::UploadPersonalNameplate { file: png(2_000) },
    );
    act(
        &mut app,
        UserAction::ReplacePersonalNameplate {
            slot: 0,
            file: png(2_000),
        },
    );
    assert_eq!(app.cosmetics.personal_writes(), start + 3);
    // A load is not a write.
    act(&mut app, UserAction::LoadPersonalNameplates);
    assert_eq!(app.cosmetics.personal_writes(), start + 3);
}

#[test]
fn type_and_size_are_checked_before_sending() {
    let mut app = app();
    loaded(&mut app);
    // Over the list's `upload_max_bytes` (8 MiB since 2026-11-28; the fixture's).
    let effects = act(
        &mut app,
        UserAction::UploadPersonalNameplate {
            file: png(8 * 1024 * 1024 + 1),
        },
    );
    assert!(requests(&effects).is_empty());
    assert_eq!(
        app.cosmetics.personal_error(),
        Some(&CosmeticsError::Other(
            "Banner file is too large. Choose a file smaller than 8MB.".to_owned()
        ))
    );
    // An unknown type, for a replace too.
    let mut svg = png(2_000);
    svg.content_type = "image/svg+xml".to_owned();
    let effects = act(
        &mut app,
        UserAction::ReplacePersonalNameplate { slot: 0, file: svg },
    );
    assert!(requests(&effects).is_empty());
    assert!(matches!(
        app.cosmetics.personal_error(),
        Some(CosmeticsError::Other(text)) if text == flaxative_core::chat::dms::INVALID_IMAGE_MESSAGE
    ));
    // A good file goes, and the refusal is forgotten.
    let effects = act(
        &mut app,
        UserAction::UploadPersonalNameplate { file: png(2_000) },
    );
    assert_eq!(requests(&effects).len(), 1);
    assert_eq!(app.cosmetics.personal_error(), None);
}

/// A write refused with `error`, as the card shows it.
fn refused(error: CoreError) -> Option<CosmeticsError> {
    let mut app = app();
    loaded(&mut app);
    let effects = act(
        &mut app,
        UserAction::UploadPersonalNameplate { file: png(2_000) },
    );
    let id = one(&effects, |req| {
        matches!(req, ApiRequest::UploadPersonalNameplate { .. })
    });
    fail(&mut app, id, error);
    assert!(!app.cosmetics.personal_busy());
    app.cosmetics.personal_error().cloned()
}

fn http(status: u16, code: &str) -> CoreError {
    CoreError::Http {
        status,
        code: Some(code.to_owned()),
        message: "refused".to_owned(),
    }
}

#[test]
fn max_personal_maps_to_its_error() {
    assert_eq!(
        refused(http(400, "MAX_PERSONAL_NAMEPLATES")),
        Some(CosmeticsError::MaxPersonal)
    );
}

#[test]
fn busy_503_maps_to_busy_with_its_wait() {
    let error = refused(CoreError::Unavailable {
        retry_after: Duration::from_secs(5),
        code: Some("SERVICE_UNAVAILABLE".to_owned()),
        message: "busy".to_owned(),
    });
    let refused_at = Timestamp::from_unix_millis(T0).expect("timestamp");
    assert_eq!(
        error,
        Some(CosmeticsError::Busy {
            retry_after: Duration::from_secs(5),
            refused_at,
        })
    );
    let later = Timestamp::from_unix_millis(T0 + 2_000).expect("timestamp");
    assert_eq!(
        error.expect("refused").retry_in(later),
        Some(Duration::from_secs(3))
    );
    assert_eq!(
        PERSONAL_BUSY,
        "Your old banner is still being removed. Try again in a moment."
    );
}

#[test]
fn blocked_maps_to_blocked() {
    assert_eq!(
        refused(http(403, "NAMEPLATE_BLOCKED_IN_GUILD")),
        Some(CosmeticsError::Blocked)
    );
}

#[test]
fn unknown_maps_to_unknown() {
    assert_eq!(
        refused(http(404, "UNKNOWN_NAMEPLATE")),
        Some(CosmeticsError::Unknown)
    );
}

#[test]
fn rate_limited_maps_to_rate_limited() {
    assert_eq!(
        refused(CoreError::RateLimited {
            retry_after: Duration::from_secs(30),
        }),
        Some(CosmeticsError::RateLimited {
            retry_after: Some(Duration::from_secs(30)),
            refused_at: Timestamp::from_unix_millis(T0).expect("timestamp"),
        })
    );
}

#[test]
fn save_sends_personal_with_the_community_fields() {
    let mut app = app();
    let choice = SetCosmetics {
        nameplate_id: Patch::Set(PLATE),
        name_font_id: Patch::Keep,
        personal_nameplate_id: Patch::Set(PERSONAL),
        flag: fluxer_proto::models::Patch::Keep,
        preset: fluxer_proto::models::Patch::Keep,
    };
    let effects = act(
        &mut app,
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice,
        },
    );
    let sent: Vec<Value> = requests(&effects)
        .into_iter()
        .filter_map(|(_, req)| match req {
            ApiRequest::SetMemberCosmetics { choice, .. } => {
                Some(serde_json::to_value(choice).expect("body"))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        sent,
        [
            json!({"nameplate_id": PLATE.0.to_string(), "personal_nameplate_id": PERSONAL.0.to_string()})
        ]
    );
    // Taking it off here: `null`.
    let effects = act(
        &mut app,
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice: SetCosmetics {
                personal_nameplate_id: Patch::Clear,
                ..SetCosmetics::default()
            },
        },
    );
    let sent: Vec<Value> = requests(&effects)
        .into_iter()
        .filter_map(|(_, req)| match req {
            ApiRequest::SetMemberCosmetics { choice, .. } => {
                Some(serde_json::to_value(choice).expect("body"))
            }
            _ => None,
        })
        .collect();
    assert_eq!(sent, [json!({"personal_nameplate_id": null})]);
}

#[test]
fn everywhere_result_counts_hidden() {
    let mut app = app();
    let effects = act(
        &mut app,
        UserAction::CosmeticsEverywhere(SetCosmetics {
            personal_nameplate_id: Patch::Set(PERSONAL),
            ..SetCosmetics::default()
        }),
    );
    let id = one(&effects, |req| {
        matches!(req, ApiRequest::SetCosmeticsEverywhere(_))
    });
    let accepted: EverywhereAccepted = serde_json::from_str(EVERYWHERE).expect("fixture");
    app.apply(CoreEvent::Api(ApiResult::CosmeticsEverywhere {
        id,
        accepted,
    }));
    assert_eq!(
        app.cosmetics.everywhere,
        Some(EverywhereResult {
            applied: 5,
            skipped: 1,
            hidden: 1,
        })
    );
}

/// Review Focus 3: a member's own banner that was replaced or removed does not stay on this
/// client.
#[test]
fn replace_forgets_the_old_urls() {
    let mut app = app();
    let old = urls_of(&app, &old_ref());
    assert_eq!(old.len(), 4, "still and animated at both sizes: {old:?}");

    // Ada wears it; a GUILD_MEMBER_UPDATE replaces the picture.
    let first = app.apply(dispatch(
        "GUILD_MEMBER_UPDATE",
        member(ADA, Some(personal_ref(PERSONAL_ASSET))),
    ));
    assert_eq!(forgotten(&first), Vec::<BTreeSet<Url>>::new());
    let replaced = app.apply(dispatch(
        "GUILD_MEMBER_UPDATE",
        member(ADA, Some(personal_ref("a_99887766"))),
    ));
    assert_eq!(forgotten(&replaced), std::slice::from_ref(&old));
    // The same again: nothing more.
    let again = app.apply(dispatch(
        "GUILD_MEMBER_UPDATE",
        member(ADA, Some(personal_ref("a_99887766"))),
    ));
    assert_eq!(forgotten(&again), Vec::<BTreeSet<Url>>::new());

    // A removal: the ref is gone.
    let new_ref = NameplateRef {
        asset: AssetHash::new("a_99887766").expect("hash"),
        ..old_ref()
    };
    let removed = app.apply(dispatch("GUILD_MEMBER_UPDATE", member(ADA, None)));
    assert_eq!(forgotten(&removed), [urls_of(&app, &new_ref)]);

    // A member list row replaced by a community banner (the fallback, the community hid them).
    app.apply(dispatch(
        "GUILD_MEMBER_ADD",
        member(ADA, Some(personal_ref(PERSONAL_ASSET))),
    ));
    let fallback = app.apply(dispatch(
        "GUILD_MEMBER_UPDATE",
        member(ADA, Some(community_ref("5e6f7a8b"))),
    ));
    assert_eq!(forgotten(&fallback), std::slice::from_ref(&old));

    // The user's own replace answer: their old picture.
    loaded(&mut app);
    let replace = act(
        &mut app,
        UserAction::ReplacePersonalNameplate {
            slot: 0,
            file: png(2_000),
        },
    );
    let id = one(&replace, |req| {
        matches!(req, ApiRequest::ReplacePersonalNameplate { .. })
    });
    let answer = app.apply(CoreEvent::Api(ApiResult::PersonalNameplateReplaced {
        id,
        nameplate: personal(0, "a_11223344"),
    }));
    assert_eq!(forgotten(&answer), std::slice::from_ref(&old));
    // And their delete answer: the picture of that slot.
    app.apply(CoreEvent::Api(ApiResult::PersonalNameplates(
        my_nameplates(),
    )));
    let delete = act(&mut app, UserAction::DeletePersonalNameplate { slot: 0 });
    let id = one(&delete, |req| {
        matches!(req, ApiRequest::DeletePersonalNameplate { .. })
    });
    let answer = app.apply(CoreEvent::Api(ApiResult::PersonalNameplateDeleted {
        id,
        slot: 0,
    }));
    assert_eq!(forgotten(&answer), [old]);
}

/// Review Focus 3: a community or instance banner's picture never changes; nothing is
/// forgotten for it.
#[test]
fn community_banner_change_forgets_nothing() {
    let mut app = app();
    let mut effects = app.apply(dispatch(
        "GUILD_MEMBER_UPDATE",
        member(ADA, Some(community_ref("5e6f7a8b"))),
    ));
    effects.extend(app.apply(dispatch(
        "GUILD_MEMBER_UPDATE",
        member(ADA, Some(community_ref("a_1f2e3d4c"))),
    )));
    effects.extend(app.apply(dispatch("GUILD_MEMBER_UPDATE", member(ADA, None))));
    effects.extend(app.apply(dispatch(
        "GUILD_MEMBER_UPDATE",
        member(ADA, Some(personal_ref(PERSONAL_ASSET))),
    )));
    assert_eq!(forgotten(&effects), Vec::<BTreeSet<Url>>::new());
    // A member who leaves keeps their banner elsewhere: nothing is forgotten either.
    let left = app.apply(dispatch(
        "GUILD_MEMBER_REMOVE",
        json!({"guild_id": GUILD.0.to_string(), "user": {"id": ADA.0.to_string(), "username": "ada", "discriminator": "0001"}}),
    ));
    assert_eq!(forgotten(&left), Vec::<BTreeSet<Url>>::new());
}

/// Review Focus 2, the store half (lesson c): the guild store keeps every bit the server
/// sends; the switch writes bit 0 only, the one bit the server takes (the fork's
/// `PersonalDisplaySwitch.prepare` refuses any other with `INVALID_FORM_BODY` and keeps the
/// stored ones), so the bits it does not know survive on the server.
#[test]
fn nameplate_flags_unknown_bits_survive_the_round_trip() {
    let mut app = app_with_flags(0b110);
    let flags = |app: &App| app.guilds.by_id[&GUILD].guild.nameplate_flags.bits();
    assert_eq!(flags(&app), 0b110);
    let mut guild: Value = serde_json::from_str::<Value>(READY).expect("ready fixture")["d"]
        ["guilds"][0]["properties"]
        .clone();
    guild["nameplate_flags"] = json!(0b100);
    app.apply(dispatch("GUILD_UPDATE", guild.clone()));
    assert_eq!(flags(&app), 0b100);

    act(
        &mut app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(flaxative_core::admin::guild::GuildTab::Moderation),
        }),
    );
    act(
        &mut app,
        UserAction::Admin(AdminAction::Form(FormAction::Edit(
            FieldEdit::ShowPersonalBanners(false),
        ))),
    );
    let saved = act(
        &mut app,
        UserAction::Admin(AdminAction::Form(FormAction::Save)),
    );
    let bodies: Vec<Value> = requests(&saved)
        .into_iter()
        .filter_map(|(_, req)| match req {
            ApiRequest::UpdateGuild { request, .. } => {
                Some(serde_json::to_value(&*request).expect("body"))
            }
            _ => None,
        })
        .collect();
    assert_eq!(bodies, [json!({"nameplate_flags": 1})]);
    // The server keeps bit 2 and sets bit 0: its answer and GUILD_UPDATE bring 0b101 back.
    guild["nameplate_flags"] = json!(0b101);
    let answer: fluxer_proto::Guild = serde_json::from_value(guild.clone()).expect("guild");
    app.apply(CoreEvent::Api(ApiResult::GuildUpdated(Box::new(answer))));
    app.apply(dispatch("GUILD_UPDATE", guild.clone()));
    assert_eq!(flags(&app), 0b101);
    assert!(
        app.guilds.by_id[&GUILD]
            .guild
            .nameplate_flags
            .hide_personal()
    );

    // On again: bit 0 cleared, 0 sent.
    act(
        &mut app,
        UserAction::Admin(AdminAction::Form(FormAction::Edit(
            FieldEdit::ShowPersonalBanners(true),
        ))),
    );
    let saved = act(
        &mut app,
        UserAction::Admin(AdminAction::Form(FormAction::Save)),
    );
    let bodies: Vec<Value> = requests(&saved)
        .into_iter()
        .filter_map(|(_, req)| match req {
            ApiRequest::UpdateGuild { request, .. } => {
                Some(serde_json::to_value(&*request).expect("body"))
            }
            _ => None,
        })
        .collect();
    assert_eq!(bodies, [json!({"nameplate_flags": 0})]);
    assert_eq!(
        NameplateFlags::from_bits(0b101)
            .with_hide_personal(false)
            .bits(),
        0b100
    );
}

/// Without the capability the switch does nothing: the form stays clean, nothing is sent.
#[test]
fn switch_needs_the_capability() {
    let mut app = App::new(CoreConfig::new(instance()));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login fixture");
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    connect(
        &mut app,
        "s1",
        &["presence_activities", "member_cosmetics"],
        0,
    );
    act(
        &mut app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(flaxative_core::admin::guild::GuildTab::Moderation),
        }),
    );
    act(
        &mut app,
        UserAction::Admin(AdminAction::Form(FormAction::Edit(
            FieldEdit::ShowPersonalBanners(false),
        ))),
    );
    let saved = act(
        &mut app,
        UserAction::Admin(AdminAction::Form(FormAction::Save)),
    );
    assert!(requests(&saved).is_empty());
    let model = flaxative_core::admin::guild::settings_model(&app).expect("open");
    let flaxative_core::admin::guild::GuildPage::Moderation(moderation) = model.page else {
        panic!("moderation");
    };
    assert_eq!(moderation.name_banners, None);
}

/// A capture of every `tracing` event, at every level, as text.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<String>>);

struct Fields<'a>(&'a mut String);

impl tracing::field::Visit for Fields<'_> {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let _ = write!(self.0, " {}={value:?}", field.name());
    }
}

impl tracing::Subscriber for Capture {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut text = self.0.lock().expect("capture");
        span.record(&mut Fields(&mut text));
        text.push('\n');
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut text = self.0.lock().expect("capture");
        values.record(&mut Fields(&mut text));
        text.push('\n');
    }
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut text = self.0.lock().expect("capture");
        event.record(&mut Fields(&mut text));
        text.push('\n');
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// Review Focus 6, lesson b: no log line of the store names a banner id, a hash or a media
/// URL, whatever it does with personal banners.
#[test]
fn personal_logs_name_no_banner() {
    let capture = Capture::default();
    let mut effects = Vec::new();
    tracing::subscriber::with_default(capture.clone(), || {
        let mut app = app();
        loaded(&mut app);
        effects.extend(act(
            &mut app,
            UserAction::LoadMyGuildCosmetics { guild: GUILD },
        ));
        for (asset, user) in [
            (PERSONAL_ASSET, ADA),
            ("a_99887766", ADA),
            (PERSONAL_ASSET, ME),
        ] {
            effects.extend(app.apply(dispatch(
                "GUILD_MEMBER_UPDATE",
                member(user, Some(personal_ref(asset))),
            )));
        }
        effects.extend(app.apply(dispatch("GUILD_MEMBER_UPDATE", member(ADA, None))));
        let upload = act(
            &mut app,
            UserAction::UploadPersonalNameplate { file: png(2_000) },
        );
        let id = one(&upload, |req| {
            matches!(req, ApiRequest::UploadPersonalNameplate { .. })
        });
        fail(&mut app, id, http(400, "MAX_PERSONAL_NAMEPLATES"));
        let replace = act(
            &mut app,
            UserAction::ReplacePersonalNameplate {
                slot: 0,
                file: png(2_000),
            },
        );
        let id = one(&replace, |req| {
            matches!(req, ApiRequest::ReplacePersonalNameplate { .. })
        });
        effects.extend(
            app.apply(CoreEvent::Api(ApiResult::PersonalNameplateReplaced {
                id,
                nameplate: personal(0, "a_11223344"),
            })),
        );
        let delete = act(&mut app, UserAction::DeletePersonalNameplate { slot: 0 });
        let id = one(&delete, |req| {
            matches!(req, ApiRequest::DeletePersonalNameplate { .. })
        });
        effects.extend(
            app.apply(CoreEvent::Api(ApiResult::PersonalNameplateDeleted {
                id,
                slot: 0,
            })),
        );
        // A personal request held back while offline logs too.
        app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
        act(
            &mut app,
            UserAction::SaveCosmetics {
                guild: GUILD,
                choice: SetCosmetics {
                    personal_nameplate_id: Patch::Set(PERSONAL),
                    ..SetCosmetics::default()
                },
            },
        );
        tracing::info!("the capture works");
    });
    let text = capture.0.lock().expect("capture").clone();
    assert!(text.contains("the capture works"), "{text}");
    assert!(!forgotten(&effects).is_empty(), "the scenario did forget");
    for secret in [
        PERSONAL.0.to_string(),
        "1445000000000000002".to_owned(),
        "5d41402a".to_owned(),
        "99887766".to_owned(),
        "11223344".to_owned(),
        "7c4a8d09".to_owned(),
        "nameplates/".to_owned(),
    ] {
        assert!(!text.contains(&secret), "{secret} in the log:\n{text}");
    }
    // Nor does the Debug of the effects or of the store.
    let debug = format!("{effects:?}");
    for secret in ["5d41402a", "99887766", "nameplates/"] {
        assert!(!debug.contains(secret), "{secret} in {debug}");
    }
}

const WITHOUT_PERSONAL: &[&str] = &["presence_activities", "member_cosmetics"];

/// Review finding: a write on its way when a `READY` drops the feature leaves nothing behind
/// that keeps the card busy once a later `READY` grants it again.
#[test]
fn write_in_flight_across_a_ready_without_the_feature_does_not_stay_busy() {
    for write in [
        UserAction::UploadPersonalNameplate { file: png(2_000) },
        UserAction::ReplacePersonalNameplate {
            slot: 0,
            file: png(2_000),
        },
        UserAction::DeletePersonalNameplate { slot: 0 },
    ] {
        let mut app = app();
        loaded(&mut app);
        let sent = act(&mut app, write.clone());
        let id = one(&sent, |req| req.needs_personal_nameplates());
        assert!(app.cosmetics.personal_busy());
        // A rolling deploy: the next node's READY lacks the feature.
        connect(&mut app, "s2", WITHOUT_PERSONAL, 0);
        // The answer still comes.
        let answer = match &write {
            UserAction::UploadPersonalNameplate { .. } => ApiResult::PersonalNameplateUploaded {
                id,
                nameplate: personal(0, PERSONAL_ASSET),
            },
            UserAction::ReplacePersonalNameplate { .. } => ApiResult::PersonalNameplateReplaced {
                id,
                nameplate: personal(0, "a_99887766"),
            },
            _ => ApiResult::PersonalNameplateDeleted { id, slot: 0 },
        };
        app.apply(CoreEvent::Api(answer));
        connect(&mut app, "s3", CAPABLE, 0);
        assert!(!app.cosmetics.personal_busy(), "{write:?}");
        let upload = act(
            &mut app,
            UserAction::UploadPersonalNameplate { file: png(2_000) },
        );
        assert_eq!(
            count(&upload, |req| matches!(
                req,
                ApiRequest::UploadPersonalNameplate { .. }
            )),
            1,
            "{write:?}: {upload:?}"
        );
    }
}

/// A second community the members also share.
const GUILD_2: Snowflake = Snowflake(1_554_245_914_976_059_393);

fn member_in(guild: Snowflake, user: Snowflake, nameplate: Option<Value>) -> Value {
    let mut member = member(user, nameplate);
    member["guild_id"] = json!(guild.0.to_string());
    member
}

/// Review Focus 3, the "forgotten needlessly" half: a picture one community stops showing
/// stays while another community's rows, or the user's own card, still show it, and goes
/// once nothing in the store shows it any more.
#[test]
fn picture_still_shown_elsewhere_is_not_forgotten() {
    let mut app = app();
    let old = urls_of(&app, &old_ref());
    for guild in [GUILD, GUILD_2] {
        app.apply(dispatch(
            "GUILD_MEMBER_UPDATE",
            member_in(guild, ADA, Some(personal_ref(PERSONAL_ASSET))),
        ));
    }
    // GUILD hides members' own banners: Ada's row there falls back; GUILD_2 still shows it.
    let hidden = app.apply(dispatch(
        "GUILD_MEMBER_UPDATE",
        member_in(GUILD, ADA, Some(community_ref("5e6f7a8b"))),
    ));
    assert_eq!(forgotten(&hidden), Vec::<BTreeSet<Url>>::new());
    // GUILD_2 stops too: now nothing shows it.
    let gone = app.apply(dispatch(
        "GUILD_MEMBER_UPDATE",
        member_in(GUILD_2, ADA, None),
    ));
    assert_eq!(forgotten(&gone), std::slice::from_ref(&old));

    // The user's own banner: the card's list still draws it after a community hides it.
    loaded(&mut app);
    app.apply(dispatch(
        "GUILD_MEMBER_UPDATE",
        member_in(GUILD, ME, Some(personal_ref(PERSONAL_ASSET))),
    ));
    let own_hidden = app.apply(dispatch(
        "GUILD_MEMBER_UPDATE",
        member_in(GUILD, ME, Some(community_ref("5e6f7a8b"))),
    ));
    assert_eq!(forgotten(&own_hidden), Vec::<BTreeSet<Url>>::new());
}

fn slots(app: &App) -> Vec<(u8, String)> {
    let PersonalState::Loaded { nameplates, .. } = &app.cosmetics.personal else {
        panic!("loaded: {:?}", app.cosmetics.personal);
    };
    nameplates
        .iter()
        .map(|plate| (plate.slot, plate.asset.to_string()))
        .collect()
}

/// A list request on its way when `write` is answered: the upload's own refresh is sent
/// and left unanswered, then `write` goes and its answer comes first.
fn write_overtakes_a_list(
    app: &mut App,
    write: UserAction,
    answer: impl Fn(EffectId) -> ApiResult,
) {
    loaded(app);
    let upload = act(
        app,
        UserAction::UploadPersonalNameplate { file: png(2_000) },
    );
    let id = one(&upload, |req| {
        matches!(req, ApiRequest::UploadPersonalNameplate { .. })
    });
    let refresh = app.apply(CoreEvent::Api(ApiResult::PersonalNameplateUploaded {
        id,
        nameplate: personal(0, PERSONAL_ASSET),
    }));
    assert_eq!(lists(&refresh), 1, "L1 on its way");
    let sent = act(app, write);
    let id = one(&sent, |req| req.needs_personal_nameplates());
    let answered = app.apply(CoreEvent::Api(answer(id)));
    assert_eq!(lists(&answered), 0, "after L1: {answered:?}");
}

/// Review finding: a list answer that predates a write's answer is not applied; the list is
/// asked again and the next answer is.
#[test]
fn stale_list_after_delete_does_not_bring_the_banner_back() {
    let mut app = app();
    write_overtakes_a_list(
        &mut app,
        UserAction::DeletePersonalNameplate { slot: 1 },
        |id| ApiResult::PersonalNameplateDeleted { id, slot: 1 },
    );
    assert_eq!(slots(&app), [(0, PERSONAL_ASSET.to_owned())]);
    // L1, handled by the server before the delete, still lists slot 1.
    let stale = app.apply(CoreEvent::Api(ApiResult::PersonalNameplates(
        my_nameplates(),
    )));
    assert_eq!(lists(&stale), 1, "asked again: {stale:?}");
    assert_eq!(
        slots(&app),
        [(0, PERSONAL_ASSET.to_owned())],
        "not restored"
    );
    let mut fresh = my_nameplates();
    fresh.nameplates.retain(|plate| plate.slot != 1);
    app.apply(CoreEvent::Api(ApiResult::PersonalNameplates(fresh)));
    assert_eq!(slots(&app), [(0, PERSONAL_ASSET.to_owned())]);
}

#[test]
fn stale_list_after_replace_does_not_bring_the_old_picture_back() {
    let mut app = app();
    write_overtakes_a_list(
        &mut app,
        UserAction::ReplacePersonalNameplate {
            slot: 0,
            file: png(2_000),
        },
        |id| ApiResult::PersonalNameplateReplaced {
            id,
            nameplate: personal(0, "a_99887766"),
        },
    );
    let stale = app.apply(CoreEvent::Api(ApiResult::PersonalNameplates(
        my_nameplates(),
    )));
    assert_eq!(lists(&stale), 1, "asked again: {stale:?}");
    assert_eq!(slots(&app)[0], (0, "a_99887766".to_owned()), "not restored");
}

/// A list answer that drops or changes a banner the previous list held (another device's
/// delete or replace) forgets its old picture.
#[test]
fn list_answer_forgets_what_the_previous_list_held() {
    let mut app = app();
    loaded(&mut app);
    let mut fresh = my_nameplates();
    fresh.nameplates.retain(|plate| plate.slot != 1);
    fresh.nameplates[0] = personal(0, "a_99887766");
    // A READY asks again; its answer holds another device's replace and delete.
    let ready = connect(&mut app, "s2", CAPABLE, 0);
    assert_eq!(lists(&ready), 1);
    let answer = app.apply(CoreEvent::Api(ApiResult::PersonalNameplates(fresh.clone())));
    let still = NameplateRef {
        id: Snowflake(1_445_000_000_000_000_002),
        asset: AssetHash::new("7c4a8d09").expect("hash"),
        personal: true,
    };
    let mut expected = urls_of(&app, &old_ref());
    expected.extend(urls_of(&app, &still));
    assert_eq!(forgotten(&answer), [expected]);
    // The same list again: nothing more.
    let ready = connect(&mut app, "s3", CAPABLE, 0);
    assert_eq!(lists(&ready), 1);
    let again = app.apply(CoreEvent::Api(ApiResult::PersonalNameplates(fresh)));
    assert_eq!(forgotten(&again), Vec::<BTreeSet<Url>>::new());
}

fn my_guild(personal: Option<Snowflake>, shown: bool) -> MyGuildCosmetics {
    serde_json::from_value(json!({
        "nameplate_id": null,
        "personal_nameplate_id": personal.map(|id| id.0.to_string()),
        "name_font_id": null,
        "personal_displayed": shown
    }))
    .expect("mine")
}

fn is_my_guild(guild: Snowflake) -> impl Fn(&ApiRequest) -> bool {
    move |req| matches!(req, ApiRequest::MyGuildCosmetics { guild_id } if *guild_id == guild)
}

/// Review finding: the sheet's choices asked for before a save there, answered after the
/// save's answer, are older than the save: they are dropped and asked for again.
#[test]
fn my_guild_answer_older_than_a_save_is_dropped() {
    let mut app = app();
    let open = act(&mut app, UserAction::LoadMyGuildCosmetics { guild: GUILD });
    one(&open, is_my_guild(GUILD));
    // "Wear it here" at once; the save's answer comes first.
    let save = act(
        &mut app,
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice: SetCosmetics {
                personal_nameplate_id: Patch::Set(PERSONAL),
                ..SetCosmetics::default()
            },
        },
    );
    let id = one(&save, |req| {
        matches!(req, ApiRequest::SetMemberCosmetics { .. })
    });
    let member: GuildMember =
        serde_json::from_value(member(ME, Some(personal_ref(PERSONAL_ASSET)))).expect("member");
    let saved = app.apply(CoreEvent::Api(ApiResult::MemberCosmeticsSaved {
        id,
        guild_id: GUILD,
        member: Box::new(member),
    }));
    let again = one(&saved, is_my_guild(GUILD));
    // The first answer, from before the save: not taken.
    app.apply(CoreEvent::Api(ApiResult::MyGuildCosmetics {
        id: one(&open, is_my_guild(GUILD)),
        guild_id: GUILD,
        cosmetics: my_guild(None, false),
    }));
    assert_eq!(app.cosmetics.my_guild.get(&GUILD), None, "stale");
    // The one asked after the save: taken.
    let fresh = my_guild(Some(PERSONAL), true);
    app.apply(CoreEvent::Api(ApiResult::MyGuildCosmetics {
        id: again,
        guild_id: GUILD,
        cosmetics: fresh.clone(),
    }));
    assert_eq!(app.cosmetics.my_guild.get(&GUILD), Some(&fresh));
}

/// The same for "Use in all my communities": every community's choices known or on their
/// way are asked for again, and the older answers dropped.
#[test]
fn my_guild_answer_older_than_everywhere_is_dropped() {
    let mut app = app();
    let open = act(&mut app, UserAction::LoadMyGuildCosmetics { guild: GUILD });
    let first = one(&open, is_my_guild(GUILD));
    let everywhere = act(
        &mut app,
        UserAction::CosmeticsEverywhere(SetCosmetics {
            personal_nameplate_id: Patch::Set(PERSONAL),
            ..SetCosmetics::default()
        }),
    );
    let id = one(&everywhere, |req| {
        matches!(req, ApiRequest::SetCosmeticsEverywhere(_))
    });
    let accepted: EverywhereAccepted = serde_json::from_str(EVERYWHERE).expect("fixture");
    let answer = app.apply(CoreEvent::Api(ApiResult::CosmeticsEverywhere {
        id,
        accepted,
    }));
    let again = one(&answer, is_my_guild(GUILD));
    app.apply(CoreEvent::Api(ApiResult::MyGuildCosmetics {
        id: first,
        guild_id: GUILD,
        cosmetics: my_guild(None, false),
    }));
    assert_eq!(app.cosmetics.my_guild.get(&GUILD), None, "stale");
    let fresh = my_guild(Some(PERSONAL), true);
    app.apply(CoreEvent::Api(ApiResult::MyGuildCosmetics {
        id: again,
        guild_id: GUILD,
        cosmetics: fresh.clone(),
    }));
    assert_eq!(app.cosmetics.my_guild.get(&GUILD), Some(&fresh));
}

/// Review finding: a reconnect's `READY` forgets the sheet's choices; those that were known
/// are asked for again at once, so the card does not fall back to the member object.
#[test]
fn ready_asks_again_for_the_choices_it_forgot() {
    let mut app = app();
    let open = act(&mut app, UserAction::LoadMyGuildCosmetics { guild: GUILD });
    app.apply(CoreEvent::Api(ApiResult::MyGuildCosmetics {
        id: one(&open, is_my_guild(GUILD)),
        guild_id: GUILD,
        cosmetics: my_guild(Some(PERSONAL), false),
    }));
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    let ready = connect(&mut app, "s2", CAPABLE, 0);
    let again = one(&ready, is_my_guild(GUILD));
    let fresh = my_guild(Some(PERSONAL), false);
    app.apply(CoreEvent::Api(ApiResult::MyGuildCosmetics {
        id: again,
        guild_id: GUILD,
        cosmetics: fresh.clone(),
    }));
    assert_eq!(app.cosmetics.my_guild.get(&GUILD), Some(&fresh));
}

/// Review finding: a card or sheet shown while offline asks for its data once the
/// connection is live again, by a `READY` or a `RESUMED`.
#[test]
fn loads_asked_while_offline_go_once_live() {
    for resume in [false, true] {
        let mut app = app();
        app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
        let mut offline = act(&mut app, UserAction::LoadPersonalNameplates);
        offline.extend(act(
            &mut app,
            UserAction::LoadMyGuildCosmetics { guild: GUILD },
        ));
        assert!(requests(&offline).is_empty(), "{offline:?}");
        let live = if resume {
            let mut effects = app.apply(CoreEvent::GatewayState(GatewayState::Ready {
                session_id: "s1".to_owned(),
            }));
            effects.extend(app.apply(CoreEvent::Gateway(GatewayEvent::Resumed)));
            effects
        } else {
            connect(&mut app, "s2", CAPABLE, 0)
        };
        assert!(app.personal_nameplates_live());
        assert_eq!(lists(&live), 1, "resume {resume}: {live:?}");
        assert_eq!(
            count(&live, is_my_guild(GUILD)),
            1,
            "resume {resume}: {live:?}"
        );
        // Once only.
        let later = act(&mut app, UserAction::LoadPersonalNameplates);
        assert_eq!(lists(&later), 0);
    }
}

/// Review finding: a switch edit the capability no longer allows is dropped, so the
/// unsaved-changes bar does not stay up for a change the admin cannot see (lesson c).
#[test]
fn switch_draft_dropped_when_a_ready_drops_the_feature() {
    let mut app = app();
    act(
        &mut app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(flaxative_core::admin::guild::GuildTab::Moderation),
        }),
    );
    act(
        &mut app,
        UserAction::Admin(AdminAction::Form(FormAction::Edit(
            FieldEdit::ShowPersonalBanners(false),
        ))),
    );
    let dirty = |app: &App| {
        app.admin
            .guild_settings
            .as_ref()
            .expect("open")
            .moderation
            .dirty()
    };
    assert!(dirty(&app), "the switch is an unsaved change");
    connect(&mut app, "s2", WITHOUT_PERSONAL, 0);
    assert!(!dirty(&app), "nothing unsaved the admin cannot see");
    // The feature back: the switch shows the server's value, not the dropped edit.
    connect(&mut app, "s3", CAPABLE, 0);
    assert!(!dirty(&app));
    let model = flaxative_core::admin::guild::settings_model(&app).expect("open");
    let flaxative_core::admin::guild::GuildPage::Moderation(moderation) = model.page else {
        panic!("moderation");
    };
    assert!(moderation.name_banners.expect("shown").on);
}

/// Personal presets (personal presets spec 2026-12-09): the codes the user may wear, as the
/// instance catalogue or the user's own choices in a community name them (the server's
/// `CosmeticsCatalogueResponse` and `MyGuildCosmeticsResponse`), each once, sorted; none until
/// one of them is loaded. A `READY` forgets the choices; the catalogue stays until its next
/// answer.
#[test]
fn personal_presets_come_from_the_loaded_cosmetics() {
    use flaxative_core::selectors::cosmetics::{own_personal_presets, picker_presets};
    let code = |text: &str| fluxer_proto::models::PresetCode::new(text).expect("code");
    let catalogue = |codes: Value| {
        ApiResult::CosmeticsCatalogue(
            serde_json::from_value(json!({
                "nameplates": [], "fonts": [],
                "limits": {"max_guild_nameplates": 20, "upload_max_bytes": 4_194_304},
                "personal_presets": codes,
            }))
            .expect("catalogue"),
        )
    };
    let mut app = app();
    assert!(own_personal_presets(&app).is_empty());

    // The user's own banner list says nothing about them.
    act(&mut app, UserAction::LoadPersonalNameplates);
    app.apply(CoreEvent::Api(ApiResult::PersonalNameplates(
        my_nameplates(),
    )));
    assert!(own_personal_presets(&app).is_empty());

    // The instance catalogue (fetched at every `READY`) lists the requester's own.
    app.apply(CoreEvent::Api(catalogue(json!(["spacecity"]))));
    assert_eq!(own_personal_presets(&app), [code("spacecity")]);

    // The user's own choices in a community add theirs.
    let asked = act(&mut app, UserAction::LoadMyGuildCosmetics { guild: GUILD });
    let id = one(&asked, |req| {
        matches!(req, ApiRequest::MyGuildCosmetics { .. })
    });
    let mut mine: Value = serde_json::from_str(MY_GUILD).expect("fixture");
    mine["personal_presets"] = json!(["zz_later", "spacecity"]);
    app.apply(CoreEvent::Api(ApiResult::MyGuildCosmetics {
        id,
        guild_id: GUILD,
        cosmetics: serde_json::from_value(mine).expect("mine"),
    }));
    assert_eq!(
        own_personal_presets(&app),
        [code("spacecity"), code("zz_later")]
    );
    let section = picker_presets(&app, None);
    assert!(section.owns("spacecity") && !section.owns("ocean"));
    assert!(!format!("{section:?}").contains("spacecity"));

    // A READY forgets the choices; the catalogue is kept until it answers again.
    connect(&mut app, "s2", CAPABLE, 0);
    assert_eq!(own_personal_presets(&app), [code("spacecity")]);
    app.apply(CoreEvent::Api(catalogue(json!([]))));
    assert!(own_personal_presets(&app).is_empty());
}
