//! The game tile in the profile popout's and the profile modal's "Playing" card (game icons
//! client plan Task 7; spec §7.3, §11 D2; the larger tile of #1523): a 64 px tile, radius 8,
//! left of a column of the game's name and the time, only on a server that advertises game
//! icons: the cover picture (asked for at `size=128`), else the icon drawn enlarged (at its
//! largest, `size=64`), else the glyph; the card as today without the capability; the own
//! card's icon from the own lookup.

use flaxative_core::games::icons::SteamAppId;
use flaxative_core::games::{
    GameKey, GamesAction, GamesEvent, GamesSettingChange, SeenGame, Source,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{ApiResult, App, CoreEvent, ProfileAnchor, UserAction};
use flaxative_ui::Local;
use flaxative_ui::images::LoadedImage;
use flaxative_ui::screens::main::{self, media, profile_popout, status_popout};
use flaxative_ui::theme::Theme;
use flaxative_ui::widgets::game_icon::{COVER_REQUEST, GameIconSize, GameIconSlot, ICON_REQUEST};
use fluxer_proto::models::{GameIcon, IconHash, IconSource};
use fluxer_proto::{GatewayEvent, Snowflake, Timestamp};
use iced::{Point, Rectangle};
use serde_json::Value;
use std::num::NonZeroU32;
use url::Url;

mod common;
mod headless;
use common::{ADA, CHARLIE, GUILD, app_with_history_in_zone, user};
use headless::{Harness, pixel};

const PRESENCE_ICON: &str =
    include_str!("../../../fixtures/gateway/presence_update_activity_icon.json");
const PROFILE: &str = include_str!("../../../fixtures/rest/user_profile.json");
const QUEST_HASH: &str = "3f9c0a7d12e4b8a6";
const QUEST_BLUE: [u8; 3] = [0x3b, 0x82, 0xf6];
/// The made-up cover picture of "Example Quest" (#1523).
const COVER_HASH: &str = "6a1e5c3b9d07f24e";
/// The card's tile and the room between it and the name.
const TILE: f32 = 64.0;
const GAP: f32 = 12.0;
/// 2026-11-21T19:00:00Z, 30 minutes after the fixture's start (the card reads `30:00`).
const T0: i64 = 1_795_287_600_000;
/// A made-up Steam app id for the user's own game.
const OWN_APP: u32 = 1_000_001;

fn ts(ms: i64) -> Timestamp {
    Timestamp::from_unix_millis(ms).expect("a timestamp")
}

fn quest_icon() -> GameIcon {
    GameIcon {
        source: IconSource::Steam,
        hash: IconHash::parse(QUEST_HASH).expect("hash"),
        cover: None,
    }
}

fn card_url(app: &App) -> Url {
    let endpoints = status_popout::endpoints(app).expect("logged in");
    flaxative_core::media_urls::game_icon(endpoints, &quest_icon(), ICON_REQUEST)
        .expect("a media host")
}

fn quest_with_cover() -> GameIcon {
    quest_icon().with_cover(IconHash::parse(COVER_HASH).expect("hash"))
}

fn card_cover_url(app: &App) -> Url {
    let endpoints = status_popout::endpoints(app).expect("logged in");
    flaxative_core::media_urls::game_cover(endpoints, &quest_with_cover(), COVER_REQUEST)
        .expect("a cover")
}

/// The icon slot of the card without a cover (an older server).
fn icon_slot(app: &App) -> GameIconSlot {
    GameIconSlot::Image {
        cover: None,
        icon: card_url(app),
    }
}

/// Logged in as charlie in #general at [`T0`], ada playing "Example Quest" with its icon as
/// `edit` leaves her presence; the server has game icons when `game_icons`.
fn app_with(game_icons: bool, edit: impl FnOnce(&mut Value)) -> App {
    let mut app = app_with_history_in_zone(0, Vec::new());
    app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
    app.session.game_icons = game_icons;
    let mut frame: Value = serde_json::from_str(PRESENCE_ICON).expect("fixture frame");
    edit(&mut frame["d"]);
    let event =
        GatewayEvent::from_dispatch("PRESENCE_UPDATE", frame["d"].clone()).expect("a presence");
    app.apply(CoreEvent::Gateway(event));
    app
}

fn open_popout(app: &mut App, user_id: u64) {
    user(
        app,
        UserAction::OpenProfile {
            user_id: Snowflake(user_id),
            guild_id: Some(GUILD),
            anchor: ProfileAnchor {
                x: 1024.0,
                y: 132.0,
                width: 248.0,
                height: 40.0,
            },
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: Snowflake(user_id),
        guild_id: Some(GUILD),
        profile: Box::new(serde_json::from_str(PROFILE).expect("profile fixture")),
    }));
}

