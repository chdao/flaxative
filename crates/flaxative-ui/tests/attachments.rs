//! Attachments of a message (Text chat 22, spec §3.5, §9.3): the mosaic table, the single
//! image's size, spoilers, the expired overlay, file cards and the audio card. Everything here
//! is a pure function or a model; the screenshots are in `screenshots.rs`.

use std::collections::HashSet;

use flaxative_core::{CoreEvent, UserAction};
use flaxative_ui::screens::main::messages;
use flaxative_ui::theme::icons::IconName;
use flaxative_ui::widgets::message_content::attachments::{self, Ctx, Item, MediaKind};
use flaxative_ui::widgets::message_content::mosaic::{self, Tile};
use flaxative_ui::widgets::message_content::{MediaPolicy, audio, file_card, spoiler, sticker};
use fluxer_proto::{Message, Snowflake, UserSettings};
use serde_json::{Value, json};

mod common;
use common::{GENERAL, app_with_history};

/// `UserAction` has no `PartialEq`: actions are compared through `Debug`.
macro_rules! assert_same {
    ($a:expr, $b:expr $(,)?) => {
        assert_eq!(format!("{:?}", $a), format!("{:?}", $b))
    };
    ($a:expr, $b:expr, $($arg:tt)+) => {
        assert_eq!(format!("{:?}", $a), format!("{:?}", $b), $($arg)+)
    };
}

const HISTORY: &str = include_str!("../../../fixtures/textchat/history.json");

/// The showcase message of `textchat/history.json` with this id.
fn showcase(id: u64) -> Message {
    let history: Value = serde_json::from_str(HISTORY).expect("the textchat history");
    let value = history["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .find(|message| message["id"] == json!(id.to_string()))
        .expect("the showcase message")
        .clone();
    serde_json::from_value(value).expect("a message")
}

/// The showcase message whose content is "{n} images".
fn images(n: usize) -> Message {
    let history: Value = serde_json::from_str(HISTORY).expect("the textchat history");
    let value = history["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .find(|message| {
            message["content"] == json!(format!("{n} image{}", if n == 1 { "" } else { "s" }))
        })
        .expect("the mosaic message")
        .clone();
    serde_json::from_value(value).expect("a message")
}

const THREE_IMAGES: u64 = 1_554_251_258_288_668_672;
const VIDEO: u64 = 1_554_253_271_554_588_672;
const AUDIO: u64 = 1_554_253_523_212_828_672;
const FILES: u64 = 1_554_253_774_871_068_672;
const EXPIRED: u64 = 1_554_254_026_529_308_672;
/// The clock of the tests: the day the history was written.
const NOW: i64 = 1_759_100_000;

fn ctx(revealed: &HashSet<Snowflake>) -> Ctx<'_> {
    Ctx {
        revealed,
        now_unix: NOW,
        policy: MediaPolicy::default(),
    }
}

fn tile(col: u16, row: u16, col_span: u16, row_span: u16, aspect: f32) -> Tile {
    Tile {
        col,
        row,
        col_span,
        row_span,
        aspect,
    }
}

