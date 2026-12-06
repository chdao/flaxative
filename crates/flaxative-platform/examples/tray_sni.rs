//! Desktop shell 2 (spike), manual check of the Linux tray: a StatusNotifierItem through `ksni`
//! with a three-row menu (a row, a radio group in a submenu, a last row) and a pixmap icon.
//! It prints what the desktop sends (clicks with their activation token, menu rows, the watcher
//! coming and going) and ends on "Quit Flaxative" or after two minutes.
//!
//! ```text
//! cargo run -p flaxative-platform --example tray_sni
//! ```
//!
//! It puts an icon in the panel of the session it runs in: run it at a desktop, by hand.
//! `DBUS_SESSION_BUS_ADDRESS` chooses the bus, as for any session-bus client.

#[cfg(all(unix, not(target_os = "macos")))]
fn main() {
    linux::run();
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
fn main() {
    eprintln!("The StatusNotifierItem tray is Linux only.");
}

#[cfg(all(unix, not(target_os = "macos")))]
mod linux {
    use std::sync::mpsc;
    use std::time::Duration;

    use ksni::blocking::TrayMethods;
    use ksni::menu::{RadioGroup, RadioItem, StandardItem, SubMenu};

    /// How long the example runs without "Quit Flaxative".
    const RUN_FOR: Duration = Duration::from_secs(120);
    const STATUSES: [&str; 4] = ["Online", "Idle", "Do Not Disturb", "Invisible"];

    struct ExampleTray {
        status: usize,
        quit: mpsc::Sender<()>,
    }

    /// A disc in the client's accent colour on a transparent square, ARGB32 in network byte
    /// order as StatusNotifierItem wants it.
    fn disc(size: i32) -> ksni::Icon {
        let mut data = Vec::with_capacity((size * size * 4) as usize);
        let centre = (size as f32 - 1.0) / 2.0;
        let radius = size as f32 / 2.0;
        for y in 0..size {
            for x in 0..size {
                let distance = ((x as f32 - centre).powi(2) + (y as f32 - centre).powi(2)).sqrt();
                let alpha = if distance <= radius { 0xff } else { 0x00 };
                data.extend_from_slice(&[alpha, 0x58, 0x65, 0xf2]);
            }
        }
        ksni::Icon {
            width: size,
            height: size,
            data,
        }
    }

    impl ksni::Tray for ExampleTray {
        fn id(&self) -> String {
            "flaxative".to_owned()
        }

        fn title(&self) -> String {
            "Flaxative".to_owned()
        }

        fn category(&self) -> ksni::Category {
            ksni::Category::Communications
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            [16, 22, 24, 32, 48, 64].into_iter().map(disc).collect()
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip {
                title: "Flaxative".to_owned(),
                ..Default::default()
            }
        }

        fn activate(&mut self, x: i32, y: i32) {
            // The token may arrive just after the click (KDE): `ksni` attaches one that comes
            // within its grace period to the running event.
            let token = ksni::current_xdg_activation_token();
            println!(
                "Activate at ({x}, {y}), activation token: {}",
                if token.is_some() { "yes" } else { "no" }
            );
        }

        fn secondary_activate(&mut self, x: i32, y: i32) {
            println!("SecondaryActivate at ({x}, {y})");
        }

        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            vec![
                StandardItem {
                    label: "Show Flaxative".to_owned(),
                    activate: Box::new(|_: &mut Self| println!("Menu: Show Flaxative")),
                    ..Default::default()
                }
                .into(),
                ksni::MenuItem::Separator,
                SubMenu {
                    label: "Status".to_owned(),
                    submenu: vec![
                        RadioGroup {
                            selected: self.status,
                            select: Box::new(|tray: &mut Self, index| {
                                tray.status = index;
                                println!("Menu: Status {}", STATUSES[index]);
                            }),
                            options: STATUSES
                                .iter()
                                .map(|label| RadioItem {
                                    label: (*label).to_owned(),
                                    ..Default::default()
                                })
                                .collect(),
                        }
                        .into(),
                    ],
                    ..Default::default()
                }
                .into(),
                ksni::MenuItem::Separator,
                StandardItem {
                    label: "Quit Flaxative".to_owned(),
                    activate: Box::new(|tray: &mut Self| {
                        println!("Menu: Quit Flaxative");
                        let _ = tray.quit.send(());
                    }),
                    ..Default::default()
                }
                .into(),
            ]
        }

        fn watcher_online(&self) {
            println!("The StatusNotifierWatcher is back: registered again");
        }

        fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
            println!("The StatusNotifierWatcher is gone ({reason:?}); waiting for it");
            true
        }
    }

    pub fn run() {
        let (quit_tx, quit_rx) = mpsc::channel();
        let tray = ExampleTray {
            status: 0,
            quit: quit_tx,
        };
        // Strict, so that the example says what is missing (no watcher, no host); the client
        // will wait for the panel instead (`assume_sni_available`, see the README).
        let handle = match tray.spawn() {
            Ok(handle) => handle,
            Err(error) => {
                println!("No tray here: {error}");
                return;
            }
        };
        println!("Tray registered; click it, open its menu, or choose Quit Flaxative.");
        let _ = quit_rx.recv_timeout(RUN_FOR);
        handle.shutdown().wait();
    }
}
