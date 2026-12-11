//! Message retention in the store (#1589): the capability (the discovery document's
//! `features.message_retention`), "Message retention" in community settings → Overview and in a
//! channel's Overview (its form state, what the PATCH carries: `null` vs `0` vs a value, which
//! values are taken), and the gate that strips the field from a PATCH to an instance without
//! it. The server's deletes are ordinary `MESSAGE_DELETE` /
//! `MESSAGE_DELETE_BULK` (`tests/messages.rs`); one of them is replayed here as it travels.
//!
//! Every instance here is a local one (`127.0.0.1:4567`); no effect is carried out.

use flaxative_core::admin::channel::{ChannelPage, ChannelTab};
use flaxative_core::admin::form::{FieldEdit, FormAction};
use flaxative_core::admin::guild::{GuildPage, GuildTab};
use flaxative_core::admin::retention::RetentionModel;
use flaxative_core::chat::Confirm;
use flaxative_core::{
    AdminAction, ApiRequest, ApiResult, App, CoreConfig, CoreEvent, Effect, GatewayState,
    RETENTION_NOT_AVAILABLE, UserAction, strip_retention_fields,
};
use fluxer_proto::models::{ChannelUpdateRequest, GuildUpdateRequest};
use fluxer_proto::{GatewayEvent, LoginResponse, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The `READY` guild, owned by the user.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// A forum added to the READY's guild here.
const FORUM: Snowflake = Snowflake(1_554_245_927_860_961_290);

const WEEK: u32 = 604_800;
const MONTH: u32 = 2_592_000;
const YEAR: u32 = 31_536_000;

/// The instance's discovery document says `features.message_retention: true`.
const RETENTION: bool = true;
const WITHOUT: bool = false;

fn first() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

fn well_known(retention: bool) -> WellKnown {
    let base = first().as_str().trim_end_matches('/').to_owned();
    let ws = base.replacen("http", "ws", 1);
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", &ws)
        .replace("https://fluxer.forked.io", &base);
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    if retention {
        document["features"]["message_retention"] = json!(true);
    }
    serde_json::from_value(document).expect("well_known document")
}

fn dispatch(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("well-formed dispatch"))
}

/// The fixture's READY of connection `session`; the guild keeps messages for `community`
/// seconds and #general has `general` (absent when `None`).
fn ready_payload(session: &str, community: Option<u32>, general: Option<u32>) -> Value {
    let mut d = serde_json::from_str::<Value>(READY).expect("ready fixture")["d"].clone();
    d["session_id"] = json!(session);
    d["guilds"][0]["properties"]["message_retention_seconds"] = json!(community);
    let channels = d["guilds"][0]["channels"].as_array_mut().expect("channels");
    for channel in channels.iter_mut() {
        if channel["id"] == GENERAL.to_string()
            && let Some(seconds) = general
        {
            channel["message_retention_seconds"] = json!(seconds);
        }
    }
    channels.push(json!({
        "id": FORUM.to_string(),
        "guild_id": GUILD.to_string(),
        "type": 15,
        "name": "ideas",
        "position": 6,
        "parent_id": LOBBY.to_string(),
    }));
    d
}

fn connect(app: &mut App, session: &str, community: Option<u32>, general: Option<u32>) {
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: session.to_owned(),
    }));
    app.apply(dispatch(
        "READY",
        ready_payload(session, community, general),
    ));
}

fn logged_in(retention: bool) -> App {
    let mut app = App::new(CoreConfig::new(first()));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(retention))));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login fixture");
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    app
}

fn live(retention: bool, community: Option<u32>, general: Option<u32>) -> App {
    let mut app = logged_in(retention);
    connect(&mut app, "s1", community, general);
    app
}

fn admin(app: &mut App, action: AdminAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Admin(action)))
}

fn edit(app: &mut App, edit: FieldEdit) {
    admin(app, AdminAction::Form(FormAction::Edit(edit)));
}

fn save(app: &mut App) -> Vec<Effect> {
    admin(app, AdminAction::Form(FormAction::Save))
}

