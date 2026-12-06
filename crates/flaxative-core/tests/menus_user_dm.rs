//! The user, member and DM menus (Daily use spec §3.2 (e)–(g), Daily use 18): the rows of
//! `AM/GuildMemberContextMenu.tsx`, `AM/UserContextMenu.tsx`, `AM/DMContextMenu.tsx` and
//! `AM/GroupDMContextMenu.tsx` (data `AM/items/DMMenuData.tsx`) that this client builds, in
//! order, with their conditions; "Mention" into the composer; "Report message" in the
//! message menu; "Invite to community"; pinning and closing a DM and opening one with a
//! blocked user.

use flaxative_core::chat::dms;
use flaxative_core::chat::{Confirm, MentionKind, MessageAction};
use flaxative_core::menus::{self, MenuItem, MenuItemId, MenuItemKind, MenuModel, UserMenuContext};
use flaxative_core::selectors::profile::user_tag;
use flaxative_core::selectors::{dm_name, message_actions};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, EffectId, FriendAction,
    FriendSurface, InviteAction, ReportAction, UserAction,
};
use fluxer_proto::models::{InviteMetadata, Relationship, UserProfileResponse};
use fluxer_proto::{
    Channel, GatewayEvent, GuildReadyData, LoginResponse, Message, ReadyPayload, Snowflake,
    UserPartial, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");
const GROUP_DM: &str = include_str!("../../../fixtures/rest/group_dm.json");
const INVITE_METADATA: &str = include_str!("../../../fixtures/rest/invite_metadata.json");

/// The logged-in user of the `READY` fixture, owner of its guild ("Forked").
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// A friend, member of the guild, with a DM.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// The bot of the `READY` fixture, member of the guild.
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
/// Incoming request.
const CY: Snowflake = Snowflake(1_554_240_000_000_000_011);
/// Outgoing request.
const DAN: Snowflake = Snowflake(1_554_240_000_000_000_012);
/// Blocked.
const EVE: Snowflake = Snowflake(1_554_240_000_000_000_013);
/// No relationship.
const ZED: Snowflake = Snowflake(1_554_240_000_000_000_014);
/// A system user.
const SYSTEM: Snowflake = Snowflake(1_554_240_000_000_000_015);
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// `#lounge` of the second guild, which the tests that need it add (owned by the user, Ada
/// in it).
const SECOND_GENERAL: Snowflake = Snowflake(1_554_247_000_000_000_001);
/// `#general` of the guild.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The DM with Ada of the `READY` fixture (pinned there).
const ADA_DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// The group DM of `group_dm.json` (the user owns it; Ada and Relay are in it).
const GROUP: Snowflake = Snowflake(1_554_246_065_299_914_760);
/// DMs the tests add, with the user of the same name.
const CY_DM: Snowflake = Snowflake(1_554_246_065_299_914_801);
const DAN_DM: Snowflake = Snowflake(1_554_246_065_299_914_802);
const EVE_DM: Snowflake = Snowflake(1_554_246_065_299_914_803);
const ZED_DM: Snowflake = Snowflake(1_554_246_065_299_914_804);
const RELAY_DM: Snowflake = Snowflake(1_554_246_065_299_914_805);
/// Message ids above everything in the fixtures.
const M1: Snowflake = Snowflake(1_554_260_000_000_000_001);
const M2: Snowflake = Snowflake(1_554_260_000_000_000_002);
const M3: Snowflake = Snowflake(1_554_260_000_000_000_003);
const M4: Snowflake = Snowflake(1_554_260_000_000_000_004);
const M5: Snowflake = Snowflake(1_554_260_000_000_000_005);
const LINK: &str = "https://fluxer.forked.io/invite/Xk3mQ9aB";

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn partial(id: Snowflake, username: &str) -> Value {
    json!({
        "id": id.to_string(),
        "username": username,
        "discriminator": "0042",
        "global_name": null,
        "avatar": null,
        "avatar_color": null,
        "flags": 0
    })
}

/// A relationship as the server sends it (`RelationshipResponse`,
/// `S/user/UserResponseSchemas.ts:492`).
fn relationship(id: Snowflake, kind: u8, username: &str) -> Value {
    let mut user = partial(id, username);
    if id == ADA {
        user["global_name"] = json!("Ada L.");
        user["discriminator"] = json!("0000");
    }
    json!({
        "id": id.to_string(),
        "type": kind,
        "user": user,
        "nickname": null,
        "share_voice_activity": false,
        "friend_shares_voice_activity": false
    })
}

/// A DM with `recipient` (`ChannelResponse` of type 1).
fn dm(id: Snowflake, recipient: Snowflake, username: &str) -> Channel {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "type": 1,
        "last_message_id": null,
        "recipients": [partial(recipient, username)],
    }))
    .expect("dm")
}

