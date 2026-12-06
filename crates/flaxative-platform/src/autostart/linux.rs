//! The XDG autostart entry, `$XDG_CONFIG_HOME/autostart/flaxative.desktop`, as the original's
//! `D/Autostart.ts` (fluxer-soundboard ba98441b4, AGPL-3.0-or-later): the file of `:362-381`,
//! the state of `:472-483`, the command parsing of `:307-360`.
//!
//! It compiles on every OS (the tests run everywhere); only Linux and the BSDs use it.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use flaxative_core::shell::{AutostartState, AutostartUnavailable};

use super::{AUTOSTART_ARG, Autostart, not_offered, safe_executable, unsafe_path};
use crate::desktop_entry::linux::{
    GENERATED_MARKER, escape_value, is_executable_file, main_group_value, quote_exec_arg,
    write_atomically,
};
use crate::desktop_entry::{DESKTOP_FILE, Launch, XdgDirs};
use crate::{APP_DISPLAY_NAME, APP_ID};

/// The entry in the user's autostart folder.
#[derive(Debug, Clone)]
pub struct LinuxAutostart {
    path: PathBuf,
    unavailable: Option<AutostartUnavailable>,
}

impl LinuxAutostart {
    /// The entry under `dirs.config_home`; `unavailable` is why autostart is not offered for
    /// this build ([`super::unavailable_reason`]), `None` when it is.
    #[must_use]
    pub fn new(dirs: XdgDirs, unavailable: Option<AutostartUnavailable>) -> Self {
        Self {
            path: dirs.config_home.join("autostart").join(DESKTOP_FILE),
            unavailable,
        }
    }

    /// `$XDG_CONFIG_HOME/autostart/flaxative.desktop`.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read(&self) -> Option<String> {
        match fs::read_to_string(&self.path) {
            Ok(contents) => Some(contents),
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    tracing::debug!(%error, "cannot read the autostart entry");
                }
                None
            }
        }
    }
}

impl Autostart for LinuxAutostart {
    fn state(&self) -> AutostartState {
        if let Some(reason) = self.unavailable {
            return AutostartState::Unavailable(reason);
        }
        self.read()
            .map_or(AutostartState::Off, |contents| entry_state(&contents))
    }

    fn enable(&self, launch: &Launch) -> io::Result<()> {
        if self.unavailable.is_some() || !launch.installed {
            return Err(not_offered());
        }
        let exec = safe_executable(launch)?;
        if !exec.starts_with('/') {
            return Err(unsafe_path());
        }
        let desired = contents(exec);
        let existing = self.read();
        if existing.as_deref() == Some(desired.as_str()) {
            return Ok(());
        }
        // Turned off in the desktop's autostart settings: the user's choice there, never
        // overwritten (as Windows' "Startup apps"; #926).
        if existing.as_deref().is_some_and(disabled_by_desktop) {
            tracing::info!("the autostart entry is turned off by the desktop; leaving it");
            return Ok(());
        }
        if let Some(dir) = self.path.parent() {
            create_private_dir(dir)?;
        }
        write_atomically(&self.path, &desired)?;
        tracing::info!("wrote the autostart entry");
        Ok(())
    }