/// The card of `user_id` drawn alone: its texts with their places, its pixels and its size.
struct Drawn {
    texts: Vec<(String, Rectangle)>,
    pixels: Vec<u8>,
    bounds: Rectangle,
}

fn draw_card(card: &profile_popout::ActivityCard, local: &Local) -> Drawn {
    let mut harness = Harness::new();
    let element: flaxative_ui::Element<'_, profile_popout::Message> =
        iced::widget::container(profile_popout::activity_card_view(card, &local.media))
            .width(300.0)
            .into();
    let mut frame = harness.frame(element);
    let texts = harness.placed(&mut frame);
    let bounds = frame.node().bounds();
    let pixels = harness.draw(&frame, Point::new(800.0, 500.0), "profile_game_icon_card");
    Drawn {
        texts,
        pixels,
        bounds,
    }
}

fn text_at<'a>(drawn: &'a Drawn, text: &str) -> &'a Rectangle {
    &drawn
        .texts
        .iter()
        .find(|(shown, _)| shown == text)
        .unwrap_or_else(|| panic!("no {text:?} in {:?}", drawn.texts))
        .1
}

fn close(actual: [u8; 4], expected: [u8; 3], what: &str) {
    let near = actual[..3]
        .iter()
        .zip(expected)
        .all(|(a, e)| a.abs_diff(e) <= 3);
    assert!(near, "{what}: {actual:?} is not {expected:?}");
}

#[test]
fn card_without_capability_is_todays_card() {
    // A server without game icons: the presence's icon is ignored, the card has no slot and
    // draws, pixel for pixel, as the card of a presence without an icon (the screenshot test
    // `activity_profile_card_icon_absent_without_capability_matches_golden` compares the
    // whole screen with `activity_profile_card`).
    let with_icon = app_with(false, |_| {});
    let without_icon = app_with(false, |d| {
        d["activities"][0]
            .as_object_mut()
            .expect("an activity")
            .remove("icon");
    });
    let card = profile_popout::activity_card(&with_icon, Snowflake(ADA)).expect("the card");
    assert_eq!(card.icon, None);
    let today = profile_popout::activity_card(&without_icon, Snowflake(ADA)).expect("the card");
    assert_eq!(card, today);
    let local = Local::default();
    assert_eq!(
        draw_card(&card, &local).pixels,
        draw_card(&today, &local).pixels
    );
    let mut open = with_icon.clone();
    open_popout(&mut open, ADA);
    assert!(media::game_icons_wanted(&main::model(&open), &open, &local).is_empty());
}

#[test]
fn card_line_is_64px_tall_with_the_enlarged_icon() {
    // An older server (no cover): the 32 px icon drawn on the 64 px tile.
    let app = app_with(true, |_| {});
    let card = profile_popout::activity_card(&app, Snowflake(ADA)).expect("the card");
    assert_eq!(card.icon, Some(icon_slot(&app)));
    assert_eq!(card.time.as_deref(), Some("30:00"));
    let today =
        profile_popout::activity_card(&app_with(false, |_| {}), Snowflake(ADA)).expect("the card");
    let mut local = Local::default();
    let glyph = draw_card(&card, &local);
    local
        .media
        .images
        .insert(card_url(&app), LoadedImage::Still(quest_picture()));
    let drawn = draw_card(&card, &local);
    let before = draw_card(&today, &local);
    // The name and the time on two 16 px lines beside the tile, 12 px from it, centred on
    // the 64 px tile: a 64 px line.
    assert_eq!(GameIconSize::Card.edge(), TILE);
    assert_eq!(GameIconSize::Card.radius(), 8.0);
    assert_eq!(profile_popout::CARD_ICON_GAP, GAP);
    let name = *text_at(&drawn, "Example Quest");
    let time = *text_at(&drawn, "30:00");
    assert_eq!(name.height, 16.0);
    assert_eq!(time.height, 16.0);
    assert_eq!(time.y, name.y + 16.0);
    assert_eq!(time.x, name.x);
    let title = *text_at(&drawn, "PLAYING");
    // The card's 14 px padding, the 64 px tile, 12 px.
    assert_eq!(name.x, title.x + TILE + GAP);
    // The card grows by the line's new height only: 64 px against today's line.
    let today_line = text_at(&before, "Example Quest").height;
    assert!(
        (drawn.bounds.height - before.bounds.height - (TILE - today_line)).abs() < 0.5,
        "{} vs {} (today's line {today_line})",
        drawn.bounds.height,
        before.bounds.height
    );
    // The tile: the icon once loaded, filling the 64 px (the Q's blue at the insides of its
    // corners), the glyph tile before; the same place, nothing else moved.
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (tile_x, tile_y) = (title.x as usize, (name.y - 16.0) as usize);
    for (dx, dy) in [(4, 4), (59, 4), (4, 59), (59, 59)] {
        close(
            pixel(&drawn.pixels, tile_x + dx, tile_y + dy),
            QUEST_BLUE,
            "the enlarged icon",
        );
    }
    let tertiary = Theme::DARK.colors().background_tertiary.into_rgba8();
    close(
        pixel(&glyph.pixels, tile_x + 4, tile_y + 32),
        [tertiary[0], tertiary[1], tertiary[2]],
        "the glyph tile",
    );
    assert_eq!(glyph.texts, drawn.texts, "the texts do not move");
}

