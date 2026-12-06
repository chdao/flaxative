//! Text fields whose value is the store's (#1251): typing goes through the real shell
//! ([`TestDaemon`]) and the store answers later, as it does in the application. After each
//! message the runtime draws the view again with the snapshot it still has (the store has
//! not answered yet), then the store applies what the shell sent and publishes a new
//! snapshot, which is drawn in turn. A field must keep its cursor and its selection
//! through both frames: Settings → Profile's "About me" put each character typed at the
//! start, so "This is backwards?" came out as "?sdrawkcab si sihT".
//!
//! The fields covered are those whose every edit goes to the store and back: the
//! multi-line ones (`widgets::text_input::multiline`: "About me", the channel topic) and
//! the single-line ones (`widgets::text_input::synced`: the Profile page's display name and
//! pronouns, the channel's name), which also keep a key typed before the store has answered
//! the previous one (#1254). The widget-level guards for any future field are
//! `form_widgets.rs`'s `multiline_keeps_its_cursor_while_the_value_comes_back_late` and
//! `synced_keeps_every_key_while_the_value_comes_back_late`.

use std::sync::{Arc, Mutex};

use flaxative_core::profile_edit::ProfileDraft;
use flaxative_core::selectors::profile_edit;
use flaxative_core::voice::SoundBytes;
use flaxative_core::{App, SettingsTab, UserAction};
use flaxative_ui::UiMessage;
use flaxative_ui::app::{Services, TestDaemon};
use flaxative_ui::files::{FileError, SoundFileReader};
use flaxative_ui::screens::settings::profile;
use flaxative_ui::shell::WindowSystem;
use flaxative_video::FrameBus;
use iced::advanced::widget::Tree;
use iced::futures::future::BoxFuture;
use iced::keyboard::{self, key};
use iced::{Event, Point, Rectangle, Size, mouse};
use tokio::sync::{mpsc, watch};

mod common;
mod headless;
use common::{app_with_history, user};
use headless::Harness;

/// A window tall enough for the whole Profile page.
const TALL: Size = Size::new(1280.0, 1400.0);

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

/// The shell and its store, driven frame by frame.
struct Round {
    _turn: std::sync::MutexGuard<'static, ()>,
    daemon: TestDaemon,
    events: mpsc::Receiver<flaxative_core::ClientEvent>,
    harness: Harness,
    tree: Option<Tree>,
}

impl Round {
    /// The shell booted on `app`, its first frame drawn.
    fn new(app: App) -> Self {
        let turn = SHELL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (_snapshots, snapshots) = watch::channel(flaxative_ui::testing::solo(app.clone()));
        let (sender, events) = mpsc::channel(1024);
        let services = Services::new(Arc::new(NoFiles), FrameBus::new());
        let mut daemon = TestDaemon::boot(snapshots, sender, services, WindowSystem::Wayland);
        daemon.update(UiMessage::Snapshot(flaxative_ui::testing::solo(app)));
        let mut round = Self {
            _turn: turn,
            daemon,
            events,
            harness: Harness::sized(TALL),
            tree: None,
        };
        round.redraw();
        round.answer();
        round
    }

    /// The runtime draws the view again (the widget tree carried over).
    fn redraw(&mut self) {
        let view = flaxative_ui::app::view(self.daemon.app(), self.daemon.local());
        let frame = match self.tree.take() {
            Some(tree) => self.harness.frame_after(view, tree),
            None => self.harness.frame(view),
        };
        self.tree = Some(frame.into_tree());
    }

    /// The store takes what the shell sent and publishes its snapshot, which is drawn.
    fn answer(&mut self) {
        let mut app = (**self.daemon.app()).clone();
        while let Some(event) = self
            .events
            .try_recv()
            .ok()
            .and_then(flaxative_ui::testing::account_event)
        {
            let _effects = app.apply(event);
        }
        self.daemon
            .update(UiMessage::Snapshot(flaxative_ui::testing::solo(app)));
        self.redraw();
    }

