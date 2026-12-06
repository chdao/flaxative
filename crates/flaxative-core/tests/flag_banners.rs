//! Flag banners in the store (#1528): the capability (the last live READY's
//! `flag_banners`, under the personal name banners' liveness rule), the row's flag and its
//! precedence over the banner, the stripping of every flag field without the live capability,
//! the moderator reset, and the community switch on bit 2 of `nameplate_flags`.
//!
//! Every instance here is a local one (the devserver's first world, `127.0.0.1:4567`);
//! `flaxative-core` sends nothing itself, and no effect of these tests is carried out.

use flaxative_core::admin::form::{FieldEdit, FormAction};
use flaxative_core::admin::guild::GuildTab;
use flaxative_core::selectors::cosmetics::row_cosmetics;
use flaxative_core::{
    AdminAction, ApiRequest, ApiResult, App, CoreConfig, CoreEvent, Effect, FLAGS_NOT_AVAILABLE,
    GatewayState, LocalSettings, PersistResult, UserAction, strip_flag_fields,
};
use fluxer_proto::models::{
    FlagCode, GuildUpdateRequest, MemberCosmetics, NameplateFlags, Patch, ResetCosmetics,
    SetCosmetics,
};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MEMBER_WITH_FLAG: &str =
    include_str!("../../../fixtures/cosmetics/flags/member_with_flag.json");
const FIXTURE_TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";

/// The `READY` guild, owned by the user.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Ada, a member of the guild.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// A community banner.
const PLATE: Snowflake = Snowflake(1_560_000_000_000_000_101);

const CAPABLE: &[&str] = &["presence_activities", "member_cosmetics", "flag_banners"];
const BOTH: &[&str] = &[
    "presence_activities",
    "member_cosmetics",
    "personal_nameplates",
    "flag_banners",
];
const COSMETICS_ONLY: &[&str] = &["presence_activities", "member_cosmetics"];

fn first() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

/// The discovery document of the first world, with `features.member_cosmetics` and
/// `features.flag_banners` as given.
fn well_known(flags: bool) -> WellKnown {
    let base = first().as_str().trim_end_matches('/').to_owned();
    let ws = base.replacen("http", "ws", 1);
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", &ws)
        .replace("https://fluxer.forked.io", &base);
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    document["features"]["member_cosmetics"] = json!(true);
    document["features"]["flag_banners"] = json!(flags);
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

/// A store logged in on the first world, discovery saying `flags`, before any READY.
fn logged_in(flags: bool) -> App {
    let mut app = App::new(CoreConfig::new(first()));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(flags))));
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

/// The JSON body of each request that can carry a flag.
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
            ApiRequest::UpdateGuild { request, .. } => {
                Some(serde_json::to_value(&**request).expect("guild update"))
            }
            _ => None,
        })
        .collect()
}

fn code(text: &str) -> FlagCode {
    FlagCode::new(text).expect("flag code")
}

fn wear_flag(flag: Patch<FlagCode>) -> SetCosmetics {
    SetCosmetics {
        flag,
        ..SetCosmetics::default()
    }
}

/// Saves `choice` in the guild and answers its write as failed (a network error), so the
/// next save is not held back.
fn save(app: &mut App, choice: SetCosmetics) -> Vec<Effect> {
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
                error: flaxative_core::CoreError::Network("test".to_owned()),
            });
        }
    }
    effects
}

fn flagged() -> MemberCosmetics {
    let member: Value = serde_json::from_str(MEMBER_WITH_FLAG).expect("member fixture");
    serde_json::from_value(member["cosmetics"].clone()).expect("cosmetics")
}