/// `MessageAttachmentUtils.ts:38-73` and `AttachmentLayoutGrid.module.css` on a six-column
/// grid: 2 a 1:1 pair; 3 a 2fr + 1fr with the first over two rows; 4 2 × 2 at 3:2; 5 two at
/// 3:2 over three at 1:1; 6 3 × 2; 7 a 16:9 hero over 3 × 2; 8 two at 3:2 over 3 × 2; 9 3 × 3;
/// 10 a hero over 3 × 3.
#[test]
fn mosaic_layout_table_1_to_10() {
    let hero = 16.0 / 9.0;
    let pair = |row| vec![tile(0, row, 3, 1, 1.5), tile(3, row, 3, 1, 1.5)];
    let thirds = |rows: std::ops::Range<u16>| -> Vec<Tile> {
        rows.flat_map(|row| (0..3).map(move |col| tile(col * 2, row, 2, 1, 1.0)))
            .collect()
    };
    assert_eq!(mosaic::layout(0), Vec::<Tile>::new());
    assert_eq!(
        mosaic::layout(1),
        vec![tile(0, 0, 6, 1, mosaic::OWN_ASPECT)]
    );
    assert_eq!(
        mosaic::layout(2),
        vec![tile(0, 0, 3, 1, 1.0), tile(3, 0, 3, 1, 1.0)]
    );
    assert_eq!(
        mosaic::layout(3),
        vec![
            tile(0, 0, 4, 2, 1.0),
            tile(4, 0, 2, 1, 1.0),
            tile(4, 1, 2, 1, 1.0)
        ]
    );
    assert_eq!(mosaic::layout(4), [pair(0), pair(1)].concat());
    assert_eq!(
        mosaic::layout(5),
        [
            pair(0),
            vec![
                tile(0, 1, 2, 1, 1.0),
                tile(2, 1, 2, 1, 1.0),
                tile(4, 1, 2, 1, 1.0)
            ]
        ]
        .concat()
    );
    assert_eq!(mosaic::layout(6), thirds(0..2));
    assert_eq!(
        mosaic::layout(7),
        [vec![tile(0, 0, 6, 1, hero)], thirds(1..3)].concat()
    );
    assert_eq!(mosaic::layout(8), [pair(0), thirds(1..3)].concat());
    assert_eq!(mosaic::layout(9), thirds(0..3));
    assert_eq!(
        mosaic::layout(10),
        [vec![tile(0, 0, 6, 1, hero)], thirds(1..4)].concat()
    );
    // More than the server allows: the four-grid's 3:2 pairs, as `getLayoutConfig`.
    assert_eq!(mosaic::layout(11).len(), 11);
    assert!(mosaic::layout(11).iter().all(|tile| tile.aspect == 1.5));

    // Placed at 550 px with 4 px gaps: the hero is 550 × 309.375, the thirds 180.67 square.
    let placed = mosaic::place(&mosaic::layout(7), mosaic::MAX_WIDTH);
    assert_eq!(placed.rects.len(), 7);
    let hero = placed.rects[0];
    assert!((hero.width - 550.0).abs() < 0.01 && (hero.height - 309.375).abs() < 0.01);
    let third = placed.rects[1];
    let side = (550.0 - 2.0 * mosaic::GAP) / 3.0;
    assert!((third.width - side).abs() < 0.01 && (third.height - side).abs() < 0.01);
    assert!((third.y - (309.375 + mosaic::GAP)).abs() < 0.01);
    let last = placed.rects[6];
    assert!((last.x - (2.0 * side + 2.0 * mosaic::GAP)).abs() < 0.01);
    assert!((placed.height - (309.375 + 2.0 * side + 2.0 * mosaic::GAP)).abs() < 0.01);
    // The 2fr tile of three spans both rows and the gap between them.
    let three = mosaic::place(&mosaic::layout(3), mosaic::MAX_WIDTH);
    assert!((three.rects[0].height - (three.rects[1].height * 2.0 + mosaic::GAP)).abs() < 0.01);

    // The showcase messages draw every image of the message in the mosaic.
    let app = app_with_history(Vec::new());
    let revealed = HashSet::new();
    for n in 1..=10 {
        let model = attachments::model(&app, &images(n), &ctx(&revealed));
        assert_eq!(model.mosaic.len(), n, "{n} images");
        assert!(model.items.is_empty());
    }
}

/// One image fits 550 × 350, never grows, keeps its aspect ratio (`fitMediaWithinBounds`).
#[test]
fn single_image_fit_550x350() {
    let max = (attachments::MAX_WIDTH, attachments::MAX_HEIGHT);
    assert_eq!(max, (550, 350));
    for ((width, height), fitted) in [
        ((1080, 1350), (280, 350)),
        ((1920, 1080), (550, 309)),
        ((2048, 512), (550, 138)),
        ((300, 300), (300, 300)),
        ((550, 350), (550, 350)),
        ((800, 800), (350, 350)),
        ((0, 0), (1, 1)),
    ] {
        assert_eq!(
            attachments::fit(width, height, max.0, max.1),
            fitted,
            "{width} x {height}"
        );
    }
    let app = app_with_history(Vec::new());
    let revealed = HashSet::new();
    let model = attachments::model(&app, &images(1), &ctx(&revealed));
    let single = &model.mosaic[0];
    assert_eq!((single.width, single.height), (280, 350));
    assert_eq!(single.kind, MediaKind::Image);
    assert_eq!(single.index, 0);
}

