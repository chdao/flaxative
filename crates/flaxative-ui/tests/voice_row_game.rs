//! The game's tile on the sidebar's voice rows (game icons spec §7.9, Charles 2026-11-29: "in a
//! voice channel, instead of having the name of the game show, we should only show the icon
//! like on discord"): a playing participant's row is as tall as any other and has no text of
//! the game; at its right end, left of the state icons, the game's picture as an 18 px circle
//! (the icon first, else the cover, else the bare controller), the game's name as its
//! tooltip; the name gives way first, and with less than `MIN_NAME_ROOM` left for it the tile
//! is left out. The pictures are asked for only for the rows near the sidebar's viewport (the
//! tiles' sensors), each URL once, shared with the member list's.
//!
//! An 18 px tile is below the goldens' 0.5 % tolerance: these are the checks that hold it.

use std::time::Instant;

use flaxative_core::App;
use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::VoiceParticipantRow;
use flaxative_ui::Local;
use flaxative_ui::images::{ImageState, RestrictedKind};
use flaxative_ui::screens::main::voice_participants::{
    self, GAME_TILE_GAP, GAME_TILE_ID, MIN_NAME_ROOM, ParticipantModel, STATE_ICONS_ID,
};
use flaxative_ui::screens::main::{self, Message, media, status_popout};
use flaxative_ui::widgets::game_icon::{
    COVER_REQUEST, GameIconSize, GameIconSlot, ICON_REQUEST, slot,
};
use fluxer_proto::models::{GameIcon, IconHash, IconSource};
use fluxer_proto::{GatewayEvent, Snowflake, Timestamp};
use iced::widget::scrollable;
use iced::{Event, Point, Rectangle, Size, mouse, window};
use serde_json::{Value, json};
use url::Url;

mod common;
mod headless;
use common::voice_update;
use common::{ADA, BOB, GUILD, HANGOUT, app_with_history_in_zone, voice_state};
use headless::Harness;

const PRESENCE_ICON: &str =
    include_str!("../../../fixtures/gateway/presence_update_activity_icon.json");
const NAME: &str = "Example Quest";
const QUEST_HASH: &str = "3f9c0a7d12e4b8a6";
const COVER_HASH: &str = "6a1e5c3b9d07f24e";
/// 2026-11-21T19:00:00Z.
const T0: i64 = 1_795_287_600_000;
/// The tile's side.
const TILE: f32 = 18.0;
/// The sidebar's narrowest and default widths (`flaxative_core::ui`).
const NARROWEST: f32 = flaxative_core::ui::SIDEBAR_WIDTH_MIN as f32;
const DEFAULT: f32 = flaxative_core::ui::SIDEBAR_WIDTH_DEFAULT as f32;

fn ts(ms: i64) -> Timestamp {
    Timestamp::from_unix_millis(ms).expect("a timestamp")
}

/// `user_id` playing "Example Quest" with its icon, as `edit` leaves the presence.
fn presence(app: &mut App, user_id: u64, edit: impl FnOnce(&mut Value)) {
    let mut frame: Value = serde_json::from_str(PRESENCE_ICON).expect("fixture frame");
    frame["d"]["user"]["id"] = json!(user_id.to_string());
    edit(&mut frame["d"]);
    let event =
        GatewayEvent::from_dispatch("PRESENCE_UPDATE", frame["d"].clone()).expect("a presence");
    app.apply(CoreEvent::Gateway(event));
}

use flaxative_core::CoreEvent;

/// Charlie in #general at [`T0`], ada playing (as `edit` leaves her presence) and bob not,
/// both in #Hangout; the server has game icons when `game_icons`.
fn hangout(game_icons: bool, edit: impl FnOnce(&mut Value)) -> App {
    let mut app = app_with_history_in_zone(0, Vec::new());
    app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
    app.session.game_icons = game_icons;
    presence(&mut app, ADA, edit);
    voice_update(&mut app, voice_state(ADA, "ada-desktop"));
    voice_update(&mut app, voice_state(BOB, "bob-desktop"));
    app
}

