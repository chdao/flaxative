//! The administration ports (Server administration plan, Task 9a): the actions, requests,
//! answers, store confirms and the `app.admin` skeleton. They do nothing yet; the tasks that
//! fill them (9b–20) test their behaviour.

use std::time::Duration;

use flaxative_core::admin::{
    self, AdminAction, BanForm, BanListAction, ChannelAdminAction, ChannelTab, DateFilter,
    FieldEdit, FormAction, GuildTab, InviteListAction, Loadable, MemberAction, MemberPageSort,
    MembersPageAction, OverwriteAction, OverwriteTarget, RoleAction, RoleEdit, RoleMove,
    RoleMoveTarget, SettingsTabRef, SudoAction, SudoAnswer, TriState,
};
use flaxative_core::chat::Confirm;
use flaxative_core::menus::MenuItemId;
use flaxative_core::{ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::models::{
    BanCreateRequest, ChannelPosition, ChannelUpdateRequest, EditChannelRequest,
    GuildUpdateRequest, MemberSearchRequest, MemberUpdateRequest, RoleCreateRequest, RolePosition,
    RoleUpdateRequest,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Permissions, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// Guild text channel of the `READY` fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// A role id (the stubs read no roles).
const ROLE: Snowflake = Snowflake(1_554_245_914_976_059_393);

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

fn logged_out() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

/// A store that is logged in and has received `READY`.
fn app() -> App {
    let mut app = logged_out();
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app
}

fn assert_admin_empty(app: &App) {
    let admin = &app.admin;
    assert!(admin.guild_settings.is_none());
    assert!(admin.channel_settings.is_none());
    assert!(admin.members_page.is_none());
    assert!(admin.moderation.is_none());
    assert!(admin.reorder.is_none());
    assert!(admin.sudo.prompt.is_none());
    assert!(admin.sudo.token_valid_until.is_none());
    assert!(admin.toast.is_none());
    assert!(admin.error.is_none());
}

#[test]
fn state_defaults() {
    for app in [logged_out(), app()] {
        assert_admin_empty(&app);
    }
    let settings = admin::GuildSettings::new(GUILD, GuildTab::Overview);
    assert_eq!(settings.guild_id, GUILD);
    assert_eq!(settings.tab, GuildTab::Overview);
    assert!(!settings.overview.dirty());
    assert!(!settings.moderation.dirty());
    assert!(settings.roles.selected.is_none());
    assert!(settings.roles.edits.is_empty());
    assert!(settings.roles.order.is_none());
    assert!(settings.roles.search.is_empty());
    assert!(matches!(settings.bans, Loadable::Idle));
    assert!(matches!(settings.invites, Loadable::Idle));
    assert_eq!(settings.flash, 0);

    let channel = admin::ChannelSettings::new(TEXT, ChannelTab::Overview);
    assert_eq!(channel.channel_id, TEXT);
    assert!(!channel.overview.dirty());
    assert!(channel.overwrites.selected.is_none());
    assert!(channel.overwrites.draft.is_empty());
    assert!(channel.overwrites.adding.is_none());
    assert!(matches!(channel.invites, Loadable::Idle));
    assert_eq!(channel.flash, 0);

    let page = admin::MembersPage::new(GUILD);
    assert_eq!(page.guild_id, GUILD);
    assert!(page.query.is_empty());
    assert_eq!(page.filters.joined, DateFilter::Any);
    assert!(page.filters.roles.is_empty());
    assert_eq!(page.sort, MemberPageSort::Newest);
    assert_eq!(page.page, 0);
    assert_eq!(page.size, 25);
    assert!(matches!(page.result, Loadable::Idle));
}

/// One of every action `AdminAction` has.
#[expect(clippy::too_many_lines, reason = "one entry per new action")]
fn every_admin_action() -> Vec<AdminAction> {
    let answer = || SudoAnswer::Password(SecretString::from("hunter2"));
    let mut actions = vec![
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Roles),
        },
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: None,
        },
        AdminAction::OpenChannelSettings {
            channel_id: TEXT,
            tab: Some(ChannelTab::Permissions),
        },
        AdminAction::SelectTab(SettingsTabRef::Guild(GuildTab::Bans)),
        AdminAction::SelectTab(SettingsTabRef::Channel(ChannelTab::Invites)),
        AdminAction::CloseSettings,
        AdminAction::Form(FormAction::Reset),
        AdminAction::Form(FormAction::Save),
    ];
    for edit in [
        FieldEdit::Name("Forked".to_owned()),
        FieldEdit::Icon(None),
        FieldEdit::Banner(None),
        FieldEdit::DetachedBanner(true),
        FieldEdit::AfkChannel(None),
        FieldEdit::AfkTimeout(300),
        FieldEdit::SystemChannel(Some(TEXT)),
        FieldEdit::HideJoinMessages(true),
        FieldEdit::DefaultNotifications(fluxer_proto::models::MessageNotifications::OnlyMentions),
        FieldEdit::FlexibleChannelNames(true),
        FieldEdit::HideOwnerCrown(true),
        FieldEdit::VerificationLevel(fluxer_proto::VerificationLevel::High),
        FieldEdit::ContentFilter(fluxer_proto::ExplicitContentFilter::AllMembers),
        FieldEdit::RequireTwoFactor(true),
        FieldEdit::Topic("topic".to_owned()),
        FieldEdit::Slowmode(10),
        FieldEdit::Url("https://example.org".to_owned()),
        FieldEdit::Bitrate(64_000),
        FieldEdit::UserLimit(10),
        FieldEdit::ConnectionLimit(20),
        FieldEdit::Region(Some("eu".to_owned())),
    ] {
        actions.push(AdminAction::Form(FormAction::Edit(edit)));
    }
    actions.extend(
        [
            RoleAction::Create,
            RoleAction::Select(ROLE),
            RoleAction::Edit(RoleEdit {
                name: Some("Mods".to_owned()),
                ..RoleEdit::default()
            }),
            RoleAction::TogglePermission(Permissions::KICK_MEMBERS),
            RoleAction::ClearPermissions,
            RoleAction::Move(RoleMove {
                role: ROLE,
                target: RoleMoveTarget::Above(GUILD),
            }),
            RoleAction::Duplicate(ROLE),
            RoleAction::Delete {
                role_id: ROLE,
                confirmed: false,
            },
            RoleAction::Search("mod".to_owned()),
        ]
        .map(AdminAction::Role),
    );
    actions.extend(
        [
            MemberAction::OpenNickname {
                guild_id: GUILD,
                user_id: ADA,
            },
            MemberAction::SetNickname("Ada".to_owned()),
            MemberAction::ToggleRole {
                guild_id: GUILD,
                user_id: ADA,
                role_id: ROLE,
            },
            MemberAction::OpenTimeout {
                guild_id: GUILD,
                user_id: ADA,
            },
            MemberAction::Timeout {
                duration: Duration::from_secs(3600),
                reason: String::new(),
            },
            MemberAction::RemoveTimeout {
                guild_id: GUILD,
                user_id: ADA,
                confirmed: false,
            },
            MemberAction::Kick {
                guild_id: GUILD,
                user_id: ADA,
                confirmed: false,
            },
            MemberAction::OpenBan {
                guild_id: GUILD,
                user_id: ADA,
            },
            MemberAction::Ban(BanForm::default()),
            MemberAction::OpenTransfer {
                guild_id: GUILD,
                user_id: ADA,
            },
            MemberAction::Transfer { confirmed: false },
        ]
        .map(AdminAction::Member),
    );
    actions.extend(
        [
            BanListAction::Search("ada".to_owned()),
            BanListAction::Details(ADA),
            BanListAction::Revoke {
                user_id: ADA,
                confirmed: false,
            },
        ]
        .map(AdminAction::Bans),
    );
    actions.extend(
        [
            InviteListAction::Revoke {
                code: "abc".to_owned(),
                confirmed: false,
            },
            InviteListAction::SetPaused {
                guild_id: GUILD,
                paused: true,
                confirmed: false,
            },
        ]
        .map(AdminAction::Invites),
    );
    actions.extend(
        [
            MembersPageAction::Open { guild_id: GUILD },
            MembersPageAction::Query("ada".to_owned()),
            MembersPageAction::SetRoles(vec![ROLE]),
            MembersPageAction::SetJoined(DateFilter::Past7d),
            MembersPageAction::SetJoined(DateFilter::Custom {
                from: Some(0),
                to: None,
            }),
            MembersPageAction::Sort(MemberPageSort::Oldest),
            MembersPageAction::Page(2),
            MembersPageAction::PageSize(50),
            MembersPageAction::Close,
        ]
        .map(AdminAction::MembersPage),
    );
    actions.extend(
        [
            ChannelAdminAction::Delete {
                channel_id: TEXT,
                confirmed: false,
            },
            ChannelAdminAction::OpenDuplicate { channel_id: TEXT },
            ChannelAdminAction::Duplicate {
                channel_id: TEXT,
                name: "general".to_owned(),
            },
            ChannelAdminAction::SetAnnouncement {
                on: false,
                confirmed: false,
            },
        ]
        .map(AdminAction::Channel),
    );
    actions.extend(
        [
            OverwriteAction::Select(OverwriteTarget::Role(ROLE)),
            OverwriteAction::Add(OverwriteTarget::Member(ADA)),
            OverwriteAction::Set {
                permission: Permissions::SEND_MESSAGES,
                state: TriState::Deny,
            },
            OverwriteAction::SetAll(TriState::Neutral),
            OverwriteAction::Remove(OverwriteTarget::Member(ADA)),
            OverwriteAction::SyncWithCategory,
            OverwriteAction::Search("send".to_owned()),
            OverwriteAction::SearchTargets("ada".to_owned()),
        ]
        .map(AdminAction::Overwrite),
    );
    // `AdminAction::MoveChannel` is filled by Server administration 18
    // (tests/admin_reorder.rs).
    actions.extend([
        AdminAction::DeleteGuild {
            guild_id: GUILD,
            confirmed: false,
        },
        AdminAction::Sudo(SudoAction::Submit(answer())),
        AdminAction::Sudo(SudoAction::Submit(SudoAnswer::Totp(SecretString::from(
            "123456",
        )))),
        AdminAction::Sudo(SudoAction::Cancel),
        AdminAction::CloseModal,
        AdminAction::DismissError,
    ]);
    actions
}