/// Logged in, `READY` in; Ada friend, Cy incoming, Dan outgoing, Eve blocked; a system user
/// and the group DM known.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    let list: Vec<Relationship> = serde_json::from_value(json!([
        relationship(ADA, 1, "ada"),
        relationship(CY, 3, "cy"),
        relationship(DAN, 4, "dan"),
        relationship(EVE, 2, "eve"),
    ]))
    .expect("relationships");
    app.apply(CoreEvent::Api(ApiResult::Relationships(list)));
    for (id, name) in [(ZED, "zed"), (CY, "cy"), (DAN, "dan"), (EVE, "eve")] {
        let partial: UserPartial = serde_json::from_value(partial(id, name)).expect("user");
        app.users.by_id.entry(id).or_insert(partial);
    }
    let mut system: UserPartial =
        serde_json::from_value(partial(SYSTEM, "Fluxer")).expect("system user");
    system.system = true;
    app.users.by_id.insert(SYSTEM, system);
    let group: Channel = serde_json::from_str(GROUP_DM).expect("group_dm fixture");
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        group,
    ))));
    for (id, recipient, name) in [
        (CY_DM, CY, "cy"),
        (DAN_DM, DAN, "dan"),
        (EVE_DM, EVE, "eve"),
        (ZED_DM, ZED, "zed"),
        (RELAY_DM, RELAY, "relay"),
    ] {
        app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
            dm(id, recipient, name),
        ))));
    }
    // `group_dm.json` and the DM above carry Relay without its bot flag.
    if let Some(relay) = app.users.by_id.get_mut(&RELAY) {
        relay.bot = true;
    }
    app
}

/// The second guild ("Second Guild", `guild_create.json`), owned by the user so they may
/// invite to it; Ada is a member.
fn add_second_guild(app: &mut App) {
    let frame: Value = serde_json::from_str(GUILD_CREATE).expect("guild_create fixture");
    let mut data = frame["d"].clone();
    data["properties"]["owner_id"] = json!(ME.to_string());
    let guild: GuildReadyData = serde_json::from_value(data).expect("guild create");
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        guild,
    ))));
}

/// A message by `author` in `channel`, with `extra` fields merged in, received over the
/// gateway.
fn receive(app: &mut App, id: Snowflake, channel: Snowflake, author: Snowflake, extra: Value) {
    let author_value = app
        .users
        .get(author)
        .map(|user| serde_json::to_value(user).expect("user"))
        .unwrap_or_else(|| partial(author, "someone"));
    let mut value = json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": author_value,
        "type": 0,
        "flags": 0,
        "content": "hello",
        "timestamp": "2026-11-12T10:00:00.000Z",
        "edited_timestamp": null,
        "pinned": false,
        "mention_everyone": false,
        "tts": false,
        "mentions": [],
        "mention_roles": [],
        "embeds": [],
        "attachments": [],
    });
    if channel == TEXT {
        value["guild_id"] = json!(GUILD.to_string());
    }
    if let (Some(base), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
        for (key, field) in extra {
            base.insert(key.clone(), field.clone());
        }
    }
    let message: Message = serde_json::from_value(value).expect("message");
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        message,
    ))));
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

/// The ids of the menu's rows, group by group, without the empty groups.
fn ids(menu: &MenuModel) -> Vec<Vec<String>> {
    menu.groups
        .iter()
        .filter(|group| !group.is_empty())
        .map(|group| {
            group
                .iter()
                .map(|item| item.id.as_str().to_owned())
                .collect()
        })
        .collect()
}

fn expected(groups: &[&[&str]]) -> Vec<Vec<String>> {
    groups
        .iter()
        .map(|group| group.iter().map(|id| (*id).to_owned()).collect())
        .collect()
}

fn item<'a>(menu: &'a MenuModel, id: &str) -> &'a MenuItem {
    menu.groups
        .iter()
        .flatten()
        .find(|item| item.id.as_str() == id)
        .unwrap_or_else(|| panic!("no {id} in {:?}", ids(menu)))
}

fn action(item: &MenuItem) -> &UserAction {
    match &item.kind {
        MenuItemKind::Action(action) => action,
        other => panic!("{} is not an action row: {other:?}", item.id.as_str()),
    }
}

fn in_guild(user_id: Snowflake) -> UserMenuContext {
    UserMenuContext {
        user_id,
        guild_id: Some(GUILD),
        channel_id: Some(TEXT),
        message: None,
    }
}

fn in_channel(user_id: Snowflake, channel_id: Snowflake) -> UserMenuContext {
    UserMenuContext {
        user_id,
        guild_id: None,
        channel_id: Some(channel_id),
        message: None,
    }
}

