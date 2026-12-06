# Game fixtures

What a running game looks like to game activity's detection (game activity spec §6, §14),
as files the readers of `flaxative-platform::games` are tested on (plan Tasks 7–9). No test
ever reads the real `/proc`, registry or Steam folder: they read these trees.

The format is defined by `crates/flaxative-platform/examples/game_probe.rs`, which writes it
(`--fixture <dir>`) and replays it (`--proc-root`/`--home`/`--uid`, `--windows-fixture`). The
probe's own tests check every case below against its `expected.json` / `expected`.

## Status: guessed

Every case was **made from documentation** (spec §6.1, §6.2, §17) and has a `GUESSED` file
naming its sources. When the owner's `game_probe --fixture` output arrives, it replaces the
case's tree and the `GUESSED` file is deleted (plan, Global Constraints).

## Linux: `linux/<case>/`

```text
linux/<case>/
  GUESSED                      only while the case is made from documentation
  expected.json                what the feature should detect (below)
  proc/stat                    the boot time line only: `btime <seconds since the epoch>`
  proc/<pid>/status            the `Uid:` line only (real, effective, saved, file system)
  proc/<pid>/stat              the whole line; field 22 is the start time in ticks (USER_HZ = 100)
  proc/<pid>/comm              the command name (at most 15 bytes, as the kernel cuts it)
  proc/<pid>/cmdline           NUL-separated, reduced to executable names (below)
  proc/<pid>/environ           NUL-separated, allow-listed variables only; ABSENT = unreadable
  home/                        stands for the user's home directory (`~`)
    <steam root>/steamapps/libraryfolders.vdf
    <library>/steamapps/appmanifest_<app id>.acf
```

- **Steam roots** are at their real place under `home/`: `.local/share/Steam`,
  `.steam/steam`, `.steam/root`, `.var/app/com.valvesoftware.Steam/.local/share/Steam`
  (Flatpak), `snap/steam/common/.local/share/Steam` (Snap; unverified).
- **Library paths** in `libraryfolders.vdf` start with `~/`, resolved against `home/`. A
  library outside the home directory is written as `~/.fixture-libraries/<n>`.
- **Only matched processes** are in a recorded tree: those with a Steam id in their
  environment (`SteamAppId`, then `STEAM_COMPAT_APP_ID`, then `SteamGameId`; zero is no id),
  and, where the environment gave none, those whose command line is
  `reaper SteamLaunch AppId=<id> -- …`. Ignored helpers carrying an id are kept (they answer
  "do Steam's helpers carry the variables"). The guessed `native` case also has two
  processes without a mark and one of another user (uid 0), to test that they are skipped.
- **The allow-list of variables** (spec §14.1): `SteamAppId`, `SteamGameId`,
  `STEAM_COMPAT_APP_ID`, `STEAM_COMPAT_DATA_PATH` (reduced to its last component),
  `LUTRIS_GAME_UUID`, `HEROIC_APP_NAME`, `HEROIC_APP_RUNNER`, `GAMEID`. Nothing else.
- **Command lines** keep the first argument's last path component, any other path argument's
  last component, and `SteamLaunch`, `AppId=<digits>` and `--`; every other argument is
  dropped. The home directory is written `~` in every file.
- **Manifests** keep `appid`, `name`, `StateFlags` and `installdir`; **library lists** keep
  each folder's `path` and, under `apps`, only the matched app ids (sizes written `0`).

`expected.json`:

```json
{
  "uid": 1000,
  "games": [
    { "app_id": 4242420, "name": "Example Quest", "source": "environment",
      "variable": "SteamAppId", "pids": [2101], "started": 1795006001 }
  ],
  "unnamed_app_ids": []
}
```

`uid` is the reader's own user (processes of others are skipped); `source` is `environment`
or `reaper_command_line` (`variable` is then `null`); `pids` are the matched processes that
are not on the ignore list (for the reaper line: the wrapper itself); `started` is the
earliest of them, `btime + ticks / 100`; `unnamed_app_ids` are Steam ids without a manifest
(non-Steam shortcuts: not shown, but candidates for "Add a game").

