//! Settings → Profile's "About me" as the rich field (Bio editor plan, Task 10; #1098 spec
//! §5.4, §5.5, §5.8, §5.10): typing becomes `BioAction::Edited` and nothing else, the counter
//! in wire units, the emoji button opening the picker for the bio over the settings, a pick
//! going in and the focus coming back, the picker closing with its page, Escape's order, the
//! "too long" alert, the popup above the field, the pictures wanted, the locked form, the
//! server's refusal, Reset, and the box after a refused edit (the store's revision).
//!
//! The store is a real one; the page's messages go through `settings::update_with` as the
//! shell sends them, the shell itself ([`TestDaemon`]) where the picker, Escape and the
//! account are its.

use std::sync::{Arc, Mutex};

use flaxative_core::chat::EmojiRef;
use flaxative_core::chat::port::AutocompleteAction;
use flaxative_core::profile_edit::bio::{BioAction, TOO_LONG_BODY, TOO_LONG_TITLE};
use flaxative_core::profile_edit::{ImageNotice, ImageSlot, ProfileAction};
use flaxative_core::selectors::profile_edit;
use flaxative_core::voice::SoundBytes;
use flaxative_core::{App, ClientEvent, CoreEvent, Effect, SettingsTab, UserAction};
use flaxative_ui::UiMessage;
use flaxative_ui::app::{Services, TestDaemon};
use flaxative_ui::files::{FileError, SoundFileReader};
use flaxative_ui::message::WindowEvent;
use flaxative_ui::screens::main::{self, expressions, media};
use flaxative_ui::screens::settings::{self, Message, Outcome, State, profile};
use flaxative_ui::shell::WindowSystem;
use flaxative_ui::widgets::rich_field;
use flaxative_video::FrameBus;
use fluxer_proto::Snowflake;
use fluxer_proto::limits::LimitConfig;
use iced::futures::future::BoxFuture;
use iced::widget::text_editor::{Action, Edit};
use iced::{Rectangle, Size, mouse};
use serde_json::json;
use tokio::sync::{mpsc, watch};

mod common;
mod headless;
use common::{GUILD, app_with_history, dispatch, user};
use headless::Harness;

/// `UserAction` has no `PartialEq`: compared as printed.
macro_rules! assert_actions {
    ($actual:expr, $expected:expr) => {{
        let actual: Vec<UserAction> = $actual.into_iter().collect();
        let expected: Vec<UserAction> = $expected.into_iter().collect();
        assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
    }};
}

/// A window tall enough for the whole page.
const TALL: Size = Size::new(1280.0, 1400.0);
/// The `profile_bio` scenario's emoji (`fixtures/profile_bio/studio_guild.json`), here in the
/// fixture's guild.
const WAVE: Snowflake = Snowflake(1_554_247_000_000_000_051);
const PARTY: Snowflake = Snowflake(1_554_247_000_000_000_052);
/// An emoji whose name no Unicode emoji's starts with, for the popup.
const BLOBFOX: Snowflake = Snowflake(1_554_247_000_000_000_053);

/// Logged in, the fixture guild with the emoji `wave`, `party` and `blobfox`, the bio limit
/// `bio_max` and (or not) global expressions, the saved bio `bio`; Settings → Profile open.
fn on_profile_with(bio: &str, bio_max: u64, global_expressions: bool) -> App {
    let mut app = app_with_history(Vec::new());
    let config: LimitConfig = serde_json::from_value(json!({ "rules": [
        { "id": "default", "limits": {
            "avatar_max_size": 10 * 1024 * 1024,
            "max_bio_length": bio_max,
            "feature_global_expressions": u8::from(global_expressions)
        } }
    ] }))
    .expect("limit document");
    app.session.limits = Some(Box::new(config));
    let frame = json!({
        "op": 0,
        "t": "GUILD_EMOJIS_UPDATE",
        "s": 2,
        "d": {
            "guild_id": GUILD.0.to_string(),
            "emojis": [
                { "id": WAVE.0.to_string(), "name": "wave", "animated": false },
                { "id": PARTY.0.to_string(), "name": "party", "animated": true },
                { "id": BLOBFOX.0.to_string(), "name": "blobfox", "animated": false }
            ]
        }
    });
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
    if !bio.is_empty() {
        let mut me = app.session.user().expect("logged in").clone();
        me.bio = Some(bio.to_owned());
        app.apply(CoreEvent::Api(flaxative_core::ApiResult::Me(Box::new(me))));
    }
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    assert!(app.profile_edit.form.is_some(), "the tab builds the form");
    app
}

