//! Which back end shows the overlay on this desktop, or why none can (spec §6.4): a pure
//! function over [`DesktopFacts`], in a fixed order with no silent fallback beyond it; the
//! reason is shown in the settings.

use std::ffi::OsString;

use flaxative_core::overlay::{OverlayBackend, Unavailable};

use super::{FORBID_ENV, forbidden_by};

/// What [`choose`] decides from.
///
/// [`DesktopFacts::from_env`] reads environment variables only. `no_overlay` is the
/// command line's (the caller sets it) and `layer_shell` is learnt from the compositor's
/// registry by the layer-shell back end (Overlay plan Task 7), never here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one fact each, as the environment states them"
)]
pub struct DesktopFacts {
    /// [`FORBID_ENV`](super::FORBID_ENV) is set.
    pub forbidden: bool,
    /// `--no-overlay` was given.
    pub no_overlay: bool,
    /// The client runs on Windows.
    pub windows: bool,
    /// `XDG_CURRENT_DESKTOP` (`KDE`, `GNOME`, `ubuntu:GNOME`, `sway`, `gamescope`, …).
    pub current_desktop: Option<String>,
    /// `GAMESCOPE_WAYLAND_DISPLAY` is set for the client itself: it runs inside gamescope.
    pub gamescope_wayland: bool,
    /// `WAYLAND_DISPLAY` is set.
    pub wayland: bool,
    /// Whether the compositor announces `zwlr_layer_shell_v1`; `None` when not asked. Not
    /// asked, a GNOME session is taken to have none (Mutter does not implement it) and any
    /// other Wayland session to have it.
    pub layer_shell: Option<bool>,
    /// `DISPLAY` is set (an X11 session, or XWayland under a Wayland one).
    pub x11: bool,
}

impl DesktopFacts {
    /// The facts of this process's environment.
    #[must_use]
    pub fn from_env() -> Self {
        Self::from_vars(|name| std::env::var_os(name))
    }

    /// The facts the variables `get` returns state (an empty value is unset).
    #[must_use]
    pub fn from_vars(get: impl Fn(&str) -> Option<OsString>) -> Self {
        let set = |name: &str| get(name).is_some_and(|value| !value.is_empty());
        Self {
            forbidden: forbidden_by(get(FORBID_ENV).as_deref()),
            no_overlay: false,
            windows: cfg!(windows),
            current_desktop: get("XDG_CURRENT_DESKTOP")
                .filter(|value| !value.is_empty())
                .map(|value| value.to_string_lossy().into_owned()),
            gamescope_wayland: set("GAMESCOPE_WAYLAND_DISPLAY"),
            wayland: set("WAYLAND_DISPLAY"),
            layer_shell: None,
            x11: set("DISPLAY"),
        }
    }

    /// Whether `XDG_CURRENT_DESKTOP` names this desktop (one of its `:`-separated names,
    /// ignoring case).
    fn desktop_is(&self, name: &str) -> bool {
        self.current_desktop.as_deref().is_some_and(|desktops| {
            desktops
                .split(':')
                .any(|desktop| desktop.trim().eq_ignore_ascii_case(name))
        })
    }

    fn has_layer_shell(&self) -> bool {
        self.layer_shell
            .unwrap_or_else(|| !self.desktop_is("GNOME"))
    }
}

/// What [`choose`] decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Choice {
    /// This back end shows the overlay.
    Backend {
        backend: OverlayBackend,
        /// The settings say "Experimental" (X11 through XWayland on a Wayland desktop).
        experimental: bool,
    },
    /// None can, for this reason.
    Unavailable(Unavailable),
}

/// The back end for this desktop (spec §6.4), in this order:
///
/// 1. forbidden → [`Unavailable::Forbidden`]; `--no-overlay` → [`Unavailable::Off`];
/// 2. Windows → the layered window;
/// 3. a gamescope session → [`Unavailable::GamescopeSession`];
/// 4. Wayland with layer-shell → layer-shell;
/// 5. GNOME on Wayland → [`Unavailable::Gnome`] (the XWayland fallback was not shown working,
///    spikes §2); another Wayland desktop with an X display → X11, experimental; an X11
///    session → X11;
/// 6. otherwise → [`Unavailable::NoDisplay`].
#[must_use]
pub fn choose(facts: &DesktopFacts) -> Choice {
    let backend = |backend, experimental| Choice::Backend {
        backend,
        experimental,
    };
    if facts.forbidden {
        return Choice::Unavailable(Unavailable::Forbidden);
    }
    if facts.no_overlay {
        return Choice::Unavailable(Unavailable::Off);
    }
    if facts.windows {
        return backend(OverlayBackend::Windows, false);
    }
    if facts.gamescope_wayland || facts.desktop_is("gamescope") {
        return Choice::Unavailable(Unavailable::GamescopeSession);
    }
    if facts.wayland {
        if facts.has_layer_shell() {
            return backend(OverlayBackend::LayerShell, false);
        }
        if facts.desktop_is("GNOME") {
            return Choice::Unavailable(Unavailable::Gnome);
        }
        if facts.x11 {
            return backend(OverlayBackend::X11, true);
        }
        return Choice::Unavailable(Unavailable::NoDisplay);
    }
    if facts.x11 {
        return backend(OverlayBackend::X11, false);
    }
    Choice::Unavailable(Unavailable::NoDisplay)
}
