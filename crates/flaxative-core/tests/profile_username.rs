//! "Change username" (Profile plan, Task 6; spec §6.4, §9): the modal's state and its two
//! rules (`UsernameValidationRules.tsx`), the guard of a dirty form, the instance with tags,
//! the request through the identity check (`admin::sudo`, its second owner), the prompt,
//! the resend, the wrong answers, the cancel, the answer and the refusals.
//!
//! The original: `fluxer_app/src/features/user/components/modals/FluxerTagChangeModal.tsx`,
//! `fluxer_app/src/features/ui/components/form/UsernameValidationRules.tsx`,
//! `fluxer_app/src/features/user/components/modals/tabs/my_profile_tab/MyProfileTabUsernameSection.tsx`.

use flaxative_core::admin::form::Form;
use flaxative_core::admin::{SudoAction, SudoAnswer};
use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::profile_edit::username::{
    self, CHARACTERS_RULE, LENGTH_RULE, RuleState, USERNAME_UPDATED,
};
use flaxative_core::profile_edit::{ProfileAction, ProfileDraft, UsernameAction};
use flaxative_core::selectors::profile_edit as selectors;
use flaxative_core::{
    AdminAction, ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect,
    EffectId, UserAction,
};
use fluxer_proto::models::UserPatch;
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, UserPrivate, WellKnown};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
/// The server's refusal (`api/middleware/SudoModeMiddleware.ts`).
const SUDO_REQUIRED: &str = include_str!("../../../fixtures/rest/error_sudo_required.json");
/// A wrong password (`api/auth/services/SudoVerificationService.ts`).
const SUDO_INVALID: &str = include_str!("../../../fixtures/rest/error_sudo_invalid.json");
const TAKEN: &str = include_str!("../../../fixtures/errors/profile_username_taken.json");
const RATE: &str = include_str!("../../../fixtures/errors/profile_username_rate.json");

/// The logged-in user's name (`ready.json`).
const CURRENT: &str = "charlie";

fn ready() -> ReadyPayload {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready")
}

/// A store logged in, after `READY`, on an instance with unique usernames (or with tags).
fn app_with(unique: bool) -> App {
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
    app.session.unique_usernames = unique;
    assert_eq!(me(&app).username, CURRENT);
    app
}

fn app() -> App {
    app_with(true)
}

fn me(app: &App) -> UserPrivate {
    app.session.user().expect("logged in").clone()
}

fn act(app: &mut App, action: UsernameAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Profile(
        ProfileAction::Username(action),
    )))
}

fn sudo(app: &mut App, action: SudoAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Sudo(
        action,
    ))))
}

fn password(text: &str) -> SudoAnswer {
    SudoAnswer::Password(SecretString::from(text))
}

/// The REST calls among `effects`.
fn calls(effects: &[Effect]) -> Vec<(EffectId, &ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req)),
            _ => None,
        })
        .collect()
}

/// The one `UpdateProfile` among `effects`: its id, its patch and its answer.
fn one_update(effects: &[Effect]) -> (EffectId, UserPatch, Option<String>) {
    let calls = calls(effects);
    assert_eq!(calls.len(), 1, "one call in {effects:?}");
    match calls[0] {
        (
            id,
            ApiRequest::UpdateProfile {
                patch,
                avatar,
                banner,
                sudo,
            },
        ) => {
            assert!(avatar.is_none() && banner.is_none(), "no picture");
            let answer = sudo.as_ref().map(|answer| match answer {
                SudoAnswer::Password(secret) | SudoAnswer::Totp(secret) => {
                    secret.expose_secret().to_owned()
                }
            });
            (id, (**patch).clone(), answer)
        }
        (_, req) => panic!("not a profile update: {req:?}"),
    }
}

fn no_call(effects: &[Effect]) {
    assert!(calls(effects).is_empty(), "no call expected in {effects:?}");
}

