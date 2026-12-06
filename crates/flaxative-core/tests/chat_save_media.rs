//! Saving an attachment (#1211): "Download" opens the save dialog, and the runtime's answer
//! (`CoreEvent::MediaSave`) puts up a toast that names the file. Driven only through
//! `App::apply`.

use flaxative_core::chat::attachment_actions::{self, saved_toast};
use flaxative_core::chat::{FileDialog, MediaSaved};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, WellKnown};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const URL: &str = "https://media.example.invalid/attachments/1/2/cat.png?ex=6a&is=6b&hm=signature";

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
    app
}

fn save(url: &str, filename: &str) -> CoreEvent {
    CoreEvent::User(UserAction::SaveAttachment {
        url: url.to_owned(),
        filename: filename.to_owned(),
    })
}

/// The hover button's and the viewer's "Download" did nothing before #1211: the action was
/// still a stub.
#[test]
fn download_opens_the_save_dialog() {
    let mut app = app();
    let effects = app.apply(save(URL, "cat.png"));
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::OpenFileDialog(FileDialog::SaveAttachment { url, filename })]
                if url == URL && filename == "cat.png"
        ),
        "{effects:?}"
    );
    // An attachment without a URL (expired, unavailable) has nothing to download.
    assert!(app.apply(save("", "cat.png")).is_empty());
    assert!(
        app.chat.attachments.toast.is_none(),
        "no toast before the answer"
    );
}

#[test]
fn each_outcome_puts_up_its_toast_naming_the_file() {
    let mut app = app();
    let cases = [
        (
            MediaSaved::Saved {
                name: "cat.png".to_owned(),
            },
            "Saved: cat.png",
        ),
        (
            MediaSaved::SavedToDownloads {
                name: "cat (1).png".to_owned(),
            },
            "Saved to Downloads: cat (1).png",
        ),
        (
            MediaSaved::Failed {
                name: "cat.png".to_owned(),
            },
            "Could not save: cat.png",
        ),
    ];
    for (count, (outcome, toast)) in cases.into_iter().enumerate() {
        assert_eq!(saved_toast(&outcome), toast);
        let effects = app.apply(CoreEvent::MediaSave(outcome));
        assert!(effects.is_empty(), "{effects:?}");
        assert_eq!(app.chat.attachments.toast.as_deref(), Some(toast));
        assert_eq!(app.chat.attachments.toasts, count as u64 + 1);
    }
}

/// The screen shows a toast when the count grows, so the same toast twice shows twice.
#[test]
fn the_same_toast_again_counts_again() {
    let mut app = app();
    let saved = || {
        CoreEvent::MediaSave(MediaSaved::Saved {
            name: "cat.png".to_owned(),
        })
    };
    app.apply(saved());
    let first = app.chat.attachments.toasts;
    app.apply(saved());
    assert_eq!(app.chat.attachments.toasts, first + 1);
    assert_eq!(
        app.chat.attachments.toast.as_deref(),
        Some("Saved: cat.png")
    );
}

#[test]
fn the_strings() {
    assert_eq!(attachment_actions::SAVED, "Saved:");
    assert_eq!(
        attachment_actions::SAVED_TO_DOWNLOADS,
        "Saved to Downloads:"
    );
    assert_eq!(attachment_actions::COULD_NOT_SAVE, "Could not save:");
}
