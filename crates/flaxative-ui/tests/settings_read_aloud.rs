//! Read aloud's settings (plan Task 15, spec §10): Accessibility → Text-to-speech and
//! Notifications → Text-to-speech, their models and what they write.

mod common;

use flaxative_core::read_aloud::machine::{NaturalFailure, ReadAloudAction, SpeechEvent};
use flaxative_core::read_aloud::voices::NarratorVoice;
use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::local::{LocalChange, Narration};
use flaxative_core::settings::queue::PrefsChange;
use flaxative_core::{App, SettingsTab, UserAction};
use flaxative_ui::screens::settings::accessibility::{self, Message, State, TtsStatus};
use flaxative_ui::screens::settings::notifications::{
    self, NotificationsModel, NotificationsSection,
};
use flaxative_ui::screens::settings::{self as settings_screen, Outcome};
use fluxer_proto::models::settings::UserSettings;
use serde_json::json;

fn dbg<T: std::fmt::Debug>(value: T) -> String {
    format!("{value:?}")
}

/// The text-chat store with this machine's settings loaded (the `[read_aloud]` table is
/// written into them).
fn app() -> App {
    // The startup load hands the store this machine's settings (a zone of UTC).
    common::app_with_history_in_zone(0, Vec::new())
}

fn write_prefs(app: &mut App, change: PrefsChange) {
    common::user(
        app,
        UserAction::Settings(SettingsAction::WritePrefs(vec![change])),
    );
}

fn local(app: &mut App, change: LocalChange) {
    common::user(app, UserAction::Settings(SettingsAction::Local(change)));
}

fn set_locale(app: &mut App, locale: &str) {
    app.session.user_settings = Some(UserSettings::from(json!({ "locale": locale })));
}

fn speech(app: &mut App, event: SpeechEvent) {
    app.apply(flaxative_core::CoreEvent::Speech(event));
}

#[test]
fn speed_shows_snapped_rate_and_writes_on_change() {
    let mut app = app();
    write_prefs(&mut app, PrefsChange::TtsRate(0.4));
    let model = accessibility::tts_model(&app);
    assert_eq!(model.rate, 1, "0.4 shows as x0.5");
    let mut state = State::default();
    // Picking what shows writes nothing; another preset writes it.
    assert!(accessibility::update(&mut state, Message::TtsRate(1), &app).is_empty());
    assert_eq!(
        dbg(accessibility::update(&mut state, Message::TtsRate(3), &app)),
        dbg(vec![UserAction::Settings(SettingsAction::WritePrefs(
            vec![PrefsChange::TtsRate(1.5)]
        ))])
    );
}

#[test]
fn narrator_hidden_when_off_or_not_english() {
    let mut app = app();
    assert_eq!(
        accessibility::tts_model(&app).narrator,
        Some(NarratorVoice::AfHeart)
    );
    local(&mut app, LocalChange::NaturalVoice(false));
    assert_eq!(accessibility::tts_model(&app).narrator, None);
    local(&mut app, LocalChange::NaturalVoice(true));
    set_locale(&mut app, "fr");
    let model = accessibility::tts_model(&app);
    assert_eq!(model.narrator, None);
    assert_eq!(model.status, Some(TtsStatus::NotInYourLanguage));
    assert_eq!(
        TtsStatus::NotInYourLanguage.text(),
        "Natural voices aren't available in your language yet, so your system voice is used."
    );
    set_locale(&mut app, "en-GB");
    assert_eq!(
        accessibility::tts_model(&app).narrator,
        Some(NarratorVoice::AfHeart)
    );
}

