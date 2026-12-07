//! The main screen's model and message mapping, without a window: what the screen shows is
//! `main::model(&App)`, what it emits is `main::Message::into_action`. The store is driven
//! through `App::apply` with the scrubbed fixtures in `fixtures/`.

use flaxative_core::selectors::sidebar::ChannelIcon;
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use flaxative_ui::screens::main::{self, Message, acronym};
use fluxer_proto::{GatewayEvent, Snowflake, UserStatus};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");
const MEMBER_LIST: &str = include_str!("../../../fixtures/gateway/guild_member_list_update.json");

/// "Forked", owned by the fixture user.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The second guild of `READY`: an unavailable stub.
const OUTAGE_GUILD: Snowflake = Snowflake(1_554_245_914_976_059_393);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);

/// A sidebar row as the tests compare it: id, name, kind.
type ChannelRow<'a> = (Snowflake, &'a str, ChannelIcon);
/// A member row as the tests compare it: id, name, status.
type MemberRow<'a> = (Snowflake, &'a str, &'a UserStatus);

/// The dispatch in a fixture frame (`{"op": 0, "t": ..., "d": ...}`).
fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

fn user(app: &mut App, action: UserAction) {
    app.apply(CoreEvent::User(action));
}

/// An app logged in as the fixture user (charlie) that has seen the `READY` fixture.
fn ready_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    app
}

#[test]
fn main_model_marks_selected_guild_and_channel() {
    let mut app = ready_app();

    // Nothing selected yet: the DM list is open.
    let model = main::model(&app);
    assert!(model.home.selected);
    assert!(model.guilds.iter().all(|guild| !guild.selected));
    assert_eq!(
        model.guilds.iter().map(|g| g.id).collect::<Vec<_>>(),
        [GUILD, OUTAGE_GUILD],
        "rail order follows guild_positions"
    );
    assert_eq!(model.header.channel_name, None);

    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let model = main::model(&app);

    assert!(!model.home.selected);
    let selected: Vec<_> = model.guilds.iter().filter(|g| g.selected).collect();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].id, GUILD);
    assert_eq!(selected[0].name, "Forked");

    assert_eq!(model.sidebar.title, "Forked");
    assert_eq!(model.sidebar.width, 320);
    let channels: Vec<_> = model
        .sidebar
        .sections
        .iter()
        .flat_map(|section| &section.channels)
        .collect();
    let selected: Vec<_> = channels.iter().filter(|c| c.selected).collect();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].id, GENERAL);
    assert_eq!(selected[0].name, "general");

    assert_eq!(model.header.channel_name.as_deref(), Some("general"));
    assert_eq!(model.header.topic.as_deref(), Some("Say hello"));
    assert_eq!(model.header.icon, Some(ChannelIcon::Text));
}

