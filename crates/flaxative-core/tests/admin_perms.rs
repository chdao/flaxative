//! The role hierarchy, the settings tabs and the moderation capabilities (Server
//! administration plan, Task 9b; spec §3.2, §3.4, §3.5, §6.2 "Hierarchy", "Tabs"), and the
//! bulk events the store applies (`GUILD_ROLE_UPDATE_BULK`, `CHANNEL_UPDATE_BULK`, the
//! administration fields of `GUILD_UPDATE`).
//!
//! The rules are the original's: `feat/permissions/utils/PermissionUtils.ts`
//! (`isRoleHigher`, `getHighestRole`, `canManageTargetUser`),
//! `feat/permissions/hooks/useRoleHierarchy.ts`, `GT/GuildRolesTab.tsx` (`isRoleLocked`),
//! `feat/guild/utils/GuildModerationCapabilityUtils.ts`, `AM/GuildMemberContextMenu.tsx`
//! (`canTransfer`), `feat/user/components/settings_utils/GuildSettingsConstants.ts` and
//! `feat/channel/utils/ChannelSettingsModalUtils.ts`.

use flaxative_core::admin::perms::{self, ModerationCaps, TimeoutCap};
use flaxative_core::admin::{AdminAction, ChannelTab, GuildTab};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::models::{MessageNotifications, SystemChannelFlags};
use fluxer_proto::{
    ExplicitContentFilter, GatewayEvent, GuildReadyData, LoginResponse, Permissions, ReadyPayload,
    Role, Snowflake, Timestamp, VerificationLevel, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const ROLE_BULK: &str = include_str!("../../../fixtures/gateway/guild_role_update_bulk.json");
const CHANNEL_BULK: &str = include_str!("../../../fixtures/gateway/channel_update_bulk.json");
const GUILD_UPDATE_ADMIN: &str = include_str!("../../../fixtures/gateway/guild_update_admin.json");

/// The logged-in user (Charlie).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// The `READY` guild, owned by the user, and its channels.
const READY_GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
/// The voice channel `CHANNEL_UPDATE_BULK` brings.
const LOUNGE: Snowflake = Snowflake(1_554_245_923_565_993_990);

/// The test guild: the guild of `guild_role_update_bulk.json` and `guild_update_admin.json`.
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
/// Its owner in those fixtures.
const OWNER: Snowflake = Snowflake(1_533_492_756_723_935_786);

/// The user's role, position 2; its permissions are what each case gives it.
const ACTOR_ROLE: Snowflake = Snowflake(1_533_504_967_690_694_662);
/// Position 3.
const ABOVE: Snowflake = Snowflake(1_533_500_000_000_000_003);
/// Position 2, a lower id than [`ACTOR_ROLE`]: higher than it.
const EQUAL_LOWER_ID: Snowflake = Snowflake(1_533_504_967_690_694_000);
/// Position 2, a higher id than [`ACTOR_ROLE`]: lower than it.
const EQUAL_HIGHER_ID: Snowflake = Snowflake(1_533_504_967_690_695_000);
/// Position 1 (the `Helpers` of the bulk fixture).
const BELOW: Snowflake = Snowflake(1_533_771_692_336_222_211);
/// Position 1, with `ADMINISTRATOR`.
const ADMIN_BELOW: Snowflake = Snowflake(1_533_500_000_000_000_001);

/// Members of the test guild, by the role they hold.
const T_ABOVE: Snowflake = Snowflake(1_533_600_000_000_000_001);
const T_EQUAL: Snowflake = Snowflake(1_533_600_000_000_000_002);
const T_BELOW: Snowflake = Snowflake(1_533_600_000_000_000_003);
const T_NO_ROLE: Snowflake = Snowflake(1_533_600_000_000_000_004);
const T_ADMIN: Snowflake = Snowflake(1_533_600_000_000_000_005);
const T_BOT: Snowflake = Snowflake(1_533_600_000_000_000_006);
const T_TIMED_OUT: Snowflake = Snowflake(1_533_600_000_000_000_007);
/// Not in the member cache.
const T_UNKNOWN: Snowflake = Snowflake(1_533_600_000_000_000_099);

/// Channels of the test guild, one per type.
const C_TEXT: Snowflake = Snowflake(1_533_700_000_000_000_000);
const C_ANNOUNCEMENT: Snowflake = Snowflake(1_533_700_000_000_000_005);
const C_LINK: Snowflake = Snowflake(1_533_700_000_000_000_998);
const C_VOICE: Snowflake = Snowflake(1_533_700_000_000_000_002);
const C_CATEGORY: Snowflake = Snowflake(1_533_700_000_000_000_004);
const C_FORUM: Snowflake = Snowflake(1_533_700_000_000_000_015);
const C_MEDIA: Snowflake = Snowflake(1_533_700_000_000_000_016);
/// A text channel whose override gives the actor's role MANAGE_ROLES.
const C_OVERRIDE: Snowflake = Snowflake(1_533_700_000_000_000_100);
const C_THREAD: Snowflake = Snowflake(1_533_700_000_000_000_011);

const NOW: &str = "2026-11-15T12:00:00.000Z";

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

fn frame(text: &str) -> Value {
    serde_json::from_str::<Value>(text).expect("fixture")["d"].clone()
}

fn gateway(text: &str, name: &str) -> GatewayEvent {
    GatewayEvent::from_dispatch(name, frame(text)).expect("gateway event")
}

/// A store that is logged in and has received `READY`.
fn ready_app() -> App {
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    ready_app_on(well_known)
}

/// [`ready_app`] on an instance with this discovery document.
fn ready_app_on(well_known: WellKnown) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.notif_settings.set_clock(Clock::Fixed(at(NOW)));
    let ready: ReadyPayload = serde_json::from_value(frame(READY)).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

/// Who the user is in the test guild.
#[derive(Clone, Copy, Debug)]
enum Actor {
    /// The guild's owner, without roles.
    Owner,
    /// Holds [`ACTOR_ROLE`] with `ADMINISTRATOR`.
    Administrator,
    /// Holds [`ACTOR_ROLE`] with the moderation permissions.
    Moderator,
    /// Holds [`ACTOR_ROLE`] with nothing.
    Member,
}

impl Actor {
    fn permissions(self) -> Permissions {
        match self {
            Self::Owner | Self::Member => Permissions::empty(),
            Self::Administrator => Permissions::ADMINISTRATOR,
            Self::Moderator => {
                Permissions::MANAGE_ROLES
                    | Permissions::MANAGE_NICKNAMES
                    | Permissions::KICK_MEMBERS
                    | Permissions::BAN_MEMBERS
                    | Permissions::MODERATE_MEMBERS
            }
        }
    }
}

fn role(id: Snowflake, position: i32, permissions: Permissions) -> Value {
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
}

fn member(id: Snowflake, roles: &[Snowflake], bot: bool, timed_out_until: Option<&str>) -> Value {
    json!({
        "user": {
            "id": id.0.to_string(),
            "username": format!("user{}", id.0 % 1000),
            "discriminator": "0000",
            "global_name": null,
            "avatar": null,
            "avatar_color": null,
            "bot": bot,
            "system": false,
            "flags": 0
        },
        "nick": null,
        "avatar": null,
        "roles": roles.iter().map(|role| role.0.to_string()).collect::<Vec<_>>(),
        "joined_at": "2026-10-02T18:04:11.000Z",
        "mute": false,
        "deaf": false,
        "communication_disabled_until": timed_out_until
    })
}

fn channel(id: Snowflake, kind: u16, overwrites: Value) -> Value {
    json!({
        "id": id.0.to_string(),
        "guild_id": GUILD.0.to_string(),
        "name": format!("channel-{}", id.0 % 1000),
        "topic": null,
        "type": kind,
        "position": 0,
        "parent_id": null,
        "last_message_id": null,
        "permission_overwrites": overwrites,
        "nsfw": false,
        "rate_limit_per_user": 0
    })
}

/// The test guild with the user as `actor`, the user's role holding `permissions`, and
/// `@everyone` holding nothing.
fn guild_snapshot(actor: Actor, permissions: Permissions, threads: bool) -> GuildReadyData {
    let owner = match actor {
        Actor::Owner => ME,
        _ => OWNER,
    };
    let my_roles: &[Snowflake] = match actor {
        Actor::Owner => &[],
        _ => &[ACTOR_ROLE],
    };
    let mut snapshot = json!({
        "id": GUILD.0.to_string(),
        "properties": {
            "id": GUILD.0.to_string(),
            "name": "Forked",
            "icon": null,
            "banner": null,
            "owner_id": owner.0.to_string(),
            "system_channel_id": null,
            "system_channel_flags": 0,
            "afk_channel_id": null,
            "afk_timeout": 300,
            "features": [],
            "verification_level": 0,
            "mfa_level": 0,
            "explicit_content_filter": 0,
            "default_message_notifications": 0
        },
        "roles": [
            role(GUILD, 0, Permissions::empty()),
            role(ACTOR_ROLE, 2, permissions),
            role(ABOVE, 3, Permissions::empty()),
            role(EQUAL_LOWER_ID, 2, Permissions::empty()),
            role(EQUAL_HIGHER_ID, 2, Permissions::empty()),
            role(BELOW, 1, Permissions::empty()),
            role(ADMIN_BELOW, 1, Permissions::ADMINISTRATOR),
        ],
        "members": [
            member(ME, my_roles, false, None),
            member(OWNER, &[], false, None),
            member(T_ABOVE, &[ABOVE], false, None),
            member(T_EQUAL, &[ACTOR_ROLE], false, None),
            member(T_BELOW, &[BELOW], false, None),
            member(T_NO_ROLE, &[], false, None),
            member(T_ADMIN, &[ADMIN_BELOW], false, None),
            member(T_BOT, &[BELOW], true, None),
            member(T_TIMED_OUT, &[BELOW], false, Some("2026-11-15T13:00:00.000Z")),
        ],
        "channels": [
            channel(C_TEXT, 0, json!([])),
            channel(C_ANNOUNCEMENT, 5, json!([])),
            channel(C_LINK, 998, json!([])),
            channel(C_VOICE, 2, json!([])),
            channel(C_CATEGORY, 4, json!([])),
            channel(C_FORUM, 15, json!([])),
            channel(C_MEDIA, 16, json!([])),
            channel(C_OVERRIDE, 0, json!([{
                "id": ACTOR_ROLE.0.to_string(),
                "type": 0,
                "allow": Permissions::MANAGE_ROLES.bits().to_string(),
                "deny": "0"
            }])),
        ],
        "member_count": 9
    });
    if threads {
        snapshot["threads"] = json!([]);
    }
    serde_json::from_value(snapshot).expect("guild snapshot")
}

/// [`ready_app`] plus the test guild as [`guild_snapshot`] makes it.
fn app_with(actor: Actor, permissions: Permissions) -> App {
    let mut app = ready_app();
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        guild_snapshot(actor, permissions, false),
    ))));
    app
}

