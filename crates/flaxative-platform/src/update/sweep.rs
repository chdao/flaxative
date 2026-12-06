//! Removes staging folders next to the AppImage (update §5.1): those earlier runs left, and
//! those of updates the store no longer wants (#740).

use std::fs;
use std::path::PathBuf;

use fluxer_proto::update::ReleaseVersion;

use super::target::InstallTarget;
use crate::APP_NAME;

/// Removes `.<APP_NAME>-update-<version>` folders next to the AppImage whose version is at or
/// below `running` (an update that was installed, or one older than it); newer ones may still
/// be resumed. Returns what was removed. A no-op for Velopack (it keeps its own `packages`
/// folder) and for an unsupported install.
#[must_use]
pub fn sweep_leftovers(target: &InstallTarget, running: &ReleaseVersion) -> Vec<PathBuf> {
    sweep(target, |version| version <= running)
}

/// Removes every staging folder but `keep`'s (`None`: all of them), once the store has settled
/// on the update to install (#740, #744: `UpdateCommand::Keep`, sent only while no download
/// runs): the update it replaces, a withdrawn release, partial downloads. Returns what was
/// removed. A no-op for Velopack (its own download removes the packages it replaces) and for
/// an unsupported install.
#[must_use]
pub fn sweep_except(target: &InstallTarget, keep: Option<&ReleaseVersion>) -> Vec<PathBuf> {
    sweep(target, |version| Some(version) != keep)
}

fn sweep(target: &InstallTarget, remove: impl Fn(&ReleaseVersion) -> bool) -> Vec<PathBuf> {
    let InstallTarget::AppImage { path } = target else {
        return Vec::new();
    };
    let Some(dir) = path.parent() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let prefix = format!(".{APP_NAME}-update-");
    let mut removed = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(version) = name
            .to_str()
            .and_then(|name| name.strip_prefix(&prefix))
            .and_then(|version| version.parse::<ReleaseVersion>().ok())
        else {
            continue;
        };
        if !remove(&version) || !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        match fs::remove_dir_all(entry.path()) {
            Ok(()) => removed.push(entry.path()),
            Err(error) => {
                tracing::warn!(%version, kind = %error.kind(), "cannot remove an old update folder");
            }
        }
    }
    removed
}