fn on_profile() -> App {
    on_profile_with("", 320, true)
}

/// The screen's state following the store, as the shell keeps it after every snapshot.
fn synced(app: &App) -> State {
    let mut state = State::default();
    let _ = settings::sync(&mut state, app);
    state
}

fn send(state: &mut State, message: profile::Message, app: &App) -> Outcome {
    let message = Message::Profile(message);
    settings::apply_local(state, &message);
    settings::update_with(state, message, app)
}

fn field(message: rich_field::Message) -> profile::Message {
    profile::Message::BioField(message)
}

fn paste(text: &str) -> profile::Message {
    field(rich_field::Message::Edit(Action::Edit(Edit::Paste(
        Arc::new(text.to_owned()),
    ))))
}

fn insert(character: char) -> profile::Message {
    field(rich_field::Message::Edit(Action::Edit(Edit::Insert(
        character,
    ))))
}

/// Applies the outcome's action to the store, then the screen follows the store; the effects.
fn apply(app: &mut App, state: &mut State, outcome: Outcome) -> Vec<Effect> {
    let effects = match outcome {
        Outcome::Action(action) => app.apply(CoreEvent::User(action)),
        Outcome::None => Vec::new(),
        other => panic!("an action: {other:?}"),
    };
    let _ = settings::sync(state, app);
    effects
}

/// The page's message `message`, applied to the store as the shell would.
fn step(app: &mut App, state: &mut State, message: profile::Message) -> Vec<Effect> {
    let outcome = send(state, message, app);
    apply(app, state, outcome)
}

fn any_request(effects: &[Effect]) -> bool {
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::Api { .. }))
}

fn placed(app: &App, state: &State) -> Vec<(String, Rectangle)> {
    let media = media::State::default();
    let mut harness = Harness::sized(TALL);
    let mut frame = harness.frame(settings::view_local(app, state, &media));
    harness.placed(&mut frame)
}

fn texts(app: &App, state: &State) -> Vec<String> {
    placed(app, state)
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

fn bounds_of(placed: &[(String, Rectangle)], label: &str) -> Rectangle {
    placed
        .iter()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("{label:?} is drawn: {placed:?}"))
}

/// The bounds of the one container `id` of the page.
fn container(app: &App, state: &State, id: &'static str) -> Rectangle {
    let media = media::State::default();
    let mut harness = Harness::sized(TALL);
    let mut frame = harness.frame(settings::view_local(app, state, &media));
    let found = harness.containers(&mut frame, id);
    assert_eq!(found.len(), 1, "one {id}: {found:?}");
    found[0]
}

/// What a click at `at` on the page sends.
fn click_at(app: &App, state: &State, at: iced::Point) -> Vec<Message> {
    let media = media::State::default();
    let mut harness = Harness::sized(TALL);
    let mut frame = harness.frame(settings::view_local(app, state, &media));
    harness.click(&mut frame, at, mouse::Button::Left)
}

fn draft_bio(app: &App) -> String {
    profile_edit::page(app).bio
}

#[test]
fn typing_sends_bio_edited_and_nothing_else() {
    let mut app = on_profile();
    let mut state = synced(&app);
    let outcome = send(&mut state, insert('a'), &app);
    assert!(
        matches!(
            &outcome,
            Outcome::Action(UserAction::Profile(ProfileAction::Bio(BioAction::Edited {
                text,
                cursor: 1,
            }))) if text == "a"
        ),
        "{outcome:?}"
    );
    assert!(!any_request(&apply(&mut app, &mut state, outcome)));
    // Lines, as the plain field took them: nothing goes out before Save.
    let effects = step(&mut app, &mut state, paste("\nLine two"));
    assert!(!any_request(&effects));
    assert_eq!(draft_bio(&app), "a\nLine two");
    assert_eq!(state.profile.bio.text(), "a\nLine two");
    assert!(profile_edit::bar(&app).is_some(), "the form is dirty");
}

