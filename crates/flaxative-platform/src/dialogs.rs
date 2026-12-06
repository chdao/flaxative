//! The native open and save dialogs: [`RfdDialogs`] implements `flaxative_ui::files::Dialogs`
//! with `rfd`.
//!
//! On Linux and the BSDs the dialogs are the XDG desktop portal's (`org.freedesktop.portal.FileChooser`,
//! over `libdbus`, which `rfd` loads at run time), so they are the desktop's own (KDE's on
//! Plasma, GNOME's on GNOME) and work inside Flatpak; without a portal `rfd` falls back to
//! `zenity`. On Windows they are the common item dialogs. Each dialog runs on a thread of its
//! own; the futures need no runtime.
//!
//! The dialogs answer with paths only. What [`PickedFile`] says about a file (size, content
//! type) is read from its metadata and first bytes, never its contents.
//!
//! ## A cancelled save dialog, and one that could not be shown (#1211)
//!
//! `rfd` 0.18 answers `None` in both cases. Its portal back end
//! (`backend/xdg_desktop_portal.rs`, `portal/mod.rs`) gives up on the portal when `libdbus`
//! cannot be loaded, the session bus cannot be reached, the `SaveFile` call fails or the
//! answer cannot be read, and then runs `zenity`; each of these failures, and a `zenity` that
//! cannot be started, is reported only as an `error` record of the `log` crate (target
//! `rfd::…`). A user who closes the dialog produces no record. So [`RfdDialogs::save_file`]
//! runs the dialog on a thread of its own and watches that thread's `rfd` error records,
//! which the application's `log` bridge hands to [`note_log_error`]: `None` with such a
//! record is [`SaveTarget::Unavailable`], `None` without one [`SaveTarget::Cancelled`].
//!
//! What cannot be told apart: a portal that answers "ended in another way" (response code 2,
//! a back-end failure) — `rfd` reads every code but 0 as a cancel — and a `zenity` that
//! starts but exits without showing anything; both count as cancelled. `ashpd` is a
//! dependency of this crate only for the global shortcuts portal, not for dialogs, so the
//! portal is not asked directly.

use std::cell::Cell;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use flaxative_ui::files::{Dialogs, FileFilter, PickedFile, SaveTarget};
use tokio::runtime::Handle;

use crate::upload_files::{OCTET_STREAM, content_type_from_extension, content_type_from_magic};

/// The system's file dialogs.
#[derive(Clone, Debug)]
pub struct RfdDialogs {
    runtime: Option<Handle>,
}

impl RfdDialogs {
    /// Create it inside the application's tokio runtime: the picked files are described
    /// (metadata, first bytes) on its blocking pool, whichever executor polls the future.
    #[must_use]
    pub fn new() -> Self {
        Self {
            runtime: Handle::try_current().ok(),
        }
    }
}

impl Default for RfdDialogs {
    fn default() -> Self {
        Self::new()
    }
}

impl Dialogs for RfdDialogs {
    fn pick_files(
        &self,
        multiple: bool,
    ) -> Pin<Box<dyn Future<Output = Vec<PickedFile>> + Send + 'static>> {
        self.pick(multiple, None)
    }

    /// The dialog shows only the files `filter` names (rfd's `add_filter`: the portal's and
    /// zenity's file type filter). The caller still checks what was picked: a filter is a
    /// convenience, and a typed path gets past it.
    fn pick_filtered(
        &self,
        multiple: bool,
        filter: FileFilter,
    ) -> Pin<Box<dyn Future<Output = Vec<PickedFile>> + Send + 'static>> {
        self.pick(multiple, Some(filter))
    }

    fn save_file(
        &self,
        suggested: String,
    ) -> Pin<Box<dyn Future<Output = SaveTarget> + Send + 'static>> {
        save_dialog(suggested)
    }
}

/// The dialog [`RfdDialogs`] shows for an open: with `filter`, only the files it names.
fn open_dialog(filter: Option<FileFilter>) -> rfd::AsyncFileDialog {
    let dialog = rfd::AsyncFileDialog::new();
    match filter {
        Some(filter) => dialog.add_filter(filter.name, filter.extensions),
        None => dialog,
    }
}

impl RfdDialogs {
    /// The open dialog, filtered or not, and the picked files described.
    fn pick(
        &self,
        multiple: bool,
        filter: Option<FileFilter>,
    ) -> Pin<Box<dyn Future<Output = Vec<PickedFile>> + Send + 'static>> {
        let runtime = self.runtime.clone();
        Box::pin(async move {
            let dialog = open_dialog(filter);
            let handles = if multiple {
                dialog.pick_files().await.unwrap_or_default()
            } else {
                dialog.pick_file().await.into_iter().collect()
            };
            let paths: Vec<PathBuf> = handles
                .iter()
                .map(|handle| handle.path().to_path_buf())
                .collect();
            let describe_all = move || paths.iter().filter_map(|path| describe(path)).collect();
            match runtime.or_else(|| Handle::try_current().ok()) {
                Some(runtime) => runtime
                    .spawn_blocking(describe_all)
                    .await
                    .unwrap_or_default(),
                // A few metadata calls: acceptable on the polling thread when there is no
                // runtime to hand them to.
                None => describe_all(),
            }
        })
    }
}

