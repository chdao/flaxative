//! Community settings, Overview, Moderation and pause invites (Server administration plan,
//! Task 11; spec §3.2, §3.3, §6.2 "Features"): the guild PATCH carries only the changed
//! fields, a feature switch sends the guild's whole `features` with one name added or
//! removed, and the Overview and Moderation fields follow the original's rules.
//!
//! The original: `feat/guild/utils/guild_tabs/GuildOverviewTabUtils.tsx` (`onSubmit`),
//! `GT/guild_overview_tab/*`, `GT/GuildModerationTab.tsx`,
//! `feat/guild/commands/GuildCommands.ts` (`toggleFeature`),
//! `feat/invite/components/DisableInvitesButton.tsx`.

use flaxative_core::admin::guild::{
    self, ENABLE_2FA_TO_CHANGE, GuildPage, GuildSettingsModel, ModerationModel, NavGroup,
    OverviewErrors, OverviewModel, TwoFactorSwitch,
};
use flaxative_core::admin::{
    AdminAction, FieldEdit, FormAction, GuildSettings, GuildTab, ImageValue, InviteListAction,
    SettingsTabRef,
};
use flaxative_core::chat::Confirm;
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    UserAction,
};
use fluxer_proto::models::{GuildUpdateRequest, MessageNotifications, SystemChannelFlags};
use fluxer_proto::{
    ExplicitContentFilter, GatewayEvent, Guild, GuildReadyData, LoginResponse, MfaLevel,
    Permissions, ReadyPayload, Snowflake, VerificationLevel, WellKnown,
};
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
    guild_id: Snowflake,
    request: GuildUpdateRequest,
    icon: Option<FileRef>,
    banner: Option<FileRef>,
    sudo: bool,
}

