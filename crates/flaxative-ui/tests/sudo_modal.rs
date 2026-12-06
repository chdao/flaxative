//! The identity check modal, "Delete community" and "Transfer community ownership" (Server
//! administration 33; spec §3.9, §12): `SudoVerificationModal.tsx`, `GuildDeleteModal.tsx`,
//! `TransferOwnershipModal.tsx`, without a window. Over the devserver `serveradmin`
//! scenario's READY (`fixtures/gateway/serveradmin_ready.json`: the user owns "Forked" and
//! has no two-factor authentication).

use flaxative_core::admin::guild::GuildTab;
use flaxative_core::admin::{
    AdminAction, MemberAction, ModerationModal, SudoAction, SudoAnswer, SudoMethod, SudoPrompt,
};
use flaxative_core::chat::Confirm;
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreError, CoreEvent, Effect, EffectId, UserAction,
};
use flaxative_ui::keybinds;
use flaxative_ui::screens::main;
use flaxative_ui::screens::main::message_actions::{State as ActionsState, confirm};
use flaxative_ui::screens::main::modals::{sudo, transfer_ownership};
use flaxative_ui::{Local, UiMessage};
use fluxer_proto::Snowflake;
use iced::advanced::widget::operation::focusable;
use iced::keyboard::{self, key};
use iced::{Point, mouse};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use url::Url;

mod common;
mod headless;
use common::{GENERAL, GUILD, LOGIN_OK, WELL_KNOWN, dispatch};
use headless::Harness;

const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");
/// The server's refusal (`api/middleware/SudoModeMiddleware.ts`).
const SUDO_REQUIRED: &str = include_str!("../../../fixtures/rest/error_sudo_required.json");
/// A wrong password (`api/auth/services/SudoVerificationService.ts`).
const SUDO_INVALID: &str = include_str!("../../../fixtures/rest/error_sudo_invalid.json");
/// mallory: a member of "Forked", the transfer's target.
const MALLORY: Snowflake = Snowflake(1_554_240_000_000_000_006);
/// What the user types into the field.
const TYPED: &str = "typed-hunter2-secret";

fn logged_in() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    app
}

fn admin(app: &mut App, action: AdminAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Admin(action)))
}

fn apply(app: &mut App, actions: Vec<UserAction>) -> Vec<Effect> {
    actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect()
}

/// The one REST call among `effects`.
fn one_call(effects: &[Effect]) -> (EffectId, ApiRequest) {
    let calls: Vec<_> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(calls.len(), 1, "one call in {effects:?}");
    calls.into_iter().next().expect("one call")
}

/// A refusal shaped like `fixture`, as `fluxer-api` reports it.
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

/// "Delete community" confirmed, refused with `SUDO_MODE_REQUIRED`: the identity check is
/// open on the password.
fn prompted() -> App {
    let mut app = logged_in();
    let effects = admin(
        &mut app,
        AdminAction::DeleteGuild {
            guild_id: GUILD,
            confirmed: true,
        },
    );
    let (id, _) = one_call(&effects);
    app.apply(CoreEvent::EffectFailed {
        id,
        error: refusal(403, SUDO_REQUIRED),
    });
    assert!(app.admin.sudo.prompt.is_some(), "identity check open");
    app
}

/// The identity check open on `methods`, holding a delete of "Forked".
fn prompted_with(methods: Vec<SudoMethod>) -> App {
    let mut app = logged_in();
    app.admin.sudo.prompt = Some(SudoPrompt {
        request: Box::new(ApiRequest::DeleteGuild {
            guild_id: GUILD,
            sudo: None,
        }),
        methods,
        error: None,
        attempts: 0,
    });
    app
}

fn texts_of<'a>(element: flaxative_ui::Element<'a, UiMessage>) -> Vec<String> {
    let mut harness = Harness::new();
    let mut frame = harness.frame(element);
    harness.texts(&mut frame)
}

fn screen_texts(app: &App, local: &Local) -> Vec<String> {
    texts_of(flaxative_ui::view(app, local))
}