/// A refusal shaped like `fixture` (`fluxer-api` lifts the field's code and message out of
/// the `INVALID_FORM_BODY`).
fn refusal(status: u16, fixture: &str) -> CoreError {
    let body: Value = serde_json::from_str(fixture).expect("error fixture");
    let (code, message) = match body["errors"].get(0) {
        Some(entry) => (&entry["code"], &entry["message"]),
        None => (&body["code"], &body["message"]),
    };
    CoreError::Http {
        status,
        code: code.as_str().map(str::to_owned),
        message: message.as_str().unwrap_or_default().to_owned(),
    }
}

fn fail(app: &mut App, id: EffectId, error: CoreError) -> Vec<Effect> {
    app.apply(CoreEvent::EffectFailed { id, error })
}

/// The user as the server answers a change to `name`.
fn renamed(app: &App, name: &str) -> UserPrivate {
    let mut user = me(app);
    user.username = name.to_owned();
    user
}

/// Opens the modal, types `name` and presses "Continue": the request's id.
fn submit_name(app: &mut App, name: &str) -> EffectId {
    act(app, UsernameAction::Open);
    act(app, UsernameAction::Edit(name.to_owned()));
    let (id, patch, answer) = one_update(&act(app, UsernameAction::Submit));
    assert_eq!(answer, None, "the first send carries no answer");
    assert_eq!(patch.username.as_deref(), Some(name.trim()));
    id
}

#[test]
fn open_starts_with_the_current_name() {
    let mut app = app();
    assert!(selectors::username(&app).is_none());
    no_call(&act(&mut app, UsernameAction::Open));
    let model = selectors::username(&app).expect("the modal is open");
    assert_eq!(model.draft, CURRENT);
    assert!(!model.saving);
    assert_eq!(model.error, None);
    assert!(!model.can_submit, "the current name is not a change");
    assert!(model.rules.iter().all(|rule| rule.valid));
    act(&mut app, UsernameAction::Close);
    assert!(selectors::username(&app).is_none());
}

#[test]
fn open_is_blocked_by_a_dirty_form() {
    let mut app = app();
    let mut form = Form::new(ProfileDraft::from_user(&me(&app)));
    form.draft.bio = "unsaved".to_owned();
    app.profile_edit.form = Some(form);
    let flash = app.profile_edit.flash;

    no_call(&act(&mut app, UsernameAction::Open));
    assert!(
        app.profile_edit.username.is_none(),
        "the guard keeps it shut"
    );
    assert_eq!(app.profile_edit.flash, flash + 1, "the bar flashes");
    act(&mut app, UsernameAction::Open);
    assert_eq!(app.profile_edit.flash, flash + 2, "once per refused open");

    // A clean form lets it open.
    let form = app.profile_edit.form.as_mut().expect("form");
    form.draft = form.server.clone();
    act(&mut app, UsernameAction::Open);
    assert!(app.profile_edit.username.is_some());
    assert_eq!(app.profile_edit.flash, flash + 2);
}

