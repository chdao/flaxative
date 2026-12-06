//! The Linux AppImage swap (update §5.2): the verified download replaces `$APPIMAGE` with one
//! atomic rename. The running instance keeps its image mounted from the old inode, which goes
//! away once it unmounts it.

use std::ffi::OsString;
#[cfg(unix)]
use std::fs;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

use super::download::sync_dir;

/// The variables the AppImage runtime sets for the running image; the relaunched image's
/// runtime sets its own.
const RUNTIME_VARIABLES: [&str; 4] = ["APPIMAGE", "APPDIR", "ARGV0", "OWD"];

/// Which file a path names (device and inode on Unix): an AppImage swapped by [`apply`] is
/// another file at the same path. A launch that waited for a quitting client compares the
/// identity of `$APPIMAGE` from before its wait with the one after, to tell whether that
/// client installed an update meanwhile (#1558).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileIdentity {
    device: u64,
    inode: u64,
}

/// The [`FileIdentity`] of the file at `path`; `None` when it cannot be read, and always off
/// Unix.
#[must_use]
pub fn identity(path: &Path) -> Option<FileIdentity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        let meta = fs::metadata(path).ok()?;
        Some(FileIdentity {
            device: meta.dev(),
            inode: meta.ino(),
        })
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Makes `staged` executable (`0755`) and renames it over `target_path`, then flushes the
/// folder. Both must be on one file system (the staging folder sits next to the AppImage).
///
/// # Errors
///
/// The permissions or the rename were refused (a read-only folder); `target_path` is then
/// untouched and `staged` stays where it was. Not on Unix: `Unsupported`.
pub fn apply(target_path: &Path, staged: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        fs::set_permissions(staged, fs::Permissions::from_mode(0o755))?;
        fs::rename(staged, target_path)?;
        if let Some(dir) = target_path.parent() {
            sync_dir(dir);
        }
        // The staging folder is empty now; anything else in it is left to the sweep.
        if let Some(staging) = staged.parent()
            && staging.parent() == target_path.parent()
        {
            let _ = fs::remove_dir(staging);
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (target_path, staged, sync_dir);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "AppImages exist on Linux only",
        ))
    }
}

/// Starts the AppImage at `path` with `args`, in its own process group with stdio detached,
/// without the variables of the current image's runtime. The caller exits right after.
///
/// # Errors
///
/// The process could not be started.
pub fn relaunch(path: &Path, args: &[OsString]) -> io::Result<()> {
    let mut command = Command::new(path);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for variable in RUNTIME_VARIABLES {
        command.env_remove(variable);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Not a child of the exiting process's group: closing the terminal or the session
        // manager's signal to the old process does not reach the new one.
        command.process_group(0);
    }
    command.spawn().map(drop)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// #1558: the swap leaves another file at the path; the same file keeps its identity.
    #[test]
    fn a_swapped_image_has_another_identity() {
        let dir = tempfile::tempdir().expect("temp dir");
        let image = dir.path().join("Flaxative.AppImage");
        fs::write(&image, b"old").expect("old image");
        let before = identity(&image).expect("identity");
        assert_eq!(identity(&image), Some(before));
        let staging = dir.path().join(".staging");
        fs::create_dir(&staging).expect("staging");
        let staged = staging.join("Flaxative.AppImage");
        fs::write(&staged, b"new").expect("new image");
        apply(&image, &staged).expect("swap");
        assert_ne!(identity(&image), Some(before));
        assert_eq!(identity(&dir.path().join("missing")), None);
    }
}