#[test]
fn user_menu_items() {
    let app = app();
    let table: Vec<(&str, UserMenuContext, Vec<Vec<String>>)> = vec![
        // In the guild (`GuildMemberContextMenu`): the user has the Moderators role.
        (
            "self in guild",
            in_guild(ME),
            // "Roles ▸" is checked below; with MANAGE_ROLES it is on every member's menu.
            expected(&[&["view-profile", "mention"], &["copy-user-id"]]),
        ),
        (
            "friend in guild",
            in_guild(ADA),
            expected(&[
                &[
                    "view-profile",
                    "mention",
                    "message",
                    "start-voice-call",
                    "add-note",
                    "change-friend-nickname",
                ],
                &["remove-friend"],
                &["block"],
                &["copy-user-id"],
            ]),
        ),
        (
            "incoming request, not a member",
            in_guild(CY),
            expected(&[
                &[
                    "view-profile",
                    "mention",
                    "message",
                    "start-voice-call",
                    "add-note",
                ],
                &[
                    "invite-to-community",
                    "accept-friend-request",
                    "ignore-friend-request",
                ],
                &["block"],
                &["copy-user-id"],
            ]),
        ),
        (
            "outgoing request",
            in_guild(DAN),
            expected(&[
                &[
                    "view-profile",
                    "mention",
                    "message",
                    "start-voice-call",
                    "add-note",
                ],
                &["invite-to-community", "friend-request-sent"],
                &["block"],
                &["copy-user-id"],
            ]),
        ),
        (
            "blocked",
            in_guild(EVE),
            expected(&[
                &[
                    "view-profile",
                    "mention",
                    "open-dm",
                    "start-voice-call",
                    "add-note",
                ],
                &["invite-to-community"],
                &["unblock"],
                &["copy-user-id"],
            ]),
        ),
        (
            "nobody, no DM yet",
            in_guild(Snowflake(1_554_240_000_000_000_099)),
            expected(&[
                &["view-profile", "mention", "message", "add-note"],
                &["invite-to-community", "add-friend"],
                &["block"],
                &["copy-user-id"],
            ]),
        ),
        (
            "bot member",
            in_guild(RELAY),
            expected(&[
                &["view-profile", "mention", "message", "add-note"],
                &["block"],
                &["copy-user-id"],
            ]),
        ),
        (
            "system user",
            in_guild(SYSTEM),
            expected(&[&["view-profile"], &["copy-user-id"]]),
        ),
        (
            "no channel: no mention",
            UserMenuContext {
                channel_id: None,
                ..in_guild(ADA)
            },
            expected(&[
                &[
                    "view-profile",
                    "message",
                    "start-voice-call",
                    "add-note",
                    "change-friend-nickname",
                ],
                &["remove-friend"],
                &["block"],
                &["copy-user-id"],
            ]),
        ),
        // In the DM with them (`UserContextMenu`'s DM menu).
        (
            "other in their DM",
            in_channel(ADA, ADA_DM),
            expected(&[
                &[
                    "view-profile",
                    "start-voice-call",
                    "add-note",
                    "change-friend-nickname",
                    "close-dm",
                ],
                &["remove-friend"],
                &["block"],
                &["copy-user-id"],
            ]),
        ),
        (
            "self in a DM",
            in_channel(ME, ADA_DM),
            expected(&[&["view-profile", "close-dm"], &["copy-user-id"]]),
        ),
        // In a group DM the user owns.
        (
            "member of my group",
            in_channel(ADA, GROUP),
            expected(&[
                &[
                    "view-profile",
                    "mention",
                    "message",
                    "start-voice-call",
                    "add-note",
                    "change-friend-nickname",
                ],
                &["remove-from-group"],
                &["remove-friend"],
                &["block"],
                &["copy-user-id"],
            ]),
        ),
        (
            "self in my group",
            in_channel(ME, GROUP),
            expected(&[&["view-profile", "mention"], &["copy-user-id"]]),
        ),
        // Anywhere else (no channel, no guild).
        (
            "stranger elsewhere",
            UserMenuContext {
                user_id: ZED,
                guild_id: None,
                channel_id: None,
                message: None,
            },
            expected(&[
                &["view-profile", "message", "start-voice-call", "add-note"],
                &["invite-to-community", "add-friend"],
                &["block"],
                &["copy-user-id"],
            ]),
        ),
    ];
    for (name, context, want) in table {
        let menu = menus::user(&app, context);
        assert_eq!(daily_use_ids(&menu), want, "{name}");
    }
}

/// [`ids`] without the administration rows of Server administration 20, "Roles ▸" included
/// (with MANAGE_ROLES it is on every member's menu): the user owns the guild, so has them
/// all; `menus_admin.rs` tests them.
fn daily_use_ids(menu: &MenuModel) -> Vec<Vec<String>> {
    ids(menu)
        .into_iter()
        .map(|group| {
            group
                .into_iter()
                .filter(|id| {
                    !MenuItemId::ADMIN_ROWS
                        .iter()
                        .any(|admin| admin.as_str() == id)
                })
                .collect::<Vec<_>>()
        })
        .filter(|group| !group.is_empty())
        .collect()
}

