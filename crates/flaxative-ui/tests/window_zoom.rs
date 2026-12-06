//! The window's saved size and position do not depend on the zoom (#1214): the shell, booted
//! as `run` boots it, opens the window with iced's arithmetic modelled ([`Iced`], read from
//! `iced_winit` 0.14.1), and what it reports to the store (which saves it) is in the
//! monitor's logical pixels, as a file written before the zoom existed. So a window comes
//! back at the physical size it was closed at, whatever the zoom was then and is now, and a
//! zoom change while it is open changes nothing that is saved.

use std::sync::Arc;

use flaxative_core::persist::{PersistResult, WindowSettings};
use flaxative_core::shell::{Rect, ShellAction, ShellEvent, WindowRequest};
use flaxative_core::voice::SoundBytes;
use flaxative_core::{App, CoreConfig, CoreEvent, LocalSettings, UserAction};
use flaxative_ui::UiMessage;
use flaxative_ui::app::{Services, TestDaemon, placement_settings};
use flaxative_ui::files::{FileError, SoundFileReader};
use flaxative_ui::shell::{LifecycleEvent, WindowOp, WindowSystem};
use flaxative_video::FrameBus;
use iced::futures::future::BoxFuture;
use iced::window::{self, Position};
use iced::{Point, Size};
use tokio::sync::{mpsc, watch};
use url::Url;
use uuid::Uuid;

/// The monitors' own factors the cases run on.
const MONITORS: [f32; 2] = [1.0, 2.0];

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

/// What iced 0.14 and winit 0.30 make of the window on a monitor of factor `monitor`, with
/// the application's scale factor (the zoom) at `zoom`.
#[derive(Clone, Copy, Debug)]
struct Iced {
    monitor: f32,
    zoom: f32,
}

impl Iced {
    /// The physical size of a window opened with `settings`: `conversion::window_attributes`
    /// asks winit for `settings.size * scale_factor` logical pixels (`conversion.rs:38-42`,
    /// the scale factor being `program.scale_factor`, `lib.rs:1388-1394`), which winit
    /// multiplies by the monitor's factor.
    fn created(self, settings: &window::Settings) -> (f32, f32) {
        let factor = self.zoom * self.monitor;
        (settings.size.width * factor, settings.size.height * factor)
    }

    /// The physical position of a window opened with `settings`: `Position::Specific` is a
    /// winit logical position (`conversion::position`, `conversion.rs:382-387`), the zoom
    /// not applied.
    fn created_position(self, settings: &window::Settings) -> Option<(f32, f32)> {
        match settings.position {
            Position::Specific(point) => Some((point.x * self.monitor, point.y * self.monitor)),
            _ => None,
        }
    }

    /// The content size iced reports (`Opened`'s and `Resized`'s): the viewport's logical
    /// size, physical / (monitor × zoom) (`conversion::window_event`, `conversion.rs:178-183`;
    /// `window::State`, `state.rs:154-165, 206-216`).
    fn content(self, physical: (f32, f32)) -> Size {
        let factor = self.zoom * self.monitor;
        Size::new(physical.0 / factor, physical.1 / factor)
    }

    /// `Opened`'s position: the outer position at the monitor's factor alone
    /// (`Window::position`, `window.rs:184-193`).
    fn opened_position(self, physical: (f32, f32)) -> Point {
        Point::new(physical.0 / self.monitor, physical.1 / self.monitor)
    }

    /// `Moved`'s position: converted with the viewport's factor, monitor × zoom
    /// (`conversion.rs:346-350`, called with `window.state.scale_factor()`, `lib.rs:1114`).
    fn moved(self, physical: (f32, f32)) -> Point {
        let factor = self.zoom * self.monitor;
        Point::new(physical.0 / factor, physical.1 / factor)
    }
}

/// A logged-out store at `zoom` percent, its window saved as `saved`, on `displays`.
fn store(zoom: u16, saved: WindowSettings, displays: &[Rect]) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.test").expect("instance URL"),
    ));
    if !displays.is_empty() {
        app.apply(CoreEvent::Shell(ShellEvent::Displays(displays.to_vec())));
    }
    let mut settings = LocalSettings::new(Uuid::nil(), "token".to_owned());
    settings.appearance.zoom = zoom;
    settings.window = saved;
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    app
}

