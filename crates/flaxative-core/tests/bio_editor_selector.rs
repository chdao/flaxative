//! The bio editor's selector (Bio editor plan, Task 6; spec §8.2, §5.10): the field's text,
//! spans and counter, the long placeholder, disabled while the form is locked, the server's
//! refusal, the `:name` popup and the "too long" flag. The editor's states are built by hand
//! on `ProfileEdit.bio`, so these tests do not depend on its reducer.

use flaxative_core::admin::form::Form;
use flaxative_core::chat::autocomplete::{
    AutocompleteItem, AutocompleteState, SectionKind, Trigger,
};
use flaxative_core::chat::composer::{MentionKind, MentionSpan};
use flaxative_core::chat::port::EmojiRef;
use flaxative_core::chat::rich_field::RichField;
use flaxative_core::event::SettingsTab;
use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::profile_edit::bio::BioEditor;
use flaxative_core::profile_edit::community::{
    CommunityDraft, CommunityEdit, CommunityFieldErrors, CommunityLoad, ProfileScope,
};
use flaxative_core::profile_edit::{ProfileAction, ProfileField};
use flaxative_core::selectors::profile_edit::{self as selectors, BioEditorModel};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::limits::LimitConfig;
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, UserPrivate, WellKnown};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The original's long placeholder (`UserMessageDescriptors.ts:130`), word for word.
const LONG_PLACEHOLDER: &str = "Doc, I'm from the future. I came here in a time machine that you invented. Now, I need your help to get back to the year 1985.";

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready")
}

/// A store logged in after `READY`, Settings → Profile open.
fn on_profile() -> App {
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
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::MyProfile,
    ))));
    assert!(app.profile_edit.form.is_some());
    app
}

fn me(app: &App) -> UserPrivate {
    app.session.user().expect("logged in").clone()
}

/// Sets the draft's bio (the wire text) through the form.
fn set_draft_bio(app: &mut App, wire: &str) {
    app.apply(CoreEvent::User(UserAction::Profile(ProfileAction::Edit(
        ProfileField::Bio(wire.to_owned()),
    ))));
}

/// `🙂 hi :wave:` with the custom emoji `:wave:` (id 3) as a span; its wire text is
/// `🙂 hi <:wave:3>`.
fn filled_editor() -> (BioEditor, &'static str) {
    let text = "\u{1f642} hi :wave:".to_owned();
    let start = "\u{1f642} hi ".len();
    let mut editor = BioEditor::default();
    editor.field = RichField {
        cursor: start,
        mentions: vec![MentionSpan {
            start,
            end: text.len(),
            kind: MentionKind::Emoji(EmojiRef::Custom {
                id: Snowflake(3),
                name: "wave".to_owned(),
                animated: false,
            }),
        }],
        text,
    };
    (editor, "\u{1f642} hi <:wave:3>")
}

/// An editor whose popup follows `:query` at the end of its text.
fn completing(query: &str, selected: usize) -> BioEditor {
    let mut editor = BioEditor::default();
    let text = format!("hey :{query}");
    editor.field = RichField {
        cursor: text.len(),
        mentions: Vec::new(),
        text,
    };
    editor.autocomplete = AutocompleteState {
        selected,
        trigger: Some(Trigger::Emoji(query.to_owned())),
        ..AutocompleteState::default()
    };
    editor
}

#[test]
fn model_of_a_filled_editor() {
    let mut app = on_profile();
    let (editor, wire) = filled_editor();
    set_draft_bio(&mut app, wire);
    app.profile_edit.bio = editor.clone();
    let model = selectors::bio_editor(&app);
    assert_eq!(model.text, editor.field.text);
    assert_eq!(model.cursor, editor.field.cursor);
    assert_eq!(
        model.spans,
        vec!["\u{1f642} hi ".len()..editor.field.text.len()]
    );
    // The counter counts the wire text in UTF-16 units: the emoji counts 2, the custom
    // emoji its whole `<:wave:3>`.
    assert_eq!(model.length, wire.encode_utf16().count());
    assert_eq!(model.length, 2 + " hi <:wave:3>".len());
    assert_eq!(model.length, selectors::page(&app).bio_length);
    assert_eq!(model.max, selectors::page(&app).limits.bio_max);
    assert!(!model.disabled);
    assert!(!model.dimmed);
    assert!(model.error.is_none());
    assert!(model.autocomplete.is_none());
    assert!(!model.too_long);
    // The page keeps the wire text for the callers that read it.
    assert_eq!(selectors::page(&app).bio, wire);
}

