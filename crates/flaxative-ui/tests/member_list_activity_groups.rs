//! The Activity section by game (#1536, Charles 2026-12-02): members playing the same game
//! share one card, the game's name and picture once and one tight row per player (a 16 px
//! avatar, the name cut before the clock, the player's own clock right-aligned in monospace);
//! a game of one player keeps the card of before; past six players "+N more" lists every
//! player of that game and "Show less" goes back; each row opens its member's profile and
//! menu; the section's bookkeeping counts the cards as drawn; hostile input stays bounded.

use flaxative_core::App;
use flaxative_core::CoreEvent;
use flaxative_core::games::groups::PlayKey;
use flaxative_core::notif_settings::Clock;
use flaxative_ui::Local;
use flaxative_ui::screens::main::member_list::{self, ListKind, MemberViewport};
use flaxative_ui::screens::main::{
    self, MemberGroupModel, MemberListModel, media, menus, status_popout,
};
use flaxative_ui::widgets::game_icon::ICON_REQUEST;
use fluxer_proto::models::{GameIcon, IconHash, IconSource};
use fluxer_proto::{Snowflake, Timestamp};
use iced::{Point, Rectangle, mouse};
use serde_json::{Value, json};

mod common;
mod headless;
use common::{GENERAL, GUILD, app_with_history, dispatch};
use headless::{Harness, pixel};

/// 2026-11-21T19:00:00Z.
const T0: i64 = 1_795_287_600_000;
const FIRST: u64 = 1_554_250_000_000_000_000;
/// The list's left padding; a card's padding (12 px at the sides, 6 px above and below); the
/// section's header (32 px); the 48 px picture and the 12 px before it; a row of a game's
/// card (18 px) and the game's line (18 px).
const LIST_X: f32 = 8.0;
const PAD_X: f32 = 12.0;
const PAD_Y: f32 = 6.0;
const HEADER: f32 = 32.0;
const TILE: f32 = 48.0;
const ROW: f32 = 18.0;
const GAME_LINE: f32 = 18.0;
/// Where a game card's text ends: before the picture and its 12 px.
const TEXT_RIGHT: f32 = LIST_X + 248.0 - PAD_X - TILE - 12.0;

fn ts(ms: i64) -> Timestamp {
    Timestamp::from_unix_millis(ms).expect("a timestamp")
}

/// A player: name, game, minutes played (none: no start) and icon hash.
#[derive(Clone)]
struct Player {
    name: String,
    game: &'static str,
    minutes: Option<i64>,
    icon: Option<u64>,
}

fn p(name: &str, game: &'static str, minutes: Option<i64>, icon: Option<u64>) -> Player {
    Player {
        name: name.to_owned(),
        game,
        minutes,
        icon,
    }
}

/// Online members after the fixture's, the `i`th (id `FIRST + i`) as `players[i]` says; the
/// server has game icons, the clock at [`T0`].
fn players(players: &[Player]) -> App {
    let mut app = app_with_history(Vec::new());
    app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
    app.session.game_icons = true;
    let count = players.len() as u64;
    let items: Vec<Value> = std::iter::once(json!({"group": {"id": "online", "count": count}}))
        .chain(players.iter().enumerate().map(|(i, player)| {
            let id = (FIRST + i as u64).to_string();
            let mut activity = json!({"type": 0, "name": player.game});
            if let Some(minutes) = player.minutes {
                activity["started_at"] = json!(T0 - minutes * 60_000);
            }
            if let Some(icon) = player.icon {
                activity["icon"] = json!({"source": "steam", "hash": format!("{icon:016x}")});
            }
            json!({"member": {
                "user": {
                    "id": id, "username": format!("user{i:04}"), "discriminator": "0000",
                    "global_name": player.name, "avatar": null, "bot": false, "system": false,
                    "flags": 0,
                },
                "nick": null, "avatar": null, "roles": [],
                "joined_at": "2026-10-02T18:04:11.000Z", "mute": false, "deaf": false,
                "presence": {
                    "user": {"id": id}, "status": "online", "custom_status": null,
                    "activities": [activity],
                },
            }})
        }))
        .collect();
    let frame = json!({
        "op": 0,
        "t": "GUILD_MEMBER_LIST_UPDATE",
        "d": {
            "guild_id": GUILD.0.to_string(),
            "id": GENERAL.0.to_string(),
            "channel_id": GENERAL.0.to_string(),
            "member_count": count,
            "online_count": count,
            "groups": [{"id": "online", "count": count}],
            "ops": [{"op": "SYNC", "range": [0, count], "items": items}],
        },
    });
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
    app
}