#[test]
fn user_menu_labels_and_actions() {
    let mut app = app();
    app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    app.apply(user(UserAction::SelectChannel(TEXT)));
    receive(&mut app, M1, TEXT, ADA, json!({}));
    let menu = menus::user(
        &app,
        UserMenuContext {
            message: Some((TEXT, M1)),
            ..in_guild(ADA)
        },
    );
    assert_eq!(
        ids(&menu)[2],
        ["report-message", "block"],
        "Report message leads the danger group"
    );
    let labels: Vec<(&str, &str, bool)> = menu
        .groups
        .iter()
        .flatten()
        .map(|item| (item.id.as_str(), item.label.as_str(), item.danger))
        .collect();
    assert_eq!(
        labels,
        [
            ("view-profile", "View profile", false),
            ("mention", "Mention", false),
            ("message", "Message", false),
            ("start-voice-call", "Start voice call", false),
            ("add-note", "Add note", false),
            ("change-friend-nickname", "Change friend nickname", false),
            // The administration rows of Server administration 20: the user owns the guild.
            ("change-nickname", "Change nickname", false),
            ("remove-friend", "Remove friend", false),
            ("report-message", "Report message", true),
            ("block", "Block", true),
            ("transfer-ownership", "Transfer ownership", true),
            ("timeout-member", "Timeout", true),
            ("kick-member", "Kick member", true),
            ("ban-member", "Ban member", true),
            ("roles", "Roles", false),
            ("copy-user-id", "Copy user ID", false),
        ]
    );
    assert!(matches!(
        action(item(&menu, "view-profile")),
        UserAction::OpenProfileModal { user_id, guild_id: Some(GUILD), .. } if *user_id == ADA
    ));
    assert!(matches!(
        action(item(&menu, "add-note")),
        UserAction::AddNote { user_id } if *user_id == ADA
    ));
    assert!(matches!(
        action(item(&menu, "mention")),
        UserAction::MentionUser { user_id, .. } if *user_id == ADA
    ));
    assert!(matches!(
        action(item(&menu, "message")),
        UserAction::MessageUser { user_id, confirmed: false } if *user_id == ADA
    ));
    assert!(matches!(
        action(item(&menu, "start-voice-call")),
        UserAction::StartCall(channel) if *channel == ADA_DM
    ));
    assert!(matches!(
        action(item(&menu, "remove-friend")),
        UserAction::Friend {
            action: FriendAction::Remove(user_id),
            surface: FriendSurface::Menu,
            confirmed: false,
        } if *user_id == ADA
    ));
    assert!(matches!(
        action(item(&menu, "block")),
        UserAction::Friend {
            action: FriendAction::Block(user_id),
            surface: FriendSurface::Menu,
            confirmed: false,
        } if *user_id == ADA
    ));
    assert!(matches!(
        action(item(&menu, "report-message")),
        UserAction::Report(ReportAction::Open { channel_id, message_id })
            if *channel_id == TEXT && *message_id == M1
    ));
    assert!(matches!(
        action(item(&menu, "copy-user-id")),
        UserAction::CopyId(flaxative_core::IdKind::User, id) if *id == ADA
    ));
    // The friend nickname row carries the nickname to start from; the UI opens its modal.
    assert!(matches!(
        action(item(&menu, "change-friend-nickname")),
        UserAction::Friend {
            action: FriendAction::SetNickname(user_id, None),
            surface: FriendSurface::Menu,
            ..
        } if *user_id == ADA
    ));

    // The request rows of the other relationships.
    let cy = menus::user(&app, in_guild(CY));
    assert_eq!(
        item(&cy, "accept-friend-request").label,
        "Accept friend request"
    );
    assert_eq!(
        item(&cy, "ignore-friend-request").label,
        "Ignore friend request"
    );
    assert!(matches!(
        action(item(&cy, "ignore-friend-request")),
        UserAction::Friend {
            action: FriendAction::Ignore(user_id),
            surface: FriendSurface::Menu,
            confirmed: false,
        } if *user_id == CY
    ));
    let dan = menus::user(&app, in_guild(DAN));
    let sent = item(&dan, "friend-request-sent");
    assert_eq!(sent.label, "Friend request sent");
    assert!(matches!(sent.kind, MenuItemKind::Disabled));
    let eve = menus::user(&app, in_guild(EVE));
    assert_eq!(item(&eve, "open-dm").label, "Open DM");
    let unblock = item(&eve, "unblock");
    assert_eq!((unblock.label.as_str(), unblock.danger), ("Unblock", false));
    let zed = menus::user(
        &app,
        UserMenuContext {
            user_id: ZED,
            guild_id: None,
            channel_id: None,
            message: None,
        },
    );
    assert_eq!(item(&zed, "add-friend").label, "Add friend");
    assert!(matches!(
        action(item(&zed, "add-friend")),
        UserAction::Friend { action: FriendAction::Send(user_id), .. } if *user_id == ZED
    ));

    // Roles: the owner has MANAGE_ROLES, so every role as a checkbox (Server
    // administration 20, #640; the read-only list is tested in `menus_admin.rs`), the
    // user's own one ticked.
    let me = menus::user(&app, in_guild(ME));
    let roles = item(&me, "roles");
    assert_eq!(roles.label, "Roles");
    match &roles.kind {
        MenuItemKind::Submenu { items, on_press } => {
            assert!(on_press.is_none());
            let moderators = items
                .iter()
                .find(|role| role.label == "Moderators")
                .expect("the Moderators role");
            assert!(matches!(
                moderators.kind,
                MenuItemKind::Toggle { checked: true, .. }
            ));
        }
        other => panic!("roles is not a submenu: {other:?}"),
    }

    // The group owner's row.
    let group = menus::user(&app, in_channel(ADA, GROUP));
    let remove = item(&group, "remove-from-group");
    assert_eq!(
        (remove.label.as_str(), remove.danger),
        ("Remove from group", true)
    );
    assert!(matches!(
        action(remove),
        UserAction::RemoveRecipient { channel_id, user_id } if *channel_id == GROUP && *user_id == ADA
    ));
}

#[test]
fn start_voice_call_hidden_during_a_call_with_them() {
    let mut app = app();
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/voice_call_create.json"
    ))
    .expect("voice_call_create fixture");
    let mut data = frame["d"].clone();
    data["channel_id"] = json!(ADA_DM.to_string());
    let event = GatewayEvent::from_dispatch("CALL_CREATE", data).expect("call create");
    app.apply(CoreEvent::Gateway(event));
    let menu = menus::user(&app, in_guild(ADA));
    assert!(!ids(&menu)[0].contains(&"start-voice-call".to_owned()));
    let dm = menus::dm(&app, ADA_DM);
    assert!(!ids(&dm).iter().flatten().any(|id| id == "voice-call"));
}