    /// The store takes what the shell sent one event at a time, publishing a snapshot after
    /// each, and each is drawn.
    fn answer_each(&mut self) {
        while let Some(event) = self
            .events
            .try_recv()
            .ok()
            .and_then(flaxative_ui::testing::account_event)
        {
            let mut app = (**self.daemon.app()).clone();
            let _effects = app.apply(event);
            self.daemon
                .update(UiMessage::Snapshot(flaxative_ui::testing::solo(app)));
            self.redraw();
        }
    }

    /// Delivers `event` at `at`; the shell takes what the widgets published, the view is
    /// drawn with the store as it was (it has not answered yet), and nothing more.
    fn deliver(&mut self, at: Point, event: &Event) {
        let view = flaxative_ui::app::view(self.daemon.app(), self.daemon.local());
        let tree = self.tree.take().expect("a frame was drawn");
        let mut frame = self.harness.frame_after(view, tree);
        let published = self.harness.event(&mut frame, at, event);
        self.tree = Some(frame.into_tree());
        let any = !published.is_empty();
        for message in published {
            self.daemon.update(message);
        }
        if any {
            self.redraw();
        }
    }

    /// [`Self::deliver`], then the store answers.
    fn step(&mut self, at: Point, event: &Event) {
        self.deliver(at, event);
        self.answer();
    }

    fn click(&mut self, at: Point) {
        let button = mouse::Button::Left;
        self.step(at, &Event::Mouse(mouse::Event::ButtonPressed(button)));
        self.step(at, &Event::Mouse(mouse::Event::ButtonReleased(button)));
    }

    /// Types `text` one key at a time, the store answering after each key.
    fn type_text(&mut self, at: Point, text: &str) {
        for character in text.chars() {
            self.step(at, &type_char(character));
        }
    }

    /// Where `label` is drawn.
    fn bounds_of(&mut self, label: &str) -> Rectangle {
        let view = flaxative_ui::app::view(self.daemon.app(), self.daemon.local());
        let tree = self.tree.take().expect("a frame was drawn");
        let mut frame = self.harness.frame_after(view, tree);
        let placed = self.harness.placed(&mut frame);
        self.tree = Some(frame.into_tree());
        placed
            .iter()
            .find(|(text, _)| text == label)
            .map(|(_, bounds)| *bounds)
            .unwrap_or_else(|| panic!("{label:?} is drawn: {placed:?}"))
    }

    fn app(&self) -> &App {
        self.daemon.app()
    }
}

/// A key press that types `character`.
fn type_char(character: char) -> Event {
    let text = character.to_string();
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Character(text.as_str().into()),
        modified_key: keyboard::Key::Character(text.as_str().into()),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: Some(text.as_str().into()),
        repeat: false,
    })
}

/// A press of the named key `named` with `modifiers`.
fn press(named: key::Named, modifiers: keyboard::Modifiers) -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(named),
        modified_key: keyboard::Key::Named(named),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: keyboard::Location::Standard,
        modifiers,
        text: None,
        repeat: false,
    })
}

fn modifiers(modifiers: keyboard::Modifiers) -> Event {
    Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers))
}

/// Logged in, Settings → Profile open, the draft's bio `bio`.
fn on_profile(bio: &str) -> App {
    let mut app = app_with_history(Vec::new());
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    let form = app
        .profile_edit
        .form
        .as_mut()
        .expect("the tab builds the form");
    form.draft = ProfileDraft {
        bio: bio.to_owned(),
        ..form.draft.clone()
    };
    app
}

/// A point inside "About me"'s field, near its right edge on the first line: a click there
/// puts the cursor at the end of a short first line.
fn in_about_me(round: &mut Round) -> Point {
    let label = round.bounds_of(profile::ABOUT_ME);
    let under = round.bounds_of(profile::BIO_DESCRIPTION);
    let field_top = label.y + label.height + 8.0;
    assert!(field_top + 20.0 < under.y, "{label:?} {under:?}");
    Point::new(label.x + 200.0, field_top + 20.0)
}

fn bio(app: &App) -> String {
    profile_edit::page(app).bio
}

/// #1251: two characters and more typed one key at a time come back in the order typed.
#[test]
fn about_me_keeps_the_order_typed() {
    let mut round = Round::new(on_profile(""));
    let at = in_about_me(&mut round);
    round.click(at);
    round.type_text(at, "This is backwards?");
    assert_eq!(bio(round.app()), "This is backwards?");
}