/// Every group of `app`'s list, every row of it.
fn groups(app: &App) -> Vec<MemberGroupModel> {
    common::whole_list(app)
}

/// `app`'s community list as the screen builds it for `local`: its Activity section draws on
/// rows 0–99 (member list ranges spec §5.5).
fn community(app: &App, local: &Local) -> MemberListModel {
    match main::model_with(app, &local.member_list).members {
        Some(main::Members::Community(list)) => list,
        other => panic!("not a community's list: {other:?}"),
    }
}

fn list<'a>(
    app: &App,
    groups: &'a [MemberGroupModel],
    local: &Local,
) -> flaxative_ui::Element<'a, main::Message> {
    member_list::view_groups(
        app,
        groups,
        ListKind::Community,
        &local.media,
        &local.fonts,
        &local.member_list,
        Some(GUILD),
        Some(GENERAL),
    )
}

/// The texts of the Activity section (above `section` px) of `app`'s list, with their bounds.
fn section_texts(app: &App, local: &Local) -> Vec<(String, Rectangle)> {
    let groups = groups(app);
    let section = member_list::players_height(
        &community(app, local).players,
        local.member_list.expansion(),
    );
    let mut harness = Harness::new();
    let mut frame = harness.frame(list(app, &groups, local));
    harness
        .placed(&mut frame)
        .into_iter()
        .filter(|(_, bounds)| bounds.y < section)
        .collect()
}

fn find<'p>(placed: &'p [(String, Rectangle)], text: &str) -> Vec<&'p Rectangle> {
    placed
        .iter()
        .filter(|(shown, _)| shown == text)
        .map(|(_, bounds)| bounds)
        .collect()
}

/// Three players of "Example Quest" (icon 1; Bea's under another name the server stores the
/// same icon for), one of "Example Racer" (icon 2).
fn quest_party() -> App {
    players(&[
        p("Ada", "Example Quest", Some(5), Some(1)),
        p("Bea", "Example Quest II", Some(107), Some(1)),
        p("Cy", "Example Racer", Some(2), Some(2)),
        p("Dee", "Example Quest", None, Some(1)),
    ])
}

/// The top of a game card's row `index` in the first card (at the section's top).
fn row_top(index: usize) -> f32 {
    HEADER + PAD_Y + GAME_LINE + ROW * index as f32
}

#[test]
fn a_shared_game_is_one_card_with_a_row_per_player() {
    let app = quest_party();
    let groups = groups(&app);
    let cards = member_list::activity_groups(&groups);
    let names: Vec<Vec<&str>> = cards
        .iter()
        .map(|card| card.members.iter().map(|m| m.name.as_str()).collect())
        .collect();
    // The game of three first, the longest playing first, no start last; then the single.
    assert_eq!(names, [vec!["Bea", "Ada", "Dee"], vec!["Cy"]]);
    let placed = section_texts(&app, &Local::default());
    assert_eq!(find(&placed, "Activity — 4").len(), 1, "{placed:?}");
    // The game's name once, from its longest player, on the card's first line.
    let game = find(&placed, "Example Quest II");
    assert_eq!(game.len(), 1, "{placed:?}");
    assert_eq!((game[0].x, game[0].y), (LIST_X + PAD_X, HEADER + PAD_Y));
    assert!(find(&placed, "Example Quest").is_empty(), "{placed:?}");
    // A row per player after the 16 px avatar and 6 px, 18 px apart, the name on the row's
    // whole height (centred in it).
    for (index, name) in ["Bea", "Ada", "Dee"].into_iter().enumerate() {
        let shown = find(&placed, name);
        assert_eq!(shown.len(), 1, "{name}: {placed:?}");
        assert_eq!(shown[0].x, LIST_X + PAD_X + 16.0 + 6.0, "{name}");
        assert!(
            (shown[0].y - row_top(index)).abs() < 0.01 && shown[0].height == ROW,
            "{name}: {:?}",
            shown[0]
        );
    }
    // Each player's own clock (Dee has no start: none).
    assert_eq!(find(&placed, "1:47:00").len(), 1, "{placed:?}");
    assert_eq!(find(&placed, "5:00").len(), 1, "{placed:?}");
    // The card: the game's line and three rows (72 px), 6 px above and below: 84 px; then
    // 8 px and the single card (60 px).
    assert_eq!(member_list::card_height(3, false), 84.0);
    assert_eq!(
        member_list::activity_height(&groups, false),
        HEADER + 84.0 + 8.0 + 60.0
    );
    // Cy's card is today's card: his name on its first line, the game on the second.
    let cy = find(&placed, "Cy");
    let racer = find(&placed, "Example Racer");
    let second = HEADER + 84.0 + 8.0;
    assert_eq!((cy.len(), racer.len()), (1, 1), "{placed:?}");
    assert_eq!(cy[0].y, second + PAD_Y);
    assert_eq!(racer[0].y, second + PAD_Y + 16.0);
}