fn app_as(actor: Actor) -> App {
    app_with(actor, actor.permissions())
}

fn guild_role(app: &App, id: Snowflake) -> Role {
    app.guilds.by_id[&GUILD].roles[&id].clone()
}

#[test]
fn role_hierarchy() {
    // (role, its name, can_manage_role and is_role_locked for owner, administrator,
    // moderator, member).
    type Row = (Snowflake, &'static str, [(bool, bool); 4]);
    let manage = (true, false);
    let refuse = (false, true);
    let rows: [Row; 6] = [
        (ABOVE, "above", [manage, refuse, refuse, refuse]),
        (
            EQUAL_LOWER_ID,
            "equal position, lower id",
            [manage, refuse, refuse, refuse],
        ),
        (
            EQUAL_HIGHER_ID,
            "equal position, higher id",
            [manage, manage, manage, (true, true)],
        ),
        (BELOW, "below", [manage, manage, manage, (true, true)]),
        (ACTOR_ROLE, "own highest", [manage, refuse, refuse, refuse]),
        // @everyone is never locked; the member may not manage roles, but no lock either.
        (GUILD, "@everyone", [manage, manage, manage, (true, false)]),
    ];
    let actors = [
        Actor::Owner,
        Actor::Administrator,
        Actor::Moderator,
        Actor::Member,
    ];
    for (index, actor) in actors.into_iter().enumerate() {
        let app = app_as(actor);
        for (id, name, expected) in &rows {
            let target = guild_role(&app, *id);
            let (can_manage, locked) = expected[index];
            assert_eq!(
                perms::can_manage_role(&app, GUILD, &target),
                can_manage,
                "{actor:?} can_manage_role {name}"
            );
            assert_eq!(
                perms::is_role_locked(&app, GUILD, &target),
                locked,
                "{actor:?} is_role_locked {name}"
            );
        }
    }
}

#[test]
fn highest_role_is_position_then_lower_id() {
    let mut app = app_as(Actor::Moderator);
    assert_eq!(
        perms::highest_role(&app, GUILD, ME).map(|role| role.id),
        Some(ACTOR_ROLE)
    );
    assert_eq!(perms::highest_role(&app, GUILD, T_NO_ROLE), None);
    assert_eq!(perms::highest_role(&app, GUILD, T_UNKNOWN), None);
    // Give the user the equal role with the lower id: it is the higher of the two.
    let mut me = app.guilds.by_id[&GUILD].members[&ME].clone();
    me.roles.push(EQUAL_LOWER_ID);
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildMemberUpdate {
        guild_id: GUILD,
        member: Box::new(me),
    }));
    assert_eq!(
        perms::highest_role(&app, GUILD, ME).map(|role| role.id),
        Some(EQUAL_LOWER_ID)
    );
    let lower_id = guild_role(&app, EQUAL_LOWER_ID);
    let higher_id = guild_role(&app, EQUAL_HIGHER_ID);
    let above = guild_role(&app, ABOVE);
    assert!(perms::is_role_higher(&lower_id, &higher_id));
    assert!(!perms::is_role_higher(&higher_id, &lower_id));
    assert!(perms::is_role_higher(&above, &lower_id));
    assert!(!perms::is_role_higher(&lower_id, &lower_id));
}