/// An instance with tags (#1093): the button shows, the modal has the tag beside the name
/// (read-only without `feature_custom_discriminator`), and "Continue" first asks whether
/// `name#tag` is taken; taken, "Username already taken" asks to reroll, and its "Continue"
/// sends the change with the tag. Free, the change goes at once.
#[test]
fn with_tags_the_tag_is_checked_then_rerolled() {
    use flaxative_core::profile_edit::username::{TAG_UNAVAILABLE, TAG_UPSELL};
    let mut app = app_with(false);
    let page = selectors::page(&app);
    assert!(page.username.can_change, "the button shows with tags too");
    assert_eq!(page.username.name, format!("{CURRENT}#0000"));
    no_call(&act(&mut app, UsernameAction::Open));
    let model = selectors::username(&app).expect("open");
    let tag = model.tag.clone().expect("the tag field");
    assert_eq!(tag.discriminator, "0000");
    assert!(!tag.editable);
    assert_eq!(tag.note, Some(TAG_UNAVAILABLE));
    assert!(!tag.upsell, "no premium on this instance");
    assert!(!TAG_UPSELL.is_empty());
    assert!(!model.can_submit, "the same tag");
    // Not editable without custom tags.
    act(&mut app, UsernameAction::EditTag("1234".to_owned()));
    assert_eq!(
        selectors::username(&app)
            .expect("open")
            .tag
            .expect("tag")
            .discriminator,
        "0000"
    );

    act(&mut app, UsernameAction::Edit("marty".to_owned()));
    let effects = act(&mut app, UsernameAction::Submit);
    let sent = calls(&effects);
    let [
        (
            id,
            ApiRequest::CheckUsernameTag {
                username,
                discriminator,
            },
        ),
    ] = sent.as_slice()
    else {
        panic!("the tag check first: {sent:?}");
    };
    assert_eq!(
        (username.as_str(), discriminator.as_str()),
        ("marty", "0000")
    );
    let check = *id;
    assert!(
        selectors::username(&app).expect("open").saving,
        "the button spins"
    );
    // A second press waits for the check.
    no_call(&act(&mut app, UsernameAction::Submit));
    no_call(&app.apply(CoreEvent::Api(ApiResult::UsernameTagChecked {
        username: "marty".to_owned(),
        discriminator: "0000".to_owned(),
        taken: true,
    })));
    let model = selectors::username(&app).expect("open");
    assert_eq!(model.reroll.as_deref(), Some("marty#0000"));
    assert!(!model.saving);
    let _ = check;
    // "Cancel": back to the field; "Continue" again checks again.
    act(&mut app, UsernameAction::CancelReroll);
    assert!(selectors::username(&app).expect("open").reroll.is_none());
    let effects = act(&mut app, UsernameAction::Submit);
    assert!(matches!(
        calls(&effects).as_slice(),
        [(_, ApiRequest::CheckUsernameTag { .. })]
    ));
    app.apply(CoreEvent::Api(ApiResult::UsernameTagChecked {
        username: "marty".to_owned(),
        discriminator: "0000".to_owned(),
        taken: true,
    }));
    // "Continue" on the confirm: the change goes, with the tag (the server rerolls it).
    let (_, patch, _) = one_update(&act(&mut app, UsernameAction::ConfirmReroll));
    assert_eq!(patch.username.as_deref(), Some("marty"));
    assert_eq!(patch.discriminator.as_deref(), Some("0000"));
    assert!(selectors::username(&app).expect("open").reroll.is_none());

    // A free tag goes at once after its check.
    let mut app = app_with(false);
    act(&mut app, UsernameAction::Open);
    act(&mut app, UsernameAction::Edit("doc".to_owned()));
    let effects = act(&mut app, UsernameAction::Submit);
    assert_eq!(calls(&effects).len(), 1);
    let (_, patch, _) = one_update(&app.apply(CoreEvent::Api(ApiResult::UsernameTagChecked {
        username: "doc".to_owned(),
        discriminator: "0000".to_owned(),
        taken: false,
    })));
    assert_eq!(patch.username.as_deref(), Some("doc"));
    assert_eq!(patch.discriminator.as_deref(), Some("0000"));

    let app = self::app();
    let page = selectors::page(&app);
    assert!(page.username.can_change);
    assert_eq!(page.username.name, CURRENT);
}

/// With `feature_custom_discriminator` the tag is typed (digits only, four), sent without a
/// check; `0000` is refused where premium shows, unless it is the account's own.
#[test]
fn custom_tags_are_typed_and_sent_without_a_check() {
    use flaxative_core::profile_edit::username::TAG_RESERVED;
    let mut app = app_with(false);
    let config: fluxer_proto::limits::LimitConfig = serde_json::from_value(serde_json::json!({
        "rules": [{ "id": "default", "limits": { "feature_custom_discriminator": 1 } }]
    }))
    .expect("limits");
    app.session.limits = Some(Box::new(config));
    act(&mut app, UsernameAction::Open);
    assert!(
        selectors::username(&app)
            .expect("open")
            .tag
            .expect("tag")
            .editable
    );
    act(&mut app, UsernameAction::EditTag("4a2b9x1".to_owned()));
    let model = selectors::username(&app).expect("open");
    assert_eq!(model.tag.as_ref().expect("tag").discriminator, "4291");
    assert!(model.can_submit, "a new tag alone is a change");
    act(&mut app, UsernameAction::EditTag("12".to_owned()));
    assert!(
        !selectors::username(&app).expect("open").can_submit,
        "four digits"
    );
    // `0000` is the account's own here: allowed; where it is not, refused with premium.
    app.session.premium_features = true;
    act(&mut app, UsernameAction::EditTag("0000".to_owned()));
    assert_eq!(
        selectors::username(&app)
            .expect("open")
            .tag
            .expect("tag")
            .error,
        None
    );
    act(&mut app, UsernameAction::EditTag("0042".to_owned()));
    act(&mut app, UsernameAction::Edit("marty".to_owned()));
    let (_, patch, _) = one_update(&act(&mut app, UsernameAction::Submit));
    assert_eq!(patch.discriminator.as_deref(), Some("0042"));
    assert!(!TAG_RESERVED.is_empty());
}