fn patches(effects: &[Effect]) -> Vec<Patch> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req:
                    ApiRequest::UpdateGuild {
                        guild_id,
                        request,
                        icon,
                        banner,
                        sudo,
                    },
            } => Some(Patch {
                id: *id,
                guild_id: *guild_id,
                request: (**request).clone(),
                icon: icon.clone(),
                banner: banner.clone(),
                sudo: sudo.is_some(),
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

fn moderation(app: &App) -> ModerationModel {
    match model(app).page {
        GuildPage::Moderation(page) => page,
        other => panic!("not Moderation: {other:?}"),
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

fn file(name: &str, content_type: &str, size: u64) -> FileRef {
    FileRef {
        id: 7,
        source: FileSource::Path(name.into()),
        name: name.to_owned(),
        size,
        content_type: content_type.to_owned(),
    }
}

#[test]
fn save_sends_only_changed_fields() {
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    assert!(edit(&mut app, FieldEdit::Name("Forked HQ".to_owned())).is_empty());
    edit(&mut app, FieldEdit::AfkTimeout(900));
    // `guild_update_admin.json` has `system_channel_flags: 1`.
    edit(&mut app, FieldEdit::HideJoinMessages(false));
    edit(&mut app, FieldEdit::SystemChannel(Some(C_NEWS)));
    let patch = one_patch(&save(&mut app));
    assert_eq!(patch.guild_id, GUILD);
    assert_eq!(
        patch.request,
        GuildUpdateRequest {
            name: Some("Forked HQ".to_owned()),
            afk_timeout: Some(900),
            system_channel_flags: Some(SystemChannelFlags::empty()),
            system_channel_id: Some(Some(C_NEWS)),
            ..GuildUpdateRequest::default()
        }
    );
    assert!(patch.icon.is_none() && patch.banner.is_none() && !patch.sudo);
    let bar = model(&app).bar.expect("bar while saving");
    assert!(bar.saving);
    // A second press while the save is out sends nothing.
    assert!(patches(&save(&mut app)).is_empty());

    let mut guild = guild_json(&Setup::default());
    guild["name"] = json!("Forked HQ");
    guild["afk_timeout"] = json!(900);
    guild["system_channel_flags"] = json!(0);
    guild["system_channel_id"] = json!(C_NEWS.0.to_string());
    answer(&mut app, &guild);
    assert!(!settings(&app).overview.dirty());
    assert!(!settings(&app).overview.saving);
    assert_eq!(model(&app).bar, None);
    assert_eq!(app.admin.toast.as_deref(), Some(guild::COMMUNITY_UPDATED));
}

#[test]
fn moderation_save_sends_only_changed_fields() {
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Moderation);
    edit(
        &mut app,
        FieldEdit::VerificationLevel(VerificationLevel::High),
    );
    let patch = one_patch(&save(&mut app));
    assert_eq!(
        patch.request,
        GuildUpdateRequest {
            verification_level: Some(VerificationLevel::High),
            ..GuildUpdateRequest::default()
        }
    );
}

#[test]
fn feature_switch_sends_whole_list_plus_or_minus_one() {
    let setup = Setup {
        features: vec![
            "SOME_FUTURE_FEATURE",
            "HIDE_OWNER_CROWN",
            "INVITES_DISABLED",
        ],
        ..Setup::default()
    };
    let mut app = app_with(&setup);
    open(&mut app, GuildTab::Overview);
    assert!(overview(&app).hide_owner_crown);
    edit(&mut app, FieldEdit::FlexibleChannelNames(true));
    let patch = one_patch(&save(&mut app));
    assert_eq!(
        patch.request,
        GuildUpdateRequest {
            features: Some(vec![
                "SOME_FUTURE_FEATURE".to_owned(),
                "HIDE_OWNER_CROWN".to_owned(),
                "INVITES_DISABLED".to_owned(),
                "TEXT_CHANNEL_FLEXIBLE_NAMES".to_owned(),
            ]),
            ..GuildUpdateRequest::default()
        }
    );

    let mut app = app_with(&setup);
    open(&mut app, GuildTab::Overview);
    edit(&mut app, FieldEdit::HideOwnerCrown(false));
    assert_eq!(
        one_patch(&save(&mut app)).request.features,
        Some(vec![
            "SOME_FUTURE_FEATURE".to_owned(),
            "INVITES_DISABLED".to_owned(),
        ])
    );
}

#[test]
fn unknown_features_are_preserved() {
    let setup = Setup {
        features: vec!["SOME_FUTURE_FEATURE", "BANNER", "ANOTHER_ONE"],
        ..Setup::default()
    };
    let mut app = app_with(&setup);
    open(&mut app, GuildTab::Overview);
    edit(&mut app, FieldEdit::DetachedBanner(true));
    let features = one_patch(&save(&mut app))
        .request
        .features
        .expect("features");
    assert_eq!(
        features,
        [
            "SOME_FUTURE_FEATURE",
            "BANNER",
            "ANOTHER_ONE",
            "DETACHED_BANNER"
        ]
    );
}

#[test]
fn large_guild_forces_only_mentions() {
    for (setup, forced) in [
        (
            Setup {
                member_count: 251,
                ..Setup::default()
            },
            true,
        ),
        (
            Setup {
                member_count: 250,
                ..Setup::default()
            },
            false,
        ),
        (
            Setup {
                features: vec!["LARGE_GUILD_OVERRIDE"],
                ..Setup::default()
            },
            true,
        ),
        (
            Setup {
                features: vec!["VERY_LARGE_GUILD"],
                ..Setup::default()
            },
            true,
        ),
    ] {
        let mut app = app_with(&setup);
        open(&mut app, GuildTab::Overview);
        let page = overview(&app);
        assert_eq!(page.notifications_forced, forced, "{setup:?}");
        assert_eq!(
            page.default_notifications,
            if forced {
                MessageNotifications::OnlyMentions
            } else {
                MessageNotifications::AllMessages
            }
        );
        edit(
            &mut app,
            FieldEdit::DefaultNotifications(MessageNotifications::OnlyMentions),
        );
        assert_eq!(settings(&app).overview.dirty(), !forced, "{setup:?}");
    }
    // Only the two levels the select offers.
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    edit(
        &mut app,
        FieldEdit::DefaultNotifications(MessageNotifications::NoMessages),
    );
    assert!(!settings(&app).overview.dirty());
}

#[test]
fn discoverable_disables_none_and_filter() {
    let setup = Setup {
        features: vec!["DISCOVERABLE"],
        ..Setup::default()
    };
    let mut app = app_with(&setup);
    open(&mut app, GuildTab::Moderation);
    let page = moderation(&app);
    assert!(page.discoverable);
    assert_eq!(page.verification_level, VerificationLevel::Low);
    assert_eq!(
        page.explicit_content_filter,
        ExplicitContentFilter::AllMembers
    );
    edit(
        &mut app,
        FieldEdit::VerificationLevel(VerificationLevel::None),
    );
    edit(
        &mut app,
        FieldEdit::ContentFilter(ExplicitContentFilter::Disabled),
    );
    assert!(!settings(&app).moderation.dirty());
    edit(
        &mut app,
        FieldEdit::VerificationLevel(VerificationLevel::Medium),
    );
    assert_eq!(
        moderation(&app).verification_level,
        VerificationLevel::Medium
    );

    // A discoverable guild whose stored level is None shows Low.
    let mut guild = guild_json(&setup);
    guild["verification_level"] = json!(0);
    let mut app = app_with(&setup);
    gateway_update(&mut app, &guild);
    open(&mut app, GuildTab::Moderation);
    assert_eq!(moderation(&app).verification_level, VerificationLevel::Low);

    // Without the feature, everything is open.
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Moderation);
    assert!(!moderation(&app).discoverable);
    edit(
        &mut app,
        FieldEdit::VerificationLevel(VerificationLevel::None),
    );
    edit(
        &mut app,
        FieldEdit::ContentFilter(ExplicitContentFilter::Disabled),
    );
    let request = one_patch(&save(&mut app)).request;
    assert_eq!(request.verification_level, Some(VerificationLevel::None));
    assert_eq!(
        request.explicit_content_filter,
        Some(ExplicitContentFilter::Disabled)
    );
}

#[test]
fn mfa_switch_owner_only() {
    // The owner without 2FA: shown, disabled, with the tooltip.
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Moderation);
    assert_eq!(
        moderation(&app).two_factor,
        Some(TwoFactorSwitch {
            on: false,
            disabled: Some(ENABLE_2FA_TO_CHANGE),
        })
    );
    edit(&mut app, FieldEdit::RequireTwoFactor(true));
    assert!(!settings(&app).moderation.dirty());

    // The owner with 2FA: the switch works and its save is the identity check's to finish.
    let mut app = app_with(&Setup {
        mfa: true,
        ..Setup::default()
    });
    open(&mut app, GuildTab::Moderation);
    assert_eq!(
        moderation(&app).two_factor,
        Some(TwoFactorSwitch {
            on: false,
            disabled: None,
        })
    );
    edit(&mut app, FieldEdit::RequireTwoFactor(true));
    assert!(moderation(&app).two_factor.expect("switch").on);
    let patch = one_patch(&save(&mut app));
    assert_eq!(
        patch.request,
        GuildUpdateRequest {
            mfa_level: Some(MfaLevel::Elevated),
            ..GuildUpdateRequest::default()
        }
    );
    // The server asks for the identity check: the save stays out, nothing is shown.
    refuse(
        &mut app,
        patch.id,
        "SUDO_MODE_REQUIRED",
        "Sudo mode required",
    );
    assert!(settings(&app).moderation.saving);
    assert_eq!(settings(&app).moderation.error, None);

    // An administrator who is not the owner: no switch, and the edit does nothing.
    let mut app = app_with(&Setup {
        owner: false,
        mfa: true,
        permissions: Permissions::ADMINISTRATOR,
        ..Setup::default()
    });
    open(&mut app, GuildTab::Moderation);
    assert_eq!(moderation(&app).two_factor, None);
    edit(&mut app, FieldEdit::RequireTwoFactor(true));
    assert!(!settings(&app).moderation.dirty());
}

#[test]
fn icon_too_large_and_animated_without_feature_refused() {
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    assert_eq!(overview(&app).icon.max_size, 10 * 1024 * 1024);
    edit(
        &mut app,
        FieldEdit::Icon(Some(file("big.png", "image/png", 11 * 1024 * 1024))),
    );
    assert_eq!(
        app.admin.error.as_deref(),
        Some("Icon file is too large. Choose a file smaller than 10MB.")
    );
    assert!(!settings(&app).overview.dirty());
    app.admin.error = None;
    edit(
        &mut app,
        FieldEdit::Icon(Some(file("moving.gif", "image/gif", 1024))),
    );
    assert_eq!(
        app.admin.error.as_deref(),
        Some("Animated icons require the ANIMATED_ICON community feature.")
    );
    assert!(!settings(&app).overview.dirty());
    app.admin.error = None;
    edit(
        &mut app,
        FieldEdit::Icon(Some(file("notes.txt", "text/plain", 10))),
    );
    assert_eq!(
        app.admin.error.as_deref(),
        Some("That image is invalid. Try another one.")
    );
    app.admin.error = None;

    // A still image is taken and sent as a file for the runtime.
    let picked = file("logo.png", "image/png", 2048);
    edit(&mut app, FieldEdit::Icon(Some(picked.clone())));
    assert_eq!(app.admin.error, None);
    assert_eq!(
        overview(&app).icon.value,
        ImageValue::Picked(picked.clone())
    );
    let patch = one_patch(&save(&mut app));
    assert_eq!(patch.icon, Some(picked));
    assert_eq!(patch.request, GuildUpdateRequest::default());

    // "Remove" sends `icon: null`.
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    edit(&mut app, FieldEdit::Icon(None));
    let patch = one_patch(&save(&mut app));
    assert_eq!(patch.request.icon, Some(None));
    assert_eq!(patch.icon, None);

    // With the feature, an animated icon is taken.
    let mut app = app_with(&Setup {
        features: vec!["ANIMATED_ICON"],
        ..Setup::default()
    });
    open(&mut app, GuildTab::Overview);
    assert!(overview(&app).icon.animated);
    edit(
        &mut app,
        FieldEdit::Icon(Some(file("moving.gif", "image/gif", 1024))),
    );
    assert_eq!(app.admin.error, None);
    assert!(settings(&app).overview.dirty());

    // No banner without `BANNER`; with it, an animated one needs `ANIMATED_BANNER`.
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    assert_eq!(overview(&app).banner, None);
    assert_eq!(overview(&app).detached_banner, None);
    edit(
        &mut app,
        FieldEdit::Banner(Some(file("wide.png", "image/png", 1024))),
    );
    edit(&mut app, FieldEdit::DetachedBanner(true));
    assert!(!settings(&app).overview.dirty());
    let mut app = app_with(&Setup {
        features: vec!["BANNER"],
        ..Setup::default()
    });
    open(&mut app, GuildTab::Overview);
    edit(
        &mut app,
        FieldEdit::Banner(Some(file("wide.gif", "image/gif", 1024))),
    );
    assert_eq!(
        app.admin.error.as_deref(),
        Some("Animated banners require the ANIMATED_BANNER community feature.")
    );
    let wide = file("wide.png", "image/png", 1024);
    edit(&mut app, FieldEdit::Banner(Some(wide.clone())));
    assert_eq!(one_patch(&save(&mut app)).banner, Some(wide));
}

#[test]
fn channel_lists_and_idle_fields() {
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    let page = overview(&app);
    let names = |list: &[guild::ChannelChoice]| {
        list.iter()
            .map(|choice| (choice.id, choice.name.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(&page.afk_channels),
        [
            (C_VOICE, "AFK".to_owned()),
            (C_VOICE_2, "Unnamed channel".to_owned())
        ]
    );
    assert_eq!(
        names(&page.system_channels),
        [(C_TEXT, "general".to_owned()), (C_NEWS, "news".to_owned())]
    );
    assert_eq!(page.afk_timeout, 1800);
    assert_eq!(page.afk_channel_id, Some(C_VOICE));
    // A text channel is no idle channel, a voice channel no system channel, and only the
    // offered timeouts are taken.
    edit(&mut app, FieldEdit::AfkChannel(Some(C_TEXT)));
    edit(&mut app, FieldEdit::SystemChannel(Some(C_VOICE)));
    edit(&mut app, FieldEdit::AfkTimeout(61));
    assert!(!settings(&app).overview.dirty());
    edit(&mut app, FieldEdit::AfkChannel(None));
    edit(&mut app, FieldEdit::SystemChannel(None));
    let request = one_patch(&save(&mut app)).request;
    assert_eq!(request.afk_channel_id, Some(None));
    assert_eq!(request.system_channel_id, Some(None));
}

#[test]
fn pause_invites_confirms_then_toggles_feature() {
    let setup = Setup {
        features: vec!["SOME_FUTURE_FEATURE"],
        ..Setup::default()
    };
    let mut app = app_with(&setup);
    let pause = |confirmed| {
        AdminAction::Invites(InviteListAction::SetPaused {
            guild_id: GUILD,
            paused: true,
            confirmed,
        })
    };
    assert!(admin(&mut app, pause(false)).is_empty());
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::PauseInvites {
            guild_id: GUILD,
            paused: true,
        })
    );
    let patch = one_patch(&admin(&mut app, pause(true)));
    assert_eq!(app.chat.confirm, None);
    assert_eq!(
        patch.request,
        GuildUpdateRequest {
            features: Some(vec![
                "SOME_FUTURE_FEATURE".to_owned(),
                "INVITES_DISABLED".to_owned()
            ]),
            ..GuildUpdateRequest::default()
        }
    );
    refuse(&mut app, patch.id, "MISSING_PERMISSIONS", "");
    assert_eq!(
        app.admin.error.as_deref(),
        Some("You don't have the permissions required to perform this action.")
    );

    // Already paused: pausing again does nothing; enabling removes the one name.
    let mut app = app_with(&Setup::default());
    assert!(admin(&mut app, pause(true)).is_empty());
    let patch = one_patch(&admin(
        &mut app,
        AdminAction::Invites(InviteListAction::SetPaused {
            guild_id: GUILD,
            paused: false,
            confirmed: true,
        }),
    ));
    assert_eq!(
        patch.request.features,
        Some(vec!["SOME_FUTURE_FEATURE".to_owned()])
    );

    // Not without MANAGE_GUILD.
    let mut app = app_with(&Setup {
        owner: false,
        permissions: Permissions::MANAGE_CHANNELS,
        ..Setup::default()
    });
    assert!(admin(&mut app, pause(false)).is_empty());
    assert_eq!(app.chat.confirm, None);
}

#[test]
fn open_settings_on_an_allowed_tab() {
    // Nothing without a permission that shows them.
    let mut app = app_with(&Setup {
        owner: false,
        permissions: Permissions::SEND_MESSAGES,
        ..Setup::default()
    });
    open(&mut app, GuildTab::Overview);
    assert!(app.admin.guild_settings.is_none());
    assert!(guild::settings_model(&app).is_none());

    // A moderator who may only ban opens on Bans whatever they asked for.
    let mut app = app_with(&Setup {
        owner: false,
        permissions: Permissions::BAN_MEMBERS,
        ..Setup::default()
    });
    open(&mut app, GuildTab::Overview);
    assert_eq!(settings(&app).tab, GuildTab::Bans);
    let model = model(&app);
    assert_eq!(model.title, "Bans");
    assert_eq!(model.sidebar_title, "Forked");
    assert_eq!(
        model.nav,
        [NavGroup {
            label: Some(guild::PEOPLE),
            tabs: vec![GuildTab::Bans]
        }]
    );
    assert_eq!(model.danger, None);
    assert_eq!(model.page, GuildPage::Bans);

    // The owner: every tab, the danger row, the requested tab.
    let mut app = app_with(&Setup::default());
    admin(
        &mut app,
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: None,
        },
    );
    let model = guild::settings_model(&app).expect("model");
    assert_eq!(model.tab, GuildTab::Overview);
    assert_eq!(model.danger, Some(guild::DELETE_COMMUNITY));
    assert_eq!(
        model.nav,
        [
            NavGroup {
                label: None,
                tabs: vec![GuildTab::Overview, GuildTab::Roles, GuildTab::Moderation]
            },
            // The soundboard's tab (#1573): the fixture's instance has the soundboard.
            NavGroup {
                label: Some("Expressions"),
                tabs: vec![GuildTab::Soundboard]
            },
            NavGroup {
                label: Some("People"),
                tabs: vec![GuildTab::Members, GuildTab::Invites, GuildTab::Bans]
            },
        ]
    );
    // Members is a link: it closes the settings and opens the members page.
    admin(
        &mut app,
        AdminAction::SelectTab(SettingsTabRef::Guild(GuildTab::Members)),
    );
    assert!(app.admin.guild_settings.is_none());
    assert_eq!(
        app.admin.members_page.as_ref().map(|page| page.guild_id),
        Some(GUILD)
    );
}

