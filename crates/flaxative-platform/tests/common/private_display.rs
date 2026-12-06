//! The guard of the overlay's opt-in private-display tests (Overlay plan, Global Constraints;
//! spec §13): a back end may be run by a test only inside a display server that
//! `tools/overlay-private-display.sh` started for that run, never on the desktop the shell
//! was started from.
//!
//! A test calls [`require`] first: without `FLUXER_OVERLAY_TESTS=1` it is skipped; with it,
//! it runs only when the script's environment is there and the display it would use is not
//! the inherited one the script recorded (`OVERLAY_INHERITED_*`). Anything else is a
//! refusal, which fails the test before any connection is made.
//!
//! ```text
//! FLUXER_OVERLAY_TESTS=1 tools/overlay-private-display.sh sway -- \
//!     cargo test -p flaxative-platform --test overlay_layer_shell
//! ```

use std::path::{Path, PathBuf};

/// The opt-in switch of the private-display tests.
pub const OPT_IN_ENV: &str = "FLUXER_OVERLAY_TESTS";

/// The private display a test may use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrivateDisplay {
    /// The script's kind: `xvfb`, `kwin-x11`, `sway`, `kwin`, `mutter`.
    pub kind: String,
    /// The private Wayland socket, as a path.
    pub wayland: Option<PathBuf>,
    /// The private X display.
    pub x11: Option<String>,
}

/// What the guard decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Guard {
    /// Not opted in (or the forbid switch is set): the test does nothing.
    Skip(String),
    /// Opted in, but not inside a private display: the test fails without connecting.
    Refuse(String),
    /// Inside a private display.
    Run(PrivateDisplay),
}

/// The guard over the process environment.
#[must_use]
pub fn guard() -> Guard {
    guard_from(|name| std::env::var(name).ok())
}

/// The private display, or `None` when the test is skipped (with a line saying why).
///
/// # Panics
///
/// When the guard refuses: the test was opted in outside a private display.
#[must_use]
pub fn require() -> Option<PrivateDisplay> {
    match guard() {
        Guard::Skip(reason) => {
            eprintln!("skipped: {reason}");
            None
        }
        Guard::Refuse(reason) => panic!("refused to run an overlay test: {reason}"),
        Guard::Run(display) => Some(display),
    }
}

/// The guard over the variables `get` returns (empty values count as unset).
pub fn guard_from(get: impl Fn(&str) -> Option<String>) -> Guard {
    let get = |name: &str| get(name).filter(|value| !value.is_empty());
    if get(OPT_IN_ENV).as_deref() != Some("1") {
        return Guard::Skip(format!(
            "set {OPT_IN_ENV}=1 and run through tools/overlay-private-display.sh"
        ));
    }
    if get("FLUXER_OVERLAY_FORBID").is_some_and(|value| value != "0") {
        return Guard::Skip("FLUXER_OVERLAY_FORBID is set: every back end refuses".to_owned());
    }
    if get("OVERLAY_INHERITED_SET").as_deref() != Some("1") {
        return Guard::Refuse("not inside tools/overlay-private-display.sh".to_owned());
    }
    let Some(kind) = get("PRIVATE_DISPLAY_KIND") else {
        return Guard::Refuse("no PRIVATE_DISPLAY_KIND: not inside the script".to_owned());
    };
    let runtime = get("XDG_RUNTIME_DIR");
    let inherited_runtime = get("OVERLAY_INHERITED_RUNTIME");
    if runtime.is_some() && runtime == inherited_runtime {
        return Guard::Refuse("the runtime directory is the inherited one".to_owned());
    }
    let wayland = get("WAYLAND_DISPLAY").map(|name| {
        let path = Path::new(&name);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            Path::new(runtime.as_deref().unwrap_or("")).join(path)
        }
    });
    let x11 = get("DISPLAY");
    if wayland.is_none() && x11.is_none() {
        return Guard::Refuse("no private display is set".to_owned());
    }
    if let (Some(wayland), Some(inherited)) = (&wayland, get("OVERLAY_INHERITED_WAYLAND"))
        && wayland == Path::new(&inherited)
    {
        return Guard::Refuse("WAYLAND_DISPLAY is the inherited one".to_owned());
    }
    if let (Some(x11), Some(inherited)) = (&x11, get("OVERLAY_INHERITED_DISPLAY"))
        && x_display(x11) == x_display(&inherited)
    {
        return Guard::Refuse("DISPLAY is the inherited one".to_owned());
    }
    Guard::Run(PrivateDisplay { kind, wayland, x11 })
}

/// An X display name without its screen and with the local host spelt one way: `:0`,
/// `:0.1`, `unix:0` are all `:0`.
fn x_display(name: &str) -> String {
    let Some((host, rest)) = name.rsplit_once(':') else {
        return name.to_owned();
    };
    let number = rest.split('.').next().unwrap_or(rest);
    let host = if host == "unix" || host == "localhost" {
        ""
    } else {
        host
    };
    format!("{host}:{number}")
}