#[test]
fn target_hierarchy() {
    // (target, its name, can_manage_target for owner, administrator, moderator, member).
    let rows: [(Snowflake, &str, [bool; 4]); 9] = [
        (ME, "self", [false, false, false, false]),
        (OWNER, "owner", [false, false, false, false]),
        (T_BOT, "bot below", [true, true, true, true]),
        (T_ABOVE, "higher", [true, false, false, false]),
        (T_EQUAL, "equal", [true, false, false, false]),
        (T_BELOW, "lower", [true, true, true, true]),
        (T_NO_ROLE, "no role", [true, true, true, true]),
        (T_ADMIN, "administrator below", [true, true, true, true]),
        // The owner manages everyone; otherwise an unknown membership is refused.
        (T_UNKNOWN, "not cached", [true, false, false, false]),
    ];
    let actors = [
        Actor::Owner,
        Actor::Administrator,
        Actor::Moderator,
        Actor::Member,
    ];
    for (index, actor) in actors.into_iter().enumerate() {
        let app = app_as(actor);
        for (target, name, expected) in &rows {
            if *target == OWNER && matches!(actor, Actor::Owner) {
                // The owner is the user in this case: covered by "self".
                continue;
            }
            assert_eq!(
                perms::can_manage_target(&app, GUILD, *target),
                expected[index],
                "{actor:?} can_manage_target {name}"
            );
        }
    }
    // A guild the client does not know: nothing.
    let app = app_as(Actor::Owner);
    assert!(!perms::can_manage_target(&app, Snowflake(42), T_BELOW));
}

