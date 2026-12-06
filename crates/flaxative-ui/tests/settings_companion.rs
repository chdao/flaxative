//! Desktop app → Companion apps beyond the original's switch and URL (Desktop shell plan,
//! Task 40; spec §11, §18 Q7): the "Let companion apps control your voice" switch and the
//! port warning of `DesktopStatusApiSection.tsx` (`PORT_IN_USE_DESCRIPTOR`), without a
//! window.

use flaxative_core::shell::ShellSettingChange;
use flaxative_core::shell::companion::{CONTROL_SWITCH, port_warning};
use flaxative_core::{
    App, CoreConfig, CoreEvent, LocalSettings, PersistResult, ShellAction, ShellEvent, UserAction,
};
use flaxative_ui::screens::settings::{self, Message, Outcome, companion_apps};
use iced::advanced::widget::{Operation, operation};
use iced::{Event, Point, Rectangle, Size, Vector, mouse};
use url::Url;
use uuid::Uuid;

mod headless;
use headless::Harness;

/// The port the status API listens on (`companion_apps::STATUS_ENDPOINT`).
const PORT: u16 = 21863;

/// A store with its local settings loaded (status API off, control off).
fn loaded() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "a-token".to_owned()),
        cached_ready: None,
    }));
    app
}

/// Runs a settings message through `update` and applies the action it gives.
fn act(app: &mut App, message: Message) {
    match settings::update(message, app) {
        Outcome::Action(action) => {
            app.apply(CoreEvent::User(action));
        }
        other => panic!("expected an action, got {other:?}"),
    }
}

fn texts_of(app: &App) -> Vec<String> {
    let model = companion_apps::model(app).expect("settings are loaded");
    let mut harness = Harness::new();
    let mut frame = harness.frame(companion_apps::view(&model));
    harness.texts(&mut frame)
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|text| text == wanted)
}

#[test]
fn control_switch_shown_and_emits() {
    let mut app = loaded();
    let model = companion_apps::model(&app).expect("settings are loaded");
    assert!(!model.control, "off by default (spec §18 Q7)");
    // Only while the status API is on, as the rest of the section.
    assert!(
        !has(&texts_of(&app), CONTROL_SWITCH),
        "{:?}",
        texts_of(&app)
    );

    act(&mut app, Message::StatusApiToggled(true));
    let texts = texts_of(&app);
    assert!(has(&texts, CONTROL_SWITCH), "{texts:?}");
    assert!(has(&texts, "Enable local status API"), "{texts:?}");

    // The switch sends the shell setting.
    match settings::update(Message::StatusApiControlToggled(true), &app) {
        Outcome::Action(UserAction::Shell(ShellAction::SetSetting(
            ShellSettingChange::StatusApiControl(true),
        ))) => {}
        other => panic!("expected the control setting, got {other:?}"),
    }

    // A click on the toggler at the end of the switch's row sends it too.
    let model = companion_apps::model(&app).expect("loaded");
    let mut harness = Harness::new();
    let mut frame = harness.frame(companion_apps::view(&model));
    let label = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == CONTROL_SWITCH)
        .map(|(_, bounds)| bounds)
        .expect("the control switch's label");
    let toggler = Point::new(harness.size().width - 12.0, label.center_y());
    let published = harness.click(&mut frame, toggler, mouse::Button::Left);
    assert_eq!(published, [Message::StatusApiControlToggled(true)]);

    act(&mut app, Message::StatusApiControlToggled(true));
    assert!(companion_apps::model(&app).expect("loaded").control);
    assert!(
        app.machine
            .settings
            .as_ref()
            .is_some_and(|settings| settings.shell.status_api_control)
    );
    act(&mut app, Message::StatusApiControlToggled(false));
    assert!(!companion_apps::model(&app).expect("loaded").control);
}

#[test]
fn port_warning_shown() {
    let mut app = loaded();
    let warning = port_warning(PORT);
    assert_eq!(
        warning,
        "The status API can't start because another program is using port 21863."
    );

    // Another program holds the port, but the API is off: nothing (the original shows the
    // warning only inside the enabled section).
    app.apply(CoreEvent::Shell(ShellEvent::StatusApiPortInUse(Some(PORT))));
    assert_eq!(
        companion_apps::model(&app).expect("loaded").port_warning,
        None
    );
    assert!(!has(&texts_of(&app), &warning));

    act(&mut app, Message::StatusApiToggled(true));
    assert_eq!(
        companion_apps::model(&app).expect("loaded").port_warning,
        Some(warning.clone())
    );
    let texts = texts_of(&app);
    assert!(has(&texts, &warning), "{texts:?}");
    // First in the enabled part, right under the switch it is about, as the original.
    let at = |wanted: &str| texts.iter().position(|text| text == wanted);
    assert!(at(&warning) < at("Connection URL"), "{texts:?}");
    assert!(at("Enable local status API") < at(&warning), "{texts:?}");

    // The API got its port: the warning goes.
    app.apply(CoreEvent::Shell(ShellEvent::StatusApiPortInUse(None)));
    assert_eq!(
        companion_apps::model(&app).expect("loaded").port_warning,
        None
    );
    assert!(!has(&texts_of(&app), &warning));
}

