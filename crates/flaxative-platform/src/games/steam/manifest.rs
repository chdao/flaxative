//! A Steam app's manifest, `steamapps/appmanifest_<id>.acf` in the library that holds it
//! (spec §8): `"AppState" { "appid" … "name" "<name>" "installdir" "<dir>" … }`. The name is
//! the only name a Steam game is ever shown with; no manifest or no name, not shown.

use std::fmt;
use std::path::{Path, PathBuf};

use super::libraries::Library;
use super::vdf::{self, Node};

/// A manifest's facts. Its `Debug` prints nothing of them.
#[derive(Clone, PartialEq, Eq)]
pub struct Manifest {
    /// `name`, trimmed; never empty.
    pub name: String,
    /// `installdir`: the game's folder under `<library>/steamapps/common/`.
    pub install_dir: Option<String>,
    /// The library folder that holds the manifest.
    pub folder: PathBuf,
}

impl fmt::Debug for Manifest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Manifest(..)")
    }
}

/// The manifest's file name for `app_id`.
#[must_use]
pub fn file_name(app_id: u32) -> String {
    format!("appmanifest_{app_id}.acf")
}

/// The manifest of `app_id`: from the folders whose list names the app first, then from the
/// others, in order. `None` for app id 0, or when no folder has a manifest with a name.
pub fn read(
    app_id: u32,
    folders: &[Library],
    read_file: &dyn Fn(&Path) -> Option<String>,
) -> Option<Manifest> {
    if app_id == 0 {
        return None;
    }
    let file = file_name(app_id);
    let listed = folders
        .iter()
        .filter(|folder| folder.apps.contains(&app_id));
    let others = folders
        .iter()
        .filter(|folder| !folder.apps.contains(&app_id));
    listed.chain(others).find_map(|folder| {
        let text = read_file(&folder.path.join("steamapps").join(&file))?;
        let root = vdf::parse(&text).ok()?;
        let state = root.get("AppState")?;
        let name = state.get("name")?.as_str()?.trim();
        if name.is_empty() {
            return None;
        }
        Some(Manifest {
            name: name.to_owned(),
            install_dir: state
                .get("installdir")
                .and_then(Node::as_str)
                .map(str::trim)
                .filter(|dir| !dir.is_empty())
                .map(str::to_owned),
            folder: folder.path.clone(),
        })
    })
}

/// The display name of `app_id` from its manifest (see [`read`]).
pub fn name(
    app_id: u32,
    folders: &[Library],
    read_file: &dyn Fn(&Path) -> Option<String>,
) -> Option<String> {
    read(app_id, folders, read_file).map(|manifest| manifest.name)
}
