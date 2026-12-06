//! The `Run` value, as the original's `D/Autostart.ts:117-143,497-517` (fluxer-soundboard
//! ba98441b4, AGPL-3.0-or-later): `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, the
//! value named after the AppUserModelID, `"<Velopack stub or exe>" --autostart`.
//!
//! Windows' "Startup apps" page turns an entry off without deleting it: it writes a binary
//! value of the same name under `…\Explorer\StartupApproved\Run` whose first byte is 3 (2
//! when on), then a `FILETIME`. That format is undocumented, so the client only reads it, to
//! report [`AutostartState::DisabledBySystem`], and never writes it: the user's choice there
//! stands.
//!
//! The rules run on every OS against any [`Registry`]; on Windows the runtime passes
//! `registry::SystemRegistry`.

use std::io;
use std::path::Path;
use std::sync::Arc;

use flaxative_core::shell::{AutostartState, AutostartUnavailable};

use super::{AUTOSTART_ARG, Autostart, not_offered, safe_executable};
use crate::desktop_entry::Launch;
use crate::desktop_entry::registry::Registry;

/// The per-user `Run` key, under `HKEY_CURRENT_USER`.
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Where "Startup apps" records entries it turned off, under `HKEY_CURRENT_USER` (read only).
pub const STARTUP_APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

/// The name of the client's value: its AppUserModelID, as the original names it.
pub const RUN_VALUE_NAME: &str = crate::WINDOWS_APP_USER_MODEL_ID;

/// The first byte of a `StartupApproved` value that "Startup apps" turned off.
const APPROVAL_DISABLED: u8 = 3;

/// The client's `Run` value in a [`Registry`].
pub struct WindowsAutostart {
    registry: Arc<dyn Registry>,
    unavailable: Option<AutostartUnavailable>,
}

impl std::fmt::Debug for WindowsAutostart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowsAutostart")
            .field("unavailable", &self.unavailable)
            .finish_non_exhaustive()
    }
}

impl WindowsAutostart {
    /// The value in `registry`; `unavailable` is why autostart is not offered for this build
    /// ([`super::unavailable_reason`]), `None` when it is.
    #[must_use]
    pub fn new(registry: Arc<dyn Registry>, unavailable: Option<AutostartUnavailable>) -> Self {
        Self {
            registry,
            unavailable,
        }
    }

    /// "Startup apps" turned the entry off. An absent, unreadable or odd value is not.
    fn disabled_by_system(&self) -> bool {
        match self
            .registry
            .get_binary(STARTUP_APPROVED_KEY, RUN_VALUE_NAME)
        {
            Ok(value) => value.and_then(|bytes| bytes.first().copied()) == Some(APPROVAL_DISABLED),
            Err(error) => {
                tracing::debug!(%error, "cannot read the startup approval");
                false
            }
        }
    }
}

/// The value the client writes for `exe`: `"<exe>" --autostart`.
fn command(exe: &str) -> String {
    format!("\"{exe}\" {AUTOSTART_ARG}")
}

/// The program of a `Run` command: the quoted first argument, or the first word.
fn program(command: &str) -> Option<&str> {
    let command = command.trim_start();
    match command.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next().filter(|path| !path.is_empty()),
        None => command.split_whitespace().next(),
    }
}

impl Autostart for WindowsAutostart {
    fn state(&self) -> AutostartState {
        if let Some(reason) = self.unavailable {
            return AutostartState::Unavailable(reason);
        }
        let value = match self.registry.get_string(RUN_KEY, RUN_VALUE_NAME) {
            Ok(Some(value)) => value,
            Ok(None) => return AutostartState::Off,
            Err(error) => {
                tracing::debug!(%error, "cannot read the Run value");
                return AutostartState::Off;
            }
        };
        if self.disabled_by_system() {
            return AutostartState::DisabledBySystem;
        }
        if program(&value).is_some_and(|program| Path::new(program).is_file()) {
            AutostartState::On
        } else {
            AutostartState::Stale
        }
    }

    fn enable(&self, launch: &Launch) -> io::Result<()> {
        if self.unavailable.is_some() || !launch.installed {
            return Err(not_offered());
        }
        let desired = command(safe_executable(launch)?);
        if matches!(
            self.registry.get_string(RUN_KEY, RUN_VALUE_NAME),
            Ok(Some(current)) if current == desired
        ) {
            return Ok(());
        }
        self.registry
            .set_string(RUN_KEY, RUN_VALUE_NAME, &desired)?;
        tracing::info!("wrote the Run value");
        Ok(())
    }

    fn disable(&self) -> io::Result<()> {
        self.registry.delete_value(RUN_KEY, RUN_VALUE_NAME)?;
        tracing::info!("removed the Run value");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_of_a_command() {
        assert_eq!(
            program(r#""C:\Users\a b\Flaxative\flaxative.exe" --autostart"#),
            Some(r"C:\Users\a b\Flaxative\flaxative.exe")
        );
        assert_eq!(program(r"C:\x\y.exe --autostart"), Some(r"C:\x\y.exe"));
        assert_eq!(program(r#""" x"#), None);
        assert_eq!(program("  "), None);
    }

    #[test]
    fn command_is_quoted() {
        assert_eq!(command(r"C:\a b\f.exe"), r#""C:\a b\f.exe" --autostart"#);
    }
}