fn with_cover(d: &mut Value) {
    d["activities"][0]["icon"]["cover"] = json!(COVER_HASH);
}

fn participant(app: &App, user_id: u64) -> ParticipantModel {
    voice_participants::channel(app, HANGOUT, &voice_participants::State::default())
        .participants
        .into_iter()
        .find(|participant| participant.user_id == Snowflake(user_id))
        .expect("the participant")
}

fn icon_url(app: &App, hash: &str) -> Url {
    let endpoints = status_popout::endpoints(app).expect("logged in");
    let icon = GameIcon {
        source: IconSource::Steam,
        hash: IconHash::parse(hash).expect("hash"),
        cover: None,
    };
    flaxative_core::media_urls::game_icon(endpoints, &icon, ICON_REQUEST).expect("a media host")
}

fn cover_url(app: &App) -> Url {
    let endpoints = status_popout::endpoints(app).expect("logged in");
    let icon = GameIcon {
        source: IconSource::Steam,
        hash: IconHash::parse(QUEST_HASH).expect("hash"),
        cover: None,
    }
    .with_cover(IconHash::parse(COVER_HASH).expect("hash"));
    flaxative_core::media_urls::game_cover(endpoints, &icon, COVER_REQUEST).expect("a cover")
}

/// The list of `participants` laid out in a sidebar `width` wide (the list's own padding
/// included), at the window's top left.
fn laid_out(
    harness: &mut Harness,
    participants: &[ParticipantModel],
    local: &Local,
) -> headless::Frame<'static, Message> {
    harness.frame(
        voice_participants::list(HANGOUT, Some(GUILD), participants, &local.media).expect("a list"),
    )
}

fn harness(width: f32) -> Harness {
    Harness::sized(Size::new(width, 600.0))
}

fn one_rect(rects: &[Rectangle], what: &str) -> Rectangle {
    assert_eq!(rects.len(), 1, "{what}: {rects:?}");
    rects[0]
}

#[test]
fn playing_row_is_as_tall_as_the_others_and_has_no_game_text() {
    let app = hangout(true, |_| {});
    let local = Local::default();
    let ada = participant(&app, ADA);
    let bob = participant(&app, BOB);
    assert_eq!(ada.activity.as_deref(), Some(NAME));
    assert!(ada.game_icon.is_some());
    assert_eq!(bob.activity, None);
    let mut harness = harness(DEFAULT);
    let height = |harness: &mut Harness, participant: &ParticipantModel| {
        laid_out(harness, std::slice::from_ref(participant), &local)
            .node()
            .bounds()
            .height
    };
    let playing = height(&mut harness, &ada);
    let not = height(&mut harness, &bob);
    assert!((playing - not).abs() < 0.01, "{playing} vs {not}");
    // No text of the game anywhere in the row; the name is there.
    let mut frame = laid_out(&mut harness, &[ada.clone(), bob], &local);
    let texts = harness.texts(&mut frame);
    assert!(texts.iter().all(|text| !text.contains(NAME)), "{texts:?}");
    assert!(texts.iter().any(|text| text == &ada.name), "{texts:?}");
    // On a server without game icons too (the glyph), and in a group row.
    let app = hangout(false, |_| {});
    let ada = participant(&app, ADA);
    assert_eq!(ada.game_icon, None);
    assert!((height(&mut harness, &ada) - not).abs() < 0.01);
}

