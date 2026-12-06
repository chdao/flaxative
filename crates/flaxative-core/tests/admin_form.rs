//! The unsaved-changes forms (Server administration plan, Task 11; spec §3.2, §6.2
//! "Forms"; `UnsavedChanges.ts`, `lib/forms/RemoteFormReset.ts`): an edit changes the draft
//! only, "Reset" restores, a save failure keeps the draft, a gateway update re-syncs a clean
//! form and never overwrites what the user changed, and leaving while dirty flashes the bar.

use std::collections::VecDeque;

use flaxative_core::admin::guild::{self, GuildPage, GuildSettingsModel, OverviewModel};
use flaxative_core::admin::{
    AdminAction, FieldEdit, FormAction, GuildSettings, GuildTab, OverviewDraft, SettingsTabRef,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    UserAction,
};
use fluxer_proto::models::GuildUpdateRequest;
use fluxer_proto::{
    GatewayEvent, Guild, GuildReadyData, LoginResponse, Permissions, ReadyPayload, Snowflake,
    WellKnown,
};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The logged-in user (`ready.json`).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// The test community (the guild of `guild_update_admin.json`).
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
/// Its owner when the user is not.
const OWNER: Snowflake = Snowflake(1_533_492_756_723_935_786);
/// The user's role; it holds what each test gives it.
const MY_ROLE: Snowflake = Snowflake(1_533_504_967_690_694_662);
/// Channels of the test community.
const C_TEXT: Snowflake = Snowflake(1_533_494_601_355_112_451);
const C_NEWS: Snowflake = Snowflake(1_533_494_601_355_112_452);
const C_VOICE: Snowflake = Snowflake(1_533_494_601_422_221_316);
const C_VOICE_2: Snowflake = Snowflake(1_533_494_601_422_221_317);
const C_CATEGORY: Snowflake = Snowflake(1_533_494_601_422_221_318);

const NOW: &str = "2026-11-15T12:00:00.000Z";

fn frame(text: &str) -> Value {
    serde_json::from_str::<Value>(text).expect("fixture")["d"].clone()
}

/// A store that is logged in and has received `READY`; `mfa` is whether the account has
/// two-factor authentication.
fn ready_app(mfa: bool) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.notif_settings
        .set_clock(Clock::Fixed(NOW.parse().expect("timestamp")));
    let mut ready = frame(READY);
    ready["user"]["mfa_enabled"] = json!(mfa);
    let ready: ReadyPayload = serde_json::from_value(ready).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

/// How the test community looks.
#[derive(Clone, Debug)]
struct Setup {
    /// The user owns it (and holds no role).
    owner: bool,
    /// What the user's role grants when they are not the owner.
    permissions: Permissions,
    /// The account has two-factor authentication.
    mfa: bool,
    features: Vec<&'static str>,
    member_count: u64,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            owner: true,
            permissions: Permissions::empty(),
            mfa: false,
            features: vec!["SOME_FUTURE_FEATURE", "INVITES_DISABLED"],
            member_count: 12,
        }
    }
}

fn channel(id: Snowflake, kind: u16, name: &str, position: i32) -> Value {
    json!({
        "id": id.0.to_string(),
        "guild_id": GUILD.0.to_string(),
        "name": name,
        "topic": null,
        "type": kind,
        "position": position,
        "parent_id": null,
        "last_message_id": null,
        "permission_overwrites": [],
        "nsfw": false,
        "rate_limit_per_user": 0
    })
}

/// The guild object of the test community, as `GUILD_UPDATE` carries it
/// (`guild_update_admin.json`, with the setup's owner and features).
fn guild_json(setup: &Setup) -> Value {
    let mut guild = frame(include_str!(
        "../../../fixtures/gateway/guild_update_admin.json"
    ));
    guild["owner_id"] = json!(if setup.owner { ME } else { OWNER }.0.to_string());
    guild["features"] = json!(setup.features);
    guild["member_count"] = json!(setup.member_count);
    guild
}