/// The store's saved window.
fn saved(app: &App) -> WindowSettings {
    app.machine
        .settings
        .as_ref()
        .expect("settings loaded")
        .window
}

struct Booted {
    daemon: TestDaemon,
    events: mpsc::Receiver<flaxative_core::ClientEvent>,
    /// The store the shell reports to; its saved window follows the reports.
    app: App,
    iced: Iced,
    _snapshots: watch::Sender<Arc<flaxative_core::ClientSnapshot>>,
}

impl Booted {
    fn boot(app: App, system: WindowSystem, monitor: f32) -> Self {
        let (snapshots_tx, snapshots) =
            watch::channel(flaxative_ui::testing::solo(store_copy(&app)));
        let (events_tx, events) = mpsc::channel(256);
        let services = Services::new(Arc::new(NoFiles), FrameBus::new());
        let daemon = TestDaemon::boot(snapshots, events_tx, services, system);
        let zoom = daemon.scale_factor();
        Self {
            daemon,
            events,
            app,
            iced: Iced { monitor, zoom },
            _snapshots: snapshots_tx,
        }
    }

    /// The reports since the last call, applied to the store; returned.
    fn reported(&mut self) -> Vec<WindowRequest> {
        let mut requests = Vec::new();
        while let Some(event) = self
            .events
            .try_recv()
            .ok()
            .and_then(flaxative_ui::testing::account_event)
        {
            if let CoreEvent::User(UserAction::Shell(ShellAction::Window(request))) = &event {
                requests.push(*request);
                self.app.apply(event);
            }
        }
        requests
    }

    /// Opens the first window as iced would; its physical size and position.
    fn open(&mut self) -> (window::Id, (f32, f32), Option<(f32, f32)>) {
        let ops = self.daemon.take_ops();
        let Some(WindowOp::Open(placement)) = ops.first() else {
            panic!("the first window opens: {ops:?}");
        };
        // As the shell performs `WindowOp::Open`.
        let settings = placement_settings(*placement, self.daemon.scale_factor());
        let size = self.iced.created(&settings);
        let position = self.iced.created_position(&settings);
        let id = window::Id::unique();
        self.daemon
            .update(UiMessage::WindowLifecycle(LifecycleEvent::Window(
                id,
                window::Event::Opened {
                    position: position.map(|position| self.iced.opened_position(position)),
                    size: self.iced.content(size),
                },
            )));
        self.state(id);
        let _ = self.reported();
        let _ = self.daemon.take_ops();
        (id, size, position)
    }

    /// The `is_maximized` and `is_minimized` answers of a normal window.
    fn state(&mut self, id: window::Id) {
        self.daemon
            .update(UiMessage::WindowLifecycle(LifecycleEvent::State {
                id,
                maximized: false,
                minimized: Some(false),
            }));
    }

    /// The user resized the window to `physical`.
    fn resize(&mut self, id: window::Id, physical: (f32, f32)) -> Vec<WindowRequest> {
        let size = self.iced.content(physical);
        self.daemon
            .update(UiMessage::WindowLifecycle(LifecycleEvent::Window(
                id,
                window::Event::Resized(size),
            )));
        self.state(id);
        self.reported()
    }

    /// The user moved the window to `physical`.
    fn move_to(&mut self, id: window::Id, physical: (f32, f32)) -> Vec<WindowRequest> {
        let position = self.iced.moved(physical);
        self.daemon
            .update(UiMessage::WindowLifecycle(LifecycleEvent::Window(
                id,
                window::Event::Moved(position),
            )));
        self.reported()
    }

    /// The zoom changed to `zoom` percent while the window is open: the store's new snapshot,
    /// and iced's viewport at the new factor from the next frame (`state.rs:206-216`).
    fn zoom(&mut self, zoom: u16) {
        let mut settings = self.app.local_settings().expect("settings loaded");
        settings.appearance.zoom = zoom;
        let mut next = App::new(CoreConfig::new(
            Url::parse("https://fluxer.test").expect("instance URL"),
        ));
        next.apply(CoreEvent::Persisted(PersistResult::Loaded {
            token: None,
            settings,
            cached_ready: None,
        }));
        self.daemon
            .update(UiMessage::Snapshot(flaxative_ui::testing::solo(next)));
        self.iced.zoom = self.daemon.scale_factor();
        assert!((self.iced.zoom - f32::from(zoom) / 100.0).abs() < 1e-6);
    }
}