#[test]
fn tile_is_an_18px_circle_left_of_the_state_icons_and_centred() {
    let app = hangout(true, |_| {});
    let local = Local::default();
    let mut ada = participant(&app, ADA);
    ada.icons.self_mute = true;
    ada.icons.self_deaf = true;
    let mut harness = harness(DEFAULT);
    let mut frame = laid_out(&mut harness, std::slice::from_ref(&ada), &local);
    let row = frame.node().bounds();
    let tile = one_rect(&harness.containers(&mut frame, GAME_TILE_ID), "tile");
    let icons = one_rect(&harness.containers(&mut frame, STATE_ICONS_ID), "icons");
    assert_eq!((tile.width, tile.height), (TILE, TILE), "{tile:?}");
    // Left of the icons, the row's gap between them; the icons end where they did.
    assert!(
        (icons.x - (tile.x + tile.width) - GAME_TILE_GAP).abs() < 0.01,
        "{tile:?} {icons:?}"
    );
    // Vertically centred on the row (and on the icons).
    // The list's 4 px above the row.
    let row_middle = row.y + 4.0 + (row.height - 4.0) / 2.0;
    assert!(
        (tile.center_y() - row_middle).abs() < 0.51,
        "{tile:?} {row:?}"
    );
    assert!((tile.center_y() - icons.center_y()).abs() < 0.51);
    // The name's text ends before the tile.
    let placed = harness.placed(&mut frame);
    let (_, name) = placed
        .iter()
        .find(|(text, _)| text == &ada.name)
        .expect("the name");
    assert!(
        name.x + name.width <= tile.x - GAME_TILE_GAP + 0.01,
        "{name:?} {tile:?}"
    );
    // The state icons are where they are without a game: the tile only takes the name's room.
    let mut quiet = ada.clone();
    quiet.activity = None;
    quiet.game_icon = None;
    let mut frame = laid_out(&mut harness, std::slice::from_ref(&quiet), &local);
    let same = one_rect(&harness.containers(&mut frame, STATE_ICONS_ID), "icons");
    assert_eq!(same, icons);
    assert!(harness.containers(&mut frame, GAME_TILE_ID).is_empty());
    // A row without state icons ends with the tile.
    let ada = participant(&app, ADA);
    let mut frame = laid_out(&mut harness, std::slice::from_ref(&ada), &local);
    let tile = one_rect(&harness.containers(&mut frame, GAME_TILE_ID), "tile");
    let row = frame.node().bounds();
    // The list's right padding (8) and the row's (8).
    assert!(
        (row.x + row.width - 16.0 - (tile.x + tile.width)).abs() < 0.01,
        "{tile:?} {row:?}"
    );
}

#[test]
fn tooltip_names_the_game() {
    for game_icons in [true, false] {
        let app = hangout(game_icons, |_| {});
        let local = Local::default();
        let ada = participant(&app, ADA);
        // The tile's tooltip is the game's name, the same on a server without game icons
        // (where the tile is the glyph).
        assert_eq!(voice_participants::game_tooltip(&ada), Some(NAME));
        assert_eq!(
            voice_participants::game_tooltip(&participant(&app, BOB)),
            None
        );
        let mut harness = harness(DEFAULT);
        let mut frame = laid_out(&mut harness, std::slice::from_ref(&ada), &local);
        let tile = one_rect(&harness.containers(&mut frame, GAME_TILE_ID), "tile");
        assert!(
            harness.overlay(&mut frame).is_none(),
            "nothing before the hover"
        );
        // The cursor on the tile opens the tooltip (iced's tooltip, the app's widget); on
        // the name, nothing.
        let at = Point::new(tile.center_x(), tile.center_y());
        harness.event(
            &mut frame,
            at,
            &Event::Mouse(mouse::Event::CursorMoved { position: at }),
        );
        assert!(
            harness.overlay(&mut frame).is_some(),
            "game icons: {game_icons}"
        );
        let mut frame = laid_out(&mut harness, std::slice::from_ref(&ada), &local);
        let at = Point::new(60.0, tile.center_y());
        harness.event(
            &mut frame,
            at,
            &Event::Mouse(mouse::Event::CursorMoved { position: at }),
        );
        assert!(harness.overlay(&mut frame).is_none(), "not over the name");
    }
}