/// A spoiler is covered until clicked; with "Always" (`render_spoilers` 0) never.
#[test]
fn spoiler_hidden_until_clicked_and_setting_always() {
    use fluxer_proto::models::RenderSpoilers;

    assert!(spoiler::hidden(RenderSpoilers::OnClick, false, true, false));
    assert!(!spoiler::hidden(RenderSpoilers::OnClick, false, true, true));
    assert!(!spoiler::hidden(
        RenderSpoilers::OnClick,
        false,
        false,
        false
    ));
    assert!(!spoiler::hidden(RenderSpoilers::Always, false, true, false));
    assert!(spoiler::hidden(
        RenderSpoilers::IfModerator,
        false,
        true,
        false
    ));
    assert!(!spoiler::hidden(
        RenderSpoilers::IfModerator,
        true,
        true,
        false
    ));
    assert_eq!(spoiler::LABEL, "Spoiler");

    let mut app = app_with_history(Vec::new());
    let message = showcase(THREE_IMAGES);
    let spoiler_id = message.attachments[1].id;
    let mut revealed = HashSet::new();
    let model = attachments::model(&app, &message, &ctx(&revealed));
    assert_eq!(
        model
            .mosaic
            .iter()
            .map(|media| media.hidden)
            .collect::<Vec<_>>(),
        [false, true, false]
    );
    // Clicking the cover reveals it.
    let mut state = messages::State::default();
    state.sync(&app);
    let actions = messages::update(
        &mut state,
        messages::Message::Attachment {
            message: message.id,
            event: attachments::Message::RevealSpoiler(spoiler_id),
        },
        &app,
    );
    assert!(actions.is_empty());
    assert!(state.revealed_attachments().contains(&spoiler_id));
    revealed.insert(spoiler_id);
    let model = attachments::model(&app, &message, &ctx(&revealed));
    assert!(!model.mosaic[1].hidden);

    // "Always": nothing is covered.
    app.session.user_settings = Some(UserSettings::from(json!({ "render_spoilers": 0 })));
    let model = attachments::model(&app, &message, &ctx(&HashSet::new()));
    assert!(model.mosaic.iter().all(|media| !media.hidden));
}

/// An expired attachment leaves the mosaic and is drawn under "This attachment has expired";
/// an expired file's card says "Attachment expired".
#[test]
fn expired_overlay() {
    assert_eq!(attachments::EXPIRED_TEXT, "This attachment has expired");
    assert_eq!(file_card::EXPIRED_TEXT, "Attachment expired");
    let app = app_with_history(Vec::new());
    let revealed = HashSet::new();
    let model = attachments::model(&app, &showcase(EXPIRED), &ctx(&revealed));
    assert!(model.mosaic.is_empty());
    match model.items.as_slice() {
        [Item::Media(media)] => {
            assert!(media.expired);
            assert_eq!((media.width, media.height), (550, 309));
        }
        other => panic!("one expired picture, got {other:?}"),
    }

    // `expires_at` in the past counts too, as `mapAttachmentsWithExpiry`.
    let mut message = showcase(FILES);
    message.attachments[0].expires_at =
        Some(serde_json::from_value(json!("2025-01-01T00:00:00Z")).expect("a timestamp"));
    let model = attachments::model(&app, &message, &ctx(&revealed));
    match model.items.as_slice() {
        // The log is previewed inline (#377).
        [Item::File(old), Item::Text(new)] => {
            assert!(old.expired && old.download.is_none());
            assert!(!new.hidden);
        }
        other => panic!("a file card and a text preview, got {other:?}"),
    }
}

