//! Without a display the client says so and exits with status 1 (#98), instead of iced
//! panicking while it creates its event loop (status 101, a panic report). Runs the binary in
//! a scratch home with `--devserver`, so no real folder, session or server is touched.
#![cfg(target_os = "linux")]

use std::process::Command;

#[test]
fn exits_with_status_1_and_a_message() {
    let home = tempfile::tempdir().expect("temp dir");
    let runtime = home.path().join("run");
    std::fs::create_dir_all(&runtime).expect("runtime dir");
    for (name, wayland, display, expected) in [
        ("nothing set", None, None, "no display"),
        (
            "a Wayland socket that is not there",
            Some("wayland-missing"),
            Some(":0"),
            "cannot connect to the Wayland compositor",
        ),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_flaxative"));
        command
            .arg("--devserver")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", home.path().join("config"))
            .env("XDG_DATA_HOME", home.path().join("data"))
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("XDG_RUNTIME_DIR", &runtime)
            .env("FLUXER_NO_DESKTOP_NOTIFICATIONS", "1");
        if let Some(wayland) = wayland {
            command.env("WAYLAND_DISPLAY", wayland);
        }
        if let Some(display) = display {
            command.env("DISPLAY", display);
        }
        let output = command.output().expect("the client runs");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{name}: {stderr}");
        assert!(stderr.contains(expected), "{name}: {stderr}");
        assert!(!stderr.contains("panicked"), "{name}: {stderr}");
    }
}
