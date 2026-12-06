//! `RfdDialogs::save_file` (#1211) against a fake `org.freedesktop.portal.FileChooser` on a
//! private bus: the real `rfd` 0.18 portal back end, so what is proven is what the client runs.
//!
//! - the portal answers with a file (response 0): `Chosen`, the suggested name sent as
//!   `current_name`;
//! - the user closes the dialog (response 1): `Cancelled`;
//! - the portal answers "ended in another way" (response 2): `Cancelled` too, which is the
//!   limit of what `rfd` lets anyone see (it reads every code but 0 as a cancel);
//! - no portal on the bus and no `zenity` to fall back on: `Unavailable`, which `rfd` only
//!   tells through its `log` error records (`dialogs::note_log_error`).
//!
//! Nothing can reach the desktop: the process's session bus is the private one (the bus
//! activates no service), `PATH` holds no `zenity`, and no display is set. The cases share
//! the process's environment, so they run in one test, one after the other. Needs
//! `dbus-daemon` and `libdbus-1` (Debian/Ubuntu packages `dbus`, `libdbus-1-3`).
#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use flaxative_platform::dialogs::{RfdDialogs, note_log_error};
use flaxative_ui::files::{Dialogs, SaveTarget};
use zbus::message::Header;
use zbus::wire::{OwnedObjectPath, OwnedVariant, Variant};
use zbus::{Connection, interface};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";

/// A private bus: the daemon is killed when this is dropped.
struct Bus {
    daemon: Child,
    address: String,
    _dir: tempfile::TempDir,
}

impl Bus {
    fn start() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        // No <servicedir>: nothing is activated, the desktop's portal included.
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir={}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
            dir.path().display()
        );
        let config_path = dir.path().join("bus.conf");
        std::fs::write(&config_path, config).expect("write bus config");
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config_path.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("dbus-daemon runs (Debian/Ubuntu package `dbus`)");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("stdout"))
            .read_line(&mut address)
            .expect("the bus address");
        let address = address.trim().to_owned();
        assert!(!address.is_empty(), "dbus-daemon printed no address");
        Self {
            daemon,
            address,
            _dir: dir,
        }
    }

    fn connect(&self) -> Connection {
        zbus::block_on(zbus::connection::Builder::address(self.address.as_str()).build())
            .expect("connect to the private bus")
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

/// The fake's answer to the next `SaveFile`: the response code and the chosen file's URI.
#[derive(Default)]
struct Fake {
    answer: Mutex<(u32, Option<String>)>,
    /// The `current_name` of each `SaveFile`.
    names: Mutex<Vec<String>>,
}

struct FileChooser(Arc<Fake>);

#[interface(name = "org.freedesktop.portal.FileChooser")]
impl FileChooser {
    async fn save_file(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        _parent_window: String,
        _title: String,
        options: HashMap<String, OwnedVariant>,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        let text = |key: &str| {
            options
                .get(key)
                .and_then(|value| value.try_clone().ok())
                .and_then(|value| String::try_from(value).ok())
        };
        // `current_name` is a byte string (`ay`) in the portal's interface; rfd sends a
        // string, as xdg-desktop-portal accepts.
        if let Some(name) = text("current_name") {
            self.0.names.lock().expect("names").push(name);
        }
        let token = text("handle_token").unwrap_or_else(|| "t".to_owned());
        let sender = header
            .sender()
            .map(|sender| sender.as_str().to_owned())
            .unwrap_or_default();
        let request = format!(
            "{PATH}/request/{}/{token}",
            sender.trim_start_matches(':').replace('.', "_")
        );
        let (code, uri) = self.0.answer.lock().expect("answer").clone();
        let mut results: HashMap<&str, Variant<'_>> = HashMap::new();
        if let Some(uri) = &uri {
            results.insert("uris", Variant::from(vec![uri.as_str()]));
        }
        conn.emit_signal(
            Some(sender.as_str()),
            request.as_str(),
            "org.freedesktop.portal.Request",
            "Response",
            &(code, results),
        )
        .await
        .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        OwnedObjectPath::try_from(request)
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))
    }
}

/// `rfd`'s `log` records, handed on as the application's bridge does.
struct Bridge;

impl log::Log for Bridge {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        if record.level() == log::Level::Error {
            note_log_error(record.target());
        }
    }

    fn flush(&self) {}
}

fn save(suggested: &str) -> SaveTarget {
    zbus::block_on(RfdDialogs::new().save_file(suggested.to_owned()))
}

#[test]
fn the_save_dialog_tells_a_choice_a_cancel_and_no_dialog_apart() {
    let bus = Bus::start();
    let no_programs = tempfile::tempdir().expect("an empty PATH");
    // SAFETY: this is the only test of this binary, and nothing else runs yet: no other
    // thread reads the environment while it is changed.
    unsafe {
        std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus.address);
        std::env::set_var("PATH", no_programs.path());
        std::env::remove_var("DISPLAY");
        std::env::remove_var("WAYLAND_DISPLAY");
    }
    log::set_logger(&Bridge).expect("the only logger");
    log::set_max_level(log::LevelFilter::Debug);

    // No portal on the bus yet: `SaveFile` fails, `zenity` cannot start.
    assert_eq!(save("photo.png"), SaveTarget::Unavailable);

    let fake = Arc::new(Fake::default());
    let portal = bus.connect();
    zbus::block_on(async {
        portal
            .object_server()
            .at(PATH, FileChooser(Arc::clone(&fake)))
            .await
            .expect("serve the file chooser");
        portal.request_name(PORTAL).await.expect("own the name");
    });

    *fake.answer.lock().expect("answer") =
        (0, Some("file:///tmp/chosen/photo%20(1).png".to_owned()));
    assert_eq!(
        save("photo.png"),
        SaveTarget::Chosen("/tmp/chosen/photo (1).png".into())
    );
    assert_eq!(*fake.names.lock().expect("names"), ["photo.png"]);

    *fake.answer.lock().expect("answer") = (1, None);
    assert_eq!(save("photo.png"), SaveTarget::Cancelled);

    *fake.answer.lock().expect("answer") = (2, None);
    assert_eq!(
        save("photo.png"),
        SaveTarget::Cancelled,
        "rfd reads response 2 as a cancel; if this changes, the client can tell it apart"
    );
}