#[test]
fn rules_table() {
    let rule = |valid| (valid, valid);
    let cases: [(&str, (bool, bool)); 9] = [
        ("", (false, true)),
        ("   ", (false, true)),
        (&"a".repeat(33), (false, true)),
        ("a b", (true, false)),
        ("a-b", (true, false)),
        ("éte", (true, false)),
        ("日本", (true, false)),
        ("Valid_name_09", rule(true)),
        ("  padded  ", rule(true)),
    ];
    for (draft, (length, characters)) in cases {
        let rules: [RuleState; 2] = username::rules(draft);
        assert_eq!(rules[0].label, LENGTH_RULE);
        assert_eq!(rules[1].label, CHARACTERS_RULE);
        assert_eq!(
            (rules[0].valid, rules[1].valid),
            (length, characters),
            "{draft:?}"
        );
    }
    assert!(username::rules(&"a".repeat(32))[0].valid, "32 is allowed");
    assert_eq!(LENGTH_RULE, "Between 1 and 32 characters");
    assert_eq!(
        CHARACTERS_RULE,
        "Letters (a-z, A-Z), numbers (0-9), and underscores (_) only"
    );

    // The modal shows them and refuses "Continue" while one fails.
    let mut app = app();
    act(&mut app, UsernameAction::Open);
    act(&mut app, UsernameAction::Edit("bad name".to_owned()));
    let model = selectors::username(&app).expect("open");
    assert_eq!(model.rules, username::rules("bad name"));
    assert!(!model.can_submit);
    no_call(&act(&mut app, UsernameAction::Submit));
    assert!(!app.profile_edit.username.as_ref().expect("open").saving);
}

#[test]
fn same_name_cannot_be_submitted() {
    let mut app = app();
    act(&mut app, UsernameAction::Open);
    no_call(&act(&mut app, UsernameAction::Submit));
    act(&mut app, UsernameAction::Edit(format!("  {CURRENT} ")));
    assert!(!selectors::username(&app).expect("open").can_submit);
    no_call(&act(&mut app, UsernameAction::Submit));
    act(&mut app, UsernameAction::Edit("Charlie".to_owned()));
    assert!(
        selectors::username(&app).expect("open").can_submit,
        "another case is a change the server judges"
    );
}

#[test]
fn submit_goes_through_the_identity_check() {
    let mut app = app();
    act(&mut app, UsernameAction::Open);
    act(&mut app, UsernameAction::Edit("  ada_l  ".to_owned()));
    let effects = act(&mut app, UsernameAction::Submit);
    let (_, patch, answer) = one_update(&effects);
    assert_eq!(answer, None);
    assert_eq!(
        patch,
        UserPatch {
            username: Some("ada_l".to_owned()),
            ..UserPatch::default()
        },
        "only the username, trimmed"
    );
    let kept: Vec<_> = app.admin.sudo.kept_requests().collect();
    assert_eq!(kept.len(), 1, "the identity check remembers it");
    assert!(matches!(
        kept[0],
        ApiRequest::UpdateProfile { sudo: None, .. }
    ));
    let model = selectors::username(&app).expect("open");
    assert!(model.saving);
    assert!(!model.can_submit, "no second submit while one is out");
    no_call(&act(&mut app, UsernameAction::Submit));
}