/// The card's icon follows the extension, as `getFileTypeIcon`; its name and size are split
/// and formatted as the original.
#[test]
fn file_card_icon_by_extension() {
    for (name, icon) in [
        ("photo.JPG", IconName::FileImage),
        ("diagram.svg", IconName::FileImage),
        ("release-notes.pdf", IconName::FilePdf),
        ("build.log", IconName::FileText),
        ("notes.md", IconName::FileText),
        ("report.docx", IconName::FileText),
        ("backup.tar.gz", IconName::FileArchive),
        ("song.flac", IconName::FileAudio),
        ("clip.mkv", IconName::FileVideo),
        ("main.rs", IconName::FileCode),
        ("data.csv", IconName::FileXls),
        ("slides.pptx", IconName::FilePpt),
        ("README", IconName::File),
        ("archive.unknown", IconName::File),
    ] {
        assert_eq!(file_card::icon(name), icon, "{name}");
    }
    assert_eq!(file_card::split_name("build.log"), ("build", ".log"));
    assert_eq!(file_card::split_name(".env"), (".env", ""));
    assert_eq!(file_card::format_size(0), "0B");
    assert_eq!(file_card::format_size(1000), "1000B");
    assert_eq!(file_card::format_size(38_211), "37.3kB");
    assert_eq!(file_card::format_size(1_048_576), "1MB");
    assert_eq!(file_card::format_size(5_905_580_032), "5.5GB");

    let app = app_with_history(Vec::new());
    let revealed = HashSet::new();
    let model = attachments::model(&app, &showcase(FILES), &ctx(&revealed));
    match model.items.as_slice() {
        // The log is previewed inline (#377): its name, its size, plain text.
        [Item::File(pdf), Item::Text(log)] => {
            assert_eq!(pdf.icon, IconName::FilePdf);
            assert_eq!(log.filename, "build.log");
            assert_eq!(log.size, "17.7kB");
            assert_eq!(log.language, Some("plaintext"));
            assert_eq!(log.text, None, "not asked for yet");
        }
        other => panic!("a file card and a text preview, got {other:?}"),
    }

    // "Show images and videos inline" off: pictures become file cards.
    let mut app = app_with_history(Vec::new());
    app.session.user_settings = Some(UserSettings::from(
        json!({ "inline_attachment_media": false }),
    ));
    let model = attachments::model(&app, &images(2), &ctx(&revealed));
    assert!(model.mosaic.is_empty());
    assert!(matches!(
        model.items.as_slice(),
        [Item::File(_), Item::File(_)]
    ));

    // Downloads hidden by the channel's policy (media channels, spec §18.2.2).
    let no_downloads = Ctx {
        policy: MediaPolicy { downloads: false },
        ..ctx(&revealed)
    };
    let model = attachments::model(
        &app_with_history(Vec::new()),
        &showcase(FILES),
        &no_downloads,
    );
    assert!(model.items.iter().all(|item| match item {
        Item::File(card) => card.download.is_none(),
        // Its "Download" is in its menu (`flaxative_core::menus::text_preview`).
        Item::Text(_) => true,
        _ => false,
    }));
}

/// The audio card plays its attachment through the store, one at a time, and stops it
/// again while it plays.
#[test]
fn audio_card_emits_play() {
    let message = showcase(AUDIO);
    let attachment = message.attachments[0].id;
    let mut app = app_with_history(vec![message.clone()]);
    let revealed = HashSet::new();
    let model = attachments::model(&app, &message, &ctx(&revealed));
    let card = match model.items.as_slice() {
        [Item::Audio(card)] => card.clone(),
        other => panic!("one audio card, got {other:?}"),
    };
    assert_eq!(card.attachment_id, attachment);
    assert!(!card.playing);
    assert_eq!(card.name, "voice-message");
    assert_eq!(card.extension, ".wav");
    assert_eq!(card.duration, "0:01");
    assert_eq!(card.press(), audio::Message::Play(attachment));

    let mut state = messages::State::default();
    state.sync(&app);
    let actions = messages::update(
        &mut state,
        messages::Message::Attachment {
            message: message.id,
            event: attachments::Message::Audio(card.press()),
        },
        &app,
    );
    assert!(matches!(
        actions.as_slice(),
        [UserAction::PlayAttachment { message_id, attachment_id }]
            if *message_id == message.id && *attachment_id == attachment
    ));

    // Once the store plays it (its player opening), the card shows pause and a press pauses it.
    for action in actions {
        let _ = app.apply(CoreEvent::User(action));
    }
    let model = attachments::model(&app, &message, &ctx(&revealed));
    let Some(Item::Audio(card)) = model.items.first() else {
        panic!("the audio card");
    };
    assert!(card.playing);
    assert_eq!(card.press(), audio::Message::Pause);
    let actions = messages::update(
        &mut state,
        messages::Message::Attachment {
            message: message.id,
            event: attachments::Message::Audio(card.press()),
        },
        &app,
    );
    assert!(matches!(actions.as_slice(), [UserAction::PauseAttachment]));

    // Paused, the card shows play again and a press resumes it (#576).
    for action in actions {
        let _ = app.apply(CoreEvent::User(action));
    }
    let model = attachments::model(&app, &message, &ctx(&revealed));
    let Some(Item::Audio(card)) = model.items.first() else {
        panic!("the audio card");
    };
    assert!(card.active);
    assert!(!card.playing);
    assert_eq!(card.press(), audio::Message::Play(attachment));
}

