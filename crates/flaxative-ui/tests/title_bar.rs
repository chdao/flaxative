//! The client's title bar (#1500): what the shell asks of the window for each of the bar's
//! buttons and gestures, whose title bar the window gets (the setting, the desktop's
//! default), the setting applied to the open window, the Appearance row, what the bar shows
//! (the arrows of the channel history, the build, where the window is, the update and inbox
//! buttons) and where the header's update and inbox buttons go under each title bar, and the
//! bar drawn by the software renderer: its colour in every theme, the content below it, the
//! close button under the pointer, nothing in fullscreen, narrow windows. The pure parts
//! (gestures, resize zones, the buttons, how the parts fit) are the widget's unit tests
//! (`widgets::title_bar`).

use std::sync::Arc;

use flaxative_core::persist::PersistResult;
use flaxative_core::settings::{LocalChange, SettingsAction};
use flaxative_core::shell::{ShellAction, WindowRequest};
use flaxative_core::voice::SoundBytes;
use flaxative_core::{App, CoreConfig, CoreEvent, LocalSettings, SettingsTab, UserAction};
use flaxative_ui::app::{Services, TestDaemon};
use flaxative_ui::files::{FileError, SoundFileReader};
use flaxative_ui::screens::settings::{self, Message, Outcome, Panel, appearance};
use flaxative_ui::shell::{LifecycleEvent, WindowOp, WindowSystem};
use flaxative_ui::testing::Offscreen;
use flaxative_ui::theme::{Theme, ThemeId, palette};
use flaxative_ui::widgets::title_bar::{
    self, Bar, BarModel, Chrome, Edge, HEIGHT, Place, PlaceKind,
};
use flaxative_ui::{Element, UiMessage};
use flaxative_video::FrameBus;
use iced::futures::future::BoxFuture;
use iced::widget::{container, space};
use iced::{Color, Fill, Point, Size, mouse, window};
use image::RgbaImage;
use tokio::sync::{mpsc, watch};
use url::Url;
use uuid::Uuid;

mod common;
mod headless;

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

/// A store with its settings loaded, "Use the system title bar" as `chosen`.
fn loaded(chosen: Option<bool>) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.test").expect("instance URL"),
    ));
    let mut settings = LocalSettings::new(Uuid::nil(), "token".to_owned());
    settings.appearance.system_title_bar = chosen;
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    app
}

struct Booted {
    daemon: TestDaemon,
    events: mpsc::Receiver<flaxative_core::ClientEvent>,
    _snapshots: watch::Sender<Arc<flaxative_core::ClientSnapshot>>,
}

fn boot(app: App, tiling: bool) -> Booted {
    let (snapshots_tx, snapshots) = watch::channel(flaxative_ui::testing::solo(app));
    let (events_tx, events) = mpsc::channel(64);
    let services = Services::new(Arc::new(NoFiles), FrameBus::new());
    let daemon = TestDaemon::boot_on(
        snapshots,
        events_tx,
        services,
        WindowSystem::Wayland,
        tiling,
    );
    Booted {
        daemon,
        events,
        _snapshots: snapshots_tx,
    }
}

/// The booted daemon's first window, opened as `id`; the operations so far are dropped.
fn open(booted: &mut Booted) -> window::Id {
    let ops = booted.daemon.take_ops();
    assert!(matches!(ops.first(), Some(WindowOp::Open(_))), "{ops:?}");
    let id = window::Id::unique();
    booted
        .daemon
        .update(UiMessage::WindowLifecycle(LifecycleEvent::Window(
            id,
            window::Event::Opened {
                position: None,
                size: Size::new(1280.0, 720.0),
            },
        )));
    booted.daemon.take_ops();
    id
}

fn bar(message: title_bar::Message) -> UiMessage {
    UiMessage::TitleBar(message)
}

/// The window requests the shell reported to the store, in order.
fn reported(events: &mut mpsc::Receiver<flaxative_core::ClientEvent>) -> Vec<WindowRequest> {
    let mut requests = Vec::new();
    while let Some(event) = events
        .try_recv()
        .ok()
        .and_then(flaxative_ui::testing::account_event)
    {
        if let CoreEvent::User(UserAction::Shell(ShellAction::Window(request))) = event {
            requests.push(request);
        }
    }
    requests
}

// --- The window --------------------------------------------------------------------------

#[test]
fn the_buttons_ask_the_window() {
    let mut booted = boot(loaded(None), false);
    let id = open(&mut booted);
    let daemon = &mut booted.daemon;
    daemon.update(bar(title_bar::Message::Minimize));
    assert_eq!(daemon.take_ops(), vec![WindowOp::Minimize(id)]);
    daemon.update(bar(title_bar::Message::ToggleMaximize));
    assert_eq!(daemon.take_ops(), vec![WindowOp::ToggleMaximize(id)]);
    // Close is the system's close request: the store's rules decide (no tray here: quit).
    reported(&mut booted.events);
    daemon.update(bar(title_bar::Message::Close));
    assert_eq!(
        daemon.take_ops(),
        vec![WindowOp::Report(WindowRequest::CloseRequested)]
    );
    assert_eq!(
        reported(&mut booted.events),
        vec![WindowRequest::CloseRequested]
    );
}