| Case | What it stands for |
|---|---|
| `native` | a native game: `SteamAppId` in the game's environment; a second library; the launch wrapper and a crash handler carrying the id (ignored); unmarked processes; another user's process |
| `proton` | a Proton game in the second library: Wine's loader, `wineserver` and Wine's `steam.exe` shim (ignored), Proton's `python3` script (counted, it carries the id), `STEAM_COMPAT_*`; a name with escaped quotes |
| `flatpak` | Flatpak Steam: the root under `~/.var/app/com.valvesoftware.Steam` |
| `shortcut` | a non-Steam shortcut: `SteamAppId=0` and a 64-bit `SteamGameId`, no manifest |
| `no_environ` | environments unreadable (Flatpak, unverified): only the `reaper … AppId=` line names the app |
| `steam_only` | Steam and its web helpers alone: no game |

## Windows: `windows/<case>.json`

```json
{
  "registry": { "steam_path": "C:/Steam", "running_app_id": 4242420,
                "apps": { "4242420": { "running": 1 } } },
  "processes": [ { "pid": 1200, "ppid": 1000, "exe": "steam.exe" } ],
  "image_paths": { "1400": "C:/Steam/steamapps/common/Example Quest/ExampleQuest.exe" },
  "files": { "C:/Steam/steamapps/libraryfolders.vdf": "…", "C:/Steam/steamapps/appmanifest_4242420.acf": "…" },
  "expected": { "games": [ { "app_id": 4242420, "name": "Example Quest", "source": "registry", "pids": [1400] } ] }
}
```

- `registry`: the values of `HKCU\Software\Valve\Steam` (spec §6.1; undocumented): a member
  is absent when the value is absent. `apps` holds `Apps\<id>\Running` of the matched apps.
- `processes`: `steam.exe` and every process under it (`PROCESSENTRY32W`: id, parent id,
  file name), ignored helpers included. Nothing else.
- `image_paths`: full image paths of processes, for the back end's ancestry fallback. **The
  probe never writes them** (it opens no process); a guessed case gives them by hand.
- `files`: Steam's files by path, compared without case and with either separator. Steam's
  folder is written `C:/Steam`, other library folders `X:/Library<n>`.
- `expected`: the registry's running app (`source: registry`, the non-ignored processes under
  `steam.exe`) when the values exist; when they do not, the non-ignored processes under
  `steam.exe` grouped by the app whose `installdir` holds their image path
  (`source: ancestry`). A registry that says nothing runs (`RunningAppID` 0) gives nothing.

| Case | What it stands for |
|---|---|
| `registry` | `RunningAppID` and `Apps\<id>\Running` set while a game runs |
| `ancestry` | the registry values absent: the process tree and an image path name the game |
| `steam_only` | Steam and its helpers alone, `RunningAppID` 0 |

## The ignore list

Launchers, helpers and system processes that are never a game (spec §6.0), compared without
case with `comm` and with the executable's name; `*` ends a prefix: `steam`, `steam.exe`,
`steamwebhelper(.exe)`, `steamservice.exe`, `steamerrorreporter*`, `gameoverlayui*`,
`steam-runtime-*`, `srt-*`, `reaper`, `pressure-vessel-*`, `pv-*`, `bwrap`,
`steam-launch-wrapper`, `wineserver`, `wine-preloader`, `wine64-preloader`, Wine's
`winedevice.exe`, `plugplay.exe`, `services.exe`, `explorer.exe`, `rpcss.exe`, `svchost.exe`,
`tabtip.exe`, `conhost.exe`, `start.exe`, `wineboot.exe`, `rundll32.exe`, `gamescope`,
`gamescopereaper`, `mangohud`, `crashpad_handler` (and its 15-byte `comm`),
`unitycrashhandler*`, `crashreportclient*`, `crashreporter*`, `easyanticheat*`,
`start_protected_game.exe`, `beservice*`, `battleye*`. The probe's `IGNORED` is the source;
Task 7's `ignore.rs` starts from it.