#[test]
fn counter_counts_wire_units() {
    // One letter and one astral character: 3 UTF-16 units of the 320.
    let mut app = on_profile();
    let mut state = synced(&app);
    step(&mut app, &mut state, paste("a\u{1F600}"));
    let shown = texts(&app, &state);
    assert!(shown.iter().any(|text| text == "317"), "{shown:?}");
    // A custom emoji by name counts as its wire form, `<:wave:…>` (26 units), not `:wave:`.
    let mut app = on_profile_with(&format!("<:wave:{}>", WAVE.0), 320, true);
    let state = synced(&app);
    assert_eq!(state.profile.bio.text(), ":wave:");
    let wire = format!("<:wave:{}>", WAVE.0).encode_utf16().count();
    let left = (320 - wire).to_string();
    let shown = texts(&app, &state);
    assert!(shown.contains(&left), "{left}: {shown:?}");
    // Its tooltip says so.
    let model = profile::bio_model(&app);
    assert_eq!(
        rich_field::counter_tooltip(&model),
        format!("{left} characters left")
    );
    app.apply(CoreEvent::User(UserAction::CloseSettings));
}

/// The store refuses a character past the limit (or cuts a paste); the box shows the store's
/// text, not what was typed, even though that text is one it showed before (the store's
/// revision, not its echo rule).
#[test]
fn typing_past_the_limit_leaves_the_cut_text_in_the_box() {
    let mut app = on_profile_with("", 5, true);
    let mut state = synced(&app);
    step(&mut app, &mut state, paste("abcde"));
    assert_eq!(state.profile.bio.text(), "abcde");
    step(&mut app, &mut state, insert('f'));
    assert_eq!(draft_bio(&app), "abcde", "the store refused it");
    assert_eq!(
        state.profile.bio.text(),
        "abcde",
        "the box shows the store's text"
    );
    // A paste past the limit is cut to what fits.
    step(&mut app, &mut state, paste("xyz"));
    assert_eq!(draft_bio(&app), "abcde");
    assert_eq!(state.profile.bio.text(), "abcde");
    // Deleting still works after the refusals.
    step(
        &mut app,
        &mut state,
        field(rich_field::Message::Edit(Action::Edit(Edit::Backspace))),
    );
    assert_eq!(draft_bio(&app), "abcd");
    assert_eq!(state.profile.bio.text(), "abcd");
}

#[test]
fn emoji_button_opens_the_picker_for_the_bio() {
    let app = on_profile();
    let state = synced(&app);
    let button = container(&app, &state, rich_field::EMOJI_BUTTON_ID);
    let clicked = click_at(&app, &state, button.center());
    assert_eq!(clicked.len(), 1, "{clicked:?}");
    let Message::Profile(profile::Message::BioField(rich_field::Message::EmojiButton(bounds))) =
        clicked[0].clone()
    else {
        panic!("the emoji button's bounds: {clicked:?}");
    };
    assert_eq!(bounds, button);
    let mut state = state;
    let outcome = send(
        &mut state,
        field(rich_field::Message::EmojiButton(bounds)),
        &app,
    );
    assert!(
        matches!(outcome, Outcome::BioPicker(at) if at == button),
        "{outcome:?}"
    );
    // The shell opens the pick-one mode for the bio: the emoji tab alone.
    let mut shell = Shell::new(app);
    shell.open_picker(button);
    assert_eq!(
        shell.daemon.local().expressions.pick_owner(),
        Some(expressions::PickOwner::Bio)
    );
    assert_eq!(
        shell.daemon.local().expressions.offered(shell.daemon.app()),
        vec![expressions::Tab::Emojis]
    );
    assert!(
        shell.daemon.local().settings.profile.bio_picker,
        "the button is lit"
    );
    assert!(expressions::shown(
        shell.daemon.app(),
        &shell.daemon.local().expressions
    ));
}