#[test]
fn the_bar_moves_maximises_and_opens_the_menu() {
    let mut booted = boot(loaded(None), false);
    let id = open(&mut booted);
    let daemon = &mut booted.daemon;
    // A press that moves: the system's move, once.
    daemon.update(bar(title_bar::Message::Moved(Point::new(200.0, 12.0))));
    daemon.update(bar(title_bar::Message::Pressed));
    assert_eq!(daemon.take_ops(), vec![]);
    daemon.update(bar(title_bar::Message::Moved(Point::new(220.0, 12.0))));
    assert_eq!(daemon.take_ops(), vec![WindowOp::Drag(id)]);
    daemon.update(bar(title_bar::Message::Moved(Point::new(260.0, 12.0))));
    assert_eq!(daemon.take_ops(), vec![]);
    // A double click (the shell's clock: two presses right after one another).
    daemon.update(bar(title_bar::Message::Pressed));
    daemon.update(bar(title_bar::Message::Released));
    daemon.update(bar(title_bar::Message::Pressed));
    assert_eq!(daemon.take_ops(), vec![WindowOp::ToggleMaximize(id)]);
    daemon.update(bar(title_bar::Message::Released));
    // The window menu.
    daemon.update(bar(title_bar::Message::RightPressed));
    assert_eq!(daemon.take_ops(), vec![WindowOp::ShowSystemMenu(id)]);
    // The resize band.
    daemon.update(bar(title_bar::Message::Resize(Edge::SouthEast)));
    assert_eq!(
        daemon.take_ops(),
        vec![WindowOp::DragResize(id, Edge::SouthEast)]
    );
}

#[test]
fn nothing_is_asked_without_a_window() {
    let mut booted = boot(loaded(None), false);
    booted.daemon.take_ops();
    booted.daemon.update(bar(title_bar::Message::Minimize));
    booted.daemon.update(bar(title_bar::Message::Close));
    assert_eq!(booted.daemon.take_ops(), vec![]);
}

#[test]
fn the_chrome_follows_maximise_and_fullscreen() {
    let mut booted = boot(loaded(None), false);
    let id = open(&mut booted);
    assert_eq!(
        booted.daemon.chrome(),
        Chrome {
            system_title_bar: false,
            maximized: false,
            fullscreen: false,
            // `Services::round_corners` is off by default: square, opaque corners.
            transparent: false,
            zoom: 100,
        }
    );
    booted
        .daemon
        .update(UiMessage::WindowLifecycle(LifecycleEvent::State {
            id,
            maximized: true,
            minimized: Some(false),
        }));
    let chrome = booted.daemon.chrome();
    assert!(chrome.maximized && chrome.bar() && !chrome.edges());
    booted.daemon.local_mut().call.fullscreen = true;
    let chrome = booted.daemon.chrome();
    assert!(chrome.fullscreen && !chrome.bar());
}

#[test]
fn whose_title_bar_the_window_opens_with() {
    // Not chosen: the client's, unless the desktop tiles.
    for (chosen, tiling, system) in [
        (None, false, false),
        (None, true, true),
        (Some(false), true, false),
        (Some(true), false, true),
    ] {
        let booted = boot(loaded(chosen), tiling);
        assert_eq!(
            booted.daemon.chrome().system_title_bar,
            system,
            "{chosen:?}, tiling {tiling}"
        );
        assert_eq!(booted.daemon.chrome().bar(), !system);
    }
    // Without its settings loaded, a store is as one that never chose.
    assert!(flaxative_ui::app::system_title_bar(
        &App::new(CoreConfig::new(
            Url::parse("https://fluxer.test").expect("URL")
        )),
        true
    ));
}

#[test]
fn the_window_is_created_with_the_chosen_decorations() {
    let placement = flaxative_core::shell::WindowPlacement {
        size: (1280, 720),
        position: None,
        maximized: false,
    };
    let settings = flaxative_ui::app::placement_settings(placement, 1.0);
    assert!(flaxative_ui::app::dressed(settings.clone(), true, false).decorations);
    let undecorated = flaxative_ui::app::dressed(settings.clone(), false, false);
    assert!(!undecorated.decorations);
    assert!(!undecorated.transparent, "opaque unless asked");
    // Transparent for the rounded corners (never on Windows, whose window stays opaque and
    // asks Windows 11 for its rounded corners and the system's shadow instead).
    let rounded = flaxative_ui::app::dressed(settings.clone(), false, true);
    assert_eq!(rounded.transparent, !cfg!(windows));
    #[cfg(windows)]
    {
        assert!(rounded.platform_specific.undecorated_shadow);
        assert_eq!(
            rounded.platform_specific.corner_preference,
            iced::window::settings::platform::CornerPreference::Round
        );
    }
    // Nothing else changes.
    assert_eq!(undecorated.size, settings.size);
    assert_eq!(undecorated.min_size, settings.min_size);
    assert_eq!(undecorated.maximized, settings.maximized);
    assert!(!undecorated.exit_on_close_request);
    #[cfg(target_os = "linux")]
    assert_eq!(
        undecorated.platform_specific.application_id,
        settings.platform_specific.application_id
    );
}

#[test]
fn the_setting_applies_to_the_open_window() {
    let mut booted = boot(loaded(None), false);
    let id = open(&mut booted);
    let with = |chosen: Option<bool>| flaxative_ui::testing::solo(loaded(chosen));
    // Chosen on: the window's decorations are turned on, once, and the bar goes.
    booted.daemon.update(UiMessage::Snapshot(with(Some(true))));
    assert_eq!(
        booted.daemon.take_ops(),
        vec![WindowOp::ToggleDecorations(id)]
    );
    assert!(!booted.daemon.chrome().bar());
    booted.daemon.update(UiMessage::Snapshot(with(Some(true))));
    assert_eq!(booted.daemon.take_ops(), vec![]);
    // And off again.
    booted.daemon.update(UiMessage::Snapshot(with(Some(false))));
    assert_eq!(
        booted.daemon.take_ops(),
        vec![WindowOp::ToggleDecorations(id)]
    );
    assert!(booted.daemon.chrome().bar());
}

// --- The rounded corners -----------------------------------------------------------------

