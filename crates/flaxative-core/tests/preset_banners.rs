//! Preset name banners in the store (preset banners spec §7.1, §7.2; plan Task 8): the
//! capability (the last live READY's `preset_banners`, under the flag banners' liveness rule),
//! the row's preset and its precedence (flag, preset, picture), the stripping of every preset
//! part without the live capability, the picker draft's one first choice, the refusal, and the
//! moderator reset, which keeps its request and its text.
//!
//! Every instance here is a local one (the devserver's two worlds, `127.0.0.1:4567` and
//! `localhost:4568`); `flaxative-core` sends nothing itself, and no effect of these tests is
//! carried out.

use flaxative_core::menus::user::{
    RESET_MEMBER_COSMETICS, RESET_MEMBER_COSMETICS_FLAG, cosmetics_rows,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::cosmetics::{
    FirstChoice, PickerDraft, first_choice_patches, picker_presets, row_cosmetics,
};
use flaxative_core::{
    AccountKey, AccountsStored, ApiRequest, ApiResult, App, Client, ClientAction, ClientEvent,
    ClientLoad, CoreConfig, CoreError, CoreEvent, Effect, GatewayState, LocalSettings,
    MachineSettings, PRESETS_NOT_AVAILABLE, UserAction, strip_preset_fields,
};
use fluxer_proto::models::{
    FlagCode, MemberCosmetics, MyGuildCosmetics, Patch, PresetCode, ResetCosmetics, SetCosmetics,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Snowflake, Timestamp, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const SECOND_WELL_KNOWN: &str = include_str!("../../../fixtures/worlds/second/well_known.json");
const LOGIN_OTTO: &str = include_str!("../../../fixtures/worlds/second/login_ok.json");
const SECOND_READY: &str = include_str!("../../../fixtures/worlds/second/ready.json");
const MEMBER_WITH_PRESET: &str =
    include_str!("../../../fixtures/cosmetics/presets/member_with_preset.json");
const MY_GUILD_COSMETICS: &str =
    include_str!("../../../fixtures/cosmetics/presets/my_guild_cosmetics.json");

/// The `READY` guild, owned by the user.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Ada, a member of the guild.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// A community banner.
const PLATE: Snowflake = Snowflake(1_560_000_000_000_000_101);
/// A font.
const FONT: Snowflake = Snowflake(1_560_000_000_000_000_201);

/// The client's clock: 2026-12-08T12:00:00Z.
const T0: i64 = 1_796_731_200_000;

const WITH: &[&str] = &[
    "presence_activities",
    "member_cosmetics",
    "flag_banners",
    "preset_banners",
];
const PRESETS_ONLY: &[&str] = &["presence_activities", "member_cosmetics", "preset_banners"];
const FLAGS_ONLY: &[&str] = &["presence_activities", "member_cosmetics", "flag_banners"];
const COSMETICS_ONLY: &[&str] = &["presence_activities", "member_cosmetics"];
/// `preset_banners` on a server without member cosmetics.
const NO_COSMETICS: &[&str] = &["presence_activities", "preset_banners"];

fn first() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

fn second() -> Url {
    Url::parse("http://localhost:4568/").expect("instance URL")
}

/// The discovery document of `instance`, with member cosmetics and `features.preset_banners`
/// as `advertised`.
fn well_known(instance: &Url, advertised: bool) -> WellKnown {
    let base = instance.as_str().trim_end_matches('/');
    let ws = base.replacen("http", "ws", 1);
    let text = if instance.host_str() == Some("localhost") {
        SECOND_WELL_KNOWN
            .replace("wss://elsewhere.example", &ws)
            .replace("https://elsewhere.example", base)
    } else {
        WELL_KNOWN
            .replace("wss://fluxer.forked.io", &ws)
            .replace("https://fluxer.forked.io", base)
    };
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    document["features"]["member_cosmetics"] = json!(true);
    document["features"]["preset_banners"] = json!(advertised);
    serde_json::from_value(document).expect("well_known document")
}

fn login(fixture: &str) -> LoginResponse {
    serde_json::from_str(fixture).expect("login fixture")
}

/// The READY of a fixture frame, of the connection `session`, with `features` as its
/// `gateway_features` (`None`: the key is absent, a gateway from before the list).
fn ready_payload(fixture: &str, session: &str, features: Option<&[&str]>) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    let mut d = frame["d"].clone();
    d["session_id"] = json!(session);
    let payload = d.as_object_mut().expect("READY payload");
    match features {
        Some(list) => {
            payload.insert("gateway_features".to_owned(), json!(list));
        }
        None => {
            payload.remove("gateway_features");
        }
    }
    d
}

fn dispatch(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("well-formed dispatch"))
}