#[test]
fn stubs_emit_nothing() {
    let mut app = app();
    // Server administration 11 fills community settings (tests/admin_guild.rs,
    // tests/admin_form.rs), Server administration 13 member moderation
    // (tests/admin_members.rs) and 16 channel settings, delete, duplicate and the
    // announcement switch (tests/admin_channel.rs): with them closed, the other actions
    // still do nothing here. The members page is 15's (tests/admin_members_page.rs).
    // Server administration 19 fills delete, transfer and the identity check
    // (tests/admin_sudo.rs).
    let filled = |action: &AdminAction| {
        matches!(
            action,
            AdminAction::OpenGuildSettings { .. }
                | AdminAction::DeleteGuild { .. }
                | AdminAction::Sudo(_)
                | AdminAction::OpenChannelSettings { .. }
                | AdminAction::Channel(_)
                | AdminAction::Member(_)
                | AdminAction::MembersPage(_)
        )
    };
    for action in every_admin_action()
        .into_iter()
        .filter(|action| !filled(action))
    {
        let effects = app.apply(CoreEvent::User(UserAction::Admin(action.clone())));
        assert!(effects.is_empty(), "{action:?} did something: {effects:?}");
        assert_admin_empty(&app);
    }
    // The token event is remembered by Task 19 (tests/admin_sudo.rs); it sends nothing.
    let effects = app.apply(CoreEvent::SudoToken {
        valid_until: fluxer_proto::Timestamp::from_unix_millis(0).expect("epoch"),
    });
    assert!(effects.is_empty());

    // The selectors answer empty models until their tasks fill them.
    // `admin::perms` is filled by Server administration 9b (tests/admin_perms.rs),
    // `admin::perm_spec` by 10 (tests/admin_perm_spec.rs).
    assert!(admin::guild::settings_model(&app).is_none());
    assert!(admin::roles::model(&app).is_none());
    assert!(admin::members::modal(&app).is_none());
    assert!(admin::members::page_model(&app).is_none());
    assert!(admin::bans::model(&app).is_none());
    assert!(admin::invites::list_model(&app, admin::invites::InviteScope::Guild).is_none());
    assert!(admin::invites::list_model(&app, admin::invites::InviteScope::Channel).is_none());
    assert!(admin::overwrites::model(&app).is_none());
    // `admin::reorder` is filled by Server administration 18 (tests/admin_reorder.rs).
    assert!(admin::sudo::model(&app).is_none());
}

