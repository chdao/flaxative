//! The window rules (Desktop shell plan, Task 9; spec §7.1): what a close or a minimise does
//! per settings and tray availability, whether the window opens at start, where it is
//! restored, and when its state is saved.

use std::sync::Arc;
use std::time::Duration;

use flaxative_core::MachineSettings;
use flaxative_core::persist::PersistResult;
use flaxative_core::shell::window::{
    DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH, Launch, SAVE_DEBOUNCE, START_TRAY_GRACE,
    WindowPlacement, on_close_request, on_minimized, opens_at_start, restore, start_placement,
};
use flaxative_core::shell::{
    Rect, ShellAction, ShellEvent, ShellSettingChange, TrayAvailability, WindowRequest,
};
use flaxative_core::{
    App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp, TimerId, UserAction,
    WindowCommand, WindowSettings,
};
use url::Url;
use uuid::Uuid;

/// A store with its settings loaded (the defaults), logged out.
fn loaded() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    app
}

fn settings(app: &mut App) -> &mut MachineSettings {
    Arc::make_mut(&mut app.machine)
        .settings
        .as_mut()
        .expect("settings loaded")
}

fn window(app: &mut App, request: WindowRequest) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Shell(ShellAction::Window(
        request,
    ))))
}

fn set(app: &mut App, change: ShellSettingChange) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Shell(ShellAction::SetSetting(
        change,
    ))))
}

/// The timers an event started, with their delays.
fn timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

/// The window state the settings saves wrote, in order.
fn saved_windows(effects: &[Effect]) -> Vec<WindowSettings> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.window),
            _ => None,
        })
        .collect()
}

fn window_commands(effects: &[Effect]) -> Vec<WindowCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Window(command) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

const AVAILABILITIES: [Option<TrayAvailability>; 5] = [
    None,
    Some(TrayAvailability::Available),
    Some(TrayAvailability::NoHost),
    Some(TrayAvailability::NoWatcher),
    Some(TrayAvailability::Disabled),
];

#[test]
fn close_and_minimise_decisions() {
    // (show tray icon, close to tray, minimize to tray) × tray availability
    // (`D/Window.ts:321-332`): only an active tray, with the switch on, hides.
    for show_tray_icon in [false, true] {
        for close_to_tray in [false, true] {
            for minimize_to_tray in [false, true] {
                for tray in AVAILABILITIES {
                    let mut app = loaded();
                    let shell = &mut settings(&mut app).shell;
                    shell.show_tray_icon = show_tray_icon;
                    shell.close_to_tray = close_to_tray;
                    shell.minimize_to_tray = minimize_to_tray;
                    std::sync::Arc::make_mut(&mut app.machine).shell.tray = tray;
                    let active = show_tray_icon && tray == Some(TrayAvailability::Available);
                    let case = format!(
                        "icon {show_tray_icon}, close {close_to_tray}, minimise \
                         {minimize_to_tray}, tray {tray:?}"
                    );

                    let close = if active && close_to_tray {
                        WindowCommand::Hide
                    } else {
                        WindowCommand::Quit
                    };
                    let minimise = (active && minimize_to_tray).then_some(WindowCommand::Hide);
                    assert_eq!(on_close_request(&app), close, "close: {case}");
                    assert_eq!(on_minimized(&app), minimise, "minimise: {case}");

                    // The reducer answers the window's own reports the same way.
                    let effects = window(&mut app, WindowRequest::CloseRequested);
                    assert_eq!(window_commands(&effects), vec![close], "close: {case}");
                    let effects = window(&mut app, WindowRequest::Minimized);
                    assert_eq!(
                        window_commands(&effects),
                        minimise.into_iter().collect::<Vec<_>>(),
                        "minimise: {case}"
                    );
                }
            }
        }
    }
}

#[test]
fn close_before_settings_loaded_quits() {
    let app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    assert_eq!(on_close_request(&app), WindowCommand::Quit);
    assert_eq!(on_minimized(&app), None);
}