/// A connection becoming live with `session`'s READY, as the runtime reports it: the state
/// first, then the dispatch.
fn connect(app: &mut App, session: &str, features: Option<&[&str]>) -> Vec<Effect> {
    let mut effects = app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: session.to_owned(),
    }));
    effects.extend(app.apply(dispatch("READY", ready_payload(READY, session, features))));
    effects
}

fn state(app: &mut App, state: GatewayState) -> Vec<Effect> {
    app.apply(CoreEvent::GatewayState(state))
}

fn act(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn submit_login() -> CoreEvent {
    CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    })
}

/// A store logged in on the first world, discovery saying `advertised`, before any READY.
fn logged_in(advertised: bool) -> App {
    let mut app = App::new(CoreConfig::new(first()));
    app.apply(submit_login());
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(
        &first(),
        advertised,
    ))));
    app.apply(CoreEvent::Api(ApiResult::Login(login(LOGIN_OK))));
    assert!(app.session.user().is_some(), "logged in");
    app
}

/// A store live on a READY listing `features`.
fn live(features: &[&str]) -> App {
    let mut app = logged_in(true);
    connect(&mut app, "s1", Some(features));
    app
}

/// Asserts the READY's answer, its live half and what the store shows and sends.
fn assert_granted(app: &App, granted: bool, live: bool) {
    assert_eq!(app.session.preset_banners, granted, "the READY's answer");
    assert_eq!(app.session.preset_banners_live(), live, "live here");
    assert_eq!(app.preset_banners_shown(), granted, "shown");
    assert_eq!(app.preset_banners_live(), live, "sends");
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

/// The JSON body of each request that can carry a preset (and the reset).
fn bodies(effects: &[Effect]) -> Vec<Value> {
    requests(effects)
        .into_iter()
        .filter_map(|req| match req {
            ApiRequest::SetMemberCosmetics { choice, .. }
            | ApiRequest::SetCosmeticsEverywhere(choice) => {
                Some(serde_json::to_value(choice).expect("choice"))
            }
            ApiRequest::ResetMemberCosmetics { reset, .. } => {
                Some(serde_json::to_value(reset).expect("reset"))
            }
            _ => None,
        })
        .collect()
}

/// Whether any request among `effects` has a preset part.
fn carries_a_preset(effects: &[Effect]) -> bool {
    requests(effects).into_iter().any(|req| match req {
        ApiRequest::SetMemberCosmetics { choice, .. }
        | ApiRequest::SetCosmeticsEverywhere(choice) => !choice.preset.is_keep(),
        _ => false,
    })
}

fn preset(text: &str) -> PresetCode {
    PresetCode::new(text).expect("preset code")
}

fn flag(text: &str) -> FlagCode {
    FlagCode::new(text).expect("flag code")
}

fn wear_preset(preset: Patch<PresetCode>) -> SetCosmetics {
    SetCosmetics {
        preset,
        ..SetCosmetics::default()
    }
}

/// Saves `choice` in the guild and answers its write with `error` (a network error when
/// `None`), so the next save is not held back.
fn save_failing(app: &mut App, choice: SetCosmetics, error: Option<CoreError>) -> Vec<Effect> {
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
                error: error
                    .clone()
                    .unwrap_or_else(|| CoreError::Network("test".to_owned())),
            });
        }
    }
    effects
}

/// Answers every request among `effects` as failed (a network error).
fn fail_all(app: &mut App, effects: &[Effect]) {
    for effect in effects {
        if let Effect::Api { id, .. } = effect {
            app.apply(CoreEvent::EffectFailed {
                id: *id,
                error: CoreError::Network("test".to_owned()),
            });
        }
    }
}

fn save(app: &mut App, choice: SetCosmetics) -> Vec<Effect> {
    save_failing(app, choice, None)
}

/// The cosmetics of the fixture member wearing `ocean`.
fn wearing_ocean() -> MemberCosmetics {
    let member: Value = serde_json::from_str(MEMBER_WITH_PRESET).expect("member fixture");
    serde_json::from_value(member["cosmetics"].clone()).expect("cosmetics")
}

