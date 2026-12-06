//! The daemon spike's decisions (Desktop shell Task 1, #793), driven without a display: the
//! example's `Spike::step` gets the window events a real run delivers and answers with the
//! window operations it would ask of iced. The runs by hand, on KDE Wayland, sway, XWayland
//! and bare X11, are in the README's "Window lifecycle" section.

#[path = "../examples/daemon_lifecycle.rs"]
#[allow(
    dead_code,
    reason = "the example's `main` and its script are not driven here"
)]
mod spike;

use iced::widget::operation::AbsoluteOffset;
use iced::{Point, Size, window};
use spike::{Config, Message, OnClose, Placement, Platform, Spike, WindowOp};

const PLATFORMS: [Platform; 3] = [Platform::Windows, Platform::X11, Platform::Wayland];

fn config(platform: Platform, saved: Placement) -> Config {
    Config {
        platform,
        saved,
        ..Config::default()
    }
}

/// A spike whose first window is open as `id`.
fn opened(platform: Platform, saved: Placement) -> (Spike, window::Id) {
    let (mut spike, ops) = Spike::new(config(platform, saved));
    assert_eq!(ops, vec![WindowOp::Open(saved)], "{platform:?}");
    let id = window::Id::unique();
    let position = (platform != Platform::Wayland).then_some(Point::new(10.0, 20.0));
    spike.step(Message::Window(
        id,
        window::Event::Opened {
            position,
            size: saved.size,
        },
    ));
    (spike, id)
}

fn saved() -> Placement {
    Placement {
        size: Size::new(900.0, 600.0),
        position: Some(Point::new(40.0, 50.0)),
        maximized: false,
    }
}

#[test]
fn close_request_with_hide_keeps_state() {
    for platform in PLATFORMS {
        let (mut spike, id) = opened(platform, saved());
        spike.step(Message::Increment);
        spike.step(Message::Draft("half a sentence".to_owned()));
        spike.step(Message::Scrolled(AbsoluteOffset { x: 0.0, y: 300.0 }));

        let ops = spike.step(Message::Window(id, window::Event::CloseRequested));
        if platform == Platform::Wayland {
            // A Wayland window cannot be hidden: it is closed and the daemon keeps running.
            assert_eq!(ops, vec![WindowOp::Close(id)]);
            spike.step(Message::Window(id, window::Event::Closed));
            assert_eq!(spike.window, None);
        } else {
            assert_eq!(ops, vec![WindowOp::SetMode(id, window::Mode::Hidden)]);
            assert_eq!(spike.window, Some(id), "{platform:?}");
            assert!(spike.hidden);
        }
        assert!(!spike.shown(), "{platform:?}");
        assert!(
            !spike.exiting,
            "{platform:?}: a close request is not a quit"
        );
        assert!(!ops.contains(&WindowOp::Exit), "{platform:?}");

        // Shown again, the state is the one the window was closed with.
        let ops = spike.step(Message::Show);
        if platform == Platform::Wayland {
            assert_eq!(ops, vec![WindowOp::Open(spike.placement)]);
            // The new window's scrollable reports offset 0 before `Opened`: not taken.
            spike.step(Message::Scrolled(AbsoluteOffset::default()));
            let reopened = window::Id::unique();
            let ops = spike.step(Message::Window(
                reopened,
                window::Event::Opened {
                    position: None,
                    size: saved().size,
                },
            ));
            assert!(
                ops.contains(&WindowOp::RestoreScroll(AbsoluteOffset {
                    x: 0.0,
                    y: 300.0
                })),
                "{ops:?}"
            );
            assert_eq!(spike.window, Some(reopened));
        } else {
            assert_eq!(
                ops,
                vec![
                    WindowOp::SetMode(id, window::Mode::Windowed),
                    WindowOp::Focus(id)
                ]
            );
        }
        assert!(spike.shown(), "{platform:?}");
        assert_eq!(spike.counter, 1, "{platform:?}");
        assert_eq!(spike.draft, "half a sentence", "{platform:?}");
        assert_eq!(spike.scroll.y, 300.0, "{platform:?}");
    }

    // Without close to tray, the request ends the daemon.
    let (mut spike, id) = opened(Platform::X11, saved());
    spike.config.on_close = OnClose::Quit;
    let ops = spike.step(Message::Window(id, window::Event::CloseRequested));
    assert_eq!(ops, vec![WindowOp::Exit]);
    assert!(spike.exiting);
}

