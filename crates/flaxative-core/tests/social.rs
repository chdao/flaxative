//! Relationships and blocking (Daily use spec §3.5, Daily use 15): the friend actions and
//! which of them ask first on which surface, adding a friend by tag, the error strings, the
//! answers, the DM welcome buttons, leaving a group, the blocked users and friend
//! nicknames.

use flaxative_core::chat::{Confirm, RelationshipConfirm};
use flaxative_core::selectors::members::display_name;
use flaxative_core::selectors::{DmWelcome, dm_name, dm_welcome};
use flaxative_core::social::{
    self, AddFriendStatus, ConfirmRule, FriendButtonKind, RelationshipError,
};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    FriendAction, FriendSurface, FriendsTab, UserAction,
};
use fluxer_proto::models::{FriendRequestByTag, Relationship, RelationshipType};
use fluxer_proto::{Channel, GatewayEvent, LoginResponse, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const GROUP_DM: &str = include_str!("../../../fixtures/rest/group_dm.json");

const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// The bot of the `READY` fixture.
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
const CY: Snowflake = Snowflake(1_554_240_000_000_000_011);
const DAN: Snowflake = Snowflake(1_554_240_000_000_000_012);
const EVE: Snowflake = Snowflake(1_554_240_000_000_000_013);
const ZED: Snowflake = Snowflake(1_554_240_000_000_000_014);
/// The DM with Ada of the `READY` fixture.
const ADA_DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// The group DM of `group_dm.json`.
const GROUP: Snowflake = Snowflake(1_554_246_065_299_914_760);
/// The guild of the `READY` fixture, where Ada's nick is "ada".
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);

fn logged_in() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

/// A relationship as the server sends it (`RelationshipResponse`,
/// `S/user/UserResponseSchemas.ts:492`).
fn relationship(id: Snowflake, kind: u8, username: &str, nickname: Option<&str>) -> Value {
    // Ada keeps the global name she has in `READY`.
    let global_name = (id == ADA).then_some("Ada L.");
    json!({
        "id": id.to_string(),
        "type": kind,
        "user": {
            "id": id.to_string(),
            "username": username,
            "discriminator": "0042",
            "global_name": global_name,
            "avatar": null,
            "avatar_color": null,
            "flags": 0
        },
        "nickname": nickname,
        "share_voice_activity": false,
        "friend_shares_voice_activity": kind != 1
    })
}

/// Ada friend (READY's), Cy incoming, Dan outgoing, Eve blocked.
fn app() -> App {
    let mut app = logged_in();
    let list: Vec<Relationship> = serde_json::from_value(json!([
        relationship(ADA, 1, "ada", None),
        relationship(CY, 3, "cy", None),
        relationship(DAN, 4, "dan", None),
        relationship(EVE, 2, "eve", None),
    ]))
    .expect("relationships");
    app.apply(CoreEvent::Api(ApiResult::Relationships(list)));
    app
}

fn friend(
    app: &mut App,
    action: FriendAction,
    surface: FriendSurface,
    confirmed: bool,
) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Friend {
        action,
        surface,
        confirmed,
    }))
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

fn only_request(effects: &[Effect]) -> (EffectId, ApiRequest) {
    let found = requests(effects);
    assert_eq!(found.len(), 1, "{effects:?}");
    found.into_iter().next().expect("one request")
}

fn http(code: &str, message: &str) -> CoreError {
    CoreError::Http {
        status: 400,
        code: Some(code.to_owned()),
        message: message.to_owned(),
    }
}

fn kind_of(action: &FriendAction) -> &'static str {
    match action {
        FriendAction::SendByTag(_) => "send-by-tag",
        FriendAction::Send(_) => "send",
        FriendAction::Accept(_) => "accept",
        FriendAction::Ignore(_) => "ignore",
        FriendAction::Cancel(_) => "cancel",
        FriendAction::Remove(_) => "remove",
        FriendAction::Block(_) => "block",
        FriendAction::Unblock(_) => "unblock",
        FriendAction::SetNickname(..) => "nickname",
    }
}