/// The whole Settings → Desktop page at the screenshot suite's 1280x720 (Desktop shell 38
/// and 40 joined): "Desktop window" first and Companion apps under it, as the original's
/// `DesktopSettingsTab.tsx`; the window cuts Companion apps off, and a wheel over the page
/// scrolls it into view, its switch, the port warning and the URL row whole.
#[test]
fn companion_apps_under_desktop_window_reached_by_scrolling() {
    let mut app = loaded();
    act(&mut app, Message::StatusApiToggled(true));
    act(&mut app, Message::StatusApiControlToggled(true));
    app.apply(CoreEvent::Shell(ShellEvent::StatusApiPortInUse(Some(PORT))));
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        flaxative_core::SettingsTab::DesktopSettings,
    ))));

    // The page's sections: Desktop window, then Companion apps.
    let panels = settings::model(&app).panels;
    let at = |wanted: fn(&settings::Panel) -> bool| panels.iter().position(wanted);
    let desktop = at(|panel| matches!(panel, settings::Panel::Desktop(_)));
    let companion = at(|panel| matches!(panel, settings::Panel::CompanionApps(_)));
    assert!(desktop.is_some(), "no Desktop window section");
    assert!(companion.is_some(), "no Companion apps section");
    assert!(desktop < companion, "Desktop window comes first");

    let warning = port_warning(PORT);
    let companion_rows = [
        "Companion apps",
        "Enable local status API",
        warning.as_str(),
        CONTROL_SWITCH,
        "Connection URL",
    ];
    let mut harness = Harness::sized(Size::new(1280.0, 720.0));
    let mut frame = harness.frame(settings::view(&app));

    // As it opens: the top of the page, Desktop window in view and above Companion apps,
    // whose switch and URL row the window cuts off.
    let (window_heading, window_shown) = shown(&mut harness, &mut frame, "Desktop window");
    let (companion_heading, _) = shown(&mut harness, &mut frame, "Companion apps");
    assert!(window_shown, "Desktop window is at the top of the page");
    assert!(
        window_heading.y < companion_heading.y,
        "{window_heading:?} {companion_heading:?}"
    );
    assert!(
        !shown(&mut harness, &mut frame, CONTROL_SWITCH).1,
        "the switch needs a scroll at 720 px"
    );
    assert!(!shown(&mut harness, &mut frame, "Connection URL").1);

    // The wheel over the page, down to its end.
    harness.event(
        &mut frame,
        Point::new(800.0, 400.0),
        &Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -1500.0 },
        }),
    );
    for wanted in companion_rows {
        let (bounds, whole) = shown(&mut harness, &mut frame, wanted);
        assert!(whole, "{wanted:?} at {bounds:?} after the scroll");
    }
    let (window_heading, window_shown) = shown(&mut harness, &mut frame, "Desktop window");
    assert!(!window_shown, "scrolled past: {window_heading:?}");
    // Still in the same order.
    assert!(window_heading.y < shown(&mut harness, &mut frame, "Companion apps").0.y);
}

/// The texts of a frame with where they show: each text's bounds moved by the scrollers it
/// sits in, and the bounds of the innermost one (the part of the window it can show in).
#[derive(Default)]
struct Shown {
    /// The translation and the bounds of the scrollers the operation is inside.
    stack: Vec<(Vector, Rectangle)>,
    /// What the last `scrollable` call reported, for the `traverse` into its content.
    entering: Option<(Vector, Rectangle)>,
    /// Each text, its bounds on screen, and the scroller's bounds it is clipped to.
    texts: Vec<Placed>,
}

/// A text of the frame: what it says, its bounds on screen, the scroller's bounds it is
/// clipped to.
type Placed = (String, Rectangle, Option<Rectangle>);

impl Operation<Vec<Placed>> for Shown {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Vec<Placed>>)) {
        match self.entering.take() {
            Some((translation, bounds)) => {
                let outer = self.stack.last().map_or(Vector::ZERO, |(outer, _)| *outer);
                self.stack.push((outer + translation, bounds));
                operate(self);
                self.stack.pop();
            }
            None => operate(self),
        }
    }

    fn scrollable(
        &mut self,
        _id: Option<&iced::widget::Id>,
        bounds: Rectangle,
        _content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn operation::Scrollable,
    ) {
        self.entering = Some((translation, bounds));
    }

    fn text(&mut self, _id: Option<&iced::widget::Id>, bounds: Rectangle, text: &str) {
        let (translation, clip) = self
            .stack
            .last()
            .map_or((Vector::ZERO, None), |(translation, clip)| {
                (*translation, Some(*clip))
            });
        self.texts
            .push((text.to_owned(), bounds - translation, clip));
    }

    fn finish(&self) -> operation::Outcome<Vec<Placed>> {
        operation::Outcome::Some(self.texts.clone())
    }
}

/// Where `wanted` shows in the frame, and whether all of it is inside the window and the
/// scroller it sits in.
fn shown<Message>(
    harness: &mut Harness,
    frame: &mut headless::Frame<'_, Message>,
    wanted: &str,
) -> (Rectangle, bool) {
    let window = Rectangle::with_size(harness.size());
    let (_, bounds, clip) = harness
        .run(frame, Shown::default())
        .expect("the texts of the frame")
        .into_iter()
        .find(|(text, _, _)| text == wanted)
        .unwrap_or_else(|| panic!("no text {wanted:?} on the page"));
    let inside = |area: Rectangle| {
        bounds.y >= area.y - 0.5
            && bounds.y + bounds.height <= area.y + area.height + 0.5
            && bounds.x >= area.x - 0.5
            && bounds.x + bounds.width <= area.x + area.width + 0.5
    };
    (bounds, inside(window) && clip.is_none_or(inside))
}