#[test]
fn sudo_required_opens_the_prompt_and_the_answer_resends() {
    let mut app = app();
    let id = submit_name(&mut app, "ada_l");
    no_call(&fail(&mut app, id, refusal(403, SUDO_REQUIRED)));
    let prompt = app.admin.sudo.prompt.as_ref().expect("Verify it's you");
    assert!(matches!(
        *prompt.request,
        ApiRequest::UpdateProfile { sudo: None, .. }
    ));
    let model = selectors::username(&app).expect("the modal stays");
    assert!(model.saving, "still on its way");
    assert_eq!(model.error, None, "the refusal is the identity check's");

    let effects = sudo(&mut app, SudoAction::Submit(password("hunter2")));
    let (_, patch, answer) = one_update(&effects);
    assert_eq!(
        answer.as_deref(),
        Some("hunter2"),
        "sent again with the answer"
    );
    assert_eq!(patch.username.as_deref(), Some("ada_l"), "unchanged");
    assert!(selectors::username(&app).expect("open").saving);

    let user = renamed(&app, "ada_l");
    app.apply(CoreEvent::Api(ApiResult::ProfileSaved(Box::new(user))));
    assert!(
        app.admin.sudo.prompt.is_none(),
        "the answer closes the prompt"
    );
    assert!(selectors::username(&app).is_none(), "and the modal");
    assert_eq!(app.admin.toast.as_deref(), Some(USERNAME_UPDATED));
    assert_eq!(me(&app).username, "ada_l");
}

#[test]
fn wrong_password_asks_again_then_fails() {
    let mut app = app();
    let id = submit_name(&mut app, "ada_l");
    fail(&mut app, id, refusal(403, SUDO_REQUIRED));
    let wrong = refusal(400, SUDO_INVALID);
    let (mut replay, _, _) = one_update(&sudo(&mut app, SudoAction::Submit(password("nope"))));
    for _ in 0..2 {
        fail(&mut app, replay, wrong.clone());
        let prompt = app.admin.sudo.prompt.as_ref().expect("asks again");
        assert!(prompt.error.is_some());
        let model = selectors::username(&app).expect("open");
        assert!(model.saving);
        assert_eq!(model.error, None, "the wrong answer shows in the prompt");
        (replay, _, _) = one_update(&sudo(&mut app, SudoAction::Submit(password("nope"))));
    }
    fail(&mut app, replay, wrong);
    assert!(
        app.admin.sudo.prompt.is_none(),
        "the third wrong answer ends it"
    );
    let model = selectors::username(&app).expect("the modal stays");
    assert!(!model.saving);
    let CoreError::Http { message, .. } = refusal(400, SUDO_INVALID) else {
        unreachable!()
    };
    assert_eq!(model.error.as_deref(), Some(message.as_str()));
    assert_eq!(model.draft, "ada_l", "the draft is kept");
    assert!(model.can_submit, "and can be sent again");
}

#[test]
fn cancel_keeps_the_modal_quiet() {
    let mut app = app();
    let id = submit_name(&mut app, "ada_l");
    fail(&mut app, id, refusal(403, SUDO_REQUIRED));
    no_call(&sudo(&mut app, SudoAction::Cancel));
    assert!(app.admin.sudo.prompt.is_none());
    let model = selectors::username(&app).expect("the modal stays open");
    assert!(!model.saving);
    assert_eq!(model.error, None, "nothing shows");
    assert_eq!(model.draft, "ada_l");
    assert_eq!(app.admin.toast, None);
}

#[test]
fn success_closes_toasts_and_updates_the_stores() {
    let mut app = app();
    let id = submit_name(&mut app, "ada_l");
    assert!(id.0 > 0);
    let user = renamed(&app, "ada_l");
    let user_id = user.id;
    app.apply(CoreEvent::Api(ApiResult::ProfileSaved(Box::new(user))));
    assert!(selectors::username(&app).is_none());
    assert_eq!(app.admin.toast.as_deref(), Some(USERNAME_UPDATED));
    assert_eq!(USERNAME_UPDATED, "Username updated");
    assert_eq!(me(&app).username, "ada_l", "the session");
    assert_eq!(
        app.users.get(user_id).map(|user| user.username.as_str()),
        Some("ada_l"),
        "the users"
    );
    assert_eq!(selectors::page(&app).username.name, "ada_l");
    assert_eq!(app.admin.sudo.kept_requests().count(), 0, "forgotten");
}