#[test]
fn reopen_uses_saved_placement() {
    // The first window opens where the saved placement says, never closing on its own.
    let settings = saved().settings(true);
    assert_eq!(settings.size, Size::new(900.0, 600.0));
    assert!(matches!(
        settings.position,
        window::Position::Specific(point) if point == Point::new(40.0, 50.0)
    ));
    assert!(settings.visible);
    assert!(!settings.maximized);
    assert!(!settings.exit_on_close_request);
    let unplaced = Placement {
        position: None,
        ..saved()
    };
    assert!(matches!(
        unplaced.settings(true).position,
        window::Position::Default
    ));

    // Moves, resizes and maximise changes are kept; a maximised size is not the one restored.
    let (mut spike, id) = opened(Platform::Wayland, saved());
    let ops = spike.step(Message::Window(
        id,
        window::Event::Resized(Size::new(1200.0, 800.0)),
    ));
    assert_eq!(ops, vec![WindowOp::QueryMaximized(id)]);
    spike.step(Message::Maximized(id, false));
    spike.step(Message::Window(
        id,
        window::Event::Resized(Size::new(1600.0, 972.0)),
    ));
    spike.step(Message::Maximized(id, true));
    assert_eq!(
        spike.placement,
        Placement {
            size: Size::new(1200.0, 800.0),
            position: Some(Point::new(40.0, 50.0)),
            maximized: true,
        }
    );

    // Closed and shown again: the new window opens at the kept placement and is maximised
    // once it is there (X11 window managers ignore `Settings::maximized`).
    spike.step(Message::Hide);
    spike.step(Message::Window(id, window::Event::Closed));
    let ops = spike.step(Message::Show);
    assert_eq!(ops, vec![WindowOp::Open(spike.placement)]);
    assert!(spike.opening);
    assert_eq!(
        spike.step(Message::Show),
        Vec::new(),
        "one window at a time"
    );
    let reopened = window::Id::unique();
    let ops = spike.step(Message::Window(
        reopened,
        window::Event::Opened {
            position: None,
            size: Size::new(1200.0, 800.0),
        },
    ));
    assert!(ops.contains(&WindowOp::Maximize(reopened, true)), "{ops:?}");
    assert!(ops.contains(&WindowOp::ReadHandle(reopened)), "{ops:?}");

    // Where moves are reported (X11, Windows) the position follows them.
    let (mut spike, id) = opened(Platform::X11, saved());
    let ops = spike.step(Message::Window(
        id,
        window::Event::Moved(Point::new(300.0, 200.0)),
    ));
    assert_eq!(ops, vec![WindowOp::QueryPosition(id)]);
    assert_eq!(spike.placement.position, Some(Point::new(300.0, 200.0)));

    // Events of a window that is not the open one change nothing.
    let stale = window::Id::unique();
    spike.step(Message::Window(
        stale,
        window::Event::Moved(Point::new(1.0, 1.0)),
    ));
    spike.step(Message::Window(stale, window::Event::Closed));
    assert_eq!(spike.placement.position, Some(Point::new(300.0, 200.0)));
    assert_eq!(spike.window, Some(id));

    // The raw handle names the platform once the window exists.
    let (mut spike, id) = opened(Platform::X11, saved());
    spike.step(Message::Handle(id, "Wayland"));
    assert_eq!(spike.platform, Platform::Wayland);
}