#[test]
fn confirm_and_shift_rule_per_action_and_surface() {
    use ConfirmRule::{Confirm as Asks, ConfirmShiftSkips as ShiftSkips, None as Acts};
    use FriendSurface::{BlockedList, DmWelcome as Welcome, FriendsRow, Menu};
    let user = ADA;
    // Spec §3.5's table (`RelationshipActionUtils.tsx`, `FriendListItem.tsx:120-180`,
    // `DMWelcomeSection.tsx`, `useDMListItemHandlers.tsx`, `BlockedUsersTab.tsx:53-60`).
    let table: [(FriendAction, FriendSurface, ConfirmRule); 19] = [
        (FriendAction::Send(user), Welcome, Acts),
        (FriendAction::Send(user), Menu, Acts),
        (
            FriendAction::SendByTag("ada#0001".to_owned()),
            FriendsRow,
            Acts,
        ),
        (FriendAction::Accept(user), FriendsRow, ShiftSkips),
        (FriendAction::Accept(user), Welcome, ShiftSkips),
        (FriendAction::Accept(user), Menu, ShiftSkips),
        (FriendAction::Ignore(user), FriendsRow, Asks),
        (FriendAction::Ignore(user), Welcome, Acts),
        (FriendAction::Ignore(user), Menu, Acts),
        (FriendAction::Cancel(user), FriendsRow, Asks),
        (FriendAction::Cancel(user), Welcome, Acts),
        (FriendAction::Cancel(user), Menu, Acts),
        (FriendAction::Remove(user), Welcome, ShiftSkips),
        (FriendAction::Remove(user), Menu, ShiftSkips),
        (FriendAction::Block(user), Menu, ShiftSkips),
        (FriendAction::Unblock(user), Menu, ShiftSkips),
        (FriendAction::Unblock(user), BlockedList, ShiftSkips),
        (FriendAction::SetNickname(user, None), Menu, Acts),
        (
            FriendAction::SetNickname(user, Some("A".to_owned())),
            Menu,
            Acts,
        ),
    ];
    for (action, surface, rule) in table {
        assert_eq!(
            social::confirm_rule(&action, surface),
            rule,
            "{action:?} from {surface:?}"
        );

        // And the reducer does what the rule says.
        let mut app = app();
        let effects = friend(&mut app, action.clone(), surface, false);
        let asked = app.chat.confirm.clone();
        match rule {
            Acts => {
                assert!(asked.is_none(), "{action:?} from {surface:?} asked");
                if !matches!(action, FriendAction::SendByTag(_)) {
                    assert_eq!(requests(&effects).len(), 1, "{action:?}: {effects:?}");
                }
            }
            Asks | ShiftSkips => {
                assert!(requests(&effects).is_empty(), "{action:?}: {effects:?}");
                assert!(
                    matches!(asked, Some(Confirm::Relationship { user_id, .. }) if user_id == user),
                    "{action:?} from {surface:?}: {asked:?}"
                );
                // Accepting re-sends the action confirmed: it acts and closes the confirm.
                let effects = friend(&mut app, action.clone(), surface, true);
                assert_eq!(requests(&effects).len(), 1, "{action:?}: {effects:?}");
                assert!(app.chat.confirm.is_none(), "{action:?}");
            }
        }
    }
}

#[test]
fn ignore_and_cancel_act_at_once_from_welcome_and_menus() {
    for surface in [FriendSurface::DmWelcome, FriendSurface::Menu] {
        let mut app = app();
        let (_, req) = only_request(&friend(&mut app, FriendAction::Ignore(CY), surface, false));
        assert!(matches!(req, ApiRequest::RemoveRelationship { user_id } if user_id == CY));
        let (_, req) = only_request(&friend(&mut app, FriendAction::Cancel(DAN), surface, false));
        assert!(matches!(req, ApiRequest::RemoveRelationship { user_id } if user_id == DAN));
        assert!(app.chat.confirm.is_none());
    }
    // From a friends page row they ask first, and Shift does not skip it: the UI never
    // sends them confirmed without the confirm.
    let mut app = app();
    let effects = friend(
        &mut app,
        FriendAction::Ignore(CY),
        FriendSurface::FriendsRow,
        false,
    );
    assert!(requests(&effects).is_empty());
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::Relationship {
            action: RelationshipConfirm::Ignore,
            user_id: CY
        })
    );
    assert_eq!(
        social::confirm_rule(&FriendAction::Ignore(CY), FriendSurface::FriendsRow),
        ConfirmRule::Confirm
    );
    // Closed by `CloseConfirm`, nothing sent.
    let effects = app.apply(CoreEvent::User(UserAction::CloseConfirm));
    assert!(requests(&effects).is_empty());
    assert!(app.chat.confirm.is_none());
}

#[test]
fn requests_per_action() {
    let mut app = app();
    let cases: [(FriendAction, &str); 7] = [
        (FriendAction::Send(ZED), "send"),
        (FriendAction::Accept(CY), "accept"),
        (FriendAction::Ignore(CY), "remove"),
        (FriendAction::Cancel(DAN), "remove"),
        (FriendAction::Remove(ADA), "remove"),
        (FriendAction::Block(ADA), "block"),
        (FriendAction::Unblock(EVE), "remove"),
    ];
    for (action, expected) in cases {
        let (_, req) = only_request(&friend(&mut app, action.clone(), FriendSurface::Menu, true));
        let got = match req {
            ApiRequest::SendFriendRequest { .. } => "send",
            ApiRequest::AcceptFriendRequest { .. } => "accept",
            ApiRequest::RemoveRelationship { .. } => "remove",
            ApiRequest::BlockUser { .. } => "block",
            other => panic!("{action:?}: unexpected {other:?}"),
        };
        assert_eq!(got, expected, "{}", kind_of(&action));
    }
}