/// Clicking a picture opens the lightbox on it; a video's poster opens the video in the
/// browser; "Download" asks the store to save the file.
#[test]
fn media_clicks_open_the_lightbox_or_the_browser() {
    let pictures = images(3);
    let video = showcase(VIDEO);
    let app = app_with_history(vec![pictures.clone(), video.clone()]);
    let mut state = messages::State::default();
    state.sync(&app);
    let revealed = HashSet::new();
    let model = attachments::model(&app, &pictures, &ctx(&revealed));
    assert_eq!(
        model
            .mosaic
            .iter()
            .map(|media| media.index)
            .collect::<Vec<_>>(),
        [0, 1, 2]
    );
    let actions = messages::update(
        &mut state,
        messages::Message::Attachment {
            message: pictures.id,
            event: attachments::Message::Open(2),
        },
        &app,
    );
    assert!(matches!(
        actions.as_slice(),
        [UserAction::OpenMedia { channel_id, message_id, index: 2 }]
            if *channel_id == GENERAL && *message_id == pictures.id
    ));

    let model = attachments::model(&app, &video, &ctx(&revealed));
    let poster = &model.mosaic[0];
    assert_eq!(poster.kind, MediaKind::Video);
    let actions = messages::update(
        &mut state,
        messages::Message::Attachment {
            message: video.id,
            event: attachments::Message::OpenUrl(poster.url.clone()),
        },
        &app,
    );
    assert!(matches!(actions.as_slice(), [UserAction::OpenUrl(url)] if url.as_str() == poster.url));

    let actions = messages::update(
        &mut state,
        messages::Message::Attachment {
            message: video.id,
            event: attachments::Message::Download {
                url: poster.url.clone(),
                filename: "composer.mp4".to_owned(),
            },
        },
        &app,
    );
    assert!(matches!(
        actions.as_slice(),
        [UserAction::SaveAttachment { url, filename }]
            if *url == poster.url && filename == "composer.mp4"
    ));
}

/// Stickers are 10 rem squares asked for at 320 px (`MessageStickers.module.css`,
/// `getStickerURL`), animated ones animated.
#[test]
fn stickers_are_160px_squares() {
    const STICKER: u64 = 1_554_255_033_162_268_672;
    assert_eq!(sticker::SIZE, 160.0);
    let app = app_with_history(Vec::new());
    let stickers = sticker::models(&app, &showcase(STICKER));
    assert_eq!(stickers.len(), 1);
    assert_eq!(stickers[0].name, "dance");
    assert!(stickers[0].animated.is_some());
    assert!(
        stickers[0]
            .still
            .query()
            .unwrap_or_default()
            .contains("size=320")
    );
}

/// The message of `textchat/history.json` with a Tenor GIFV as its fourth embed.
const GIFV_MESSAGE: u64 = 1_554_254_278_187_548_672;

/// The video attachment of the showcase flagged animated: an MP4 GIF.
fn mp4_gif() -> Message {
    let mut message = showcase(VIDEO);
    message.attachments[0].flags |= fluxer_proto::models::AttachmentFlags::IS_ANIMATED.bits();
    message
}