/// [`boot`] on a desktop that shows a transparent window's alpha
/// (`Services::round_corners`).
fn boot_round(app: App) -> Booted {
    let (snapshots_tx, snapshots) = watch::channel(flaxative_ui::testing::solo(app));
    let (events_tx, events) = mpsc::channel(64);
    let mut services = Services::new(Arc::new(NoFiles), FrameBus::new());
    services.round_corners = true;
    let daemon = TestDaemon::boot_on(snapshots, events_tx, services, WindowSystem::Wayland, false);
    Booted {
        daemon,
        events,
        _snapshots: snapshots_tx,
    }
}

#[test]
fn a_window_opens_transparent_only_for_rounded_corners() {
    use flaxative_ui::app::opens_transparent;
    // Never on Windows: Windows 11 rounds the opaque window itself.
    assert_eq!(
        opens_transparent(true, false),
        !cfg!(windows),
        "the client's bar, a compositing desktop"
    );
    assert!(
        !opens_transparent(true, true),
        "the system's bar: opaque, as before"
    );
    assert!(
        !opens_transparent(false, false),
        "a desktop that would show black corners"
    );
    assert!(!opens_transparent(false, true));
}

#[test]
#[cfg_attr(
    windows,
    ignore = "a transparent window's corners: Windows rounds the opaque window"
)]
fn the_corners_are_rounded_while_the_window_floats_under_the_clients_bar() {
    let mut booted = boot_round(loaded(None));
    let id = open(&mut booted);
    let chrome = booted.daemon.chrome();
    assert!(chrome.transparent && chrome.rounded(), "{chrome:?}");
    // Maximised: square.
    let state = |maximized| {
        UiMessage::WindowLifecycle(LifecycleEvent::State {
            id,
            maximized,
            minimized: Some(false),
        })
    };
    booted.daemon.update(state(true));
    assert!(!booted.daemon.chrome().rounded());
    booted.daemon.update(state(false));
    assert!(booted.daemon.chrome().rounded());
    // Fullscreen (the call's): square.
    booted.daemon.local_mut().call.fullscreen = true;
    assert!(!booted.daemon.chrome().rounded());
    booted.daemon.local_mut().call.fullscreen = false;
    // The system's bar turned on live: its frame, square; off again: rounded again, the
    // window was opened transparent.
    let with = |chosen: Option<bool>| flaxative_ui::testing::solo(loaded(chosen));
    booted.daemon.update(UiMessage::Snapshot(with(Some(true))));
    assert!(!booted.daemon.chrome().rounded());
    booted.daemon.update(UiMessage::Snapshot(with(Some(false))));
    assert!(booted.daemon.chrome().rounded());
}

#[test]
#[cfg_attr(
    windows,
    ignore = "a transparent window's corners: Windows rounds the opaque window"
)]
fn a_window_opened_under_the_systems_bar_stays_square_until_it_opens_again() {
    let mut booted = boot_round(loaded(Some(true)));
    let id = open(&mut booted);
    assert!(!booted.daemon.chrome().transparent, "opaque, as before");
    // The client's bar chosen live: the bar is drawn, the corners stay square (the surface's
    // transparency is chosen when the window is created).
    let with = |chosen: Option<bool>| flaxative_ui::testing::solo(loaded(chosen));
    booted.daemon.update(UiMessage::Snapshot(with(Some(false))));
    booted.daemon.take_ops();
    let chrome = booted.daemon.chrome();
    assert!(chrome.bar() && !chrome.rounded(), "{chrome:?}");
    // Closed to the tray and shown again (Wayland re-creates the window): transparent now.
    booted.daemon.update(UiMessage::WindowCommand(
        flaxative_core::WindowCommand::Hide,
    ));
    assert!(booted.daemon.take_ops().contains(&WindowOp::Close(id)));
    booted
        .daemon
        .update(UiMessage::WindowLifecycle(LifecycleEvent::Window(
            id,
            window::Event::Closed,
        )));
    booted.daemon.update(UiMessage::WindowCommand(
        flaxative_core::WindowCommand::Show,
    ));
    assert!(matches!(
        booted.daemon.take_ops().first(),
        Some(WindowOp::Open(_))
    ));
    let chrome = booted.daemon.chrome();
    assert!(chrome.transparent && chrome.rounded(), "{chrome:?}");
}

#[test]
fn without_the_desktops_alpha_the_corners_stay_square() {
    let mut booted = boot(loaded(None), false);
    open(&mut booted);
    let chrome = booted.daemon.chrome();
    assert!(
        chrome.bar() && chrome.edges() && !chrome.rounded(),
        "{chrome:?}"
    );
}

// --- Settings → Appearance → Window --------------------------------------------------------

fn window_panel(app: &App) -> Option<appearance::AppearancePanel> {
    settings::model(app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::Appearance(panel @ appearance::AppearancePanel::Window { .. }) => Some(panel),
            _ => None,
        })
}

#[test]
fn appearance_ends_with_the_window_section() {
    let mut app = common::app_with_history_in_zone(0, Vec::new());
    common::user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    // Not chosen: what the desktop decides.
    title_bar::set_tiling_desktop(false);
    assert_eq!(
        window_panel(&app),
        Some(appearance::AppearancePanel::Window {
            system_title_bar: false
        })
    );
    title_bar::set_tiling_desktop(true);
    assert_eq!(
        window_panel(&app),
        Some(appearance::AppearancePanel::Window {
            system_title_bar: true
        })
    );
    // The switch writes this machine's choice, which the page then shows.
    let Outcome::Action(action) = settings::update(
        Message::Appearance(appearance::Message::SystemTitleBar(false)),
        &app,
    ) else {
        panic!("the switch writes the setting");
    };
    assert!(
        matches!(
            action,
            UserAction::Settings(SettingsAction::Local(LocalChange::SystemTitleBar(false)))
        ),
        "{action:?}"
    );
    common::user(&mut app, action);
    assert_eq!(
        window_panel(&app),
        Some(appearance::AppearancePanel::Window {
            system_title_bar: false
        })
    );
    title_bar::set_tiling_desktop(false);
    // The last section of the page.
    assert!(matches!(
        settings::model(&app).panels.last(),
        Some(Panel::Appearance(
            appearance::AppearancePanel::Window { .. }
        ))
    ));
    // Found by the settings search, by its label and by what people call it.
    for query in ["system title bar", "decorations", "native title bar"] {
        let found = settings::search::index(&app).into_iter().any(|item| {
            item.tab == SettingsTab::Appearance
                && item.label == appearance::USE_SYSTEM_TITLE_BAR
                && {
                    let query = flaxative_core::settings_search::fold(query);
                    let words: Vec<&str> = query.split(' ').collect();
                    flaxative_core::settings_search::score(&item, &words) > 0
                }
        });
        assert!(found, "{query}");
    }
}