#[test]
fn placeholder_is_the_long_one() {
    let app = on_profile();
    assert_eq!(selectors::BIO_PLACEHOLDER, LONG_PLACEHOLDER);
    assert_eq!(selectors::bio_editor(&app).placeholder, LONG_PLACEHOLDER);
}

#[test]
fn disabled_when_locked() {
    let mut app = on_profile();
    app.profile_edit.bio = completing("smile", 0);
    assert!(selectors::bio_editor(&app).autocomplete.is_some());
    let set = |app: &mut App, tier: Option<&str>, need: Option<&str>, limited| {
        let mut me = me(app);
        me.account_tier = tier.map(str::to_owned);
        me.verification_need = need.map(str::to_owned);
        me.account_limited = limited;
        app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me))));
        let model = selectors::bio_editor(app);
        assert_eq!(
            model.disabled,
            selectors::page(app).locked.is_some(),
            "disabled exactly while the page is locked"
        );
        // A disabled field shows no popup; the counter still counts.
        if model.disabled {
            assert!(model.autocomplete.is_none());
        }
        assert_eq!(model.max, selectors::page(app).limits.bio_max);
        model.disabled
    };
    assert!(!set(&mut app, Some("verified"), None, Some(false)));
    // Unverified: confirm the email.
    assert!(set(
        &mut app,
        Some("unverified"),
        Some("confirm_email"),
        None
    ));
    // Unclaimed: set a password, add an email, or both.
    app.session.username_sign_in = true;
    assert!(set(&mut app, Some("unclaimed"), Some("password"), None));
    let mut without_email = me(&app);
    without_email.email = None;
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(without_email))));
    app.session.username_sign_in = false;
    app.session.emails_enabled = true;
    assert!(set(&mut app, Some("unclaimed"), Some("add_email"), None));
    app.session.emails_enabled = false;
    assert!(set(&mut app, Some("unclaimed"), Some("add_email"), None));
    // Messaging paused.
    assert!(set(&mut app, Some("verified"), None, Some(true)));
    // The enforced limits let unclaimed and unverified accounts edit.
    app.session.interaction_tier_enforced = true;
    assert!(!set(&mut app, Some("unclaimed"), Some("password"), None));
    assert!(!set(&mut app, Some("unverified"), None, None));
    assert!(set(&mut app, Some("verified"), None, Some(true)));
    // Unlocked again: the popup is back.
    assert!(!set(&mut app, Some("verified"), None, None));
    assert!(selectors::bio_editor(&app).autocomplete.is_some());
}

#[test]
fn error_is_the_bio_refusal() {
    let mut app = on_profile();
    assert!(selectors::bio_editor(&app).error.is_none());
    app.profile_edit.errors.pronouns = Some("Pronouns are too long.".to_owned());
    assert!(selectors::bio_editor(&app).error.is_none());
    app.profile_edit.errors.bio = Some("Bio has a banned word.".to_owned());
    assert_eq!(
        selectors::bio_editor(&app).error.as_deref(),
        Some("Bio has a banned word.")
    );
}

