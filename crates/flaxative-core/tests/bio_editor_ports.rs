//! The bio editor's types, actions and ports (Bio editor plan, Task 4; spec §7, §8.1, §8.2):
//! no text in the `Debug` of anything new, the stubs change nothing, the counter's tooltip,
//! and the model's counter reads the draft's bio.

use flaxative_core::chat::autocomplete::{AutocompleteModel, AutocompleteState, Trigger};
use flaxative_core::chat::composer::{MentionKind, MentionSpan};
use flaxative_core::chat::port::EmojiRef;
use flaxative_core::chat::rich_field::RichField;
use flaxative_core::event::SettingsTab;
use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::profile_edit::bio::{BioAction, BioEditor, BioOwner};
use flaxative_core::profile_edit::{ProfileAction, ProfileEdit, ProfileField};
use flaxative_core::selectors::profile_edit::{self as selectors, BioEditorModel};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// A mark that must never show in `Debug` output (lower case, so that it is also a valid
/// emoji trigger query).
const MARK: &str = "zz-secret-mark";

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready")
}

/// A store with its settings loaded, logged in, after `READY`.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app
}

/// [`app`] with Settings → Profile open.
fn on_profile() -> App {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::MyProfile,
    ))));
    assert!(app.profile_edit.form.is_some());
    app
}

fn marked_field() -> RichField {
    let text = format!("{MARK} :wave: {MARK}");
    let start = MARK.len() + 1;
    RichField {
        cursor: text.len(),
        mentions: vec![MentionSpan {
            start,
            end: start + ":wave:".len(),
            kind: MentionKind::Emoji(EmojiRef::Custom {
                id: Snowflake(3),
                name: "wave".to_owned(),
                animated: false,
            }),
        }],
        text,
    }
}

#[test]
fn debug_hides_the_texts() {
    // The remembered wire text is private; the field, the popup and the flag are set here.
    let mut editor = BioEditor::default();
    editor.owner = BioOwner::Global;
    editor.field = marked_field();
    editor.autocomplete = AutocompleteState {
        selected: 1,
        trigger: Some(Trigger::Emoji(MARK.to_owned())),
        ..AutocompleteState::default()
    };
    editor.too_long = true;
    let edited = BioAction::Edited {
        text: format!("{MARK} typed"),
        cursor: 4,
    };
    let model = BioEditorModel {
        text: format!("{MARK} shown"),
        cursor: 2,
        spans: vec![0..3, 4..6],
        length: 20,
        max: 190,
        placeholder: format!("{MARK} placeholder"),
        error: Some(format!("{MARK} is not allowed")),
        autocomplete: Some(AutocompleteModel {
            sections: Vec::new(),
            selected: 0,
        }),
        too_long: true,
        ..BioEditorModel::default()
    };
    let state = ProfileEdit {
        bio: editor.clone(),
        ..ProfileEdit::default()
    };
    let outputs = [
        format!("{editor:?}"),
        format!("{edited:?}"),
        format!("{model:?}"),
        format!("{:?}", ProfileAction::Bio(edited.clone())),
        format!("{:?}", UserAction::Profile(ProfileAction::Bio(edited))),
        format!("{state:?}"),
    ];
    for output in outputs {
        assert!(
            !output.to_lowercase().contains(MARK),
            "text leaked into Debug: {output}"
        );
    }
}

#[test]
fn characters_left_plural() {
    assert_eq!(selectors::characters_left(0), "0 characters left");
    assert_eq!(selectors::characters_left(1), "1 character left");
    assert_eq!(selectors::characters_left(2), "2 characters left");
    assert_eq!(selectors::characters_left(190), "190 characters left");
}

/// The counter reads the draft's bio (the wire text): its UTF-16 length and the limit.
/// (Task 4's stub model also showed the wire text in the field; since Task 6 the field's
/// text is the editor's, `bio_editor_selector.rs`.)
#[test]
fn the_model_counts_the_drafts_bio() {
    let mut app = on_profile();
    let check = |app: &App| {
        let page = selectors::page(app);
        let model = selectors::bio_editor(app);
        assert_eq!(model.length, page.bio_length);
        assert_eq!(model.max, page.limits.bio_max);
        assert!(!model.too_long);
    };
    check(&app);
    app.apply(CoreEvent::User(UserAction::Profile(ProfileAction::Edit(
        ProfileField::Bio("A bio with \u{1f600} in it".to_owned()),
    ))));
    check(&app);
    assert_eq!(
        selectors::bio_editor(&app).length,
        "A bio with \u{1f600} in it".encode_utf16().count()
    );
}

#[test]
fn logged_out_model_is_empty() {
    let app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    assert_eq!(selectors::bio_editor(&app), BioEditorModel::default());
}