/// The first emoji of the bio's picker that may be picked: its cell and what it is.
fn first_pickable(local: &flaxative_ui::Local, app: &App) -> ((usize, usize), EmojiRef) {
    let model = expressions::emoji_model(app, &local.expressions);
    model
        .sections
        .iter()
        .enumerate()
        .find_map(|(section, cells)| {
            cells
                .items
                .iter()
                .position(|cell| !cell.locked)
                .map(|item| ((section, item), cells.items[item].emoji.clone()))
        })
        .expect("an emoji that may be picked")
}

fn pick(local: &mut flaxative_ui::Local, app: &App, at: (usize, usize)) -> Vec<UserAction> {
    main::update(
        local,
        main::Message::Expressions(expressions::Message::Emoji(
            expressions::emoji_grid::Message::Pick(at.0, at.1),
        )),
        app,
    )
}

#[test]
fn a_pick_inserts_and_returns_focus() {
    let app = on_profile();
    let mut local = flaxative_ui::Local::default();
    let _ = settings::sync(&mut local.settings, &app);
    local
        .expressions
        .open_pick_one(expressions::PickOwner::Bio, Rectangle::default(), &app);
    let (at, emoji) = first_pickable(&local, &app);
    let actions = pick(&mut local, &app, at);
    assert_actions!(
        actions.clone(),
        [UserAction::Profile(ProfileAction::Bio(BioAction::Emoji(
            emoji.clone()
        )))]
    );
    assert!(!local.expressions.is_open(), "the picker closed");
    assert!(
        local.settings.profile.take_bio_focus(),
        "the bio takes the focus back"
    );
    assert!(!local.settings.profile.take_bio_focus(), "once");
    // Applied, the emoji is in the box at the cursor.
    let mut app = app;
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    let _ = settings::sync(&mut local.settings, &app);
    let expected = match &emoji {
        EmojiRef::Unicode(surrogates) => surrogates.clone(),
        EmojiRef::Custom { name, .. } => format!(":{name}:"),
    };
    assert_eq!(local.settings.profile.bio.text(), expected);
}

#[test]
fn shift_pick_keeps_the_picker() {
    let app = on_profile();
    let mut local = flaxative_ui::Local::default();
    let _ = settings::sync(&mut local.settings, &app);
    local
        .expressions
        .open_pick_one(expressions::PickOwner::Bio, Rectangle::default(), &app);
    let _ = main::update(
        &mut local,
        main::Message::Expressions(expressions::Message::Modifiers(
            iced::keyboard::Modifiers::SHIFT,
        )),
        &app,
    );
    let (at, emoji) = first_pickable(&local, &app);
    let actions = pick(&mut local, &app, at);
    assert_actions!(
        actions,
        [UserAction::Profile(ProfileAction::Bio(BioAction::Emoji(
            emoji
        )))]
    );
    assert_eq!(
        local.expressions.pick_owner(),
        Some(expressions::PickOwner::Bio),
        "Shift keeps it open"
    );
    assert!(
        !local.settings.profile.take_bio_focus(),
        "the picker has it"
    );
}

#[test]
fn too_long_alert_texts_and_dismissal() {
    let mut app = on_profile();
    app.profile_edit.bio.too_long = true;
    let mut state = synced(&app);
    let placed = placed(&app, &state);
    for line in [TOO_LONG_TITLE, TOO_LONG_BODY, profile::CLOSE] {
        assert!(placed.iter().any(|(text, _)| text == line), "{line}");
    }
    let clicked = click_at(&app, &state, bounds_of(&placed, profile::CLOSE).center());
    assert_eq!(
        clicked,
        [Message::Profile(profile::Message::BioTooLongDismissed)]
    );
    let outcome = send(&mut state, profile::Message::BioTooLongDismissed, &app);
    assert!(
        matches!(
            outcome,
            Outcome::Action(UserAction::Profile(ProfileAction::Bio(
                BioAction::DismissTooLong
            )))
        ),
        "{outcome:?}"
    );
    apply(&mut app, &mut state, outcome);
    assert!(!app.profile_edit.bio.too_long);
    let shown = texts(&app, &state);
    assert!(
        !shown.iter().any(|text| text == TOO_LONG_TITLE),
        "{shown:?}"
    );
}