/// "Save changes" on a change that asks first: the confirm is shown and nothing is sent; then
/// its "Delete old messages".
fn save_confirming(app: &mut App) -> Vec<Effect> {
    let effects = save(app);
    assert!(
        guild_bodies(&effects).is_empty() && channel_bodies(&effects).is_empty(),
        "nothing sent before the confirm"
    );
    assert!(
        matches!(app.chat.confirm, Some(Confirm::MessageRetention { .. })),
        "the confirm asks"
    );
    let effects = admin(app, AdminAction::ConfirmRetention);
    assert_eq!(app.chat.confirm, None, "the confirm closes");
    effects
}

fn asked(app: &App) -> Option<u32> {
    match app.chat.confirm {
        Some(Confirm::MessageRetention { seconds }) => Some(seconds),
        _ => None,
    }
}

fn guild_bodies(effects: &[Effect]) -> Vec<Value> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::UpdateGuild { request, .. },
                ..
            } => Some(serde_json::to_value(&**request).expect("patch")),
            _ => None,
        })
        .collect()
}

fn channel_bodies(effects: &[Effect]) -> Vec<Value> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::UpdateChannel { request, .. },
                ..
            } => Some(serde_json::to_value(&**request).expect("patch")),
            _ => None,
        })
        .collect()
}

fn open_overview(app: &mut App) {
    admin(
        app,
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Overview),
        },
    );
}

fn guild_retention(app: &App) -> Option<RetentionModel> {
    let model = flaxative_core::admin::guild::settings_model(app).expect("settings open");
    let GuildPage::Overview(page) = model.page else {
        panic!("not the Overview tab");
    };
    page.message_retention
}

fn open_channel(app: &mut App, channel_id: Snowflake) {
    admin(
        app,
        AdminAction::OpenChannelSettings {
            channel_id,
            tab: Some(ChannelTab::Overview),
        },
    );
}

fn channel_retention(app: &App) -> Option<RetentionModel> {
    let model = flaxative_core::admin::channel::settings_model(app).expect("settings open");
    let ChannelPage::Overview(page) = model.page else {
        panic!("not the Overview tab");
    };
    page.message_retention
}

fn guild_dirty(app: &App) -> bool {
    app.admin
        .guild_settings
        .as_ref()
        .is_some_and(|settings| settings.overview.dirty())
}

fn channel_dirty(app: &App) -> bool {
    app.admin
        .channel_settings
        .as_ref()
        .is_some_and(|settings| settings.overview.dirty())
}

// ---------------------------------------------------------------------------------------
// The capability

#[test]
fn discovery_grants_it() {
    let app = logged_in(RETENTION);
    assert!(
        app.session.message_retention,
        "from discovery, before READY"
    );
    let app = live(RETENTION, None, None);
    assert!(app.session.message_retention);
    // A disconnect does not take it away.
    let mut app = app;
    app.apply(CoreEvent::GatewayState(GatewayState::Connecting));
    assert!(app.session.message_retention);
    let app = live(WITHOUT, None, None);
    assert!(!app.session.message_retention);
}

#[test]
fn hidden_without_the_capability() {
    let mut app = live(WITHOUT, Some(WEEK), None);
    open_overview(&mut app);
    assert_eq!(guild_retention(&app), None);
    // An edit changes nothing either.
    edit(&mut app, FieldEdit::MessageRetention(Some(YEAR)));
    assert!(!guild_dirty(&app));
    for channel in [GENERAL, NEWS, HANGOUT, FORUM] {
        open_channel(&mut app, channel);
        assert_eq!(channel_retention(&app), None, "{channel:?}");
        edit(&mut app, FieldEdit::MessageRetention(Some(0)));
        assert!(!channel_dirty(&app));
    }
}

// ---------------------------------------------------------------------------------------
// Community settings → Overview

#[test]
fn the_community_dropdown_shows_the_guilds_value() {
    let mut app = live(RETENTION, Some(WEEK), None);
    open_overview(&mut app);
    let model = guild_retention(&app).expect("shown");
    assert_eq!(model.value, Some(WEEK));
    let labels: Vec<&str> = model.choices.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Off", "1 day", "1 week", "1 month", "3 months", "6 months", "1 year"
        ]
    );

    let mut off = live(RETENTION, None, None);
    open_overview(&mut off);
    assert_eq!(guild_retention(&off).expect("shown").value, None);
}