#[test]
fn two_players_make_a_card_as_tall_as_the_picture_allows() {
    // The game's line and two rows (54 px) are taller than the 48 px picture: 66 px.
    assert_eq!(member_list::card_height(2, false), 66.0);
    // One player: today's card, 60 px, collapsed or not.
    assert_eq!(member_list::card_height(1, false), member_list::CARD_HEIGHT);
    assert_eq!(member_list::card_height(1, true), member_list::CARD_HEIGHT);
    assert_eq!(member_list::CARD_HEIGHT, 60.0);
}

#[test]
fn the_clocks_line_up_at_the_rows_right_end() {
    let app = players(&[
        p("Ada", "Example Quest", Some(1), Some(1)),
        p("Bea", "Example Quest", Some(107), Some(1)),
        p("Cy", "Example Quest", Some(30), Some(1)),
    ]);
    let placed = section_texts(&app, &Local::default());
    let clocks: Vec<&Rectangle> = ["1:47:00", "30:00", "1:00"]
        .into_iter()
        .map(|clock| *find(&placed, clock).first().expect(clock))
        .collect();
    for clock in &clocks {
        assert!(
            (clock.x + clock.width - TEXT_RIGHT).abs() < 0.5,
            "the clock ends where the text column does: {clock:?}"
        );
    }
    // Monospace: each digit as wide, so the colons line up too.
    let per_char = clocks[0].width / 7.0;
    assert!((clocks[1].width - per_char * 5.0).abs() < 0.5, "{clocks:?}");
    assert!((clocks[2].width - per_char * 4.0).abs() < 0.5, "{clocks:?}");
}

#[test]
fn a_long_name_is_cut_before_the_clock() {
    let long = "Bartholomew Montgomery-Fitzwilliam the Third of Somewhere Far";
    let app = players(&[
        p(long, "Example Quest", Some(107), Some(1)),
        p("Ada", "Example Quest", Some(1), Some(1)),
    ]);
    let placed = section_texts(&app, &Local::default());
    let clock = *find(&placed, "1:47:00").first().expect("the clock");
    let cut: Vec<&(String, Rectangle)> = placed
        .iter()
        .filter(|(text, _)| text.starts_with("Bartho") && text.ends_with('…'))
        .collect();
    assert_eq!(cut.len(), 1, "{placed:?}");
    let name = cut[0].1;
    assert!(
        name.x + name.width <= clock.x - 8.0 + 0.5,
        "{name:?} reaches into the clock's 8 px: {clock:?}"
    );
    // A long game name is cut before the picture.
    let game = "Example Quest: The Extraordinarily Long Anniversary Edition of Everything";
    let app = players(&[
        p("Ada", game, Some(107), Some(1)),
        p("Bea", game, Some(1), Some(1)),
    ]);
    let placed = section_texts(&app, &Local::default());
    let shown = placed
        .iter()
        .find(|(text, _)| text.starts_with("Example Quest") && text.ends_with('…'))
        .expect("the game cut");
    assert!(shown.1.x + shown.1.width <= TEXT_RIGHT + 0.5, "{shown:?}");
}