fn has(texts: &[String], text: &str) -> bool {
    texts.iter().any(|shown| shown == text)
}

/// The password field is masked; what is typed is in no model, no `Debug` of the view state
/// or its messages, no text of the drawn screen, and after "Verify" not in the store either:
/// it reaches the store once, inside the answer.
#[test]
fn password_field_is_secure_and_not_in_any_model() {
    let mut app = prompted();
    let mut local = Local::default();
    let typed = sudo::Message::Input(SecretString::from(TYPED));
    assert!(!format!("{typed:?}").contains(TYPED));
    assert!(!format!("{:?}", UiMessage::Sudo(typed.clone())).contains(TYPED));
    assert!(sudo::update(&mut local.sudo, typed, &app).is_empty());

    let shown = sudo::model(&app, &local.sudo).expect("the modal is open");
    let field = shown.field.clone().expect("a field");
    assert_eq!(field.method, SudoMethod::Password);
    assert_eq!(field.label, "Password");
    assert!(field.secure);
    assert!(shown.filled);
    assert_eq!(shown.title, "Verify it's you");
    assert_eq!(
        shown.description,
        "For your security, please confirm it's you to continue."
    );
    assert_eq!(shown.cancel, "Cancel");
    assert_eq!(shown.submit.as_deref(), Some("Verify"));
    assert!(!format!("{shown:?}").contains(TYPED));
    assert!(!format!("{:?}", local.sudo).contains(TYPED));
    assert!(!format!("{local:?}").contains(TYPED));
    let texts = screen_texts(&app, &local);
    assert!(has(&texts, "Verify it's you"), "{texts:?}");
    assert!(has(&texts, "Password"), "{texts:?}");
    assert!(!texts.iter().any(|text| text.contains(TYPED)), "{texts:?}");

    let told = sudo::update(&mut local.sudo, sudo::Message::Submit, &app);
    match told.as_slice() {
        [
            UserAction::Admin(AdminAction::Sudo(SudoAction::Submit(SudoAnswer::Password(secret)))),
        ] => assert_eq!(secret.expose_secret(), TYPED),
        other => panic!("one submit expected, got {other:?}"),
    }
    assert!(!format!("{told:?}").contains(TYPED));
    // The text left the field with the answer.
    assert!(!local.sudo.filled());
    let effects = apply(&mut app, told);
    let (_, replay) = one_call(&effects);
    assert!(matches!(
        replay,
        ApiRequest::DeleteGuild { sudo: Some(_), .. }
    ));
    assert!(!format!("{app:?}").contains(TYPED));
    let shown = sudo::model(&app, &local.sudo).expect("still open while the answer is out");
    assert!(shown.submitting);
    // Both buttons wait.
    assert!(sudo::update(&mut local.sudo, sudo::Message::Submit, &app).is_empty());
}

/// An account with an authenticator answers with the code: the plain "Authenticator code"
/// field with "6-digit code" as its placeholder.
#[test]
fn totp_field_when_method_is_totp() {
    let app = prompted_with(vec![SudoMethod::Totp]);
    let mut state = sudo::State::default();
    let shown = sudo::model(&app, &state).expect("open");
    let field = shown.field.expect("a field");
    assert_eq!(field.method, SudoMethod::Totp);
    assert_eq!(field.label, "Authenticator code");
    assert_eq!(field.placeholder, "6-digit code");
    assert!(!field.secure);
    sudo::update(
        &mut state,
        sudo::Message::Input(SecretString::from("123456")),
        &app,
    );
    let told = sudo::update(&mut state, sudo::Message::Submit, &app);
    match told.as_slice() {
        [UserAction::Admin(AdminAction::Sudo(SudoAction::Submit(SudoAnswer::Totp(code))))] => {
            assert_eq!(code.expose_secret(), "123456")
        }
        other => panic!("one code expected, got {other:?}"),
    }
    let texts = texts_of(
        sudo::view(&sudo::model(&app, &state).expect("open"), &state).map(UiMessage::Sudo),
    );
    assert!(has(&texts, "Authenticator code"), "{texts:?}");
}