// --- What the bar shows ----------------------------------------------------------------------

const NIGHTLY: &str = "Flaxative 2026.1127.532";

fn model_of(app: &App) -> BarModel {
    flaxative_ui::app::bar_model(app, &flaxative_ui::Local::default(), NIGHTLY, "")
}

#[test]
fn the_centre_names_where_the_window_is() {
    let mut app = common::app_with_history(Vec::new());
    // A community: its name and icon.
    let guild_name = app.guilds.by_id[&common::GUILD].guild.name.clone();
    assert_eq!(
        model_of(&app).place,
        Some(Place {
            name: guild_name.clone(),
            kind: PlaceKind::Community(common::GUILD),
        })
    );
    // The settings over it: what the window shows behind.
    common::user(&mut app, UserAction::OpenSettings(None));
    assert_eq!(
        model_of(&app).place.map(|place| place.kind),
        Some(PlaceKind::Community(common::GUILD))
    );
    common::user(&mut app, UserAction::CloseSettings);
    // A DM: the other person's name, as the DM list has it.
    common::user(&mut app, UserAction::SelectGuild(None));
    common::user(&mut app, UserAction::SelectChannel(common::DM_ADA));
    let name = flaxative_core::selectors::dm_row(&app, common::DM_ADA)
        .expect("the DM")
        .name;
    assert_eq!(
        model_of(&app).place,
        Some(Place {
            name,
            kind: PlaceKind::Dm(common::DM_ADA),
        })
    );
    // The friends page: the home, "Direct Messages" as the rail's home item.
    let mut home = common::app_with_history(Vec::new());
    common::user(&mut home, UserAction::SelectGuild(None));
    let place = model_of(&home).place.expect("a place");
    assert_eq!(place.kind, PlaceKind::Home);
    assert_eq!(place.name, "Direct Messages");
    // Logged out: the build alone.
    let out = model_of(&loaded(None));
    assert_eq!(out.place, None);
    assert_eq!(out.history, None);
    assert_eq!(out.inbox, None);
    assert_eq!(out.product, NIGHTLY);
}

#[test]
fn the_arrows_follow_the_channel_history() {
    let mut app = common::app_with_history(Vec::new());
    // One channel seen: nowhere to go.
    assert_eq!(model_of(&app).history, Some((false, false)));
    common::user(&mut app, UserAction::SelectChannel(common::HANGOUT));
    assert_eq!(model_of(&app).history, Some((true, false)));
    common::user(
        &mut app,
        UserAction::Navigate(flaxative_core::NavAction::History(
            flaxative_core::Dir::Previous,
        )),
    );
    assert_eq!(app.ui.selected_channel, Some(common::GENERAL));
    assert_eq!(model_of(&app).history, Some((false, true)));
    // The keys do nothing in the settings: neither do the arrows.
    common::user(&mut app, UserAction::OpenSettings(None));
    assert_eq!(model_of(&app).history, Some((false, false)));
}

#[test]
fn the_arrows_and_the_mouse_buttons_walk_the_history() {
    use flaxative_core::{Dir, NavAction};
    let mut booted = boot(loaded(None), false);
    open(&mut booted);
    let navigated = |events: &mut mpsc::Receiver<flaxative_core::ClientEvent>| {
        let mut found = Vec::new();
        while let Some(event) = events
            .try_recv()
            .ok()
            .and_then(flaxative_ui::testing::account_event)
        {
            if let CoreEvent::User(UserAction::Navigate(action)) = event {
                found.push(action);
            }
        }
        found
    };
    booted.daemon.update(bar(title_bar::Message::Back));
    booted.daemon.update(bar(title_bar::Message::Forward));
    assert_eq!(
        navigated(&mut booted.events),
        [
            NavAction::History(Dir::Previous),
            NavAction::History(Dir::Next)
        ]
    );
    assert_eq!(
        booted.daemon.take_ops(),
        vec![],
        "nothing asked of the window"
    );
    // The mouse's back and forward buttons are Alt+← and Alt+→.
    use flaxative_ui::keybinds::{Chord, Key, mouse_chord};
    assert_eq!(
        mouse_chord(mouse::Button::Back),
        Some(Chord::new(Key::Left).alt())
    );
    assert_eq!(
        mouse_chord(mouse::Button::Forward),
        Some(Chord::new(Key::Right).alt())
    );
    assert_eq!(mouse_chord(mouse::Button::Middle), None);
    let routed = flaxative_ui::app::window_event(
        iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Back)),
        iced::event::Status::Ignored,
        window::Id::unique(),
    );
    assert!(
        matches!(
            routed,
            Some(UiMessage::Window(flaxative_ui::WindowEvent::Chord { chord, .. }))
                if chord == Chord::new(Key::Left).alt()
        ),
        "{routed:?}"
    );
}