#[test]
fn start_hidden_only_with_autostart_tray_and_setting() {
    for autostart in [false, true] {
        for no_tray in [false, true] {
            for start_minimized in [false, true] {
                for tray in AVAILABILITIES {
                    let mut app = loaded();
                    settings(&mut app).shell.start_minimized = start_minimized;
                    std::sync::Arc::make_mut(&mut app.machine).shell.tray = tray;
                    let launch = Launch {
                        autostart,
                        reset_window_state: false,
                        no_tray,
                    };
                    // Hidden while the tray may still come (`None`: the grace below decides).
                    let hidden = autostart
                        && !no_tray
                        && start_minimized
                        && matches!(tray, None | Some(TrayAvailability::Available));
                    assert_eq!(
                        opens_at_start(&app, &launch),
                        !hidden,
                        "autostart {autostart}, no tray {no_tray}, start minimised \
                         {start_minimized}, tray {tray:?}"
                    );
                }
            }
        }
    }
    // Without the tray icon, "Start minimized" is off (`DC/DesktopConfig.ts:424-428`).
    let mut app = loaded();
    std::sync::Arc::make_mut(&mut app.machine).shell.tray = Some(TrayAvailability::Available);
    set(&mut app, ShellSettingChange::StartMinimized(true));
    set(&mut app, ShellSettingChange::ShowTrayIcon(false));
    let launch = Launch {
        autostart: true,
        ..Launch::default()
    };
    assert!(opens_at_start(&app, &launch));
}

#[test]
fn start_shows_after_grace_without_tray() {
    // The UI started hidden while the tray had not said: after the grace, still no tray, the
    // window opens.
    let mut app = loaded();
    settings(&mut app).shell.start_minimized = true;
    let launch = Launch {
        autostart: true,
        ..Launch::default()
    };
    assert!(!opens_at_start(&app, &launch));
    let effects = window(&mut app, WindowRequest::Hidden);
    let started = timers(&effects);
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].1, START_TRAY_GRACE);
    assert_eq!(START_TRAY_GRACE, Duration::from_secs(3));
    assert!(window_commands(&effects).is_empty());
    let effects = app.apply(CoreEvent::Timer(started[0].0));
    assert_eq!(window_commands(&effects), vec![WindowCommand::Show]);

    // The tray came in time: the timer does nothing.
    let mut app = loaded();
    settings(&mut app).shell.start_minimized = true;
    let effects = window(&mut app, WindowRequest::Hidden);
    let (grace, _) = timers(&effects)[0];
    std::sync::Arc::make_mut(&mut app.machine).shell.tray = Some(TrayAvailability::Available);
    assert!(!opens_at_start(&app, &launch));
    assert!(window_commands(&app.apply(CoreEvent::Timer(grace))).is_empty());

    // The window was shown some other way (a second launch): the timer does nothing.
    let mut app = loaded();
    let effects = window(&mut app, WindowRequest::Hidden);
    let (grace, _) = timers(&effects)[0];
    window(&mut app, WindowRequest::Shown);
    assert!(app.machine.shell.window.visible);
    assert!(window_commands(&app.apply(CoreEvent::Timer(grace))).is_empty());

    // Someone else's timer does nothing either.
    let mut app = loaded();
    window(&mut app, WindowRequest::Hidden);
    assert!(window_commands(&app.apply(CoreEvent::Timer(TimerId(9_999)))).is_empty());
}

#[test]
fn hidden_without_any_tray_is_shown_at_once() {
    // Review focus 5: without a tray the window is never left unreachable.
    for tray in [
        TrayAvailability::NoHost,
        TrayAvailability::NoWatcher,
        TrayAvailability::Disabled,
    ] {
        let mut app = loaded();
        std::sync::Arc::make_mut(&mut app.machine).shell.tray = Some(tray);
        let effects = window(&mut app, WindowRequest::Hidden);
        assert_eq!(
            window_commands(&effects),
            vec![WindowCommand::Show],
            "{tray:?}"
        );
        assert!(timers(&effects).is_empty());
    }
    // With an active tray, hidden is hidden.
    let mut app = loaded();
    std::sync::Arc::make_mut(&mut app.machine).shell.tray = Some(TrayAvailability::Available);
    let effects = window(&mut app, WindowRequest::Hidden);
    // Nothing for the window (the tray's menu now offers "Show", `tests/shell_tray.rs`).
    assert!(window_commands(&effects).is_empty(), "{effects:?}");
    assert!(timers(&effects).is_empty(), "{effects:?}");
    assert!(!app.machine.shell.window.visible);
}