/// A pick that does not fit raises the alert over the page and changes nothing.
#[test]
fn a_pick_that_does_not_fit_raises_the_alert() {
    let mut app = on_profile_with("", 10, true);
    let mut state = synced(&app);
    step(&mut app, &mut state, paste("abcdefgh"));
    let wave = EmojiRef::Custom {
        id: WAVE,
        name: "wave".to_owned(),
        animated: false,
    };
    app.apply(CoreEvent::User(UserAction::Profile(ProfileAction::Bio(
        BioAction::Emoji(wave),
    ))));
    let _ = settings::sync(&mut state, &app);
    assert_eq!(draft_bio(&app), "abcdefgh");
    assert_eq!(state.profile.bio.text(), "abcdefgh");
    let shown = texts(&app, &state);
    assert!(shown.iter().any(|text| text == TOO_LONG_TITLE), "{shown:?}");
}

/// `:blobf` typed opens the popup: it floats above the field's box, as wide as the box, its
/// lower edge `composer::POPUP_OFFSET` above it.
#[test]
fn the_popup_is_above_the_field_with_its_width() {
    let mut app = on_profile();
    let mut state = synced(&app);
    step(&mut app, &mut state, paste("hi :blobf"));
    let model = profile::bio_model(&app);
    assert!(model.autocomplete.is_some(), "the popup shows");
    let media = media::State::default();
    let mut harness = Harness::sized(TALL);
    let mut frame = harness.frame(settings::view_local(&app, &state, &media));
    let wrapper = {
        let found = harness.containers(&mut frame, rich_field::WRAPPER_ID);
        assert_eq!(found.len(), 1, "{found:?}");
        found[0]
    };
    let popup = harness
        .overlay_containers(&mut frame, rich_field::POPUP_ID)
        .expect("the popup floats");
    assert_eq!(popup.len(), 1, "{popup:?}");
    let popup = popup[0];
    let near = |a: f32, b: f32| (a - b).abs() < 0.51;
    assert!(near(popup.x, wrapper.x), "{popup:?} {wrapper:?}");
    assert!(near(popup.width, wrapper.width), "{popup:?} {wrapper:?}");
    assert!(
        near(
            popup.y + popup.height,
            wrapper.y - main::composer::POPUP_OFFSET
        ),
        "{popup:?} {wrapper:?}"
    );
    assert!(popup.height > 0.0);
    // Its rows are the emoji's names.
    let floating = harness.overlay(&mut frame).expect("the popup floats");
    assert!(
        floating.iter().any(|(text, _)| text.contains("blobfox")),
        "{floating:?}"
    );
}

/// The popup's custom emoji and the open picker's cells are in what the window asks the
/// image cache for while the settings show.
#[test]
fn picker_and_popup_pictures_are_wanted() {
    let mut app = on_profile();
    let mut state = synced(&app);
    step(&mut app, &mut state, paste(":blobf"));
    let popup = profile::bio_wanted(&app);
    assert!(
        popup
            .iter()
            .any(|url| url.path().contains(&BLOBFOX.0.to_string())),
        "{popup:?}"
    );
    let mut local = flaxative_ui::Local {
        settings: state,
        ..Default::default()
    };
    local
        .expressions
        .open_pick_one(expressions::PickOwner::Bio, Rectangle::default(), &app);
    let model = main::model_with(&app, &local.member_list);
    let (still, _) = main::media::wanted(&model, &app, &local);
    for url in &popup {
        assert!(still.contains(url), "{url}");
    }
    let cells = expressions::wanted(&app, &local.expressions);
    assert!(!cells.is_empty(), "the picker's cells");
    for url in &cells {
        assert!(still.contains(url), "{url}");
    }
    // Off the tab (the store keeps a dirty form's tab; set here as if it had left), the
    // popup's are not.
    app.ui.settings = Some(SettingsTab::Accounts);
    assert!(profile::bio_wanted(&app).is_empty());
}

