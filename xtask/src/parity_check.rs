//! `cargo xtask parity-check`: fail unless the settings parity list is complete.
//!
//! Every `[[setting]]` of `docs/parity/settings.toml` must have an `id` (unique), a `tab`, a
//! `status` of `done`, `planned` or `dropped`, and an `owner` (the number of a sub-project,
//! `"1"` to `"21"`). With a fork checkout (`--fork`, or the `FLUXER_FORK_PATH` environment
//! variable), the list must also have every id of the fork's settings index, i.e.
//! `cargo xtask extract-parity --dry-run` would add nothing. CI has no fork checkout, so
//! there only the list itself is checked; whoever updates the fork pin runs the extract.
//!
//! Without `--file` it also checks the feature tables, `docs/parity/voice.md`,
//! `docs/parity/screenshare.md`, `docs/parity/textchat.md`, `docs/parity/dailyuse.md`,
//! `docs/parity/serveradmin.md`, `docs/parity/shell.md`, `docs/parity/camera.md`,
//! `docs/parity/overlay.md`, `docs/parity/profile.md`, `docs/parity/activity.md` and
//! `docs/parity/usersettings.md`: every row has a status (`done`,
//! `later (N)` or `not planned` with a reason), and no row is `later` for a sub-project that
//! has built its UI ([`FINISHED`]).

use std::collections::HashSet;
use std::env;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use toml::Table;

use crate::extract_parity::{self, DEFAULT_LIST, str_of};

/// The statuses a setting can have.
const STATUSES: [&str; 3] = ["done", "planned", "dropped"];
/// The sub-projects of the program overview; Daily use is 8 (Daily use spec §17 Q1), Server
/// administration 9 and its "content and records" 10 (Server administration spec §17 Q1), the
/// in-game overlay 11 (Desktop shell spec §14, §18 Q1), game activity 12 (Game activity spec
/// §18), and the follow-ups of User settings (7), Settings spec §4.2: pop-out windows 13,
/// multiple accounts 14, voice messages 15, read aloud 16, interface language and spellcheck
/// 17, theme files and sharing 18, keyboard 19, the parity remainder 20; member cosmetics 21 (#1486; its plan said 15).
const OWNERS: [&str; 21] = [
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "17",
    "18", "19", "20", "21",
];
/// The feature-level parity tables: the voice UI (Voice plan, Task 24), the screen-share UI
/// (Screen share plan, Task 29), the text-chat UI (Text chat plan, Task 34), the daily-use
/// UI (Daily use plan, Task 40), the server-administration UI (Server administration plan,
/// Task 34), the desktop shell (Desktop shell plan, Task 43), the camera (Camera plan,
/// Task 20), the in-game overlay (Overlay plan, Task 13; a feature list, there is no
/// original), profile editing (Profile plan, Task 11; the slice of User settings delivered
/// early), game activity (Game activity plan, Task 17; a feature list, there is no original)
/// user settings (Settings plan, Task 23; every row of Settings spec §3.2), registration
/// (#1349) and forgot password (#1350).
const FEATURE_LISTS: [&str; 13] = [
    "docs/parity/voice.md",
    "docs/parity/screenshare.md",
    "docs/parity/textchat.md",
    "docs/parity/dailyuse.md",
    "docs/parity/serveradmin.md",
    "docs/parity/shell.md",
    "docs/parity/camera.md",
    "docs/parity/overlay.md",
    "docs/parity/profile.md",
    "docs/parity/activity.md",
    "docs/parity/usersettings.md",
    "docs/parity/registration.md",
    "docs/parity/forgot-password.md",
];
/// Sub-projects whose UI work is over, so that no row may still be `later` for them: what
/// they left undone is `done` with "Partial:" and its follow-up issue. Screen share (3)
/// resolved its `later (3)` rows in its Task 29, Text chat (4) its `later (4)` rows in its
/// Task 34, Daily use (8) its `later (8)` rows in its Task 40, Server administration (9) its
/// `later (9)` rows in its Task 34, Desktop shell (6) its `later (6)` rows in its Task 43,
/// Camera (5) its `later (5)` rows in its Task 20, the in-game overlay (11) its `later (11)`
/// rows in its Task 13, game activity (12) its `later (12)` rows in its Task 17, User settings
/// (7) its `later (7)` rows in its Task 23 (re-owned to the follow-ups of Settings spec §4.2,
/// 13 to 20, each keeping its issue).
const FINISHED: [&str; 9] = ["3", "4", "5", "6", "7", "8", "9", "11", "12"];
/// Where the fork checkout is, when `--fork` is not given.
const FORK_ENV: &str = "FLUXER_FORK_PATH";