#[test]
fn the_community_patch_carries_a_value_or_null() {
    let mut app = live(RETENTION, None, None);
    open_overview(&mut app);
    edit(&mut app, FieldEdit::MessageRetention(Some(MONTH)));
    assert!(guild_dirty(&app));
    assert_eq!(guild_retention(&app).expect("shown").value, Some(MONTH));
    let bodies = guild_bodies(&save_confirming(&mut app));
    assert_eq!(bodies, [json!({"message_retention_seconds": MONTH})]);

    // Off is `null`.
    let mut app = live(RETENTION, Some(YEAR), None);
    open_overview(&mut app);
    edit(&mut app, FieldEdit::MessageRetention(None));
    let bodies = guild_bodies(&save(&mut app));
    assert_eq!(bodies, [json!({"message_retention_seconds": null})]);

    // 0 is off too.
    let mut app = live(RETENTION, Some(YEAR), None);
    open_overview(&mut app);
    edit(&mut app, FieldEdit::MessageRetention(Some(0)));
    let bodies = guild_bodies(&save(&mut app));
    assert_eq!(bodies, [json!({"message_retention_seconds": null})]);
}

#[test]
fn the_community_form_refuses_other_values_and_resets() {
    let mut app = live(RETENTION, Some(WEEK), None);
    open_overview(&mut app);
    for odd in [1, 3_600, 172_800, u32::MAX] {
        edit(&mut app, FieldEdit::MessageRetention(Some(odd)));
        assert!(!guild_dirty(&app), "{odd} is not offered");
    }
    // Picking what the server holds is not a change.
    edit(&mut app, FieldEdit::MessageRetention(Some(WEEK)));
    assert!(!guild_dirty(&app));
    edit(&mut app, FieldEdit::MessageRetention(Some(YEAR)));
    assert!(guild_dirty(&app));
    admin(&mut app, AdminAction::Form(FormAction::Reset));
    assert!(!guild_dirty(&app));
    assert_eq!(guild_retention(&app).expect("shown").value, Some(WEEK));
}

#[test]
fn the_community_form_follows_a_guild_update() {
    let mut app = live(RETENTION, None, None);
    open_overview(&mut app);
    edit(&mut app, FieldEdit::MessageRetention(Some(MONTH)));
    let bodies = guild_bodies(&save_confirming(&mut app));
    assert_eq!(bodies.len(), 1);
    // The server's GUILD_UPDATE carries the saved value: the form is clean on it.
    let mut d = ready_payload("s1", Some(MONTH), None)["guilds"][0]["properties"].clone();
    d["id"] = json!(GUILD.to_string());
    app.apply(dispatch("GUILD_UPDATE", d));
    assert_eq!(
        app.guilds.by_id[&GUILD].guild.message_retention_seconds,
        Some(MONTH)
    );
    assert_eq!(guild_retention(&app).expect("shown").value, Some(MONTH));
}

// ---------------------------------------------------------------------------------------
// Channel settings → Overview

#[test]
fn every_channel_with_messages_has_the_dropdown() {
    let mut app = live(RETENTION, Some(MONTH), None);
    for channel in [GENERAL, NEWS, HANGOUT, FORUM] {
        open_channel(&mut app, channel);
        let model = channel_retention(&app).unwrap_or_else(|| panic!("{channel:?} has it"));
        assert_eq!(model.value, None, "the community's");
        assert_eq!(model.choices[0].label, "Use community setting (1 month)");
        assert_eq!(model.choices[0].value, None);
        assert_eq!(model.choices[1].label, "Off");
        assert_eq!(model.choices[1].value, Some(0));
        assert_eq!(model.choices.len(), 8);
    }
    // A category has no messages.
    open_channel(&mut app, LOBBY);
    assert_eq!(channel_retention(&app), None);
}

#[test]
fn the_channel_shows_its_own_value() {
    let mut app = live(RETENTION, None, Some(0));
    open_channel(&mut app, GENERAL);
    let model = channel_retention(&app).expect("shown");
    assert_eq!(model.value, Some(0), "off, not the community's");
    assert_eq!(model.choices[0].label, "Use community setting (Off)");

    let mut app = live(RETENTION, Some(WEEK), Some(YEAR));
    open_channel(&mut app, GENERAL);
    assert_eq!(channel_retention(&app).expect("shown").value, Some(YEAR));
}