const NONE: ModerationCaps = ModerationCaps {
    nickname: false,
    roles: false,
    timeout: TimeoutCap::No,
    kick: false,
    ban: false,
    transfer: false,
};

#[test]
fn moderation_caps_by_permission() {
    // Against a member below the user.
    let cases: [(&str, Permissions, ModerationCaps); 8] = [
        ("none", Permissions::empty(), NONE),
        // CHANGE_NICKNAME is for the user's own nickname only.
        ("change nickname", Permissions::CHANGE_NICKNAME, NONE),
        (
            "manage nicknames",
            Permissions::MANAGE_NICKNAMES,
            ModerationCaps {
                nickname: true,
                ..NONE
            },
        ),
        (
            "manage roles",
            Permissions::MANAGE_ROLES,
            ModerationCaps {
                roles: true,
                ..NONE
            },
        ),
        (
            "moderate members",
            Permissions::MODERATE_MEMBERS,
            ModerationCaps {
                timeout: TimeoutCap::Timeout,
                ..NONE
            },
        ),
        (
            "kick members",
            Permissions::KICK_MEMBERS,
            ModerationCaps { kick: true, ..NONE },
        ),
        (
            "ban members",
            Permissions::BAN_MEMBERS,
            ModerationCaps { ban: true, ..NONE },
        ),
        (
            "administrator",
            Permissions::ADMINISTRATOR,
            ModerationCaps {
                nickname: true,
                roles: true,
                timeout: TimeoutCap::Timeout,
                kick: true,
                ban: true,
                transfer: false,
            },
        ),
    ];
    for (name, permissions, expected) in cases {
        let app = app_with(Actor::Moderator, permissions);
        assert_eq!(
            perms::moderation_caps(&app, GUILD, T_BELOW),
            expected,
            "{name}"
        );
    }

    let everything = ModerationCaps {
        nickname: true,
        roles: true,
        timeout: TimeoutCap::Timeout,
        kick: true,
        ban: true,
        transfer: true,
    };
    let owner = app_as(Actor::Owner);
    assert_eq!(perms::moderation_caps(&owner, GUILD, T_BELOW), everything);
    // Never a bot as the new owner.
    assert_eq!(
        perms::moderation_caps(&owner, GUILD, T_BOT),
        ModerationCaps {
            transfer: false,
            ..everything
        }
    );
    // An administrator cannot be timed out, even by the owner.
    assert_eq!(
        perms::moderation_caps(&owner, GUILD, T_ADMIN).timeout,
        TimeoutCap::No
    );
    // A running timeout turns the row into "Remove timeout".
    assert_eq!(
        perms::moderation_caps(&owner, GUILD, T_TIMED_OUT).timeout,
        TimeoutCap::Remove
    );
    // Oneself: only one's own nickname.
    assert_eq!(
        perms::moderation_caps(&owner, GUILD, ME),
        ModerationCaps {
            nickname: true,
            roles: true,
            ..NONE
        }
    );
    // A member not cached: only the ban, which needs no member (and the owner manages
    // everyone).
    assert_eq!(
        perms::moderation_caps(&owner, GUILD, T_UNKNOWN),
        ModerationCaps { ban: true, ..NONE }
    );
    let moderator = app_as(Actor::Moderator);
    assert_eq!(perms::moderation_caps(&moderator, GUILD, T_UNKNOWN), NONE);
    // Above the moderator: nothing but the role checkboxes (each refused by hierarchy).
    assert_eq!(
        perms::moderation_caps(&moderator, GUILD, T_ABOVE),
        ModerationCaps {
            roles: true,
            ..NONE
        }
    );
}