#[test]
fn dm_menu_items() {
    let mut app = app();
    // A message from Ada makes the DM unread.
    receive(&mut app, M1, ADA_DM, ADA, json!({}));
    let menu = menus::dm(&app, ADA_DM);
    assert_eq!(
        ids(&menu),
        expected(&[
            &["mark-read"],
            &[
                "view-profile",
                "voice-call",
                "add-note",
                "change-friend-nickname"
            ],
            &["unpin-dm"],
            &["remove-friend", "block"],
            &["close-dm"],
            &["copy-user-id", "copy-channel-id"],
            &["mute"],
        ])
    );
    let labels: Vec<(&str, &str, bool)> = menu
        .groups
        .iter()
        .flatten()
        .map(|item| (item.id.as_str(), item.label.as_str(), item.danger))
        .collect();
    assert_eq!(
        labels,
        [
            ("mark-read", "Mark as read", false),
            ("view-profile", "View profile", false),
            ("voice-call", "Voice call", false),
            ("add-note", "Add note", false),
            ("change-friend-nickname", "Change friend nickname", false),
            ("unpin-dm", "Unpin DM", false),
            ("remove-friend", "Remove friend", true),
            ("block", "Block", true),
            ("close-dm", "Close DM", true),
            ("copy-user-id", "Copy user ID", false),
            ("copy-channel-id", "Copy channel ID", false),
            ("mute", "Mute @Ada L.", false),
        ]
    );
    assert!(matches!(
        action(item(&menu, "mark-read")),
        UserAction::MarkRead(channel) if *channel == ADA_DM
    ));
    assert!(matches!(
        action(item(&menu, "voice-call")),
        UserAction::StartCall(channel) if *channel == ADA_DM
    ));
    assert!(matches!(
        action(item(&menu, "unpin-dm")),
        UserAction::PinDm { channel_id, pin: false } if *channel_id == ADA_DM
    ));
    assert!(matches!(
        action(item(&menu, "close-dm")),
        UserAction::CloseDm { channel_id, confirmed: false } if *channel_id == ADA_DM
    ));
    assert!(matches!(
        action(item(&menu, "copy-channel-id")),
        UserAction::CopyId(flaxative_core::IdKind::Channel, id) if *id == ADA_DM
    ));
    match &item(&menu, "mute").kind {
        MenuItemKind::Submenu { items, on_press } => {
            assert_eq!(items.len(), 9);
            assert!(on_press.is_some());
        }
        other => panic!("mute is not a submenu: {other:?}"),
    }

    // The relationship group by relationship (`DMMenuData.tsx:560-620`).
    let table: [(Snowflake, &[&str]); 5] = [
        (
            CY_DM,
            &["invite-to-community", "accept-friend-request", "block"],
        ),
        (DAN_DM, &["invite-to-community", "block"]),
        (EVE_DM, &["invite-to-community", "unblock"]),
        (ZED_DM, &["invite-to-community", "add-friend", "block"]),
        (RELAY_DM, &[]),
    ];
    for (channel, want) in table {
        let menu = menus::dm(&app, channel);
        let groups = ids(&menu);
        let found = groups
            .iter()
            .find(|group| group.iter().any(|id| id == "block" || id == "unblock"))
            .cloned()
            .unwrap_or_default();
        assert_eq!(found, want, "{channel:?}");
        assert_eq!(item(&menu, "pin-dm").label, "Pin DM");
    }
    // A bot: no call, no relationship rows.
    let relay = menus::dm(&app, RELAY_DM);
    assert_eq!(
        ids(&relay)[0],
        ["view-profile", "add-note"],
        "{:?}",
        ids(&relay)
    );

    // A muted DM: "Unmute @…".
    app.apply(user(UserAction::Mute(
        flaxative_core::MuteTarget::Dm(ADA_DM),
        flaxative_core::MuteDuration::Forever,
    )));
    let menu = menus::dm(&app, ADA_DM);
    assert_eq!(item(&menu, "unmute").label, "Unmute @Ada L.");

    // Not a DM: nothing.
    assert!(menus::dm(&app, TEXT).is_empty());
}

#[test]
fn group_dm_menu_items() {
    let app = app();
    let menu = menus::dm(&app, GROUP);
    assert_eq!(
        ids(&menu),
        expected(&[
            &["pin-group-dm"],
            &["leave-group"],
            &["copy-channel-id"],
            &["mute"]
        ])
    );
    let channel = &app.channels.by_id[&GROUP];
    let name = dm_name(&app, channel);
    assert_eq!(item(&menu, "mute").label, format!("Mute {name}"));
    assert_eq!(item(&menu, "pin-group-dm").label, "Pin group DM");
    let leave = item(&menu, "leave-group");
    assert_eq!((leave.label.as_str(), leave.danger), ("Leave group", true));
    assert!(matches!(
        action(leave),
        UserAction::LeaveGroup { channel_id, silent: false, confirmed: false } if *channel_id == GROUP
    ));
}