/// The user's own choices in `GUILD`, asked for and answered: the fixture's, with `flag`,
/// `preset` and `preset_displayed` as given.
fn my_choices(app: &mut App, flag: Option<&str>, preset: Option<&str>, displayed: bool) {
    let effects = act(app, UserAction::LoadMyGuildCosmetics { guild: GUILD });
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::MyGuildCosmetics { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("GET …/members/@me/cosmetics");
    let mut mine: Value = serde_json::from_str(MY_GUILD_COSMETICS).expect("fixture");
    mine["flag"] = json!(flag);
    mine["preset"] = json!(preset);
    mine["preset_displayed"] = json!(displayed);
    let mine: MyGuildCosmetics = serde_json::from_value(mine).expect("mine");
    app.apply(CoreEvent::Api(ApiResult::MyGuildCosmetics {
        id,
        guild_id: GUILD,
        cosmetics: mine,
    }));
}

#[test]
fn discovery_alone_does_not_grant_it() {
    let app = logged_in(true);
    assert!(app.session.preset_banners_advertised, "reported");
    assert_granted(&app, false, false);

    let quiet = logged_in(false);
    assert!(!quiet.session.preset_banners_advertised);
    assert_granted(&quiet, false, false);

    // A cached READY that lists the feature (the restore path) grants nothing.
    let mut restored = App::new(CoreConfig::new(first()));
    let mut settings = LocalSettings::new(Uuid::from_u128(1208), "status-token".to_owned());
    settings.instance_url = first();
    let cached: fluxer_proto::ReadyPayload =
        serde_json::from_value(ready_payload(READY, "cached", Some(WITH))).expect("READY");
    restored.apply(CoreEvent::Persisted(
        flaxative_core::PersistResult::Loaded {
            token: Some(SecretString::from(
                "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0",
            )),
            settings,
            cached_ready: Some(Box::new(cached.clone())),
        },
    ));
    restored.apply(CoreEvent::Api(ApiResult::Discover(well_known(
        &first(),
        true,
    ))));
    restored.apply(CoreEvent::Api(ApiResult::Me(Box::new(cached.user))));
    assert!(restored.session.user().is_some());
    assert_granted(&restored, false, false);
}

#[test]
fn a_live_ready_grants_it() {
    let app = live(WITH);
    assert_granted(&app, true, true);

    // Discovery saying no does not stop a live READY from granting it.
    let mut quiet = logged_in(false);
    connect(&mut quiet, "s1", Some(PRESETS_ONLY));
    assert_granted(&quiet, true, true);

    // Without member cosmetics the READY's answer is kept, but nothing shows or sends.
    let app = live(NO_COSMETICS);
    assert!(app.session.preset_banners);
    assert!(!app.preset_banners_shown());
    assert!(!app.preset_banners_live());
}

#[test]
fn a_ready_without_the_entry_takes_it_back() {
    let mut app = live(WITH);
    connect(&mut app, "s2", Some(FLAGS_ONLY));
    assert_granted(&app, false, false);
    assert!(app.flag_banners_live(), "flags are their own answer");

    // A gateway from before `gateway_features` says no as well.
    connect(&mut app, "s3", Some(PRESETS_ONLY));
    assert_granted(&app, true, true);
    connect(&mut app, "s4", None);
    assert_granted(&app, false, false);
}

#[test]
fn kept_across_a_disconnect() {
    let mut app = live(WITH);

    // The connection drops: the answer is kept (rows do not flicker), nothing sends.
    state(&mut app, GatewayState::Reconnecting);
    assert_granted(&app, true, false);
    state(&mut app, GatewayState::Resuming);
    assert_granted(&app, true, false);

    // RESUMED keeps the READY it resumes.
    state(
        &mut app,
        GatewayState::Ready {
            session_id: "s1".to_owned(),
        },
    );
    app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
    assert_granted(&app, true, true);

    // A new connection: live only once its own READY says so.
    state(&mut app, GatewayState::Reconnecting);
    state(
        &mut app,
        GatewayState::Ready {
            session_id: "s2".to_owned(),
        },
    );
    assert_granted(&app, true, false);
    app.apply(dispatch("READY", ready_payload(READY, "s2", Some(WITH))));
    assert_granted(&app, true, true);
}

#[test]
fn logout_and_instance_change_clear_it() {
    let mut app = live(WITH);
    act(&mut app, UserAction::Logout);
    assert!(app.session.user().is_none(), "logged out");
    assert_granted(&app, false, false);
    assert!(!app.session.preset_banners_advertised, "after logout");

    // A logged-out session holds neither, so changing the instance has nothing left to
    // clear; the other instance's READY decides anew.
    act(&mut app, UserAction::SetInstance(second()));
    assert!(!app.session.preset_banners_advertised, "another instance");
    assert_granted(&app, false, false);
}

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

fn machine_settings() -> MachineSettings {
    let mut settings = LocalSettings::new(Uuid::from_u128(12), String::new());
    settings.instance_url = first();
    settings.split().0
}

/// A client from storage with nothing in it: the login screen on the first world.
fn empty_client() -> Client {
    let load = ClientLoad {
        machine: machine_settings(),
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    let mut client = Client::from_load(CoreConfig::new(first()), load).0;
    client.set_clock(Clock::Fixed(
        Timestamp::from_unix_millis(T0).expect("timestamp"),
    ));
    client
}

/// Signs `account` in on `instance` with the login fixture `fixture`.
fn sign_in(client: &mut Client, account: AccountKey, instance: &Url, fixture: &str) {
    for event in [
        CoreEvent::User(UserAction::SetInstance(instance.clone())),
        submit_login(),
        CoreEvent::Api(ApiResult::Discover(well_known(instance, true))),
        CoreEvent::Api(ApiResult::Login(login(fixture))),
    ] {
        client.apply(ClientEvent::Account(account, event));
    }
}

/// `account`'s connection `session` becoming live with the READY of `fixture`.
fn client_connect(
    client: &mut Client,
    account: AccountKey,
    fixture: &str,
    session: &str,
    features: &[&str],
) {
    client.apply(ClientEvent::Account(
        account,
        CoreEvent::GatewayState(GatewayState::Ready {
            session_id: session.to_owned(),
        }),
    ));
    client.apply(ClientEvent::Account(
        account,
        dispatch("READY", ready_payload(fixture, session, Some(features))),
    ));
}

fn presets_live(client: &Client, account: AccountKey) -> bool {
    client
        .account(account)
        .expect("an account")
        .app
        .preset_banners_live()
}

#[test]
fn two_accounts_keep_their_own_flag() {
    // `charles` on the first world (`a1`), which has presets, and `otto` on the second (`a2`,
    // in front), which does not.
    let mut client = empty_client();
    let a = client.shown().key;
    sign_in(&mut client, a, &first(), LOGIN_OK);
    client_connect(&mut client, a, READY, "a-1", WITH);
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(second()),
    }));
    let b = client.adding().expect("an account is being added").key;
    sign_in(&mut client, b, &second(), LOGIN_OTTO);
    client_connect(&mut client, b, SECOND_READY, "b-1", COSMETICS_ONLY);
    assert_eq!((a, b), (key(1), key(2)));
    assert!(presets_live(&client, a), "the first world has them");
    assert!(!presets_live(&client, b), "the second world does not");

    // Another READY of one account changes only that account's answer.
    client_connect(&mut client, b, SECOND_READY, "b-2", WITH);
    assert!(presets_live(&client, a));
    assert!(presets_live(&client, b));
    client_connect(&mut client, a, READY, "a-2", FLAGS_ONLY);
    assert!(!presets_live(&client, a));
    assert!(presets_live(&client, b));

    // One account's logout leaves the other's answer.
    client_connect(&mut client, a, READY, "a-3", WITH);
    client.apply(ClientEvent::Client(ClientAction::LogOut(b)));
    assert!(!presets_live(&client, b), "logged out");
    assert!(presets_live(&client, a));
}