#[test]
fn state_changes_only_after_the_server_answers() {
    let mut app = app();
    friend(
        &mut app,
        FriendAction::Accept(CY),
        FriendSurface::Menu,
        true,
    );
    // Nothing changed yet.
    assert_eq!(
        social::relationship(&app, CY).map(|r| r.r#type),
        Some(RelationshipType::IncomingRequest)
    );
    app.apply(CoreEvent::Api(ApiResult::FriendRequestAccepted {
        user_id: CY,
    }));
    assert_eq!(
        social::relationship(&app, CY).map(|r| r.r#type),
        Some(RelationshipType::Friend)
    );

    app.apply(CoreEvent::Api(ApiResult::UserBlocked { user_id: ADA }));
    assert_eq!(
        social::relationship(&app, ADA).map(|r| r.r#type),
        Some(RelationshipType::Blocked)
    );
    app.apply(CoreEvent::Api(ApiResult::RelationshipRemoved {
        user_id: ADA,
    }));
    assert!(social::relationship(&app, ADA).is_none());

    // A request sent: the toast, and the outgoing request once the server said so.
    let (id, _) = only_request(&friend(
        &mut app,
        FriendAction::Send(ZED),
        FriendSurface::Menu,
        false,
    ));
    assert!(social::relationship(&app, ZED).is_none());
    assert_eq!(app.social.toast, None);
    let _ = id;
    let toasts = app.social.toasts;
    app.apply(CoreEvent::Api(ApiResult::FriendRequestSent {
        user_id: ZED,
    }));
    assert_eq!(
        social::relationship(&app, ZED).map(|r| r.r#type),
        Some(RelationshipType::OutgoingRequest)
    );
    assert_eq!(app.social.toast.as_deref(), Some("Friend request sent"));
    // One toast put up, which the screen shows (#1552).
    assert_eq!(app.social.toasts, toasts + 1);

    // The event that follows changes nothing more.
    let event = GatewayEvent::from_dispatch("RELATIONSHIP_ADD", relationship(ZED, 4, "zed", None))
        .expect("relationship add");
    app.apply(CoreEvent::Gateway(event));
    assert_eq!(
        social::relationship(&app, ZED).map(|r| r.r#type),
        Some(RelationshipType::OutgoingRequest)
    );
}

#[test]
fn confirm_strings_per_action() {
    let mut app = app();
    let text = |app: &App, action: RelationshipConfirm, user_id: Snowflake| {
        let text = social::confirm_text(app, &Confirm::Relationship { action, user_id })
            .expect("confirm text");
        (text.title, text.body, text.confirm, text.danger)
    };
    let row = |title: &str, body: &str, confirm: &str, danger: bool| {
        (
            title.to_owned(),
            body.to_owned(),
            confirm.to_owned(),
            danger,
        )
    };
    // Ada has no global name: her username; Cy and Dan likewise.
    assert_eq!(
        text(&app, RelationshipConfirm::Accept, CY),
        row(
            "Accept friend request",
            "Accept the friend request from cy?",
            "Accept",
            false
        )
    );
    assert_eq!(
        text(&app, RelationshipConfirm::Ignore, CY),
        row(
            "Ignore friend request",
            "Ignore the friend request from cy?",
            "Ignore",
            true
        )
    );
    assert_eq!(
        text(&app, RelationshipConfirm::Cancel, DAN),
        row(
            "Cancel friend request",
            "Cancel your friend request to dan?",
            "Cancel friend request",
            true
        )
    );
    assert_eq!(
        text(&app, RelationshipConfirm::Remove, ADA),
        row(
            "Remove friend",
            "Remove Ada L. from your friends?",
            "Remove friend",
            true
        )
    );
    assert_eq!(
        text(&app, RelationshipConfirm::Block, ADA),
        row(
            "Block user",
            "Block Ada L.? They won't be able to message or friend you.",
            "Block",
            true
        )
    );
    assert_eq!(
        text(&app, RelationshipConfirm::Unblock, EVE),
        row("Unblock user", "Unblock eve?", "Unblock", false)
    );
    // The friend nickname names them where the original uses `getNickname`, not where it
    // uses `getDisplayName` (ignore, cancel).
    app.apply(CoreEvent::Api(ApiResult::FriendNicknameSet {
        user_id: ADA,
        nickname: Some("Lovelace".to_owned()),
    }));
    assert_eq!(
        text(&app, RelationshipConfirm::Remove, ADA).1,
        "Remove Lovelace from your friends?"
    );

    // Leave group.
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        serde_json::from_str::<Channel>(GROUP_DM).expect("group"),
    ))));
    let leave =
        social::confirm_text(&app, &Confirm::LeaveGroup { channel_id: GROUP }).expect("leave text");
    assert_eq!(leave.title, "Leave group");
    assert_eq!(
        leave.body,
        "Leave this group? You won't see its messages anymore."
    );
    assert_eq!(leave.confirm, "Leave group");
    assert_eq!(leave.cancel, "Cancel");
    assert!(leave.danger);
    let switch = leave.switch.expect("the silent switch");
    assert_eq!(switch.label, "Leave silently");
    assert_eq!(
        switch.description,
        "Skip the system leave notice — nobody gets pinged."
    );

    // Others are not this task's.
    assert!(social::confirm_text(&app, &Confirm::CloseDm { channel_id: ADA_DM }).is_none());

    // Accepting gives the action to send.
    assert!(matches!(
        social::confirm_accept(
            &Confirm::Relationship {
                action: RelationshipConfirm::Block,
                user_id: ADA
            },
            false
        ),
        Some(UserAction::Friend {
            action: FriendAction::Block(ADA),
            confirmed: true,
            ..
        })
    ));
    assert!(matches!(
        social::confirm_accept(&Confirm::LeaveGroup { channel_id: GROUP }, true),
        Some(UserAction::LeaveGroup {
            channel_id: GROUP,
            silent: true,
            confirmed: true
        })
    ));
}

#[test]
fn add_by_tag_parsing_table() {
    // `AddFriendForm.tsx` `parseInput` and the `^\d{4}$` check.
    type Row = (&'static str, bool, Option<(&'static str, &'static str)>);
    let table: [Row; 14] = [
        ("ada#1234", false, Some(("ada", "1234"))),
        ("  ada#1234  ", false, Some(("ada", "1234"))),
        ("ada", false, Some(("ada", "0000"))),
        ("ada", true, Some(("ada", "0000"))),
        ("ada#12", false, None),
        ("ada#abcd", false, None),
        ("ada#١٢٣٤", false, None),
        ("ada#12#34", false, None),
        ("#1234", false, None),
        ("ada#", false, None),
        ("", false, None),
        // On unique-username instances `#0`…`#0000` mean no tag.
        ("ada#0", true, Some(("ada", "0000"))),
        ("ada#00", true, Some(("ada", "0000"))),
        ("ada#0", false, None),
    ];
    for (input, unique, expected) in table {
        assert_eq!(
            social::parse_tag(input, unique),
            expected.map(|(username, discriminator)| FriendRequestByTag {
                username: username.to_owned(),
                discriminator: discriminator.to_owned(),
            }),
            "{input:?} (unique usernames: {unique})"
        );
    }
}

#[test]
fn send_by_tag_flow() {
    let mut app = app();
    // Not a tag: no request, "No user found with that username."
    let effects = friend(
        &mut app,
        FriendAction::SendByTag("ada#12".to_owned()),
        FriendSurface::FriendsRow,
        false,
    );
    assert!(requests(&effects).is_empty());
    assert_eq!(
        app.social.add_friend.status,
        Some(AddFriendStatus::Error(
            "No user found with that username.".to_owned()
        ))
    );

    let (_, req) = only_request(&friend(
        &mut app,
        FriendAction::SendByTag("zed#0042".to_owned()),
        FriendSurface::FriendsRow,
        false,
    ));
    assert!(matches!(
        req,
        ApiRequest::SendFriendRequestByTag(FriendRequestByTag { ref username, ref discriminator })
            if username == "zed" && discriminator == "0042"
    ));
    assert_eq!(app.social.add_friend.status, Some(AddFriendStatus::Sending));
    app.apply(CoreEvent::Api(ApiResult::FriendRequestSentByTag {
        username: "zed".to_owned(),
        discriminator: "0042".to_owned(),
    }));
    assert_eq!(
        app.social.add_friend.status,
        Some(AddFriendStatus::Sent("Friend request sent".to_owned()))
    );
    // The field is emptied on success.
    assert_eq!(app.social.add_friend.input, "");

    // A failure: its string, and the text stays.
    let (id, _) = only_request(&friend(
        &mut app,
        FriendAction::SendByTag("ada#0000".to_owned()),
        FriendSurface::FriendsRow,
        false,
    ));
    app.apply(CoreEvent::EffectFailed {
        id,
        error: http("ALREADY_FRIENDS", "Already friends"),
    });
    assert_eq!(
        app.social.add_friend.status,
        Some(AddFriendStatus::Error(
            "You're already friends with this user.".to_owned()
        ))
    );
    assert_eq!(app.social.add_friend.input, "ada#0000");

    // The tab is the "Add friend" form's model.
    app.apply(CoreEvent::User(UserAction::OpenFriends(
        FriendsTab::AddFriend,
    )));
    let form = social::friends_page(&app).add_friend.expect("form");
    assert_eq!(
        form.status,
        Some(AddFriendStatus::Error(
            "You're already friends with this user.".to_owned()
        ))
    );
}

#[test]
fn error_codes_map_to_strings() {
    // `getSendFriendRequestErrorMessage` and `AddFriendForm.getErrorMessage`.
    let table: [(Option<&str>, bool, &str); 13] = [
        (
            Some("FRIEND_REQUEST_BLOCKED"),
            false,
            "They're not accepting friend requests right now.",
        ),
        (
            Some("CANNOT_SEND_FRIEND_REQUEST_TO_BLOCKED_USER"),
            false,
            "Unblock them first to send a friend request.",
        ),
        (
            Some("CANNOT_SEND_FRIEND_REQUEST_TO_SELF"),
            false,
            "You can't send a friend request to yourself.",
        ),
        (
            Some("ALREADY_FRIENDS"),
            false,
            "You're already friends with this user.",
        ),
        (
            Some("UNCLAIMED_ACCOUNT_CANNOT_SEND_FRIEND_REQUESTS"),
            false,
            "Finish signing up to send friend requests.",
        ),
        (
            Some("FRIEND_REQUEST_EMAIL_VERIFICATION_REQUIRED"),
            false,
            "Confirm your email before sending friend requests.",
        ),
        (
            Some("FRIENDS_DISABLED"),
            false,
            "Friend requests are turned off on this instance.",
        ),
        (
            Some("NO_USERS_WITH_FLUXERTAG_EXIST"),
            false,
            "No user found with that username.",
        ),
        (
            Some("DISCRIMINATOR_REQUIRED"),
            false,
            "Enter a valid username (Username#0000).",
        ),
        (
            Some("DISCRIMINATOR_REQUIRED"),
            true,
            "Enter a valid username.",
        ),
        (
            Some("SOMETHING_NEW"),
            false,
            "Couldn't send the friend request. Try again.",
        ),
        (None, false, "Couldn't send the friend request. Try again."),
        // `NEW_CONVERSATIONS_LIMITED` shows the server's message.
        (
            Some("NEW_CONVERSATIONS_LIMITED"),
            false,
            "Slow down: too many new conversations.",
        ),
    ];
    for (code, unique, expected) in table {
        assert_eq!(
            social::add_friend_error(code, Some("Slow down: too many new conversations."), unique),
            expected,
            "{code:?}"
        );
    }

    // Requests to a known user fail into the original's error modals.
    let mut app = app();
    let (id, _) = only_request(&friend(
        &mut app,
        FriendAction::Send(ZED),
        FriendSurface::Menu,
        false,
    ));
    app.apply(CoreEvent::EffectFailed {
        id,
        error: http("MAX_FRIENDS", "Max friends"),
    });
    assert_eq!(
        app.social.error,
        Some(RelationshipError {
            title: "Couldn't send friend request".to_owned(),
            message: "Your friends list is full, or theirs is. Remove someone and try again."
                .to_owned(),
        })
    );
    let (id, _) = only_request(&friend(
        &mut app,
        FriendAction::Send(ZED),
        FriendSurface::Menu,
        false,
    ));
    app.apply(CoreEvent::EffectFailed {
        id,
        error: http("SOMETHING_NEW", "The server says no."),
    });
    assert_eq!(
        app.social
            .error
            .as_ref()
            .map(|error| error.message.as_str()),
        Some("The server says no.")
    );
    let failures: [(FriendAction, &str, &str, &str); 6] = [
        (
            FriendAction::Accept(CY),
            "UNKNOWN_USER",
            "Couldn't accept friend request",
            "That friend request is no longer available. Refresh and try again.",
        ),
        (
            FriendAction::Ignore(CY),
            "X",
            "Couldn't ignore friend request",
            "Couldn't ignore the friend request. Try again.",
        ),
        (
            FriendAction::Cancel(DAN),
            "X",
            "Couldn't cancel friend request",
            "Couldn't cancel the friend request. Try again.",
        ),
        (
            FriendAction::Remove(ADA),
            "X",
            "Couldn't remove friend",
            "Couldn't remove this friend. Try again.",
        ),
        (
            FriendAction::Block(RELAY),
            "CANNOT_BLOCK_SYSTEM_USER",
            "Couldn't block user",
            "This account can't be blocked.",
        ),
        (
            FriendAction::Unblock(EVE),
            "X",
            "Couldn't unblock user",
            "Couldn't unblock this user. Try again.",
        ),
    ];
    for (action, code, title, message) in failures {
        let (id, _) = only_request(&friend(&mut app, action.clone(), FriendSurface::Menu, true));
        app.apply(CoreEvent::EffectFailed {
            id,
            error: http(code, "ignored"),
        });
        assert_eq!(
            app.social.error,
            Some(RelationshipError {
                title: title.to_owned(),
                message: message.to_owned(),
            }),
            "{action:?}"
        );
    }
    // Nothing changed locally.
    assert_eq!(
        social::relationship(&app, CY).map(|r| r.r#type),
        Some(RelationshipType::IncomingRequest)
    );
    // The error dialog closes like a confirm.
    app.apply(CoreEvent::User(UserAction::CloseConfirm));
    assert!(app.social.error.is_none());
}

#[test]
fn welcome_buttons_by_relationship() {
    let mut app = logged_in();
    let buttons = |app: &App| -> Vec<(FriendButtonKind, String, bool)> {
        match dm_welcome(app, ADA_DM) {
            Some(DmWelcome::Dm { friend_buttons, .. }) => friend_buttons
                .into_iter()
                .map(|button| (button.kind, button.label, button.secondary))
                .collect(),
            other => panic!("expected a DM welcome, got {other:?}"),
        }
    };
    let set = |app: &mut App, kind: Option<u8>| {
        let list: Vec<Value> = kind
            .map(|kind| relationship(ADA, kind, "ada", None))
            .into_iter()
            .collect();
        let list: Vec<Relationship> =
            serde_json::from_value(Value::Array(list)).expect("relationships");
        app.apply(CoreEvent::Api(ApiResult::Relationships(list)));
    };
    let b =
        |kind: FriendButtonKind, label: &str, secondary: bool| (kind, label.to_owned(), secondary);

    set(&mut app, None);
    assert_eq!(
        buttons(&app),
        [b(
            FriendButtonKind::SendRequest,
            "Send friend request",
            false
        )]
    );
    set(&mut app, Some(3));
    assert_eq!(
        buttons(&app),
        [
            b(FriendButtonKind::Accept, "Accept", false),
            b(FriendButtonKind::Ignore, "Ignore", true)
        ]
    );
    set(&mut app, Some(4));
    assert_eq!(
        buttons(&app),
        [b(FriendButtonKind::Cancel, "Cancel friend request", true)]
    );
    set(&mut app, Some(1));
    assert_eq!(
        buttons(&app),
        [b(FriendButtonKind::Remove, "Remove friend", true)]
    );
    set(&mut app, Some(2));
    assert!(buttons(&app).is_empty());

    // The buttons send their action from the welcome: Accept and Remove may skip their
    // confirm with Shift, Ignore and Cancel never ask, Send never asks.
    set(&mut app, Some(3));
    let Some(DmWelcome::Dm { friend_buttons, .. }) = dm_welcome(&app, ADA_DM) else {
        panic!("welcome");
    };
    assert!(matches!(
        friend_buttons[0].action(true),
        Some(UserAction::Friend {
            action: FriendAction::Accept(ADA),
            surface: FriendSurface::DmWelcome,
            confirmed: true
        })
    ));
    assert!(matches!(
        friend_buttons[0].action(false),
        Some(UserAction::Friend {
            confirmed: false,
            ..
        })
    ));
    assert!(matches!(
        friend_buttons[1].action(true),
        Some(UserAction::Friend {
            action: FriendAction::Ignore(ADA),
            surface: FriendSurface::DmWelcome,
            confirmed: false
        })
    ));

    // None for a bot.
    let mut bot_dm: Channel = serde_json::from_str(GROUP_DM).expect("group");
    bot_dm.id = Snowflake(1_554_246_065_299_914_799);
    bot_dm.r#type = fluxer_proto::ChannelType::Dm;
    bot_dm.recipients = vec![app.users.get(RELAY).cloned().expect("relay")];
    bot_dm.name = None;
    let id = bot_dm.id;
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        bot_dm,
    ))));
    match dm_welcome(&app, id) {
        Some(DmWelcome::Dm {
            friend_buttons,
            bot,
            ..
        }) => {
            assert!(bot);
            assert!(friend_buttons.is_empty());
        }
        other => panic!("expected the bot's welcome, got {other:?}"),
    }
}