#[test]
fn picture_order_is_icon_then_cover_then_glyph() {
    let icon =
        Url::parse("https://fluxer.example/media/game-icons/steam/a.webp?size=64").expect("url");
    let cover =
        Url::parse("https://fluxer.example/media/game-covers/steam/b.webp?size=128").expect("url");
    let slot = GameIconSlot::Image {
        cover: Some(cover.clone()),
        icon: icon.clone(),
    };
    let failed = ImageState::Failed {
        attempts: 1,
        cycle: 0,
        retry_at: Instant::now(),
    };
    let at = |icon_state: ImageState, cover_state: ImageState| {
        let (icon, cover) = (icon.clone(), cover.clone());
        move |url: &Url| {
            if *url == icon {
                icon_state
            } else if *url == cover {
                cover_state
            } else {
                ImageState::Unknown
            }
        }
    };
    let size = GameIconSize::VoiceRow;
    assert_eq!((size.edge(), size.radius()), (18.0, 9.0), "a circle");
    // Both loaded: the icon (the larger tiles draw the cover).
    let both = at(ImageState::Ready, ImageState::Ready);
    assert_eq!(slot.shown_at(size, &both), Some(&icon));
    assert_eq!(slot.shown_at(GameIconSize::Activity, &both), Some(&cover));
    // The icon failed: the cover; neither: the glyph.
    assert_eq!(
        slot.shown_at(size, at(failed, ImageState::Ready)),
        Some(&cover)
    );
    assert_eq!(slot.shown_at(size, at(failed, ImageState::TooLarge)), None);
    assert_eq!(
        slot.shown_at(size, at(ImageState::Loading, ImageState::Unknown)),
        None
    );
    assert_eq!(GameIconSlot::Glyph.shown_at(size, &both), None);
    // Wanted: the icon alone, the cover too once the icon failed or was refused.
    assert_eq!(
        slot.wanted_kinds_at(size, at(ImageState::Unknown, ImageState::Unknown)),
        vec![(&icon, RestrictedKind::GameIcon)]
    );
    for broken in [failed, ImageState::TooLarge] {
        assert_eq!(
            slot.wanted_kinds_at(size, at(broken, ImageState::Unknown)),
            vec![
                (&icon, RestrictedKind::GameIcon),
                (&cover, RestrictedKind::GameCover)
            ]
        );
    }
    let icon_only = GameIconSlot::Image {
        cover: None,
        icon: icon.clone(),
    };
    assert_eq!(
        icon_only.wanted_kinds_at(size, at(failed, ImageState::Unknown)),
        vec![(&icon, RestrictedKind::GameIcon)]
    );
    assert!(GameIconSlot::Glyph.wanted_kinds_at(size, &both).is_empty());
    // The slot's URLs are the other places': the icon at its request size, the cover at its.
    let app = hangout(true, with_cover);
    let ada = participant(&app, ADA);
    let voice = ada.game_icon.expect("a slot");
    assert_eq!(voice.icon(), Some(&icon_url(&app, QUEST_HASH)));
    assert_eq!(voice.cover(), Some(&cover_url(&app)));
    let activity_icon = status_popout::activity(&app, Snowflake(ADA))
        .and_then(|game| game.icon)
        .expect("an icon");
    assert_eq!(
        slot_of(&app, &activity_icon, GameIconSize::Activity),
        voice,
        "one URL per game"
    );
}

fn slot_of(app: &App, icon: &GameIcon, size: GameIconSize) -> GameIconSlot {
    slot(app, Some(icon), size).expect("game icons")
}