fn guild_of(value: Value) -> Guild {
    serde_json::from_value(value).expect("guild")
}

fn snapshot(setup: &Setup) -> GuildReadyData {
    let my_roles: Vec<String> = if setup.owner {
        Vec::new()
    } else {
        vec![MY_ROLE.0.to_string()]
    };
    let member = |id: Snowflake, roles: Vec<String>| {
        json!({
            "user": {
                "id": id.0.to_string(),
                "username": format!("user{}", id.0 % 1000),
                "discriminator": "0000",
                "global_name": null,
                "avatar": null,
                "avatar_color": null,
                "bot": false,
                "system": false,
                "flags": 0
            },
            "nick": null,
            "avatar": null,
            "roles": roles,
            "joined_at": "2026-10-02T18:04:11.000Z",
            "mute": false,
            "deaf": false,
            "communication_disabled_until": null
        })
    };
    let role = |id: Snowflake, position: i32, permissions: Permissions| {
        json!({
            "id": id.0.to_string(),
            "name": format!("role-{}", id.0 % 1000),
            "color": 0,
            "position": position,
            "hoist_position": null,
            "permissions": permissions.bits().to_string(),
            "hoist": false,
            "mentionable": false,
            "icon": null,
            "unicode_emoji": null
        })
    };
    serde_json::from_value(json!({
        "id": GUILD.0.to_string(),
        "properties": guild_json(setup),
        "roles": [
            role(GUILD, 0, Permissions::empty()),
            role(MY_ROLE, 1, setup.permissions),
        ],
        "members": [member(ME, my_roles), member(OWNER, Vec::new())],
        "channels": [
            channel(C_TEXT, 0, "general", 0),
            channel(C_NEWS, 5, "news", 1),
            channel(C_VOICE_2, 2, "", 3),
            channel(C_VOICE, 2, "AFK", 2),
            channel(C_CATEGORY, 4, "Text", 4),
        ],
        "member_count": setup.member_count
    }))
    .expect("guild snapshot")
}

fn app_with(setup: &Setup) -> App {
    let mut app = ready_app(setup.mfa);
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        snapshot(setup),
    ))));
    app
}

fn admin(app: &mut App, action: AdminAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Admin(action)))
}

fn open(app: &mut App, tab: GuildTab) -> Vec<Effect> {
    admin(
        app,
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(tab),
        },
    )
}

fn edit(app: &mut App, field: FieldEdit) -> Vec<Effect> {
    admin(app, AdminAction::Form(FormAction::Edit(field)))
}

fn save(app: &mut App) -> Vec<Effect> {
    admin(app, AdminAction::Form(FormAction::Save))
}

/// The guild PATCHes among `effects`.
#[derive(Debug)]
struct Patch {
    id: EffectId,
    request: GuildUpdateRequest,
}

fn patches(effects: &[Effect]) -> Vec<Patch> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::UpdateGuild { request, .. },
            } => Some(Patch {
                id: *id,
                request: (**request).clone(),
            }),
            _ => None,
        })
        .collect()
}

fn one_patch(effects: &[Effect]) -> Patch {
    let mut all = patches(effects);
    assert_eq!(all.len(), 1, "one guild PATCH in {effects:?}");
    all.remove(0)
}

fn settings(app: &App) -> &GuildSettings {
    app.admin.guild_settings.as_ref().expect("settings open")
}

fn model(app: &App) -> GuildSettingsModel {
    guild::settings_model(app).expect("settings model")
}

fn overview(app: &App) -> OverviewModel {
    match model(app).page {
        GuildPage::Overview(page) => *page,
        other => panic!("not the Overview: {other:?}"),
    }
}

/// The server's answer to a PATCH and the `GUILD_UPDATE` that follows it.
fn answer(app: &mut App, guild: &Value) {
    app.apply(CoreEvent::Api(ApiResult::GuildUpdated(Box::new(guild_of(
        guild.clone(),
    )))));
    gateway_update(app, guild);
}