fn with_group() -> App {
    let mut app = app();
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        serde_json::from_str::<Channel>(GROUP_DM).expect("group"),
    ))));
    app
}

#[test]
fn leave_group_query_flags() {
    for silent in [false, true] {
        let mut app = with_group();
        // Asks first, no Shift bypass.
        let effects = app.apply(CoreEvent::User(UserAction::LeaveGroup {
            channel_id: GROUP,
            silent,
            confirmed: false,
        }));
        assert!(requests(&effects).is_empty());
        assert_eq!(
            app.chat.confirm,
            Some(Confirm::LeaveGroup { channel_id: GROUP })
        );
        let effects = app.apply(CoreEvent::User(UserAction::LeaveGroup {
            channel_id: GROUP,
            silent,
            confirmed: true,
        }));
        let (_, req) = only_request(&effects);
        match req {
            ApiRequest::LeaveGroupDm {
                channel_id,
                silent: sent,
                delete_messages,
            } => {
                assert_eq!(channel_id, GROUP);
                assert_eq!(sent, silent);
                // "Delete my messages" needs sudo: not built (spec §13).
                assert!(!delete_messages);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(app.chat.confirm.is_none());
        // Pressed twice: one request.
        let effects = app.apply(CoreEvent::User(UserAction::LeaveGroup {
            channel_id: GROUP,
            silent,
            confirmed: true,
        }));
        assert!(requests(&effects).is_empty());
    }

    let mut app = with_group();
    // Only group DMs are left this way.
    let effects = app.apply(CoreEvent::User(UserAction::LeaveGroup {
        channel_id: ADA_DM,
        silent: false,
        confirmed: true,
    }));
    assert!(requests(&effects).is_empty());
    app.apply(CoreEvent::User(UserAction::LeaveGroup {
        channel_id: GROUP,
        silent: false,
        confirmed: true,
    }));

    // The answer: the group is gone and the toast says so.
    app.apply(CoreEvent::Api(ApiResult::ChannelClosed {
        channel_id: GROUP,
    }));
    assert!(!app.channels.by_id.contains_key(&GROUP));
    assert_eq!(app.chat.dms.toast.as_deref(), Some("Left group"));
}

#[test]
fn leave_group_failure() {
    let mut app = app();
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        serde_json::from_str::<Channel>(GROUP_DM).expect("group"),
    ))));
    let (id, _) = only_request(&app.apply(CoreEvent::User(UserAction::LeaveGroup {
        channel_id: GROUP,
        silent: false,
        confirmed: true,
    })));
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("down".to_owned()),
    });
    assert_eq!(
        app.chat.dms.leave_error,
        Some(social::RelationshipError {
            title: "Couldn't leave group".to_owned(),
            message: "Try again in a moment.".to_owned(),
        })
    );
    assert!(app.channels.by_id.contains_key(&GROUP));
}

