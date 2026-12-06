//! Settings → Account (Settings plan, Task 15; spec §8.2, §8.3, §8.6, rows 25–27, 37, 38):
//! "Sign-in details" and "Danger zone" drawn from `selectors::settings_pages::account_page`
//! and `app.user_settings.account`, every control sending `AccountAction`s; the password,
//! recovery kit and danger modals. The username instance is the main path (the owner's);
//! the email instance has its own test. The store is driven through `App::apply` with the
//! fixtures and the made-up values of `common/account.rs`.

use flaxative_core::settings::account::{
    CHANGE_PASSWORD_IN_WEB_APP, DangerModal, PASSWORDS_DO_NOT_MATCH, PasswordError,
};
use flaxative_core::settings::{AccountAction, SettingsAction, Typed};
use flaxative_core::{ApiRequest, App, CoreEvent, Effect, UserAction};
use flaxative_ui::screens::settings::account::{AccountMessage, PasswordField};
use flaxative_ui::screens::settings::{
    self, Message, Outcome, Panel, State, danger_modals, password_modal, recovery_kit_modal,
};
use secrecy::ExposeSecret as _;

mod headless;
#[path = "common/account.rs"]
mod scenes;

use headless::Harness;
use scenes::{
    EMAIL, KIT_CREATED_TEXT, MASKED_EMAIL, NEW_PASSWORD, OWNED_GUILD, PASSWORD_CHANGED_TEXT,
    RECOVERY_KEY, SHOWN_VALUES, account_app, kit_modal_app, kit_status, without_owned_guild,
};

/// The texts of the settings screen as the shell draws it, with the screen's `state`.
fn texts(app: &App, state: &State) -> Vec<String> {
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view_with(app, state));
    harness.texts(&mut frame)
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|text| text == wanted)
}

fn contains(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|text| text.contains(wanted))
}

/// The page's message through the screen's update, as the shell sends it.
fn send(app: &App, state: &mut State, message: AccountMessage) -> Outcome {
    let message = Message::Account(message);
    settings::apply_local(state, &message);
    settings::update_with(state, message, app)
}

/// `outcome`'s actions applied to the store; the effects they produced.
fn apply(app: &mut App, outcome: Outcome) -> Vec<Effect> {
    let actions = match outcome {
        Outcome::Action(action) => vec![action],
        Outcome::Actions(actions) => actions,
        _ => Vec::new(),
    };
    actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect()
}

fn account_action(outcome: &Outcome) -> Option<&AccountAction> {
    match outcome {
        Outcome::Action(UserAction::Settings(SettingsAction::Account(action))) => Some(action),
        _ => None,
    }
}

fn requests(effects: &[Effect]) -> Vec<&ApiRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } => Some(req),
            _ => None,
        })
        .collect()
}

/// The password modal open on a username instance, `new` and `confirm` typed.
fn typed(new: &str, confirm: &str) -> (App, State) {
    let mut app = account_app(true);
    kit_status(&mut app, true);
    let mut state = State::default();
    let outcome = send(&app, &mut state, AccountMessage::OpenPassword);
    apply(&mut app, outcome);
    settings::sync(&mut state, &app);
    send(
        &app,
        &mut state,
        AccountMessage::PasswordInput(PasswordField::New, Typed::new(new)),
    );
    send(
        &app,
        &mut state,
        AccountMessage::PasswordInput(PasswordField::Confirm, Typed::new(confirm)),
    );
    (app, state)
}

#[test]
fn email_is_masked_until_revealed_and_hidden_on_a_username_instance() {
    // An email instance: the masked address and "Reveal", the whole address after it.
    let app = account_app(false);
    let mut state = State::default();
    let shown = texts(&app, &state);
    assert!(has(&shown, "Email address"), "{shown:?}");
    assert!(
        has(&shown, MASKED_EMAIL) && has(&shown, "Reveal"),
        "{shown:?}"
    );
    assert!(!contains(&shown, EMAIL));
    assert!(matches!(
        send(&app, &mut state, AccountMessage::ToggleEmail),
        Outcome::None
    ));
    let shown = texts(&app, &state);
    assert!(has(&shown, EMAIL) && has(&shown, "Hide"), "{shown:?}");
    // Leaving the tab masks it again.
    let tab = Message::SelectTab(flaxative_core::SettingsTab::AccountSecurity);
    settings::apply_local(&mut state, &tab);
    assert!(!state.account.email_revealed);

    // The username instance has no email row at all.
    let app = account_app(true);
    let shown = texts(&app, &State::default());
    assert!(!has(&shown, "Email address"), "{shown:?}");
    assert!(!contains(&shown, "example.com"), "{shown:?}");
}

