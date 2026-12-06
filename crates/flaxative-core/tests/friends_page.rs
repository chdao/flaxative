//! The friends page (Daily use spec §3.5, Daily use 15): the tabs, the pending badge, the
//! sections and their order, the search and the empty states, as
//! `DMFriendsView.tsx`, `FriendsList.tsx`, `PendingFriendsView.tsx` and `FriendListItem.tsx`
//! of the original build them.

use flaxative_core::social::{
    self, AddFriendStatus, FriendButtonKind, FriendSubtext, FriendsPageModel,
};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, FriendsTab, UserAction};
use fluxer_proto::models::Relationship;
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, UserStatus, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const BEA: Snowflake = Snowflake(1_554_240_000_000_000_010);
const CY: Snowflake = Snowflake(1_554_240_000_000_000_011);
const DAN: Snowflake = Snowflake(1_554_240_000_000_000_012);
const EVE: Snowflake = Snowflake(1_554_240_000_000_000_013);
const ZED: Snowflake = Snowflake(1_554_240_000_000_000_014);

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

/// A relationship as `GET /users/@me/relationships` sends it
/// (`RelationshipResponse`, `S/user/UserResponseSchemas.ts:492`).
fn relationship(
    id: Snowflake,
    kind: u8,
    username: &str,
    global_name: Option<&str>,
    nickname: Option<&str>,
) -> Value {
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
        "since": "2026-10-03T10:00:00.000Z",
        "nickname": nickname,
        "share_voice_activity": false,
        "friend_shares_voice_activity": kind != 1
    })
}

fn with_relationships(list: &[Value]) -> App {
    let mut app = logged_in();
    let list: Vec<Relationship> =
        serde_json::from_value(Value::Array(list.to_vec())).expect("relationships");
    app.apply(CoreEvent::Api(ApiResult::Relationships(list)));
    app
}

fn presence(app: &mut App, user: Snowflake, status: &str, custom: Option<&str>) {
    let custom_status = custom.map(
        |text| json!({"text": text, "expires_at": null, "emoji_id": null, "emoji_name": null}),
    );
    let event = GatewayEvent::from_dispatch(
        "PRESENCE_UPDATE",
        json!({
            "user": {"id": user.to_string()},
            "status": status,
            "afk": false,
            "mobile": false,
            "custom_status": custom_status,
        }),
    )
    .expect("presence update");
    app.apply(CoreEvent::Gateway(event));
}

/// Ada (friend, idle in `READY`), Bea (friend, offline), Cy (incoming), Dan (outgoing),
/// Eve (blocked).
fn people() -> App {
    with_relationships(&[
        relationship(ADA, 1, "ada", Some("Ada L."), None),
        relationship(BEA, 1, "bea", None, None),
        relationship(CY, 3, "cy", Some("Cyrus"), None),
        relationship(DAN, 4, "dan", None, None),
        relationship(EVE, 2, "eve", None, None),
    ])
}

fn tab(app: &mut App, tab: FriendsTab) -> FriendsPageModel {
    app.apply(CoreEvent::User(UserAction::OpenFriends(tab)));
    social::friends_page(app)
}

fn search(app: &mut App, text: &str) -> FriendsPageModel {
    app.apply(CoreEvent::User(UserAction::FriendsSearch(text.to_owned())));
    social::friends_page(app)
}

fn titles(page: &FriendsPageModel) -> Vec<(String, usize)> {
    page.sections
        .iter()
        .map(|section| (section.title.clone(), section.count))
        .collect()
}

fn names(page: &FriendsPageModel) -> Vec<Vec<String>> {
    page.sections
        .iter()
        .map(|section| section.rows.iter().map(|row| row.name.clone()).collect())
        .collect()
}

#[test]
fn tabs_and_counts() {
    let mut app = people();
    // Online by default (`useState<FriendsTab>('online')`).
    let page = social::friends_page(&app);
    assert_eq!(page.tab, FriendsTab::Online);
    assert_eq!(page.title, "My friends");
    let tabs: Vec<(FriendsTab, &str, bool, bool)> = page
        .tabs
        .iter()
        .map(|tab| (tab.tab, tab.label.as_str(), tab.primary, tab.selected))
        .collect();
    assert_eq!(
        tabs,
        [
            (FriendsTab::Online, "Online", false, true),
            (FriendsTab::All, "All", false, false),
            (FriendsTab::Pending, "Pending", false, false),
            (FriendsTab::AddFriend, "Add friend", true, false),
        ]
    );
    assert_eq!(page.tabs[2].badge, Some(1));
    assert_eq!(titles(&page), [("Online".to_owned(), 1)]);
    assert_eq!(names(&page), [["Ada L.".to_owned()]]);
    assert!(page.empty.is_none());

    let page = tab(&mut app, FriendsTab::All);
    assert_eq!(titles(&page), [("All friends".to_owned(), 2)]);
    assert_eq!(names(&page), [["Ada L.".to_owned(), "bea".to_owned()]]);

    let page = tab(&mut app, FriendsTab::Pending);
    assert_eq!(
        titles(&page),
        [
            ("Incoming friend requests".to_owned(), 1),
            ("Outgoing friend requests".to_owned(), 1),
        ]
    );
    assert_eq!(names(&page), [["Cyrus".to_owned()], ["dan".to_owned()]]);

    // "Add friend" has no list and no search, only the form.
    let page = tab(&mut app, FriendsTab::AddFriend);
    assert!(page.sections.is_empty());
    assert!(page.empty.is_none());
    assert!(page.search_placeholder.is_none());
    let form = page.add_friend.expect("the add friend form");
    assert_eq!(form.title, "Add friend");
    assert_eq!(form.description, "You can add friends with their username.");
    assert_eq!(form.placeholder, "Username#0000");
    assert_eq!(form.button, "Send request");
    assert_eq!(form.status, None);
}