/// Nine players of one game, and seven of another.
fn crowds() -> App {
    let mut list: Vec<Player> = (0..9)
        .map(|i| {
            p(
                &format!("Quester {i}"),
                "Example Quest",
                Some(100 - i),
                Some(1),
            )
        })
        .collect();
    list.extend((0..7).map(|i| {
        p(
            &format!("Racer {i}"),
            "Example Racer",
            Some(50 - i),
            Some(2),
        )
    }));
    players(&list)
}

#[test]
fn past_six_players_more_lists_them_all_and_show_less_goes_back() {
    let app = crowds();
    let groups = groups(&app);
    let mut local = Local::default();
    let placed = section_texts(&app, &local);
    let questers = |placed: &[(String, Rectangle)]| {
        placed
            .iter()
            .filter(|(text, _)| text.starts_with("Quester"))
            .count()
    };
    assert_eq!(questers(&placed), 6, "{placed:?}");
    assert_eq!(find(&placed, "+3 more").len(), 1, "{placed:?}");
    assert_eq!(find(&placed, "+1 more").len(), 1, "{placed:?}");
    // The game's line, six rows and the "+3 more" row: 144 px, and 6 px above and below.
    assert_eq!(member_list::card_height(9, false), 156.0);
    let more = find(&placed, "+3 more")[0];
    assert_eq!(more.x, LIST_X + PAD_X + 16.0 + 6.0, "where the names start");
    assert!((more.y - (row_top(6) + 1.0)).abs() < 0.01, "{more:?}");
    // Its press expands this game's card only.
    let mut harness = Harness::new();
    let mut frame = harness.frame(list(&app, &groups, &local));
    let pressed = harness.click(
        &mut frame,
        Point::new(100.0, row_top(6) + 9.0),
        mouse::Button::Left,
    );
    let quest = PlayKey::Icon(
        IconSource::Steam,
        IconHash::parse(&format!("{:016x}", 1)).expect("hash"),
    );
    let expand = main::Message::MemberListGameExpanded {
        key: quest.clone(),
        expanded: true,
    };
    assert!(pressed.contains(&expand), "{pressed:?}");
    // The message names no game in its `Debug`.
    let debug = format!("{expand:?}");
    assert!(
        !debug.contains("Quest") && !debug.contains("0000000000000001"),
        "{debug}"
    );
    let _ = main::update(&mut local, expand, &app);
    assert!(local.member_list.game_expanded(&quest));
    let placed = section_texts(&app, &local);
    assert_eq!(questers(&placed), 9, "{placed:?}");
    assert_eq!(find(&placed, "Show less").len(), 1, "{placed:?}");
    assert_eq!(
        find(&placed, "+1 more").len(),
        1,
        "the other card stays: {placed:?}"
    );
    assert_eq!(member_list::card_height(9, true), 18.0 + 10.0 * 18.0 + 12.0);
    assert_eq!(
        member_list::activity_height(&groups, local.member_list.expansion()),
        HEADER + 210.0 + 8.0 + member_list::card_height(7, false)
    );
    // "Show less", where "+3 more" moved to, collapses it again.
    let mut harness = Harness::new();
    let mut frame = harness.frame(list(&app, &groups, &local));
    let pressed = harness.click(
        &mut frame,
        Point::new(100.0, row_top(9) + 9.0),
        mouse::Button::Left,
    );
    let collapse = main::Message::MemberListGameExpanded {
        key: quest.clone(),
        expanded: false,
    };
    assert!(pressed.contains(&collapse), "{pressed:?}");
    let _ = main::update(&mut local, collapse, &app);
    assert!(!local.member_list.game_expanded(&quest));
    assert_eq!(questers(&section_texts(&app, &local)), 6);
}

#[test]
fn the_window_remembers_a_bounded_number_of_expanded_games() {
    let mut state = member_list::State::default();
    for n in 0..100 {
        state.set_game_expanded(PlayKey::Name(format!("Game {n}")), true);
    }
    assert!(!state.game_expanded(&PlayKey::Name("Game 0".to_owned())));
    assert!(state.game_expanded(&PlayKey::Name("Game 99".to_owned())));
    assert_eq!(
        state.expansion().games.len(),
        member_list::MAX_EXPANDED_GAMES
    );
}