/// The same store for the shell's snapshot (the test keeps its own to apply reports to).
fn store_copy(app: &App) -> App {
    let settings = app.local_settings().expect("settings loaded");
    let mut copy = App::new(CoreConfig::new(
        Url::parse("https://fluxer.test").expect("instance URL"),
    ));
    if !app.machine.shell.displays.is_empty() {
        copy.apply(CoreEvent::Shell(ShellEvent::Displays(
            app.machine.shell.displays.clone(),
        )));
    }
    copy.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    copy
}

/// The store `app` restarted at `zoom` percent, with what it saved.
fn restarted(app: &App, zoom: u16) -> App {
    store(zoom, saved(app), &app.machine.shell.displays)
}

fn close(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() <= 1.5 && (a.1 - b.1).abs() <= 1.5
}

fn window(w: u32, h: u32) -> WindowSettings {
    WindowSettings {
        w,
        h,
        ..WindowSettings::default()
    }
}

/// Saved at zoom 150 %, restarted at 150 %: the same physical size, and what is saved is
/// the monitor's logical size, not the zoom's.
#[test]
fn saved_at_150_restarts_at_150_with_the_same_size() {
    for monitor in MONITORS {
        let mut booted = Booted::boot(
            store(150, window(1000, 700), &[]),
            WindowSystem::Wayland,
            monitor,
        );
        let (id, size, _) = booted.open();
        assert!(
            close(size, (1000.0 * monitor, 700.0 * monitor)),
            "monitor {monitor}: opened at {size:?} physical, saved 1000 x 700"
        );
        // The user makes it 1200 x 900 (monitor-logical).
        let requests = booted.resize(id, (1200.0 * monitor, 900.0 * monitor));
        assert_eq!(
            requests,
            vec![WindowRequest::Resized {
                width: 1200,
                height: 900
            }],
            "monitor {monitor}"
        );
        assert_eq!((saved(&booted.app).w, saved(&booted.app).h), (1200, 900));

        let mut again = Booted::boot(restarted(&booted.app, 150), WindowSystem::Wayland, monitor);
        let (_, size, _) = again.open();
        assert!(
            close(size, (1200.0 * monitor, 900.0 * monitor)),
            "monitor {monitor}: reopened at {size:?}"
        );
    }
}

/// Saved at 100 % (as every file written before the zoom existed), started at 150 % (and
/// the other way round, and at the ends of the range): the same physical size.
#[test]
fn saved_at_one_zoom_starts_at_another_with_the_same_physical_size() {
    for monitor in MONITORS {
        for (before, after) in [(100, 150), (150, 100), (50, 200), (200, 50)] {
            let mut booted = Booted::boot(
                store(before, WindowSettings::default(), &[]),
                WindowSystem::X11,
                monitor,
            );
            let (id, size, _) = booted.open();
            assert!(
                close(size, (1280.0 * monitor, 800.0 * monitor)),
                "{before} %, monitor {monitor}: the default size opened at {size:?}"
            );
            let physical = (1100.0 * monitor, 750.0 * monitor);
            booted.resize(id, physical);

            let mut again = Booted::boot(restarted(&booted.app, after), WindowSystem::X11, monitor);
            let (_, size, _) = again.open();
            assert!(
                close(size, physical),
                "saved at {before} %, started at {after} %, monitor {monitor}: \
                 {size:?}, closed at {physical:?}"
            );
        }
    }
}

