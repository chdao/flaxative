//! Presence, users and UI state (Foundation plan, Task 11), driven only through `App::apply`
//! and read back through the public state and selectors. Gateway payloads are the scrubbed
//! fixtures in `fixtures/gateway`.
//!
//! The guild reducers are Task 9, so the tests that need a guild put a `GuildRecord` built
//! from the `READY` fixture straight into `app.guilds.by_id`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use flaxative_core::selectors::members::{MemberGroup, MemberGroupKind, display_name, member_list};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, GuildRecord, SettingsTab, UserAction};
use fluxer_proto::{GatewayEvent, GuildMember, ReadyPayload, Role, Snowflake, UserStatus};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const PRESENCE_UPDATE: &str = include_str!("../../../fixtures/gateway/presence_update.json");
const MESSAGE_CREATE: &str = include_str!("../../../fixtures/gateway/message_create.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const MODERATORS: Snowflake = Snowflake(1_554_245_932_155_928_576);
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

/// The dispatch in a fixture frame (`{"op": 0, "t": ..., "d": ...}`).
fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

fn ready_payload() -> ReadyPayload {
    match dispatch(READY) {
        GatewayEvent::Ready(ready) => *ready,
        other => panic!("expected READY, got {other:?}"),
    }
}

fn gateway(app: &mut App, event: GatewayEvent) {
    let effects = app.apply(CoreEvent::Gateway(event));
    assert!(
        effects.iter().all(|effect| {
            // The presence of `READY` (Daily use 14, `tests/own_presence.rs`).
            matches!(effect, flaxative_core::Effect::SendGateway(frame)
                if frame.op == fluxer_proto::gateway::Opcode::PresenceUpdate)
                // The app badge (Desktop shell plan, Task 13, `tests/shell_badge.rs`).
                || matches!(effect, flaxative_core::Effect::Shell(
                    flaxative_core::shell::ShellCommand::SetBadge(_)
                ))
                // The camera backgrounds' list, asked at login (camera backgrounds plan,
                // Task 6, `tests/camera_backgrounds.rs`).
                || matches!(effect, flaxative_core::Effect::CameraFx(
                    flaxative_core::voice::camera::backgrounds::CameraFxCommand::List
                ))
        }),
        "unexpected effects: {effects:?}"
    );
}

/// Applies a user action. The effects are not this file's subject: with the messages domain
/// of Task 10 in the store, selecting a channel also fetches its first page.
fn user(app: &mut App, action: UserAction) {
    app.apply(CoreEvent::User(action));
}

/// An app logged in as the fixture user (charlie), before `READY`.
fn logged_in_app() -> App {
    let mut app = new_app();
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app
}

/// A logged-in app that has seen the `READY` fixture and holds its first guild the way
/// Task 9's reducer will store it.
fn ready_app() -> App {
    let mut app = logged_in_app();
    let ready = ready_payload();
    let data = ready.guilds[0].clone();
    gateway(&mut app, GatewayEvent::Ready(Box::new(ready)));
    app.guilds.by_id.insert(
        data.id,
        GuildRecord {
            guild: data.properties.expect("guild properties"),
            roles: data.roles.into_iter().map(|r| (r.id, r)).collect(),
            channels: data.channels.iter().map(|c| c.id).collect(),
            members: data.members.into_iter().map(|m| (m.user.id(), m)).collect(),
            member_count: data.member_count,
            unavailable: false,
        },
    );
    app
}

fn presence(user_id: Snowflake, username: &str, status: &str) -> GatewayEvent {
    GatewayEvent::from_dispatch(
        "PRESENCE_UPDATE",
        json!({
            "user": {"id": user_id.to_string(), "username": username, "discriminator": "0000"},
            "status": status,
            "guild_id": GUILD.to_string(),
        }),
    )
    .expect("presence update")
}

fn role(id: u64, name: &str, position: i32, hoist: bool, hoist_position: Option<i32>) -> Role {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "name": name,
        "position": position,
        "hoist": hoist,
        "hoist_position": hoist_position,
        "permissions": "0",
    }))
    .expect("role")
}

fn member(id: u64, username: &str, nick: Option<&str>, roles: &[Snowflake]) -> GuildMember {
    serde_json::from_value(json!({
        "user": {"id": id.to_string(), "username": username, "discriminator": "0000"},
        "nick": nick,
        "roles": roles.iter().map(Snowflake::to_string).collect::<Vec<_>>(),
        "joined_at": "2026-08-03T09:44:51.208Z",
    }))
    .expect("member")
}