    fn disable(&self) -> io::Result<()> {
        let Some(contents) = self.read() else {
            return Ok(());
        };
        if !is_ours(&contents) {
            tracing::info!("the autostart entry was not written by the client; leaving it");
            return Ok(());
        }
        match fs::remove_file(&self.path) {
            Ok(()) => {
                tracing::info!("removed the autostart entry");
                Ok(())
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

/// The entry for `exec` (`D/Autostart.ts:362-381`, with this client's names).
fn contents(exec: &str) -> String {
    let exec_line = format!("{} {AUTOSTART_ARG}", quote_exec_arg(exec));
    [
        "[Desktop Entry]".to_owned(),
        GENERATED_MARKER.to_owned(),
        "Type=Application".to_owned(),
        format!("Name={}", escape_value(APP_DISPLAY_NAME)),
        format!("Comment={}", escape_value(APP_DISPLAY_NAME)),
        format!("Exec={}", escape_value(&exec_line)),
        format!("TryExec={}", escape_value(exec)),
        "Terminal=false".to_owned(),
        "Categories=Network;InstantMessaging;".to_owned(),
        format!("StartupWMClass={APP_ID}"),
        "SingleMainWindow=true".to_owned(),
        "X-GNOME-Autostart-enabled=true".to_owned(),
        "StartupNotify=false".to_owned(),
        String::new(),
    ]
    .join("\n")
}

/// The state an entry's text gives (`D/Autostart.ts:472-483`): `Hidden=true` or
/// `X-GNOME-Autostart-enabled=false` → turned off by the desktop's autostart settings
/// (`DisabledBySystem`, which the repair of `:579-591` leaves alone; #926); its command
/// (`TryExec`, else the first word of `Exec`) gone, or none at all → stale.
fn entry_state(contents: &str) -> AutostartState {
    if disabled_by_desktop(contents) {
        return AutostartState::DisabledBySystem;
    }
    let command = main_group_value(contents, "TryExec")
        .filter(|value| !value.is_empty())
        .map(unescape_value)
        .or_else(|| exec_command(&unescape_value(main_group_value(contents, "Exec")?)));
    match command {
        Some(command) if command_exists(&command) => AutostartState::On,
        _ => AutostartState::Stale,
    }
}

/// The desktop turned the entry off: `Hidden=true` (the XDG autostart spec's "deleted"), or
/// GNOME's `X-GNOME-Autostart-enabled=false` (`D/Autostart.ts` `desktopEntryBoolean`,
/// `desktopEntryDisabled`).
fn disabled_by_desktop(contents: &str) -> bool {
    main_group_value(contents, "Hidden").is_some_and(|value| value.eq_ignore_ascii_case("true"))
        || main_group_value(contents, "X-GNOME-Autostart-enabled")
            .is_some_and(|value| value.eq_ignore_ascii_case("false"))
}

/// An entry this client wrote: our marker, and `Exec` ending in `--autostart` (the desktop
/// entry of `desktop_entry` carries the same marker and may be copied here by the desktop's
/// autostart settings; that copy is the user's).
fn is_ours(contents: &str) -> bool {
    contents.lines().any(|line| line.trim() == GENERATED_MARKER)
        && main_group_value(contents, "Exec")
            .is_some_and(|exec| exec.ends_with(&format!(" {AUTOSTART_ARG}")))
}

/// A desktop entry string value's escapes undone (`\\`, `\n`, `\t`, `\r`, `\s`).
fn unescape_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('s') => out.push(' '),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// The program of an `Exec` line (`D/Autostart.ts:307-332`): the first word, or the first
/// quoted argument with its backslash escapes undone. `None` when there is none or the quote
/// is not closed.
fn exec_command(exec: &str) -> Option<String> {
    let input = exec.trim_start();
    let Some(quoted) = input.strip_prefix('"') else {
        return input.split_whitespace().next().map(str::to_owned);
    };
    let mut out = String::new();
    let mut chars = quoted.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push(chars.next()?),
            '"' => return (!out.is_empty()).then_some(out),
            _ => out.push(c),
        }
    }
    None
}

/// `command` is an executable file: an absolute path as it is, a bare name on `PATH`
/// (`D/Autostart.ts:334-352`).
fn command_exists(command: &str) -> bool {
    let path = Path::new(command);
    if path.is_absolute() {
        return is_executable_file(path);
    }
    if command.contains('/') {
        return false;
    }
    std::env::var_os("PATH").is_some_and(|dirs| {
        std::env::split_paths(&dirs)
            .filter(|dir| dir.as_os_str() != OsStr::new(""))
            .any(|dir| is_executable_file(&dir.join(command)))
    })
}

/// Creates `dir` and its parents, `dir` itself 0700 as the original (`mkdir … mode 0o700`);
/// an existing folder keeps its mode.
fn create_private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_command_parsing() {
        assert_eq!(
            exec_command("flaxative --autostart").as_deref(),
            Some("flaxative")
        );
        assert_eq!(
            exec_command("  \"/a b/\\$x\" --autostart").as_deref(),
            Some("/a b/$x")
        );
        assert_eq!(exec_command("\"/a b"), None);
        assert_eq!(exec_command("\"\" x"), None);
        assert_eq!(exec_command("   "), None);
    }

    #[test]
    fn written_entry_round_trips() {
        let written = contents("/a b/$x`y/Flaxative.AppImage");
        assert!(is_ours(&written));
        assert_eq!(
            main_group_value(&written, "TryExec")
                .map(unescape_value)
                .as_deref(),
            Some("/a b/$x`y/Flaxative.AppImage")
        );
        assert_eq!(
            exec_command(&unescape_value(
                main_group_value(&written, "Exec").expect("exec")
            ))
            .as_deref(),
            Some("/a b/$x`y/Flaxative.AppImage")
        );
        assert!(!is_ours(&written.replace(" --autostart", " %U")));
        assert!(!is_ours(&written.replace(GENERATED_MARKER, "# hand")));
    }

    #[test]
    fn hidden_wins_over_a_command() {
        assert_eq!(
            entry_state("[Desktop Entry]\nHidden=True\nTryExec=/nonexistent\n"),
            AutostartState::DisabledBySystem
        );
        assert_eq!(
            entry_state("[Desktop Entry]\nX-GNOME-Autostart-enabled=false\nTryExec=/nonexistent\n"),
            AutostartState::DisabledBySystem
        );
        assert_eq!(
            entry_state(
                "[Desktop Entry]\nHidden=false\nX-GNOME-Autostart-enabled=true\nTryExec=/nonexistent\n"
            ),
            AutostartState::Stale
        );
        assert_eq!(
            entry_state("[Desktop Entry]\nTryExec=/nonexistent/flaxative\n"),
            AutostartState::Stale
        );
        assert_eq!(
            entry_state("[Desktop Entry]\nExec=a/relative --autostart\n"),
            AutostartState::Stale
        );
    }
}