#[test]
fn pin_dm_round_trip() {
    let mut app = app();
    assert!(dms::is_pinned(&app, ADA_DM), "pinned in READY");
    let effects = app.apply(user(UserAction::PinDm {
        channel_id: ADA_DM,
        pin: false,
    }));
    assert!(matches!(
        requests(&effects).as_slice(),
        [(_, ApiRequest::PinDm { channel_id, pin: false })] if *channel_id == ADA_DM
    ));
    app.apply(CoreEvent::Api(ApiResult::DmPinned {
        channel_id: ADA_DM,
        pinned: false,
    }));
    assert!(!dms::is_pinned(&app, ADA_DM));
    assert_eq!(app.chat.dms.toast.as_deref(), Some("Unpinned DM"));
    assert_eq!(item(&menus::dm(&app, ADA_DM), "pin-dm").label, "Pin DM");

    let effects = app.apply(user(UserAction::PinDm {
        channel_id: GROUP,
        pin: true,
    }));
    let (id, _) = requests(&effects)[0].clone();
    app.apply(CoreEvent::EffectFailed {
        id,
        error: flaxative_core::CoreError::Network("offline".to_owned()),
    });
    assert!(!dms::is_pinned(&app, GROUP));
    let error = app.chat.dms.pin_error.clone().expect("the error modal");
    assert_eq!(error.title, "Something went wrong");
    assert_eq!(error.message, "Failed to pin group DM");
    app.apply(user(UserAction::CloseConfirm));
    assert!(app.chat.dms.pin_error.is_none());
    app.apply(user(UserAction::PinDm {
        channel_id: GROUP,
        pin: true,
    }));
    app.apply(CoreEvent::Api(ApiResult::DmPinned {
        channel_id: GROUP,
        pinned: true,
    }));
    assert!(dms::is_pinned(&app, GROUP));
    assert_eq!(app.chat.dms.toast.as_deref(), Some("Pinned group DM"));
    assert_eq!(
        item(&menus::dm(&app, GROUP), "unpin-group-dm").label,
        "Unpin group DM"
    );
}

#[test]
fn mention_inserts_span() {
    let mut app = app();
    app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    app.apply(user(UserAction::SelectChannel(TEXT)));
    let ada = app.users.get(ADA).expect("ada").clone();
    let tag = format!("@{}", user_tag(&ada, app.session.unique_usernames));

    // Into an empty composer: no leading space.
    app.apply(user(UserAction::MentionUser {
        user_id: ADA,
        channel_id: None,
    }));
    let draft = &app.chat.composer.by_channel[&TEXT];
    assert_eq!(draft.text, tag);
    assert_eq!(draft.cursor, tag.len());
    assert_eq!(draft.mentions.len(), 1);
    assert_eq!(
        (draft.mentions[0].start, draft.mentions[0].end),
        (0, tag.len())
    );
    assert_eq!(draft.mentions[0].kind, MentionKind::User(ADA));

    // After text: a space first, appended at the end (`useTextareaExpressionHandlers.ts:121`).
    app.apply(user(UserAction::ComposerEdited {
        channel_id: TEXT,
        text: "hi there".to_owned(),
        cursor: 2,
    }));
    app.apply(user(UserAction::MentionUser {
        user_id: ADA,
        channel_id: None,
    }));
    let draft = &app.chat.composer.by_channel[&TEXT];
    assert_eq!(draft.text, format!("hi there {tag}"));
    let start = "hi there ".len();
    assert_eq!(draft.mentions.len(), 1);
    assert_eq!(
        (draft.mentions[0].start, draft.mentions[0].end),
        (start, start + tag.len())
    );
    assert_eq!(draft.cursor, draft.text.len());

    // After a space: none added.
    app.apply(user(UserAction::ComposerEdited {
        channel_id: TEXT,
        text: "yo ".to_owned(),
        cursor: 3,
    }));
    app.apply(user(UserAction::MentionUser {
        user_id: ADA,
        channel_id: None,
    }));
    assert_eq!(
        app.chat.composer.by_channel[&TEXT].text,
        format!("yo {tag}")
    );

    // An unknown user: nothing.
    let before = app.chat.composer.by_channel[&TEXT].text.clone();
    app.apply(user(UserAction::MentionUser {
        user_id: Snowflake(42),
        channel_id: None,
    }));
    assert_eq!(app.chat.composer.by_channel[&TEXT].text, before);

    // A composer named by the action (the thread side panel's, #621): its draft, not the
    // selected channel's.
    app.apply(user(UserAction::MentionUser {
        user_id: ADA,
        channel_id: Some(SECOND_GENERAL),
    }));
    assert_eq!(app.chat.composer.by_channel[&SECOND_GENERAL].text, tag);
    assert_eq!(app.chat.composer.by_channel[&TEXT].text, before);
}