/// The row keeps the preset only while presets are shown; the banner stays beside it as the
/// fallback the view draws when it has no recipe for the code.
#[test]
fn a_row_draws_a_preset_only_while_shown() {
    let ocean = wearing_ocean();
    assert_eq!(ocean.preset, Some(preset("ocean")));
    let with_banner: MemberCosmetics = serde_json::from_value(json!({
        "nameplate": {"id": PLATE.0.to_string(), "asset": "1f2e3d4c"},
        "name_font": null,
        "preset": "sunset",
    }))
    .expect("cosmetics");

    // The capability off: a payload's preset is ignored, and a preset alone is no row.
    let app = live(FLAGS_ONLY);
    assert_eq!(row_cosmetics(&app, Some(&ocean)), None);
    let row = row_cosmetics(&app, Some(&with_banner)).expect("the banner");
    assert_eq!(row.preset, None);
    assert!(row.banner.is_some());
    assert_eq!(row.first_choice(), FirstChoice::None, "the picture");

    // Member cosmetics off: nothing at all.
    let app = live(NO_COSMETICS);
    assert_eq!(row_cosmetics(&app, Some(&ocean)), None);

    // Shown: the preset, with the banner kept as the fallback.
    let mut app = live(PRESETS_ONLY);
    let row = row_cosmetics(&app, Some(&ocean)).expect("a preset alone is a row");
    assert_eq!(row.preset, Some(preset("ocean")));
    assert_eq!(row.first_choice(), FirstChoice::Preset(preset("ocean")));
    let row = row_cosmetics(&app, Some(&with_banner)).expect("row");
    assert_eq!(row.preset, Some(preset("sunset")));
    assert!(row.banner.is_some(), "the fallback is kept");

    // Kept across a disconnect (shown, not live).
    state(&mut app, GatewayState::Reconnecting);
    assert!(row_cosmetics(&app, Some(&ocean)).is_some());

    // An unknown well-formed code is carried (the view draws the fallback).
    let future: MemberCosmetics = serde_json::from_value(
        json!({"nameplate": null, "name_font": null, "preset": "zz_future"}),
    )
    .expect("cosmetics");
    assert_eq!(
        row_cosmetics(&app, Some(&future)).and_then(|row| row.preset),
        Some(preset("zz_future"))
    );

    // "Show member name styles" off: nothing, the preset included.
    let (mut machine, _account) =
        LocalSettings::new(Uuid::nil(), "status-token".to_owned()).split();
    machine.accessibility.show_member_name_styles = false;
    std::sync::Arc::make_mut(&mut app.machine).settings = Some(machine);
    assert_eq!(row_cosmetics(&app, Some(&ocean)), None);
}