/// A wrong answer: the server's message under the field, which is empty for the retry; an
/// empty field gets the original's own text.
#[test]
fn error_shown_and_field_cleared_on_retry() {
    let mut app = prompted();
    let mut local = Local::default();
    sudo::update(
        &mut local.sudo,
        sudo::Message::Input(SecretString::from(TYPED)),
        &app,
    );
    let told = sudo::update(&mut local.sudo, sudo::Message::Submit, &app);
    let (id, _) = one_call(&apply(&mut app, told));
    app.apply(CoreEvent::EffectFailed {
        id,
        error: refusal(400, SUDO_INVALID),
    });
    local.sudo.sync(&app);
    let shown = sudo::model(&app, &local.sudo).expect("asked again");
    let expected = "Check your email and password. If you usually sign in with an email code, use Forgot password to set a password, or update the app.";
    assert_eq!(shown.error.as_deref(), Some(expected));
    assert!(!shown.filled);
    assert!(!shown.submitting);
    let texts = screen_texts(&app, &local);
    assert!(has(&texts, expected), "{texts:?}");

    // "Verify" on the empty field.
    let told = sudo::update(&mut local.sudo, sudo::Message::Submit, &app);
    assert!(apply(&mut app, told).is_empty());
    let shown = sudo::model(&app, &local.sudo).expect("open");
    assert_eq!(shown.error.as_deref(), Some("Enter your password."));
}

/// "Cancel" (the X, Escape and the backdrop too) cancels the identity check and forgets
/// what was typed.
#[test]
fn cancel_emits_cancel() {
    let mut app = prompted();
    let mut local = Local::default();
    sudo::update(
        &mut local.sudo,
        sudo::Message::Input(SecretString::from(TYPED)),
        &app,
    );
    let told = sudo::update(&mut local.sudo, sudo::Message::Cancel, &app);
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Admin(AdminAction::Sudo(SudoAction::Cancel))]
        ),
        "{told:?}"
    );
    assert!(!local.sudo.filled());
    apply(&mut app, told);
    assert!(sudo::model(&app, &local.sudo).is_none());
    assert!(!has(&screen_texts(&app, &local), "Verify it's you"));
}

/// An account with no method this client offers: the original's box in place of the field,
/// no footer (the header's X closes it).
#[test]
fn no_methods_state() {
    let app = prompted_with(Vec::new());
    let state = sudo::State::default();
    let shown = sudo::model(&app, &state).expect("open");
    assert_eq!(shown.field, None);
    assert_eq!(shown.submit, None);
    let (title, body) = shown.unavailable.clone().expect("the unavailable box");
    assert_eq!(title, "No verification methods available");
    assert_eq!(
        body,
        "Your account requires multi-factor authentication, but no supported methods are set up on this device. Sign in on a device with your authenticator app or security key, or contact the administrators of this instance."
    );
    let texts = texts_of(sudo::view(&shown, &state).map(UiMessage::Sudo));
    assert!(has(&texts, &title), "{texts:?}");
    assert!(has(&texts, &body), "{texts:?}");
    assert!(!has(&texts, "Verify"), "{texts:?}");
    assert!(!has(&texts, "Cancel"), "{texts:?}");
    let mut state = state;
    assert!(sudo::update(&mut state, sudo::Message::Submit, &app).is_empty());
}