#[test]
fn tray_icon_turned_off_while_hidden_shows_window() {
    // `D/IpcHandlers.ts:390-395`.
    let mut app = loaded();
    std::sync::Arc::make_mut(&mut app.machine).shell.tray = Some(TrayAvailability::Available);
    window(&mut app, WindowRequest::Hidden);
    let effects = set(&mut app, ShellSettingChange::ShowTrayIcon(false));
    assert_eq!(window_commands(&effects), vec![WindowCommand::Show]);

    // Visible: nothing to show.
    let mut app = loaded();
    std::sync::Arc::make_mut(&mut app.machine).shell.tray = Some(TrayAvailability::Available);
    let effects = set(&mut app, ShellSettingChange::ShowTrayIcon(false));
    assert!(window_commands(&effects).is_empty());
}

fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn saved(x: Option<i32>, y: Option<i32>, w: u32, h: u32, maximized: bool) -> WindowSettings {
    WindowSettings {
        x,
        y,
        w,
        h,
        maximized,
    }
}

fn placement(size: (u32, u32), position: Option<(i32, i32)>, maximized: bool) -> WindowPlacement {
    WindowPlacement {
        size,
        position,
        maximized,
    }
}

#[test]
fn restore_per_display_layout() {
    let single = [rect(0, 0, 1920, 1040)];
    let side_by_side = [rect(0, 0, 1920, 1040), rect(1920, 0, 2560, 1400)];
    // A 4K display at 150 %: its work area in logical pixels.
    let scaled_4k = [rect(0, 0, 2560, 1400)];
    let small = [rect(0, 0, 1024, 768)];
    let default_size = (DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT);
    let cases: Vec<(&str, WindowSettings, &[Rect], WindowPlacement)> = vec![
        (
            "single display, on it",
            saved(Some(100), Some(80), 1200, 700, false),
            &single,
            placement((1200, 700), Some((100, 80)), false),
        ),
        (
            "two side by side, on the second",
            saved(Some(2200), Some(100), 1600, 900, false),
            &side_by_side,
            placement((1600, 900), Some((2200, 100)), false),
        ),
        (
            "the second display was removed: the defaults",
            saved(Some(2200), Some(100), 1600, 900, false),
            &single,
            placement(default_size, None, false),
        ),
        (
            "only a sliver within 32 px of the edge: the defaults",
            saved(Some(1900), Some(100), 800, 600, false),
            &single,
            placement(default_size, None, false),
        ),
        (
            "past the 32 px inset by one pixel: kept",
            saved(Some(1887), Some(100), 800, 600, false),
            &single,
            placement((800, 600), Some((1887, 100)), false),
        ),
        (
            "a 4K display scaled",
            saved(Some(300), Some(200), 1800, 1000, false),
            &scaled_4k,
            placement((1800, 1000), Some((300, 200)), false),
        ),
        (
            "maximised with display-sized bounds: centred defaults, maximised",
            saved(Some(-8), Some(-8), 1936, 1056, true),
            &single,
            placement(default_size, Some((320, 120)), true),
        ),
        (
            "maximised within the work area: kept",
            saved(Some(10), Some(10), 1200, 700, true),
            &single,
            placement((1200, 700), Some((10, 10)), true),
        ),
        (
            "maximised oversize on a small display: the default clipped to it",
            saved(Some(0), Some(0), 1400, 900, true),
            &small,
            placement((1024, 768), Some((0, 0)), true),
        ),
        (
            "no displays known (Wayland): the size only",
            saved(Some(100), Some(80), 1200, 700, true),
            &[],
            placement((1200, 700), None, true),
        ),
        (
            "no position saved: the size only",
            saved(None, None, 1200, 700, false),
            &single,
            placement((1200, 700), None, false),
        ),
    ];
    for (case, stored, displays, expected) in cases {
        assert_eq!(restore(stored, displays), expected, "{case}");
    }
}

#[test]
fn restore_never_panics_on_extreme_values() {
    let displays = [rect(i32::MAX - 10, i32::MIN, u32::MAX, u32::MAX)];
    for stored in [
        saved(Some(i32::MAX), Some(i32::MIN), u32::MAX, u32::MAX, true),
        saved(Some(i32::MIN), Some(i32::MAX), 0, 0, false),
    ] {
        let _ = restore(stored, &displays);
        let _ = restore(stored, &[rect(0, 0, 0, 0)]);
    }
}