#[test]
fn sidebar_lists_the_channel_tree_with_kinds() {
    let mut app = ready_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    let model = main::model(&app);

    let sections: Vec<(Option<&str>, Vec<ChannelRow<'_>>)> = model
        .sidebar
        .sections
        .iter()
        .map(|section| {
            (
                section.category.as_deref(),
                section
                    .channels
                    .iter()
                    .map(|c| (c.id, c.name.as_str(), c.icon))
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        sections,
        [
            // #staff hides itself from @everyone: the locked icon.
            (None, vec![(STAFF, "staff", ChannelIcon::TextLocked)]),
            (
                Some("Lobby"),
                vec![
                    (GENERAL, "general", ChannelIcon::Text),
                    (NEWS, "news", ChannelIcon::Announcement),
                    (HANGOUT, "Hangout", ChannelIcon::Voice),
                ]
            ),
        ]
    );
    // No channel is open in this guild, so the header is empty.
    assert_eq!(model.header.channel_name, None);
    assert_eq!(model.header.topic, None);
}

#[test]
fn unread_and_mentions_reach_the_rail_and_the_sidebar() {
    let mut app = ready_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    let model = main::model(&app);

    // #general: last message ...0002, read up to ...0001, one mention.
    let forked = &model.guilds[0];
    assert!(forked.unread);
    assert_eq!(forked.mentions, 1);
    let general = model.sidebar.sections[1]
        .channels
        .iter()
        .find(|c| c.id == GENERAL)
        .expect("#general");
    assert!(general.unread);
    assert_eq!(general.mentions, 1);
    let staff = &model.sidebar.sections[0].channels[0];
    assert!(!staff.unread);
    assert_eq!(staff.mentions, 0);

    // The unavailable guild has nothing to report.
    assert!(!model.guilds[1].unread);
    assert_eq!(model.guilds[1].mentions, 0);
    assert!(model.guilds[1].unavailable);

    // The DM with ada is read up to its last message.
    assert_eq!(model.home.mentions, 0);
    assert!(!model.home.unread);
}

#[test]
fn dm_list_is_the_sidebar_when_no_guild_is_selected() {
    let mut app = ready_app();
    let model = main::model(&app);
    assert_eq!(model.sidebar.title, "Direct Messages");
    assert!(model.sidebar.sections.is_empty());
    let dms = model.sidebar.dms.as_ref().expect("the DM list");
    assert_eq!(dms.len(), 1);
    assert_eq!(dms[0].channel_id, DM);
    assert_eq!(dms[0].name, "Ada L.", "a DM is named after the other user");
    // DMs have no member list.
    assert_eq!(model.members, None);

    user(&mut app, UserAction::SelectChannel(DM));
    let model = main::model(&app);
    assert_eq!(model.header.channel_name.as_deref(), Some("Ada L."));
    // A DM's header shows its picture; the icon is the store's fallback.
    assert_eq!(model.header.icon, Some(ChannelIcon::Text));
    assert_eq!(model.members, None);
}

#[test]
fn acronym_for_guild_without_icon() {
    assert_eq!(acronym("Forked"), "F");
    assert_eq!(acronym("Fluxer Native Client"), "FNC");
    assert_eq!(acronym("the quick brown fox jumps"), "tqbf", "at most 4");
    assert_eq!(acronym("  spaced   out  "), "so");
    assert_eq!(acronym("Bob's Burgers"), "BB", "a possessive is not a word");
    assert_eq!(acronym("Bob’s Burgers"), "BB");
    assert_eq!(acronym("rust-lang"), "r-l", "punctuation is kept");
    assert_eq!(acronym("Élan Vital"), "ÉV");
    assert_eq!(acronym("日本 語"), "日語");
    assert_eq!(acronym("42 is the answer"), "4ita");
    assert_eq!(acronym(""), "?");
    assert_eq!(acronym("   "), "?");

    let mut app = ready_app();
    let model = main::model(&app);
    assert_eq!(model.guilds[0].acronym, "F");
    // A guild known only as an unavailable stub has no name.
    assert_eq!(model.guilds[1].acronym, "?");

    // The fixture guild has an animated icon (`a_` hash): the model carries both variants;
    // the acronym stays as the placeholder while it loads.
    let icon = model.guilds[0].icon.as_ref().expect("an icon");
    assert_eq!(
        icon.still.as_str(),
        "https://fluxer.forked.io/media/icons/1554245914976059392/8e1f2d3c4b5a6978.webp?size=160"
    );
    assert_eq!(
        icon.animated.as_ref().map(Url::as_str),
        Some(
            "https://fluxer.forked.io/media/icons/1554245914976059392/a_8e1f2d3c4b5a6978.webp?size=160&animated=true"
        )
    );

    let record = app.guilds.by_id.get_mut(&GUILD).expect("the guild");
    record.guild.icon = None;
    let model = main::model(&app);
    assert_eq!(model.guilds[0].icon, None);
    assert_eq!(model.guilds[0].acronym, "F");
}

#[test]
fn member_list_hidden_when_toggled_off() {
    let mut app = ready_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    let model = main::model(&app);
    assert!(model.header.members_open);

    let groups = model
        .members
        .expect("the member list is open by default")
        .groups();
    let summary: Vec<(&str, Vec<MemberRow<'_>>)> = groups
        .iter()
        .map(|group| {
            (
                group.label.as_str(),
                group
                    .members
                    .iter()
                    .map(|m| (m.user_id, m.name.as_str(), &m.status))
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (
                "Moderators",
                vec![(CHARLIE, "Charlie", &UserStatus::Online)]
            ),
            ("Online", vec![(ADA, "ada", &UserStatus::Idle)]),
            (
                "Offline",
                vec![(
                    Snowflake(1_554_240_000_000_000_003),
                    "relay",
                    &UserStatus::Offline
                )]
            ),
        ]
    );
    assert!(groups[0].members[0].owner, "charlie owns the guild");
    assert!(!groups[1].members[0].owner);

    user(&mut app, UserAction::ToggleMemberList);
    let model = main::model(&app);
    assert_eq!(model.members, None);
    assert!(!model.header.members_open);

    user(&mut app, UserAction::ToggleMemberList);
    assert!(main::model(&app).members.is_some());
}

/// The server's member list gives the groups, their order and the number in each header,
/// which counts the members whose rows are not loaded too.
#[test]
fn member_list_headers_count_what_the_server_says() {
    let mut app = ready_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut frame: Value = serde_json::from_str(MEMBER_LIST).expect("fixture frame");
    frame["d"]["groups"][2]["count"] = 250.into();
    frame["d"]["member_count"] = 252.into();
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("GUILD_MEMBER_LIST_UPDATE", frame["d"].clone())
            .expect("typed dispatch"),
    ));
    let groups = main::model(&app).members.expect("the member list").groups();
    let headers: Vec<(&str, u64, usize)> = groups
        .iter()
        .map(|group| (group.label.as_str(), group.count, group.members.len()))
        .collect();
    assert_eq!(
        headers,
        [("Moderators", 1, 1), ("Online", 1, 1), ("Offline", 250, 1)]
    );
}

#[test]
fn guild_that_comes_back_gets_its_name_and_acronym() {
    let mut app = ready_app();
    app.apply(CoreEvent::Gateway(dispatch(GUILD_CREATE)));
    let model = main::model(&app);
    let guild = &model.guilds[1];
    assert_eq!(guild.id, OUTAGE_GUILD);
    assert!(!guild.unavailable);
    assert!(!guild.name.is_empty());
    assert_eq!(guild.acronym, acronym(&guild.name));
}

#[test]
fn logged_out_app_has_an_empty_model() {
    let app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    let model = main::model(&app);
    assert!(model.guilds.is_empty());
    assert!(model.sidebar.sections.iter().all(|s| s.channels.is_empty()));
    assert_eq!(model.header.channel_name, None);
    assert_eq!(model.members, None);
}

#[test]
fn messages_map_to_user_actions() {
    assert!(matches!(
        Message::SelectGuild(Some(GUILD)).into_action(),
        Some(UserAction::OpenGuild(GUILD))
    ));
    assert!(matches!(
        Message::SelectGuild(None).into_action(),
        Some(UserAction::SelectGuild(None))
    ));
    assert!(matches!(
        Message::SelectChannel(GENERAL).into_action(),
        Some(UserAction::SelectChannel(GENERAL))
    ));
    assert!(matches!(
        Message::SidebarResized(275).into_action(),
        Some(UserAction::SidebarResized(275))
    ));
    assert!(matches!(
        Message::ToggleMembers.into_action(),
        Some(UserAction::ToggleMemberList)
    ));
    assert!(matches!(
        Message::OpenSettings.into_action(),
        Some(UserAction::OpenSettings(None))
    ));
}

/// #645: a click on a guild never opened before lands on a channel (its first viewable one
/// by position, as the original's guild route redirects), not on an empty main pane.
#[test]
fn rail_click_opens_a_channel_of_a_guild_never_opened() {
    let mut app = ready_app();
    assert_eq!(app.ui.selected_guild, None);
    let action = Message::SelectGuild(Some(GUILD))
        .into_action()
        .expect("a store action");
    user(&mut app, action);
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, Some(GENERAL));
}