/// One group as (kind, role name, [(user id, status)]).
type GroupSummary<'a> = (MemberGroupKind, Option<&'a str>, Vec<(u64, UserStatus)>);

fn summary(groups: &[MemberGroup]) -> Vec<GroupSummary<'_>> {
    groups
        .iter()
        .map(|group| {
            (
                group.kind,
                group.role.as_ref().map(|role| role.name.as_str()),
                group
                    .members
                    .iter()
                    .map(|(member, status)| (member.user.id().0, status.clone()))
                    .collect(),
            )
        })
        .collect()
}

#[test]
fn presence_update_changes_status() {
    let mut app = new_app();
    assert_eq!(app.presence.status(ADA), UserStatus::Offline);

    gateway(&mut app, dispatch(READY));
    assert_eq!(app.presence.status(ADA), UserStatus::Idle);
    assert_eq!(app.presence.status(RELAY), UserStatus::Offline);

    gateway(&mut app, dispatch(PRESENCE_UPDATE));
    assert_eq!(app.presence.status(ADA), UserStatus::Dnd);
    assert_eq!(app.presence.by_user.get(&ADA), Some(&UserStatus::Dnd));

    gateway(&mut app, presence(RELAY, "relay", "online"));
    assert_eq!(app.presence.status(RELAY), UserStatus::Online);

    gateway(&mut app, presence(ADA, "ada", "offline"));
    assert_eq!(app.presence.status(ADA), UserStatus::Offline);

    // A status this client does not know is kept, not dropped and not a panic.
    gateway(&mut app, presence(ADA, "ada", "streaming"));
    assert_eq!(
        app.presence.status(ADA),
        UserStatus::Unknown("streaming".to_owned())
    );
}

#[test]
fn ready_replaces_presences_of_the_previous_session() {
    let mut app = new_app();
    gateway(&mut app, presence(RELAY, "relay", "online"));
    gateway(&mut app, dispatch(READY));
    assert_eq!(app.presence.status(RELAY), UserStatus::Offline);
    assert_eq!(app.presence.status(ADA), UserStatus::Idle);
}

#[test]
fn users_are_learned_from_ready_presences_and_messages() {
    let mut app = new_app();
    assert!(app.users.by_id.is_empty());

    // An author seen before READY (a cached page, say) is already known.
    gateway(&mut app, dispatch(MESSAGE_CREATE));
    assert_eq!(app.users.by_id[&ADA].username, "ada");

    gateway(&mut app, dispatch(READY));
    assert_eq!(app.users.by_id[&CHARLIE].username, "charlie");
    assert_eq!(app.users.by_id[&ADA].global_name.as_deref(), Some("Ada L."));
    assert_eq!(app.users.by_id[&RELAY].username, "relay");

    // A presence update carries the user as it is now.
    let renamed = GatewayEvent::from_dispatch(
        "PRESENCE_UPDATE",
        json!({
            "user": {
                "id": RELAY.to_string(),
                "username": "relay",
                "discriminator": "0000",
                "global_name": "Relay Bot",
            },
            "status": "online",
        }),
    )
    .expect("presence update");
    gateway(&mut app, renamed);
    assert_eq!(
        app.users.by_id[&RELAY].global_name.as_deref(),
        Some("Relay Bot")
    );
}