#[test]
fn friend_nickname_precedence() {
    let mut app = app();
    app.apply(CoreEvent::Api(ApiResult::FriendNicknameSet {
        user_id: ADA,
        nickname: Some("Lovelace".to_owned()),
    }));
    // `getNickname`: the friend nickname over the global name ...
    assert_eq!(display_name(&app, ADA, None), "Lovelace");
    // ... and the guild nick over the friend nickname (`NicknameUtils.ts:85-115`).
    assert_eq!(display_name(&app, ADA, Some(GUILD)), "ada");
    // The DM list and the friends page use it too.
    let dm = app.channels.by_id.get(&ADA_DM).cloned().expect("Ada's DM");
    assert_eq!(dm_name(&app, &dm), "Lovelace");
    app.apply(CoreEvent::User(UserAction::OpenFriends(FriendsTab::All)));
    let page = social::friends_page(&app);
    assert_eq!(page.sections[0].rows[0].name, "Lovelace");

    // Cleared: back to the global name.
    app.apply(CoreEvent::Api(ApiResult::FriendNicknameSet {
        user_id: ADA,
        nickname: None,
    }));
    assert_eq!(display_name(&app, ADA, None), "Ada L.");
}

#[test]
fn set_nickname_request() {
    let mut app = app();
    // Trimmed; blank clears (`BaseChangeNicknameModal`: `data.nick.trim() || null`).
    let (_, req) = only_request(&friend(
        &mut app,
        FriendAction::SetNickname(ADA, Some("  Lovelace ".to_owned())),
        FriendSurface::Menu,
        false,
    ));
    assert!(matches!(
        req,
        ApiRequest::SetFriendNickname { user_id: ADA, nickname: Some(ref n) } if n == "Lovelace"
    ));
    let (_, req) = only_request(&friend(
        &mut app,
        FriendAction::SetNickname(ADA, Some("   ".to_owned())),
        FriendSurface::Menu,
        false,
    ));
    assert!(matches!(
        req,
        ApiRequest::SetFriendNickname {
            user_id: ADA,
            nickname: None
        }
    ));
    // Over 32 characters: refused with the form's message.
    let effects = friend(
        &mut app,
        FriendAction::SetNickname(ADA, Some("x".repeat(33))),
        FriendSurface::Menu,
        false,
    );
    assert!(requests(&effects).is_empty());
    assert_eq!(
        app.social.nickname_error.as_deref(),
        Some("Nickname must not exceed 32 characters")
    );
    // Friends only.
    let effects = friend(
        &mut app,
        FriendAction::SetNickname(CY, Some("Cy".to_owned())),
        FriendSurface::Menu,
        false,
    );
    assert!(requests(&effects).is_empty());
}