#[test]
fn capability_follows_live_ready_only() {
    let mut app = logged_in(true);
    assert!(app.session.flag_banners_advertised);
    assert!(!app.session.flag_banners);
    assert!(!app.flag_banners_shown());

    // A cached READY that lists the feature (the restore path) grants nothing.
    let mut restored = App::new(CoreConfig::new(first()));
    let mut settings = LocalSettings::new(Uuid::from_u128(1528), "status-token".to_owned());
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
    assert!(restored.session.user().is_some());
    assert!(!restored.session.flag_banners);

    connect(&mut app, "s1", CAPABLE);
    assert!(app.flag_banners_shown());
    assert!(app.flag_banners_live());
    // Kept across a disconnect (rows do not flicker), but nothing sends.
    state(&mut app, GatewayState::Reconnecting);
    assert!(app.flag_banners_shown());
    assert!(!app.flag_banners_live());
    // A new connection's READY without it takes it away.
    connect(&mut app, "s2", COSMETICS_ONLY);
    assert!(!app.flag_banners_shown());
    assert!(!app.flag_banners_live());
    // Discovery saying no does not matter: only the READY.
    let mut quiet = logged_in(false);
    connect(&mut quiet, "s1", CAPABLE);
    assert!(quiet.flag_banners_live());
    act(&mut quiet, UserAction::Logout);
    assert!(!quiet.session.flag_banners);
}

/// The row keeps the flag only with the capability; the banner stays beside it as the
/// fallback the view draws when it has no art for the code.
#[test]
fn the_row_carries_the_flag_only_with_the_capability() {
    let cosmetics = flagged();
    let mut app = logged_in(true);
    connect(&mut app, "s1", COSMETICS_ONLY);
    let row = row_cosmetics(&app, Some(&cosmetics)).expect("the banner");
    assert_eq!(
        row.flag, None,
        "a payload's flag is ignored without the capability"
    );
    assert!(row.banner.is_some());

    connect(&mut app, "s2", CAPABLE);
    let row = row_cosmetics(&app, Some(&cosmetics)).expect("row");
    assert_eq!(row.flag, Some(code("CA")));
    assert!(row.banner.is_some(), "the fallback is kept");

    // A flag alone is a row of its own.
    let only = MemberCosmetics {
        flag: Some(code("CA-QC")),
        ..MemberCosmetics::default()
    };
    assert_eq!(
        row_cosmetics(&app, Some(&only)).and_then(|row| row.flag),
        Some(code("CA-QC"))
    );
    // "Show member name styles" off: nothing, the flag included.
    let (mut machine, _account) =
        LocalSettings::new(Uuid::nil(), "status-token".to_owned()).split();
    machine.accessibility.show_member_name_styles = false;
    std::sync::Arc::make_mut(&mut app.machine).settings = Some(machine);
    assert_eq!(row_cosmetics(&app, Some(&only)), None);
}

#[test]
fn no_flag_leaves_without_the_live_capability() {
    let mut app = logged_in(true);
    connect(&mut app, "s1", COSMETICS_ONLY);
    // A flag with a banner: the banner goes alone.
    let both = SetCosmetics {
        nameplate_id: Patch::Set(PLATE),
        flag: Patch::Set(code("JP")),
        ..SetCosmetics::default()
    };
    assert_eq!(
        bodies(&save(&mut app, both)),
        [json!({"nameplate_id": PLATE.0.to_string()})]
    );
    // A flag alone does not leave, and the save is answered as failed.
    let only = save(&mut app, wear_flag(Patch::Set(code("JP"))));
    assert_eq!(requests(&only).len(), 0, "{only:?}");
    assert!(!app.cosmetics.picker_saving());
    assert!(app.cosmetics.picker.error.is_some());
    // Clearing is held back the same way.
    assert_eq!(requests(&save(&mut app, wear_flag(Patch::Clear))).len(), 0);

    // Live: set, clear and "everywhere" carry it.
    connect(&mut app, "s2", CAPABLE);
    assert_eq!(
        bodies(&save(&mut app, wear_flag(Patch::Set(code("CA-QC"))))),
        [json!({"flag": "CA-QC"})]
    );
    assert_eq!(
        bodies(&save(&mut app, wear_flag(Patch::Clear))),
        [json!({"flag": null})]
    );
    let everywhere = act(
        &mut app,
        UserAction::CosmeticsEverywhere(wear_flag(Patch::Set(code("US-MD")))),
    );
    assert_eq!(bodies(&everywhere), [json!({"flag": "US-MD"})]);

    // Between a disconnect and the next READY: held back again.
    state(&mut app, GatewayState::Reconnecting);
    assert_eq!(
        requests(&save(&mut app, wear_flag(Patch::Set(code("FR"))))).len(),
        0
    );
}