#[test]
fn the_channel_patch_carries_null_zero_or_a_value() {
    // A value.
    let mut app = live(RETENTION, Some(MONTH), None);
    open_channel(&mut app, GENERAL);
    edit(&mut app, FieldEdit::MessageRetention(Some(WEEK)));
    assert!(channel_dirty(&app));
    assert_eq!(
        channel_bodies(&save_confirming(&mut app)),
        [json!({"message_retention_seconds": WEEK})]
    );

    // "Off" is 0: it overrides the community.
    let mut app = live(RETENTION, Some(MONTH), None);
    open_channel(&mut app, HANGOUT);
    edit(&mut app, FieldEdit::MessageRetention(Some(0)));
    assert_eq!(
        channel_bodies(&save(&mut app)),
        [json!({"message_retention_seconds": 0})]
    );

    // "Use community setting" is null.
    let mut app = live(RETENTION, Some(MONTH), Some(YEAR));
    open_channel(&mut app, GENERAL);
    edit(&mut app, FieldEdit::MessageRetention(None));
    assert_eq!(
        channel_bodies(&save_confirming(&mut app)),
        [json!({"message_retention_seconds": null})]
    );

    // A forum's too.
    let mut app = live(RETENTION, None, None);
    open_channel(&mut app, FORUM);
    edit(&mut app, FieldEdit::MessageRetention(Some(YEAR)));
    assert_eq!(
        channel_bodies(&save_confirming(&mut app)),
        [json!({"message_retention_seconds": YEAR})]
    );
}

#[test]
fn the_channel_form_refuses_other_values() {
    let mut app = live(RETENTION, None, None);
    open_channel(&mut app, GENERAL);
    for odd in [1, 3_600, 172_800] {
        edit(&mut app, FieldEdit::MessageRetention(Some(odd)));
        assert!(!channel_dirty(&app), "{odd} is not offered");
    }
    // The community's is what it has: no change.
    edit(&mut app, FieldEdit::MessageRetention(None));
    assert!(!channel_dirty(&app));
    // A category takes nothing.
    open_channel(&mut app, LOBBY);
    edit(&mut app, FieldEdit::MessageRetention(Some(WEEK)));
    assert!(!channel_dirty(&app));
}

#[test]
fn the_channel_retention_saves_with_other_fields() {
    let mut app = live(RETENTION, None, None);
    open_channel(&mut app, GENERAL);
    edit(
        &mut app,
        FieldEdit::Topic("Old messages go after a month".to_owned()),
    );
    edit(&mut app, FieldEdit::MessageRetention(Some(MONTH)));
    assert_eq!(
        channel_bodies(&save_confirming(&mut app)),
        [json!({"topic": "Old messages go after a month", "message_retention_seconds": MONTH})]
    );
}

// ---------------------------------------------------------------------------------------
// "Delete old messages?" before a save that deletes more

#[test]
fn the_community_asks_when_it_turns_on_or_shortens() {
    // On: asks with the new duration; "Cancel" sends nothing and keeps the edit.
    let mut app = live(RETENTION, None, None);
    open_overview(&mut app);
    edit(&mut app, FieldEdit::Name("Forked HQ".to_owned()));
    edit(&mut app, FieldEdit::MessageRetention(Some(WEEK)));
    assert!(guild_bodies(&save(&mut app)).is_empty());
    assert_eq!(asked(&app), Some(WEEK));
    app.apply(CoreEvent::User(UserAction::CloseConfirm));
    assert_eq!(asked(&app), None);
    assert!(guild_dirty(&app), "the edits stay");
    let settings = app.admin.guild_settings.as_ref().expect("open");
    assert!(!settings.overview.saving);
    // "Delete old messages" sends the whole save, the other field with it.
    assert_eq!(
        guild_bodies(&save_confirming(&mut app)),
        [json!({"name": "Forked HQ", "message_retention_seconds": WEEK})]
    );

    // Shorter: asks.
    let mut app = live(RETENTION, Some(MONTH), None);
    open_overview(&mut app);
    edit(&mut app, FieldEdit::MessageRetention(Some(WEEK)));
    save(&mut app);
    assert_eq!(asked(&app), Some(WEEK));

    // Longer or off: no question.
    for pick in [Some(YEAR), None] {
        let mut app = live(RETENTION, Some(MONTH), None);
        open_overview(&mut app);
        edit(&mut app, FieldEdit::MessageRetention(pick));
        let bodies = guild_bodies(&save(&mut app));
        assert_eq!(asked(&app), None, "{pick:?}");
        assert_eq!(bodies, [json!({"message_retention_seconds": pick})]);
    }

    // Another field alone: no question.
    let mut app = live(RETENTION, Some(MONTH), None);
    open_overview(&mut app);
    edit(&mut app, FieldEdit::Name("Forked HQ".to_owned()));
    assert_eq!(
        guild_bodies(&save(&mut app)),
        [json!({"name": "Forked HQ"})]
    );
    assert_eq!(asked(&app), None);
}