/// The nickname modal waits for the server (`isSubmitting`) and says "Nickname updated" once
/// it took the nickname (`BaseChangeNicknameModal.tsx`, #633).
#[test]
fn nickname_saving_and_saved() {
    let mut app = app();
    assert!(!app.social.nickname_saving(ADA));
    assert_eq!(app.social.nicknames_saved, 0);
    let (id, _) = only_request(&friend(
        &mut app,
        FriendAction::SetNickname(ADA, Some("Lovelace".to_owned())),
        FriendSurface::Menu,
        false,
    ));
    assert!(app.social.nickname_saving(ADA));
    assert!(!app.social.nickname_saving(CY));
    // Refused: no longer on its way, nothing saved.
    app.apply(CoreEvent::EffectFailed {
        id,
        error: http("UNKNOWN", "Nope"),
    });
    assert!(!app.social.nickname_saving(ADA));
    assert_eq!(app.social.nicknames_saved, 0);
    // Taken.
    friend(
        &mut app,
        FriendAction::SetNickname(ADA, Some("Lovelace".to_owned())),
        FriendSurface::Menu,
        false,
    );
    app.apply(CoreEvent::Api(ApiResult::FriendNicknameSet {
        user_id: ADA,
        nickname: Some("Lovelace".to_owned()),
    }));
    assert!(!app.social.nickname_saving(ADA));
    assert_eq!(app.social.nicknames_saved, 1);
    assert_eq!(flaxative_core::social::NICKNAME_UPDATED, "Nickname updated");
}

