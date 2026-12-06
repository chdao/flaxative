//! The username modal of Settings → Profile (Profile plan, Task 10; spec §8 "The username
//! modal", §6.4): `FluxerTagChangeModal.tsx` and `UsernameValidationRules.tsx` on an
//! instance with unique usernames. The store's model is
//! `flaxative_core::selectors::profile_edit::username`; the modal is a layer of the settings
//! screen while it is `Some`, and the identity check is drawn above it.

use flaxative_core::admin::{SudoMethod, SudoPrompt};
use flaxative_core::profile_edit::username::{
    CANCEL, CHANGE_YOUR_USERNAME, CHARACTERS_RULE, CONTINUE, DESCRIPTION, LENGTH_RULE, USERNAME,
};
use flaxative_core::profile_edit::{ProfileAction, UsernameAction};
use flaxative_core::{ApiRequest, App, SettingsTab, UserAction};
use flaxative_ui::screens::settings::{self, Message, Outcome, username_modal};
use flaxative_ui::theme::Theme;
use flaxative_ui::{Local, UiMessage};
use fluxer_proto::UserPatch;
use iced::advanced::widget::operation::focusable;
use iced::keyboard::{self, key};
use iced::{Event, Point, Rectangle, mouse};

mod common;
mod headless;
use common::{app_with_history, user};
use headless::{Harness, pixel};

/// Logged in on an instance with unique usernames, Settings → Profile open, the modal
/// closed.
fn on_profile() -> App {
    let mut app = app_with_history(Vec::new());
    app.session.unique_usernames = true;
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    app
}

fn username_action(action: UsernameAction) -> UserAction {
    UserAction::Profile(ProfileAction::Username(action))
}

/// [`on_profile`] with "Change username" pressed.
fn open() -> App {
    let mut app = on_profile();
    user(&mut app, username_action(UsernameAction::Open));
    assert!(app.profile_edit.username.is_some(), "the modal opened");
    app
}

/// [`open`] with `draft` typed.
fn typed(draft: &str) -> App {
    let mut app = open();
    user(
        &mut app,
        username_action(UsernameAction::Edit(draft.to_owned())),
    );
    app
}

fn current(app: &App) -> String {
    app.session.user().expect("logged in").username.clone()
}

fn texts(app: &App) -> Vec<String> {
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view(app));
    harness.texts(&mut frame)
}

fn bounds_of(placed: &[(String, Rectangle)], label: &str) -> Rectangle {
    placed
        .iter()
        .rev()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("{label:?} is drawn: {placed:?}"))
}

fn press(named: key::Named, code: key::Code) -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        modified_key: keyboard::Key::Named(named),
        key: keyboard::Key::Named(named),
        physical_key: key::Physical::Code(code),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    })
}

fn letter(c: &str) -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        modified_key: keyboard::Key::Character(c.into()),
        key: keyboard::Key::Character(c.into()),
        physical_key: key::Physical::Code(key::Code::KeyX),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: Some(c.into()),
        repeat: false,
    })
}

fn is_username(outcome: &Outcome, expected: &UsernameAction) -> bool {
    matches!(
        outcome,
        Outcome::Action(UserAction::Profile(ProfileAction::Username(action))) if action == expected
    )
}

#[test]
fn modal_shows_while_open() {
    let closed = texts(&on_profile());
    assert!(
        !closed.iter().any(|text| text == CHANGE_YOUR_USERNAME),
        "{closed:?}"
    );
    let app = open();
    let shown = texts(&app);
    for label in [
        CHANGE_YOUR_USERNAME,
        DESCRIPTION,
        USERNAME,
        LENGTH_RULE,
        CHARACTERS_RULE,
        CANCEL,
        CONTINUE,
    ] {
        assert!(shown.iter().any(|text| text == label), "{label}: {shown:?}");
    }
    // The field starts as the current name, focused and selected when it opens.
    let mut state = username_modal::State::default();
    assert_eq!(state.sync(&on_profile()), None);
    assert_eq!(state.sync(&app), Some(username_modal::FIELD_ID), "on open");
    assert_eq!(state.sync(&app), None, "only once");
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view(&app));
    assert!(harness.has_focusable(&mut frame, username_modal::FIELD_ID));
    let model = flaxative_core::selectors::profile_edit::username(&app).expect("open");
    assert_eq!(model.draft, current(&app));
    // Closed and opened again: focused again.
    let mut closed = app.clone();
    user(&mut closed, username_action(UsernameAction::Close));
    assert_eq!(state.sync(&closed), None);
    assert_eq!(state.sync(&app), Some(username_modal::FIELD_ID));
}