#[test]
fn password_row_shows_last_changed() {
    let mut app = account_app(true);
    kit_status(&mut app, true);
    let shown = texts(&app, &State::default());
    assert!(has(&shown, "Password"), "{shown:?}");
    assert!(has(&shown, PASSWORD_CHANGED_TEXT), "{shown:?}");
    assert!(has(&shown, "Change password"), "{shown:?}");
    // The kit row's date goes through the same formatter.
    assert!(has(&shown, KIT_CREATED_TEXT), "{shown:?}");

    // Never changed.
    if let flaxative_core::Auth::LoggedIn { user, .. } = &mut app.session.auth {
        user.password_last_changed_at = None;
    }
    assert!(has(&texts(&app, &State::default()), "Last changed: never"));

    // The email instance: the sentence instead of the button, no kit row.
    let app = account_app(false);
    let shown = texts(&app, &State::default());
    assert!(has(&shown, PASSWORD_CHANGED_TEXT), "{shown:?}");
    assert!(has(&shown, CHANGE_PASSWORD_IN_WEB_APP), "{shown:?}");
    assert!(!has(&shown, "Change password"), "{shown:?}");
    assert!(!has(&shown, "Recovery kit"), "{shown:?}");
}

#[test]
fn password_fields_are_secure_inputs() {
    let (app, state) = typed(NEW_PASSWORD, NEW_PASSWORD);
    let modal = password_modal::model(&app, &state.account).expect("open");
    assert_eq!(modal.title, "Update your password");
    let labels: Vec<&str> = modal.fields.iter().map(|field| field.label).collect();
    assert_eq!(labels, ["New password", "Confirm new password"]);
    assert!(modal.fields.iter().all(|field| field.secure));
    // The typed text is in no model, state, message or drawn text.
    assert!(!format!("{modal:?}").contains(NEW_PASSWORD));
    assert!(!format!("{state:?}").contains(NEW_PASSWORD));
    let message = Message::Account(AccountMessage::PasswordInput(
        PasswordField::New,
        Typed::new(NEW_PASSWORD),
    ));
    assert!(!format!("{message:?}").contains(NEW_PASSWORD));
    assert!(!contains(&texts(&app, &state), NEW_PASSWORD));
}

#[test]
fn continue_disabled_until_valid() {
    for (new, confirm) in [
        ("", ""),
        ("short", "short"),
        (NEW_PASSWORD, "EXAMPLE-OTHER"),
    ] {
        let (app, state) = typed(new, confirm);
        let modal = password_modal::model(&app, &state.account).expect("open");
        assert!(!modal.can_submit, "{new:?} / {confirm:?}");
    }
    let (mut app, mut state) = typed(NEW_PASSWORD, NEW_PASSWORD);
    assert!(
        password_modal::model(&app, &state.account)
            .expect("open")
            .can_submit
    );
    // "Change password" sends the typed text, as it is, in one action.
    let outcome = send(&app, &mut state, AccountMessage::SubmitPassword);
    assert_eq!(
        account_action(&outcome),
        Some(&AccountAction::SubmitPassword {
            new_password: Typed::new(NEW_PASSWORD),
            confirm: Typed::new(NEW_PASSWORD),
        })
    );
    let effects = apply(&mut app, outcome);
    assert!(
        requests(&effects)
            .iter()
            .any(|req| matches!(req, ApiRequest::ChangePassword { .. })),
        "{effects:?}"
    );
    let modal = password_modal::model(&app, &state.account).expect("still open");
    assert!(modal.submitting && !modal.can_submit);

    // Enter with two different passwords: the store refuses, the modal says why under
    // the second field, and nothing is sent.
    let (mut app, mut state) = typed(NEW_PASSWORD, "EXAMPLE-OTHER");
    let outcome = send(&app, &mut state, AccountMessage::SubmitPassword);
    assert!(requests(&apply(&mut app, outcome)).is_empty());
    assert_eq!(
        app.user_settings
            .account
            .password
            .as_ref()
            .and_then(|modal| modal.error.clone()),
        Some(PasswordError::Mismatch)
    );
    let modal = password_modal::model(&app, &state.account).expect("open");
    assert_eq!(
        modal.fields[1].error.as_deref(),
        Some(PASSWORDS_DO_NOT_MATCH)
    );
    assert!(contains(&texts(&app, &state), PASSWORDS_DO_NOT_MATCH));

    // Cancel forgets the fields, and so does the store's closing.
    let outcome = send(&app, &mut state, AccountMessage::ClosePassword);
    apply(&mut app, outcome);
    settings::sync(&mut state, &app);
    assert!(!state.account.holds_a_password());
    assert!(password_modal::model(&app, &state.account).is_none());
}

