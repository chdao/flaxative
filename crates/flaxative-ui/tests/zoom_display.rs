//! `scale_factor_is_zoom_times_the_monitors` (Settings plan Task 11, spec §7.3) and
//! `a_zoom_change_keeps_the_window_size` (#1214): the client's real window, floating in a
//! private display whose 2560 x 1440 output is at scale 2, with the zoom at 150 % and a
//! window saved at 800 x 600 (as at zoom 100 %). It opens at 800 x 600 in sway's logical
//! pixels (1600 x 1200 physical), and the size the shell reports (iced's content size, physical / (2 × 1.5),
//! times the zoom) is sway's, so iced draws at the zoom times the monitor's own factor and
//! the saved size is the zoom's no more. The zoom then goes to 100 % on the open window:
//! sway's size of it stays, and any size reported stays 800 x 600.
//!
//! Opt-in, and only inside a display server `tools/overlay-private-display.sh` started (never
//! the desktop it was run from); the software renderer only (no GPU is opened):
//!
//! ```text
//! OVERLAY_DISPLAY_SIZE=2560x1440 OVERLAY_SWAY_CONFIG=$'output * scale 2\ndefault_border none' \
//!   ICED_BACKEND=tiny-skia \
//!   FLUXER_ZOOM_DISPLAY_TEST=1 tools/overlay-private-display.sh sway -- \
//!   cargo test -p flaxative-ui --test zoom_display
//! ```
//!
//! Without `FLUXER_ZOOM_DISPLAY_TEST=1` it does nothing. It has its own `main` (no test
//! harness): winit opens its event loop only on the main thread.

mod display {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use flaxative_core::persist::PersistResult;
    use flaxative_core::shell::{ShellAction, WindowRequest};
    use flaxative_core::voice::SoundBytes;
    use flaxative_core::{App, CoreConfig, CoreEvent, LocalSettings, UserAction};
    use flaxative_ui::app::Services;
    use flaxative_ui::files::{FileError, SoundFileReader};
    use flaxative_video::FrameBus;
    use iced::futures::future::BoxFuture;
    use tokio::sync::{mpsc, watch};
    use url::Url;
    use uuid::Uuid;

    /// The opt-in switch.
    const OPT_IN: &str = "FLUXER_ZOOM_DISPLAY_TEST";
    /// The output scale the command gives sway (`output * scale 2`).
    const MONITOR: f32 = 2.0;
    /// The zoom of the store, in percent.
    const ZOOM: u16 = 150;
    /// The saved window size, in the monitor's logical pixels: 1600 x 1200 physical at scale
    /// 2, inside the private display's 2560 x 1440 output (`OVERLAY_DISPLAY_SIZE`), and not
    /// below the smallest window (800 x 600, #939).
    const SAVED: (u32, u32) = (800, 600);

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

    /// Why the test may not run here, when opted in.
    fn refusal() -> Option<String> {
        let get = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        if get("OVERLAY_INHERITED_SET").as_deref() != Some("1") {
            return Some("not inside tools/overlay-private-display.sh".to_owned());
        }
        if get("PRIVATE_DISPLAY_KIND").as_deref() != Some("sway") {
            return Some("run it in the script's sway display".to_owned());
        }
        let Some(wayland) = get("WAYLAND_DISPLAY") else {
            return Some("the private display has no Wayland socket".to_owned());
        };
        let runtime = get("XDG_RUNTIME_DIR").unwrap_or_default();
        let socket = if wayland.starts_with('/') {
            wayland
        } else {
            format!("{runtime}/{wayland}")
        };
        if get("OVERLAY_INHERITED_WAYLAND").is_some_and(|inherited| inherited == socket) {
            return Some("the Wayland socket is the inherited one".to_owned());
        }
        if get("DISPLAY").is_some() && get("DISPLAY") == get("OVERLAY_INHERITED_DISPLAY") {
            return Some("DISPLAY is the inherited one".to_owned());
        }
        if get("ICED_BACKEND").as_deref() != Some("tiny-skia") {
            return Some("set ICED_BACKEND=tiny-skia: no GPU is opened".to_owned());
        }
        None
    }

    /// A logged-out store whose local settings say `zoom`.
    fn store(zoom: u16) -> App {
        let mut app = App::new(CoreConfig::new(
            Url::parse("https://fluxer.test").expect("instance URL"),
        ));
        let mut settings = LocalSettings::new(Uuid::nil(), "token".to_owned());
        settings.appearance.zoom = zoom;
        // As a file written at zoom 100 % (before the zoom existed) saved it.
        settings.window.w = SAVED.0;
        settings.window.h = SAVED.1;
        app.apply(CoreEvent::Persisted(PersistResult::Loaded {
            token: None,
            settings,
            cached_ready: None,
        }));
        app
    }

    /// The sway IPC answer to `swaymsg -t <kind>`, as JSON.
    fn sway(kind: &str) -> serde_json::Value {
        let output = std::process::Command::new("swaymsg")
            .args(["-r", "-t", kind])
            .output()
            .expect("swaymsg runs");
        assert!(output.status.success(), "swaymsg -t {kind} failed");
        serde_json::from_slice(&output.stdout).expect("swaymsg answers JSON")
    }

    /// The client window's content size in sway's logical pixels (physical / output scale),
    /// as the compositor has it: what the user sees, measured outside the client.
    fn sway_window_size() -> Option<(u32, u32)> {
        fn find(node: &serde_json::Value) -> Option<(u32, u32)> {
            if node["app_id"].as_str() == Some(flaxative_ui::app::APP_ID) {
                let rect = &node["window_rect"];
                let size = |key: &str| {
                    rect[key]
                        .as_u64()
                        .and_then(|value| u32::try_from(value).ok())
                };
                return size("width").zip(size("height"));
            }
            ["nodes", "floating_nodes"]
                .iter()
                .filter_map(|key| node[*key].as_array())
                .flatten()
                .find_map(find)
        }
        find(&sway("get_tree"))
    }