/// A zoom change on the open window resizes nothing (iced keeps the physical size and only
/// rebuilds the viewport), and the size and position it reports afterwards are those it had.
#[test]
fn a_zoom_change_on_the_open_window_changes_nothing_saved() {
    for monitor in MONITORS {
        let displays = [Rect {
            x: 0,
            y: 0,
            width: 3840,
            height: 2160,
        }];
        let saved_window = WindowSettings {
            x: Some(300),
            y: Some(200),
            w: 1000,
            h: 700,
            maximized: false,
        };
        let mut booted = Booted::boot(
            store(100, saved_window, &displays),
            WindowSystem::Windows,
            monitor,
        );
        let (id, size, position) = booted.open();
        assert_eq!(
            position,
            Some((300.0 * monitor, 200.0 * monitor)),
            "monitor {monitor}"
        );
        booted.zoom(150);
        let ops = booted.daemon.take_ops();
        assert!(
            !ops.iter().any(|op| matches!(
                op,
                WindowOp::Open(_) | WindowOp::Close(_) | WindowOp::Report(_)
            )),
            "a zoom change asks nothing of the window: {ops:?}"
        );
        assert_eq!(booted.reported(), Vec::new());
        // The compositor reports the unchanged window again, then the user moves it.
        let requests = booted.resize(id, size);
        assert!(
            requests.iter().all(|request| *request
                == WindowRequest::Resized {
                    width: 1000,
                    height: 700
                }),
            "monitor {monitor}: {requests:?}"
        );
        let requests = booted.move_to(id, (400.0 * monitor, 250.0 * monitor));
        assert_eq!(
            requests,
            vec![WindowRequest::Moved { x: 400, y: 250 }],
            "monitor {monitor}"
        );
        assert_eq!(
            saved(&booted.app),
            WindowSettings {
                x: Some(400),
                y: Some(250),
                w: 1000,
                h: 700,
                maximized: false,
            }
        );
        // Restarted at the new zoom: where it was, at its size.
        let mut again = Booted::boot(restarted(&booted.app, 150), WindowSystem::Windows, monitor);
        let (_, size, position) = again.open();
        assert!(close(size, (1000.0 * monitor, 700.0 * monitor)), "{size:?}");
        assert_eq!(position, Some((400.0 * monitor, 250.0 * monitor)));
    }
}

/// The checks against the displays (`flaxative_core::shell::window::restore`) compare the
/// saved window with the work areas in the same units at any zoom: kept on a display,
/// replaced by the default size off every display or when maximised beyond one, and never
/// smaller than the smallest window (800 x 600, #939).
#[test]
fn restoring_on_the_displays_works_at_any_zoom() {
    let displays = [Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    }];
    for zoom in [50, 100, 150, 200] {
        // On the display: kept.
        let on = WindowSettings {
            x: Some(100),
            y: Some(80),
            w: 1500,
            h: 900,
            maximized: false,
        };
        let mut booted = Booted::boot(store(zoom, on, &displays), WindowSystem::X11, 1.0);
        let (_, size, position) = booted.open();
        assert!(close(size, (1500.0, 900.0)), "{zoom} %: {size:?}");
        assert_eq!(position, Some((100.0, 80.0)), "{zoom} %");

        // Off every display: the default size, placed by the window manager.
        let off = WindowSettings {
            x: Some(5000),
            y: Some(80),
            ..on
        };
        let mut booted = Booted::boot(store(zoom, off, &displays), WindowSystem::X11, 1.0);
        let (_, size, position) = booted.open();
        assert!(close(size, (1280.0, 800.0)), "{zoom} %: {size:?}");
        assert_eq!(position, None, "{zoom} %");

        // Maximised beyond the work area: the default size centred on it, maximised.
        let beyond = WindowSettings {
            x: Some(0),
            y: Some(0),
            w: 2500,
            h: 1400,
            maximized: true,
        };
        let mut booted = Booted::boot(store(zoom, beyond, &displays), WindowSystem::X11, 1.0);
        let ops = booted.daemon.take_ops();
        let Some(WindowOp::Open(placement)) = ops.first() else {
            panic!("{ops:?}");
        };
        let settings = placement_settings(*placement, booted.daemon.scale_factor());
        assert!(settings.maximized);
        assert!(
            close(booted.iced.created(&settings), (1280.0, 800.0)),
            "{zoom} %"
        );
        assert_eq!(
            booted.iced.created_position(&settings),
            Some((320.0, 140.0)),
            "{zoom} %"
        );

        // Smaller than the smallest window (the original's 800 x 600, #939): opened at that (iced's `min_size` is a
        // monitor-logical size, not zoomed).
        let tiny = window(200, 100);
        let mut booted = Booted::boot(store(zoom, tiny, &[]), WindowSystem::X11, 1.0);
        let ops = booted.daemon.take_ops();
        let Some(WindowOp::Open(placement)) = ops.first() else {
            panic!("{ops:?}");
        };
        let settings = placement_settings(*placement, booted.daemon.scale_factor());
        assert!(
            close(booted.iced.created(&settings), (800.0, 600.0)),
            "{zoom} %: {:?}",
            booted.iced.created(&settings)
        );
        assert_eq!(settings.min_size, Some(Size::new(800.0, 600.0)));
    }
}