#[test]
fn settings_close_when_permission_lost() {
    let manager = Setup {
        owner: false,
        permissions: Permissions::MANAGE_GUILD | Permissions::BAN_MEMBERS,
        ..Setup::default()
    };
    let mut app = app_with(&manager);
    open(&mut app, GuildTab::Overview);
    assert_eq!(settings(&app).tab, GuildTab::Overview);
    // MANAGE_GUILD goes: the open tab moves to what is left.
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        snapshot(&Setup {
            permissions: Permissions::BAN_MEMBERS,
            ..manager.clone()
        }),
    ))));
    assert_eq!(settings(&app).tab, GuildTab::Bans);
    // The last one goes: the settings close.
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        snapshot(&Setup {
            permissions: Permissions::empty(),
            ..manager.clone()
        }),
    ))));
    assert!(app.admin.guild_settings.is_none());

    // The guild goes away.
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildDelete {
        id: GUILD,
        unavailable: false,
    }));
    assert!(app.admin.guild_settings.is_none());
}

#[test]
fn moderation_failure_shows_the_original_text() {
    let mut app = app_with(&Setup {
        mfa: true,
        ..Setup::default()
    });
    open(&mut app, GuildTab::Moderation);
    edit(&mut app, FieldEdit::RequireTwoFactor(true));
    let patch = one_patch(&save(&mut app));
    refuse(
        &mut app,
        patch.id,
        "INVALID_FORM_BODY",
        "You must enable 2FA on your account before requiring it for moderators.",
    );
    let bar = model(&app).bar.expect("bar");
    assert!(!bar.saving);
    assert_eq!(
        bar.error.as_deref(),
        Some("You must enable 2FA on your account before requiring it for moderators.")
    );
    assert_eq!(
        settings(&app).moderation.draft.mfa_level,
        MfaLevel::Elevated
    );
}