/// Checks the list at `file` (default: [`DEFAULT_LIST`] under `workspace_root`, and then
/// the [`FEATURE_LISTS`] as well), and against the fork at `fork` (default: `FLUXER_FORK_PATH`)
/// when there is one.
pub fn run(workspace_root: &Path, file: Option<&Path>, fork: Option<&Path>) -> Result<()> {
    let repository_lists = file.is_none();
    let file: PathBuf = match file {
        Some(path) => path.to_path_buf(),
        None => workspace_root.join(DEFAULT_LIST),
    };
    let list = extract_parity::read_list(&file)?;
    let mut problems = problems(&list);
    if repository_lists {
        for list in FEATURE_LISTS {
            let path = workspace_root.join(list);
            let text = std::fs::read_to_string(&path)
                .with_context(|| format!("read {}", path.display()))?;
            problems.extend(
                voice_problems(&text)
                    .into_iter()
                    .map(|problem| format!("{list}: {problem}")),
            );
        }
    }

    let fork = fork
        .map(Path::to_path_buf)
        .or_else(|| env::var_os(FORK_ENV).map(PathBuf::from));
    match &fork {
        Some(fork) => {
            for id in extract_parity::missing_ids(fork, &list)? {
                problems.push(format!(
                    "`{id}` is in the fork's settings index but not in the list (run `cargo \
                     xtask extract-parity --fork {}`)",
                    fork.display()
                ));
            }
        }
        None => eprintln!(
            "    not compared with the fork's settings index (no --fork and {FORK_ENV} is not set)"
        ),
    }

    if problems.is_empty() {
        eprintln!(
            "    {}: {} settings, all accounted for",
            file.display(),
            list.len()
        );
        return Ok(());
    }
    for problem in &problems {
        eprintln!("    {problem}");
    }
    bail!("{}: {} problem(s)", file.display(), problems.len());
}

/// What is wrong with the list itself, one line per finding.
fn problems(list: &[Table]) -> Vec<String> {
    let mut problems = Vec::new();
    if list.is_empty() {
        problems.push("the list has no `[[setting]]`".to_owned());
    }
    let mut seen = HashSet::new();
    for (index, setting) in list.iter().enumerate() {
        let name = match str_of(setting, "id") {
            Some(id) if !id.is_empty() => {
                if !seen.insert(id) {
                    problems.push(format!("`{id}` is listed more than once"));
                }
                format!("`{id}`")
            }
            _ => {
                problems.push(format!("setting #{} has no `id`", index + 1));
                format!("setting #{}", index + 1)
            }
        };
        if str_of(setting, "tab").is_none_or(str::is_empty) {
            problems.push(format!("{name} has no `tab`"));
        }
        match str_of(setting, "status") {
            None => problems.push(format!(
                "{name} has no `status` (one of {})",
                STATUSES.join(", ")
            )),
            Some(status) if !STATUSES.contains(&status) => problems.push(format!(
                "{name} has status `{status}`, which is not one of {}",
                STATUSES.join(", ")
            )),
            Some(_) => {}
        }
        match str_of(setting, "owner") {
            None => problems.push(format!(
                "{name} has no `owner` (a sub-project number, \"1\" to \"20\")"
            )),
            Some(owner) if !OWNERS.contains(&owner) => problems.push(format!(
                "{name} has owner `{owner}`, which is not a sub-project number (\"1\" to \"21\")"
            )),
            Some(_) => {}
        }
    }
    problems
}