#[test]
fn kit_alert_shown_without_a_kit_and_dismissable() {
    let mut app = account_app(true);
    kit_status(&mut app, false);
    let mut state = State::default();
    let shown = texts(&app, &state);
    assert!(has(&shown, "Save a recovery kit"), "{shown:?}");
    assert!(
        has(&shown, "You don't have a recovery kit yet"),
        "{shown:?}"
    );
    assert!(
        shown
            .iter()
            .filter(|text| *text == "Create recovery kit")
            .count()
            == 2,
        "the alert's button and the row's: {shown:?}"
    );
    let outcome = send(&app, &mut state, AccountMessage::DismissKitReminder);
    assert_eq!(
        account_action(&outcome),
        Some(&AccountAction::DismissKitReminder)
    );
    apply(&mut app, outcome);
    let shown = texts(&app, &state);
    assert!(!has(&shown, "Save a recovery kit"), "{shown:?}");
    // The row still offers the kit.
    assert!(has(&shown, "Create recovery kit"), "{shown:?}");

    // With a kit, no alert, and the row asks before replacing it.
    let mut app = account_app(true);
    kit_status(&mut app, true);
    let shown = texts(&app, &state);
    assert!(!has(&shown, "Save a recovery kit"));
    assert!(has(&shown, "Create a new kit"), "{shown:?}");
    let outcome = send(&app, &mut state, AccountMessage::CreateKit);
    assert!(requests(&apply(&mut app, outcome)).is_empty());
    let shown = texts(&app, &state);
    assert!(has(&shown, "Create a new recovery kit?"), "{shown:?}");
    assert!(
        has(
            &shown,
            "Your current kit stops working as soon as the new one is created."
        ),
        "{shown:?}"
    );
}

#[test]
fn kit_modal_needs_the_tick_to_close() {
    let mut app = kit_modal_app();
    let mut state = State::default();
    let modal = recovery_kit_modal::model(&app).expect("shown");
    assert!(!modal.saved && !modal.done);
    let shown = texts(&app, &state);
    assert!(has(&shown, "Your recovery kit"), "{shown:?}");
    // The key in its groups of four.
    for group in RECOVERY_KEY.split('-') {
        assert!(has(&shown, group), "{group}: {shown:?}");
    }
    assert!(has(&shown, "I've stored my recovery kit somewhere safe"));
    // "Done" without the tick: the store keeps it open.
    let outcome = send(&app, &mut state, AccountMessage::CloseKit);
    apply(&mut app, outcome);
    assert!(recovery_kit_modal::model(&app).is_some());
    let outcome = send(&app, &mut state, AccountMessage::SetKitSaved(true));
    apply(&mut app, outcome);
    assert!(recovery_kit_modal::model(&app).expect("shown").done);
    let outcome = send(&app, &mut state, AccountMessage::CloseKit);
    apply(&mut app, outcome);
    assert!(recovery_kit_modal::model(&app).is_none());
    assert!(!texts(&app, &state).iter().any(|text| text == "EXAM"));
}

#[test]
fn copy_puts_the_key_on_the_clipboard_only_on_press() {
    let app = kit_modal_app();
    let mut state = State::default();
    for message in [
        AccountMessage::SetKitSaved(true),
        AccountMessage::ToggleEmail,
        AccountMessage::CloseKit,
    ] {
        assert!(
            !matches!(
                send(&app, &mut state, message),
                Outcome::Copy(_) | Outcome::CopySecret(_)
            ),
            "only Copy copies"
        );
    }
    match send(&app, &mut state, AccountMessage::CopyKey) {
        // A secret: cleared from the clipboard later (#1469).
        Outcome::CopySecret(text) => assert_eq!(text.expose_secret(), RECOVERY_KEY),
        other => panic!("not a copy: {other:?}"),
    }
    // The outcome's `Debug` does not carry it, nor the model's.
    let outcome = send(&app, &mut state, AccountMessage::CopyKey);
    assert!(!format!("{outcome:?}").contains("EXAM"));
    let modal = recovery_kit_modal::model(&app).expect("shown");
    assert!(!format!("{modal:?}").contains("EXAM"));
    // Without the modal there is nothing to copy.
    let app = account_app(true);
    assert!(matches!(
        send(&app, &mut state, AccountMessage::CopyKey),
        Outcome::None
    ));
}