/// The confirms Task 9a adds to the store.
fn new_confirms() -> Vec<Confirm> {
    vec![
        Confirm::DeleteChannel { channel_id: TEXT },
        Confirm::DeleteRole {
            guild_id: GUILD,
            role_id: ROLE,
        },
        Confirm::KickMember {
            guild_id: GUILD,
            user_id: ADA,
        },
        Confirm::RemoveTimeout {
            guild_id: GUILD,
            user_id: ADA,
        },
        Confirm::RevokeBan {
            guild_id: GUILD,
            user_id: ADA,
        },
        Confirm::RevokeInvite {
            code: "abc".to_owned(),
        },
        Confirm::PauseInvites {
            guild_id: GUILD,
            paused: true,
        },
        Confirm::AnnouncementOff {
            channel_id: TEXT,
            followers: 3,
        },
        Confirm::DeleteGuild { guild_id: GUILD },
        Confirm::TransferOwnership {
            guild_id: GUILD,
            user_id: ADA,
        },
    ]
}

#[test]
fn new_confirm_variants_close_with_close_confirm() {
    let mut app = app();
    for confirm in new_confirms() {
        app.chat.confirm = Some(confirm.clone());
        let effects = app.apply(CoreEvent::User(UserAction::CloseConfirm));
        assert!(effects.is_empty(), "{confirm:?}: {effects:?}");
        assert!(app.chat.confirm.is_none(), "{confirm:?} is still open");
    }
}