#[test]
fn card_with_no_time_keeps_the_tile_size() {
    // A game without a start: the name alone beside the 64 px tile, centred on it.
    let app = app_with(true, |d| {
        d["activities"][0]
            .as_object_mut()
            .expect("an activity")
            .remove("started_at");
    });
    let card = profile_popout::activity_card(&app, Snowflake(ADA)).expect("the card");
    assert_eq!(card.time, None);
    let timed =
        profile_popout::activity_card(&app_with(true, |_| {}), Snowflake(ADA)).expect("the card");
    let local = Local::default();
    let (alone, both) = (draw_card(&card, &local), draw_card(&timed, &local));
    assert_eq!(
        alone.bounds.height, both.bounds.height,
        "the line stays 64 px"
    );
    let name = text_at(&alone, "Example Quest");
    // With a time, the two lines are centred: the name 16 px under the tile's top, so the
    // tile's middle is 16 px under the name's top.
    let line_top = text_at(&both, "Example Quest").y;
    let centre = name.y + name.height / 2.0;
    assert!(
        (centre - (line_top + 16.0)).abs() < 0.5,
        "the name centred on the tile: {name:?}, line at {line_top}"
    );
}

#[test]
fn added_game_shows_the_glyph_in_the_card() {
    let app = app_with(true, |d| {
        d["activities"][0]
            .as_object_mut()
            .expect("an activity")
            .remove("icon");
    });
    let card = profile_popout::activity_card(&app, Snowflake(ADA)).expect("the card");
    assert_eq!(card.icon, Some(GameIconSlot::Glyph));
    let mut open = app.clone();
    open_popout(&mut open, ADA);
    assert!(media::game_icons_wanted(&main::model(&open), &open, &Local::default()).is_empty());
}

#[test]
fn open_card_asks_for_its_cover_at_128() {
    // #1523: with a cover, the card and the member row ask for it at the same size, 128
    // (twice the card's 64 px; the row's 40 px tile minifies it): one download, one cache
    // entry, and the card shows it at once when the row has it. Neither asks for the icon
    // while the cover may still come.
    let mut app = app_with(true, |d| {
        d["activities"][0]["icon"]["cover"] = serde_json::json!(COVER_HASH);
    });
    let local = Local::default();
    let row_only = media::game_icons_wanted(&main::model(&app), &app, &local);
    assert_eq!(row_only.len(), 1, "{row_only:?}");
    assert_eq!(row_only[0].query(), Some("size=128"));
    open_popout(&mut app, ADA);
    let wanted = media::game_icons_wanted(&main::model(&app), &app, &local);
    let cover = card_cover_url(&app);
    assert_eq!(cover.query(), Some("size=128"));
    assert!(cover.path().ends_with(&format!("/{COVER_HASH}.webp")));
    assert_eq!(
        wanted,
        vec![cover.clone()],
        "the row's and the card's are one URL"
    );
    let card = profile_popout::activity_card(&app, Snowflake(ADA)).expect("the card");
    assert_eq!(
        card.icon,
        Some(GameIconSlot::Image {
            cover: Some(cover.clone()),
            icon: card_url(&app)
        })
    );
    // Drawn: the cover (its lower half darker than the icon's flat blue), even with the icon
    // loaded too.
    let mut local = Local::default();
    local
        .media
        .images
        .insert(card_url(&app), LoadedImage::Still(quest_picture()));
    local.media.images.insert(
        cover,
        LoadedImage::Still(fluxer_devserver::images::game_cover_picture(
            'Q', QUEST_BLUE,
        )),
    );
    let drawn = draw_card(&card, &local);
    let title = *text_at(&drawn, "PLAYING");
    let name = *text_at(&drawn, "Example Quest");
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (tile_x, tile_y) = (title.x as usize, (name.y - 16.0) as usize);
    let bottom = pixel(&drawn.pixels, tile_x + 32, tile_y + 58);
    assert!(
        bottom[2] > 90 && bottom[2] < 190 && bottom[2] > bottom[0] + 50,
        "the cover's darker blue: {bottom:?}"
    );
    // Just right of the tile, before the name: the card's background, not the picture.
    let gap = pixel(&drawn.pixels, tile_x + 64 + 4, tile_y + 58);
    assert!(gap[2] < 90, "the gap: {gap:?}");
}

