//! The media context menu (#1211, `MediaMenuData.tsx`): its rows, labels and order for each
//! kind of media, the media channel's download policy, the star's two states, and what
//! "Copy … link" puts on the clipboard. Driven through `App::apply` and the builder.

use flaxative_core::chat::ClipboardWrite;
use flaxative_core::chat::attachment_actions::LINK_COPIED;
use flaxative_core::menus::media::{self, MediaKind, suggested_name};
use flaxative_core::menus::{MenuItemKind, MenuModel, MenuRow};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, MediaItem, UserAction};
use fluxer_proto::models::FavoriteMeme;
use fluxer_proto::{GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MEMES: &str = include_str!("../../../fixtures/rest/memes.json");

const ME: u64 = 1_554_240_000_000_000_001;
/// `#general` of the READY fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const MESSAGE: Snowflake = Snowflake(1_554_260_000_000_000_000);
const PHOTO: Snowflake = Snowflake(1_554_261_000_000_000_001);
const ANIMATED: Snowflake = Snowflake(1_554_261_000_000_000_002);
const CLIP: Snowflake = Snowflake(1_554_261_000_000_000_003);
const NOTES: Snowflake = Snowflake(1_554_261_000_000_000_004);
const SAVED: Snowflake = Snowflake(1_554_261_000_000_000_005);
/// The content hash of the saved media fixture's second item.
const SAVED_HASH: &str = "b3f1c0";

fn attachment(id: Snowflake, filename: &str, content_type: &str, extra: Value) -> Value {
    let mut value = json!({
        "id": id.to_string(),
        "filename": filename,
        "content_type": content_type,
        "size": 1000,
        "url": format!("https://media.example.invalid/attachments/1/{id}/{filename}?ex=1&hm=sig"),
        "proxy_url": format!("https://media.example.invalid/attachments/1/{id}/{filename}?ex=1&hm=sig&format=webp"),
        "width": 400,
        "height": 300,
        "flags": 0,
    });
    if let (Some(base), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
        for (key, field) in extra {
            base.insert(key.clone(), field.clone());
        }
    }
    value
}

fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    let message: Message = serde_json::from_value(json!({
        "id": MESSAGE.to_string(),
        "channel_id": TEXT.to_string(),
        "author": {"id": ME.to_string(), "username": "me", "discriminator": "0000"},
        "type": 0,
        "flags": 0,
        "content": "look",
        "timestamp": "2026-11-12T10:00:00.000Z",
        "edited_timestamp": null,
        "pinned": false,
        "mention_everyone": false,
        "tts": false,
        "mentions": [],
        "mention_roles": [],
        "attachments": [
            attachment(PHOTO, "cat.png", "image/png", json!({})),
            attachment(ANIMATED, "dance.webp", "image/webp", json!({"flags": 1 << 5})),
            attachment(CLIP, "clip.mp4", "video/mp4", json!({})),
            attachment(NOTES, "notes.txt", "text/plain", json!({"width": null, "height": null})),
            attachment(SAVED, "saved.png", "image/png", json!({"content_hash": SAVED_HASH})),
        ],
        "embeds": [{
            "type": "image",
            "url": "https://example.com/pictures/dog%20park.jpg",
            "image": {
                "url": "https://example.com/pictures/dog%20park.jpg",
                "proxy_url": "https://media.example.invalid/external/x/dog.jpg?width=400&format=webp",
                "width": 100,
                "height": 100,
            },
        }, {
            "type": "gifv",
            "url": "https://tenor.example/view/wave",
            "thumbnail": {"url": "https://tenor.example/wave.png", "width": 100, "height": 100},
            "video": {"url": "https://tenor.example/wave.mp4", "width": 100, "height": 100},
        }],
    }))
    .expect("message");
    app.apply(CoreEvent::User(UserAction::SelectChannel(TEXT)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: vec![message],
    }));
    let memes: Vec<FavoriteMeme> = serde_json::from_str(MEMES).expect("memes fixture");
    app.apply(CoreEvent::Api(ApiResult::Memes(memes)));
    app
}

/// The rows' labels, `—` for a separator.
fn labels(model: &MenuModel) -> Vec<String> {
    model
        .flatten()
        .into_iter()
        .map(|row| match row {
            MenuRow::Item(item) => item.label.clone(),
            MenuRow::Separator => "—".to_owned(),
        })
        .collect()
}