/// Review Focus 2: a payload carrying both (the server never sends one) draws the flag.
#[test]
fn a_row_with_both_draws_the_flag() {
    let both = MemberCosmetics {
        flag: Some(flag("CA")),
        preset: Some(preset("ocean")),
        ..MemberCosmetics::default()
    };
    let app = live(WITH);
    let row = row_cosmetics(&app, Some(&both)).expect("row");
    assert_eq!(row.flag, Some(flag("CA")), "both are kept");
    assert_eq!(row.preset, Some(preset("ocean")));
    assert_eq!(row.first_choice(), FirstChoice::Flag(flag("CA")));

    // Flags not shown: the preset.
    let app = live(PRESETS_ONLY);
    let row = row_cosmetics(&app, Some(&both)).expect("row");
    assert_eq!(row.flag, None);
    assert_eq!(row.first_choice(), FirstChoice::Preset(preset("ocean")));

    // Presets not shown: the flag, as today.
    let app = live(FLAGS_ONLY);
    let row = row_cosmetics(&app, Some(&both)).expect("row");
    assert_eq!(row.preset, None);
    assert_eq!(row.first_choice(), FirstChoice::Flag(flag("CA")));
}

/// Review Focus 2: the draft holds one first choice, and a save of a preset carries
/// `flag: null` only when a flag is worn and flags are live.
#[test]
fn picking_one_first_choice_drops_the_others() {
    let mut draft = PickerDraft::default();
    assert_eq!(draft.first_choice(), FirstChoice::None);

    // A preset: the flag comes off and "Wear it here" goes off.
    draft.pick_flag(Some(flag("CA")));
    draft.wear_here(false);
    draft.pick_preset(Some(preset("ocean")));
    assert_eq!(draft.first_choice(), FirstChoice::Preset(preset("ocean")));
    assert_eq!(draft.flag, Some(None));
    assert_eq!(draft.personal, Some(false));

    // A flag: the preset comes off.
    draft.pick_flag(Some(flag("JP")));
    assert_eq!(draft.first_choice(), FirstChoice::Flag(flag("JP")));
    assert_eq!(draft.preset, Some(None));
    assert_eq!(draft.personal, Some(false));

    // "Wear it here" on: both come off.
    draft.pick_preset(Some(preset("ember")));
    draft.wear_here(true);
    assert_eq!(draft.first_choice(), FirstChoice::OwnBanner);
    assert_eq!((draft.flag, draft.preset), (Some(None), Some(None)));

    // Removing one picks nothing else.
    let mut removed = PickerDraft::default();
    removed.pick_preset(None);
    assert_eq!(removed.flag, None);
    assert_eq!(removed.personal, None);
    assert_eq!(removed.first_choice(), FirstChoice::None);

    let mut picked = PickerDraft::default();
    picked.pick_preset(Some(preset("ocean")));

    // No flag worn: the preset alone.
    let mut app = live(WITH);
    my_choices(&mut app, None, None, true);
    assert_eq!(
        first_choice_patches(&app, Some(GUILD), &picked),
        (Patch::Keep, Patch::Set(preset("ocean")))
    );
    // A flag worn, flags live: `flag: null` beside it, and so the save's body.
    let mut app = live(WITH);
    my_choices(&mut app, Some("CA"), None, true);
    let (flag_part, preset_part) = first_choice_patches(&app, Some(GUILD), &picked);
    assert_eq!(
        (flag_part, preset_part),
        (Patch::Clear, Patch::Set(preset("ocean")))
    );
    let choice = SetCosmetics {
        flag: flag_part,
        preset: preset_part,
        ..SetCosmetics::default()
    };
    assert_eq!(
        bodies(&save(&mut app, choice)),
        [json!({"flag": null, "preset": "ocean"})]
    );
    // A flag worn, flags shown but not live: no flag part (the server's rule clears it).
    state(&mut app, GatewayState::Reconnecting);
    assert_eq!(
        first_choice_patches(&app, Some(GUILD), &picked).0,
        Patch::Keep
    );
    // A server without flag banners: no flag part, ever.
    let mut app = live(PRESETS_ONLY);
    my_choices(&mut app, Some("CA"), None, true);
    assert_eq!(
        first_choice_patches(&app, Some(GUILD), &picked),
        (Patch::Keep, Patch::Set(preset("ocean")))
    );

    // A flag over a worn preset: `preset: null` beside it while presets are live; over none,
    // the flag save is as before.
    let mut over = PickerDraft::default();
    over.pick_flag(Some(flag("JP")));
    let mut app = live(WITH);
    my_choices(&mut app, None, Some("ocean"), true);
    assert_eq!(
        first_choice_patches(&app, Some(GUILD), &over),
        (Patch::Set(flag("JP")), Patch::Clear)
    );
    let mut app = live(WITH);
    my_choices(&mut app, None, None, true);
    assert_eq!(
        first_choice_patches(&app, Some(GUILD), &over),
        (Patch::Set(flag("JP")), Patch::Keep)
    );

    // "Wear it here" on over a worn preset and a worn flag: both cleared.
    let mut wear = PickerDraft::default();
    wear.wear_here(true);
    let mut app = live(WITH);
    my_choices(&mut app, Some("CA"), Some("ocean"), true);
    assert_eq!(
        first_choice_patches(&app, Some(GUILD), &wear),
        (Patch::Clear, Patch::Clear)
    );
    // Untouched: nothing.
    assert_eq!(
        first_choice_patches(&app, Some(GUILD), &PickerDraft::default()),
        (Patch::Keep, Patch::Keep)
    );
}