#[test]
fn locked_form_disables_the_field() {
    let mut app = on_profile();
    let mut me = app.session.user().expect("logged in").clone();
    me.account_tier = Some("unclaimed".to_owned());
    me.verification_need = Some("password".to_owned());
    app.session.username_sign_in = false;
    app.apply(CoreEvent::Api(flaxative_core::ApiResult::Me(Box::new(me))));
    let model = profile::bio_model(&app);
    assert!(model.disabled, "a locked form");
    let mut state = synced(&app);
    assert!(matches!(send(&mut state, insert('a'), &app), Outcome::None));
    // The emoji button is inert.
    let button = container(&app, &state, rich_field::EMOJI_BUTTON_ID);
    assert!(click_at(&app, &state, button.center()).is_empty());
    // The counter still shows.
    let shown = texts(&app, &state);
    assert!(shown.iter().any(|text| text == "320"), "{shown:?}");
}

#[test]
fn the_bio_error_shows_under_the_field() {
    let mut app = on_profile();
    app.profile_edit.errors.bio = Some("Bio has a banned word.".to_owned());
    let state = synced(&app);
    let placed = placed(&app, &state);
    let wrapper = container(&app, &state, rich_field::WRAPPER_ID);
    let error = bounds_of(&placed, "Bio has a banned word.");
    assert!(
        error.y >= wrapper.y + wrapper.height,
        "{error:?} {wrapper:?}"
    );
    assert!(error.y < bounds_of(&placed, profile::BIO_DESCRIPTION).y);
    assert!(profile::bio_model(&app).error.is_some());
}

/// After Reset the box shows the saved bio again, its tokens by name.
#[test]
fn reset_refills_the_field() {
    let saved = format!("Hi <@{}> <:wave:{}>", common::ADA, WAVE.0);
    let mut app = on_profile_with(&saved, 320, true);
    let mut state = synced(&app);
    let filled = state.profile.bio.text();
    assert!(
        filled.starts_with("Hi @") && filled.ends_with(" :wave:"),
        "{filled}"
    );
    step(&mut app, &mut state, paste(" more"));
    assert_ne!(draft_bio(&app), saved);
    app.apply(CoreEvent::User(UserAction::Profile(ProfileAction::Reset)));
    let _ = settings::sync(&mut state, &app);
    assert_eq!(draft_bio(&app), saved);
    assert_eq!(state.profile.bio.text(), filled);
}

/// The row stays where it was, between "Accent color" and the "Badges" section.
#[test]
fn the_row_is_where_the_plain_field_was() {
    let app = on_profile();
    let state = synced(&app);
    let placed = placed(&app, &state);
    let y = |label: &str| bounds_of(&placed, label).y;
    assert!(y(profile::ACCENT_COLOR_DESCRIPTION) < y(profile::ABOUT_ME));
    assert!(y(profile::ABOUT_ME) < y(profile::BIO_DESCRIPTION));
    let wrapper = container(&app, &state, rich_field::WRAPPER_ID);
    assert!(wrapper.y > y(profile::ABOUT_ME) && wrapper.y < y(profile::BIO_DESCRIPTION));
    // The placeholder is the model's: the long one of the original.
    assert_eq!(
        profile::bio_model(&app).placeholder,
        profile_edit::BIO_PLACEHOLDER
    );
}

/// No text typed reaches the page's messages and outcomes as printed.
#[test]
fn debug_hides_the_bio() {
    const MARK: &str = "SECRETMARK";
    for message in [paste(MARK), insert('S')] {
        let printed = format!("{:?}", Message::Profile(message));
        assert!(
            !printed.contains(MARK) && !printed.contains("'S'"),
            "{printed}"
        );
    }
    let app = on_profile();
    let mut state = synced(&app);
    let outcome = send(&mut state, paste(MARK), &app);
    let printed = format!("{outcome:?}");
    assert!(!printed.contains(MARK), "{printed}");
}

// ---- The shell: the picker over the settings, its closing, Escape ----------------------------

