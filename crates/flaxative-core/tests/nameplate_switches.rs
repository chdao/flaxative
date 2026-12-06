//! The community banner switches in the store (#1541): the capability (the last live READY's
//! `nameplate_switches_external`, under flag banners' liveness rule), the two Moderation switches
//! ("Show banners from other communities", bit 1; "Let members wear this community's banners
//! elsewhere", bit 4) and the gate that strips their bits from a PATCH while not live.
//!
//! Every instance here is a local one (`127.0.0.1:4567`); no effect is carried out.

use flaxative_core::admin::form::{FieldEdit, FormAction};
use flaxative_core::admin::guild::GuildTab;
use flaxative_core::{
    AdminAction, ApiRequest, ApiResult, App, CoreConfig, CoreEvent, Effect, GatewayState,
    SWITCHES_NOT_AVAILABLE, UserAction, strip_switch_fields,
};
use fluxer_proto::models::{GuildUpdateRequest, NameplateFlags};
use fluxer_proto::{GatewayEvent, LoginResponse, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The `READY` guild, owned by the user.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);

const SWITCHES: &[&str] = &[
    "presence_activities",
    "member_cosmetics",
    "nameplate_switches_external",
];
const ALL: &[&str] = &[
    "presence_activities",
    "member_cosmetics",
    "personal_nameplates",
    "flag_banners",
    "guild_tags",
    "nameplate_switches_external",
];
const FLAGS_ONLY: &[&str] = &["presence_activities", "member_cosmetics", "flag_banners"];

fn first() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

fn well_known() -> WellKnown {
    let base = first().as_str().trim_end_matches('/').to_owned();
    let ws = base.replacen("http", "ws", 1);
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", &ws)
        .replace("https://fluxer.forked.io", &base);
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    document["features"]["nameplate_switches_external"] = json!(true);
    serde_json::from_value(document).expect("well_known document")
}

fn dispatch(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("well-formed dispatch"))
}

/// The fixture's READY of connection `session`, with `features`; the guild has `bits`.
fn ready_payload(session: &str, features: &[&str], bits: u32) -> Value {
    let mut d = serde_json::from_str::<Value>(READY).expect("ready fixture")["d"].clone();
    d["session_id"] = json!(session);
    d["gateway_features"] = json!(features);
    d["guilds"][0]["properties"]["nameplate_flags"] = json!(bits);
    d
}

fn connect(app: &mut App, session: &str, features: &[&str], bits: u32) -> Vec<Effect> {
    let mut effects = app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: session.to_owned(),
    }));
    effects.extend(app.apply(dispatch("READY", ready_payload(session, features, bits))));
    effects
}

fn logged_in() -> App {
    let mut app = App::new(CoreConfig::new(first()));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login fixture");
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    app
}

fn live(features: &[&str], bits: u32) -> App {
    let mut app = logged_in();
    connect(&mut app, "s1", features, bits);
    app
}

fn requests(effects: &[Effect]) -> Vec<(flaxative_core::EffectId, &ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req)),
            _ => None,
        })
        .collect()
}

fn moderation(features: &[&str], bits: u32) -> App {
    let mut app = live(features, bits);
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Moderation),
        },
    )));
    app
}

fn moderation_tab(app: &App) -> flaxative_core::admin::guild::ModerationModel {
    let model = flaxative_core::admin::guild::settings_model(app).expect("settings open");
    let flaxative_core::admin::guild::GuildPage::Moderation(page) = model.page else {
        panic!("not the Moderation tab");
    };
    page
}