#[test]
fn typing_edits_the_draft() {
    let mut app = open();
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view(&app));
    let _: Option<()> = harness.run(
        &mut frame,
        focusable::focus(iced::widget::Id::new(username_modal::FIELD_ID)),
    );
    let published = harness.event(&mut frame, Point::new(10.0, 10.0), &letter("x"));
    let [Message::Username(username_modal::Message::Input(text))] = published.as_slice() else {
        panic!("the field takes the key: {published:?}");
    };
    let expected = format!("{}x", current(&app));
    assert_eq!(text, &expected);
    // Its Debug never shows the text.
    assert!(!format!("{:?}", published[0]).contains(&expected));
    let outcome = settings::update(published[0].clone(), &app);
    assert!(
        is_username(&outcome, &UsernameAction::Edit(expected.clone())),
        "{outcome:?}"
    );
    let Outcome::Action(action) = outcome else {
        unreachable!()
    };
    // Typing sends nothing.
    let effects = app.apply(flaxative_core::CoreEvent::User(action));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(
        flaxative_core::selectors::profile_edit::username(&app)
            .expect("open")
            .draft,
        expected
    );
}

/// The rule met is `--status-online`, the rule failed `--text-tertiary`.
#[test]
fn rules_show_their_state() {
    let colors = Theme::DARK.colors();
    let green = colors.status_online.into_rgba8();
    // A space: the length is met, the characters are not.
    let app = typed("bad name");
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view(&app));
    let placed = harness.placed(&mut frame);
    let pixels = harness.draw(&frame, Point::ORIGIN, "username_modal_rules");
    let greens = |bounds: Rectangle| {
        // The icon left of the label and the label itself.
        let (x0, x1) = ((bounds.x - 28.0).max(0.0), bounds.x + bounds.width);
        let mut count = 0;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "pixel coordinates in a small frame"
        )]
        for y in bounds.y as usize..(bounds.y + bounds.height) as usize {
            for x in x0 as usize..x1 as usize {
                let [r, g, b, _] = pixel(&pixels, x, y);
                let near = |a: u8, b: u8| a.abs_diff(b) <= 24;
                if near(r, green[0]) && near(g, green[1]) && near(b, green[2]) {
                    count += 1;
                }
            }
        }
        count
    };
    let length = greens(bounds_of(&placed, LENGTH_RULE));
    let characters = greens(bounds_of(&placed, CHARACTERS_RULE));
    assert!(length > 20, "the length rule is met: {length}");
    assert_eq!(characters, 0, "the characters rule is not");
    let model = flaxative_core::selectors::profile_edit::username(&app).expect("open");
    assert!(model.rules[0].valid && !model.rules[1].valid);
}

#[test]
fn primary_disabled_as_the_model_says() {
    let click_continue = |app: &App| {
        let mut harness = Harness::new();
        let mut frame = harness.frame(settings::view(app));
        let placed = harness.placed(&mut frame);
        let at = bounds_of(&placed, CONTINUE).center();
        harness.click(&mut frame, at, mouse::Button::Left)
    };
    // The current name: not a change.
    assert!(click_continue(&open()).is_empty());
    // A rule failed.
    assert!(click_continue(&typed("bad name")).is_empty());
    // A new valid name.
    assert_eq!(
        click_continue(&typed("new_name")),
        [Message::Username(username_modal::Message::Submit)]
    );
    // While the request is out: the button spins (its label kept for the width) and does
    // nothing; "Cancel" still closes.
    let mut saving = typed("new_name");
    user(&mut saving, username_action(UsernameAction::Submit));
    assert!(
        flaxative_core::selectors::profile_edit::username(&saving)
            .expect("open")
            .saving
    );
    assert!(click_continue(&saving).is_empty());
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view(&saving));
    let placed = harness.placed(&mut frame);
    let at = bounds_of(&placed, CANCEL).center();
    assert_eq!(
        harness.click(&mut frame, at, mouse::Button::Left),
        [Message::Username(username_modal::Message::Close)]
    );
}