#[test]
fn member_list_hoists_roles_then_online_offline() {
    let mut app = ready_app();

    // charlie is the logged-in user (shown online) and a Moderator; ada is idle without a
    // hoisted role; relay has no presence.
    assert_eq!(
        summary(&member_list(&app, GUILD)),
        vec![
            (
                MemberGroupKind::Role,
                Some("Moderators"),
                vec![(CHARLIE.0, UserStatus::Online)]
            ),
            (
                MemberGroupKind::Online,
                None,
                vec![(ADA.0, UserStatus::Idle)]
            ),
            (
                MemberGroupKind::Offline,
                None,
                vec![(RELAY.0, UserStatus::Offline)]
            ),
        ]
    );

    // More roles and members: a hoisted role above Moderators, one below it that a custom
    // hoist order moves to the top, and a role that is not hoisted.
    let (admins, helpers, plain) = (Snowflake(9_001), Snowflake(9_002), Snowflake(9_003));
    {
        let record = app.guilds.by_id.get_mut(&GUILD).expect("guild");
        record
            .roles
            .insert(admins, role(admins.0, "Admins", 5, true, None));
        record
            .roles
            .insert(helpers, role(helpers.0, "Helpers", 0, true, Some(9)));
        record
            .roles
            .insert(plain, role(plain.0, "Plain", 7, false, None));
        for m in [
            // In two hoisted roles: listed once, under the higher one.
            member(101, "zed", None, &[MODERATORS, admins]),
            // Offline members are not listed under their role.
            member(102, "omar", None, &[admins]),
            member(103, "hana", None, &[helpers]),
            // A role that is not hoisted, and one the guild does not have, group nothing.
            member(104, "Bea", Some("bea"), &[plain, Snowflake(404)]),
            member(105, "Yuri", Some("Aaron"), &[MODERATORS]),
        ] {
            record.members.insert(m.user.id(), m);
        }
    }
    for (id, name, status) in [
        (101, "zed", "online"),
        (103, "hana", "dnd"),
        (104, "Bea", "online"),
        (105, "Yuri", "idle"),
    ] {
        gateway(&mut app, presence(Snowflake(id), name, status));
    }
    gateway(&mut app, presence(ADA, "ada", "invisible"));

    assert_eq!(
        summary(&member_list(&app, GUILD)),
        vec![
            (
                MemberGroupKind::Role,
                Some("Helpers"),
                vec![(103, UserStatus::Dnd)]
            ),
            (
                MemberGroupKind::Role,
                Some("Admins"),
                vec![(101, UserStatus::Online)]
            ),
            (
                MemberGroupKind::Role,
                Some("Moderators"),
                // By display name, ignoring case: "Aaron" (Yuri's nick) before "charlie".
                vec![(105, UserStatus::Idle), (CHARLIE.0, UserStatus::Online)]
            ),
            (
                MemberGroupKind::Online,
                None,
                vec![(104, UserStatus::Online)]
            ),
            (
                MemberGroupKind::Offline,
                None,
                // "ada" (invisible counts as offline), "omar", "relay".
                vec![
                    (ADA.0, UserStatus::Invisible),
                    (102, UserStatus::Offline),
                    (RELAY.0, UserStatus::Offline)
                ]
            ),
        ]
    );

    // Unknown and unavailable guilds have no list.
    assert!(member_list(&app, Snowflake(1)).is_empty());
    app.guilds.by_id.get_mut(&GUILD).expect("guild").unavailable = true;
    assert!(member_list(&app, GUILD).is_empty());
}

#[test]
fn select_guild_restores_last_channel() {
    let mut app = ready_app();
    assert_eq!(app.ui.selected_guild, None);
    assert_eq!(app.ui.selected_channel, None);

    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, None);

    user(&mut app, UserAction::SelectChannel(GENERAL));
    user(&mut app, UserAction::SelectChannel(STAFF));
    assert_eq!(app.ui.selected_channel, Some(STAFF));

    // Over to the DMs and into one of them.
    user(&mut app, UserAction::SelectGuild(None));
    assert_eq!(app.ui.selected_guild, None);
    assert_eq!(app.ui.selected_channel, None);
    user(&mut app, UserAction::SelectChannel(DM));

    // Back in the guild, the channel that was open there is open again.
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, Some(STAFF));

    // And the same for the DM list.
    user(&mut app, UserAction::SelectGuild(None));
    assert_eq!(app.ui.selected_channel, Some(DM));

    // Selecting the guild that is already selected changes nothing.
    user(&mut app, UserAction::SelectGuild(None));
    assert_eq!(app.ui.selected_channel, Some(DM));
}