fn save_form(app: &mut App, edit: FieldEdit) -> Vec<Value> {
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Form(
        FormAction::Edit(edit),
    ))));
    let effects = app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Form(
        FormAction::Save,
    ))));
    requests(&effects)
        .into_iter()
        .filter_map(|(_, req)| match req {
            ApiRequest::UpdateGuild { request, .. } => {
                Some(serde_json::to_value(&**request).expect("patch"))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_capability_follows_the_live_ready_only() {
    // Discovery alone says it, but grants nothing.
    let app = logged_in();
    assert!(app.session.nameplate_switches_advertised);
    assert!(!app.session.nameplate_switches);
    assert!(!app.session.nameplate_switches_live());
    let mut app = live(SWITCHES, 0);
    assert!(app.session.nameplate_switches_live());
    // A disconnect keeps the answer (no flicker) but nothing is live until the next READY.
    app.apply(CoreEvent::GatewayState(GatewayState::Disconnected));
    assert!(app.session.nameplate_switches);
    assert!(!app.session.nameplate_switches_live());
    // A READY without it takes it away.
    connect(&mut app, "s2", FLAGS_ONLY, 0);
    assert!(!app.session.nameplate_switches);
}

#[test]
fn the_switches_send_bits_1_and_4_with_their_mask() {
    let mut app = moderation(SWITCHES, 0);
    let tab = moderation_tab(&app);
    assert_eq!(
        tab.external_banners.map(|s| (s.on, s.live)),
        Some((true, true))
    );
    assert_eq!(
        tab.share_banners.map(|s| (s.on, s.live)),
        Some((true, true))
    );
    assert_eq!(
        save_form(&mut app, FieldEdit::ShowExternalBanners(false)),
        [json!({"nameplate_flags": 2, "nameplate_flags_mask": 2})]
    );
    let mut app = moderation(SWITCHES, 0);
    assert_eq!(
        save_form(&mut app, FieldEdit::ShareBanners(false)),
        [json!({"nameplate_flags": 16, "nameplate_flags_mask": 16})]
    );
    // Both on again, from a community that has both bits and others the client keeps.
    let mut app = moderation(ALL, 0b1_1110);
    let tab = moderation_tab(&app);
    assert_eq!(tab.external_banners.map(|s| s.on), Some(false));
    assert_eq!(tab.share_banners.map(|s| s.on), Some(false));
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Form(
        FormAction::Edit(FieldEdit::ShowExternalBanners(true)),
    ))));
    assert_eq!(
        save_form(&mut app, FieldEdit::ShareBanners(true)),
        [json!({"nameplate_flags": 0, "nameplate_flags_mask": 18})]
    );
}

#[test]
fn without_the_capability_no_switch_shows_and_no_bit_is_sent() {
    let mut app = moderation(FLAGS_ONLY, 0);
    let tab = moderation_tab(&app);
    assert_eq!(tab.external_banners, None);
    assert_eq!(tab.share_banners, None);
    assert!(save_form(&mut app, FieldEdit::ShowExternalBanners(false)).is_empty());
    assert!(save_form(&mut app, FieldEdit::ShareBanners(false)).is_empty());
    // A flag change on that server keeps the flag mask alone.
    assert_eq!(
        save_form(&mut app, FieldEdit::ShowFlagBanners(false)),
        [json!({"nameplate_flags": 4, "nameplate_flags_mask": 4})]
    );
}

#[test]
fn the_gate_strips_bits_1_and_4_while_not_live() {
    let patch = |bits: u32, mask: u32| ApiRequest::UpdateGuild {
        guild_id: GUILD,
        request: Box::new(GuildUpdateRequest {
            nameplate_flags: Some(NameplateFlags::from_bits(bits)),
            nameplate_flags_mask: Some(mask),
            ..GuildUpdateRequest::default()
        }),
        icon: None,
        banner: None,
        sudo: None,
    };
    // Bits 2, 1 and 4: only bit 2 is left.
    let mut mixed = patch(0b1_0110, 0b1_0110);
    assert!(strip_switch_fields(&mut mixed, false));
    let ApiRequest::UpdateGuild { request, .. } = &mixed else {
        unreachable!()
    };
    assert_eq!(request.nameplate_flags_mask, Some(4));
    assert_eq!(request.nameplate_flags.map(NameplateFlags::bits), Some(4));
    // The switches alone: nothing left to send.
    let mut alone = patch(18, 18);
    assert!(!strip_switch_fields(&mut alone, false));
    // Live: untouched.
    let mut kept = patch(18, 18);
    assert!(strip_switch_fields(&mut kept, true));
    let ApiRequest::UpdateGuild { request, .. } = &kept else {
        unreachable!()
    };
    assert_eq!(request.nameplate_flags_mask, Some(18));
    assert_eq!(request.nameplate_flags.map(NameplateFlags::bits), Some(18));
    // A PATCH without either bit is left alone.
    let mut legacy = ApiRequest::UpdateGuild {
        guild_id: GUILD,
        request: Box::new(GuildUpdateRequest {
            nameplate_flags: Some(NameplateFlags::from_bits(1)),
            ..GuildUpdateRequest::default()
        }),
        icon: None,
        banner: None,
        sudo: None,
    };
    assert!(strip_switch_fields(&mut legacy, false));
    assert!(SWITCHES_NOT_AVAILABLE.contains("banner"));
}

#[test]
fn a_switch_saved_after_a_disconnect_is_not_sent() {
    let mut app = moderation(SWITCHES, 0);
    app.apply(CoreEvent::GatewayState(GatewayState::Disconnected));
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Form(
        FormAction::Edit(FieldEdit::ShareBanners(false)),
    ))));
    let effects = app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Form(
        FormAction::Save,
    ))));
    assert!(
        requests(&effects)
            .iter()
            .all(|(_, req)| !matches!(req, ApiRequest::UpdateGuild { .. })),
        "nothing carrying bit 4 leaves while not live"
    );
}