/// Typing in the middle of the text: the cursor stays where the last key left it.
#[test]
fn about_me_types_in_the_middle() {
    let mut round = Round::new(on_profile("Hello world"));
    let at = in_about_me(&mut round);
    round.click(at);
    // The click put the cursor after "world"; six steps left is after "Hello".
    for _ in 0.."world".len() + 1 {
        round.step(
            at,
            &press(key::Named::ArrowLeft, keyboard::Modifiers::empty()),
        );
    }
    round.type_text(at, ",");
    round.type_text(at, " big");
    assert_eq!(bio(round.app()), "Hello, big world");
}

/// The selection survives a snapshot that changes nothing of the field (the store answers
/// for something else), and what is typed replaces it.
#[test]
fn about_me_keeps_the_selection() {
    let mut round = Round::new(on_profile("abcdef"));
    let at = in_about_me(&mut round);
    round.click(at);
    round.step(at, &modifiers(keyboard::Modifiers::SHIFT));
    for _ in 0..3 {
        round.step(
            at,
            &press(key::Named::ArrowLeft, keyboard::Modifiers::SHIFT),
        );
    }
    round.step(at, &modifiers(keyboard::Modifiers::empty()));
    // Another snapshot, the bio unchanged.
    round.answer();
    round.type_text(at, "X");
    assert_eq!(bio(round.app()), "abcX");
    round.type_text(at, "yz");
    assert_eq!(bio(round.app()), "abcXyz");
}

/// Keys typed faster than the store answers (two before its snapshot) keep their order,
/// and the store's later snapshots, which hold only the first of them, do not take the
/// second away.
#[test]
fn about_me_keys_faster_than_the_store() {
    let mut round = Round::new(on_profile(""));
    let at = in_about_me(&mut round);
    round.click(at);
    for pair in ["ab", "cd", "ef"] {
        let mut keys = pair.chars();
        let first = keys.next().expect("two keys");
        let second = keys.next().expect("two keys");
        round.deliver(at, &type_char(first));
        round.deliver(at, &type_char(second));
        round.answer_each();
    }
    round.type_text(at, "g");
    assert_eq!(bio(round.app()), "abcdefg");
}

/// A point inside the single-line field under `label` (the 20 px label, the 6 px gap, the
/// 40 px input), right of a short text: a click there puts the cursor at its end.
fn in_field_under(round: &mut Round, label: &str) -> Point {
    let bounds = round.bounds_of(label);
    Point::new(bounds.x + 200.0, bounds.y + bounds.height + 6.0 + 20.0)
}

/// Settings → Profile's display name and pronouns, single-line fields of the store's
/// draft: typed at the end, then in the middle.
#[test]
fn display_name_and_pronouns_keep_the_order_typed() {
    let mut app = on_profile("");
    let form = app.profile_edit.form.as_mut().expect("the form");
    form.draft.global_name = "Ada".to_owned();
    form.draft.pronouns = "she".to_owned();
    let mut round = Round::new(app);
    let name = in_field_under(&mut round, profile::DISPLAY_NAME);
    round.click(name);
    round.type_text(name, " Lovelace");
    for _ in 0.."Lovelace".len() {
        round.step(
            name,
            &press(key::Named::ArrowLeft, keyboard::Modifiers::empty()),
        );
    }
    round.type_text(name, "K.");
    assert_eq!(
        profile_edit::page(round.app()).global_name,
        "Ada K.Lovelace"
    );

    let pronouns = in_field_under(&mut round, profile::PRONOUNS);
    round.click(pronouns);
    round.type_text(pronouns, "/her");
    assert_eq!(profile_edit::page(round.app()).pronouns, "she/her");
}