#[test]
fn delete_modal_copies_the_originals_text() {
    let mut app = account_app(true);
    kit_status(&mut app, true);
    without_owned_guild(&mut app);
    let mut state = State::default();
    let model = settings::model(&app);
    assert!(
        model.panels.contains(&Panel::DangerZone),
        "{:?}",
        model.panels
    );
    let shown = texts(&app, &state);
    for wanted in [
        "Danger zone",
        "Disable account",
        "Temporarily disable your account. You can reactivate it later by signing back in.",
        "Delete account",
        "Permanently delete your account and all associated data. This action cannot be undone.",
    ] {
        assert!(has(&shown, wanted), "{wanted}: {shown:?}");
    }

    let outcome = send(&app, &mut state, AccountMessage::OpenDelete);
    assert!(
        requests(&apply(&mut app, outcome)).is_empty(),
        "nothing yet"
    );
    let shown = texts(&app, &state);
    for wanted in danger_modals::DELETE_TEXTS {
        assert!(has(&shown, wanted), "{wanted}: {shown:?}");
    }
    assert!(has(
        &shown,
        "If you want to export your data or delete your messages first, please visit User \
         settings > Privacy before proceeding."
    ));
    // Only the last confirm sends.
    let outcome = send(&app, &mut state, AccountMessage::ConfirmDelete);
    let effects = apply(&mut app, outcome);
    assert!(
        matches!(
            requests(&effects)[..],
            [ApiRequest::DeleteAccount { sudo: None }]
        ),
        "{effects:?}"
    );

    // Disable likewise.
    let mut app = account_app(true);
    let outcome = send(&app, &mut state, AccountMessage::OpenDisable);
    assert!(requests(&apply(&mut app, outcome)).is_empty());
    let shown = texts(&app, &state);
    assert!(has(
        &shown,
        "Disabling your account will sign you out of all sessions. You can re-enable your \
         account at any time by signing in again."
    ));
    let outcome = send(&app, &mut state, AccountMessage::ConfirmDisable);
    assert!(matches!(
        requests(&apply(&mut app, outcome))[..],
        [ApiRequest::DisableAccount { sudo: None }]
    ));
}

#[test]
fn owner_warning_lists_the_communities() {
    let mut app = account_app(true);
    let mut state = State::default();
    let outcome = send(&app, &mut state, AccountMessage::OpenDelete);
    assert!(requests(&apply(&mut app, outcome)).is_empty());
    assert!(matches!(
        app.user_settings.account.danger,
        Some(DangerModal::OwnsCommunities(_))
    ));
    let shown = texts(&app, &state);
    assert!(has(&shown, "Cannot delete account"), "{shown:?}");
    assert!(
        has(
            &shown,
            "You cannot delete your account while you own communities. Transfer ownership of \
             the following communities first:"
        ),
        "{shown:?}"
    );
    assert!(has(&shown, OWNED_GUILD), "{shown:?}");
    assert!(has(
        &shown,
        "To transfer ownership, go to Community settings > Overview and use the transfer \
         ownership option."
    ));
    // No "Delete account" button in it: nothing can be sent.
    let outcome = send(&app, &mut state, AccountMessage::ConfirmDelete);
    assert!(requests(&apply(&mut app, outcome)).is_empty());
    let outcome = send(&app, &mut state, AccountMessage::CloseDanger);
    apply(&mut app, outcome);
    assert!(app.user_settings.account.danger.is_none());
}

#[test]
fn log_out_still_works() {
    let app = account_app(true);
    assert!(has(&texts(&app, &State::default()), "Log out"));
    assert!(matches!(
        settings::update(Message::LogOut, &app),
        Outcome::Action(UserAction::Logout)
    ));
    let model = settings::model(&app);
    assert!(matches!(model.panels.first(), Some(Panel::Account(_))));
    // The Security section is Task 16's panel, right after this one.
    assert!(matches!(model.panels.get(1), Some(Panel::Security(_))));
}

