//! The text of text and code attachments for their inline preview (#377): which files get
//! one (`shouldPreviewAttachment`), their language, and the fetch the store asks for once.

use flaxative_core::chat::text_previews::{
    TEXT_PREVIEW_MAX_BYTES, TextPreview, TextPreviews, language_of, should_preview,
};
use flaxative_core::voice::MediaPurpose;
use flaxative_core::{ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::models::Attachment;
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::json;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// Logged in with the READY fixture: the chat reducers run.
fn logged_in() -> App {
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
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

fn attachment(filename: &str, content_type: Option<&str>, size: u64) -> Attachment {
    serde_json::from_value(json!({
        "id": "1554253770680958976",
        "filename": filename,
        "content_type": content_type,
        "size": size,
        "url": format!("https://media.example/attachments/1/2/{filename}"),
        "proxy_url": format!("https://media.example/attachments/1/2/{filename}"),
    }))
    .expect("an attachment")
}

#[test]
fn which_files_are_previewed() {
    assert!(should_preview(&attachment(
        "build.log",
        Some("text/plain"),
        18_093
    )));
    assert!(should_preview(&attachment("main.py", None, 100)));
    assert!(should_preview(&attachment(
        "data",
        Some("application/json"),
        100
    )));
    assert!(
        should_preview(&attachment("Dockerfile", None, 100)),
        "the name as extension"
    );
    assert!(!should_preview(&attachment(
        "notes.pdf",
        Some("application/pdf"),
        100
    )));
    assert!(!should_preview(&attachment(
        "photo.png",
        Some("image/png"),
        100
    )));
    assert!(
        !should_preview(&attachment(
            "huge.log",
            Some("text/plain"),
            TEXT_PREVIEW_MAX_BYTES + 1
        )),
        "over 128 KiB"
    );
    let mut expired = attachment("build.log", Some("text/plain"), 10);
    expired.expired = true;
    assert!(!should_preview(&expired));

    assert_eq!(
        language_of(&attachment("a.ts", None, 1)),
        Some("typescript")
    );
    assert_eq!(
        language_of(&attachment("a.log", None, 1)),
        Some("plaintext")
    );
    assert_eq!(
        language_of(&attachment("script", Some("application/x-sh"), 1)),
        Some("bash")
    );
    assert_eq!(language_of(&attachment("a.weird", None, 1)), None);
}

fn fetches(effects: &[Effect]) -> Vec<(String, MediaPurpose)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::FetchMedia { url, purpose },
                ..
            } => Some((url.clone(), purpose.clone())),
            _ => None,
        })
        .collect()
}

fn previews(app: &App) -> &TextPreviews {
    &app.chat.text_previews
}

#[test]
fn the_text_is_fetched_once_and_kept() {
    let mut app = logged_in();
    let id = Snowflake(1_554_253_770_680_958_976);
    let load = CoreEvent::User(UserAction::LoadTextPreview {
        attachment_id: id,
        url: "https://media.example/build.log".to_owned(),
    });
    let effects = app.apply(load.clone());
    assert_eq!(
        fetches(&effects),
        vec![(
            "https://media.example/build.log".to_owned(),
            MediaPurpose::Text { attachment_id: id }
        )]
    );
    assert_eq!(previews(&app).get(id), Some(&TextPreview::Loading));
    assert!(fetches(&app.apply(load.clone())).is_empty(), "asked once");

    app.apply(CoreEvent::Api(ApiResult::AttachmentText {
        attachment_id: id,
        text: Some("line 1\nline 2".to_owned()),
    }));
    assert!(
        matches!(previews(&app).get(id), Some(TextPreview::Loaded(text)) if &**text == "line 1\nline 2")
    );
    assert!(fetches(&app.apply(load)).is_empty(), "kept");

    // Over the cap: the size error.
    let big = Snowflake(7);
    app.apply(CoreEvent::User(UserAction::LoadTextPreview {
        attachment_id: big,
        url: "https://media.example/big.log".to_owned(),
    }));
    app.apply(CoreEvent::Api(ApiResult::AttachmentText {
        attachment_id: big,
        text: None,
    }));
    assert_eq!(previews(&app).get(big), Some(&TextPreview::TooLarge));

    // A failed download: the network error.
    let lost = Snowflake(8);
    let effects = app.apply(CoreEvent::User(UserAction::LoadTextPreview {
        attachment_id: lost,
        url: "https://media.example/lost.log".to_owned(),
    }));
    let request = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("a request");
    app.apply(CoreEvent::EffectFailed {
        id: request,
        error: flaxative_core::CoreError::Network("offline".to_owned()),
    });
    assert_eq!(previews(&app).get(lost), Some(&TextPreview::Failed));

    // Expanding is remembered per attachment.
    assert!(!previews(&app).is_expanded(id));
    app.apply(CoreEvent::User(UserAction::ToggleTextPreview(id)));
    assert!(previews(&app).is_expanded(id));
    app.apply(CoreEvent::User(UserAction::ToggleTextPreview(id)));
    assert!(!previews(&app).is_expanded(id));
}