#[test]
fn rows_carry_tag_subtext_status_and_buttons() {
    let mut app = people();
    presence(&mut app, BEA, "online", Some("baking"));

    let page = tab(&mut app, FriendsTab::All);
    let rows = &page.sections[0].rows;
    let ada = &rows[0];
    assert_eq!(ada.user, ADA);
    assert_eq!(ada.tag, "ada#0042");
    assert_eq!(ada.status, UserStatus::Idle);
    assert_eq!(ada.subtext, FriendSubtext::Text("Idle".to_owned()));
    let kinds: Vec<(FriendButtonKind, &str)> = ada
        .buttons
        .iter()
        .map(|button| (button.kind, button.label.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            (FriendButtonKind::SendMessage, "Send message"),
            (FriendButtonKind::More, "More"),
        ]
    );
    // A friend's custom status replaces the status label.
    let bea = &rows[1];
    match &bea.subtext {
        FriendSubtext::CustomStatus(custom) => assert_eq!(custom.text.as_deref(), Some("baking")),
        other => panic!("expected Bea's custom status, got {other:?}"),
    }

    let page = tab(&mut app, FriendsTab::Pending);
    let incoming = &page.sections[0].rows[0];
    assert_eq!(
        incoming.subtext,
        FriendSubtext::Text("Incoming friend request".to_owned())
    );
    let kinds: Vec<(FriendButtonKind, &str)> = incoming
        .buttons
        .iter()
        .map(|button| (button.kind, button.label.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            (FriendButtonKind::Accept, "Accept"),
            (FriendButtonKind::Ignore, "Ignore"),
        ]
    );
    let outgoing = &page.sections[1].rows[0];
    assert_eq!(
        outgoing.subtext,
        FriendSubtext::Text("Friend request sent".to_owned())
    );
    let kinds: Vec<(FriendButtonKind, &str)> = outgoing
        .buttons
        .iter()
        .map(|button| (button.kind, button.label.as_str()))
        .collect();
    assert_eq!(kinds, [(FriendButtonKind::Cancel, "Cancel")]);
}

#[test]
fn pending_badge_counts_incoming_only() {
    let app = with_relationships(&[
        relationship(CY, 3, "cy", None, None),
        relationship(ZED, 3, "zed", None, None),
        relationship(DAN, 4, "dan", None, None),
    ]);
    let page = social::friends_page(&app);
    assert_eq!(page.pending_badge, Some(2));
    assert_eq!(page.tabs[2].badge, Some(2));

    let app = with_relationships(&[relationship(DAN, 4, "dan", None, None)]);
    let page = social::friends_page(&app);
    assert_eq!(page.pending_badge, None);
    assert_eq!(page.tabs[2].badge, None);
}

#[test]
fn sections_sorted_by_display_name() {
    let mut app = with_relationships(&[
        relationship(ADA, 1, "ada", Some("Ada L."), None),
        relationship(BEA, 1, "bea", None, None),
        // The nickname given to a friend is their name on the page.
        relationship(ZED, 1, "zed", None, Some("Aaron")),
        relationship(CY, 3, "cy", Some("cyrus"), None),
        relationship(DAN, 3, "dan", Some("Bart"), None),
        relationship(EVE, 4, "eve", None, None),
    ]);
    let page = tab(&mut app, FriendsTab::All);
    assert_eq!(
        names(&page),
        [["Aaron".to_owned(), "Ada L.".to_owned(), "bea".to_owned()]]
    );
    let page = tab(&mut app, FriendsTab::Pending);
    assert_eq!(
        names(&page),
        vec![
            vec!["Bart".to_owned(), "cyrus".to_owned()],
            vec!["eve".to_owned()]
        ]
    );
}