#[test]
fn blocked_users_sorted_by_name() {
    let mut app = logged_in();
    let list: Vec<Relationship> = serde_json::from_value(json!([
        relationship(ZED, 2, "zed", Some("Aaron")),
        relationship(EVE, 2, "eve", None),
        relationship(ADA, 1, "ada", None),
        {"id": "1554240000000000099", "type": 2, "nickname": null},
    ]))
    .expect("relationships");
    app.apply(CoreEvent::Api(ApiResult::Relationships(list)));
    let blocked = social::blocked_users(&app);
    let rows: Vec<(Snowflake, &str, &str)> = blocked
        .rows
        .iter()
        .map(|row| (row.user, row.name.as_str(), row.tag.as_str()))
        .collect();
    assert_eq!(rows, [(ZED, "Aaron", "zed#0042"), (EVE, "eve", "eve#0042")]);
    assert_eq!(blocked.title, "Blocked users");
    assert!(blocked.empty.is_none());
    assert!(matches!(
        blocked.rows[0].unblock.action(false),
        Some(UserAction::Friend {
            action: FriendAction::Unblock(ZED),
            surface: FriendSurface::BlockedList,
            confirmed: false
        })
    ));

    let app = logged_in();
    let mut app = app;
    app.apply(CoreEvent::Api(ApiResult::Relationships(Vec::new())));
    let blocked = social::blocked_users(&app);
    let empty = blocked.empty.expect("empty state");
    assert_eq!(empty.title, "No blocked users");
    assert_eq!(empty.body, "You haven't blocked anyone yet.");
}

#[test]
fn friend_row_more_menu() {
    let app = app();
    let menu = social::friend_more_menu(&app, ADA);
    let rows: Vec<(&str, &str, bool)> = menu
        .groups
        .iter()
        .flatten()
        .map(|item| (item.id.as_str(), item.label.as_str(), item.danger))
        .collect();
    // Start voice call (the DM is known), then Remove friend; "Start video call" is added
    // by `flaxative-ui` (`friends::more_menu`).
    assert_eq!(
        rows,
        [
            ("start-voice-call", "Start voice call", false),
            ("remove-friend", "Remove friend", true)
        ]
    );
}

#[test]
fn logout_forgets_everything() {
    let mut app = app();
    app.social.toast = Some("Friend request sent".to_owned());
    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(app.social.relationships.is_empty());
    assert!(app.social.toast.is_none());
}