/// "Delete community" through the generic confirm ("I changed my mind" and the red
/// "Delete community"), and "Transfer community ownership" with its warning and the red
/// "Transfer ownership", with the original's strings.
#[test]
fn delete_and_transfer_confirm_strings() {
    let mut app = logged_in();
    admin(
        &mut app,
        AdminAction::DeleteGuild {
            guild_id: GUILD,
            confirmed: false,
        },
    );
    assert!(matches!(
        app.chat.confirm,
        Some(Confirm::DeleteGuild { .. })
    ));
    let shown = confirm::model(&app, &ActionsState::default()).expect("the delete confirm");
    assert_eq!(shown.kind, confirm::Kind::DeleteGuild);
    assert_eq!(shown.title, "Delete community");
    assert_eq!(
        shown.body,
        "Are you sure you want to delete this community? This action cannot be undone. All channels, messages, and settings will be permanently deleted."
    );
    assert_eq!(shown.primary, "Delete community");
    assert!(shown.danger);
    assert!(!shown.shift_tip);
    let texts = texts_of(confirm::view(&shown, None).map(|_| UiMessage::ImagesDue));
    assert!(has(&texts, "I changed my mind"), "{texts:?}");
    assert!(!has(&texts, "Cancel"), "{texts:?}");
    let told = confirm::update(
        &mut ActionsState::default(),
        confirm::Message::Confirm,
        &app,
    );
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Admin(AdminAction::DeleteGuild { guild_id, confirmed: true })] if *guild_id == GUILD
        ),
        "{told:?}"
    );
    let told = confirm::update(&mut ActionsState::default(), confirm::Message::Cancel, &app);
    assert!(
        matches!(told.as_slice(), [UserAction::CloseConfirm]),
        "{told:?}"
    );
    app.apply(CoreEvent::User(UserAction::CloseConfirm));

    // Transfer ownership to mallory.
    admin(
        &mut app,
        AdminAction::Member(MemberAction::OpenTransfer {
            guild_id: GUILD,
            user_id: MALLORY,
        }),
    );
    assert!(matches!(
        app.admin.moderation,
        Some(ModerationModal::Transfer { .. })
    ));
    let shown = transfer_ownership::model(&app).expect("the transfer modal");
    assert_eq!(shown.title, "Transfer community ownership");
    assert_eq!(shown.cancel, "Cancel");
    assert_eq!(shown.confirm, "Transfer ownership");
    let name = shown.name.clone();
    assert_eq!(
        shown.body,
        format!(
            "You are about to transfer ownership of this community to {name}. This action is irreversible and you will lose all owner privileges."
        )
    );
    let parts = transfer_ownership::warning_parts(&shown.body, &name);
    let bold: Vec<&str> = parts
        .iter()
        .filter(|(_, bold)| *bold)
        .map(|(part, _)| part.as_str())
        .collect();
    assert_eq!(bold, vec![name.as_str(), "irreversible"]);
    let texts = texts_of(transfer_ownership::view(&shown).map(UiMessage::Transfer));
    assert!(has(&texts, "Transfer community ownership"), "{texts:?}");
    assert!(has(&texts, "Transfer ownership"), "{texts:?}");
    assert!(has(&texts, "Cancel"), "{texts:?}");
    let told = transfer_ownership::update(transfer_ownership::Message::Transfer, &app);
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Admin(AdminAction::Member(
                MemberAction::Transfer { confirmed: true }
            ))]
        ),
        "{told:?}"
    );
    let effects = apply(&mut app, told);
    let (_, req) = one_call(&effects);
    assert!(
        matches!(req, ApiRequest::TransferOwnership { new_owner_id, .. } if new_owner_id == MALLORY)
    );
    // While it is out, both buttons wait.
    assert!(transfer_ownership::model(&app).expect("open").transferring);
    assert!(transfer_ownership::update(transfer_ownership::Message::Close, &app).is_empty());

    // The store's own confirm of a transfer, with the same strings.
    let mut app = logged_in();
    admin(
        &mut app,
        AdminAction::Member(MemberAction::OpenTransfer {
            guild_id: GUILD,
            user_id: MALLORY,
        }),
    );
    let told = transfer_ownership::update(transfer_ownership::Message::Close, &app);
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Admin(AdminAction::CloseModal)]
        ),
        "{told:?}"
    );
    admin(
        &mut app,
        AdminAction::Member(MemberAction::Transfer { confirmed: false }),
    );
    let shown = confirm::model(&app, &ActionsState::default()).expect("the transfer confirm");
    assert_eq!(shown.kind, confirm::Kind::TransferOwnership);
    assert_eq!(shown.title, "Transfer community ownership");
    assert_eq!(shown.primary, "Transfer ownership");
    assert!(shown.danger);
    assert!(
        shown
            .body
            .starts_with("You are about to transfer ownership")
    );
    let told = confirm::update(
        &mut ActionsState::default(),
        confirm::Message::Confirm,
        &app,
    );
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Admin(AdminAction::Member(
                MemberAction::Transfer { confirmed: true }
            ))]
        ),
        "{told:?}"
    );
}