#[test]
fn timed_out_user_cannot_change_own_nickname() {
    let mut app = app_with(Actor::Moderator, Permissions::CHANGE_NICKNAME);
    assert!(perms::moderation_caps(&app, GUILD, ME).nickname);
    let mut me = app.guilds.by_id[&GUILD].members[&ME].clone();
    me.communication_disabled_until = Some(at("2026-11-15T13:00:00.000Z"));
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildMemberUpdate {
        guild_id: GUILD,
        member: Box::new(me.clone()),
    }));
    assert!(!perms::moderation_caps(&app, GUILD, ME).nickname);
    // A timeout that has run out no longer counts.
    me.communication_disabled_until = Some(at("2026-11-15T11:00:00.000Z"));
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildMemberUpdate {
        guild_id: GUILD,
        member: Box::new(me),
    }));
    assert!(perms::moderation_caps(&app, GUILD, ME).nickname);
}

#[test]
fn settings_tabs_by_permission() {
    use GuildTab::{Bans, Invites, Members, Moderation, Overview, Roles, Soundboard};
    let all = vec![
        Overview, Roles, Moderation, Soundboard, Members, Invites, Bans,
    ];
    let cases: Vec<(&str, Permissions, Vec<GuildTab>)> = vec![
        ("none", Permissions::empty(), vec![]),
        (
            "manage guild",
            Permissions::MANAGE_GUILD,
            vec![Overview, Moderation, Members, Invites],
        ),
        ("manage roles", Permissions::MANAGE_ROLES, vec![Roles]),
        ("ban members", Permissions::BAN_MEMBERS, vec![Bans]),
        // The tabs these open are sub-project 10's: omitted.
        ("view audit log", Permissions::VIEW_AUDIT_LOG, vec![]),
        ("manage webhooks", Permissions::MANAGE_WEBHOOKS, vec![]),
        // The Soundboard tab (#1573); Emoji and Stickers are not built.
        (
            "manage expressions",
            Permissions::MANAGE_EXPRESSIONS,
            vec![Soundboard],
        ),
        (
            "create expressions",
            Permissions::CREATE_EXPRESSIONS,
            vec![Soundboard],
        ),
        ("kick members", Permissions::KICK_MEMBERS, vec![]),
        ("manage channels", Permissions::MANAGE_CHANNELS, vec![]),
        (
            "manage roles and ban members",
            Permissions::MANAGE_ROLES | Permissions::BAN_MEMBERS,
            vec![Roles, Bans],
        ),
        ("administrator", Permissions::ADMINISTRATOR, all.clone()),
    ];
    for (name, permissions, expected) in cases {
        let app = app_with(Actor::Moderator, permissions);
        assert_eq!(perms::settings_tabs(&app, GUILD), expected, "{name}");
        assert!(!perms::can_delete_guild(&app, GUILD), "{name}");
    }
    let owner = app_as(Actor::Owner);
    assert_eq!(perms::settings_tabs(&owner, GUILD), all);
    assert!(perms::can_delete_guild(&owner, GUILD));
    assert!(perms::settings_tabs(&owner, Snowflake(42)).is_empty());
    assert!(!perms::can_delete_guild(&owner, Snowflake(42)));
}