#[test]
fn popup_model() {
    let mut app = on_profile();
    // `:smile` lists Unicode emoji, outside any channel.
    app.profile_edit.bio = completing("smile", 0);
    let model = selectors::bio_editor(&app)
        .autocomplete
        .expect("the popup shows");
    assert_eq!(model.sections.len(), 1);
    assert_eq!(model.sections[0].kind, SectionKind::Emoji);
    let count = model.sections[0].items.len();
    assert!(count > 1, "more than one result for `smile`");
    assert!(
        model.sections[0]
            .items
            .iter()
            .all(|item| matches!(item, AutocompleteItem::Emoji { .. })),
        "only emoji"
    );
    assert_eq!(model.selected, 0);
    // The selection as the state holds it, clamped to the results.
    app.profile_edit.bio = completing("smile", 1);
    assert_eq!(
        selectors::bio_editor(&app)
            .autocomplete
            .expect("shows")
            .selected,
        1
    );
    app.profile_edit.bio = completing("smile", 500);
    assert_eq!(
        selectors::bio_editor(&app)
            .autocomplete
            .expect("shows")
            .selected,
        count - 1
    );
    // Dismissed: nothing until the trigger changes.
    let mut dismissed = completing("smile", 0);
    dismissed.autocomplete.dismissed = true;
    app.profile_edit.bio = dismissed;
    assert!(selectors::bio_editor(&app).autocomplete.is_none());
    // No results.
    app.profile_edit.bio = completing("zzqqxxnothing", 0);
    assert!(selectors::bio_editor(&app).autocomplete.is_none());
    // No trigger.
    app.profile_edit.bio = BioEditor::default();
    assert!(selectors::bio_editor(&app).autocomplete.is_none());
    // Only `:name` completes in a bio: a mention or channel trigger shows nothing.
    for trigger in [
        Trigger::Mention(String::new()),
        Trigger::Channel(String::new()),
    ] {
        let mut editor = completing("smile", 0);
        editor.autocomplete.trigger = Some(trigger);
        app.profile_edit.bio = editor;
        assert!(selectors::bio_editor(&app).autocomplete.is_none());
    }
    // Disabled: no popup.
    app.profile_edit.bio = completing("smile", 0);
    let mut limited = me(&app);
    limited.account_limited = Some(true);
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(limited))));
    let model = selectors::bio_editor(&app);
    assert!(model.disabled);
    assert!(model.autocomplete.is_none());
}

#[test]
fn too_long_passes_through() {
    let mut app = on_profile();
    assert!(!selectors::bio_editor(&app).too_long);
    app.profile_edit.bio.too_long = true;
    assert!(selectors::bio_editor(&app).too_long);
}

#[test]
fn logged_out_is_empty() {
    let app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    assert_eq!(selectors::bio_editor(&app), BioEditorModel::default());
    let mut app = on_profile();
    app.profile_edit.bio = completing("smile", 0);
    app.apply(CoreEvent::User(UserAction::Logout));
    assert_eq!(selectors::bio_editor(&app), BioEditorModel::default());
}

// --- The community bio (Bio editor plan, Task 11; spec §5.11) -------------------------------

/// The first community of the READY fixture.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The READY fixture's `#general`.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);

/// The instance's limits: per-community profiles on or off, this bio limit.
fn grant(app: &mut App, per_guild: bool, bio_max: u64) {
    let config: LimitConfig = serde_json::from_value(json!({ "rules": [
        { "id": "default", "limits": {
            "max_bio_length": bio_max,
            "feature_per_guild_profiles": u8::from(per_guild)
        } }
    ] }))
    .expect("limit document");
    app.session.limits = Some(Box::new(config));
}

/// The own account's bio, as the server has it.
fn set_global_bio(app: &mut App, bio: Option<&str>) {
    let mut me = me(app);
    me.bio = bio.map(str::to_owned);
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me))));
}

/// The page in `GUILD`'s scope, its form filled with the community bio `bio` (`None`: still
/// loading), the editor as `editor` (built by hand).
fn in_community(app: &mut App, bio: Option<&str>, editor: BioEditor) {
    app.profile_edit.scope = ProfileScope::Community(GUILD);
    app.profile_edit.community = Some(CommunityEdit {
        guild_id: GUILD,
        load: if bio.is_some() {
            CommunityLoad::Ready
        } else {
            CommunityLoad::Failed
        },
        form: bio.map(|bio| {
            Form::new(CommunityDraft {
                bio: bio.to_owned(),
                ..CommunityDraft::default()
            })
        }),
        write: None,
        echo_due: false,
        errors: CommunityFieldErrors::default(),
        notice: None,
    });
    app.profile_edit.bio = editor;
}