/// The identity check opened from the community settings (their "Delete community") is
/// drawn over the settings screen and takes the clicks: its "Cancel" and the backdrop
/// cancel it.
#[test]
fn sudo_modal_is_above_settings_screen() {
    let mut app = logged_in();
    admin(
        &mut app,
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Overview),
        },
    );
    let effects = admin(
        &mut app,
        AdminAction::DeleteGuild {
            guild_id: GUILD,
            confirmed: true,
        },
    );
    let (id, _) = one_call(&effects);
    app.apply(CoreEvent::EffectFailed {
        id,
        error: refusal(403, SUDO_REQUIRED),
    });
    assert!(app.admin.guild_settings.is_some());
    let local = Local::default();
    let mut harness = Harness::new();
    let mut frame = harness.frame(flaxative_ui::view(&app, &local));
    let placed = harness.placed(&mut frame);
    assert!(
        placed.iter().any(|(text, _)| text == "Delete community"),
        "the settings screen is under it: {placed:?}"
    );
    let (_, title) = placed
        .iter()
        .find(|(text, _)| text == "Verify it's you")
        .expect("the modal is drawn");
    let (_, cancel) = placed
        .iter()
        .rev()
        .find(|(text, bounds)| text == "Cancel" && bounds.y > title.y)
        .expect("its Cancel");
    let clicked = harness.click(&mut frame, cancel.center(), mouse::Button::Left);
    assert!(
        clicked
            .iter()
            .any(|message| matches!(message, UiMessage::Sudo(sudo::Message::Cancel))),
        "{clicked:?}"
    );
    assert!(
        !clicked
            .iter()
            .any(|message| matches!(message, UiMessage::GuildSettings(_))),
        "{clicked:?}"
    );
    // The settings' sidebar, under the backdrop.
    let clicked = harness.click(&mut frame, Point::new(40.0, 40.0), mouse::Button::Left);
    assert!(
        clicked
            .iter()
            .all(|message| matches!(message, UiMessage::Sudo(sudo::Message::Cancel))),
        "{clicked:?}"
    );
    assert!(!clicked.is_empty());
}

/// Spec §12, Review Focus 6: a password typed into "Verify it's you" never reaches the
/// channel's composer. The field takes the keyboard focus when the modal opens and again
/// when a refused answer comes back; over the main screen the modal is a modal layer, so
/// keybinds rest and a key typed has no composer to go to.
#[test]
fn sudo_modal_keeps_typing_out_of_the_composer() {
    let plain = logged_in();
    let mut local = Local::default();
    local.account.messages.sync(&plain);
    assert_eq!(
        main::typing_target(&plain, &local),
        Some(main::ComposerAt::Channel),
        "#general's composer takes typing without the modal"
    );
    assert_eq!(local.sudo.sync(&plain), None);

    let mut app = prompted();
    local.account.messages.sync(&app);
    assert_eq!(local.sudo.sync(&app), Some(sudo::FIELD_ID), "focus on open");
    assert_eq!(local.sudo.sync(&app), None, "only once");
    assert_eq!(main::open_modals(&local, &app), vec![main::Modal::Sudo]);
    assert_eq!(main::typing_target(&app, &local), None);
    assert_eq!(keybinds::composer_editor(&app, &local), None);
    let context = keybinds::context(&app, &local, keybinds::Focus::Nothing, false);
    assert_eq!(context.modal, Some(main::Modal::Sudo));

    {
        let mut harness = Harness::new();
        let mut frame = harness.frame(flaxative_ui::view(&app, &local));
        assert!(harness.has_focusable(&mut frame, sudo::FIELD_ID));
    }

    // A wrong password: the field waits while the answer is out, then takes the focus back.
    sudo::update(
        &mut local.sudo,
        sudo::Message::Input(SecretString::from(TYPED)),
        &app,
    );
    let told = sudo::update(&mut local.sudo, sudo::Message::Submit, &app);
    let (id, _) = one_call(&apply(&mut app, told));
    assert_eq!(local.sudo.sync(&app), None, "waiting");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: refusal(400, SUDO_INVALID),
    });
    assert_eq!(
        local.sudo.sync(&app),
        Some(sudo::FIELD_ID),
        "focus after refusal"
    );
    assert_eq!(main::typing_target(&app, &local), None);

    // Cancelled: the composer takes typing again.
    let told = sudo::update(&mut local.sudo, sudo::Message::Cancel, &app);
    apply(&mut app, told);
    assert_eq!(local.sudo.sync(&app), None);
    assert_eq!(
        main::typing_target(&app, &local),
        Some(main::ComposerAt::Channel)
    );
}