#[test]
fn strip_flag_fields_keeps_the_rest() {
    let mut set = ApiRequest::SetMemberCosmetics {
        guild_id: GUILD,
        choice: SetCosmetics {
            name_font_id: Patch::Clear,
            flag: Patch::Set(code("US")),
            ..SetCosmetics::default()
        },
    };
    assert!(strip_flag_fields(&mut set, true), "live: unchanged");
    assert!(strip_flag_fields(&mut set, false));
    assert!(
        matches!(&set, ApiRequest::SetMemberCosmetics { choice, .. } if choice.flag.is_keep() && !choice.name_font_id.is_keep())
    );
    let mut reset = ApiRequest::ResetMemberCosmetics {
        guild_id: GUILD,
        user_id: ADA,
        reset: ResetCosmetics {
            nameplate: false,
            name_font: false,
            personal_nameplate: false,
            flag: true,
        },
    };
    assert!(!strip_flag_fields(&mut reset, false), "nothing left");
    // A guild PATCH changing bit 2 only goes; one changing bit 0 only stays.
    let patch = |changed: u32| ApiRequest::UpdateGuild {
        guild_id: GUILD,
        request: Box::new(GuildUpdateRequest {
            nameplate_flags: Some(NameplateFlags::from_bits(5 & changed)),
            nameplate_flags_mask: Some(changed),
            ..GuildUpdateRequest::default()
        }),
        icon: None,
        banner: None,
        sudo: None,
    };
    assert!(!strip_flag_fields(
        &mut patch(NameplateFlags::HIDE_FLAGS),
        false
    ));
    let mut personal = patch(NameplateFlags::HIDE_PERSONAL);
    assert!(strip_flag_fields(&mut personal, false));
    assert!(
        matches!(&personal, ApiRequest::UpdateGuild { request, .. } if request.nameplate_flags_mask == Some(1))
    );
    let mut both = patch(5);
    assert!(strip_flag_fields(&mut both, false));
    let ApiRequest::UpdateGuild { request, .. } = &both else {
        panic!("{both:?}");
    };
    assert_eq!(
        serde_json::to_value(&**request).expect("body"),
        json!({"nameplate_flags": 1, "nameplate_flags_mask": 1})
    );
    // And the personal gate, the other way round.
    let mut both = patch(5);
    assert!(flaxative_core::strip_personal_fields(&mut both, false));
    let ApiRequest::UpdateGuild { request, .. } = &both else {
        panic!("{both:?}");
    };
    assert_eq!(
        serde_json::to_value(&**request).expect("body"),
        json!({"nameplate_flags": 4, "nameplate_flags_mask": 4})
    );
    assert!(FLAGS_NOT_AVAILABLE.contains("Flag banners"));
}

#[test]
fn the_reset_takes_the_flag_off_too() {
    let mut app = logged_in(true);
    connect(&mut app, "s1", CAPABLE);
    let reset = act(
        &mut app,
        UserAction::ResetMemberCosmetics {
            guild: GUILD,
            user: ADA,
        },
    );
    assert_eq!(
        bodies(&reset),
        [json!({"nameplate": true, "name_font": true, "flag": true})]
    );
    // Without the feature: today's reset.
    let mut old = logged_in(true);
    connect(&mut old, "s1", COSMETICS_ONLY);
    let reset = act(
        &mut old,
        UserAction::ResetMemberCosmetics {
            guild: GUILD,
            user: ADA,
        },
    );
    assert_eq!(
        bodies(&reset),
        [json!({"nameplate": true, "name_font": true})]
    );
}

/// The store with the Moderation tab of the READY guild (owned by the user) open, its
/// `nameplate_flags` at `bits`, on a READY listing `features`.
fn moderation(features: &[&str], bits: u32) -> App {
    let mut app = logged_in(true);
    let mut d = ready_payload("s1", features);
    d["guilds"][0]["properties"]["nameplate_flags"] = json!(bits);
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: "s1".to_owned(),
    }));
    app.apply(dispatch("READY", d));
    act(
        &mut app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Moderation),
        }),
    );
    app
}