/// `parseCsvRows` (`CsvAttachmentPreviewUtils.test.ts`): commas and line breaks inside
/// quotes stay in the cell, `""` is a quote, CRLF is one break, a last break adds no row.
#[test]
fn csv_rows_follow_the_original_parser() {
    use flaxative_core::chat::text_previews::{csv_rows, is_csv};
    let rows = |text: &str| csv_rows(text);
    assert!(rows("").is_empty());
    assert_eq!(
        rows("name,age\r\nada,36\n"),
        vec![vec!["name", "age"], vec!["ada", "36"]]
    );
    assert_eq!(
        rows("\"a, b\",\"say \"\"hi\"\"\"\n\"two\nlines\",x"),
        vec![vec!["a, b", "say \"hi\""], vec!["two\nlines", "x"]]
    );
    assert_eq!(rows("a,\n,b"), vec![vec!["a", ""], vec!["", "b"]]);
    assert!(is_csv(&attachment("data.CSV", None, 10)));
    assert!(is_csv(&attachment(
        "export",
        Some("text/csv; charset=utf-8"),
        10
    )));
    assert!(!is_csv(&attachment("build.log", Some("text/plain"), 10)));
}

/// The copy button puts the loaded text on the clipboard; "Wrap text" flips for every
/// preview; the "More options" menu has "Download" and, but for a CSV file, "Wrap text".
#[test]
fn copy_wrap_and_the_more_options_menu() {
    use flaxative_core::chat::port::ClipboardWrite;
    use flaxative_core::menus::{MenuItemKind, text_preview};

    let mut app = logged_in();
    let id = Snowflake(1_554_253_770_680_958_976);
    // Nothing to copy before the text is in.
    let effects = app.apply(CoreEvent::User(UserAction::CopyTextPreview(id)));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Clipboard(_)))
    );
    app.apply(CoreEvent::User(UserAction::LoadTextPreview {
        attachment_id: id,
        url: "https://media.example/build.log".to_owned(),
    }));
    app.apply(CoreEvent::Api(ApiResult::AttachmentText {
        attachment_id: id,
        text: Some("line 1\nline 2".to_owned()),
    }));
    let effects = app.apply(CoreEvent::User(UserAction::CopyTextPreview(id)));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Clipboard(ClipboardWrite::Text(text)) if text == "line 1\nline 2"
    )));

    assert!(!previews(&app).wrap);
    app.apply(CoreEvent::User(UserAction::ToggleTextPreviewWrap));
    assert!(previews(&app).wrap);

    // The menu of a message's attachment: the READY fixture's channel with a loaded message.
    let channel = Snowflake(1_554_245_923_565_993_984);
    let message_id = Snowflake(1_554_250_000_000_000_042);
    let message: fluxer_proto::Message = serde_json::from_value(json!({
        "id": message_id.to_string(),
        "channel_id": channel.to_string(),
        "author": {"id": "1554240000000000002", "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": "",
        "timestamp": "2026-11-11T14:00:00.000Z",
        "attachments": [
            attachment("build.log", Some("text/plain"), 100),
            {
                "id": "1554253770680958977",
                "filename": "data.csv",
                "content_type": "text/csv",
                "size": 10,
                "url": "https://media.example/attachments/1/2/data.csv",
                "proxy_url": "https://media.example/attachments/1/2/data.csv",
            },
        ],
    }))
    .expect("a message");
    app.apply(CoreEvent::User(UserAction::SelectChannel(channel)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: channel,
        before: None,
        items: vec![message],
    }));
    let menu = text_preview(&app, channel, message_id, id, true);
    let rows: Vec<(&str, &MenuItemKind)> = menu.groups[0]
        .iter()
        .map(|item| (item.label.as_str(), &item.kind))
        .collect();
    assert!(matches!(
        rows.as_slice(),
        [
            ("Download", MenuItemKind::Action(UserAction::SaveAttachment { filename, .. })),
            ("Wrap text", MenuItemKind::Toggle { checked: true, action: UserAction::ToggleTextPreviewWrap }),
        ] if filename == "build.log"
    ));
    // Downloads hidden: only the checkbox; a CSV file: only "Download".
    let menu = text_preview(&app, channel, message_id, id, false);
    assert_eq!(menu.groups[0].len(), 1);
    assert_eq!(menu.groups[0][0].label, "Wrap text");
    let menu = text_preview(
        &app,
        channel,
        message_id,
        Snowflake(1_554_253_770_680_958_977),
        true,
    );
    assert_eq!(menu.groups[0].len(), 1);
    assert_eq!(menu.groups[0][0].label, "Download");
    // An unknown attachment: no menu.
    assert!(text_preview(&app, channel, message_id, Snowflake(9), true).is_empty());
}