#[test]
fn stock_community_cannot_be_deleted() {
    // `GuildCommunityUtils.isStockCommunityGuild`: on a single-community instance nobody,
    // not even its owner, may delete the community every user joins (#725).
    let stock = |single: bool, id: Value| {
        let mut doc: Value = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
        doc["community"]["single_community"] = json!(single);
        doc["community"]["single_community_guild_id"] = id;
        let mut app = ready_app_on(serde_json::from_value(doc).expect("well_known"));
        app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
            guild_snapshot(Actor::Owner, Permissions::empty(), false),
        ))));
        app
    };
    let mut app = stock(true, json!(GUILD.0.to_string()));
    assert_eq!(app.session.stock_community, Some(GUILD));
    assert!(!perms::can_delete_guild(&app, GUILD));
    assert!(perms::settings_tabs(&app, GUILD).contains(&GuildTab::Overview));
    // The reducer refuses it too: no confirm is asked.
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::DeleteGuild {
            guild_id: GUILD,
            confirmed: false,
        },
    )));
    assert_eq!(app.chat.confirm, None);

    // Another community is the stock one, or the instance is not single-community.
    for (single, id) in [
        (true, json!("42")),
        (false, json!(GUILD.0.to_string())),
        (true, Value::Null),
    ] {
        let app = stock(single, id.clone());
        assert!(perms::can_delete_guild(&app, GUILD), "{single} {id}");
    }
}