#[test]
fn no_preset_is_sent_without_the_capability() {
    for features in [FLAGS_ONLY, COSMETICS_ONLY] {
        let mut app = live(features);
        assert!(!picker_presets(&app, Some(GUILD)).shown, "no section");

        // Every picker action: picking, removing, "Wear it here", a flag.
        let mut drafts = Vec::new();
        for pick in [Some(preset("ocean")), None] {
            let mut draft = PickerDraft::default();
            draft.pick_preset(pick);
            drafts.push(draft);
        }
        let mut wear = PickerDraft::default();
        wear.wear_here(true);
        drafts.push(wear);
        let mut flagged = PickerDraft::default();
        flagged.pick_flag(Some(flag("CA")));
        drafts.push(flagged);
        for draft in &drafts {
            let (flag_part, preset_part) = first_choice_patches(&app, Some(GUILD), draft);
            assert_eq!(preset_part, Patch::Keep, "{features:?}");
            let choice = SetCosmetics {
                name_font_id: Patch::Set(FONT),
                flag: flag_part,
                preset: preset_part,
                ..SetCosmetics::default()
            };
            assert!(!carries_a_preset(&save(&mut app, choice)));
            let everywhere = act(&mut app, UserAction::CosmeticsEverywhere(choice));
            assert!(!carries_a_preset(&everywhere));
            fail_all(&mut app, &everywhere);
        }
        assert_eq!(picker_presets(&app, Some(GUILD)).remove(), Patch::Keep);

        // A request with other parts goes without its preset.
        let both = SetCosmetics {
            nameplate_id: Patch::Set(PLATE),
            preset: Patch::Set(preset("ocean")),
            ..SetCosmetics::default()
        };
        assert_eq!(
            bodies(&save(&mut app, both)),
            [json!({"nameplate_id": PLATE.0.to_string()})]
        );
        // One with nothing else does not leave, and is answered as failed.
        let only = save(&mut app, wear_preset(Patch::Set(preset("ocean"))));
        assert!(requests(&only).is_empty(), "{only:?}");
        assert!(!app.cosmetics.picker_saving());
        assert!(app.cosmetics.picker.error.is_some());
        assert!(requests(&save(&mut app, wear_preset(Patch::Clear))).is_empty());
        let everywhere = act(
            &mut app,
            UserAction::CosmeticsEverywhere(wear_preset(Patch::Set(preset("gold")))),
        );
        assert!(requests(&everywhere).is_empty());
    }

    // The capability shown but not live: held back the same way.
    let mut app = live(WITH);
    state(&mut app, GatewayState::Reconnecting);
    assert!(app.preset_banners_shown());
    assert!(requests(&save(&mut app, wear_preset(Patch::Set(preset("ocean"))))).is_empty());

    // The gate's own rule.
    let mut set = ApiRequest::SetMemberCosmetics {
        guild_id: GUILD,
        choice: SetCosmetics {
            name_font_id: Patch::Clear,
            preset: Patch::Set(preset("ocean")),
            ..SetCosmetics::default()
        },
    };
    assert!(strip_preset_fields(&mut set, true), "live: unchanged");
    assert!(
        matches!(&set, ApiRequest::SetMemberCosmetics { choice, .. } if !choice.preset.is_keep())
    );
    assert!(strip_preset_fields(&mut set, false));
    assert!(matches!(&set, ApiRequest::SetMemberCosmetics { choice, .. }
        if choice.preset.is_keep() && !choice.name_font_id.is_keep()));
    let mut alone = ApiRequest::SetCosmeticsEverywhere(wear_preset(Patch::Clear));
    assert!(!strip_preset_fields(&mut alone, false), "nothing left");
    // A request without a preset is left as it is, an empty one included.
    let mut empty = ApiRequest::SetCosmeticsEverywhere(SetCosmetics::default());
    assert!(strip_preset_fields(&mut empty, false));
    let mut reset = ApiRequest::ResetMemberCosmetics {
        guild_id: GUILD,
        user_id: ADA,
        reset: ResetCosmetics {
            nameplate: true,
            name_font: true,
            personal_nameplate: false,
            flag: false,
        },
    };
    assert!(strip_preset_fields(&mut reset, false));
    assert!(PRESETS_NOT_AVAILABLE.contains("Built-in banners"));
}