/// The save dialog on a thread of its own, its `rfd` error records watched (see the module
/// documentation).
#[cfg(not(target_os = "macos"))]
fn save_dialog(suggested: String) -> Pin<Box<dyn Future<Output = SaveTarget> + Send + 'static>> {
    let (answer, answered) = tokio::sync::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("save-dialog".to_owned())
        .spawn(move || {
            let (path, failed) =
                watching_rfd(|| rfd::FileDialog::new().set_file_name(suggested).save_file());
            let _ = answer.send(save_target(path, failed));
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "the save dialog cannot be started");
        return Box::pin(async { SaveTarget::Unavailable });
    }
    Box::pin(async move { answered.await.unwrap_or(SaveTarget::Unavailable) })
}

/// On macOS the dialogs run on the main thread, which `rfd`'s own future arranges; a `None`
/// is a cancel there.
#[cfg(target_os = "macos")]
fn save_dialog(suggested: String) -> Pin<Box<dyn Future<Output = SaveTarget> + Send + 'static>> {
    Box::pin(async move {
        let path = rfd::AsyncFileDialog::new()
            .set_file_name(suggested)
            .save_file()
            .await
            .map(|handle| handle.path().to_path_buf());
        save_target(path, false)
    })
}

/// What a save dialog that answered `path` means, `failed` when `rfd` reported an error
/// while it ran.
#[must_use]
pub fn save_target(path: Option<PathBuf>, failed: bool) -> SaveTarget {
    match path {
        Some(path) => SaveTarget::Chosen(path),
        None if failed => SaveTarget::Unavailable,
        None => SaveTarget::Cancelled,
    }
}

thread_local! {
    /// On a thread inside [`watching_rfd`]: whether `rfd` reported an error yet.
    static RFD_WATCH: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Runs `dialog` and tells whether `rfd` reported an error ([`note_log_error`]) on this
/// thread meanwhile.
pub fn watching_rfd<T>(dialog: impl FnOnce() -> T) -> (T, bool) {
    let outer = RFD_WATCH.with(|watch| watch.replace(Some(false)));
    let answer = dialog();
    let failed = RFD_WATCH.with(|watch| watch.replace(outer)) == Some(true);
    (answer, failed)
}

/// For the application's `log` bridge: an `error` record of the `log` target `target` was
/// emitted on this thread. One of `rfd` (`rfd::…`) inside [`watching_rfd`] marks the dialog
/// as one that could not be shown; anything else is ignored.
pub fn note_log_error(target: &str) {
    if target == "rfd" || target.starts_with("rfd::") {
        RFD_WATCH.with(|watch| {
            if watch.get().is_some() {
                watch.set(Some(true));
            }
        });
    }
}

/// What a picked file is: its name, size and content type; `None` for anything that is not
/// a regular file that can be opened (it is then left out, with a log line without the path).
#[must_use]
pub fn describe(path: &Path) -> Option<PickedFile> {
    use std::io::Read as _;

    let metadata = match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => metadata,
        Ok(_) => return None,
        Err(error) => {
            tracing::debug!(%error, "a picked file cannot be read");
            return None;
        }
    };
    let content_type = match content_type_from_extension(path) {
        Some(content_type) => content_type,
        None => {
            let mut head = Vec::new();
            let read =
                std::fs::File::open(path).and_then(|file| file.take(64).read_to_end(&mut head));
            match read {
                Ok(_) => content_type_from_magic(&head).unwrap_or(OCTET_STREAM),
                Err(_) => OCTET_STREAM,
            }
        }
    };
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    Some(PickedFile {
        path: path.to_path_buf(),
        name,
        size: metadata.len(),
        content_type: content_type.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_none_is_a_cancel_unless_rfd_reported_an_error() {
        assert_eq!(
            save_target(Some(PathBuf::from("/x/a.png")), true),
            SaveTarget::Chosen(PathBuf::from("/x/a.png"))
        );
        assert_eq!(save_target(None, false), SaveTarget::Cancelled);
        assert_eq!(save_target(None, true), SaveTarget::Unavailable);
    }

    #[test]
    fn only_rfd_errors_inside_the_watch_count() {
        // Outside a watch: nothing is kept for later.
        note_log_error("rfd::backend::xdg_desktop_portal");
        let ((), failed) = watching_rfd(|| ());
        assert!(!failed);

        let ((), failed) = watching_rfd(|| note_log_error("rfd::backend::linux::zenity"));
        assert!(failed);
        let ((), failed) = watching_rfd(|| note_log_error("rfd"));
        assert!(failed);
        let ((), failed) = watching_rfd(|| note_log_error("rfdx::other"));
        assert!(!failed, "another crate");
        let ((), failed) = watching_rfd(|| note_log_error("libwebrtc"));
        assert!(!failed);

        // Another thread's errors are not this dialog's.
        let ((), failed) = watching_rfd(|| {
            std::thread::spawn(|| note_log_error("rfd::backend"))
                .join()
                .expect("thread");
        });
        assert!(!failed);
    }

    #[test]
    fn the_save_target_debug_has_no_path() {
        let printed = format!(
            "{:?}",
            SaveTarget::Chosen(PathBuf::from("/home/someone/a.png"))
        );
        assert_eq!(printed, "Chosen");
    }
}