fn action<'m>(model: &'m MenuModel, label: &str) -> &'m UserAction {
    model
        .groups
        .iter()
        .flatten()
        .find(|item| item.label == label)
        .and_then(|item| match &item.kind {
            MenuItemKind::Action(action) => Some(action),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no row {label:?}"))
}

#[test]
fn an_image_has_the_originals_rows_in_order() {
    let app = app();
    let model = media::media(&app, TEXT, MESSAGE, MediaItem::Attachment(PHOTO), true);
    assert_eq!(
        labels(&model),
        [
            "Add to favorites",
            "—",
            "Copy image",
            "Download image",
            "Copy image link",
            "Open image link",
        ]
    );
    assert!(matches!(
        action(&model, "Download image"),
        UserAction::SaveAttachment { url, filename }
            if filename == "cat.png" && url.starts_with("https://media.example.invalid/attachments/1/")
    ));
    assert!(matches!(
        action(&model, "Copy image"),
        UserAction::CopyAttachmentImage {
            media: MediaItem::Attachment(PHOTO),
            ..
        }
    ));
    assert!(matches!(
        action(&model, "Open image link"),
        UserAction::OpenUrl(url) if url.path().ends_with("/cat.png")
    ));
}

#[test]
fn each_kind_names_itself() {
    let app = app();
    let rows = |media| labels(&media::media(&app, TEXT, MESSAGE, media, true));
    assert_eq!(
        rows(MediaItem::Attachment(ANIMATED)),
        [
            "Add to saved media",
            "—",
            "Copy GIF",
            "Download GIF",
            "Copy GIF link",
            "Open GIF link",
        ]
    );
    assert_eq!(
        rows(MediaItem::Attachment(CLIP))[2..],
        [
            "Copy video",
            "Download video",
            "Copy video link",
            "Open video link"
        ]
    );
    // A file: "Copy link" copies its link, and there is no second link row.
    assert_eq!(
        rows(MediaItem::Attachment(NOTES))[2..],
        ["Copy link", "Download file", "Open file link"]
    );
    assert_eq!(
        rows(MediaItem::Embed(0))[2..],
        [
            "Copy image",
            "Download image",
            "Copy image link",
            "Open image link"
        ]
    );
    assert_eq!(
        rows(MediaItem::Embed(1))[2..],
        ["Copy GIF", "Download GIF", "Copy GIF link", "Open GIF link"]
    );
}

#[test]
fn an_embed_downloads_its_proxy_copy_and_opens_through_the_warning() {
    let app = app();
    let model = media::media(&app, TEXT, MESSAGE, MediaItem::Embed(0), true);
    assert!(matches!(
        action(&model, "Download image"),
        UserAction::SaveAttachment { url, filename }
            if url == "https://media.example.invalid/external/x/dog.jpg" && filename == "dog park.jpg"
    ));
    assert!(matches!(
        action(&model, "Open image link"),
        UserAction::OpenExternal { url } if url == "https://example.com/pictures/dog%20park.jpg"
    ));
}

#[test]
fn a_saved_item_offers_its_removal() {
    let app = app();
    let model = media::media(&app, TEXT, MESSAGE, MediaItem::Attachment(SAVED), true);
    assert_eq!(labels(&model)[0], "Remove from favorites");
    assert!(matches!(
        action(&model, "Remove from favorites"),
        UserAction::FavoriteAttachment { media: MediaItem::Attachment(SAVED), name, .. } if name.is_empty()
    ));
}

/// `isMediaDownloadHidden`: only the star is left for pictures, GIFs and videos; a file keeps
/// its rows.
#[test]
fn a_channel_that_hides_downloads_keeps_only_the_star() {
    let app = app();
    for media in [
        MediaItem::Attachment(PHOTO),
        MediaItem::Attachment(ANIMATED),
        MediaItem::Attachment(CLIP),
        MediaItem::Embed(0),
    ] {
        let model = media::media(&app, TEXT, MESSAGE, media, false);
        assert_eq!(labels(&model).len(), 1, "{media:?}: {:?}", labels(&model));
    }
    let model = media::media(&app, TEXT, MESSAGE, MediaItem::Attachment(NOTES), false);
    assert_eq!(labels(&model).len(), 5);
}

#[test]
fn an_unknown_item_has_no_menu() {
    let app = app();
    assert!(
        media::media(
            &app,
            TEXT,
            MESSAGE,
            MediaItem::Attachment(Snowflake(9)),
            true
        )
        .is_empty()
    );
    assert!(media::media(&app, TEXT, Snowflake(9), MediaItem::Attachment(PHOTO), true).is_empty());
}

#[test]
fn copy_link_copies_the_originals_url_with_its_toast() {
    let mut app = app();
    for (media, url) in [
        (
            MediaItem::Attachment(PHOTO),
            format!("https://media.example.invalid/attachments/1/{PHOTO}/cat.png?ex=1&hm=sig"),
        ),
        (
            MediaItem::Embed(0),
            "https://example.com/pictures/dog%20park.jpg".to_owned(),
        ),
    ] {
        let before = app.chat.attachments.toasts;
        let effects = app.apply(CoreEvent::User(UserAction::CopyMediaLink {
            channel_id: TEXT,
            message_id: MESSAGE,
            media,
        }));
        assert!(
            matches!(effects.as_slice(), [Effect::Clipboard(ClipboardWrite::Text(text))] if *text == url),
            "{effects:?}"
        );
        assert_eq!(app.chat.attachments.toast.as_deref(), Some(LINK_COPIED));
        assert_eq!(app.chat.attachments.toasts, before + 1);
    }
    assert!(
        app.apply(CoreEvent::User(UserAction::CopyMediaLink {
            channel_id: TEXT,
            message_id: MESSAGE,
            media: MediaItem::Attachment(Snowflake(9)),
        }))
        .is_empty()
    );
}

#[test]
fn suggested_names() {
    for (url, kind, name) in [
        (
            "https://x.example/a/cat.png?x=1",
            MediaKind::Image,
            "cat.png",
        ),
        ("https://x.example/a/cat", MediaKind::Image, "cat.png"),
        (
            "https://x.example/a/dance.webp",
            MediaKind::Gif,
            "dance.gif",
        ),
        (
            "https://x.example/a/dog%20park.jpg",
            MediaKind::Image,
            "dog park.jpg",
        ),
        ("https://x.example/", MediaKind::Video, "download.mp4"),
        ("not a url", MediaKind::File, "download"),
    ] {
        assert_eq!(suggested_name(url, kind), name, "{url}");
    }
}