    /// What the watcher saw, per phase.
    #[derive(Debug, Default)]
    struct Seen {
        /// The sizes reported at zoom 150 %.
        before: Vec<(u32, u32)>,
        /// sway's size of the window once they settled.
        sway_before: Option<(u32, u32)>,
        /// The sizes reported after the zoom went to 100 % on the open window.
        after: Vec<(u32, u32)>,
        /// sway's size of the window then.
        sway_after: Option<(u32, u32)>,
    }

    pub fn main() {
        if std::env::var(OPT_IN).as_deref() != Ok("1") {
            eprintln!(
                "scale_factor_is_zoom_times_the_monitors: skipped (set {OPT_IN}=1 and run it \
                 through tools/overlay-private-display.sh sway)"
            );
            return;
        }
        if let Some(reason) = refusal() {
            panic!("scale_factor_is_zoom_times_the_monitors refused to run: {reason}");
        }
        let scale = sway("get_outputs")[0]["scale"].as_f64();
        assert_eq!(scale, Some(f64::from(MONITOR)), "the output's scale");
        // Floating, so the window gets the size it asks for (a tiled one gets the output's).
        let floating = std::process::Command::new("swaymsg")
            .arg(format!(
                "for_window [app_id=\"{}\"] floating enable",
                flaxative_ui::app::APP_ID
            ))
            .output()
            .expect("swaymsg runs");
        assert!(floating.status.success(), "swaymsg for_window failed");

        let app = store(ZOOM);
        assert_eq!(flaxative_ui::app::scale_factor(&app), 1.5);
        let (snapshots_tx, snapshots) = watch::channel(flaxative_ui::testing::solo(app));
        let (events, mut received) = mpsc::channel(256);
        // Collects the content sizes the window reports until they settle (2 s after the
        // last), asks sway for the window's size, sets the zoom to 100 % on the open window,
        // collects for 3 s more, asks sway again, then ends the client.
        let watcher = std::thread::spawn(move || {
            let mut seen = Seen::default();
            let mut collect = |sizes: &mut Vec<(u32, u32)>, quiet: Duration, limit: Duration| {
                let deadline = Instant::now() + limit;
                let mut until = Instant::now() + quiet;
                while Instant::now() < deadline && Instant::now() < until {
                    match received.try_recv() {
                        Ok(flaxative_core::ClientEvent::Account(
                            _,
                            CoreEvent::User(UserAction::Shell(ShellAction::Window(
                                WindowRequest::Resized { width, height },
                            ))),
                        )) => {
                            sizes.push((width, height));
                            until = Instant::now() + quiet;
                        }
                        Ok(_) => {}
                        Err(mpsc::error::TryRecvError::Empty) => {
                            std::thread::sleep(Duration::from_millis(20));
                        }
                        Err(mpsc::error::TryRecvError::Disconnected) => break,
                    }
                }
            };
            // Up to 30 s for the window to come; 2 s without a report is settled.
            collect(
                &mut seen.before,
                Duration::from_secs(30),
                Duration::from_secs(30),
            );
            if !seen.before.is_empty() {
                collect(
                    &mut seen.before,
                    Duration::from_secs(2),
                    Duration::from_secs(10),
                );
            }
            seen.sway_before = sway_window_size();
            let _ = snapshots_tx.send(flaxative_ui::testing::solo(store(100)));
            collect(
                &mut seen.after,
                Duration::from_secs(3),
                Duration::from_secs(3),
            );
            seen.sway_after = sway_window_size();
            drop(snapshots_tx);
            seen
        });
        let services = Services::new(Arc::new(NoFiles), FrameBus::new());
        flaxative_ui::app::run(snapshots, events, services).expect("the client runs");
        let seen = watcher.join().expect("the watcher");
        println!("{seen:?}");
        let &(width, height) = seen.before.last().expect("the window reported its size");
        // The saved 800 x 600 (the monitor's logical pixels) opened at that, 1600 x 1200
        // physical, at zoom 150 %: before #1214 it opened at 1200 x 900 (2400 x 1800, more
        // than the output).
        assert_eq!(seen.sway_before, Some(SAVED), "the window's size in sway");
        // The report is the monitor's logical size: iced's content size (physical / (2 × 1.5)
        // = 533 x 400) times the zoom. Were iced's factor not the zoom times the monitor's,
        // it would not match sway's.
        assert!(
            width.abs_diff(SAVED.0) <= 1 && height.abs_diff(SAVED.1) <= 1,
            "{width} x {height} reported: not {SAVED:?}"
        );
        let zoom = f64::from(ZOOM) / 100.0;
        println!(
            "content area {:.0} x {:.0} logical px, factor {}",
            f64::from(width) / zoom,
            f64::from(height) / zoom,
            f64::from(MONITOR) * zoom
        );
        println!("scale_factor_is_zoom_times_the_monitors ... ok");
        // The zoom went to 100 % on the open window: it was not resized.
        assert_eq!(seen.sway_after, seen.sway_before, "resized by the zoom");
        assert!(
            seen.after
                .iter()
                .all(|size| size.0.abs_diff(SAVED.0) <= 1 && size.1.abs_diff(SAVED.1) <= 1),
            "sizes reported after the zoom change: {:?}",
            seen.after
        );
        println!("a_zoom_change_keeps_the_window_size ... ok");
    }
}

fn main() {
    display::main();
}