/// What is wrong with a feature-level parity table (`docs/parity/voice.md`,
/// `docs/parity/screenshare.md`, `docs/parity/textchat.md`, `docs/parity/dailyuse.md`,
/// `docs/parity/serveradmin.md`, `docs/parity/shell.md`, `docs/parity/camera.md`,
/// `docs/parity/overlay.md`, `docs/parity/profile.md`, `docs/parity/activity.md`,
/// `docs/parity/usersettings.md`), one line per finding. Every row of its tables
/// (`| Area | Original | Status | Native client |`) needs a status: `done`, `later (N)` with
/// N the sub-project that builds it (not one of [`FINISHED`]), or `not planned` with the
/// reason in the last column. A table whose header has no `Status` third column (the platform
/// matrix of `shell.md`) is not a status table and is passed over to its end.
fn voice_problems(text: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let mut rows = 0;
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut other_table = false;
    for (index, line) in lines.iter().copied().enumerate() {
        let Some(inner) = line.strip_prefix('|').and_then(|l| l.strip_suffix('|')) else {
            other_table = false;
            continue;
        };
        let cells: Vec<&str> = inner.split('|').map(str::trim).collect();
        if is_separator(&cells) {
            continue;
        }
        let header = lines
            .get(index + 1)
            .and_then(|next| next.strip_prefix('|'))
            .and_then(|next| next.strip_suffix('|'))
            .is_some_and(|next| is_separator(&next.split('|').map(str::trim).collect::<Vec<_>>()));
        if header {
            other_table = !(cells.len() == 4 && cells[2] == "Status");
        }
        if other_table {
            continue;
        }
        if cells.len() != 4 {
            problems.push(format!("`{line}` does not have the table's four columns"));
            continue;
        }
        let (item, status, note) = (cells[1], cells[2], cells[3]);
        if status == "Status" {
            continue;
        }
        rows += 1;
        let later = status
            .strip_prefix("later (")
            .and_then(|rest| rest.strip_suffix(')'));
        match (status, later) {
            ("", _) => problems.push(format!("{item} has no status")),
            ("done", _) => {}
            ("not planned", _) if note.is_empty() => {
                problems.push(format!("{item} is not planned but says no reason"));
            }
            ("not planned", _) => {}
            (_, Some(owner)) if FINISHED.contains(&owner) => problems.push(format!(
                "{item} is later for sub-project {owner}, which has built its UI: mark it \
                 `done` (\"Partial:\" with a follow-up issue) or move it to the sub-project \
                 that builds it"
            )),
            (_, Some(owner)) if OWNERS.contains(&owner) => {}
            (_, Some(owner)) => problems.push(format!(
                "{item} is later for `{owner}`, which is not a sub-project number (\"1\" to \"21\")"
            )),
            (status, None) if status.starts_with("later") => problems.push(format!(
                "{item} says `{status}`: name the sub-project, as `later (N)`"
            )),
            (status, None) => problems.push(format!(
                "{item} has status `{status}`, which is not `done`, `later (N)` or `not planned`"
            )),
        }
    }
    if rows == 0 {
        problems.push("the parity table has no rows".to_owned());
    }
    problems
}

