//! A process's `/proc/<pid>/environ` (spec §6.2): NUL-separated `NAME=value` entries, the
//! environment at `execve`. Steam sets its app id in the environment of the whole launch tree,
//! native and Proton games alike.

/// At most this many bytes of an environment are looked at (spec §12); the caller reads no
/// more, and anything beyond is ignored here too.
pub const LIMIT: usize = 64 * 1024;

/// The variables that tie a process to a Steam app, in the order they are trusted (spec §6.2;
/// `SteamGameId` unverified).
pub const STEAM_VARIABLES: [&str; 3] = ["SteamAppId", "STEAM_COMPAT_APP_ID", "SteamGameId"];

/// The value of the variable `name`, if the environment has it.
#[must_use]
pub fn variable<'a>(environ: &'a [u8], name: &str) -> Option<&'a [u8]> {
    let environ = &environ[..environ.len().min(LIMIT)];
    environ.split(|&byte| byte == 0).find_map(|entry| {
        let rest = entry.strip_prefix(name.as_bytes())?;
        rest.strip_prefix(b"=")
    })
}

/// The Steam app id the environment names: the first of [`STEAM_VARIABLES`] whose value is a
/// non-zero app id. A shortcut's zero `SteamAppId` and 64-bit `SteamGameId` give none.
#[must_use]
pub fn steam_app_id(environ: &[u8]) -> Option<u32> {
    STEAM_VARIABLES.iter().find_map(|name| {
        let value = std::str::from_utf8(variable(environ, name)?).ok()?.trim();
        if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        value.parse::<u32>().ok().filter(|&id| id != 0)
    })
}