fn moderation_tab(app: &App) -> flaxative_core::admin::guild::ModerationModel {
    let model = flaxative_core::admin::guild::settings_model(app).expect("settings open");
    let flaxative_core::admin::guild::GuildPage::Moderation(page) = model.page else {
        panic!("not the Moderation tab");
    };
    page
}

fn edit(app: &mut App, edit: FieldEdit) {
    act(
        app,
        UserAction::Admin(AdminAction::Form(FormAction::Edit(edit))),
    );
}

fn save_form(app: &mut App) -> Vec<Value> {
    bodies(&act(
        app,
        UserAction::Admin(AdminAction::Form(FormAction::Save)),
    ))
}

#[test]
fn the_moderation_switch_sends_bit_two_and_keeps_bit_zero() {
    // Personal banners hidden (bit 0) and an unknown bit 4: turning flags off sends bits 0
    // and 2 as the switches show them, never bit 4 (the server keeps it).
    let mut app = moderation(BOTH, 0b1_0001);
    let tab = moderation_tab(&app);
    assert_eq!(tab.flag_banners.map(|switch| switch.on), Some(true));
    edit(&mut app, FieldEdit::ShowFlagBanners(false));
    let tab = moderation_tab(&app);
    assert_eq!(tab.flag_banners.map(|switch| switch.on), Some(false));
    assert_eq!(
        save_form(&mut app),
        [json!({"nameplate_flags": 4, "nameplate_flags_mask": 4})]
    );

    // Turning it back on from a community hiding flags: mask 4, bit 2 clear.
    let mut app = moderation(CAPABLE, 0b100);
    edit(&mut app, FieldEdit::ShowFlagBanners(true));
    assert_eq!(
        save_form(&mut app),
        [json!({"nameplate_flags": 0, "nameplate_flags_mask": 4})]
    );

    // Only the personal switch, on a server with flag banners: mask 1.
    let mut app = moderation(BOTH, 0b100);
    edit(&mut app, FieldEdit::ShowPersonalBanners(false));
    assert_eq!(
        save_form(&mut app),
        [json!({"nameplate_flags": 1, "nameplate_flags_mask": 1})]
    );
    // Both: mask 5.
    let mut app = moderation(BOTH, 0b1);
    edit(&mut app, FieldEdit::ShowPersonalBanners(true));
    edit(&mut app, FieldEdit::ShowFlagBanners(false));
    assert_eq!(
        save_form(&mut app),
        [json!({"nameplate_flags": 4, "nameplate_flags_mask": 5})]
    );
}

/// A server without flag banners gets exactly today's PATCH: bit 0 alone, no mask, whatever
/// other bits the community has.
#[test]
fn a_server_without_flag_banners_gets_the_legacy_patch() {
    let personal_only = &[
        "presence_activities",
        "member_cosmetics",
        "personal_nameplates",
    ];
    let mut app = moderation(personal_only, 0b110);
    edit(&mut app, FieldEdit::ShowPersonalBanners(false));
    assert_eq!(save_form(&mut app), [json!({"nameplate_flags": 1})]);
}

#[test]
fn without_the_feature_there_is_no_switch_and_no_bit_two() {
    let mut app = moderation(COSMETICS_ONLY, 0);
    let tab = moderation_tab(&app);
    assert_eq!(tab.flag_banners, None);
    edit(&mut app, FieldEdit::ShowFlagBanners(false));
    assert_eq!(
        save_form(&mut app),
        Vec::<Value>::new(),
        "the edit is dropped"
    );

    // Live switch held back across a disconnect: nothing leaves, the edit stays.
    let mut app = moderation(CAPABLE, 0);
    state(&mut app, GatewayState::Reconnecting);
    edit(&mut app, FieldEdit::ShowFlagBanners(false));
    assert_eq!(save_form(&mut app), Vec::<Value>::new());
}