#[test]
fn taken_shows_in_the_modal() {
    let mut app = app();
    let id = submit_name(&mut app, "ada_l");
    no_call(&fail(&mut app, id, refusal(400, TAKEN)));
    let model = selectors::username(&app).expect("open");
    assert!(!model.saving);
    assert_eq!(
        model.error.as_deref(),
        Some("This username is already taken.")
    );
    assert_eq!(model.draft, "ada_l");
    assert!(app.admin.sudo.prompt.is_none());
    assert_eq!(app.admin.toast, None);

    // Typing keeps the message until the next "Continue", which clears it.
    act(&mut app, UsernameAction::Edit("ada_m".to_owned()));
    assert!(selectors::username(&app).expect("open").error.is_some());
    one_update(&act(&mut app, UsernameAction::Submit));
    assert_eq!(selectors::username(&app).expect("open").error, None);
}

#[test]
fn taken_after_the_identity_check_shows_in_the_modal() {
    let mut app = app();
    let id = submit_name(&mut app, "ada_l");
    fail(&mut app, id, refusal(403, SUDO_REQUIRED));
    let (replay, _, _) = one_update(&sudo(&mut app, SudoAction::Submit(password("ok"))));
    fail(&mut app, replay, refusal(400, TAKEN));
    assert!(app.admin.sudo.prompt.is_none(), "the prompt closes");
    let model = selectors::username(&app).expect("open");
    assert_eq!(
        model.error.as_deref(),
        Some("This username is already taken.")
    );
    assert!(!model.saving);
}

#[test]
fn rate_limit_shows_in_the_modal() {
    let mut app = app();
    let id = submit_name(&mut app, "ada_l");
    fail(&mut app, id, refusal(400, RATE));
    let model = selectors::username(&app).expect("open");
    assert_eq!(
        model.error.as_deref(),
        Some("You've changed your username too often recently. Please try again in 112 minutes.")
    );
    assert!(!model.saving);
}

#[test]
fn close_while_saving_ignores_the_answer() {
    let mut app = app();
    let id = submit_name(&mut app, "ada_l");
    act(&mut app, UsernameAction::Close);
    assert!(selectors::username(&app).is_none());
    let user = renamed(&app, "ada_l");
    app.apply(CoreEvent::Api(ApiResult::ProfileSaved(Box::new(user))));
    assert!(selectors::username(&app).is_none(), "nothing reopens");
    assert_eq!(app.admin.toast, None, "no toast for a closed modal");
    assert_eq!(me(&app).username, "ada_l", "the stores still take the user");

    // A refusal of a closed modal's request shows nowhere.
    let id2 = submit_name(&mut app, "ada_m");
    assert_ne!(id, id2);
    act(&mut app, UsernameAction::Close);
    fail(&mut app, id2, refusal(400, TAKEN));
    assert!(selectors::username(&app).is_none());
}

#[test]
fn logout_drops_the_modal() {
    let mut app = app();
    submit_name(&mut app, "ada_l");
    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(app.profile_edit.username.is_none());
    assert_eq!(app.admin.sudo.kept_requests().count(), 0);
}

#[test]
fn debug_hides_the_draft() {
    let mut app = app();
    act(&mut app, UsernameAction::Open);
    act(&mut app, UsernameAction::Edit("ZZMARK_name".to_owned()));
    let outputs = [
        format!("{:?}", app.profile_edit),
        format!("{:?}", selectors::username(&app)),
        format!("{:?}", username::rules("ZZMARK_name")),
    ];
    for output in outputs {
        assert!(!output.contains("ZZMARK"), "{output}");
    }
}
