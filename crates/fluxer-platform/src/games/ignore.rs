//! Launchers, helpers and system processes that are never a game (spec §6.0), from
//! `game_probe`'s list (`fixtures/games/README.md`). Compared without case with `comm` and
//! with the executable's file name; an entry ending in `*` is a prefix.

/// The ignore list, lower-case.
pub const IGNORED: [&str; 40] = [
    "steam",
    "steam.exe",
    "steamwebhelper",
    "steamwebhelper.exe",
    "steamservice.exe",
    "steamerrorreporter*",
    "gameoverlayui*",
    "steam-runtime-*",
    "srt-*",
    "reaper",
    "pressure-vessel-*",
    "pv-*",
    "bwrap",
    "steam-launch-wrapper",
    "wineserver",
    "wine-preloader",
    "wine64-preloader",
    "winedevice.exe",
    "plugplay.exe",
    "services.exe",
    "explorer.exe",
    "rpcss.exe",
    "svchost.exe",
    "tabtip.exe",
    "conhost.exe",
    "start.exe",
    "wineboot.exe",
    "rundll32.exe",
    "gamescope",
    "gamescopereaper",
    "mangohud",
    "crashpad_handler",
    // `crashpad_handler` as the kernel cuts `comm` (15 bytes).
    "crashpad_handle",
    "unitycrashhandler*",
    "crashreportclient*",
    "crashreporter*",
    "easyanticheat*",
    "start_protected_game.exe",
    "beservice*",
    "battleye*",
];

/// Whether `exe` (a `comm` or an executable's file name) is on the ignore list.
#[must_use]
pub fn is_ignored(exe: &str) -> bool {
    let exe = exe.trim().to_lowercase();
    !exe.is_empty()
        && IGNORED.iter().any(|entry| match entry.strip_suffix('*') {
            Some(prefix) => exe.starts_with(prefix),
            None => exe == *entry,
        })
}