#[test]
fn search_matches_nickname_and_username() {
    let mut app = with_relationships(&[
        relationship(ADA, 1, "ada", Some("Ada L."), None),
        relationship(ZED, 1, "zed", None, Some("Aaron")),
        relationship(CY, 3, "cy", Some("Cyrus"), None),
    ]);
    tab(&mut app, FriendsTab::All);
    // The nickname given, case-insensitively.
    let page = search(&mut app, "AARON");
    assert_eq!(names(&page), [["Aaron".to_owned()]]);
    assert_eq!(titles(&page), [("All friends".to_owned(), 1)]);
    // The username, behind a nickname.
    let page = search(&mut app, "zed");
    assert_eq!(names(&page), [["Aaron".to_owned()]]);
    // Across the two: `"{nickname} {username}"`.
    let page = search(&mut app, "aaron z");
    assert_eq!(names(&page), [["Aaron".to_owned()]]);
    // Trimmed.
    let page = search(&mut app, "  ada ");
    assert_eq!(names(&page), [["Ada L.".to_owned()]]);
    // The search follows the tab change (one field for every tab).
    let page = tab(&mut app, FriendsTab::Pending);
    assert_eq!(page.search, "  ada ");
    assert!(page.sections.is_empty());
    let page = search(&mut app, "cyr");
    assert_eq!(names(&page), [["Cyrus".to_owned()]]);
}

#[test]
fn search_placeholder_per_tab() {
    let mut app = people();
    let placeholder = |page: FriendsPageModel| page.search_placeholder;
    assert_eq!(
        placeholder(tab(&mut app, FriendsTab::Online)).as_deref(),
        Some("Search online friends")
    );
    assert_eq!(
        placeholder(tab(&mut app, FriendsTab::All)).as_deref(),
        Some("Search friends")
    );
    assert_eq!(
        placeholder(tab(&mut app, FriendsTab::Pending)).as_deref(),
        Some("Search pending requests")
    );
    assert_eq!(placeholder(tab(&mut app, FriendsTab::AddFriend)), None);
}

#[test]
fn empty_states_per_tab() {
    let empty = |page: &FriendsPageModel| {
        page.empty
            .as_ref()
            .map(|empty| (empty.title.clone(), empty.body.clone()))
    };
    let pair = |title: &str, body: &str| Some((title.to_owned(), body.to_owned()));

    // No friends at all: both friend tabs.
    let mut app = with_relationships(&[relationship(CY, 3, "cy", None, None)]);
    let no_friends = pair(
        "This friends list needs more power",
        "Where we're going, we need more friends.",
    );
    assert_eq!(empty(&tab(&mut app, FriendsTab::Online)), no_friends);
    assert_eq!(empty(&tab(&mut app, FriendsTab::All)), no_friends);
    // Searching does not change it.
    assert_eq!(empty(&search(&mut app, "x")), no_friends);

    // Friends, none online.
    let mut app = with_relationships(&[relationship(BEA, 1, "bea", None, None)]);
    let page = tab(&mut app, FriendsTab::Online);
    assert_eq!(
        empty(&page),
        pair(
            "Your friends are stuck in another timeline",
            "When they come online, they'll appear right here."
        )
    );
    assert!(page.sections.is_empty());
    // With a search: the search's empty state.
    let no_match = pair(
        "No friends match that search",
        "Try another name or check your spelling.",
    );
    assert_eq!(empty(&search(&mut app, "nobody")), no_match);
    assert_eq!(empty(&tab(&mut app, FriendsTab::All)), no_match);
    assert_eq!(empty(&search(&mut app, "")), None);

    // Pending.
    let mut app = with_relationships(&[relationship(BEA, 1, "bea", None, None)]);
    assert_eq!(
        empty(&tab(&mut app, FriendsTab::Pending)),
        pair(
            "No pending requests",
            "Pending friend requests show up here."
        )
    );
    let mut app = with_relationships(&[relationship(CY, 3, "cy", None, None)]);
    tab(&mut app, FriendsTab::Pending);
    assert_eq!(
        empty(&search(&mut app, "nobody")),
        pair(
            "No pending requests match that search",
            "Try a different name."
        )
    );

    // "Add friend" has none.
    assert_eq!(empty(&tab(&mut app, FriendsTab::AddFriend)), None);
}

#[test]
fn unknown_users_are_left_out_and_never_panic() {
    // `READY` strips the user; one never seen has no row (`if (!user) return null`).
    let mut app = logged_in();
    let list: Vec<Relationship> = serde_json::from_value(json!([
        {"id": "1554240000000000099", "type": 1, "nickname": null},
        {"id": "1554240000000000098", "type": 7, "nickname": null},
    ]))
    .expect("relationships");
    app.apply(CoreEvent::Api(ApiResult::Relationships(list)));
    let page = tab(&mut app, FriendsTab::All);
    assert!(page.sections.iter().all(|section| section.rows.is_empty()));
}

#[test]
fn add_friend_form_on_unique_username_instances() {
    let mut app = people();
    app.session.unique_usernames = true;
    let page = tab(&mut app, FriendsTab::AddFriend);
    let form = page.add_friend.expect("form");
    assert_eq!(form.placeholder, "Username");
    assert!(!matches!(form.status, Some(AddFriendStatus::Sending)));
}