#[test]
fn the_inbox_and_update_buttons_do_what_the_headers_do() {
    let mut booted = boot(loaded(None), false);
    open(&mut booted);
    booted.daemon.update(bar(title_bar::Message::Inbox));
    booted.daemon.update(bar(title_bar::Message::Update));
    let mut actions = Vec::new();
    while let Some(event) = booted
        .events
        .try_recv()
        .ok()
        .and_then(flaxative_ui::testing::account_event)
    {
        if let CoreEvent::User(action) = event {
            actions.push(action);
        }
    }
    // Logged out the inbox has nothing to open; the update button's click goes as from the
    // header.
    assert!(
        actions.iter().any(|action| matches!(
            action,
            UserAction::Update(flaxative_core::update::UpdateAction::ButtonClicked)
        )),
        "{actions:?}"
    );
}

#[test]
fn the_build_is_named_as_the_window_title_names_it() {
    use flaxative_ui::app::{product_named, product_title};
    // A nightly, a Preview build and a development build.
    assert_eq!(
        product_named("Flaxative", "2026.1127.532"),
        "Flaxative 2026.1127.532"
    );
    assert_eq!(
        product_named("Flaxative Preview", "2026.1127.532"),
        "Flaxative Preview 2026.1127.532"
    );
    assert_eq!(
        product_named("Flaxative", "dev 5817ae6c0d1e"),
        "Flaxative dev 5817ae6c0d1e"
    );
    assert_eq!(product_title(""), flaxative_ui::app::TITLE);
    // The window title ends with the same.
    let app = loaded(None);
    assert_eq!(
        flaxative_ui::app::window_title(&app, "2026.1127.532"),
        product_title("2026.1127.532")
    );
    // The shell's bar carries the build it was handed, and its `--debug-info` line.
    let (snapshots_tx, snapshots) = watch::channel(flaxative_ui::testing::solo(loaded(None)));
    let (events_tx, _events) = mpsc::channel(64);
    let mut services = Services::new(Arc::new(NoFiles), FrameBus::new());
    services.version = "2026.1127.532".to_owned();
    services.version_line = "flaxative 0.1.0 (git 0123456789ab), nightly 2026.1127.532".to_owned();
    let daemon = TestDaemon::boot_on(snapshots, events_tx, services, WindowSystem::Wayland, false);
    let mut harness = headless::Harness::sized(Size::new(1280.0, 720.0));
    let mut frame = harness.frame(daemon.view_window());
    let texts = harness.texts(&mut frame);
    assert!(texts.contains(&product_title("2026.1127.532")), "{texts:?}");
    drop(snapshots_tx);
}

// --- The header's buttons under each title bar ---------------------------------------------

/// The centre of the header tool `n` places from the right (0: the inbox, 1: the update
/// button while there is one), `top` below the window's top.
fn header_tool(width: f32, n: f32, top: f32) -> Point {
    Point::new(
        width - 16.0 - 16.0 - n * (32.0 + 16.0),
        top + flaxative_ui::theme::DARK.layout.header_height / 2.0,
    )
}

fn clicked(daemon: &TestDaemon, at: Point) -> Vec<String> {
    let mut harness = headless::Harness::sized(Size::new(1280.0, 720.0));
    let mut frame = harness.frame(daemon.view_window());
    harness
        .click(&mut frame, at, mouse::Button::Left)
        .into_iter()
        .map(|message| format!("{message:?}"))
        .collect()
}

#[test]
fn the_inbox_is_the_bars_under_the_client_bar_and_the_headers_under_the_systems() {
    let inbox = format!(
        "{:?}",
        UiMessage::Main(flaxative_ui::screens::main::Message::ToggleInbox)
    );
    let bar_inbox = format!("{:?}", bar(title_bar::Message::Inbox));
    // The client's bar: the inbox is in the bar, the header has none.
    let app = common::app_with_history(Vec::new());
    let client = boot(app.clone(), false);
    assert!(client.daemon.chrome().bar());
    let right = 1280.0 - title_bar::inbox_right() - 16.0;
    assert_eq!(
        clicked(&client.daemon, Point::new(right, 16.0)),
        [bar_inbox]
    );
    let published = clicked(&client.daemon, header_tool(1280.0, 0.0, HEIGHT));
    assert!(!published.contains(&inbox), "{published:?}");
    // The system's bar (a tiling desktop): the header keeps its inbox, as before.
    let system = boot(app, true);
    assert!(!system.daemon.chrome().bar());
    assert_eq!(
        clicked(&system.daemon, header_tool(1280.0, 0.0, 0.0)),
        [inbox]
    );
    // The suite's drawing (`view`): the header as under the system's bar.
    let mut harness = headless::Harness::sized(Size::new(1280.0, 720.0));
    let mut frame = harness.frame(client.daemon.view());
    let published: Vec<String> = harness
        .click(
            &mut frame,
            header_tool(1280.0, 0.0, 0.0),
            mouse::Button::Left,
        )
        .into_iter()
        .map(|message| format!("{message:?}"))
        .collect();
    assert_eq!(
        published,
        [format!(
            "{:?}",
            UiMessage::Main(flaxative_ui::screens::main::Message::ToggleInbox)
        )]
    );
}

// --- Drawn ---------------------------------------------------------------------------------

/// A content colour no theme has.
const CONTENT: Color = Color::from_rgb8(0xff, 0x00, 0xff);

fn content<'a>() -> Element<'a, UiMessage> {
    container(space())
        .width(Fill)
        .height(Fill)
        .style(|_: &Theme| container::Style {
            background: Some(CONTENT.into()),
            ..container::Style::default()
        })
        .into()
}

fn rgb(color: Color) -> [u8; 3] {
    let [r, g, b, _] = color.into_rgba8();
    [r, g, b]
}

fn pixel(image: &RgbaImage, x: u32, y: u32) -> [u8; 3] {
    let [r, g, b, _] = image.get_pixel(x, y).0;
    [r, g, b]
}

fn close_to(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 2)
}