/// A save refused field by field shows each message under its field, the unknown paths under
/// the name, and nothing in the bar (#749); an edit of the field, "Reset" or the next save
/// clears them.
#[test]
fn overview_refusal_shows_under_the_fields() {
    let field = |path: &str, message: &str| fluxer_proto::errors::ApiFieldError {
        path: path.to_owned(),
        code: None,
        message: message.to_owned(),
    };
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    edit(&mut app, FieldEdit::Name("x".to_owned()));
    let patch = one_patch(&save(&mut app));
    app.apply(CoreEvent::EffectFailed {
        id: patch.id,
        error: CoreError::Invalid {
            message: "Too short. Bad image. Odd.".to_owned(),
            fields: vec![
                field("name", "Too short."),
                field("icon", "Bad image."),
                field("afk_timeout", "Odd."),
            ],
        },
    });
    let errors = overview(&app).errors;
    assert_eq!(errors.name.as_deref(), Some("Too short. Odd."));
    assert_eq!(errors.icon.as_deref(), Some("Bad image."));
    assert_eq!(errors.banner, None);
    assert!(!settings(&app).overview.saving);
    assert_eq!(settings(&app).overview.error, None);
    assert_eq!(model(&app).bar.and_then(|bar| bar.error), None);

    edit(&mut app, FieldEdit::Name("xy".to_owned()));
    let errors = overview(&app).errors;
    assert_eq!(errors.name, None);
    assert_eq!(errors.icon.as_deref(), Some("Bad image."));
    admin(&mut app, AdminAction::Form(FormAction::Reset));
    assert_eq!(overview(&app).errors, OverviewErrors::default());

    // Any other refusal stays in the bar.
    edit(&mut app, FieldEdit::Name("x".to_owned()));
    let patch = one_patch(&save(&mut app));
    refuse(&mut app, patch.id, "MISSING_PERMISSIONS", "");
    assert_eq!(overview(&app).errors, OverviewErrors::default());
    assert!(settings(&app).overview.error.is_some());
}