#[test]
fn report_only_for_eligible_messages() {
    let mut app = app();
    app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    app.apply(user(UserAction::SelectChannel(TEXT)));
    // Ada's message; the user's own; a system user's; a join message; a crosspost whose
    // source was deleted (`IS_CROSSPOST | SOURCE_MESSAGE_DELETED`).
    receive(&mut app, M1, TEXT, ADA, json!({}));
    receive(&mut app, M2, TEXT, ME, json!({}));
    receive(&mut app, M3, TEXT, SYSTEM, json!({}));
    receive(&mut app, M4, TEXT, ADA, json!({"type": 7}));
    receive(&mut app, M5, TEXT, ADA, json!({"flags": 2 | 8}));
    let eligible = [
        (M1, ADA, true),
        (M2, ME, false),
        (M3, SYSTEM, false),
        (M4, ADA, false),
        (M5, ADA, false),
    ];
    for (message, author, want) in eligible {
        assert_eq!(
            flaxative_core::chat::can_report_message(&app, TEXT, message),
            want,
            "{message:?}"
        );
        let model = message_actions(&app, TEXT, message, false);
        let reported = model
            .menu
            .iter()
            .flat_map(|group| &group.items)
            .any(|item| item.action == MessageAction::ReportMessage);
        assert_eq!(reported, want, "message menu of {message:?}");
        let menu = menus::user(
            &app,
            UserMenuContext {
                user_id: author,
                message: Some((TEXT, message)),
                ..in_guild(author)
            },
        );
        let in_user_menu = menu
            .groups
            .iter()
            .flatten()
            .any(|item| item.id.as_str() == "report-message");
        assert_eq!(in_user_menu, want, "user menu of {message:?}");
    }
    // Last of the danger group, after Delete; drawn in red.
    let model = message_actions(&app, TEXT, M1, false);
    let danger = model
        .menu
        .iter()
        .find(|group| {
            group
                .items
                .iter()
                .any(|item| item.action == MessageAction::Delete)
        })
        .expect("danger group");
    let last = danger.items.last().expect("an item");
    assert_eq!(last.action, MessageAction::ReportMessage);
    assert!(last.danger && last.enabled);
    assert!(MessageAction::ReportMessage.is_danger());
}

#[test]
fn invite_to_community_lists_other_guilds() {
    let mut app = app();
    add_second_guild(&mut app);
    let submenu = |app: &App, user_id: Snowflake| -> Option<Vec<(String, UserAction)>> {
        let menu = menus::user(
            app,
            UserMenuContext {
                user_id,
                guild_id: None,
                channel_id: None,
                message: None,
            },
        );
        let row = menu
            .groups
            .iter()
            .flatten()
            .find(|item| item.id.as_str() == "invite-to-community")?;
        assert_eq!(row.label, "Invite to community");
        match &row.kind {
            MenuItemKind::Submenu { items, on_press } => {
                assert!(on_press.is_none());
                Some(
                    items
                        .iter()
                        .map(|item| (item.label.clone(), action(item).clone()))
                        .collect(),
                )
            }
            other => panic!("not a submenu: {other:?}"),
        }
    };
    // Cy is in neither guild: both, by name.
    let rows = submenu(&app, CY).expect("the submenu");
    let names: Vec<&str> = rows.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["Forked", "Second Guild"]);
    assert!(matches!(
        &rows[1].1,
        UserAction::Invite(InviteAction::ToCommunity { channel_id, user_id })
            if *channel_id == SECOND_GENERAL && *user_id == CY
    ));
    // Ada is a member of both: no submenu.
    assert!(submenu(&app, ADA).is_none());
    // A bot gets none.
    assert!(submenu(&app, RELAY).is_none());
    // Cy's profile says they share "Forked": only the other one.
    let profile: UserProfileResponse = serde_json::from_value(json!({
        "user": partial(CY, "cy"),
        "user_profile": {},
        "mutual_guilds": [{"id": GUILD.to_string(), "nick": null}],
    }))
    .expect("profile");
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: CY,
        guild_id: None,
        profile: Box::new(profile),
    }));
    let rows = submenu(&app, CY).expect("the submenu");
    let names: Vec<&str> = rows.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["Second Guild"]);

    // Sending: an invite is created, the link goes to the DM, and a toast says so.
    let effects = app.apply(user(rows[0].1.clone()));
    let created: Vec<Snowflake> = requests(&effects)
        .into_iter()
        .filter_map(|(_, req)| match req {
            ApiRequest::CreateChannelInvite { channel_id, .. } => Some(channel_id),
            _ => None,
        })
        .collect();
    assert_eq!(created, [SECOND_GENERAL]);
    // A second click while it is on its way does nothing.
    assert!(requests(&app.apply(user(rows[0].1.clone()))).is_empty());
    let metadata: InviteMetadata =
        serde_json::from_str(INVITE_METADATA).expect("invite_metadata fixture");
    let effects = app.apply(CoreEvent::Api(ApiResult::InviteCreated {
        channel_id: SECOND_GENERAL,
        invite: Box::new(metadata),
    }));
    let sent: Vec<(Snowflake, String, String)> = requests(&effects)
        .into_iter()
        .filter_map(|(_, req)| match req {
            ApiRequest::SendMessage {
                channel_id,
                content,
                nonce,
            } => Some((channel_id, content, nonce)),
            _ => None,
        })
        .collect();
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!((sent[0].0, sent[0].1.as_str()), (CY_DM, LINK));
    // The invite modal was not opened.
    assert!(app.invites.create.is_none());
    let mut echo: Message = serde_json::from_value(json!({
        "id": M1.to_string(),
        "channel_id": CY_DM.to_string(),
        "author": partial(ME, "charlie"),
        "type": 0,
        "flags": 0,
        "content": LINK,
        "timestamp": "2026-11-12T10:00:00.000Z",
        "edited_timestamp": null,
        "pinned": false,
        "mention_everyone": false,
        "tts": false,
        "mentions": [],
        "mention_roles": [],
        "embeds": [],
        "attachments": [],
    }))
    .expect("message");
    echo.nonce = Some(sent[0].2.clone());
    let toasts = app.invites.toasts;
    app.apply(CoreEvent::Api(ApiResult::Sent {
        nonce: sent[0].2.clone(),
        message: Box::new(echo),
    }));
    assert_eq!(
        app.invites.toast.as_deref(),
        Some("Invite sent for Second Guild")
    );
    // One toast put up, which the screen shows (#1552).
    assert_eq!(app.invites.toasts, toasts + 1);

    // Without a DM, the DM is opened first.
    let effects = app.apply(user(UserAction::Invite(InviteAction::ToCommunity {
        channel_id: TEXT,
        user_id: SYSTEM,
    })));
    assert_eq!(requests(&effects).len(), 1);
    let metadata: InviteMetadata =
        serde_json::from_str(INVITE_METADATA).expect("invite_metadata fixture");
    let effects = app.apply(CoreEvent::Api(ApiResult::InviteCreated {
        channel_id: TEXT,
        invite: Box::new(metadata),
    }));
    assert!(matches!(
        requests(&effects).as_slice(),
        [(_, ApiRequest::OpenDm { recipient_id })] if *recipient_id == SYSTEM
    ));
    let opened = dm(Snowflake(1_554_246_065_299_914_899), SYSTEM, "Fluxer");
    let effects = app.apply(CoreEvent::Api(ApiResult::DmOpened(Box::new(
        opened.clone(),
    ))));
    assert!(matches!(
        requests(&effects).as_slice(),
        [(_, ApiRequest::SendMessage { channel_id, content, .. })]
            if *channel_id == opened.id && content == LINK
    ));
    assert_ne!(app.ui.selected_channel, Some(opened.id));
}