#[test]
fn sudo_answer_debug_hides_the_secret() {
    for answer in [
        SudoAnswer::Password(SecretString::from("hunter2")),
        SudoAnswer::Totp(SecretString::from("424242")),
    ] {
        let printed = format!("{answer:?}");
        assert!(!printed.contains("hunter2"), "{printed}");
        assert!(!printed.contains("424242"), "{printed}");
        assert!(printed.contains('…'), "{printed}");
        // Nor in a request that carries it, nor in the action.
        let request = ApiRequest::DeleteGuild {
            guild_id: GUILD,
            sudo: Some(answer.clone()),
        };
        let printed = format!("{request:?}");
        assert!(!printed.contains("hunter2") && !printed.contains("424242"));
        let action = UserAction::Admin(AdminAction::Sudo(SudoAction::Submit(answer.clone())));
        let printed = format!("{action:?}");
        assert!(!printed.contains("hunter2") && !printed.contains("424242"));
        // The runtime turns it into the body's verification fields.
        let verification = answer.into_verification();
        assert!(!verification.is_empty());
        let body = serde_json::to_value(&verification).expect("verification");
        assert!(
            body.get("password").is_some_and(|v| v == "hunter2")
                || (body.get("mfa_method").is_some_and(|v| v == "totp")
                    && body.get("mfa_code").is_some_and(|v| v == "424242")),
            "{body}"
        );
    }
}

#[test]
fn logout_resets_admin_state() {
    let mut app = app();
    app.admin.guild_settings = Some(admin::GuildSettings::new(GUILD, GuildTab::Roles));
    app.admin.channel_settings = Some(admin::ChannelSettings::new(TEXT, ChannelTab::Overview));
    app.admin.members_page = Some(admin::MembersPage::new(GUILD));
    app.admin.moderation = Some(admin::ModerationModal::Kick {
        guild_id: GUILD,
        user_id: ADA,
    });
    app.admin.sudo.prompt = Some(admin::SudoPrompt {
        request: Box::new(ApiRequest::DeleteGuild {
            guild_id: GUILD,
            sudo: None,
        }),
        methods: vec![admin::SudoMethod::Password],
        error: None,
        attempts: 0,
    });
    app.admin.sudo.token_valid_until =
        Some(fluxer_proto::Timestamp::from_unix_millis(0).expect("epoch"));
    app.admin.error = Some("Missing permissions".to_owned());
    app.admin.toast = Some("Saved".to_owned());
    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(app.session.user().is_none());
    assert_admin_empty(&app);
}

