//! What `appearance::AppearanceReader` (#1201, #1227) logs when the settings portal cannot be
//! reached: one line, at info, naming the D-Bus error only (never the bus's address, which
//! holds the user's runtime directory). One test, so the process's log is its alone. Private
//! buses only, as in `appearance_bus.rs`.
#![cfg(target_os = "linux")]

use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flaxative_platform::appearance::{AppearanceReader, Source};

#[path = "common/private_bus.rs"]
#[allow(
    dead_code,
    reason = "the log test needs no portal, so no connection of its own"
)]
mod private_bus;

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("log").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn read_with(address: &str) {
    let reader = AppearanceReader::start(Source::Bus(address.to_owned()));
    assert!(reader.wait_read(Duration::from_secs(10)));
    assert_eq!(*reader.scheme().expect("scheme").borrow(), None);
    assert_eq!(*reader.reduced_motion().expect("motion").borrow(), None);
    reader.stop();
}

#[test]
fn an_unreachable_portal_is_logged_once_without_the_address() {
    let capture = Capture::default();
    let writer = capture.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish();
    tracing::subscriber::set_global_default(subscriber).expect("the only subscriber");

    // A bus without a portal: four keys fail to read, one line.
    let bus = private_bus::Bus::start();
    read_with(&bus.address);
    // No bus at all.
    let dir = tempfile::tempdir().expect("temp dir");
    let missing = format!("unix:path={}", dir.path().join("no-bus").display());
    read_with(&missing);

    let log = String::from_utf8(capture.0.lock().expect("log").clone()).expect("UTF-8");
    let lines: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("settings portal does not answer"))
        .collect();
    assert_eq!(lines.len(), 2, "one line per reader: {log}");
    assert!(lines.iter().all(|line| line.contains("INFO")), "{log}");
    assert!(
        lines[0].contains("org.freedesktop.DBus.Error.ServiceUnknown"),
        "{log}"
    );
    assert!(lines[1].contains("no session bus"), "{log}");
    for secret in [bus.address.as_str(), missing.as_str()] {
        assert!(!log.contains(secret), "the address is not logged: {log}");
    }
    let path = dir.path().display().to_string();
    assert!(!log.contains(&path), "{log}");
}
