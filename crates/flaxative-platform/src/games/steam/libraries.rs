//! Steam's library folders (spec §6.2, §8; *spikes §2*): a Steam root's
//! `steamapps/libraryfolders.vdf`, in its current block form
//! (`"libraryfolders" { "0" { "path" "…" "apps" { "<id>" "<size>" } } }`) and its old form
//! (`"LibraryFolders" { "1" "<path>" }`). Every file is read through the caller's
//! `read_file`; nothing else is opened.

use std::fmt;
use std::path::{Path, PathBuf};

use super::vdf::{self, Node};

/// Where Steam keeps its own folder on Linux, relative to the home directory (spec §6.2; the
/// Flatpak and Snap ones are unverified). `.steam/*` are usually links to the first.
pub const LINUX_ROOTS: [&str; 5] = [
    ".local/share/Steam",
    ".steam/steam",
    ".steam/root",
    ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    "snap/steam/common/.local/share/Steam",
];

/// The list of library folders, relative to a Steam root.
pub const LIST_FILE: &str = "steamapps/libraryfolders.vdf";

/// One library folder, and the app ids its list names in it (empty in the old form). Its
/// `Debug` prints the count only.
#[derive(Clone, PartialEq, Eq)]
pub struct Library {
    pub path: PathBuf,
    pub apps: Vec<u32>,
}

impl fmt::Debug for Library {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Library({} apps)", self.apps.len())
    }
}

/// The library folders of `steam_root`: the root itself first, then every other folder its
/// list names, as written. A root without a readable list is its own only folder.
pub fn folders(steam_root: &Path, read_file: &dyn Fn(&Path) -> Option<String>) -> Vec<Library> {
    folders_resolved(steam_root, read_file, &|text| PathBuf::from(text))
}

/// [`folders`], with paths written `~` or `~/…` (as the fixture trees write them) resolved
/// against `home`.
pub fn folders_in_home(
    steam_root: &Path,
    home: &Path,
    read_file: &dyn Fn(&Path) -> Option<String>,
) -> Vec<Library> {
    folders_resolved(steam_root, read_file, &|text| resolve_home(text, home))
}

/// Every library folder of the Linux Steam roots under `home` ([`LINUX_ROOTS`]) whose list
/// can be read, without repeats. A root whose list names a folder already known is a link to
/// a root already read, and is skipped.
pub fn linux_folders(home: &Path, read_file: &dyn Fn(&Path) -> Option<String>) -> Vec<Library> {
    let mut known: Vec<Library> = Vec::new();
    for relative in LINUX_ROOTS {
        let root = home.join(relative);
        if read_file(&root.join(LIST_FILE)).is_none() {
            continue;
        }
        let found = folders_in_home(&root, home, read_file);
        let is_link = found.iter().any(|library| {
            !same_path(&library.path, &root)
                && known
                    .iter()
                    .any(|seen| same_path(&seen.path, &library.path))
        });
        if is_link {
            continue;
        }
        for library in found {
            if !known
                .iter()
                .any(|seen| same_path(&seen.path, &library.path))
            {
                known.push(library);
            }
        }
    }
    known
}

/// `text` as a path, `~` resolved against `home`.
#[must_use]
pub fn resolve_home(text: &str, home: &Path) -> PathBuf {
    if text == "~" {
        home.to_path_buf()
    } else if let Some(rest) = text.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(text)
    }
}

/// Whether two folders are the same: with either separator and no trailing one, and without
/// case when the path has a Windows drive letter.
#[must_use]
pub fn same_path(a: &Path, b: &Path) -> bool {
    let (a, b) = (normalized(a), normalized(b));
    if has_drive(&a) && has_drive(&b) {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b
    }
}

fn normalized(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let trimmed = text.trim_end_matches('/');
    if trimmed.is_empty() {
        text
    } else {
        trimmed.to_owned()
    }
}

fn has_drive(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn folders_resolved(
    steam_root: &Path,
    read_file: &dyn Fn(&Path) -> Option<String>,
    resolve: &dyn Fn(&str) -> PathBuf,
) -> Vec<Library> {
    let mut libraries = vec![Library {
        path: steam_root.to_path_buf(),
        apps: Vec::new(),
    }];
    let list = read_file(&steam_root.join(LIST_FILE)).and_then(|text| vdf::parse(&text).ok());
    let Some(entries) = list.as_ref().and_then(|list| list.get("libraryfolders")) else {
        return libraries;
    };
    for (key, value) in entries.items() {
        let (path, apps) = match value {
            // The old form: numbered keys with the path as value; other keys are not folders.
            Node::Str(path) if !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()) => {
                (path.as_str(), Vec::new())
            }
            Node::Block(_) => {
                let Some(path) = value.get("path").and_then(Node::as_str) else {
                    continue;
                };
                let apps = value
                    .get("apps")
                    .map(|apps| {
                        apps.items()
                            .iter()
                            .filter_map(|(id, _)| id.parse::<u32>().ok().filter(|&id| id != 0))
                            .collect()
                    })
                    .unwrap_or_default();
                (path, apps)
            }
            Node::Str(_) => continue,
        };
        if path.trim().is_empty() {
            continue;
        }
        let path = resolve(path);
        match libraries
            .iter_mut()
            .find(|known| same_path(&known.path, &path))
        {
            Some(known) => known.apps.extend(apps),
            None => libraries.push(Library { path, apps }),
        }
    }
    libraries
}