#[test]
fn the_channel_asks_on_its_effective_retention() {
    // The community's 1 month; the channel's own 1 week is shorter: asks.
    let mut app = live(RETENTION, Some(MONTH), None);
    open_channel(&mut app, GENERAL);
    edit(&mut app, FieldEdit::MessageRetention(Some(WEEK)));
    save(&mut app);
    assert_eq!(asked(&app), Some(WEEK));

    // 1 year is longer than the community's month: no question.
    let mut app = live(RETENTION, Some(MONTH), None);
    open_channel(&mut app, GENERAL);
    edit(&mut app, FieldEdit::MessageRetention(Some(YEAR)));
    assert_eq!(
        channel_bodies(&save(&mut app)),
        [json!({"message_retention_seconds": YEAR})]
    );
    assert_eq!(asked(&app), None);

    // Off overrides the community: no question.
    let mut app = live(RETENTION, Some(MONTH), None);
    open_channel(&mut app, GENERAL);
    edit(&mut app, FieldEdit::MessageRetention(Some(0)));
    save(&mut app);
    assert_eq!(asked(&app), None);

    // From off back to the community's month: retention turns on, asks with the month.
    let mut app = live(RETENTION, Some(MONTH), Some(0));
    open_channel(&mut app, GENERAL);
    edit(&mut app, FieldEdit::MessageRetention(None));
    save(&mut app);
    assert_eq!(asked(&app), Some(MONTH));

    // From its own year back to a community that has none: off, no question.
    let mut app = live(RETENTION, None, Some(YEAR));
    open_channel(&mut app, GENERAL);
    edit(&mut app, FieldEdit::MessageRetention(None));
    assert_eq!(
        channel_bodies(&save(&mut app)),
        [json!({"message_retention_seconds": null})]
    );
    assert_eq!(asked(&app), None);

    // The community's month to the same month set on the channel: no change in effect.
    let mut app = live(RETENTION, Some(MONTH), None);
    open_channel(&mut app, GENERAL);
    edit(&mut app, FieldEdit::MessageRetention(Some(MONTH)));
    save(&mut app);
    assert_eq!(asked(&app), None);
}

#[test]
fn cancel_cancels_the_whole_channel_save() {
    let mut app = live(RETENTION, None, None);
    open_channel(&mut app, GENERAL);
    edit(
        &mut app,
        FieldEdit::Topic("Old messages go after a week".to_owned()),
    );
    edit(&mut app, FieldEdit::MessageRetention(Some(WEEK)));
    assert!(channel_bodies(&save(&mut app)).is_empty());
    assert_eq!(asked(&app), Some(WEEK));
    app.apply(CoreEvent::User(UserAction::CloseConfirm));
    assert!(channel_dirty(&app));
    // A stray answer after "Cancel" sends nothing.
    assert!(channel_bodies(&admin(&mut app, AdminAction::ConfirmRetention)).is_empty());
    assert!(channel_dirty(&app));
}

// ---------------------------------------------------------------------------------------
// The gate