/// #1254: two keys reach the display name before the store has answered the first (key
/// repeat, an input method committing several keys): both are kept, in the order typed,
/// whether the store then answers each edit or only the last.
#[test]
fn display_name_keys_faster_than_the_store() {
    let mut app = on_profile("");
    let form = app.profile_edit.form.as_mut().expect("the form");
    form.draft.global_name = "Charlie".to_owned();
    form.draft.pronouns = "they".to_owned();
    let mut round = Round::new(app);
    let name = in_field_under(&mut round, profile::DISPLAY_NAME);
    round.click(name);
    round.deliver(name, &type_char('a'));
    round.deliver(name, &type_char('b'));
    round.answer_each();
    assert_eq!(profile_edit::page(round.app()).global_name, "Charlieab");
    round.deliver(name, &type_char('c'));
    round.deliver(name, &type_char('d'));
    round.answer();
    round.type_text(name, "e");
    assert_eq!(profile_edit::page(round.app()).global_name, "Charlieabcde");
    // In the middle: the cursor stays where the keys left it.
    for _ in 0.."cde".len() {
        round.step(
            name,
            &press(key::Named::ArrowLeft, keyboard::Modifiers::empty()),
        );
    }
    round.deliver(name, &type_char('-'));
    round.deliver(name, &type_char('-'));
    round.answer_each();
    assert_eq!(
        profile_edit::page(round.app()).global_name,
        "Charlieab--cde"
    );

    let pronouns = in_field_under(&mut round, profile::PRONOUNS);
    round.click(pronouns);
    round.deliver(pronouns, &type_char('/'));
    round.deliver(pronouns, &type_char('x'));
    round.answer_each();
    assert_eq!(profile_edit::page(round.app()).pronouns, "they/x");
}

mod channel_topic {
    use flaxative_core::admin::AdminAction;
    use flaxative_core::admin::channel::{ChannelPage, ChannelTab};
    use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
    use flaxative_ui::screens::entity_settings::channel::{self, overview};
    use fluxer_proto::Snowflake;
    use iced::Point;
    use secrecy::SecretString;
    use url::Url;

    use super::common::{GUILD, LOGIN_OK, WELL_KNOWN, dispatch};
    use super::{Round, key, keyboard, press, type_char};

    const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");
    /// #general, whose topic is "Say hello".
    const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);

    /// Logged in as the community's owner, #general's settings open on the Overview.
    fn on_overview() -> App {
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
        app.apply(CoreEvent::User(UserAction::Admin(
            AdminAction::OpenChannelSettings {
                channel_id: GENERAL,
                tab: Some(ChannelTab::Overview),
            },
        )));
        app
    }

    fn topic(app: &App) -> String {
        let model = channel::model(app).expect("channel settings are open");
        let ChannelPage::Overview(overview) = model.page else {
            panic!("the Overview")
        };
        overview.topic.expect("a text channel has a topic")
    }

    /// The name field's label and value.
    fn name(app: &App) -> (&'static str, String) {
        let model = channel::model(app).expect("channel settings are open");
        let ChannelPage::Overview(overview) = model.page else {
            panic!("the Overview")
        };
        let name = overview
            .name
            .expect("MANAGE_CHANNELS: the name can be edited");
        (name.label, name.value)
    }

    /// #1254: the channel's name (a single-line field over the store's form) keeps two keys
    /// typed before the store answers the first.
    #[test]
    fn channel_name_keys_faster_than_the_store() {
        let mut round = Round::new(on_overview());
        let (label, value) = name(round.app());
        assert_eq!(value, "general");
        let label = round.bounds_of(label);
        let at = Point::new(label.x + 400.0, label.y + label.height + 6.0 + 20.0);
        round.click(at);
        round.deliver(at, &type_char('-'));
        round.deliver(at, &type_char('x'));
        round.answer_each();
        assert_eq!(name(round.app()).1, "general-x");
    }

    /// The channel topic (`multiline` over the store's form): typed at the end, then in
    /// the middle.
    #[test]
    fn channel_topic_keeps_the_order_typed() {
        let mut round = Round::new(on_overview());
        assert_eq!(topic(round.app()), "Say hello");
        let label = round.bounds_of(overview::TOPIC);
        let at = Point::new(label.x + 400.0, label.y + label.height + 6.0 + 20.0);
        round.click(at);
        round.type_text(at, " world");
        for _ in 0.." world".len() {
            round.step(
                at,
                &press(key::Named::ArrowLeft, keyboard::Modifiers::empty()),
            );
        }
        round.type_text(at, " there,");
        assert_eq!(topic(round.app()), "Say hello there, world");
    }
}