/// The transfer modal is a modal layer of the main screen too: no keybind, no typing into
/// the composer under it.
#[test]
fn transfer_modal_keeps_typing_out_of_the_composer() {
    let mut app = logged_in();
    let mut local = Local::default();
    local.account.messages.sync(&app);
    admin(
        &mut app,
        AdminAction::Member(MemberAction::OpenTransfer {
            guild_id: GUILD,
            user_id: MALLORY,
        }),
    );
    assert_eq!(
        main::open_modals(&local, &app),
        vec![main::Modal::TransferOwnership]
    );
    assert_eq!(main::typing_target(&app, &local), None);
}

/// With the field focused, the first Escape cancels the identity check (the original's
/// `Modal` closes on the first press); the field does not take it to unfocus itself.
#[test]
fn first_escape_cancels_with_the_field_focused() {
    let app = prompted();
    let local = Local::default();
    let mut harness = Harness::new();
    let mut frame = harness.frame(flaxative_ui::view(&app, &local));
    let _: Option<()> = harness.run(
        &mut frame,
        focusable::focus(iced::widget::Id::new(sudo::FIELD_ID)),
    );
    let letter = iced::Event::Keyboard(keyboard::Event::KeyPressed {
        modified_key: keyboard::Key::Character("a".into()),
        key: keyboard::Key::Character("a".into()),
        physical_key: key::Physical::Code(key::Code::KeyA),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: Some("a".into()),
        repeat: false,
    });
    let typed = harness.event(&mut frame, Point::new(10.0, 10.0), &letter);
    assert!(
        matches!(typed.as_slice(), [UiMessage::Sudo(sudo::Message::Input(_))]),
        "the field has the focus: {typed:?}"
    );
    let escape = iced::Event::Keyboard(keyboard::Event::KeyPressed {
        modified_key: keyboard::Key::Named(key::Named::Escape),
        key: keyboard::Key::Named(key::Named::Escape),
        physical_key: key::Physical::Code(key::Code::Escape),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    });
    let published = harness.event(&mut frame, Point::new(10.0, 10.0), &escape);
    assert!(
        matches!(
            published.as_slice(),
            [UiMessage::Sudo(sudo::Message::Cancel)]
        ),
        "{published:?}"
    );
}

/// A refused transfer's alert is drawn once, over the transfer modal (not also under it by
/// the main screen).
#[test]
fn transfer_failure_alert_drawn_once() {
    let mut app = logged_in();
    let mut local = Local::default();
    local.account.messages.sync(&app);
    admin(
        &mut app,
        AdminAction::Member(MemberAction::OpenTransfer {
            guild_id: GUILD,
            user_id: MALLORY,
        }),
    );
    let told = transfer_ownership::update(transfer_ownership::Message::Transfer, &app);
    let (id, _) = one_call(&apply(&mut app, told));
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some("UNKNOWN_ERROR".to_owned()),
            message: "Nope".to_owned(),
        },
    });
    assert!(transfer_ownership::model(&app).is_some(), "the modal stays");
    let texts = screen_texts(&app, &local);
    let titles = texts
        .iter()
        .filter(|text| *text == "Failed to transfer ownership")
        .count();
    assert_eq!(titles, 1, "{texts:?}");
}