/// Second re-check, should-fix 6: iced redraws the window at a new monitor factor before the
/// `Rescaled` message reaches the shell, so a name is drawn in its member's font only once it
/// passed at the zoom times every factor reported this run. Before the factor is known (the
/// window just opened) and in the first frame after a `Rescaled` to a factor not seen before,
/// the name is in the default font; back on a factor seen before, the font at once.
#[test]
fn the_first_frame_after_a_rescale_draws_only_names_checked_at_that_factor() {
    use flaxative_core::selectors::cosmetics::RowFont;
    use flaxative_ui::cosmetic_fonts::Message as FontMessage;
    use flaxative_ui::images::{FontBytes, FontMetrics};
    use fluxer_proto::models::FontFormat;

    let mut booted = Booted::boot(
        store(100, WindowSettings::default(), &[]),
        WindowSystem::Wayland,
        1.0,
    );
    let (id, _, _) = booted.open();
    let row = RowFont {
        family: "Rescale Sans".to_owned(),
        url: Url::parse("https://media.fluxer.test/cosmetic-fonts/1/0a.ttf").expect("url"),
        hash: "0a".to_owned(),
        format: FontFormat::Ttf,
    };
    let bytes = FontBytes {
        bytes: Arc::from(vec![0_u8; 64]),
        hash: [0x0a; 32],
        metrics: FontMetrics {
            family: "Rescale Sans".to_owned(),
            w_advance_16px: 12.0,
            x_height_ratio: 0.5,
        },
    };
    let fonts = &mut booted.daemon.local_mut().fonts;
    let metrics = bytes.metrics.clone();
    assert!(fonts.loaded(&row, bytes, metrics).is_some());
    fonts.update(FontMessage::Registered {
        hash: [0x0a; 32],
        ok: true,
    });
    let in_font = Some(iced::Font::with_name("Rescale Sans"));
    // The window is open; `window::scale_factor` has not answered: the default font.
    assert_eq!(
        booted.daemon.local().fonts.font_for_name(&row, "Alice"),
        None
    );
    assert!(
        booted
            .daemon
            .local_mut()
            .fonts
            .name_to_check(&row, "Alice")
            .is_none()
    );

    let rescaled = |booted: &mut Booted, factor: f32| {
        booted
            .daemon
            .update(UiMessage::WindowLifecycle(LifecycleEvent::Window(
                id,
                window::Event::Rescaled(factor),
            )));
    };
    let pass_all = |booted: &mut Booted| {
        let fonts = &mut booted.daemon.local_mut().fonts;
        while let Some((font, name, scale)) = fonts.name_to_check(&row, "Alice") {
            fonts.update(FontMessage::NameChecked {
                hash: font.hash,
                name,
                scale_bits: scale.to_bits(),
                ok: true,
                retry: false,
            });
        }
    };
    // The answer: factor 1. Checked at it, the name is in its font.
    rescaled(&mut booted, 1.0);
    pass_all(&mut booted);
    assert_eq!(
        booted.daemon.local().fonts.font_for_name(&row, "Alice"),
        in_font
    );
    // Moved to a 2x monitor: the first frame after the `Rescaled` is in the default font.
    rescaled(&mut booted, 2.0);
    assert_eq!(
        booted.daemon.local().fonts.font_for_name(&row, "Alice"),
        None
    );
    pass_all(&mut booted);
    assert_eq!(
        booted.daemon.local().fonts.font_for_name(&row, "Alice"),
        in_font
    );
    // Back on the 1x monitor (and on the 2x again): both checked already, the font at once.
    rescaled(&mut booted, 1.0);
    assert_eq!(
        booted.daemon.local().fonts.font_for_name(&row, "Alice"),
        in_font
    );
    rescaled(&mut booted, 2.0);
    assert_eq!(
        booted.daemon.local().fonts.font_for_name(&row, "Alice"),
        in_font
    );
    // A zoom change asks again at the zoom times both factors.
    booted.zoom(150);
    assert_eq!(
        booted.daemon.local().fonts.font_for_name(&row, "Alice"),
        None
    );
    pass_all(&mut booted);
    assert_eq!(
        booted.daemon.local().fonts.font_for_name(&row, "Alice"),
        in_font
    );
}
