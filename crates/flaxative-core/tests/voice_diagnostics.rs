//! "Copy voice diagnostics" (#1226; Settings spec §12, row 70; `UserAreaPopout.tsx:619-631`):
//! in developer mode the user-area popout's row asks the runtime for the text `--debug-info`
//! prints ([`SettingsCommand::CollectDiagnostics`]); its answer goes to the clipboard as it
//! is, with the toast. The text never shows in a `Debug`.

use flaxative_core::chat::ClipboardWrite;
use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::settings::diagnostics::{COPIED, DiagnosticsText};
use flaxative_core::settings::{SettingsAction, SettingsCommand, developer_mode_change};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, WellKnown};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// What a `--debug-info` text looks like, made up.
const REPORT: &str = "flaxative 0.1.0 (git 0123456789ab)\nos: linux x86_64 (Example OS)\n\
                      config dir: /home/example/.config/flaxative\n";

fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), String::new()),
        cached_ready: None,
    }));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "someone@example.com".to_owned(),
        password: SecretString::from("made up"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

fn developer_app() -> App {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::Settings(
        developer_mode_change(true),
    )));
    assert!(app.user_settings.developer_mode());
    app
}

fn press(app: &mut App) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::CopyVoiceDiagnostics,
    )))
}

fn collects(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| {
            matches!(
                effect,
                Effect::Settings(SettingsCommand::CollectDiagnostics)
            )
        })
        .count()
}

fn copied(effects: &[Effect]) -> Vec<&str> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Clipboard(ClipboardWrite::Text(text)) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn only_in_developer_mode() {
    let mut app = app();
    assert!(press(&mut app).is_empty(), "the row is not offered");
    assert!(!app.user_settings.diagnostics.collecting());
}

#[test]
fn the_runtimes_text_goes_to_the_clipboard_as_it_is() {
    let mut app = developer_app();
    let effects = press(&mut app);
    assert_eq!(collects(&effects), 1, "{effects:?}");
    assert!(app.user_settings.diagnostics.collecting());
    // Collecting takes a moment (the GPUs, the codecs): a second press asks nothing more.
    assert_eq!(collects(&press(&mut app)), 0);

    let answer = ApiResult::DiagnosticsCollected(Some(DiagnosticsText::new(REPORT)));
    assert!(!format!("{answer:?}").contains("example"), "{answer:?}");
    let effects = app.apply(CoreEvent::Api(answer));
    assert_eq!(copied(&effects), vec![REPORT]);
    assert_eq!(app.admin.toast.as_deref(), Some(COPIED));
    assert!(!app.user_settings.diagnostics.collecting());
    assert!(!format!("{:?}", app.user_settings).contains("example"));

    // Asked again, collected again.
    assert_eq!(collects(&press(&mut app)), 1);
}

#[test]
fn no_text_copies_nothing_and_a_stray_answer_is_ignored() {
    let mut app = developer_app();
    press(&mut app);
    let effects = app.apply(CoreEvent::Api(ApiResult::DiagnosticsCollected(None)));
    assert!(copied(&effects).is_empty());
    assert!(!app.user_settings.diagnostics.collecting());
    assert_eq!(collects(&press(&mut app)), 1, "it can be asked again");
    app.apply(CoreEvent::Api(ApiResult::DiagnosticsCollected(None)));

    // Nothing asked: an answer is not put on the clipboard.
    let effects = app.apply(CoreEvent::Api(ApiResult::DiagnosticsCollected(Some(
        DiagnosticsText::new(REPORT),
    ))));
    assert!(copied(&effects).is_empty(), "{effects:?}");
}