/// `message_list` reports the rows in view; the GIFVs of those rows are told to the store
/// (with the URL their embed carries) when they come into view, when their row's hover
/// changes, and when they leave it (`GifViewportGate.ts`, `useShouldAnimate.ts`).
#[test]
fn gifv_reports_visibility_and_hover() {
    use flaxative_core::chat::video::VideoTarget;
    use flaxative_ui::widgets::video_player::{Players, gifv_targets};

    let gifv = showcase(GIFV_MESSAGE);
    let gif_attachment = mp4_gif();
    let app = app_with_history(vec![gifv.clone(), gif_attachment.clone()]);
    let embed = VideoTarget::Embed {
        message_id: gifv.id,
        embed_index: 3,
    };
    let url = "https://fluxer.forked.io/media/external/party.mp4".to_owned();
    assert_eq!(gifv_targets(&gifv), vec![(embed, url.clone())]);
    let attachment = VideoTarget::Attachment {
        message_id: gif_attachment.id,
        attachment_id: gif_attachment.attachments[0].id,
    };
    assert_eq!(gifv_targets(&gif_attachment).len(), 1);
    assert_eq!(gifv_targets(&gif_attachment)[0].0, attachment);
    // A plain video is not a GIFV.
    assert!(gifv_targets(&showcase(VIDEO)).is_empty());

    let view = |visible: bool, hovered: bool| UserAction::GifvView {
        target: embed,
        url: url.clone(),
        visible,
        hovered,
    };
    let mut players = Players::default();
    assert_same!(
        players.gifv_views(&app, &[gifv.id], None),
        vec![view(true, false)]
    );
    // Nothing changed, nothing told.
    assert!(players.gifv_views(&app, &[gifv.id], None).is_empty());
    assert_same!(
        players.gifv_views(&app, &[gifv.id], Some(gifv.id)),
        vec![view(true, true)]
    );
    assert_same!(
        players.gifv_views(&app, &[gifv.id], None),
        vec![view(true, false)]
    );
    assert_same!(
        players.gifv_views(&app, &[], None),
        vec![view(false, false)]
    );
    assert!(players.gifv_views(&app, &[], None).is_empty());

    // The thread side panel's list counts too, while its thread is open there (#475).
    let mut app = app;
    assert!(players.panel_gifv_views(&app, &[gifv.id], None).is_empty());
    app.chat.threads.open_panel = Some(gifv.channel_id);
    assert_same!(
        players.panel_gifv_views(&app, &[gifv.id], None),
        vec![view(true, false)]
    );
    // The channel's list reporting nothing leaves the panel's in view.
    assert!(players.gifv_views(&app, &[], None).is_empty());
    assert_same!(
        players.panel_gifv_views(&app, &[], None),
        vec![view(false, false)]
    );
}

/// A GIFV shows its poster until its player shows frames, then the player.
#[test]
fn gifv_shows_poster_until_playing() {
    use flaxative_core::chat::video::{MediaEvent, VideoTarget};
    use flaxative_core::selectors::gifv_playing;

    let gifv = showcase(GIFV_MESSAGE);
    let mut app = app_with_history(vec![gifv.clone()]);
    app.apply(CoreEvent::User(UserAction::WindowFocus(true)));
    let target = VideoTarget::Embed {
        message_id: gifv.id,
        embed_index: 3,
    };
    app.apply(CoreEvent::User(UserAction::GifvView {
        target,
        url: "https://fluxer.forked.io/media/external/party.mp4".to_owned(),
        visible: true,
        hovered: false,
    }));
    let player = app
        .chat
        .video
        .find(&target)
        .expect("a GIFV player opens in view")
        .id;
    assert_eq!(
        gifv_playing(&app, &target),
        None,
        "the poster while loading"
    );
    app.apply(CoreEvent::Media(MediaEvent::Opened {
        id: player,
        duration: Some(std::time::Duration::from_secs(2)),
        width: 498,
        height: 280,
        has_audio: false,
    }));
    assert_eq!(gifv_playing(&app, &target), Some(player));
}

/// An MP4 GIF attachment is drawn as a GIFV; a click opens the lightbox on it, as on a
/// picture, while a video's poster plays it inline.
#[test]
fn gifv_click_opens_lightbox() {
    use flaxative_core::chat::video::VideoTarget;
    use flaxative_ui::widgets::video_player;

    let gif = mp4_gif();
    let video = showcase(VIDEO);
    let app = app_with_history(vec![gif.clone()]);
    let revealed = HashSet::new();
    let model = attachments::model(&app, &gif, &ctx(&revealed));
    let media = &model.mosaic[0];
    assert_eq!(media.kind, MediaKind::Gifv);
    assert_eq!(
        attachments::click(media, true),
        attachments::Message::Open(0)
    );
    let mut state = messages::State::default();
    state.sync(&app);
    let actions = messages::update(
        &mut state,
        messages::Message::Attachment {
            message: gif.id,
            event: attachments::click(media, true),
        },
        &app,
    );
    assert!(matches!(
        actions.as_slice(),
        [UserAction::OpenMedia { message_id, index: 0, .. }] if *message_id == gif.id
    ));

    let model = attachments::model(&app, &video, &ctx(&revealed));
    let poster = &model.mosaic[0];
    assert_eq!(poster.kind, MediaKind::Video);
    assert_eq!(
        attachments::click(poster, true),
        attachments::Message::Video(video_player::Message::Play(VideoTarget::Attachment {
            message_id: video.id,
            attachment_id: poster.attachment_id,
        }))
    );
    // Without inline players (search results), the browser, as before.
    assert_eq!(
        attachments::click(poster, false),
        attachments::Message::OpenUrl(poster.url.clone())
    );
}