const SIZE: (u32, u32) = (640, 200);
const NORMAL: Chrome = Chrome {
    system_title_bar: false,
    maximized: false,
    fullscreen: false,
    transparent: false,
    zoom: 100,
};

/// A bar with the build, the arrows (`back`, `forward`), a community at the centre, the inbox
/// and, when `update`, the update button.
fn full_model(back: bool, forward: bool, update: bool) -> BarModel {
    BarModel {
        history: Some((back, forward)),
        hints: false,
        product: NIGHTLY.to_owned(),
        version_line: String::new(),
        place: Some(Place {
            name: "Forked".to_owned(),
            kind: PlaceKind::Community(common::GUILD),
        }),
        update: update.then(|| {
            (
                flaxative_core::selectors::UpdateButtonModel {
                    icon: flaxative_core::selectors::UpdateIcon::Download,
                    tooltip: "Update available".to_owned(),
                    enabled: true,
                    progress: None,
                },
                flaxative_ui::screens::main::update_button::Spin::default(),
            )
        }),
        inbox: Some(title_bar::Inbox::default()),
    }
}

fn draw_with(
    renderer: &mut Offscreen,
    chrome: Chrome,
    model: BarModel,
    cursor: Option<Point>,
) -> RgbaImage {
    let view = title_bar::chrome(content(), chrome, Bar::plain(model), UiMessage::TitleBar);
    match cursor {
        Some(point) => renderer.render_at(view, SIZE, mouse::Cursor::Available(point)),
        None => renderer.render(view, SIZE),
    }
}

fn draw(renderer: &mut Offscreen, chrome: Chrome, cursor: Option<Point>) -> RgbaImage {
    draw_with(renderer, chrome, BarModel::default(), cursor)
}

#[test]
fn the_bar_is_the_darkest_surface_in_every_theme_and_the_content_starts_below_it() {
    #[expect(clippy::cast_possible_truncation, reason = "the bar is 32 px")]
    let height = HEIGHT as u32;
    assert_eq!(height, 32);
    for id in ThemeId::ALL {
        let theme = Theme::new(id, 1.0);
        let mut renderer = Offscreen::tiny_skia().with_theme(theme);
        let image = draw_with(
            &mut renderer,
            NORMAL,
            BarModel {
                product: NIGHTLY.to_owned(),
                ..BarModel::default()
            },
            None,
        );
        let surface = rgb(palette::title_bar(&theme));
        let colors = theme.colors();
        // Darker than the channel list (`--background-secondary`), or as dark in Coal, whose
        // surfaces are all black.
        let luma = |[r, g, b]: [u8; 3]| u32::from(r) + u32::from(g) + u32::from(b);
        assert!(
            luma(surface) <= luma(rgb(colors.background_secondary)),
            "{id:?}"
        );
        let expected = if id == ThemeId::Light {
            colors.background_tertiary
        } else {
            colors.background_primary
        };
        assert_eq!(surface, rgb(expected), "{id:?}");
        // The empty part of the bar, right of the build's name, top to bottom.
        for y in [0, height / 2, height - 1] {
            assert!(
                close_to(pixel(&image, 300, y), surface),
                "{id:?}: bar at y {y}: {:?}",
                pixel(&image, 300, y)
            );
        }
        // The buttons at rest have no surface of their own: their corners are the bar's.
        assert!(close_to(pixel(&image, SIZE.0 - 3, 2), surface), "{id:?}");
        assert!(
            close_to(pixel(&image, SIZE.0 - 46 * 3 + 2, 2), surface),
            "{id:?}"
        );
        // The content from the bar's bottom edge down.
        for y in [height, height + 1, SIZE.1 - 1] {
            assert_eq!(
                pixel(&image, 300, y),
                rgb(CONTENT),
                "{id:?}: content at y {y}"
            );
        }
        // The build's name is drawn at the left.
        let name = (8..120).any(|x| (8..24).any(|y| !close_to(pixel(&image, x, y), surface)));
        assert!(name, "{id:?}: no build name");
        // Each glyph is drawn in its button's middle.
        for button in 0..3 {
            let middle = SIZE.0 - 46 * 3 + 46 * button + 23;
            let glyph = (middle - 8..middle + 8)
                .any(|x| (8..24).any(|y| !close_to(pixel(&image, x, y), surface)));
            assert!(glyph, "{id:?}: no glyph in button {button}");
        }
        // The separator left of the window buttons, in `--border-color` over the bar.
        let separator = SIZE.0 - 46 * 3 - 8 - 1;
        assert!(
            !close_to(pixel(&image, separator, height / 2), surface),
            "{id:?}: no separator"
        );
        assert!(close_to(pixel(&image, separator, 2), surface), "{id:?}");
    }
}

#[test]
fn the_close_button_turns_the_danger_colour_under_the_pointer() {
    let theme = Theme::DARK;
    let mut renderer = Offscreen::tiny_skia().with_theme(theme);
    // The middle of the close button (left of the corner's resize reach).
    let image = draw(
        &mut renderer,
        NORMAL,
        Some(Point::new(SIZE.0 as f32 - 30.0, 18.0)),
    );
    let danger = rgb(theme.colors().button_danger_fill);
    // The button's surface, away from its glyph.
    assert!(
        close_to(pixel(&image, SIZE.0 - 44, 28), danger),
        "{:?}",
        pixel(&image, SIZE.0 - 44, 28)
    );
    // Its glyph in white: a pixel of the middle is light.
    let middle = SIZE.0 - 23;
    let white = (middle - 8..middle + 8)
        .any(|x| (8..24).any(|y| pixel(&image, x, y).iter().all(|c| *c > 200)));
    assert!(white, "the glyph is white on the danger colour");
    // The other buttons stay as they are.
    assert!(close_to(
        pixel(&image, SIZE.0 - 46 * 2 + 2, 28),
        rgb(palette::title_bar(&theme))
    ));
    // Over the maximise button: a light surface, not the danger colour.
    let image = draw(
        &mut renderer,
        NORMAL,
        Some(Point::new(SIZE.0 as f32 - 69.0, 18.0)),
    );
    let hovered = pixel(&image, SIZE.0 - 46 * 2 + 2, 28);
    assert!(
        !close_to(hovered, rgb(palette::title_bar(&theme))),
        "{hovered:?}"
    );
    assert!(!close_to(hovered, danger), "{hovered:?}");
}