#[test]
fn deleted_channel_and_guild_are_deselected_and_forgotten() {
    let mut app = ready_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(STAFF));
    user(
        &mut app,
        UserAction::DraftChanged {
            channel_id: STAFF,
            text: "half a thought".to_owned(),
        },
    );

    let deleted = GatewayEvent::from_dispatch(
        "CHANNEL_DELETE",
        json!({"id": STAFF.to_string(), "type": 0, "guild_id": GUILD.to_string()}),
    )
    .expect("channel delete");
    gateway(&mut app, deleted);
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, None);
    assert!(app.ui.drafts.is_empty());
    user(&mut app, UserAction::SelectGuild(None));
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    assert_eq!(
        app.ui.selected_channel, None,
        "the deleted channel is not restored"
    );

    user(&mut app, UserAction::SelectChannel(GENERAL));

    // An outage keeps the selection: the guild comes back.
    gateway(
        &mut app,
        GatewayEvent::GuildDelete {
            id: GUILD,
            unavailable: true,
        },
    );
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, Some(GENERAL));

    // Leaving the guild drops it.
    gateway(
        &mut app,
        GatewayEvent::GuildDelete {
            id: GUILD,
            unavailable: false,
        },
    );
    assert_eq!(app.ui.selected_guild, None);
    assert_eq!(app.ui.selected_channel, None);
    assert!(!app.ui.last_channel_per_guild.contains_key(&Some(GUILD)));
}

#[test]
fn display_name_precedence() {
    let mut app = ready_app();

    // nick > global_name > username.
    assert_eq!(display_name(&app, ADA, Some(GUILD)), "ada");
    assert_eq!(display_name(&app, ADA, None), "Ada L.");
    assert_eq!(display_name(&app, RELAY, Some(GUILD)), "relay");
    assert_eq!(display_name(&app, RELAY, None), "relay");

    // A guild the user is not a member of, or one the client does not know, falls through.
    assert_eq!(display_name(&app, ADA, Some(Snowflake(1))), "Ada L.");

    // Empty strings are not names.
    {
        let record = app.guilds.by_id.get_mut(&GUILD).expect("guild");
        record.members.get_mut(&ADA).expect("ada").nick = Some(String::new());
    }
    assert_eq!(display_name(&app, ADA, Some(GUILD)), "Ada L.");
    app.users.by_id.get_mut(&ADA).expect("ada").global_name = Some(String::new());
    assert_eq!(display_name(&app, ADA, Some(GUILD)), "ada");

    // A member the user store has not seen is named from the member record.
    {
        let record = app.guilds.by_id.get_mut(&GUILD).expect("guild");
        record
            .members
            .insert(Snowflake(77), member(77, "ghost", None, &[]));
    }
    assert_eq!(display_name(&app, Snowflake(77), Some(GUILD)), "ghost");

    // Nothing known at all: a placeholder, never a panic.
    assert_eq!(
        display_name(&app, Snowflake(78), Some(GUILD)),
        "Unknown User"
    );
    assert_eq!(display_name(&app, Snowflake(78), None), "Unknown User");
}

#[test]
fn sidebar_width_clamped() {
    let mut app = new_app();
    assert_eq!(app.machine.ui.sidebar_width, 320);

    for (dragged, expected) in [
        (260, 260),
        (200, 200),
        (199, 200),
        (0, 200),
        (480, 480),
        (481, 480),
        (u16::MAX, 480),
    ] {
        user(&mut app, UserAction::SidebarResized(dragged));
        assert_eq!(
            app.machine.ui.sidebar_width, expected,
            "dragged to {dragged}"
        );
    }
}

#[test]
fn ui_defaults_and_toggles() {
    let mut app = new_app();
    assert!(app.ui.member_list_open);
    assert!(app.machine.ui.window_focused);
    assert_eq!(app.ui.settings, None);
    assert!(app.ui.drafts.is_empty());
    assert_eq!(app.ui.last_channel_per_guild, HashMap::new());

    user(&mut app, UserAction::ToggleMemberList);
    assert!(!app.ui.member_list_open);
    user(&mut app, UserAction::ToggleMemberList);
    assert!(app.ui.member_list_open);

    user(&mut app, UserAction::WindowFocus(false));
    assert!(!app.machine.ui.window_focused);
    user(&mut app, UserAction::WindowFocus(true));
    assert!(app.machine.ui.window_focused);
}

#[test]
fn settings_open_on_the_given_tab_or_the_last_one() {
    let mut app = new_app();

    user(&mut app, UserAction::OpenSettings(None));
    assert_eq!(app.ui.settings, Some(SettingsTab::MyProfile));

    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    assert_eq!(app.ui.settings, Some(SettingsTab::Appearance));

    user(&mut app, UserAction::CloseSettings);
    assert_eq!(app.ui.settings, None);

    user(&mut app, UserAction::OpenSettings(None));
    assert_eq!(app.ui.settings, Some(SettingsTab::Appearance));
}

