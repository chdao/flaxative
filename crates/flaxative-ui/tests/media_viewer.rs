//! The lightbox (Text chat 22, spec §9.4): zoom 1–5 with a step of 1.25 and 2.5 on a double
//! click, pan clamped to the picture, rotation by quarter turns, previous/next wrapping
//! around, and what its toolbar asks of the store (`PanZoomMath.ts`, `MediaRotationMath.ts`,
//! `MediaViewerModal.tsx`).

use flaxative_core::{CoreEvent, UserAction};
use flaxative_ui::screens::main::media_viewer::{
    self, DOUBLE_CLICK_ZOOM, MAX_ZOOM, MIN_ZOOM, Metrics, Transform, ZOOM_STEP,
};
use flaxative_ui::widgets::message_content::MediaPolicy;
use fluxer_proto::Message;
use iced::{Point, Size, Vector};
use serde_json::{Value, json};

mod common;
use common::{GENERAL, app_with_history};

const HISTORY: &str = include_str!("../../../fixtures/textchat/history.json");

fn images(n: usize) -> Message {
    let history: Value = serde_json::from_str(HISTORY).expect("the textchat history");
    let value = history["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .find(|message| message["content"] == json!(format!("{n} images")))
        .expect("the mosaic message")
        .clone();
    serde_json::from_value(value).expect("a message")
}

/// A 1000 × 600 window showing an 800 × 450 picture.
const METRICS: Metrics = Metrics {
    viewport: Size::new(1000.0, 600.0),
    content: Size::new(800.0, 450.0),
};

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn lightbox_zoom_bounds_and_step() {
    assert_eq!(
        (MIN_ZOOM, MAX_ZOOM, ZOOM_STEP, DOUBLE_CLICK_ZOOM),
        (1.0, 5.0, 1.25, 2.5)
    );
    let mut transform = Transform::default();
    assert_eq!(transform.scale, 1.0);
    assert!(transform.can_zoom_in() && !transform.can_zoom_out());

    // Zoom out at the minimum changes nothing.
    transform.zoom_out(METRICS);
    assert_eq!(transform, Transform::default());

    transform.zoom_in(METRICS);
    assert!(close(transform.scale, 1.25));
    transform.zoom_in(METRICS);
    assert!(close(transform.scale, 1.5625));
    for _ in 0..20 {
        transform.zoom_in(METRICS);
    }
    assert!(close(transform.scale, MAX_ZOOM));
    assert!(!transform.can_zoom_in() && transform.can_zoom_out());
    for _ in 0..20 {
        transform.zoom_out(METRICS);
    }
    assert!(close(transform.scale, MIN_ZOOM));
    assert_eq!((transform.x, transform.y), (0.0, 0.0));

    // Double click: 2.5 at the pointer, the point under it stays put; again: back to 1.
    let origin = Vector::new(100.0, 50.0);
    transform.toggle_zoom(origin, METRICS);
    assert!(close(transform.scale, DOUBLE_CLICK_ZOOM));
    // origin - (origin - 0) * 2.5 = -150, -75; within the pan limits ((2000-1000)/2, (1125-600)/2).
    assert!(close(transform.x, -150.0) && close(transform.y, -75.0));
    transform.toggle_zoom(origin, METRICS);
    assert_eq!(transform.scale, 1.0);
    assert_eq!((transform.x, transform.y), (0.0, 0.0));

    // Pan is clamped to the picture's overhang, and impossible unzoomed.
    transform.pan_by(Vector::new(5000.0, 5000.0), METRICS);
    assert_eq!((transform.x, transform.y), (0.0, 0.0));
    transform.toggle_zoom(Vector::new(0.0, 0.0), METRICS);
    transform.pan_by(Vector::new(5000.0, -5000.0), METRICS);
    assert!(close(transform.x, 500.0) && close(transform.y, -262.5));

    // Quarter turns, either way; a sideways picture swaps its fitted box.
    let mut turned = Transform::default();
    turned.rotate_clockwise();
    assert_eq!(turned.rotation, 90);
    assert!(turned.sideways());
    turned.rotate_counterclockwise();
    turned.rotate_counterclockwise();
    assert_eq!(turned.rotation, -90);
    assert!(turned.sideways());
    turned.rotate_counterclockwise();
    assert!(!turned.sideways());

    // Reset puts everything back.
    transform.rotate_clockwise();
    transform.reset();
    assert_eq!(transform, Transform::default());

    // The picture fits the window less the toolbar strips, never above its own size.
    assert_eq!(
        media_viewer::fitted(Size::new(4000.0, 3000.0), Size::new(1280.0, 720.0), false),
        Size::new(800.0, 600.0)
    );
    assert_eq!(
        media_viewer::fitted(Size::new(200.0, 100.0), Size::new(1280.0, 720.0), false),
        Size::new(200.0, 100.0)
    );
    assert_eq!(
        media_viewer::fitted(Size::new(4000.0, 3000.0), Size::new(1280.0, 720.0), true),
        Size::new(600.0, 450.0)
    );
}

#[test]
fn lightbox_prev_next() {
    assert_eq!(media_viewer::step(0, 3, -1), 2);
    assert_eq!(media_viewer::step(2, 3, 1), 0);
    assert_eq!(media_viewer::step(1, 3, 1), 2);
    assert_eq!(media_viewer::step(0, 1, 1), 0);
    assert_eq!(media_viewer::step(0, 0, 1), 0);

    let message = images(3);
    let mut app = app_with_history(vec![message.clone()]);
    let mut state = media_viewer::State::default();
    assert!(media_viewer::model(&app, MediaPolicy::default()).is_none());
    let _ = app.apply(CoreEvent::User(UserAction::OpenMedia {
        channel_id: GENERAL,
        message_id: message.id,
        index: 0,
    }));
    let model = media_viewer::model(&app, MediaPolicy::default()).expect("the lightbox");
    assert_eq!((model.index, model.count), (0, 3));
    assert_eq!(model.filename, "photo-3-1.gif");
    assert!(model.downloads);
    assert!(
        !media_viewer::model(&app, MediaPolicy { downloads: false })
            .expect("the lightbox")
            .downloads
    );

    let opens = |actions: &[UserAction], wanted: usize| {
        matches!(
            actions,
            [UserAction::OpenMedia { channel_id, message_id, index }]
                if *channel_id == GENERAL && *message_id == message.id && *index == wanted
        )
    };
    let open = |index| UserAction::OpenMedia {
        channel_id: GENERAL,
        message_id: message.id,
        index,
    };
    assert!(opens(
        &media_viewer::update(&mut state, media_viewer::Message::Previous, &app),
        2
    ));
    assert!(opens(
        &media_viewer::update(&mut state, media_viewer::Message::Next, &app),
        1
    ));
    // Another picture starts unzoomed.
    let _ = media_viewer::update(&mut state, media_viewer::Message::ZoomIn, &app);
    assert!(state.transform.scale > 1.0);
    let _ = app.apply(CoreEvent::User(open(1)));
    state.sync(&app);
    assert_eq!(state.transform, Transform::default());

    assert!(matches!(
        media_viewer::update(&mut state, media_viewer::Message::Close, &app).as_slice(),
        [UserAction::CloseMedia]
    ));
    let reply = media_viewer::update(&mut state, media_viewer::Message::Reply, &app);
    assert!(matches!(
        reply.as_slice(),
        [UserAction::CloseMedia, UserAction::StartReply { channel_id, message_id, .. }]
            if *channel_id == message.channel_id && *message_id == message.id
    ));
    let download = media_viewer::update(&mut state, media_viewer::Message::Download, &app);
    assert!(matches!(
        download.as_slice(),
        [UserAction::SaveAttachment { filename, .. }] if filename == "SPOILER_photo-3-2.png"
    ));

    // Dragging pans a zoomed picture.
    let _ = media_viewer::update(
        &mut state,
        media_viewer::Message::DoubleClick(Point::new(640.0, 360.0)),
        &app,
    );
    assert!(close(state.transform.scale, DOUBLE_CLICK_ZOOM));
    let _ = media_viewer::update(
        &mut state,
        media_viewer::Message::DragStart(Point::new(100.0, 100.0)),
        &app,
    );
    // The second picture (480 × 640) is narrower than the window even at 2.5: it only moves
    // up and down.
    let before = state.transform;
    let _ = media_viewer::update(
        &mut state,
        media_viewer::Message::DragTo(Point::new(110.0, 110.0)),
        &app,
    );
    assert!(close(state.transform.x, before.x));
    assert!(close(state.transform.y, before.y + 10.0));
    let _ = media_viewer::update(&mut state, media_viewer::Message::DragEnd, &app);
    assert!(state.drag.is_none());
}

/// A video in the lightbox is the video player filling the viewer: its own player
/// (`VideoTarget::Lightbox`, opened by the store with the lightbox), and no zoom, pan or
/// rotation (`MediaViewerModal.tsx`).
#[test]
fn lightbox_video_uses_the_player_without_zoom() {
    use flaxative_core::chat::video::VideoTarget;
    use flaxative_core::selectors::video_player;

    let history: Value = serde_json::from_str(HISTORY).expect("the textchat history");
    let video: Message = serde_json::from_value(
        history["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .find(|message| message["id"] == json!("1554253271554588672"))
            .expect("the video message")
            .clone(),
    )
    .expect("a message");
    let mut app = app_with_history(vec![video.clone()]);
    app.apply(CoreEvent::User(UserAction::OpenMedia {
        channel_id: GENERAL,
        message_id: video.id,
        index: 0,
    }));
    let viewer = media_viewer::model(&app, MediaPolicy::default()).expect("the lightbox");
    assert!(viewer.is_video);
    let target = media_viewer::video_target(&viewer).expect("a video target");
    assert_eq!(
        target,
        VideoTarget::Lightbox {
            message_id: video.id,
            index: 0
        }
    );
    assert!(
        video_player(&app, &target).is_some(),
        "the lightbox's player"
    );
    assert!(!media_viewer::zooms(&viewer));

    // Zoom, rotation and the double click do nothing on a video.
    let mut state = media_viewer::State::default();
    for message in [
        media_viewer::Message::ZoomIn,
        media_viewer::Message::RotateClockwise,
        media_viewer::Message::DoubleClicked,
        media_viewer::Message::Scrolled(iced::mouse::ScrollDelta::Lines { x: 0.0, y: 3.0 }),
    ] {
        assert!(media_viewer::update(&mut state, message, &app).is_empty());
    }
    assert_eq!(state.transform, Transform::default());
}

/// The lightbox model of `message`'s first picture.
fn viewer_of(message: &Message) -> media_viewer::ViewerModel {
    let mut app = app_with_history(vec![message.clone()]);
    let _ = app.apply(CoreEvent::User(UserAction::OpenMedia {
        channel_id: GENERAL,
        message_id: message.id,
        index: 0,
    }));
    media_viewer::model(&app, MediaPolicy::default()).expect("the lightbox")
}

/// `images(2)` with only its first picture, of `size` (`None`: no dimensions in the payload).
fn one_picture(size: Option<(u32, u32)>) -> Message {
    let mut message = images(2);
    message.attachments.truncate(1);
    let attachment = &mut message.attachments[0];
    attachment.content_type = Some("image/png".to_owned());
    attachment.width = size.map(|(width, _)| width);
    attachment.height = size.map(|(_, height)| height);
    message
}

fn requested(url: &url::Url) -> Option<(u32, u32)> {
    let get = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .and_then(|(_, value)| value.parse::<u32>().ok())
    };
    get("width").zip(get("height"))
}

#[test]
fn lightbox_fits_a_tall_picture_whole() {
    // #1563: 700 × 1001 in a 1280 × 720 window: as high as the window less the strips
    // (720 - 2 × 60), at its own aspect, never above its own size.
    let fitted = media_viewer::fitted(Size::new(700.0, 1001.0), Size::new(1280.0, 720.0), false);
    assert_eq!(fitted, Size::new(420.0, 600.0));
    // In a tall window it is limited by its own size.
    assert_eq!(
        media_viewer::fitted(Size::new(700.0, 1001.0), Size::new(1000.0, 1400.0), false),
        Size::new(700.0, 1001.0)
    );
    // A wide one is limited by the width less 1 rem either side.
    assert_eq!(
        media_viewer::fitted(Size::new(3000.0, 1000.0), Size::new(1280.0, 720.0), false),
        Size::new(1248.0, 416.0)
    );

    // It is asked for whole: the old request (1024 × 1024) made the proxy crop it square.
    let url =
        media_viewer::picture_url(&viewer_of(&one_picture(Some((700, 1001))))).expect("a URL");
    assert_eq!(requested(&url), None, "{url}");
    // A large one at most 2048 px, at its own aspect.
    let url =
        media_viewer::picture_url(&viewer_of(&one_picture(Some((4000, 6000))))).expect("a URL");
    assert_eq!(requested(&url), Some((1365, 2048)), "{url}");
    // Without dimensions: whole, sized from the decoded picture.
    let url = media_viewer::picture_url(&viewer_of(&one_picture(None))).expect("a URL");
    assert_eq!(requested(&url), None, "{url}");
    assert_eq!(
        media_viewer::natural_size(Size::ZERO, Some((700, 1001))),
        Size::new(700.0, 1001.0)
    );
    assert_eq!(
        media_viewer::natural_size(Size::new(700.0, 1001.0), Some((448, 640))),
        Size::new(700.0, 1001.0)
    );
    assert_eq!(media_viewer::natural_size(Size::ZERO, None), Size::ZERO);
}

/// `images(2)` with embeds instead of attachments.
fn with_embeds(embeds: Value) -> Message {
    let mut message = images(2);
    message.attachments.clear();
    message.embeds = serde_json::from_value(embeds).expect("embeds");
    message
}

fn embed_media(name: &str) -> Value {
    json!({
        "url": format!("https://pics.example/{name}"),
        "proxy_url": format!("https://media.example/external/{name}"),
        "content_type": "image/png",
        "width": 640,
        "height": 480,
    })
}

/// An embed gallery opens the lightbox on its pictures (#319): previous and next stay in it,
/// the star, copy and forward name the embed, and there is no "Delete attachment".
#[test]
fn lightbox_steps_through_an_embed_gallery() {
    use flaxative_core::MediaItem;
    use flaxative_core::chat::media::LightboxSource;

    let message = with_embeds(json!([
        {"type": "rich", "url": "https://site.example/p", "image": embed_media("1.png")},
        {"type": "rich", "url": "https://site.example/p", "image": embed_media("2.png")},
    ]));
    let mut app = app_with_history(vec![message.clone()]);
    let _ = app.apply(CoreEvent::User(UserAction::OpenEmbedMedia {
        channel_id: GENERAL,
        message_id: message.id,
        embed_index: 0,
        index: 1,
    }));
    let model = media_viewer::model(&app, MediaPolicy::default()).expect("the lightbox");
    assert_eq!((model.index, model.count), (1, 2));
    assert_eq!(model.source, LightboxSource::Embed(0));
    assert_eq!(model.media, MediaItem::Embed(1));
    assert_eq!(model.filename, "2.png");
    assert_eq!(model.url, "https://pics.example/2.png");
    assert!(!model.is_video && !model.delete);
    assert!(!media_viewer::toolbar(&model).contains(&media_viewer::Tool::Delete));
    let picture = media_viewer::picture_url(&model).expect("a picture");
    assert!(
        picture
            .as_str()
            .starts_with("https://media.example/external/2.png"),
        "{picture}"
    );
    let mut state = media_viewer::State::default();
    assert!(matches!(
        media_viewer::update(&mut state, media_viewer::Message::Next, &app).as_slice(),
        [UserAction::OpenEmbedMedia {
            embed_index: 0,
            index: 0,
            ..
        }]
    ));
}

/// A GIFV embed in the lightbox is its clip, muted and looping, through its own player
/// (`VideoTarget::EmbedLightbox`, #475); it does not zoom.
#[test]
fn lightbox_plays_an_embed_gifv() {
    use flaxative_core::chat::video::VideoTarget;
    use flaxative_core::selectors::video_player;

    let message = with_embeds(json!([{
        "type": "gifv",
        "url": "https://tenor.example/view/1",
        "video": {
            "url": "https://tenor.example/1.mp4",
            "proxy_url": "https://media.example/external/1.mp4",
            "width": 498,
            "height": 280,
        },
        "thumbnail": embed_media("1.png"),
    }]));
    let mut app = app_with_history(vec![message.clone()]);
    let _ = app.apply(CoreEvent::User(UserAction::OpenEmbedMedia {
        channel_id: GENERAL,
        message_id: message.id,
        embed_index: 0,
        index: 0,
    }));
    let model = media_viewer::model(&app, MediaPolicy::default()).expect("the lightbox");
    assert!(model.is_video && model.gifv);
    assert_eq!(model.count, 1);
    assert_eq!(model.filename, "1.mp4");
    assert_eq!((model.natural.width, model.natural.height), (498.0, 280.0));
    assert!(!media_viewer::zooms(&model));
    let target = media_viewer::video_target(&model).expect("a player");
    assert_eq!(
        target,
        VideoTarget::EmbedLightbox {
            message_id: message.id,
            embed_index: 0,
            index: 0,
        }
    );
    assert!(video_player(&app, &target).is_some(), "the lightbox's GIFV");
}