#[test]
fn no_window_still_updates() {
    let (mut spike, ops) = Spike::new(Config {
        start_hidden: true,
        ..config(Platform::Wayland, saved())
    });
    assert_eq!(ops, Vec::new(), "starting hidden opens no window");
    assert_eq!(spike.window, None);

    // The daemon's own clock and the user's state move on without a window; frames do not
    // come without one, and a stray one is counted as unseen.
    for _ in 0..3 {
        assert_eq!(spike.step(Message::Second), Vec::new());
    }
    spike.step(Message::Increment);
    spike.step(Message::Frame);
    assert_eq!(spike.seconds, 3);
    assert_eq!(spike.seconds_unseen, 3);
    assert_eq!(spike.frames_unseen, 1);
    assert_eq!(spike.counter, 1);
    assert!(!spike.shown());
    assert_eq!(spike.step(Message::Hide), Vec::new(), "nothing to hide");

    // `update` builds iced's tasks without a runtime.
    let _task = spike.update(Message::Second);
    let _subscription = spike.subscription();

    // Shown, the window opens at the saved placement.
    let ops = spike.step(Message::Show);
    assert_eq!(ops, vec![WindowOp::Open(saved())]);

    // Quit ends the daemon with or without a window.
    let ops = spike.step(Message::Quit);
    assert_eq!(ops, vec![WindowOp::Exit]);
}

#[test]
fn saved_placement_parses() {
    assert_eq!(
        Placement::parse("900x600+40+50,max"),
        Some(Placement {
            size: Size::new(900.0, 600.0),
            position: Some(Point::new(40.0, 50.0)),
            maximized: true,
        })
    );
    assert_eq!(
        Placement::parse("800x500"),
        Some(Placement {
            size: Size::new(800.0, 500.0),
            position: None,
            maximized: false,
        })
    );
    assert_eq!(Placement::parse("garbage"), None);
    assert_eq!(Placement::parse("10x"), None);
}

#[test]
fn show_while_closing_reopens_after_closed() {
    // On Wayland, hide is `window::close`: the window stays the open one until `Closed`
    // arrives. A show in between must not focus the closing window (nothing would reopen
    // it), but open a new one once the old one is gone.
    let (mut spike, id) = opened(Platform::Wayland, saved());
    spike.step(Message::Scrolled(AbsoluteOffset { x: 0.0, y: 120.0 }));
    assert_eq!(spike.step(Message::Hide), vec![WindowOp::Close(id)]);
    assert_eq!(spike.closing, Some(id));
    assert!(!spike.shown(), "a closing window is not shown");
    assert_eq!(spike.step(Message::Hide), Vec::new(), "closed once");
    assert_eq!(
        spike.step(Message::Show),
        Vec::new(),
        "no focus on a closing window"
    );
    assert_eq!(
        spike.step(Message::Show),
        Vec::new(),
        "a second show still waits"
    );

    let ops = spike.step(Message::Window(id, window::Event::Closed));
    assert_eq!(ops, vec![WindowOp::Open(spike.placement)]);
    assert_eq!(spike.window, None);
    assert_eq!(spike.closing, None);
    assert!(spike.opening);

    let reopened = window::Id::unique();
    let ops = spike.step(Message::Window(
        reopened,
        window::Event::Opened {
            position: None,
            size: saved().size,
        },
    ));
    assert!(
        ops.contains(&WindowOp::RestoreScroll(AbsoluteOffset {
            x: 0.0,
            y: 120.0
        })),
        "{ops:?}"
    );
    assert!(spike.shown());

    // A show then a hide before `Closed`: the window stays closed.
    assert_eq!(spike.step(Message::Hide), vec![WindowOp::Close(reopened)]);
    spike.step(Message::Show);
    assert_eq!(spike.step(Message::Hide), Vec::new());
    assert_eq!(
        spike.step(Message::Window(reopened, window::Event::Closed)),
        Vec::new()
    );
    assert!(!spike.opening);
}

#[test]
fn handle_of_a_stale_window_is_ignored() {
    let (mut spike, id) = opened(Platform::X11, saved());
    spike.step(Message::Handle(window::Id::unique(), "Wayland"));
    assert_eq!(spike.platform, Platform::X11, "not the open window");
    spike.step(Message::Handle(id, "Wayland"));
    assert_eq!(spike.platform, Platform::Wayland);
}