/// The sensors' messages of a redraw of the list of `participants` in a sidebar 300 px tall
/// (a scrollable at the top), applied to `local`.
fn sensors(participants: &[ParticipantModel], local: &mut Local, app: &App) -> Vec<Message> {
    let mut harness = Harness::sized(Size::new(DEFAULT, 300.0));
    let list =
        voice_participants::list(HANGOUT, Some(GUILD), participants, &local.media).expect("a list");
    let mut frame = harness.frame(scrollable(list).height(300.0));
    let published = harness.event(
        &mut frame,
        Point::new(1.0, 1.0),
        &Event::Window(window::Event::RedrawRequested(Instant::now())),
    );
    let published: Vec<Message> = published
        .into_iter()
        .filter(|message| matches!(message, Message::VoiceGameInView { .. }))
        .collect();
    for message in &published {
        let _ = main::update(local, message.clone(), app);
    }
    published
}

#[test]
fn pictures_only_near_the_viewport_each_once() {
    // Ada's game has a cover: the member list's card asks for the cover, the voice row for
    // the icon, so the icon is asked for only once the row's sensor said it is near.
    let app = hangout(true, with_cover);
    let model = main::model(&app);
    let mut local = Local::default();
    let icon = icon_url(&app, QUEST_HASH);
    let cover = cover_url(&app);
    assert_eq!(
        media::game_icons_wanted(&model, &app, &local),
        std::slice::from_ref(&cover)
    );
    let ada = participant(&app, ADA);
    let bob = participant(&app, BOB);
    let shown = sensors(&[ada.clone(), bob], &mut local, &app);
    assert_eq!(shown.len(), 1, "one sensor: ada's row");
    let wanted = media::game_pictures_wanted(&model, &app, &local);
    assert_eq!(
        wanted,
        [
            (cover.clone(), RestrictedKind::GameCover),
            (icon.clone(), RestrictedKind::GameIcon)
        ]
    );
    // Without a cover, the card and the row share the icon: asked for once.
    let app = hangout(true, |_| {});
    let model = main::model(&app);
    let mut local = Local::default();
    let _ = sensors(&[participant(&app, ADA)], &mut local, &app);
    assert_eq!(
        media::game_icons_wanted(&model, &app, &local),
        [icon_url(&app, QUEST_HASH)]
    );

    // A long channel, everybody playing, two by two on the same game: only the rows near the
    // viewport (300 px and a screen below it) say so, and each game's icon is wanted once.
    let rows: Vec<VoiceParticipantRow> = (0..100u64)
        .map(|i| VoiceParticipantRow {
            user_id: Snowflake(10_000 + i),
            connection_id: format!("c{i}"),
            display_name: format!("player{i}"),
            avatar: None,
            self_mute: false,
            self_deaf: false,
            server_mute: false,
            server_deaf: false,
            suppress: false,
            video: false,
            stream: false,
            is_mobile: false,
            speaking: false,
            devices: 1,
        })
        .collect();
    let mut many = voice_participants::participants(&rows, None);
    for participant in &mut many {
        participant.activity = Some(NAME.to_owned());
        participant.game_icon = Some(GameIconSlot::Glyph);
    }
    let mut local = Local::default();
    let shown = sensors(&many, &mut local, &app);
    let users: Vec<u64> = shown
        .iter()
        .map(|message| match message {
            Message::VoiceGameInView {
                user_id, in_view, ..
            } => {
                assert!(*in_view);
                user_id.0 - 10_000
            }
            _ => unreachable!(),
        })
        .collect();
    // The rows whose tiles start within the 300 px and the 720 px below them: row `i`'s tile
    // starts at the list's 4 px, `i` rows and their 2 px gaps, and half the row less the tile.
    let mut one = Harness::sized(Size::new(DEFAULT, 300.0));
    let row = laid_out(&mut one, &many[..1], &local)
        .node()
        .bounds()
        .height
        - 4.0;
    let reach = (0..100u64)
        .filter(|i| {
            4.0 + *i as f32 * (row + 2.0) + (row - TILE) / 2.0
                <= 300.0 + voice_participants::GAME_ANTICIPATE
        })
        .count() as u64;
    assert!(reach > 10 && reach < 100, "{reach}");
    assert_eq!(users, (0..reach).collect::<Vec<_>>(), "{users:?}");
    // The real rows are filtered by who is in the channel: none of these is, so none counts.
    let model = main::model(&app);
    assert_eq!(
        media::game_icons_wanted(&model, &app, &local),
        [icon_url(&app, QUEST_HASH)],
        "only the member list's card"
    );
}