#[test]
fn enter_submits_escape_closes() {
    let app = typed("new_name");
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view(&app));
    let _: Option<()> = harness.run(
        &mut frame,
        focusable::focus(iced::widget::Id::new(username_modal::FIELD_ID)),
    );
    let enter = harness.event(
        &mut frame,
        Point::new(10.0, 10.0),
        &press(key::Named::Enter, key::Code::Enter),
    );
    assert_eq!(enter, [Message::Username(username_modal::Message::Submit)]);
    // The first Escape closes the modal, focused field or not.
    let escape = harness.event(
        &mut frame,
        Point::new(10.0, 10.0),
        &press(key::Named::Escape, key::Code::Escape),
    );
    assert_eq!(escape, [Message::Username(username_modal::Message::Close)]);
    assert!(is_username(
        &settings::update(Message::Username(username_modal::Message::Submit), &app),
        &UsernameAction::Submit
    ));
    assert!(is_username(
        &settings::update(Message::Username(username_modal::Message::Close), &app),
        &UsernameAction::Close
    ));
    // Enter on a draft that cannot be sent tells the store nothing.
    assert!(matches!(
        settings::update(Message::Username(username_modal::Message::Submit), &open()),
        Outcome::None
    ));
}

#[test]
fn error_line_shows_the_message() {
    let mut app = typed("new_name");
    // `fixtures/errors/profile_username_taken.json`'s message.
    let message = "This username is already taken.";
    app.profile_edit.username.as_mut().expect("open").error = Some(message.to_owned());
    let shown = texts(&app);
    assert!(shown.iter().any(|text| text == message), "{shown:?}");
    assert!(
        shown.iter().any(|text| text == CHANGE_YOUR_USERNAME),
        "{shown:?}"
    );
}

/// The identity check holding the username change, over the modal.
#[test]
fn sudo_modal_is_above() {
    let mut app = typed("new_name");
    user(&mut app, username_action(UsernameAction::Submit));
    app.admin.sudo.prompt = Some(SudoPrompt {
        request: Box::new(ApiRequest::UpdateProfile {
            patch: Box::new(UserPatch {
                username: Some("new_name".to_owned()),
                ..UserPatch::default()
            }),
            avatar: None,
            banner: None,
            sudo: None,
        }),
        methods: vec![SudoMethod::Password],
        error: None,
        attempts: 0,
    });
    let local = Local::default();
    let mut harness = Harness::new();
    let mut frame = harness.frame(flaxative_ui::view(&app, &local));
    let shown = harness.texts(&mut frame);
    let verify = flaxative_core::admin::sudo::VERIFY_ITS_YOU;
    assert!(shown.iter().any(|text| text == verify), "{shown:?}");
    assert!(
        shown.iter().any(|text| text == CHANGE_YOUR_USERNAME),
        "{shown:?}"
    );
    // The identity check is drawn after (over) the username modal.
    let placed = harness.placed(&mut frame);
    let order = |label: &str| {
        placed
            .iter()
            .position(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("{label}"))
    };
    assert!(order(CHANGE_YOUR_USERNAME) < order(verify));
    // Its backdrop takes a click meant for the username modal.
    let at = bounds_of(&placed, DESCRIPTION).center();
    let clicked = harness.click(&mut frame, at, mouse::Button::Left);
    assert!(
        !clicked
            .iter()
            .any(|message| matches!(message, UiMessage::Settings(_))),
        "{clicked:?}"
    );
}