/// The shell publishes its theme process-wide: the tests that boot a shell take turns.
static SHELL: Mutex<()> = Mutex::new(());

struct NoFiles;

impl SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> BoxFuture<'static, Result<SoundBytes, FileError>> {
        Box::pin(async { Err(FileError::Unsupported) })
    }
}

/// The shell on a store, which answers when told to.
struct Shell {
    _turn: std::sync::MutexGuard<'static, ()>,
    daemon: TestDaemon,
    events: mpsc::Receiver<ClientEvent>,
}

impl Shell {
    fn new(app: App) -> Self {
        let turn = SHELL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (_snapshots, snapshots) = watch::channel(flaxative_ui::testing::solo(app.clone()));
        let (sender, events) = mpsc::channel(1024);
        let services = Services::new(Arc::new(NoFiles), FrameBus::new());
        let mut daemon = TestDaemon::boot(snapshots, sender, services, WindowSystem::Wayland);
        daemon.update(UiMessage::Snapshot(flaxative_ui::testing::solo(app)));
        let mut shell = Self {
            _turn: turn,
            daemon,
            events,
        };
        shell.answer();
        shell
    }

    /// What the shell sent the store since the last call.
    fn sent(&mut self) -> Vec<CoreEvent> {
        let mut sent = Vec::new();
        while let Some(event) = self
            .events
            .try_recv()
            .ok()
            .and_then(flaxative_ui::testing::account_event)
        {
            sent.push(event);
        }
        sent
    }

    /// The store takes what the shell sent and publishes its snapshot.
    fn answer(&mut self) {
        let sent = self.sent();
        self.change(|app| {
            for event in sent {
                let _ = app.apply(event);
            }
        });
    }

    /// The store changes by `change` and publishes its snapshot.
    fn change(&mut self, change: impl FnOnce(&mut App)) {
        let mut app = (**self.daemon.app()).clone();
        change(&mut app);
        self.daemon
            .update(UiMessage::Snapshot(flaxative_ui::testing::solo(app)));
    }

    fn open_picker(&mut self, anchor: Rectangle) {
        self.daemon
            .update(UiMessage::Settings(Message::Profile(field(
                rich_field::Message::EmojiButton(anchor),
            ))));
    }

    fn picker_open(&self) -> bool {
        self.daemon.local().expressions.pick_owner() == Some(expressions::PickOwner::Bio)
    }

    fn escape(&mut self) -> Vec<UserAction> {
        self.daemon.update(UiMessage::Window(WindowEvent::Escape));
        actions(self.sent())
    }
}

fn bio_action(action: BioAction) -> UserAction {
    UserAction::Profile(ProfileAction::Bio(action))
}

/// The user actions among `events`.
fn actions(events: Vec<CoreEvent>) -> Vec<UserAction> {
    events
        .into_iter()
        .filter_map(|event| match event {
            CoreEvent::User(action) => Some(action),
            _ => None,
        })
        .collect()
}