#[test]
fn start_placement_uses_displays_settings_and_launch() {
    let mut app = loaded();
    settings(&mut app).window = saved(Some(100), Some(80), 1200, 700, false);
    app.apply(CoreEvent::Shell(ShellEvent::Displays(vec![rect(
        0, 0, 1920, 1040,
    )])));
    assert_eq!(app.machine.shell.displays, vec![rect(0, 0, 1920, 1040)]);
    let launch = Launch::default();
    assert_eq!(
        start_placement(&app, &launch),
        placement((1200, 700), Some((100, 80)), false)
    );
    // `--reset-window-state` ignores the stored state.
    let reset = Launch {
        reset_window_state: true,
        ..Launch::default()
    };
    assert_eq!(
        start_placement(&app, &reset),
        placement((DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT), None, false)
    );
    // "Remember size & position" off ignores it too.
    settings(&mut app).shell.remember_window_state = false;
    assert_eq!(
        start_placement(&app, &launch).size,
        (DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT)
    );
}

#[test]
fn default_size_is_the_originals() {
    // `DC/Constants.ts:41-42`.
    assert_eq!((DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT), (1280, 800));
    let default = WindowSettings::default();
    assert_eq!((default.w, default.h), (1280, 800));
    assert_eq!((default.x, default.y), (None, None));
    assert!(!default.maximized);
}

#[test]
fn save_is_debounced() {
    let mut app = loaded();
    let mut last = None;
    for (width, height) in [(900, 700), (950, 720), (1000, 740)] {
        let effects = window(&mut app, WindowRequest::Resized { width, height });
        assert!(saved_windows(&effects).is_empty(), "no save while resizing");
        let started = timers(&effects);
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].1, SAVE_DEBOUNCE);
        assert_eq!(SAVE_DEBOUNCE, Duration::from_millis(500));
        if let Some(earlier) = last.replace(started[0].0) {
            // An earlier timer firing does not save: only the last one counts.
            assert!(saved_windows(&app.apply(CoreEvent::Timer(earlier))).is_empty());
        }
    }
    let effects = window(&mut app, WindowRequest::Moved { x: 40, y: 30 });
    let (moved, _) = timers(&effects)[0];
    assert!(saved_windows(&app.apply(CoreEvent::Timer(last.expect("a timer")))).is_empty());
    let effects = app.apply(CoreEvent::Timer(moved));
    assert_eq!(
        saved_windows(&effects),
        vec![saved(Some(40), Some(30), 1000, 740, false)]
    );
    // Fired once: the same timer again saves nothing.
    assert!(saved_windows(&app.apply(CoreEvent::Timer(moved))).is_empty());

    // Maximised and back, saved the same way.
    let effects = window(&mut app, WindowRequest::Maximized(true));
    let (maximised, _) = timers(&effects)[0];
    assert_eq!(
        saved_windows(&app.apply(CoreEvent::Timer(maximised))),
        vec![saved(Some(40), Some(30), 1000, 740, true)]
    );
    // While maximised the size and position are the maximised window's: the normal
    // bounds stay what they were.
    let effects = window(
        &mut app,
        WindowRequest::Resized {
            width: 1920,
            height: 1040,
        },
    );
    assert!(timers(&effects).is_empty());
    let effects = window(&mut app, WindowRequest::Maximized(false));
    let (restored, _) = timers(&effects)[0];
    assert_eq!(
        saved_windows(&app.apply(CoreEvent::Timer(restored))),
        vec![saved(Some(40), Some(30), 1000, 740, false)]
    );

    // A report that changes nothing starts no timer.
    let effects = window(&mut app, WindowRequest::Moved { x: 40, y: 30 });
    assert!(effects.is_empty(), "{effects:?}");
}