#[test]
fn the_menu_names_the_flag_in_the_reset() {
    use flaxative_core::menus::user::{
        RESET_MEMBER_COSMETICS, RESET_MEMBER_COSMETICS_FLAG, cosmetics_rows,
    };
    let labels = |app: &App| -> Vec<String> {
        cosmetics_rows(app, GUILD, ADA)
            .into_iter()
            .map(|row| row.label)
            .collect()
    };
    for (features, label) in [
        (CAPABLE, RESET_MEMBER_COSMETICS_FLAG),
        (COSMETICS_ONLY, RESET_MEMBER_COSMETICS),
    ] {
        let mut app = logged_in(true);
        connect(&mut app, "s1", features);
        let mut member: Value = serde_json::from_str(MEMBER_WITH_FLAG).expect("member");
        member["guild_id"] = json!(GUILD.0.to_string());
        member["user"]["id"] = json!(ADA.0.to_string());
        app.apply(dispatch("GUILD_MEMBER_UPDATE", member));
        assert!(
            labels(&app).iter().any(|row| row == label),
            "{features:?}: {:?}",
            labels(&app)
        );
    }
}

/// On a server with flag banners and without personal ones, the user's own choices in a
/// community are still asked for (their `flag` and `flag_displayed`), and only while flag
/// banners are live (review finding 6).
#[test]
fn my_choices_are_fetched_without_personal_banners() {
    let mut app = logged_in(true);
    connect(&mut app, "s1", CAPABLE);
    assert!(!app.session.personal_nameplates);
    let effects = act(&mut app, UserAction::LoadMyGuildCosmetics { guild: GUILD });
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
    let mine: fluxer_proto::models::MyGuildCosmetics = serde_json::from_value(json!({
        "nameplate_id": null, "personal_nameplate_id": null, "name_font_id": null,
        "personal_displayed": false, "flag": "CA", "flag_displayed": false
    }))
    .expect("mine");
    app.apply(CoreEvent::Api(ApiResult::MyGuildCosmetics {
        id,
        guild_id: GUILD,
        cosmetics: mine,
    }));
    assert_eq!(
        app.cosmetics
            .my_guild
            .get(&GUILD)
            .and_then(|mine| mine.flag),
        Some(code("CA"))
    );
    // Not live: nothing leaves.
    let mut app = logged_in(true);
    connect(&mut app, "s1", CAPABLE);
    state(&mut app, GatewayState::Reconnecting);
    assert!(
        requests(&act(
            &mut app,
            UserAction::LoadMyGuildCosmetics { guild: GUILD }
        ))
        .is_empty()
    );
    // Without either feature: nothing.
    let mut app = logged_in(true);
    connect(&mut app, "s1", COSMETICS_ONLY);
    assert!(
        requests(&act(
            &mut app,
            UserAction::LoadMyGuildCosmetics { guild: GUILD }
        ))
        .is_empty()
    );
}

/// A save carrying a personal part and a flag, personal banners not live: the personal part
/// goes, the flag keeps the request alive (review finding 10).
#[test]
fn a_flag_keeps_a_request_the_personal_gate_strips() {
    let mut save = ApiRequest::SetMemberCosmetics {
        guild_id: GUILD,
        choice: SetCosmetics {
            personal_nameplate_id: Patch::Set(PLATE),
            flag: Patch::Set(code("JP")),
            ..SetCosmetics::default()
        },
    };
    assert!(flaxative_core::strip_personal_fields(&mut save, false));
    assert!(
        matches!(&save, ApiRequest::SetMemberCosmetics { choice, .. }
        if choice.personal_nameplate_id.is_keep() && choice.flag == Patch::Set(code("JP")))
    );
}

/// The reset row names the flag only when the reset will take it off: while live (review
/// finding 11).
#[test]
fn the_reset_label_follows_the_live_capability() {
    use flaxative_core::menus::user::{RESET_MEMBER_COSMETICS, cosmetics_rows};
    let mut app = logged_in(true);
    connect(&mut app, "s1", CAPABLE);
    let mut member: Value = serde_json::from_str(MEMBER_WITH_FLAG).expect("member");
    member["guild_id"] = json!(GUILD.0.to_string());
    member["user"]["id"] = json!(ADA.0.to_string());
    app.apply(dispatch("GUILD_MEMBER_UPDATE", member));
    state(&mut app, GatewayState::Reconnecting);
    assert!(app.flag_banners_shown() && !app.flag_banners_live());
    let labels: Vec<String> = cosmetics_rows(&app, GUILD, ADA)
        .into_iter()
        .map(|row| row.label)
        .collect();
    assert!(
        labels.iter().any(|label| label == RESET_MEMBER_COSMETICS),
        "{labels:?}"
    );
}