/// Every request the ports add, each with its answer.
fn new_requests() -> Vec<(ApiRequest, ApiResult)> {
    let data = ready().guilds[0].clone();
    let guild: fluxer_proto::Guild = data.properties.clone().expect("guild");
    let channel: fluxer_proto::Channel = data.channels[0].clone();
    let role: fluxer_proto::Role = data.roles[0].clone();
    let member: fluxer_proto::GuildMember = data.members[0].clone();
    vec![
        (
            ApiRequest::UpdateGuild {
                guild_id: GUILD,
                request: Box::new(GuildUpdateRequest::default()),
                icon: None,
                banner: None,
                sudo: None,
            },
            ApiResult::GuildUpdated(Box::new(guild.clone())),
        ),
        (
            ApiRequest::DeleteGuild {
                guild_id: GUILD,
                sudo: None,
            },
            ApiResult::GuildDeleted { guild_id: GUILD },
        ),
        (
            ApiRequest::TransferOwnership {
                guild_id: GUILD,
                new_owner_id: ADA,
                sudo: None,
            },
            ApiResult::OwnershipTransferred(Box::new(guild.clone())),
        ),
        (
            ApiRequest::CreateRole {
                guild_id: GUILD,
                request: RoleCreateRequest {
                    name: "New role".to_owned(),
                    color: None,
                    permissions: None,
                    icon_source_role_id: None,
                },
            },
            ApiResult::RoleCreated {
                guild_id: GUILD,
                role: Box::new(role.clone()),
            },
        ),
        (
            ApiRequest::UpdateRole {
                guild_id: GUILD,
                role_id: ROLE,
                request: RoleUpdateRequest::default(),
            },
            ApiResult::RoleUpdated {
                guild_id: GUILD,
                role: Box::new(role),
            },
        ),
        (
            ApiRequest::DeleteRole {
                guild_id: GUILD,
                role_id: ROLE,
            },
            ApiResult::RoleDeleted {
                guild_id: GUILD,
                role_id: ROLE,
            },
        ),
        (
            ApiRequest::UpdateRolePositions {
                guild_id: GUILD,
                positions: vec![RolePosition {
                    id: ROLE,
                    position: 1,
                }],
            },
            ApiResult::RolePositionsUpdated { guild_id: GUILD },
        ),
        (
            ApiRequest::UpdateChannel {
                channel_id: TEXT,
                request: Box::new(ChannelUpdateRequest::default()),
            },
            ApiResult::ChannelUpdated(Box::new(channel)),
        ),
        (
            ApiRequest::UpdateChannelPositions {
                guild_id: GUILD,
                positions: vec![ChannelPosition {
                    id: TEXT,
                    position: None,
                    parent_id: Some(None),
                    preceding_sibling_id: None,
                    lock_permissions: Some(false),
                }],
            },
            ApiResult::ChannelPositionsUpdated { guild_id: GUILD },
        ),
        (
            ApiRequest::FetchFollowerStats { channel_id: TEXT },
            ApiResult::FollowerStats {
                channel_id: TEXT,
                stats: serde_json::from_value(serde_json::json!({
                    "channel_count": 0,
                    "guild_count": 0
                }))
                .expect("follower stats"),
            },
        ),
        (
            ApiRequest::UpdateMember {
                guild_id: GUILD,
                user_id: ADA,
                request: Box::new(MemberUpdateRequest::default()),
            },
            ApiResult::MemberUpdated {
                guild_id: GUILD,
                member: Box::new(member.clone()),
            },
        ),
        (
            ApiRequest::UpdateOwnMember {
                guild_id: GUILD,
                request: Box::new(MemberUpdateRequest::default()),
            },
            ApiResult::OwnMemberUpdated {
                guild_id: GUILD,
                member: Box::new(member.clone()),
            },
        ),
        (
            ApiRequest::AddMemberRole {
                guild_id: GUILD,
                user_id: ADA,
                role_id: ROLE,
            },
            ApiResult::MemberRoleAdded {
                guild_id: GUILD,
                user_id: ADA,
                role_id: ROLE,
            },
        ),
        (
            ApiRequest::RemoveMemberRole {
                guild_id: GUILD,
                user_id: ADA,
                role_id: ROLE,
            },
            ApiResult::MemberRoleRemoved {
                guild_id: GUILD,
                user_id: ADA,
                role_id: ROLE,
            },
        ),
        (
            ApiRequest::KickMember {
                guild_id: GUILD,
                user_id: ADA,
            },
            ApiResult::MemberKicked {
                guild_id: GUILD,
                user_id: ADA,
            },
        ),
        (
            ApiRequest::BanMember {
                guild_id: GUILD,
                user_id: ADA,
                request: BanCreateRequest {
                    delete_message_seconds: 86_400,
                    reason: None,
                    ban_duration_seconds: 0,
                },
            },
            ApiResult::MemberBanned {
                guild_id: GUILD,
                user_id: ADA,
            },
        ),
        (
            ApiRequest::FetchBans { guild_id: GUILD },
            ApiResult::Bans {
                guild_id: GUILD,
                bans: Vec::new(),
            },
        ),
        (
            ApiRequest::UnbanMember {
                guild_id: GUILD,
                user_id: ADA,
            },
            ApiResult::MemberUnbanned {
                guild_id: GUILD,
                user_id: ADA,
            },
        ),
        (
            ApiRequest::SearchMembers {
                guild_id: GUILD,
                seq: 1,
                request: Box::new(MemberSearchRequest::default()),
            },
            ApiResult::MembersFound {
                guild_id: GUILD,
                seq: 1,
                response: Box::new(
                    serde_json::from_value(serde_json::json!({
                        "guild_id": GUILD.to_string(),
                        "members": [],
                        "page_result_count": 0,
                        "total_result_count": 0,
                        "indexing": false
                    }))
                    .expect("member search response"),
                ),
            },
        ),
        (
            ApiRequest::FetchGuildInvites { guild_id: GUILD },
            ApiResult::GuildInvites {
                guild_id: GUILD,
                invites: Vec::new(),
            },
        ),
        (
            ApiRequest::DeleteInvite {
                code: "abc".to_owned(),
            },
            ApiResult::InviteDeleted {
                code: "abc".to_owned(),
            },
        ),
        (
            ApiRequest::FetchRtcRegions { channel_id: TEXT },
            ApiResult::RtcRegions {
                channel_id: TEXT,
                regions: Vec::new(),
            },
        ),
    ]
}