/// Whether the cells are a table's header separator (`| --- | :---: |`).
fn is_separator(cells: &[&str]) -> bool {
    cells
        .iter()
        .all(|cell| cell.chars().all(|c| c == '-' || c == ':'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const VOICE_HEADER: &str =
        "| Area | Original | Status | Native client |\n| --- | --- | --- | --- |\n";

    #[test]
    fn voice_table_with_every_status_kind_has_no_problems() {
        let text = format!(
            "# Voice parity\n\n{VOICE_HEADER}\
             | Sidebar | `VoiceParticipantsList.tsx` | done | `voice_participants` |\n\
             | Call view | Pop out video | later (13) | pop-out windows |\n\
             | Stats | `useStatsForNerds.ts` | not planned | the room reports no statistics |\n"
        );
        assert_eq!(voice_problems(&text), Vec::<String>::new());
    }

    #[test]
    fn voice_table_gaps_are_reported() {
        let text = format!(
            "{VOICE_HEADER}\
             | Sidebar | `ChannelItem.tsx` |  | |\n\
             | Call view | `PiPOverlay.tsx` | later | needs video |\n\
             | Call view | `VoiceCallCornerControls.tsx` | later (9) | |\n\
             | Stats | `useStatsForNerds.ts` | not planned |  |\n\
             | Soundboard | `SoundboardPopout.tsx` | maybe | |\n"
        );
        let found = voice_problems(&text);
        assert_eq!(found.len(), 5, "{found:?}");
        assert!(found[0].contains("`ChannelItem.tsx` has no status"));
        assert!(found[1].contains("`PiPOverlay.tsx`"));
        assert!(found[2].contains("`VoiceCallCornerControls.tsx`"));
        assert!(found[3].contains("`useStatsForNerds.ts` is not planned but says no reason"));
        assert!(found[4].contains("status `maybe`"));
    }

    #[test]
    fn later_for_the_finished_screen_share_sub_project_is_reported() {
        let text = format!(
            "{VOICE_HEADER}\
             | Control bar | Screen share | later (3) | |\n\
             | Call view | `PiPOverlay.tsx` | later (13) | pop-out windows |\n"
        );
        let found = voice_problems(&text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("Screen share"));
        assert!(found[0].contains("sub-project 3"));
    }

    #[test]
    fn later_for_the_finished_text_chat_sub_project_is_reported() {
        let text = format!(
            "{VOICE_HEADER}\
             | Participant menu | Mention | later (4) | needs the rich composer |\n\
             | Composer | Send voice message | later (15) | recording |\n"
        );
        let found = voice_problems(&text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("Mention"));
        assert!(found[0].contains("sub-project 4"));
    }

    #[test]
    fn later_for_the_finished_daily_use_sub_project_is_reported() {
        let text = format!(
            "{VOICE_HEADER}\
             | Guild menu | Edit community profile | later (20) | guild administration |\n\
             | Friends | Active now sidebar | later (8) | |\n"
        );
        let found = voice_problems(&text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("Active now sidebar"));
        assert!(found[0].contains("sub-project 8"));
    }

    #[test]
    fn daily_use_table_is_checked_with_the_other_tables() {
        assert!(FEATURE_LISTS.contains(&"docs/parity/dailyuse.md"));
    }

    #[test]
    fn daily_use_is_sub_project_8() {
        let list = [setting(&[
            ("id", "blocked-users"),
            ("tab", "privacy_safety"),
            ("status", "done"),
            ("owner", "8"),
        ])];
        assert!(problems(&list).is_empty(), "{:?}", problems(&list));
    }

    #[test]
    fn server_administration_table_is_checked_with_the_other_tables() {
        assert!(FEATURE_LISTS.contains(&"docs/parity/serveradmin.md"));
    }

    #[test]
    fn server_administration_is_sub_projects_9_and_10() {
        for owner in ["9", "10"] {
            let list = [setting(&[
                ("id", "community-overview"),
                ("tab", "guild"),
                ("status", "planned"),
                ("owner", owner),
            ])];
            assert!(problems(&list).is_empty(), "{owner}: {:?}", problems(&list));
        }
    }

    #[test]
    fn later_for_the_finished_server_administration_sub_project_is_reported() {
        let text = format!(
            "{VOICE_HEADER}\
             | Roles | Drag to reorder | later (9) | |\n\
             | Community settings | Activity log | later (10) | read-only and large |\n"
        );
        let found = voice_problems(&text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("Drag to reorder"));
        assert!(found[0].contains("sub-project 9"));
    }

    #[test]
    fn desktop_shell_table_is_checked_with_the_other_tables() {
        assert!(FEATURE_LISTS.contains(&"docs/parity/shell.md"));
    }

    #[test]
    fn later_for_the_finished_desktop_shell_sub_project_is_reported() {
        let text = format!(
            "{VOICE_HEADER}\
             | Tray | Turn on / off custom CSS | later (18) | custom themes |\n\
             | Shortcuts | Toggle camera | later (6) | |\n"
        );
        let found = voice_problems(&text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("Toggle camera"));
        assert!(found[0].contains("sub-project 6"));
    }

    #[test]
    fn in_game_overlay_is_sub_project_11() {
        let text = format!(
            "{VOICE_HEADER}\
             | Overlay | In-game overlay | done | `docs/parity/overlay.md` |\n"
        );
        assert_eq!(voice_problems(&text), Vec::<String>::new());
        let list = [setting(&[
            ("id", "overlay"),
            ("tab", "overlay"),
            ("status", "planned"),
            ("owner", "11"),
        ])];
        assert!(problems(&list).is_empty(), "{:?}", problems(&list));
    }

    #[test]
    fn overlay_table_is_checked_with_the_other_tables() {
        assert!(FEATURE_LISTS.contains(&"docs/parity/overlay.md"));
    }

    #[test]
    fn later_for_the_finished_overlay_sub_project_is_reported() {
        let text = format!(
            "{VOICE_HEADER}\
             | Placement | Free placement (drag, or x/y offsets) | later (20) | follow-up |\n\
             | Window | gamescope session | later (11) | |\n"
        );
        let found = voice_problems(&text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("gamescope session"));
        assert!(found[0].contains("sub-project 11"));
    }

    /// A table whose header is not the status table's (the platform matrix of `shell.md`) is
    /// not a status table: its rows are not checked, and the next status table is.
    #[test]
    fn a_table_with_another_header_is_not_checked() {
        let text = format!(
            "{VOICE_HEADER}\
             | Tray | Tray icon | done | `tray` |\n\n\
             | Feature | Windows | X11 | KDE Wayland | GNOME Wayland | wlroots |\n\
             | --- | --- | --- | --- | --- | --- |\n\
             | Tray icon | not checked | tested by CI harness | not checked | not checked | not checked |\n\
             \n\
             {VOICE_HEADER}\
             | Window | Close to tray | | |\n"
        );
        let found = voice_problems(&text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains("Close to tray has no status"),
            "{found:?}"
        );
    }

    #[test]
    fn camera_table_is_checked_with_the_other_tables() {
        assert!(FEATURE_LISTS.contains(&"docs/parity/camera.md"));
    }

    #[test]
    fn later_for_the_finished_camera_sub_project_is_reported() {
        let text = format!(
            "{VOICE_HEADER}\
             | Preview | Background, blur strength | later (20) | the segmentation model |\n\
             | Control bar | Camera, with its settings | later (5) | |\n"
        );
        let found = voice_problems(&text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("Camera, with its settings"));
        assert!(found[0].contains("sub-project 5"));
    }

    #[test]
    fn profile_table_is_checked_with_the_other_tables() {
        assert!(FEATURE_LISTS.contains(&"docs/parity/profile.md"));
    }

    /// Profile editing is the slice of User settings (7) delivered early (Profile spec §14).
    /// User settings has built its UI (Settings plan Task 23): its rows left for later name
    /// the follow-up of Settings spec §4.2 that has them, and `later (7)` is refused.
    #[test]
    fn profile_rows_later_for_the_parity_remainder_are_accepted() {
        let text = format!(
            "# Profile parity\n\n{VOICE_HEADER}\
             | Form (5) | \"Display name\": text, max 32 (`MyProfileTab.tsx:863-876`) | done | `profile_edit` |\n\
             | Form (2) | \"Profile type\" combobox | later (20) | per-community profiles (#1) |\n\
             | Form (23) | Operator Pass wall | not planned | no Operator Pass on this instance |\n"
        );
        assert_eq!(voice_problems(&text), Vec::<String>::new());
        assert!(FINISHED.contains(&"7"));
    }

    #[test]
    fn registration_table_is_checked_with_the_other_tables() {
        assert!(FEATURE_LISTS.contains(&"docs/parity/registration.md"));
    }

    #[test]
    fn user_settings_table_is_checked_with_the_other_tables() {
        assert!(FEATURE_LISTS.contains(&"docs/parity/usersettings.md"));
    }

    /// User settings is 7 and its follow-ups are 13 to 20 (Settings spec §4.2): a setting
    /// owned by any of them is accepted, `later (7)` is refused now that 7 has built its UI,
    /// and `later (13)` to `later (20)` are accepted.
    #[test]
    fn user_settings_follow_ups_are_sub_projects_13_to_20() {
        for owner in ["7", "13", "16", "20"] {
            let list = [setting(&[
                ("id", "themes-quick-css"),
                ("tab", "themes"),
                ("status", "planned"),
                ("owner", owner),
            ])];
            assert!(problems(&list).is_empty(), "{owner}: {:?}", problems(&list));
        }
        let text = format!(
            "{VOICE_HEADER}\
             | Themes (4) | Your themes | later (18) | theme files |\n\
             | Account (33) | Add passkey | later (20) | |\n\
             | Messages (10) | Comfy and Dense | later (7) | |\n"
        );
        let found = voice_problems(&text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("Comfy and Dense"), "{found:?}");
        assert!(found[0].contains("sub-project 7"), "{found:?}");
    }

    #[test]
    fn game_activity_table_is_checked_with_the_other_tables() {
        assert!(FEATURE_LISTS.contains(&"docs/parity/activity.md"));
    }

    /// Game activity is sub-project 12 (Game activity spec §18): its settings have owner 12,
    /// its feature list has no original (`| Area | Item | Status | Native client |`), and no
    /// row may be `later (12)` now that it has built its UI.
    #[test]
    fn game_activity_is_sub_project_12() {
        let list = [setting(&[
            ("id", "privacy-safety-game-activity-detect"),
            ("tab", "privacy_safety"),
            ("status", "done"),
            ("owner", "12"),
        ])];
        assert!(problems(&list).is_empty(), "{:?}", problems(&list));
        let text = "| Area | Item | Status | Native client |\n| --- | --- | --- | --- |\n\
             | Detect (1) | Steam games on Linux | done | `platform/games/linux.rs` |\n\
             | Detect | Epic, GOG, Battle.net | later (20) | follow-up |\n\
             | Share | Restore token | later (12) | |\n";
        let found = voice_problems(text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("Restore token"));
        assert!(found[0].contains("sub-project 12"));
        let found = voice_problems(&format!("{VOICE_HEADER}| Area | Thing | later (22) | |\n"));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("\"1\" to \"21\""), "{found:?}");
    }

    #[test]
    fn text_chat_table_is_checked_with_the_other_tables() {
        assert!(FEATURE_LISTS.contains(&"docs/parity/textchat.md"));
    }

    #[test]
    fn screen_share_table_is_checked_with_the_voice_table() {
        assert!(FEATURE_LISTS.contains(&"docs/parity/voice.md"));
        assert!(FEATURE_LISTS.contains(&"docs/parity/screenshare.md"));
    }

    #[test]
    fn repository_feature_tables_have_no_problems() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        for list in FEATURE_LISTS {
            let text = std::fs::read_to_string(root.join(list))
                .unwrap_or_else(|error| panic!("{list}: {error}"));
            assert_eq!(voice_problems(&text), Vec::<String>::new(), "{list}");
        }
    }

    #[test]
    fn voice_table_must_exist() {
        assert_eq!(voice_problems("# Voice parity\n").len(), 1);
    }

    fn setting(pairs: &[(&str, &str)]) -> Table {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), toml::Value::String((*value).to_owned())))
            .collect()
    }

    #[test]
    fn complete_setting_has_no_problems() {
        let list = [setting(&[
            ("id", "a"),
            ("tab", "appearance"),
            ("status", "dropped"),
            ("owner", "7"),
        ])];
        assert!(problems(&list).is_empty());
    }

    #[test]
    fn every_gap_is_reported() {
        let list = [
            setting(&[("tab", "appearance"), ("status", "done"), ("owner", "1")]),
            setting(&[("id", "b"), ("status", "done"), ("owner", "22")]),
        ];
        let found = problems(&list);
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found[0].contains("setting #1 has no `id`"));
        assert!(found[1].contains("`b` has no `tab`"));
        assert!(found[2].contains("owner `22`"));
        assert!(found[2].contains("\"1\" to \"21\""), "{found:?}");
    }

    /// Member cosmetics is sub-project 21 (#1486); 15 stays voice messages.
    #[test]
    fn member_cosmetics_is_sub_project_21() {
        let list = [setting(&[
            ("id", "accessibility-show-member-name-styles"),
            ("tab", "accessibility"),
            ("status", "done"),
            ("owner", "21"),
        ])];
        assert!(problems(&list).is_empty(), "{:?}", problems(&list));
        let text = format!(
            "{VOICE_HEADER}\
             | Instance admin | A Flaxative \"Instance\" section | later (21) | #1493 |\n"
        );
        assert!(
            voice_problems(&text).is_empty(),
            "{:?}",
            voice_problems(&text)
        );
    }
}