/// What a left click and a right press at `at` publish.
fn click_and_menu(
    app: &App,
    at: Point,
) -> (
    Option<(Snowflake, Rectangle)>,
    Option<menus::Target>,
    Vec<main::Message>,
) {
    let groups = groups(app);
    let local = Local::default();
    let mut harness = Harness::new();
    let mut frame = harness.frame(list(app, &groups, &local));
    let moved = iced::Event::Mouse(mouse::Event::CursorMoved { position: at });
    let hovered = harness.event(&mut frame, at, &moved);
    let left = harness.click(&mut frame, at, mouse::Button::Left);
    let profile = left.iter().find_map(|message| match message {
        main::Message::OpenProfile {
            user_id, bounds, ..
        } => Some((*user_id, *bounds)),
        _ => None,
    });
    let right = harness.click(&mut frame, at, mouse::Button::Right);
    let menu = right.iter().find_map(|message| match message {
        main::Message::Menus(menus::Message::Open { target, .. }) => Some(*target),
        _ => None,
    });
    (profile, menu, hovered)
}

#[test]
fn each_row_opens_its_members_profile_and_menu() {
    let app = quest_party();
    let ada = Snowflake(FIRST);
    // Ada's row is the second.
    let (profile, menu, hovered) = click_and_menu(&app, Point::new(60.0, row_top(1) + 9.0));
    let (user, bounds) = profile.expect("a profile");
    assert_eq!(user, ada);
    // Anchored to the row: the text column, 18 px tall.
    assert_eq!(
        (bounds.x, bounds.y, bounds.width, bounds.height),
        (LIST_X + PAD_X, row_top(1), TEXT_RIGHT - LIST_X - PAD_X, ROW)
    );
    match menu {
        Some(menus::Target::User(context)) => {
            assert_eq!(context.user_id, ada);
            assert_eq!(context.guild_id, Some(GUILD));
            assert_eq!(context.channel_id, Some(GENERAL));
        }
        other => panic!("the user menu: {other:?}"),
    }
    let target = media::Hovered::ActivityCard(ada);
    assert!(
        hovered
            .iter()
            .any(|message| matches!(message, main::Message::Hover(t) if *t == target)),
        "{hovered:?}"
    );
    // The game's line and the picture: nothing opens.
    for at in [
        Point::new(60.0, HEADER + PAD_Y + 9.0),
        Point::new(TEXT_RIGHT + 30.0, HEADER + PAD_Y + 20.0),
    ] {
        let (profile, menu, hovered) = click_and_menu(&app, at);
        assert_eq!((profile, menu), (None, None), "{at:?}");
        assert!(
            !hovered
                .iter()
                .any(|message| matches!(message, main::Message::Hover(_))),
            "{at:?}: {hovered:?}"
        );
    }
    // The hovered row is highlighted, not the card.
    let groups = groups(&app);
    let draw = |local: &Local| {
        let mut harness = Harness::new();
        let frame = harness.frame(list(&app, &groups, local));
        harness.draw(&frame, Point::new(800.0, 500.0), "activity_group_row")
    };
    let idle = draw(&Local::default());
    let mut lit = Local::default();
    lit.media.hover(target);
    let lit = draw(&lit);
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (x, row1, row0) = (
        (TEXT_RIGHT - 4.0) as usize,
        (row_top(1) + 2.0) as usize,
        (row_top(0) + 2.0) as usize,
    );
    assert_ne!(pixel(&idle, x, row1), pixel(&lit, x, row1), "Ada's row lit");
    assert_eq!(pixel(&idle, x, row0), pixel(&lit, x, row0), "Bea's not");
}

