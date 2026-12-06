//! URL schemes on Windows: `HKCU\Software\Classes\<scheme>` (spec §10.3, §10.4), written as
//! Electron's `app.setAsDefaultProtocolClient` writes them (the original's registration,
//! `D/DeepLinks.ts:145-147`): the key's default value `URL:<scheme>`, an empty
//! `URL Protocol`, `DefaultIcon` and `shell\open\command` = `"<exe>" --url "%1"`.
//!
//! The rules run on every OS against any [`Registry`] (tests use
//! [`super::registry::MemoryRegistry`]); on Windows the runtime passes
//! `registry::SystemRegistry`.

use std::io;

use super::registry::Registry;
use super::{Launch, SchemeOwner, may_claim, safe_path, valid_scheme};

/// Where per-user classes live, under `HKEY_CURRENT_USER`.
pub const CLASSES_KEY: &str = r"Software\Classes";

/// The command a link to this client runs: `"<exe>" --url "%1"`. `None` when the
/// executable's path cannot be written safely ([`safe_path`]).
#[must_use]
pub fn command(launch: &Launch) -> Option<String> {
    safe_path(&launch.executable).map(|exe| format!("\"{exe}\" --url \"%1\""))
}

/// Who handles `scheme` in `registry`: ours when its command runs this client's executable
/// (paths compared without case, as Windows does), another program's when it runs anything
/// else, nobody's when there is no command.
///
/// # Errors
///
/// The registry could not be read.
pub fn owner(registry: &dyn Registry, scheme: &str, launch: &Launch) -> io::Result<SchemeOwner> {
    if !valid_scheme(scheme) {
        return Err(invalid("not a URL scheme"));
    }
    let Some(current) = registry.get_string(&command_key(scheme), "")? else {
        return Ok(SchemeOwner::None);
    };
    let current = current.trim();
    if current.is_empty() {
        return Ok(SchemeOwner::None);
    }
    let ours = safe_path(&launch.executable).is_some_and(|exe| {
        let prefix = format!("\"{exe}\"");
        current
            .get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(&prefix))
    });
    Ok(if ours {
        SchemeOwner::Ours
    } else {
        SchemeOwner::Other
    })
}

/// Makes this client the handler of `scheme` when [`may_claim`] allows it (`flaxative://`
/// always, another scheme only when no other program holds it). `true` when the client
/// handles it afterwards. Writing the same values again changes nothing.
///
/// # Errors
///
/// `scheme` is not a plain scheme or the executable's path is refused (`InvalidInput`,
/// nothing written), or the registry refused.
pub fn register(registry: &dyn Registry, scheme: &str, launch: &Launch) -> io::Result<bool> {
    if !valid_scheme(scheme) {
        return Err(invalid("not a URL scheme"));
    }
    let (Some(command), Some(exe)) = (command(launch), safe_path(&launch.executable)) else {
        return Err(invalid("the executable's path cannot be registered"));
    };
    let owner = owner(registry, scheme, launch)?;
    if !may_claim(scheme, owner) {
        return Ok(false);
    }
    let key = scheme_key(scheme);
    registry.set_string(&key, "", &format!("URL:{scheme}"))?;
    registry.set_string(&key, "URL Protocol", "")?;
    registry.set_string(&format!(r"{key}\DefaultIcon"), "", &format!("\"{exe}\",0"))?;
    registry.set_string(&command_key(scheme), "", &command)?;
    Ok(true)
}

fn scheme_key(scheme: &str) -> String {
    format!(r"{CLASSES_KEY}\{scheme}")
}

fn command_key(scheme: &str) -> String {
    format!(r"{CLASSES_KEY}\{scheme}\shell\open\command")
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