#[test]
fn remove_and_everywhere_carry_the_preset() {
    let mut app = live(WITH);
    my_choices(&mut app, None, Some("ocean"), true);
    let section = picker_presets(&app, Some(GUILD));
    assert!(section.shown && section.live && section.displayed);
    assert_eq!(section.worn, Some(preset("ocean")));
    assert_eq!(section.remove(), Patch::Clear);
    // The footer's "Remove": the preset goes with the rest.
    let remove = SetCosmetics {
        nameplate_id: Patch::Clear,
        name_font_id: Patch::Clear,
        preset: section.remove(),
        ..SetCosmetics::default()
    };
    assert_eq!(
        bodies(&save(&mut app, remove)),
        [json!({"nameplate_id": null, "name_font_id": null, "preset": null})]
    );
    // "Remove built-in banner" then "Save".
    let mut draft = PickerDraft::default();
    draft.pick_preset(None);
    let (flag_part, preset_part) = first_choice_patches(&app, Some(GUILD), &draft);
    assert_eq!((flag_part, preset_part), (Patch::Keep, Patch::Clear));

    // "Use in all communities" sends the preset shown.
    let mut draft = PickerDraft::default();
    draft.pick_preset(Some(preset("sunset")));
    let (flag_part, preset_part) = first_choice_patches(&app, Some(GUILD), &draft);
    let everywhere = act(
        &mut app,
        UserAction::CosmeticsEverywhere(SetCosmetics {
            flag: flag_part,
            preset: preset_part,
            ..SetCosmetics::default()
        }),
    );
    assert_eq!(bodies(&everywhere), [json!({"preset": "sunset"})]);
    // The Profile card's "Name style" (no community): a removal is sent as asked.
    let mut draft = PickerDraft::default();
    draft.pick_preset(None);
    assert_eq!(first_choice_patches(&app, None, &draft).1, Patch::Clear);
    assert_eq!(picker_presets(&app, None).worn, None);

    // Not displayed here: the section says so.
    let mut app = live(WITH);
    my_choices(&mut app, None, Some("ocean"), false);
    let section = picker_presets(&app, Some(GUILD));
    assert!(section.shown && !section.displayed);
    assert_eq!(section.worn, Some(preset("ocean")), "known, not shown");
    assert_eq!(section.remove(), Patch::Clear);

    // On a server with presets alone, the user's own choices are still asked for, and only
    // while live.
    let mut app = live(PRESETS_ONLY);
    my_choices(&mut app, None, Some("grape"), true);
    assert_eq!(
        app.cosmetics
            .my_guild
            .get(&GUILD)
            .and_then(|mine| mine.preset),
        Some(preset("grape"))
    );
    let mut app = live(PRESETS_ONLY);
    state(&mut app, GatewayState::Reconnecting);
    assert!(
        requests(&act(
            &mut app,
            UserAction::LoadMyGuildCosmetics { guild: GUILD }
        ))
        .is_empty()
    );
}

#[test]
fn a_refused_preset_offers_save_without_it() {
    let forbidden = || CoreError::Http {
        status: 403,
        code: Some("MISSING_PERMISSIONS".to_owned()),
        message: "Missing permissions".to_owned(),
    };
    let mut app = live(WITH);
    let choice = SetCosmetics {
        name_font_id: Patch::Set(FONT),
        flag: Patch::Clear,
        preset: Patch::Set(preset("ocean")),
        ..SetCosmetics::default()
    };
    save_failing(&mut app, choice, Some(forbidden()));
    let outcome = &app.cosmetics.picker;
    assert!(outcome.preset_refused, "{outcome:?}");
    assert!(
        !outcome.flag_refused,
        "the preset's refusal, not the flag's"
    );
    assert!(outcome.error.is_some());

    // "Save without it": the rest goes, and the offer is gone once it is taken.
    let effects = act(
        &mut app,
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice: choice.without_preset(),
        },
    );
    assert_eq!(
        bodies(&effects),
        [json!({"name_font_id": FONT.0.to_string(), "flag": null})]
    );
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the save");
    let mut member: Value = serde_json::from_str(MEMBER_WITH_PRESET).expect("member");
    member["user"]["id"] = json!(app.session.user().expect("me").id.0.to_string());
    app.apply(CoreEvent::Api(ApiResult::MemberCosmeticsSaved {
        id,
        guild_id: GUILD,
        member: Box::new(serde_json::from_value(member).expect("member")),
    }));
    assert!(app.cosmetics.picker.saved);
    assert!(!app.cosmetics.picker.preset_refused);

    // Another refusal is not the preset's; a flag's stays the flag's.
    save_failing(
        &mut app,
        wear_preset(Patch::Set(preset("ocean"))),
        Some(CoreError::Network("test".to_owned())),
    );
    assert!(!app.cosmetics.picker.preset_refused);
    let flag_save = SetCosmetics {
        flag: Patch::Set(flag("JP")),
        ..SetCosmetics::default()
    };
    save_failing(&mut app, flag_save, Some(forbidden()));
    assert!(app.cosmetics.picker.flag_refused);
    assert!(!app.cosmetics.picker.preset_refused);
}