#[test]
fn drafts_are_kept_per_channel_and_cleared_when_emptied_or_sent() {
    let mut app = new_app();
    let draft = |channel_id, text: &str| UserAction::DraftChanged {
        channel_id,
        text: text.to_owned(),
    };

    user(&mut app, draft(GENERAL, "hel"));
    user(&mut app, draft(GENERAL, "hello"));
    user(&mut app, draft(STAFF, "psst"));
    assert_eq!(app.ui.drafts[&GENERAL], "hello");
    assert_eq!(app.ui.drafts[&STAFF], "psst");

    user(&mut app, draft(STAFF, ""));
    assert!(!app.ui.drafts.contains_key(&STAFF));

    user(&mut app, UserAction::SendDraft(GENERAL));
    assert!(app.ui.drafts.is_empty());
}

#[test]
fn logging_out_forgets_the_account() {
    use flaxative_core::Auth;

    let mut app = ready_app();
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));

    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    user(
        &mut app,
        UserAction::DraftChanged {
            channel_id: GENERAL,
            text: "unsent".to_owned(),
        },
    );
    user(&mut app, UserAction::SidebarResized(400));
    user(&mut app, UserAction::ToggleMemberList);
    user(&mut app, UserAction::OpenSettings(None));
    assert!(!app.users.by_id.is_empty());
    assert!(!app.presence.by_user.is_empty());

    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(matches!(app.session.auth, Auth::LoggedOut { .. }));

    // Nothing of the account is left for the next one to see...
    assert!(app.users.by_id.is_empty());
    assert!(app.presence.by_user.is_empty());
    assert_eq!(app.ui.selected_guild, None);
    assert_eq!(app.ui.selected_channel, None);
    assert!(app.ui.last_channel_per_guild.is_empty());
    assert!(app.ui.drafts.is_empty());
    assert_eq!(app.ui.settings, None);
    // ...but the window layout is the machine's, not the account's.
    assert_eq!(app.machine.ui.sidebar_width, 400);
    assert!(!app.ui.member_list_open);
}

#[test]
fn guild_record_has_the_task_9_shape() {
    // Compile-time check that the record this task reads keeps the field names and types of
    // the Task 9 Interfaces block.
    let record: Option<GuildRecord> = None;
    if let Some(GuildRecord {
        guild: _,
        roles,
        channels,
        members,
        member_count,
        unavailable,
    }) = record
    {
        let _: BTreeMap<Snowflake, Role> = roles;
        let _: BTreeSet<Snowflake> = channels;
        let _: HashMap<Snowflake, GuildMember> = members;
        let _: u64 = member_count;
        let _: bool = unavailable;
    }
}

/// A Unicode `emoji_name` sent as a shortcode is shown as its emoji
/// (`normalizeCustomStatus`, `UnicodeEmojis.normalizeEmojiNameToSurrogate`, #546); a custom
/// emoji's name is left alone.
#[test]
fn custom_status_shortcode_becomes_its_emoji() {
    use flaxative_core::chat::EmojiRef;
    use flaxative_core::presence::CustomStatusView;
    use fluxer_proto::models::CustomStatus;

    let shown = |status: Value| {
        CustomStatusView::from(&CustomStatus::from_json(&status).expect("a custom status")).emoji
    };
    let unicode = |text: &str| Some(EmojiRef::Unicode(text.to_owned()));
    assert_eq!(shown(json!({"emoji_name": ":smile:"})), unicode("😄"));
    assert_eq!(shown(json!({"emoji_name": "smile"})), unicode("😄"));
    assert_eq!(
        shown(json!({"emoji_name": ":thumbsup::skin-tone-2:"})),
        unicode("👍🏼")
    );
    // Already the emoji, or no emoji's name: as sent.
    assert_eq!(shown(json!({"emoji_name": "😄"})), unicode("😄"));
    assert_eq!(
        shown(json!({"emoji_name": ":nope_not_an_emoji:"})),
        unicode(":nope_not_an_emoji:")
    );
    // A custom emoji keeps its name.
    assert_eq!(
        shown(json!({"emoji_id": "1554249999999999001", "emoji_name": "smile"})),
        Some(EmojiRef::Custom {
            id: Snowflake(1_554_249_999_999_999_001),
            name: "smile".to_owned(),
            animated: false,
        })
    );
}
