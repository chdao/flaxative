//! A process's `/proc/<pid>/cmdline` (spec §6.2): NUL-separated arguments. Two facts are
//! read from it: the app id of Steam's launch wrapper (`reaper SteamLaunch AppId=<id> -- …`,
//! the fallback when the environment cannot be read) and the executable's file name (to
//! match added games; under Proton a Windows path).

/// Arguments beyond this many bytes are not looked at (spec §12).
pub const LIMIT: usize = 64 * 1024;

/// The arguments, lossily decoded.
#[must_use]
pub fn args(cmdline: &[u8]) -> Vec<String> {
    cmdline[..cmdline.len().min(LIMIT)]
        .split(|&byte| byte == 0)
        .filter(|arg| !arg.is_empty())
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect()
}

/// The app id of a `reaper SteamLaunch AppId=<id> -- …` line: `SteamLaunch` and a non-zero
/// `AppId=` before the first `--`.
#[must_use]
pub fn reaper_app_id(cmdline: &[u8]) -> Option<u32> {
    let args = args(cmdline);
    let mut launch = false;
    let mut app_id = None;
    for arg in args.iter().take_while(|arg| arg.as_str() != "--") {
        if arg == "SteamLaunch" {
            launch = true;
        } else if let Some(id) = arg.strip_prefix("AppId=") {
            app_id = id
                .bytes()
                .all(|byte| byte.is_ascii_digit())
                .then(|| id.parse::<u32>().ok())
                .flatten()
                .filter(|&id| id != 0);
        }
    }
    app_id.filter(|_| launch)
}

/// The executable's file name: the last component of the first argument, with `/` or `\` as
/// separator, lower-cased.
#[must_use]
pub fn exe_name(cmdline: &[u8]) -> Option<String> {
    args(cmdline).first().and_then(|first| file_name(first))
}

/// The last component of `path`, with either separator, lower-cased; `None` when empty.
#[must_use]
pub fn file_name(path: &str) -> Option<String> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path).trim();
    (!name.is_empty()).then(|| name.to_lowercase())
}