#[test]
fn close_dm_confirms_without_shift_bypass() {
    let mut app = app();
    app.apply(user(UserAction::SelectGuild(None)));
    app.apply(user(UserAction::SelectChannel(ADA_DM)));

    // From the menu: it asks first, and the row never carries `confirmed`.
    let row = item(&menus::dm(&app, ADA_DM), "close-dm").clone();
    let effects = app.apply(user(action(&row).clone()));
    assert!(requests(&effects).is_empty());
    let confirm = app.chat.confirm.clone().expect("the confirm");
    assert_eq!(confirm, Confirm::CloseDm { channel_id: ADA_DM });
    let text = dms::confirm_text(&app, &confirm).expect("texts");
    assert_eq!(text.title, "Close DM");
    assert_eq!(
        text.body,
        "Close your DM with Ada L.? You can reopen it anytime."
    );
    assert_eq!(text.confirm, "Close DM");
    assert_eq!(text.cancel, "Cancel");
    assert!(text.danger);
    assert!(text.switch.is_none());

    // Cancel.
    app.apply(user(UserAction::CloseConfirm));
    assert!(app.chat.confirm.is_none());
    assert!(app.channels.by_id.contains_key(&ADA_DM));

    // Accept: the action again, confirmed.
    app.apply(user(action(&row).clone()));
    let accept = dms::confirm_accept(app.chat.confirm.as_ref().expect("the confirm"))
        .expect("the accepting action");
    assert!(matches!(
        accept,
        UserAction::CloseDm { channel_id, confirmed: true } if channel_id == ADA_DM
    ));
    let effects = app.apply(user(accept));
    assert!(matches!(
        requests(&effects).as_slice(),
        [(_, ApiRequest::CloseChannel { channel_id })] if *channel_id == ADA_DM
    ));
    assert!(app.chat.confirm.is_none());
    let toasts = app.chat.dms.toasts;
    app.apply(CoreEvent::Api(ApiResult::ChannelClosed {
        channel_id: ADA_DM,
    }));
    assert!(!app.channels.by_id.contains_key(&ADA_DM));
    assert_eq!(app.chat.dms.toast.as_deref(), Some("DM closed"));
    // One toast put up, which the screen shows (#1552).
    assert_eq!(app.chat.dms.toasts, toasts + 1);
}

#[test]
fn message_blocked_user_confirms_without_shift_bypass() {
    let mut app = app();
    let effects = app.apply(user(UserAction::MessageUser {
        user_id: EVE,
        confirmed: false,
    }));
    assert!(requests(&effects).is_empty(), "{effects:?}");
    let confirm = app.chat.confirm.clone().expect("the confirm");
    assert_eq!(confirm, Confirm::OpenBlockedDm { user_id: EVE });
    let text = dms::confirm_text(&app, &confirm).expect("texts");
    assert_eq!(text.title, "Open DM");
    assert_eq!(
        text.body,
        "You blocked eve. You won't be able to send messages unless you unblock them."
    );
    assert_eq!(text.confirm, "Open DM");
    assert!(!text.danger);
    let accept = dms::confirm_accept(&confirm).expect("the accepting action");
    app.apply(user(accept));
    assert!(app.chat.confirm.is_none());
    // Eve's DM exists: it is selected.
    assert_eq!(app.ui.selected_channel, Some(EVE_DM));

    // Not blocked: no confirm.
    app.apply(user(UserAction::MessageUser {
        user_id: ZED,
        confirmed: false,
    }));
    assert!(app.chat.confirm.is_none());
    assert_eq!(app.ui.selected_channel, Some(ZED_DM));
}