#[test]
fn close_saves_at_once() {
    let mut app = loaded();
    std::sync::Arc::make_mut(&mut app.machine).shell.tray = Some(TrayAvailability::Available);
    let effects = window(
        &mut app,
        WindowRequest::Resized {
            width: 1100,
            height: 750,
        },
    );
    let (pending, _) = timers(&effects)[0];
    let effects = window(&mut app, WindowRequest::CloseRequested);
    assert_eq!(
        saved_windows(&effects),
        vec![saved(None, None, 1100, 750, false)]
    );
    // The save comes before the window goes.
    let save = effects.iter().position(|effect| {
        matches!(
            effect,
            Effect::Persist(PersistOp::SaveMachineSettings(_) | PersistOp::SaveAccountLocal(_))
        )
    });
    let hide = effects
        .iter()
        .position(|effect| matches!(effect, Effect::Window(WindowCommand::Hide)));
    assert!(save < hide, "{effects:?}");
    // The debounced save is no longer due.
    assert!(saved_windows(&app.apply(CoreEvent::Timer(pending))).is_empty());
    // Nothing pending: a close writes nothing.
    let effects = window(&mut app, WindowRequest::CloseRequested);
    assert!(saved_windows(&effects).is_empty());
}

#[test]
fn minimised_reports_are_not_saved() {
    // Windows reports a minimised window at (-32000, -32000) with a size of 0.
    let mut app = loaded();
    window(&mut app, WindowRequest::Moved { x: 100, y: 80 });
    window(&mut app, WindowRequest::Minimized);
    let effects = window(
        &mut app,
        WindowRequest::Resized {
            width: 0,
            height: 0,
        },
    );
    assert!(timers(&effects).is_empty());
    let effects = window(
        &mut app,
        WindowRequest::Moved {
            x: -32_000,
            y: -32_000,
        },
    );
    assert!(timers(&effects).is_empty());
    let stored = settings(&mut app).window;
    assert_eq!((stored.x, stored.y), (Some(100), Some(80)));
    // Restored: reports count again.
    window(&mut app, WindowRequest::Shown);
    let effects = window(&mut app, WindowRequest::Moved { x: 120, y: 90 });
    assert_eq!(timers(&effects).len(), 1);
}

#[test]
fn remember_off_resets() {
    let mut app = loaded();
    let effects = window(&mut app, WindowRequest::Moved { x: 40, y: 30 });
    let (pending, _) = timers(&effects)[0];
    window(&mut app, WindowRequest::Maximized(true));

    // `D/IpcHandlers.ts:396-398`: off deletes the stored state.
    let effects = set(&mut app, ShellSettingChange::RememberWindowState(false));
    assert_eq!(saved_windows(&effects), vec![WindowSettings::default()]);
    assert_eq!(settings(&mut app).window, WindowSettings::default());
    assert!(saved_windows(&app.apply(CoreEvent::Timer(pending))).is_empty());

    // While off, nothing is recorded or saved (`D/Window.ts:287`).
    for request in [
        WindowRequest::Moved { x: 5, y: 6 },
        WindowRequest::Resized {
            width: 900,
            height: 650,
        },
        WindowRequest::Maximized(false),
        WindowRequest::CloseRequested,
    ] {
        let effects = window(&mut app, request);
        assert!(timers(&effects).is_empty(), "{request:?}");
        assert!(saved_windows(&effects).is_empty(), "{request:?}");
    }
    assert_eq!(settings(&mut app).window, WindowSettings::default());

    // On again: recorded from the next change.
    set(&mut app, ShellSettingChange::RememberWindowState(true));
    let effects = window(&mut app, WindowRequest::Moved { x: 7, y: 8 });
    assert_eq!(timers(&effects).len(), 1);
}

#[test]
fn fullscreen_not_saved() {
    // `D/Window.ts:164-170,288`.
    let mut app = loaded();
    let before = settings(&mut app).window;
    window(&mut app, WindowRequest::Fullscreen(true));
    for request in [
        WindowRequest::Moved { x: 0, y: 0 },
        WindowRequest::Resized {
            width: 3840,
            height: 2160,
        },
        WindowRequest::Maximized(true),
    ] {
        let effects = window(&mut app, request);
        assert!(timers(&effects).is_empty(), "{request:?}");
    }
    assert_eq!(settings(&mut app).window, before);
    window(&mut app, WindowRequest::Fullscreen(false));
    let effects = window(
        &mut app,
        WindowRequest::Resized {
            width: 1000,
            height: 700,
        },
    );
    assert_eq!(timers(&effects).len(), 1);
}

#[test]
fn nothing_saved_before_the_settings_load() {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let effects = window(&mut app, WindowRequest::Moved { x: 1, y: 2 });
    assert!(effects.is_empty(), "{effects:?}");
}