#[test]
fn the_moderator_reset_is_unchanged() {
    let labels = |app: &App| -> Vec<String> {
        cosmetics_rows(app, GUILD, ADA)
            .into_iter()
            .map(|row| row.label)
            .collect()
    };
    for (features, body) in [
        (
            WITH,
            json!({"nameplate": true, "name_font": true, "flag": true}),
        ),
        (PRESETS_ONLY, json!({"nameplate": true, "name_font": true})),
    ] {
        let mut app = live(features);
        let mut member: Value = serde_json::from_str(MEMBER_WITH_PRESET).expect("member");
        member["guild_id"] = json!(GUILD.0.to_string());
        member["user"]["id"] = json!(ADA.0.to_string());
        app.apply(dispatch("GUILD_MEMBER_UPDATE", member));
        let rows = labels(&app);
        assert!(
            rows.iter().any(|row| row == RESET_MEMBER_COSMETICS),
            "{features:?}: {rows:?}"
        );
        assert!(!rows.iter().any(|row| row == RESET_MEMBER_COSMETICS_FLAG));
        let reset = act(
            &mut app,
            UserAction::ResetMemberCosmetics {
                guild: GUILD,
                user: ADA,
            },
        );
        assert_eq!(bodies(&reset), [body], "{features:?}");
    }
    // Without the capability a member wearing only a preset wears nothing to reset, as today.
    let mut app = live(FLAGS_ONLY);
    let mut member: Value = serde_json::from_str(MEMBER_WITH_PRESET).expect("member");
    member["guild_id"] = json!(GUILD.0.to_string());
    member["user"]["id"] = json!(ADA.0.to_string());
    app.apply(dispatch("GUILD_MEMBER_UPDATE", member));
    assert!(!labels(&app).iter().any(|row| row == RESET_MEMBER_COSMETICS));
}

/// Flags live, presets not: the flag `null` a preset choice carries for the server's one-of
/// rule goes with the preset, so the wearer's flag is never taken off by a held-back preset.
#[test]
fn a_held_back_preset_takes_its_flag_null_with_it() {
    let mut app = live(FLAGS_ONLY);
    assert!(app.flag_banners_live());
    assert!(!app.preset_banners_live());
    let choice = SetCosmetics {
        flag: Patch::Clear,
        preset: Patch::Set(preset("ocean")),
        ..SetCosmetics::default()
    };
    // Nothing else in it: nothing is sent, and the save is answered as failed.
    let only = save(&mut app, choice);
    assert!(requests(&only).is_empty(), "{only:?}");
    assert!(app.cosmetics.picker.error.is_some());
    let everywhere = act(&mut app, UserAction::CosmeticsEverywhere(choice));
    assert!(requests(&everywhere).is_empty(), "{everywhere:?}");

    // With another part: only that part leaves, never `flag: null`.
    let with_font = SetCosmetics {
        name_font_id: Patch::Set(FONT),
        ..choice
    };
    assert_eq!(
        bodies(&save(&mut app, with_font)),
        [json!({"name_font_id": FONT.0.to_string()})]
    );
    let everywhere = act(&mut app, UserAction::CosmeticsEverywhere(with_font));
    assert_eq!(
        bodies(&everywhere),
        [json!({"name_font_id": FONT.0.to_string()})]
    );
    fail_all(&mut app, &everywhere);

    // The gate's own rule.
    let mut req = ApiRequest::SetCosmeticsEverywhere(choice);
    assert!(!strip_preset_fields(&mut req, false), "nothing left");
    // A flag `null` beside a preset `null` (remove both) is the user's own: it stays.
    let mut both_off = ApiRequest::SetMemberCosmetics {
        guild_id: GUILD,
        choice: SetCosmetics {
            flag: Patch::Clear,
            preset: Patch::Clear,
            ..SetCosmetics::default()
        },
    };
    assert!(strip_preset_fields(&mut both_off, false));
    assert!(
        matches!(&both_off, ApiRequest::SetMemberCosmetics { choice, .. }
        if choice.flag == Patch::Clear && choice.preset.is_keep())
    );
}