#[test]
fn open_card_asks_for_its_icon_at_64() {
    let mut app = app_with(true, |_| {});
    let local = Local::default();
    // Closed: only the member row's icon, at its largest, 64 (no cover).
    let row_only = media::game_icons_wanted(&main::model(&app), &app, &local);
    assert!(
        row_only.iter().all(|url| url.query() == Some("size=64")),
        "{row_only:?}"
    );
    open_popout(&mut app, ADA);
    let wanted = media::game_icons_wanted(&main::model(&app), &app, &local);
    assert!(wanted.contains(&card_url(&app)), "{wanted:?}");
    assert_eq!(card_url(&app).query(), Some("size=64"));
    // The modal too.
    user(&mut app, UserAction::CloseProfile);
    user(
        &mut app,
        UserAction::OpenProfileModal {
            user_id: Snowflake(ADA),
            guild_id: Some(GUILD),
            tab: flaxative_core::ProfileTab::Overview,
        },
    );
    let wanted = media::game_icons_wanted(&main::model(&app), &app, &local);
    assert!(wanted.contains(&card_url(&app)), "{wanted:?}");
}

#[test]
fn own_card_shows_the_looked_up_icon() {
    // The user plays a Steam game: the own card has the glyph until the own lookup answers
    // (Task 3), then the icon.
    let mut app = app_with(true, |_| {});
    app.session.presence_activities = true;
    user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Detect(true))),
    );
    let quest = SeenGame {
        key: GameKey::Steam(OWN_APP),
        name: "Example Quest".to_owned(),
        source: Source::Steam,
        pids: vec![7],
        started_ms: None,
    };
    for at in [T0, T0 + 15_000] {
        app.notif_settings.set_clock(Clock::Fixed(ts(at)));
        app.apply(CoreEvent::Games(GamesEvent::Scan {
            at_ms: u64::try_from(at).expect("after 1970"),
            games: vec![quest.clone()],
        }));
    }
    let me = Snowflake(CHARLIE);
    let card = profile_popout::activity_card(&app, me).expect("the own card");
    assert_eq!(card.icon, Some(GameIconSlot::Glyph), "before the answer");
    let request = app
        .own_game_icons
        .request_of(NonZeroU32::new(OWN_APP).expect("not zero"))
        .expect("the lookup on its way");
    app.apply(CoreEvent::Api(ApiResult::OwnGameIcon {
        id: request,
        app_id: SteamAppId::new(NonZeroU32::new(OWN_APP).expect("not zero")),
        icon: Some(quest_icon()),
    }));
    let card = profile_popout::activity_card(&app, me).expect("the own card");
    assert_eq!(card.icon, Some(icon_slot(&app)));
    open_popout(&mut app, CHARLIE);
    let wanted = media::game_icons_wanted(&main::model(&app), &app, &Local::default());
    assert!(wanted.contains(&card_url(&app)), "{wanted:?}");
}

#[test]
fn modal_uses_the_same_card() {
    // The modal's overview draws the popout's card: the same texts, the name and the time
    // stacked beside the tile.
    let mut app = app_with(true, |_| {});
    user(
        &mut app,
        UserAction::OpenProfileModal {
            user_id: Snowflake(ADA),
            guild_id: Some(GUILD),
            tab: flaxative_core::ProfileTab::Overview,
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: Snowflake(ADA),
        guild_id: Some(GUILD),
        profile: Box::new(serde_json::from_str(PROFILE).expect("profile fixture")),
    }));
    let local = Local::default();
    let mut harness = Harness::sized(iced::Size::new(1280.0, 1024.0));
    let mut frame = harness.frame(flaxative_ui::view(&app, &local));
    let placed = harness.placed(&mut frame);
    // The modal's card, drawn over the member list (whose row names the game too).
    let find = |text: &str| {
        placed
            .iter()
            .rev()
            .find(|(shown, _)| shown == text)
            .unwrap_or_else(|| panic!("no {text:?} in the modal"))
            .1
    };
    let (name, time, title) = (find("Example Quest"), find("30:00"), find("PLAYING"));
    assert!((time.y - (name.y + 16.0)).abs() < 0.01, "{name:?} {time:?}");
    assert!((time.x - name.x).abs() < 0.01);
    assert!((name.x - (title.x + TILE + GAP)).abs() < 0.01);
}

/// The Q icon as the devserver serves it.
fn quest_picture() -> image::RgbaImage {
    fluxer_devserver::images::game_icon_picture('Q', QUEST_BLUE)
}