#[test]
fn community_model_counts_against_320() {
    let mut app = on_profile();
    grant(&mut app, true, 500);
    set_draft_bio(&mut app, "global");
    assert_eq!(selectors::bio_editor(&app).max, 500);
    let (editor, wire) = filled_editor();
    in_community(&mut app, Some(wire), editor.clone());
    let model = selectors::bio_editor(&app);
    assert_eq!(model.text, editor.field.text);
    assert_eq!(model.spans, editor.field.spans());
    assert_eq!(model.length, wire.encode_utf16().count());
    assert_eq!(model.max, 320);
    assert!(!model.disabled);
    assert!(!model.dimmed);
    // Below 320 the account's limit holds.
    grant(&mut app, true, 100);
    assert_eq!(selectors::bio_editor(&app).max, 100);
    // The community form's refusal, not the global one's.
    app.profile_edit.errors.bio = Some("Global refusal".to_owned());
    assert!(selectors::bio_editor(&app).error.is_none());
    app.profile_edit
        .community
        .as_mut()
        .expect("community")
        .errors
        .bio = Some("Community refusal".to_owned());
    assert_eq!(
        selectors::bio_editor(&app).error.as_deref(),
        Some("Community refusal")
    );
}

#[test]
fn community_placeholder_is_the_global_bio_by_name() {
    let mut app = on_profile();
    grant(&mut app, true, 320);
    let global = format!("Hi <#{}>", GENERAL.0);
    set_global_bio(&mut app, Some(&global));
    // The global scope keeps the long placeholder.
    assert_eq!(selectors::bio_editor(&app).placeholder, LONG_PLACEHOLDER);
    in_community(&mut app, Some(""), BioEditor::default());
    assert_eq!(selectors::bio_editor(&app).placeholder, "Hi #general");
    // Without a global bio (or a blank one), the long placeholder.
    for bio in [None, Some("  ")] {
        set_global_bio(&mut app, bio);
        in_community(&mut app, Some(""), BioEditor::default());
        assert_eq!(selectors::bio_editor(&app).placeholder, LONG_PLACEHOLDER);
    }
}

#[test]
fn disabled_and_dimmed_without_per_guild_profiles() {
    let mut app = on_profile();
    grant(&mut app, false, 320);
    in_community(&mut app, Some(""), completing("smile", 0));
    let model = selectors::bio_editor(&app);
    assert!(model.disabled);
    assert!(model.dimmed);
    assert!(model.autocomplete.is_none());
    // With them: neither, and the popup shows.
    grant(&mut app, true, 320);
    let model = selectors::bio_editor(&app);
    assert!(!model.disabled);
    assert!(!model.dimmed);
    assert!(model.autocomplete.is_some());
    // The global scope is never dimmed, with or without them.
    grant(&mut app, false, 320);
    app.profile_edit.scope = ProfileScope::Global;
    let model = selectors::bio_editor(&app);
    assert!(!model.disabled);
    assert!(!model.dimmed);
}

#[test]
fn community_disabled_while_loading_or_locked() {
    let mut app = on_profile();
    grant(&mut app, true, 320);
    in_community(&mut app, None, BioEditor::default());
    let model = selectors::bio_editor(&app);
    assert!(model.disabled);
    assert!(!model.dimmed);
    assert_eq!(model.length, 0);
    // A locked account: disabled, not dimmed.
    let mut limited = me(&app);
    limited.account_limited = Some(true);
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(limited))));
    in_community(&mut app, Some(""), completing("smile", 0));
    let model = selectors::bio_editor(&app);
    assert!(model.disabled);
    assert!(!model.dimmed);
    assert!(model.autocomplete.is_none());
}