#[test]
fn channel_tabs_by_type_and_permission() {
    use ChannelTab::{Invites, Overview, Permissions as Perms};
    let manage_channels = Permissions::MANAGE_CHANNELS;
    let manage_roles = Permissions::MANAGE_ROLES;
    let both = manage_channels | manage_roles;
    let region = Permissions::UPDATE_RTC_REGION;
    // (channel, its name, tabs with MANAGE_CHANNELS, MANAGE_ROLES, both, UPDATE_RTC_REGION).
    type Row = (Snowflake, &'static str, [Vec<ChannelTab>; 4]);
    let rows: Vec<Row> = vec![
        (
            C_TEXT,
            "text",
            [
                vec![Overview, Invites],
                vec![Perms],
                vec![Overview, Perms, Invites],
                vec![],
            ],
        ),
        (
            C_ANNOUNCEMENT,
            "announcement",
            [
                vec![Overview, Invites],
                vec![Perms],
                vec![Overview, Perms, Invites],
                vec![],
            ],
        ),
        (
            C_LINK,
            "link",
            [
                vec![Overview, Invites],
                vec![Perms],
                vec![Overview, Perms, Invites],
                vec![],
            ],
        ),
        (
            C_VOICE,
            "voice",
            [
                vec![Overview, Invites],
                vec![Perms],
                vec![Overview, Perms, Invites],
                vec![Overview],
            ],
        ),
        (
            C_CATEGORY,
            "category",
            [vec![Overview], vec![Perms], vec![Overview, Perms], vec![]],
        ),
        // Forum and media: the three tabs (`ChannelSettingsModalUtils.getAvailableTabs`).
        (
            C_FORUM,
            "forum",
            [
                vec![Overview, Invites],
                vec![Perms],
                vec![Overview, Perms, Invites],
                vec![],
            ],
        ),
        (
            C_MEDIA,
            "media",
            [
                vec![Overview, Invites],
                vec![Perms],
                vec![Overview, Perms, Invites],
                vec![],
            ],
        ),
    ];
    let grants = [manage_channels, manage_roles, both, region];
    for (column, permissions) in grants.into_iter().enumerate() {
        let app = app_with(Actor::Moderator, permissions);
        for (channel, name, expected) in &rows {
            assert_eq!(
                perms::channel_tabs(&app, *channel),
                expected[column],
                "{name} with {permissions:?}"
            );
        }
    }

    // Nothing without a permission; everything for the owner.
    let member = app_as(Actor::Member);
    assert!(perms::channel_tabs(&member, C_TEXT).is_empty());
    let owner = app_as(Actor::Owner);
    assert_eq!(
        perms::channel_tabs(&owner, C_TEXT),
        vec![Overview, Perms, Invites]
    );
    // The channel's own overrides count: MANAGE_ROLES given on one channel only.
    let app = app_with(Actor::Moderator, manage_channels);
    assert_eq!(
        perms::channel_tabs(&app, C_OVERRIDE),
        vec![Overview, Perms, Invites]
    );
    // A thread, a DM or an unknown channel has no settings here.
    let mut app = app_as(Actor::Owner);
    let mut thread = channel(C_THREAD, 11, json!([]));
    thread["parent_id"] = json!(C_TEXT.0.to_string());
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        serde_json::from_value(thread).expect("thread"),
    ))));
    assert!(perms::channel_tabs(&app, C_THREAD).is_empty());
    assert!(perms::channel_tabs(&app, Snowflake(1_554_246_065_299_914_752)).is_empty());
    assert!(perms::channel_tabs(&app, Snowflake(42)).is_empty());
}

#[test]
fn can_manage_channels_and_threads_active() {
    let app = app_with(Actor::Moderator, Permissions::MANAGE_CHANNELS);
    assert!(perms::can_manage_channels(&app, GUILD));
    assert!(!perms::threads_active(&app, GUILD));
    let app = app_with(Actor::Moderator, Permissions::MANAGE_ROLES);
    assert!(!perms::can_manage_channels(&app, GUILD));
    assert!(perms::can_manage_channels(&app_as(Actor::Owner), GUILD));
    assert!(!perms::can_manage_channels(&app, Snowflake(42)));

    // Threads are on for a guild whose snapshot carries `threads`.
    let mut app = ready_app();
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        guild_snapshot(Actor::Owner, Permissions::empty(), true),
    ))));
    assert!(perms::threads_active(&app, GUILD));
}