#[test]
fn a_player_who_leaves_leaves_the_card_and_one_left_is_todays_card() {
    let two = players(&[
        p("Ada", "Example Quest", Some(5), Some(1)),
        p("Bea", "Example Quest", Some(107), Some(1)),
    ]);
    let groups_two = groups(&two);
    assert_eq!(member_list::activity_groups(&groups_two).len(), 1);
    let before = member_list::activity_height(&groups_two, false);
    // Bea stops playing.
    let mut one = two;
    let update = json!({
        "op": 0, "t": "PRESENCE_UPDATE",
        "d": {
            "user": {"id": (FIRST + 1).to_string()}, "guild_id": GUILD.0.to_string(),
            "status": "online", "custom_status": null, "activities": [],
        },
    });
    one.apply(CoreEvent::Gateway(dispatch(&update.to_string())));
    let groups_one = groups(&one);
    let cards = member_list::activity_groups(&groups_one);
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].members.len(), 1);
    // The section shrinks by the card's change only (66 px to 60 px).
    let after = member_list::activity_height(&groups_one, false);
    assert_eq!(before - after, 6.0);
    // Today's card: the name on the first line, the game on the second.
    let placed = section_texts(&one, &Local::default());
    let ada = find(&placed, "Ada");
    let game = find(&placed, "Example Quest");
    assert_eq!((ada.len(), game.len()), (1, 1), "{placed:?}");
    assert_eq!(ada[0].y, HEADER + PAD_Y);
    assert_eq!(game[0].y, HEADER + PAD_Y + 16.0);
}

#[test]
fn hundreds_in_one_game_stay_bounded() {
    let long = "W".repeat(400);
    let list: Vec<Player> = (0..400)
        .map(|i| {
            p(
                &format!("{long}{i}"),
                "Example Quest",
                Some(1_000 - i),
                Some(1),
            )
        })
        .collect();
    let app = players(&list);
    let groups = groups(&app);
    let mut local = Local::default();
    // The section draws on rows 0–99 (member list ranges spec §5.5): fewer than 100 of the
    // 400 (the fixture's own members take a few of those rows). Collapsed: six rows and
    // "+N more"; nothing reaches past the text column.
    let section = community(&app, &local);
    let players = section.players.len();
    assert!((90..100).contains(&players), "{players}");
    let placed = section_texts(&app, &local);
    let more = format!("+{} more", players - 6);
    assert_eq!(find(&placed, &more).len(), 1, "{placed:?}");
    for (text, bounds) in &placed {
        if text.starts_with('W') {
            assert!(bounds.x + bounds.width <= TEXT_RIGHT + 0.5, "{bounds:?}");
        }
    }
    assert_eq!(
        member_list::players_height(&section.players, false),
        HEADER + 156.0
    );
    // Expanded: every row, and only the rows near the viewport ask for their avatars.
    let quest = member_list::activity_groups(&groups)[0].key.clone();
    let _ = main::update(
        &mut local,
        main::Message::MemberListGameExpanded {
            key: quest,
            expanded: true,
        },
        &app,
    );
    assert_eq!(
        member_list::players_height(&section.players, local.member_list.expansion()),
        HEADER + 18.0 + (players + 1) as f32 * 18.0 + 12.0
    );
    let viewport = MemberViewport {
        offset_y: 0.0,
        height: 600.0,
    };
    let near = member_list::near_player_cards(&section, viewport, local.member_list.expansion());
    // The viewport and one screen below it (1 200 px) of 18 px rows from 56 px: 64.
    assert_eq!(near.len(), 64);
    // Lower down, the first player (the card's picture) and the rows near there only.
    let viewport = MemberViewport {
        offset_y: 1_200.0,
        height: 600.0,
    };
    let near = member_list::near_player_cards(&section, viewport, local.member_list.expansion());
    // A screen above to a screen below (1 800 px): at most 100 rows, and the first player.
    assert!(near.len() <= 100, "{}", near.len());
    assert!(near.len() < section.players.len(), "{}", near.len());
    assert_eq!(near[0].user_id, Snowflake(FIRST));
}

#[test]
fn one_picture_per_game() {
    let app = quest_party();
    let model = main::model(&app);
    let local = Local::default();
    let url = |hash: u64| {
        let endpoints = status_popout::endpoints(&app).expect("logged in");
        let icon = GameIcon {
            source: IconSource::Steam,
            hash: IconHash::parse(&format!("{hash:016x}")).expect("hash"),
            cover: None,
        };
        flaxative_core::media_urls::game_icon(endpoints, &icon, ICON_REQUEST).expect("a host")
    };
    assert_eq!(
        media::game_icons_wanted(&model, &app, &local),
        [url(1), url(2)]
    );
}