fn gateway_update(app: &mut App, guild: &Value) {
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildUpdate(Box::new(
        guild_of(guild.clone()),
    ))));
}

fn refuse(app: &mut App, id: EffectId, code: &str, message: &str) {
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some(code.to_owned()),
            message: message.to_owned(),
        },
    });
}

fn store_draft(app: &App) -> OverviewDraft {
    OverviewDraft::from_guild(&app.guilds.by_id[&GUILD].guild)
}

#[test]
fn edit_changes_draft_only() {
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    assert_eq!(model(&app).bar, None);
    let effects = edit(&mut app, FieldEdit::Name("Forked HQ".to_owned()));
    assert!(
        effects.is_empty(),
        "nothing is sent before Save: {effects:?}"
    );
    let form = &settings(&app).overview;
    assert_eq!(form.draft.name, "Forked HQ");
    assert_eq!(form.server.name, "Forked");
    assert_eq!(app.guilds.by_id[&GUILD].guild.name, "Forked");
    assert_eq!(overview(&app).name, "Forked HQ");
    let bar = model(&app).bar.expect("the bar shows");
    assert!(!bar.saving);
    assert_eq!(bar.error, None);
    // The name is cut at the field's 100 characters.
    edit(&mut app, FieldEdit::Name("x".repeat(150)));
    assert_eq!(settings(&app).overview.draft.name.chars().count(), 100);
    // A field of another tab does nothing here.
    edit(
        &mut app,
        FieldEdit::VerificationLevel(fluxer_proto::VerificationLevel::High),
    );
    assert!(!settings(&app).moderation.dirty());
}

#[test]
fn reset_restores() {
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    edit(&mut app, FieldEdit::Name("Forked HQ".to_owned()));
    edit(&mut app, FieldEdit::AfkTimeout(60));
    assert!(admin(&mut app, AdminAction::Form(FormAction::Reset)).is_empty());
    assert_eq!(settings(&app).overview.draft, store_draft(&app));
    assert_eq!(model(&app).bar, None);

    open(&mut app, GuildTab::Moderation);
    edit(
        &mut app,
        FieldEdit::VerificationLevel(fluxer_proto::VerificationLevel::High),
    );
    admin(&mut app, AdminAction::Form(FormAction::Reset));
    assert!(!settings(&app).moderation.dirty());
}

#[test]
fn gateway_update_resyncs_clean_form() {
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    let mut guild = guild_json(&Setup::default());
    guild["name"] = json!("Renamed elsewhere");
    guild["afk_timeout"] = json!(60);
    gateway_update(&mut app, &guild);
    let form = &settings(&app).overview;
    assert_eq!(form.draft.name, "Renamed elsewhere");
    assert_eq!(form.server.name, "Renamed elsewhere");
    assert_eq!(form.draft.afk_timeout, 60);
    assert!(!form.dirty());
    assert_eq!(model(&app).bar, None);
}

#[test]
fn gateway_update_keeps_dirty_draft() {
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    edit(&mut app, FieldEdit::Name("Mine".to_owned()));
    let mut guild = guild_json(&Setup::default());
    guild["name"] = json!("Theirs");
    guild["afk_timeout"] = json!(60);
    gateway_update(&mut app, &guild);
    let form = &settings(&app).overview;
    assert_eq!(form.draft.name, "Mine", "the user's edit stays");
    assert_eq!(form.server.name, "Theirs");
    assert!(form.dirty());
    // A field the user did not touch follows the server, so the save does not send an old
    // value of it.
    assert_eq!(form.draft.afk_timeout, 60);
    let patch = one_patch(&save(&mut app));
    assert_eq!(
        patch.request,
        GuildUpdateRequest {
            name: Some("Mine".to_owned()),
            ..GuildUpdateRequest::default()
        }
    );
}