#[test]
fn goldens_show_only_made_up_values() {
    // Everything a golden shows that is not a string of the original is visibly made up.
    for value in SHOWN_VALUES {
        assert!(
            value.contains("EXAM") || value.contains("example.") || value == OWNED_GUILD,
            "{value}"
        );
    }
    // The fixture guild's name is the fixtures', not a real community's.
    let ready = include_str!("../../../fixtures/gateway/ready.json");
    assert!(ready.contains("\"name\": \"Forked\""));
    // The scenes use nothing else: the page's address and dates, the kit's key.
    let app = kit_modal_app();
    let page = settings::account::model(&app).expect("page");
    assert_eq!(page.page.email, None, "no address on a username instance");
    let key = app
        .user_settings
        .account
        .kit_modal
        .as_ref()
        .map(|kit| secrecy::ExposeSecret::expose_secret(kit.key()).to_owned());
    assert_eq!(key.as_deref(), Some(RECOVERY_KEY));
    let app = account_app(false);
    assert_eq!(
        settings::account::model(&app)
            .expect("page")
            .page
            .email
            .as_deref(),
        Some(EMAIL)
    );
}

/// The kit modal's description is the original's "replaced" text when the new kit replaced
/// an older one (`RecoveryKitModal.tsx:51-52, 351-356`), the "created" one otherwise.
#[test]
fn kit_modal_says_when_the_old_kit_stops_working() {
    let state = State::default();
    let app = kit_modal_app();
    let shown = texts(&app, &state);
    assert!(has(&shown, recovery_kit_modal::DESCRIPTION), "{shown:?}");
    assert!(!has(&shown, recovery_kit_modal::REPLACED_DESCRIPTION));
    assert!(!recovery_kit_modal::model(&app).expect("shown").replaced);

    // "Create a new kit" over an existing kit, confirmed.
    let mut app = account_app(true);
    kit_status(&mut app, true);
    scenes::account(&mut app, AccountAction::CreateKit);
    scenes::account(&mut app, AccountAction::ConfirmNewKit);
    let kit = serde_json::from_value(serde_json::json!({
        "recovery_key": RECOVERY_KEY,
        "created_at": scenes::NEW_KIT_CREATED_AT,
    }))
    .expect("a kit");
    app.apply(CoreEvent::Api(
        flaxative_core::ApiResult::RecoveryKitCreated(kit),
    ));
    assert!(recovery_kit_modal::model(&app).expect("shown").replaced);
    let shown = texts(&app, &state);
    assert!(
        has(
            &shown,
            "Your old recovery kit no longer works. Store this new one somewhere safe."
        ),
        "{shown:?}"
    );
    assert!(!has(&shown, recovery_kit_modal::DESCRIPTION));
}

/// The texts of the window as the shell draws it after a snapshot at `now`: the store's
/// toasts joined the menus' toast and its clock ran (#1551).
fn window_texts(app: &App, local: &mut flaxative_ui::Local, now: i64) -> Vec<String> {
    flaxative_ui::screens::main::sync_camera(local, app);
    local.account.messages.now_unix = now;
    local.account.menus.sync(now);
    let mut harness = Harness::new();
    let mut frame = harness.frame(flaxative_ui::view(app, local));
    harness.texts(&mut frame)
}

/// A toast the Account page puts up (`app.admin.toast`) reaches the screen over the
/// settings, goes when its time is over, and the same toast again shows again (#1551).
#[test]
fn an_admin_toast_shows_over_the_settings_and_goes() {
    use flaxative_core::settings::account::PASSWORD_CHANGED;
    const NOW: i64 = 1_000;
    let mut app = account_app(true);
    kit_status(&mut app, true);
    let mut local = flaxative_ui::Local::default();
    assert!(!has(&window_texts(&app, &mut local, NOW), PASSWORD_CHANGED));

    app.apply(CoreEvent::Api(flaxative_core::ApiResult::PasswordChanged));
    let shown = window_texts(&app, &mut local, NOW);
    assert!(has(&shown, PASSWORD_CHANGED), "{shown:?}");
    // Still there a moment later; gone once its time is over, and the next snapshots do
    // not bring it back.
    assert!(has(
        &window_texts(&app, &mut local, NOW + 2),
        PASSWORD_CHANGED
    ));
    assert!(!has(
        &window_texts(&app, &mut local, NOW + 3),
        PASSWORD_CHANGED
    ));
    kit_status(&mut app, true);
    assert!(!has(
        &window_texts(&app, &mut local, NOW + 4),
        PASSWORD_CHANGED
    ));

    // The same toast again shows again.
    app.apply(CoreEvent::Api(flaxative_core::ApiResult::PasswordChanged));
    assert!(has(
        &window_texts(&app, &mut local, NOW + 10),
        PASSWORD_CHANGED
    ));
}