#[test]
fn the_gate_strips_the_field_without_the_capability() {
    let mut guild = ApiRequest::UpdateGuild {
        guild_id: GUILD,
        request: Box::new(GuildUpdateRequest {
            name: Some("Forked".to_owned()),
            message_retention_seconds: Some(Some(WEEK)),
            ..GuildUpdateRequest::default()
        }),
        icon: None,
        banner: None,
        sudo: None,
    };
    assert!(strip_retention_fields(&mut guild, true));
    assert!(
        strip_retention_fields(&mut guild, false),
        "the name is left"
    );
    let ApiRequest::UpdateGuild { request, .. } = &guild else {
        unreachable!()
    };
    assert_eq!(request.message_retention_seconds, None);
    assert_eq!(request.name.as_deref(), Some("Forked"));

    let mut alone = ApiRequest::UpdateChannel {
        channel_id: GENERAL,
        request: Box::new(ChannelUpdateRequest {
            message_retention_seconds: Some(Some(0)),
            ..ChannelUpdateRequest::default()
        }),
    };
    assert!(!strip_retention_fields(&mut alone, false), "nothing left");

    // A request that never carried it is untouched.
    let mut other = ApiRequest::UpdateChannel {
        channel_id: GENERAL,
        request: Box::new(ChannelUpdateRequest {
            topic: Some(None),
            ..ChannelUpdateRequest::default()
        }),
    };
    assert!(strip_retention_fields(&mut other, false));
    let ApiRequest::UpdateChannel { request, .. } = &other else {
        unreachable!()
    };
    assert_eq!(request.topic, Some(None));
}

#[test]
fn a_save_to_an_instance_without_it_is_held_back() {
    // The gateway is not needed: a save while it reconnects is sent.
    let mut app = live(RETENTION, None, None);
    open_channel(&mut app, GENERAL);
    edit(&mut app, FieldEdit::MessageRetention(Some(WEEK)));
    app.apply(CoreEvent::GatewayState(GatewayState::Connecting));
    assert_eq!(
        channel_bodies(&save_confirming(&mut app)),
        [json!({"message_retention_seconds": WEEK})]
    );

    // An edit made, then the capability gone (another discovery answer): held back.
    let mut app = live(RETENTION, None, None);
    open_channel(&mut app, GENERAL);
    edit(&mut app, FieldEdit::MessageRetention(Some(WEEK)));
    app.session.message_retention = false;
    let effects = save(&mut app);
    assert!(channel_bodies(&effects).is_empty(), "nothing sent");
    // The save is answered as failed and the form keeps the edit.
    let settings = app.admin.channel_settings.as_ref().expect("open");
    assert!(!settings.overview.saving);
    assert!(settings.overview.dirty());
    assert!(settings.overview.error.is_some());

    // The community's save too.
    let mut app = live(RETENTION, None, None);
    open_overview(&mut app);
    edit(&mut app, FieldEdit::MessageRetention(Some(WEEK)));
    app.session.message_retention = false;
    let effects = save(&mut app);
    assert!(guild_bodies(&effects).is_empty(), "nothing sent");
    let settings = app.admin.guild_settings.as_ref().expect("open");
    assert!(!settings.overview.saving);
    assert!(settings.overview.dirty());
    assert!(settings.overview.error.is_some());
    assert!(RETENTION_NOT_AVAILABLE.contains("retention"));
}

// ---------------------------------------------------------------------------------------
// The server's deletes

#[test]
fn the_deletes_arrive_as_ordinary_events() {
    let mut app = live(RETENTION, Some(WEEK), None);
    let base = 1_554_260_000_000_000_000_u64;
    // #general open with three old messages loaded.
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    let items: Vec<fluxer_proto::Message> = (0..3)
        .rev()
        .map(|offset| {
            serde_json::from_value(json!({
                "id": (base + offset).to_string(),
                "channel_id": GENERAL.to_string(),
                "author": {"id": "1554240000000000002", "username": "ada", "discriminator": "0000"},
                "content": format!("old {offset}"),
                "timestamp": "2026-12-01T00:00:00.000Z",
                "type": 0,
            }))
            .expect("message")
        })
        .collect();
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items,
    }));
    let loaded = |app: &App| {
        app.messages
            .by_channel
            .get(&GENERAL)
            .map_or(0, |channel| channel.items.len())
    };
    let before = loaded(&app);
    assert_eq!(before, 3);
    app.apply(dispatch(
        "MESSAGE_DELETE_BULK",
        json!({
            "ids": [base.to_string(), (base + 1).to_string()],
            "channel_id": GENERAL.to_string(),
            "guild_id": GUILD.to_string(),
        }),
    ));
    assert_eq!(loaded(&app), before - 2);
    app.apply(dispatch(
        "MESSAGE_DELETE",
        json!({
            "id": (base + 2).to_string(),
            "channel_id": GENERAL.to_string(),
            "guild_id": GUILD.to_string(),
        }),
    ));
    assert_eq!(loaded(&app), before - 3);
}