#[test]
fn bio_picker_closes_with_its_page() {
    let anchor = Rectangle::new(iced::Point::new(700.0, 900.0), Size::new(32.0, 32.0));
    // Another tab.
    let mut shell = Shell::new(on_profile());
    shell.open_picker(anchor);
    assert!(shell.picker_open());
    shell.change(|app| user(app, UserAction::OpenSettings(Some(SettingsTab::Accounts))));
    assert!(!shell.picker_open(), "a tab switch closes it");
    drop(shell);
    // The settings closed.
    let mut shell = Shell::new(on_profile());
    shell.open_picker(anchor);
    shell.change(|app| user(app, UserAction::CloseSettings));
    assert!(!shell.picker_open(), "closing the settings closes it");
    drop(shell);
    // A logout.
    let mut shell = Shell::new(on_profile());
    shell.open_picker(anchor);
    shell.change(|app| user(app, UserAction::Logout));
    assert!(!shell.picker_open(), "a logout closes it");
    drop(shell);
    // Another account in front, on its own Profile tab.
    let mut shell = Shell::new(on_profile());
    shell.open_picker(anchor);
    let mut other = common::second_world_app();
    user(
        &mut other,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    let first = (**shell.daemon.app()).clone();
    shell
        .daemon
        .update(UiMessage::Snapshot(Arc::new(common::client_with(
            vec![first, other],
            1,
        ))));
    assert_ne!(shell.daemon.shown(), flaxative_core::AccountKey::FIRST);
    assert!(!shell.picker_open(), "an account switch closes it");
}

/// Choosing another profile in "Profile type" closes the bio's picker: the field it was
/// opened for is another one (Bio editor plan Task 12; spec §5.11).
#[test]
fn a_scope_change_closes_the_bio_picker() {
    use flaxative_core::profile_edit::community::ProfileScope;
    let anchor = Rectangle::new(iced::Point::new(700.0, 900.0), Size::new(32.0, 32.0));
    let select = |scope| UserAction::Profile(ProfileAction::SelectScope(scope));
    let mut shell = Shell::new(on_profile());
    shell.open_picker(anchor);
    assert!(shell.picker_open());
    // A snapshot that leaves the scope alone keeps it.
    shell.change(|_| {});
    assert!(shell.picker_open(), "the same scope keeps it");
    shell.change(|app| user(app, select(ProfileScope::Community(GUILD))));
    assert_eq!(
        shell.daemon.app().profile_edit.scope,
        ProfileScope::Community(GUILD)
    );
    assert!(!shell.picker_open(), "the community's bio is another field");
}

/// Escape on the profile page: the bio's popup, then its picker, then "About me is too
/// long", then the source picker (the page's own steps), then the refused-picture alert, and
/// only then the settings.
#[test]
fn escape_order_on_the_profile_page() {
    let mut app = on_profile();
    app.apply(CoreEvent::User(bio_action(BioAction::Edited {
        text: ":wa".to_owned(),
        cursor: 3,
    })));
    app.profile_edit.bio.too_long = true;
    app.profile_edit.notice = Some(ImageNotice::AnimatedAvatarNotAllowed);
    assert!(profile::bio_popup_open(&app));
    let mut shell = Shell::new(app);
    shell.open_picker(Rectangle::new(
        iced::Point::new(700.0, 900.0),
        Size::new(32.0, 32.0),
    ));
    shell.daemon.local_mut().settings.profile.source = Some(ImageSlot::Avatar);
    assert!(shell.picker_open());
    // The popup.
    let sent = shell.escape();
    assert_actions!(
        sent.clone(),
        [bio_action(BioAction::Autocomplete(
            AutocompleteAction::Dismiss
        ))]
    );
    assert!(shell.picker_open(), "the picker stays");
    shell.change(|app| {
        for action in sent {
            let _ = app.apply(CoreEvent::User(action));
        }
    });
    assert!(!profile::bio_popup_open(shell.daemon.app()));
    // The picker.
    assert!(shell.escape().is_empty());
    assert!(!shell.picker_open());
    // The alert.
    let sent = shell.escape();
    assert_actions!(sent.clone(), [bio_action(BioAction::DismissTooLong)]);
    shell.change(|app| {
        for action in sent {
            let _ = app.apply(CoreEvent::User(action));
        }
    });
    // The page's own step.
    assert!(shell.escape().is_empty());
    assert!(shell.daemon.local().settings.profile.source.is_none());
    // The refused-picture alert.
    assert_actions!(
        shell.escape(),
        [UserAction::Profile(ProfileAction::DismissNotice)]
    );
    shell.change(|app| app.profile_edit.notice = None);
    // The settings.
    assert_actions!(shell.escape(), [UserAction::CloseSettings]);
}

/// Escape in the bio's box with no popup open is the window's: it reaches the settings.
#[test]
fn escape_in_the_field_without_a_popup_is_the_windows() {
    let mut shell = Shell::new(on_profile());
    shell
        .daemon
        .update(UiMessage::Settings(Message::Profile(field(
            rich_field::Message::Key(flaxative_ui::widgets::composer::Key::Escape),
        ))));
    let sent = actions(shell.sent());
    assert_actions!(sent, [UserAction::CloseSettings]);
}