#[test]
fn role_bulk_event_reorders_roles() {
    let mut app = app_as(Actor::Moderator);
    // Before: the moderator's role (position 2) is above Helpers (position 1).
    let event = gateway(ROLE_BULK, "GUILD_ROLE_UPDATE_BULK");
    // Swap them, as a reorder made in another client would.
    let GatewayEvent::GuildRoleUpdateBulk {
        guild_id,
        mut roles,
    } = event
    else {
        panic!("not a role bulk event");
    };
    assert_eq!(guild_id, GUILD);
    roles[0].position = 1;
    roles[1].position = 2;
    let untouched = guild_role(&app, ABOVE);
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildRoleUpdateBulk {
        guild_id,
        roles,
    }));
    let record = &app.guilds.by_id[&GUILD];
    assert_eq!(record.roles[&ACTOR_ROLE].position, 1);
    assert_eq!(record.roles[&ACTOR_ROLE].name, "Moderators");
    assert_eq!(record.roles[&BELOW].position, 2);
    assert_eq!(record.roles[&BELOW].name, "Helpers");
    // Roles the event leaves out stay.
    assert_eq!(record.roles[&ABOVE], untouched);
    assert_eq!(record.roles.len(), 7);
    // The hierarchy follows at once: Helpers is now above the moderator.
    assert!(perms::is_role_locked(&app, GUILD, &guild_role(&app, BELOW)));
    assert!(!perms::can_manage_target(&app, GUILD, T_BELOW));

    // A bulk event of a guild the client does not know changes nothing.
    let before = app.guilds.by_id[&GUILD].roles.clone();
    let mut other = frame(ROLE_BULK);
    other["guild_id"] = json!("42");
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("GUILD_ROLE_UPDATE_BULK", other).expect("event"),
    ));
    assert_eq!(app.guilds.by_id[&GUILD].roles, before);
    assert!(!app.guilds.by_id.contains_key(&Snowflake(42)));
}

#[test]
fn channel_bulk_event_moves_channels() {
    let mut app = ready_app();
    let known_last_message = app.channels.by_id[&GENERAL].last_message_id;
    assert!(known_last_message.is_some());
    let mut data = frame(CHANNEL_BULK);
    // An entry without `last_message_id` keeps the known one, as `CHANNEL_UPDATE` does.
    data["channels"][1]
        .as_object_mut()
        .expect("channel")
        .remove("last_message_id");
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("CHANNEL_UPDATE_BULK", data).expect("event"),
    ));
    let news = &app.channels.by_id[&NEWS];
    assert_eq!(news.name.as_deref(), Some("rules"));
    assert_eq!(news.position, Some(1));
    assert_eq!(news.parent_id, Some(LOBBY));
    let general = &app.channels.by_id[&GENERAL];
    assert_eq!(general.position, Some(2));
    assert_eq!(general.topic.as_deref(), Some("Renamed"));
    assert_eq!(general.permission_overwrites.len(), 1);
    assert_eq!(general.last_message_id, known_last_message);
    // A channel the client did not know is added, to the guild as well.
    let lounge = &app.channels.by_id[&LOUNGE];
    assert_eq!(lounge.parent_id, None);
    assert_eq!(lounge.position, Some(3));
    assert!(app.guilds.by_id[&READY_GUILD].channels.contains(&LOUNGE));
}

#[test]
fn guild_update_carries_new_fields() {
    let mut app = app_as(Actor::Moderator);
    let roles = app.guilds.by_id[&GUILD].roles.clone();
    let members = app.guilds.by_id[&GUILD].members.len();
    app.apply(CoreEvent::Gateway(gateway(
        GUILD_UPDATE_ADMIN,
        "GUILD_UPDATE",
    )));
    let record = &app.guilds.by_id[&GUILD];
    let guild = &record.guild;
    assert_eq!(guild.owner_id, OWNER);
    assert_eq!(
        guild.system_channel_flags,
        SystemChannelFlags::SUPPRESS_JOIN_NOTIFICATIONS
    );
    assert_eq!(
        guild.afk_channel_id,
        Some(Snowflake(1_533_494_601_422_221_316))
    );
    assert_eq!(guild.afk_timeout, 1800);
    assert_eq!(guild.verification_level, VerificationLevel::Low);
    assert_eq!(
        guild.explicit_content_filter,
        ExplicitContentFilter::AllMembers
    );
    assert_eq!(
        guild.default_message_notifications,
        MessageNotifications::AllMessages
    );
    assert_eq!(guild.features, vec!["INVITES_DISABLED", "VISITS_ENABLED"]);
    // Roles and members are not in the event: they stay.
    assert_eq!(record.roles, roles);
    assert_eq!(record.members.len(), members);
    // A change of owner is a change of who manages whom.
    let mut update = frame(GUILD_UPDATE_ADMIN);
    update["owner_id"] = json!(ME.0.to_string());
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("GUILD_UPDATE", update).expect("event"),
    ));
    assert!(perms::can_manage_target(&app, GUILD, T_ABOVE));
    assert!(perms::can_delete_guild(&app, GUILD));
}