#[test]
fn many_state_icons_drop_the_tile_first() {
    let app = hangout(true, |_| {});
    let local = Local::default();
    let mut ada = participant(&app, ADA);
    ada.name = "Ada Lovelace the Countess of Lovelace".to_owned();
    ada.icons.camera = true;
    ada.icons.self_mute = true;
    ada.icons.self_deaf = true;
    ada.icons.live = true;
    let mut fits_at = None;
    for width in (NARROWEST as u32..=DEFAULT as u32).step_by(4) {
        let mut harness = harness(width as f32);
        let mut frame = laid_out(&mut harness, std::slice::from_ref(&ada), &local);
        let row = frame.node().bounds();
        let icons = one_rect(&harness.containers(&mut frame, STATE_ICONS_ID), "icons");
        let tiles = harness.containers(&mut frame, GAME_TILE_ID);
        // The state icons always end at the row's end, whole.
        assert!(
            (row.x + row.width - 16.0 - (icons.x + icons.width)).abs() < 0.01,
            "{width}: {icons:?}"
        );
        let placed = harness.placed(&mut frame);
        let (name_text, name) = placed
            .iter()
            .find(|(text, _)| text.starts_with('A') || text == "…")
            .unwrap_or_else(|| panic!("{width}: the name in {placed:?}"));
        assert!(name_text.ends_with('…'), "{width}: {name_text}");
        match tiles.as_slice() {
            [] => {
                assert!(fits_at.is_none(), "{width}: dropped after it fitted");
                // The name has the room up to the icons.
                assert!(name.x + name.width <= icons.x + 0.01);
            }
            [tile] => {
                fits_at.get_or_insert(width);
                assert!(tile.x + tile.width + GAME_TILE_GAP <= icons.x + 0.01);
                assert!(name.x + name.width <= tile.x - GAME_TILE_GAP + 0.01);
                // The name keeps at least its minimum.
                assert!(
                    tile.x - GAME_TILE_GAP - name.x >= MIN_NAME_ROOM - 0.01,
                    "{width}"
                );
            }
            more => panic!("{more:?}"),
        }
    }
    // At the narrowest sidebar with all four icons, the tile is the first thing dropped; at
    // the default width it fits.
    let fits_at = fits_at.expect("fits at the default width");
    assert!(fits_at > NARROWEST as u32, "{fits_at}");
    // With fewer icons, it fits even in the narrowest sidebar.
    let mut two = participant(&app, ADA);
    two.icons.self_mute = true;
    two.icons.self_deaf = true;
    let mut harness = harness(NARROWEST);
    let mut frame = laid_out(&mut harness, std::slice::from_ref(&two), &local);
    assert_eq!(harness.containers(&mut frame, GAME_TILE_ID).len(), 1);
    // A dropped tile never asks for its picture: its sensor gets no redraw.
    let mut narrow = Harness::sized(Size::new(NARROWEST, 300.0));
    let list = voice_participants::list(
        HANGOUT,
        Some(GUILD),
        std::slice::from_ref(&ada),
        &local.media,
    )
    .expect("a list");
    let mut frame = narrow.frame(scrollable(list).height(300.0));
    let published = narrow.event(
        &mut frame,
        Point::new(1.0, 1.0),
        &Event::Window(window::Event::RedrawRequested(Instant::now())),
    );
    assert!(
        !published
            .iter()
            .any(|message| matches!(message, Message::VoiceGameInView { .. })),
        "the dropped tile's sensor said nothing"
    );
}