#[test]
fn close_tab_switch_and_danger_flash_while_dirty() {
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    edit(&mut app, FieldEdit::Name("Forked HQ".to_owned()));

    admin(&mut app, AdminAction::CloseSettings);
    assert!(app.admin.guild_settings.is_some(), "closing is refused");
    assert_eq!(settings(&app).flash, 1);

    admin(
        &mut app,
        AdminAction::SelectTab(SettingsTabRef::Guild(GuildTab::Moderation)),
    );
    assert_eq!(
        settings(&app).tab,
        GuildTab::Overview,
        "switching is refused"
    );
    assert_eq!(settings(&app).flash, 2);

    admin(
        &mut app,
        AdminAction::DeleteGuild {
            guild_id: GUILD,
            confirmed: false,
        },
    );
    assert_eq!(settings(&app).flash, 3);
    assert_eq!(app.chat.confirm, None, "the danger row asks nothing");
    assert_eq!(model(&app).bar.expect("bar").flash, 3);
    assert_eq!(settings(&app).overview.draft.name, "Forked HQ");

    // Once clean, the same actions go through.
    admin(&mut app, AdminAction::Form(FormAction::Reset));
    admin(
        &mut app,
        AdminAction::SelectTab(SettingsTabRef::Guild(GuildTab::Moderation)),
    );
    assert_eq!(settings(&app).tab, GuildTab::Moderation);
    assert_eq!(settings(&app).flash, 3);
    admin(&mut app, AdminAction::CloseSettings);
    assert!(app.admin.guild_settings.is_none());
}

#[test]
fn failure_keeps_draft_and_shows_message() {
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    edit(&mut app, FieldEdit::Name(String::new()));
    let patch = one_patch(&save(&mut app));
    refuse(
        &mut app,
        patch.id,
        "INVALID_FORM_BODY",
        "name: Must be between 1 and 100 characters",
    );
    let form = &settings(&app).overview;
    assert_eq!(form.draft.name, "");
    assert!(!form.saving);
    let bar = model(&app).bar.expect("bar");
    assert_eq!(
        bar.error.as_deref(),
        Some("name: Must be between 1 and 100 characters")
    );
    assert_eq!(app.admin.toast, None);

    // A refusal without a message shows the original's text for its code, else the
    // generic one.
    let patch = one_patch(&save(&mut app));
    assert!(
        model(&app).bar.expect("bar").error.is_none(),
        "a new save clears it"
    );
    refuse(&mut app, patch.id, "GUILD_FEATURE_NOT_TOGGLEABLE", "");
    assert_eq!(
        settings(&app).overview.error.as_deref(),
        Some("This feature cannot be toggled.")
    );
    let patch = one_patch(&save(&mut app));
    app.apply(CoreEvent::EffectFailed {
        id: patch.id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert_eq!(
        settings(&app).overview.error.as_deref(),
        Some("An unexpected error occurred. Try again.")
    );
}

#[test]
fn edit_during_save_survives_the_answer() {
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    edit(&mut app, FieldEdit::Name("Sent".to_owned()));
    one_patch(&save(&mut app));
    edit(&mut app, FieldEdit::AfkTimeout(60));
    let mut guild = guild_json(&Setup::default());
    guild["name"] = json!("Sent");
    answer(&mut app, &guild);
    let form = &settings(&app).overview;
    assert_eq!(form.server.name, "Sent");
    assert_eq!(form.draft.name, "Sent");
    assert_eq!(form.draft.afk_timeout, 60, "the later edit stays");
    assert!(form.dirty());
}

/// One step of the property test.
#[derive(Clone, Debug)]
enum Step {
    EditName(usize),
    EditAfk(usize),
    Reset,
    Save,
    AnswerOk,
    AnswerFail,
    /// Someone else changes the idle timeout.
    RemoteAfk(usize),
    /// Someone else renames the community.
    RemoteName(usize),
}

const NAMES: [&str; 3] = ["Forked", "Forked HQ", "Lounge"];

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        (0..NAMES.len()).prop_map(Step::EditName),
        (0..guild::AFK_TIMEOUTS.len()).prop_map(Step::EditAfk),
        Just(Step::Reset),
        Just(Step::Save),
        Just(Step::AnswerOk),
        Just(Step::AnswerFail),
        (0..guild::AFK_TIMEOUTS.len()).prop_map(Step::RemoteAfk),
        (0..NAMES.len()).prop_map(Step::RemoteName),
    ]
}