#[test]
fn new_requests_and_answers_exist_and_are_ignored() {
    let mut app = app();
    for (request, answer) in new_requests() {
        // Only the three of the identity check take an answer.
        assert_eq!(
            request.is_sudo_capable(),
            matches!(
                request,
                ApiRequest::UpdateGuild { .. }
                    | ApiRequest::DeleteGuild { .. }
                    | ApiRequest::TransferOwnership { .. }
            ),
            "{request:?}"
        );
        let effects = app.apply(CoreEvent::Api(answer.clone()));
        assert!(effects.is_empty(), "{answer:?}: {effects:?}");
        assert_admin_empty(&app);
    }
}

#[test]
fn menu_row_ids_are_kebab_case_and_distinct() {
    let ids = MenuItemId::ADMIN_ROWS;
    let mut seen = std::collections::HashSet::new();
    for id in &ids {
        let id = id.as_str();
        assert!(seen.insert(id), "{id} twice");
        assert!(
            !id.is_empty()
                && id.split('-').all(|part| !part.is_empty()
                    && part
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())),
            "{id}"
        );
    }
    assert_eq!(MenuItemId::EDIT_CHANNEL.as_str(), "edit-channel");
    assert_eq!(
        MenuItemId::COMMUNITY_SETTINGS.as_str(),
        "community-settings"
    );
    assert_eq!(MenuItemId::KICK_MEMBER.as_str(), "kick-member");
}

#[test]
fn existing_tests_untouched() {
    // The requests the administration reuses are kept as they were.
    let edit = ApiRequest::EditChannel {
        channel_id: TEXT,
        request: EditChannelRequest::default(),
    };
    let delete = ApiRequest::DeleteChannel { id: TEXT };
    assert!(!edit.is_sudo_capable() && !delete.is_sudo_capable());
    // The rest of the suite runs unchanged (`cargo test -p flaxative-core`).
}