#[test]
fn fullscreen_and_the_system_title_bar_draw_no_bar() {
    let mut renderer = Offscreen::tiny_skia().with_theme(Theme::DARK);
    for chrome in [
        Chrome {
            fullscreen: true,
            ..NORMAL
        },
        Chrome {
            system_title_bar: true,
            ..NORMAL
        },
    ] {
        let image = draw(&mut renderer, chrome, None);
        assert_eq!(pixel(&image, 300, 0), rgb(CONTENT), "{chrome:?}");
        assert_eq!(pixel(&image, SIZE.0 - 3, 2), rgb(CONTENT), "{chrome:?}");
    }
}

#[test]
fn presses_reach_the_buttons_the_bar_and_the_band() {
    use iced::Event;
    use iced::mouse::{Button, Event as MouseEvent};

    let mut renderer = Offscreen::tiny_skia().with_theme(Theme::DARK);
    let press = Event::Mouse(MouseEvent::ButtonPressed(Button::Left));
    let release = Event::Mouse(MouseEvent::ButtonReleased(Button::Left));
    let mut click_with = |chrome: Chrome, model: &BarModel, at: Point| {
        let view = || {
            title_bar::chrome(
                content(),
                chrome,
                Bar::plain(model.clone()),
                UiMessage::TitleBar,
            )
        };
        let mut published = renderer.event(view(), SIZE, at, &press);
        published.extend(renderer.event(view(), SIZE, at, &release));
        published
            .into_iter()
            .filter_map(|message| match message {
                UiMessage::TitleBar(message) => Some(message),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let plain = BarModel::default();
    let mut click = |chrome: Chrome, at: Point| click_with(chrome, &plain, at);
    let right = SIZE.0 as f32;
    // The buttons, left to right (a button publishes on release).
    assert!(
        click(NORMAL, Point::new(right - 46.0 * 2.5, 16.0)).contains(&title_bar::Message::Minimize)
    );
    assert!(
        click(NORMAL, Point::new(right - 46.0 * 1.5, 16.0))
            .contains(&title_bar::Message::ToggleMaximize)
    );
    assert!(click(NORMAL, Point::new(right - 23.0, 16.0)).contains(&title_bar::Message::Close));
    // The bar's empty part.
    let on_bar = click(NORMAL, Point::new(300.0, 16.0));
    assert!(on_bar.contains(&title_bar::Message::Pressed), "{on_bar:?}");
    // The band, over the bar at the top and over the content elsewhere.
    assert_eq!(
        click(NORMAL, Point::new(300.0, 2.0)),
        vec![title_bar::Message::Resize(Edge::North)]
    );
    assert_eq!(
        click(NORMAL, Point::new(right - 1.0, SIZE.1 as f32 - 1.0)),
        vec![title_bar::Message::Resize(Edge::SouthEast)]
    );
    assert_eq!(
        click(NORMAL, Point::new(2.0, 100.0)),
        vec![title_bar::Message::Resize(Edge::West)]
    );
    // Maximised, the top edge is the bar's: no resize.
    let maximized = Chrome {
        maximized: true,
        ..NORMAL
    };
    let pressed = click(maximized, Point::new(300.0, 2.0));
    assert!(
        pressed.contains(&title_bar::Message::Pressed),
        "{pressed:?}"
    );
    assert!(click(maximized, Point::new(2.0, 100.0)).is_empty());

    // The full bar: the arrows, the update and inbox buttons, and the centre title, which is
    // part of the drag area.
    let full = full_model(true, false, true);
    let arrow = |n: f32| Point::new(8.0 + 16.0 + n * (32.0 + 4.0), 16.0);
    let back = click_with(NORMAL, &full, arrow(0.0));
    assert_eq!(back, vec![title_bar::Message::Back], "{back:?}");
    // The forward arrow leads nowhere: inert, and no drag either.
    assert!(click_with(NORMAL, &full, arrow(1.0)).is_empty());
    let forward = click_with(NORMAL, &full_model(false, true, true), arrow(1.0));
    assert_eq!(forward, vec![title_bar::Message::Forward]);
    let inbox_x = right - title_bar::inbox_right() - 16.0;
    assert_eq!(
        click_with(NORMAL, &full, Point::new(inbox_x, 16.0)),
        vec![title_bar::Message::Inbox]
    );
    assert_eq!(
        click_with(NORMAL, &full, Point::new(inbox_x - 32.0 - 4.0, 16.0)),
        vec![title_bar::Message::Update]
    );
    let centre = click_with(NORMAL, &full, Point::new(right / 2.0, 16.0));
    assert!(centre.contains(&title_bar::Message::Pressed), "{centre:?}");
}

#[test]
fn the_window_view_puts_the_client_under_the_bar() {
    let booted = boot(loaded(None), false);
    let theme = booted.daemon.theme();
    let mut renderer = Offscreen::tiny_skia().with_theme(theme);
    let image = renderer.render(booted.daemon.view_window(), (1280, 720));
    let surface = rgb(palette::title_bar(&theme));
    assert!(
        close_to(pixel(&image, 640, 16), surface),
        "{:?}",
        pixel(&image, 640, 16)
    );
    // The client as `view` draws it, 32 px lower: its first row is the bar's last + 1.
    let client = renderer.render(booted.daemon.view(), (1280, 720 - 32));
    assert_eq!(pixel(&image, 640, 32), pixel(&client, 640, 0));
    assert_eq!(pixel(&image, 640, 400), pixel(&client, 640, 368));
}

// --- Laid out ------------------------------------------------------------------------------

/// The texts of the bar `model` in a window `width` wide, with their places.
fn bar_texts(model: BarModel, width: f32) -> Vec<(String, iced::Rectangle)> {
    let mut harness = headless::Harness::sized(Size::new(width, 600.0));
    let view = title_bar::chrome(content(), NORMAL, Bar::plain(model), UiMessage::TitleBar);
    let mut frame = harness.frame(view);
    harness.placed(&mut frame)
}

fn right_part_starts(width: f32, model: &BarModel) -> f32 {
    let actions = usize::from(model.update.is_some()) + usize::from(model.inbox.is_some());
    width - title_bar::right_width(actions)
}

#[test]
fn the_centre_is_centred_in_the_window_and_the_build_at_the_left() {
    let model = full_model(true, true, true);
    let texts = bar_texts(model, 1280.0);
    let at = |label: &str| {
        texts
            .iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("{label:?} in {texts:?}"))
            .1
    };
    let name = at("Forked");
    // The icon and the name together are centred: the name's centre is right of the
    // window's by half the icon and its gap.
    let block_centre = name.center_x() - (title_bar::PLACE_ICON + title_bar::PLACE_GAP) / 2.0;
    assert!((block_centre - 640.0).abs() <= 1.0, "{name:?}");
    // The build after the arrows.
    let build = at(NIGHTLY);
    assert!(build.x >= 8.0 + 2.0 * 32.0 + 4.0, "{build:?}");
    assert!(build.x + build.width < name.x);
}

#[test]
fn a_long_name_is_cut_and_never_runs_under_the_buttons() {
    let mut model = full_model(true, true, true);
    let long = "A community with a very long name that goes on and on and on and on, and on again";
    model.place = Some(Place {
        name: long.to_owned(),
        kind: PlaceKind::Community(common::GUILD),
    });
    for width in [900.0, 640.0] {
        let texts = bar_texts(model.clone(), width);
        let (name, bounds) = texts
            .iter()
            .find(|(text, _)| text.starts_with("A community"))
            .unwrap_or_else(|| panic!("the name in {texts:?}"));
        assert!(name.ends_with('\u{2026}'), "{name:?}");
        assert!(
            bounds.x + bounds.width <= right_part_starts(width, &model),
            "{width}: {bounds:?}"
        );
        // The version gave way first.
        assert!(
            !texts.iter().any(|(text, _)| text == NIGHTLY),
            "{width}: {texts:?}"
        );
    }
}

#[test]
fn narrow_windows_drop_the_version_then_the_centre_but_never_the_buttons() {
    let model = full_model(true, true, true);
    // Wide: everything.
    let texts = bar_texts(model.clone(), 1280.0);
    assert!(texts.iter().any(|(text, _)| text == NIGHTLY));
    assert!(texts.iter().any(|(text, _)| text == "Forked"));
    // At the window's minimum width (480): neither, and the buttons still answer.
    let texts = bar_texts(model.clone(), 480.0);
    assert!(!texts.iter().any(|(text, _)| text == NIGHTLY), "{texts:?}");
    assert!(
        !texts.iter().any(|(text, _)| text.starts_with("Fork")),
        "{texts:?}"
    );
    let mut harness = headless::Harness::sized(Size::new(480.0, 600.0));
    let view = || {
        title_bar::chrome(
            content(),
            NORMAL,
            Bar::plain(model.clone()),
            UiMessage::TitleBar,
        )
    };
    for (x, message) in [
        (480.0 - 23.0, title_bar::Message::Close),
        (
            480.0 - title_bar::inbox_right() - 16.0,
            title_bar::Message::Inbox,
        ),
        (
            480.0 - title_bar::inbox_right() - 32.0 - 4.0 - 16.0,
            title_bar::Message::Update,
        ),
        (8.0 + 16.0, title_bar::Message::Back),
        (8.0 + 16.0 + 36.0, title_bar::Message::Forward),
    ] {
        let mut frame = harness.frame(view());
        let published = harness.click(&mut frame, Point::new(x, 16.0), mouse::Button::Left);
        assert!(
            published
                .iter()
                .any(|published| matches!(published, UiMessage::TitleBar(m) if *m == message)),
            "{message:?} at {x}: {published:?}"
        );
    }
    // In between, the version goes before the name does.
    let width = (480..1280)
        .map(|width| width as f32)
        .find(|width| {
            bar_texts(model.clone(), *width)
                .iter()
                .any(|(text, _)| text == NIGHTLY)
        })
        .expect("a width with the version");
    assert!(width > 480.0);
    let texts = bar_texts(model.clone(), width - 1.0);
    assert!(!texts.iter().any(|(text, _)| text == NIGHTLY));
    assert!(
        texts.iter().any(|(text, _)| text == "Forked"),
        "the whole name stays where only the version went: {texts:?}"
    );
}

#[test]
fn first_frame_is_reported_once() {
    // `--time-startup` (#96): the window tells the runtime when it draws its first frame,
    // once.
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (snapshots_tx, snapshots) = watch::channel(flaxative_ui::testing::solo(loaded(None)));
    let (events_tx, _events) = mpsc::channel(64);
    let mut services = Services::new(Arc::new(NoFiles), FrameBus::new());
    services.first_frame = Some(Box::new({
        let calls = Arc::clone(&calls);
        move || {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }));
    let daemon = TestDaemon::boot(snapshots, events_tx, services, WindowSystem::X11);
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "not before"
    );
    drop(daemon.view_window());
    drop(daemon.view_window());
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    drop(snapshots_tx);
}
