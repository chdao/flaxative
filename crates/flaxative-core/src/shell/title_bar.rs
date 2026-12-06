//! Whose title bar the window has (#1500): the client's own, drawn in its theme
//! (`flaxative-ui`'s `widgets::title_bar`), or the desktop's, as before the client drew one.
//!
//! "Use the system title bar" (Appearance → Window) is this machine's
//! `[appearance] system_title_bar`; while the user has not chosen, the desktop decides: a
//! tiling window manager (which draws or forbids decorations itself) gets the system's, every
//! other desktop the client's. Nothing here reads the environment: the shell reads
//! `XDG_CURRENT_DESKTOP` and `XDG_SESSION_DESKTOP` and hands them to [`tiling_desktop`].

/// The tiling window managers that draw or forbid decorations themselves, as they name
/// themselves in `XDG_CURRENT_DESKTOP` or `XDG_SESSION_DESKTOP` (compared without case).
pub const TILING_DESKTOPS: [&str; 10] = [
    "sway", "i3", "hyprland", "river", "niri", "dwm", "bspwm", "qtile", "awesome", "xmonad",
];

/// Whether the desktop is one of [`TILING_DESKTOPS`]: `current` is `XDG_CURRENT_DESKTOP` (a
/// colon-separated list, any of whose names counts), `session` is `XDG_SESSION_DESKTOP` (one
/// name). Unset, empty or anything else is not.
#[must_use]
pub fn tiling_desktop(current: Option<&str>, session: Option<&str>) -> bool {
    current
        .into_iter()
        .flat_map(|current| current.split(':'))
        .chain(session)
        .map(str::trim)
        .any(|name| {
            TILING_DESKTOPS
                .iter()
                .any(|tiling| name.eq_ignore_ascii_case(tiling))
        })
}

/// Whether the window has the system's title bar: the user's choice (`stored`, this machine's
/// `[appearance] system_title_bar`) when made, else on under a tiling window manager
/// (`tiling`, [`tiling_desktop`]) and off everywhere else.
#[must_use]
pub fn uses_system_title_bar(stored: Option<bool>, tiling: bool) -> bool {
    stored.unwrap_or(tiling)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiling_window_managers_are_found_in_either_variable() {
        for name in TILING_DESKTOPS {
            assert!(
                tiling_desktop(Some(name), None),
                "{name} in the current desktop"
            );
            assert!(tiling_desktop(None, Some(name)), "{name} as the session");
        }
        // As they spell themselves.
        assert!(tiling_desktop(Some("Hyprland"), Some("hyprland")));
        assert!(tiling_desktop(Some("sway"), None));
        assert!(tiling_desktop(None, Some("i3")));
        assert!(tiling_desktop(Some("niri"), None));
        assert!(tiling_desktop(Some("XMonad"), None));
    }

    #[test]
    fn any_name_of_the_current_desktop_list_counts() {
        assert!(tiling_desktop(Some("wlroots:sway"), None));
        assert!(tiling_desktop(Some("river:wlroots"), None));
        assert!(tiling_desktop(Some("X-Generic: i3 "), None));
    }

    #[test]
    fn floating_desktops_and_nothing_are_not_tiling() {
        assert!(!tiling_desktop(None, None));
        assert!(!tiling_desktop(Some(""), Some("")));
        assert!(!tiling_desktop(Some("KDE"), Some("plasmawayland")));
        assert!(!tiling_desktop(Some("ubuntu:GNOME"), Some("ubuntu")));
        assert!(!tiling_desktop(Some("XFCE"), Some("xfce")));
        assert!(
            !tiling_desktop(Some("Hyprland-like"), None),
            "a whole name only"
        );
        assert!(!tiling_desktop(Some("swayfx2"), None));
    }

    #[test]
    fn the_choice_wins_over_the_desktop() {
        assert!(!uses_system_title_bar(None, false));
        assert!(uses_system_title_bar(None, true));
        assert!(uses_system_title_bar(Some(true), false));
        assert!(!uses_system_title_bar(Some(false), true));
        assert!(uses_system_title_bar(Some(true), true));
        assert!(!uses_system_title_bar(Some(false), false));
    }
}
