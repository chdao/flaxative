//! The media context menu on images (#1211), through iced's widget protocol with the software
//! renderer (no window, no GPU) and the main screen's update: a right press on a picture opens
//! the media menu, not the message's; its rows tell the store what the original's do; its
//! star opens "Add to saved media"; the media viewer's picture opens it too, drawn over the
//! viewer.

use flaxative_core::{App, MediaItem, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::menus::{self, Target};
use flaxative_ui::screens::main::{self, Message, media_viewer};
use fluxer_proto::{Message as ProtoMessage, Snowflake};
use iced::{Event, Point, Rectangle, mouse};
use serde_json::json;

mod common;
use common::{ADA, GENERAL, app_with_history};

mod headless;
use headless::Harness;

const PICTURE_MESSAGE: u64 = 1_554_260_000_000_000_100;
const PHOTO: Snowflake = Snowflake(1_554_261_000_000_000_001);

/// Ada's "look" with one 400 × 300 picture.
fn picture_message() -> ProtoMessage {
    let mut message = common::message(PICTURE_MESSAGE, ADA, "2026-11-11T14:00:00.000Z", "look");
    message.attachments = serde_json::from_value(json!([{
        "id": PHOTO.to_string(),
        "filename": "cat.png",
        "content_type": "image/png",
        "size": 1000,
        "url": format!("https://fluxer.example/attachments/{GENERAL}/{PHOTO}/cat.png?ex=1&hm=sig"),
        "proxy_url": format!("https://fluxer.example/attachments/{GENERAL}/{PHOTO}/cat.png?ex=1&hm=sig"),
        "width": 400,
        "height": 300,
        "flags": 0,
    }]))
    .expect("attachments");
    message
}

fn app() -> App {
    app_with_history(vec![picture_message()])
}

/// Where `text` is drawn in a frame of the main screen.
fn text_at(harness: &mut Harness, local: &Local, app: &App, text: &str) -> Rectangle {
    let model = main::model(app);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness
        .placed(&mut frame)
        .into_iter()
        .find(|(shown, _)| shown == text)
        .map(|(_, bounds)| bounds)
        .unwrap_or_else(|| panic!("{text:?} is not drawn"))
}

/// A right press at `at` on the main screen, handed to `main::update`.
fn right_press(harness: &mut Harness, local: &mut Local, app: &App, at: Point) -> Vec<UserAction> {
    let model = main::model(app);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    let _ = harness.event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::CursorMoved { position: at }),
    );
    let published: Vec<Message> = harness.event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
    );
    drop(frame);
    published
        .into_iter()
        .flat_map(|message| main::update(local, message, app))
        .collect()
}

/// What a frame of the main screen draws.
fn texts(harness: &mut Harness, local: &Local, app: &App) -> Vec<String> {
    let model = main::model(app);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.texts(&mut frame)
}

fn media_target() -> Target {
    Target::Media {
        channel_id: GENERAL,
        message_id: Snowflake(PICTURE_MESSAGE),
        media: MediaItem::Attachment(PHOTO),
    }
}

/// The picture is under its message's text: a right press on it opens the media menu where
/// the pointer is, with the original's rows; one on the text still opens the message's menu.
#[test]
fn a_right_press_on_a_picture_opens_the_media_menu() {
    let app = app();
    let mut local = Local::default();
    let mut harness = Harness::new();
    // The header's time; the text's line, then the picture under it.
    let time = text_at(&mut harness, &local, &app, "2:00 PM");
    let on_picture = Point::new(time.x, time.y + time.height + 50.0);
    let actions = right_press(&mut harness, &mut local, &app, on_picture);
    assert!(actions.is_empty(), "{actions:?}");
    let open = local.account.menus.open.as_ref().expect("a menu opened");
    assert_eq!(open.target, media_target());
    assert!(
        local.account.messages.actions.menu.is_none(),
        "the message's menu stays closed"
    );
    let shown = texts(&mut harness, &local, &app);
    for row in [
        "Add to favorites",
        "Copy image",
        "Download image",
        "Copy image link",
        "Open image link",
    ] {
        assert!(shown.iter().any(|text| text == row), "{row:?} in {shown:?}");
    }

    // On the header: the message's menu, not the media menu.
    let mut local = Local::default();
    let center = Point::new(time.x + time.width / 2.0, time.y + time.height / 2.0);
    let _ = right_press(&mut harness, &mut local, &app, center);
    assert!(local.account.menus.open.is_none());
    assert!(local.account.messages.actions.menu.is_some());
}

/// The rows tell the store what the original's do; the star opens "Add to saved media".
#[test]
fn the_rows_do_what_the_originals_do() {
    let app = app();
    let open = |local: &mut Local| {
        main::update(
            local,
            Message::Menus(menus::Message::Open {
                target: media_target(),
                position: Point::new(300.0, 200.0),
            }),
            &app,
        )
    };
    // Add to favorites, the line, Copy image, Download image, Copy image link, Open image link.
    let pick = |row: usize| {
        let mut local = Local::default();
        let _ = open(&mut local);
        let actions = main::update(&mut local, Message::Menus(menus::Message::Pick(row)), &app);
        assert!(local.account.menus.open.is_none(), "a pick closes the menu");
        (local, actions)
    };
    let (_, actions) = pick(2);
    assert!(matches!(
        actions.as_slice(),
        [UserAction::CopyAttachmentImage {
            media: MediaItem::Attachment(PHOTO),
            ..
        }]
    ));
    let (_, actions) = pick(3);
    assert!(matches!(
        actions.as_slice(),
        [UserAction::SaveAttachment { filename, .. }] if filename == "cat.png"
    ));
    let (_, actions) = pick(4);
    assert!(matches!(
        actions.as_slice(),
        [UserAction::CopyMediaLink {
            media: MediaItem::Attachment(PHOTO),
            ..
        }]
    ));
    let (_, actions) = pick(5);
    assert!(
        matches!(actions.as_slice(), [UserAction::OpenUrl(url)] if url.path().ends_with("/cat.png"))
    );
    let (local, actions) = pick(0);
    assert!(actions.is_empty(), "{actions:?}");
    assert!(
        local.account.saved_media.is_some(),
        "\"Add to saved media\" opened"
    );
}

/// The viewer's picture opens the same menu, drawn over the viewer.
#[test]
fn the_viewers_picture_opens_the_menu_over_the_viewer() {
    let mut app = app();
    app.apply(flaxative_core::CoreEvent::User(UserAction::OpenMedia {
        channel_id: GENERAL,
        message_id: Snowflake(PICTURE_MESSAGE),
        index: 0,
    }));
    assert!(media_viewer::model(&app, media_viewer::channel_policy(&app)).is_some());
    let mut local = Local::default();
    let _ = main::update(
        &mut local,
        Message::MediaViewer(media_viewer::Message::Menu(Point::new(600.0, 300.0))),
        &app,
    );
    assert_eq!(
        local.account.menus.open.as_ref().map(|open| open.target),
        Some(media_target())
    );
    let mut harness = Harness::new();
    let shown = texts(&mut harness, &local, &app);
    let row = shown.iter().position(|text| text == "Download image");
    let title = shown.iter().rposition(|text| text == "cat.png");
    assert!(
        row.is_some() && title.is_some() && row > title,
        "the menu is drawn after (over) the viewer's title: {shown:?}"
    );
}