/// Applies an accepted PATCH to the simulated server's guild.
fn apply_request(guild: &mut Value, request: &GuildUpdateRequest) {
    if let Some(name) = &request.name {
        guild["name"] = json!(name);
    }
    if let Some(timeout) = request.afk_timeout {
        guild["afk_timeout"] = json!(timeout);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn edits_saves_failures_and_events_converge_when_clean(
        steps in proptest::collection::vec(step(), 1..24)
    ) {
        let mut app = app_with(&Setup::default());
        open(&mut app, GuildTab::Overview);
        let mut server = guild_json(&Setup::default());
        let mut pending: VecDeque<Patch> = VecDeque::new();
        for step in steps {
            match step {
                Step::EditName(index) => {
                    prop_assert!(edit(&mut app, FieldEdit::Name(NAMES[index].to_owned())).is_empty());
                }
                Step::EditAfk(index) => {
                    prop_assert!(edit(&mut app, FieldEdit::AfkTimeout(guild::AFK_TIMEOUTS[index].0)).is_empty());
                }
                Step::Reset => {
                    admin(&mut app, AdminAction::Form(FormAction::Reset));
                }
                Step::Save => {
                    let before = settings(&app).overview.clone();
                    let sent = patches(&save(&mut app));
                    if before.saving || !before.dirty() {
                        prop_assert!(sent.is_empty());
                    } else {
                        prop_assert_eq!(sent.len(), 1);
                        let patch = &sent[0];
                        // Only what differs from the server, with the draft's value.
                        prop_assert_eq!(
                            patch.request.name.clone(),
                            (before.draft.name != before.server.name).then(|| before.draft.name.clone())
                        );
                        prop_assert_eq!(
                            patch.request.afk_timeout,
                            (before.draft.afk_timeout != before.server.afk_timeout).then_some(before.draft.afk_timeout)
                        );
                        let mut rest = patch.request.clone();
                        rest.name = None;
                        rest.afk_timeout = None;
                        prop_assert_eq!(rest, GuildUpdateRequest::default());
                    }
                    pending.extend(sent);
                }
                Step::AnswerOk => {
                    if let Some(patch) = pending.pop_front() {
                        apply_request(&mut server, &patch.request);
                        answer(&mut app, &server);
                    }
                }
                Step::AnswerFail => {
                    if let Some(patch) = pending.pop_front() {
                        refuse(&mut app, patch.id, "INVALID_FORM_BODY", "refused");
                    }
                }
                Step::RemoteAfk(index) => {
                    server["afk_timeout"] = json!(guild::AFK_TIMEOUTS[index].0);
                    gateway_update(&mut app, &server);
                }
                Step::RemoteName(index) => {
                    server["name"] = json!(NAMES[index]);
                    gateway_update(&mut app, &server);
                }
            }
            let form = &settings(&app).overview;
            prop_assert_eq!(&form.server, &store_draft(&app), "the form's server is the store's guild");
            if !form.dirty() {
                prop_assert_eq!(&form.draft, &form.server);
            }
            prop_assert_eq!(form.saving, !pending.is_empty());
            prop_assert_eq!(model(&app).bar.is_some(), form.dirty());
        }
        while let Some(patch) = pending.pop_front() {
            apply_request(&mut server, &patch.request);
            answer(&mut app, &server);
        }
        prop_assert!(!settings(&app).overview.saving);
        admin(&mut app, AdminAction::Form(FormAction::Reset));
        let form = &settings(&app).overview;
        prop_assert_eq!(&form.draft, &store_draft(&app));
        prop_assert_eq!(&form.server, &store_draft(&app));
        prop_assert!(model(&app).bar.is_none());
    }
}