/// The masked PATCH only while flag banners are live; a READY without them (the same
/// community, the personal switch edited) sends exactly today's body (review finding 12).
#[test]
fn the_mask_needs_the_live_capability() {
    let mut app = moderation(BOTH, 0);
    // A new connection whose READY lists personal banners only.
    let personal_only = &[
        "presence_activities",
        "member_cosmetics",
        "personal_nameplates",
    ];
    connect(&mut app, "s2", personal_only);
    act(
        &mut app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Moderation),
        }),
    );
    edit(&mut app, FieldEdit::ShowPersonalBanners(false));
    assert_eq!(save_form(&mut app), [json!({"nameplate_flags": 1})]);
}

/// The answer to the first `GET …/members/@me/cosmetics` among `effects`, given as `flag`.
fn answer_my_choices(app: &mut App, effects: &[Effect], flag: Option<&str>) {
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
    let mine: fluxer_proto::models::MyGuildCosmetics = serde_json::from_value(json!({
        "nameplate_id": null, "personal_nameplate_id": null, "name_font_id": null,
        "personal_displayed": false, "flag": flag, "flag_displayed": true
    }))
    .expect("mine");
    app.apply(CoreEvent::Api(ApiResult::MyGuildCosmetics {
        id,
        guild_id: GUILD,
        cosmetics: mine,
    }));
}

/// `GUILD_MEMBER_UPDATE` in `GUILD` for the member whose user id is `user`.
fn member_update_of(user: Snowflake) -> CoreEvent {
    let mut member: Value = serde_json::from_str(MEMBER_WITH_FLAG).expect("member fixture");
    member["user"]["id"] = json!(user.0.to_string());
    member["guild_id"] = json!(GUILD.0.to_string());
    dispatch("GUILD_MEMBER_UPDATE", member)
}

/// Charles, 2026-11-30: after setting a flag with "Use in all communities", reopening the
/// sheet showed no flag (and so no "Remove flag"). The route answers 202 at once and a job
/// applies the choice later, so the choices fetched right after its answer were the old ones
/// and were kept. The user's own member update now makes them be asked for again.
#[test]
fn my_choices_are_asked_again_when_my_own_member_changes() {
    // With flag banners alone, and with personal banners too (two reducer paths).
    for features in [CAPABLE, BOTH] {
        own_member_update_refreshes(features);
    }
    // Choices never asked for in a community are not fetched because of a member update.
    let mut app = logged_in(true);
    connect(&mut app, "s1", CAPABLE);
    let me = app.session.user().expect("logged in").id;
    let effects = app.apply(member_update_of(me));
    assert!(requests(&effects).is_empty(), "{effects:?}");
}

fn own_member_update_refreshes(features: &[&str]) {
    let mut app = logged_in(true);
    connect(&mut app, "s1", features);
    let me = app.session.user().expect("logged in").id;
    let effects = act(&mut app, UserAction::LoadMyGuildCosmetics { guild: GUILD });
    answer_my_choices(&mut app, &effects, None);
    assert_eq!(
        app.cosmetics.my_guild.get(&GUILD).map(|mine| mine.flag),
        Some(None),
        "the old choices are known"
    );
    // Another member's update asks for nothing.
    let effects = app.apply(member_update_of(ADA));
    assert!(requests(&effects).is_empty(), "{effects:?}");
    // The user's own: one request, and its answer is what the sheet reads.
    let effects = app.apply(member_update_of(me));
    assert_eq!(
        requests(&effects)
            .iter()
            .filter(
                |req| matches!(req, ApiRequest::MyGuildCosmetics { guild_id } if *guild_id == GUILD)
            )
            .count(),
        1,
        "{effects:?}"
    );
    answer_my_choices(&mut app, &effects, Some("CA-QC"));
    assert_eq!(
        app.cosmetics
            .my_guild
            .get(&GUILD)
            .and_then(|mine| mine.flag),
        Some(code("CA-QC"))
    );
}