#[test]
fn status_line_for_each_state() {
    let mut app = app();
    assert_eq!(accessibility::tts_model(&app).status, None);
    // A speech starts the fetch; then progress.
    common::user(&mut app, UserAction::ReadAloud(ReadAloudAction::PlaySample));
    speech(
        &mut app,
        SpeechEvent::Progress {
            done: 42,
            total: 100,
        },
    );
    let status = accessibility::tts_model(&app).status;
    assert_eq!(status, Some(TtsStatus::Downloading(42)));
    assert_eq!(status.unwrap().text(), "Downloading the voice model… 42%");
    for (why, line) in [
        (
            NaturalFailure::Download,
            "The voice model couldn't be downloaded, so your system voice is used for now.",
        ),
        (
            NaturalFailure::DiskSpace,
            "There isn't enough free disk space to download the voice model, so your system voice is used for now.",
        ),
        (
            NaturalFailure::Runtime,
            "The natural voice couldn't start on this device.",
        ),
    ] {
        speech(&mut app, SpeechEvent::NaturalFailed(why));
        assert_eq!(accessibility::tts_model(&app).status.unwrap().text(), line);
    }
    speech(&mut app, SpeechEvent::NaturalReady);
    assert_eq!(accessibility::tts_model(&app).status, None);
}

#[test]
fn sample_button_toggles() {
    let mut app = app();
    let mut state = State::default();
    assert!(!accessibility::tts_model(&app).sample_playing);
    assert_eq!(
        dbg(accessibility::update(&mut state, Message::PlaySample, &app)),
        dbg(vec![UserAction::ReadAloud(ReadAloudAction::PlaySample)])
    );
    common::user(&mut app, UserAction::ReadAloud(ReadAloudAction::PlaySample));
    assert!(accessibility::tts_model(&app).sample_playing);
    assert_eq!(
        dbg(accessibility::update(&mut state, Message::StopSample, &app)),
        dbg(vec![UserAction::ReadAloud(ReadAloudAction::StopSample)])
    );
    // Leaving the page stops the sample.
    let outcome = settings_screen::update(settings_screen::Message::Close, &app);
    let Outcome::Actions(actions) = outcome else {
        panic!("{outcome:?}")
    };
    let actions = dbg(actions);
    assert!(actions.contains("LeftTtsPanel"), "{actions}");
    assert!(actions.contains("CloseSettings"), "{actions}");
}

#[test]
fn natural_voice_and_narrator_write_local() {
    let app = app();
    let mut state = State::default();
    assert_eq!(
        dbg(accessibility::update(
            &mut state,
            Message::NaturalVoice(false),
            &app
        )),
        dbg(vec![UserAction::Settings(SettingsAction::Local(
            LocalChange::NaturalVoice(false)
        ))])
    );
    assert_eq!(
        dbg(accessibility::update(
            &mut state,
            Message::Narrator(NarratorVoice::BmGeorge),
            &app
        )),
        dbg(vec![UserAction::Settings(SettingsAction::Local(
            LocalChange::NarratorVoice(Some(NarratorVoice::BmGeorge))
        ))])
    );
}

#[test]
fn notifications_switch_writes_49_only_on_change_and_radio_writes_local() {
    let app = app();
    use notifications::Message as N;
    assert_eq!(
        dbg(notifications::update(N::TtsCommand(true), &app)),
        dbg(None::<UserAction>),
        "already on"
    );
    assert_eq!(
        dbg(notifications::update(N::TtsCommand(false), &app)),
        dbg(Some(UserAction::Settings(SettingsAction::WritePrefs(
            vec![PrefsChange::EnableTtsCommand(false)]
        ))))
    );
    assert_eq!(
        dbg(notifications::update(
            N::Narration(Narration::CurrentChannel),
            &app
        )),
        dbg(Some(UserAction::Settings(SettingsAction::Local(
            LocalChange::Narration(Narration::CurrentChannel)
        ))))
    );
    assert_eq!(
        dbg(notifications::update(N::OpenAccessibility, &app)),
        dbg(Some(UserAction::OpenSettings(Some(
            SettingsTab::Accessibility
        ))))
    );
}

#[test]
fn section_no_longer_placeholder() {
    assert_eq!(
        NotificationsSection::from_id("text-to-speech"),
        Some(NotificationsSection::TextToSpeech)
    );
    assert!(!accessibility::folded(SettingsTab::Accessibility, "tts"));
    assert!(accessibility::folded(
        SettingsTab::Accessibility,
        "screen-reader"
    ));
    let app = app();
    if app.machine.settings.is_some() {
        assert!(matches!(
            notifications::model(&app, NotificationsSection::TextToSpeech),
            Some(NotificationsModel::TextToSpeech(_))
        ));
    }
    assert!(accessibility::model(&app, "tts").is_some());
}
