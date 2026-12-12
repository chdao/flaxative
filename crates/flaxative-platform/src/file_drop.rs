//! Files dropped on the window under Wayland (#1588).
//!
//! winit 0.30 (iced 0.14) reports no drag and drop on Wayland, and a data device of our own
//! beside the clipboard's would conflict: Mutter sends drag and drop to one `wl_data_device`
//! per client, and a client's second device for a seat takes the first one's place (its
//! `get_data_device` unlinks the older device; crate README, "File drop"). So the drops are
//! taken on the clipboard's own device: iced's Wayland clipboard is smithay-clipboard 0.7.3,
//! patched (`third_party/smithay-clipboard/PATCHES.md`) to hand drags to the one
//! [`DropTarget`](smithay_clipboard::dnd::DropTarget) the process sets. [`install`] sets it.
//!
//! The target takes a drag only on the window's own surface ([`DropWindow::set`], from the
//! window host) and only when it offers `text/uri-list`; the patched device then accepts that
//! type with the copy action, reads the list on the clipboard's thread when it is dropped,
//! finishes and destroys the offer. The target turns the list into paths
//! ([`parse_uri_list`]) and sends a [`FileDrop`] to the UI, which handles it as iced's
//! `FileHovered`, `FilesHoveredLeft` and `FileDropped`: the drop overlay, the attach and
//! Shift+drop are the same as on X11 and Windows. A drop that brings no local file, or whose
//! list cannot be read, is a [`FileDrop::Left`]: the overlay goes away and nothing is attached.
//!
//! Nothing here runs on X11 or Windows: there iced's clipboard is not smithay-clipboard, and
//! winit reports drops itself.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use flaxative_ui::shell::{FileDrop, WindowRef};
use tokio::sync::mpsc;

/// The window that takes drops: its `wl_surface`, as an address (compared, never used).
#[derive(Clone, Debug, Default)]
pub struct DropWindow(Arc<Mutex<Option<usize>>>);

impl DropWindow {
    /// The window opened (`Some`, its Wayland surface; another system's window takes none
    /// here) or closed (`None`).
    pub fn set(&self, window: Option<&WindowRef>) {
        let surface = window.and_then(wayland_surface);
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = surface;
    }

    fn is(&self, surface: usize) -> bool {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) == Some(surface)
    }
}

fn wayland_surface(window: &WindowRef) -> Option<usize> {
    use iced::window::raw_window_handle::RawWindowHandle;

    match window.window_handle() {
        RawWindowHandle::Wayland(handle) => Some(handle.surface.as_ptr() as usize),
        _ => None,
    }
}

/// Where the patched clipboard's drags go: the window's surface filter and the UI's channel.
#[derive(Debug)]
pub struct Target {
    window: DropWindow,
    events: mpsc::UnboundedSender<FileDrop>,
}

impl Target {
    /// A target for `window` that reports to `events`.
    #[must_use]
    pub fn new(window: DropWindow, events: mpsc::UnboundedSender<FileDrop>) -> Self {
        Self { window, events }
    }

    /// A drag offering a URI list entered `surface`: taken when it is the window's.
    pub fn entered(&self, surface: usize) -> bool {
        let taken = self.window.is(surface);
        if taken {
            let _ = self.events.send(FileDrop::Hovered);
        }
        taken
    }

    /// The drag taken left without a drop.
    pub fn left(&self) {
        let _ = self.events.send(FileDrop::Left);
    }

    /// The drag taken was dropped, with its URI list or why it could not be read.
    pub fn dropped(&self, uri_list: std::io::Result<Vec<u8>>) {
        let drop = match uri_list {
            Ok(list) => {
                let paths = parse_uri_list(&list);
                if paths.is_empty() {
                    tracing::debug!("a drop brought no local file");
                    FileDrop::Left
                } else {
                    FileDrop::Dropped(paths)
                }
            }
            Err(error) => {
                tracing::info!(kind = ?error.kind(), "a drop could not be read");
                FileDrop::Left
            }
        };
        let _ = self.events.send(drop);
    }
}

#[cfg(target_os = "linux")]
impl smithay_clipboard::dnd::DropTarget for Target {
    fn entered(&self, surface: *mut std::ffi::c_void) -> bool {
        Target::entered(self, surface as usize)
    }

    fn left(&self) {
        Target::left(self);
    }

    fn dropped(&self, uri_list: std::io::Result<Vec<u8>>) {
        Target::dropped(self, uri_list);
    }
}

/// Makes the clipboard's drops this process's: the window to set from the window host, and
/// the UI's end (`Services::file_drops`). `None` off Linux, or when a target is already set.
#[must_use]
pub fn install() -> Option<(DropWindow, mpsc::UnboundedReceiver<FileDrop>)> {
    #[cfg(target_os = "linux")]
    {
        let window = DropWindow::default();
        let (sender, receiver) = mpsc::unbounded_channel();
        let target = Arc::new(Target::new(window.clone(), sender));
        smithay_clipboard::dnd::set_drop_target(target).then_some((window, receiver))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// The local files of a `text/uri-list` (RFC 2483): one URI per line (CRLF, or LF), `#`
/// lines are comments, only `file:` URIs naming this machine (no host, or `localhost`) are
/// kept, percent-decoded, in order. Other schemes and lines that are not URIs are skipped.
#[must_use]
pub fn parse_uri_list(list: &[u8]) -> Vec<PathBuf> {
    list.split(|byte| *byte == b'\n')
        .filter_map(|line| std::str::from_utf8(line).ok())
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| url::Url::parse(line).ok())
        .filter(|url| url.scheme() == "file")
        .filter_map(|url| url.to_file_path().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> (Target, DropWindow, mpsc::UnboundedReceiver<FileDrop>) {
        let window = DropWindow::default();
        *window.0.lock().unwrap() = Some(0x1000);
        let (sender, receiver) = mpsc::unbounded_channel();
        (Target::new(window.clone(), sender), window, receiver)
    }

    fn sent(receiver: &mut mpsc::UnboundedReceiver<FileDrop>) -> Vec<FileDrop> {
        std::iter::from_fn(|| receiver.try_recv().ok()).collect()
    }

    // Linux paths: `Url::to_file_path` wants a drive letter on Windows, and drops are
    // read only under Wayland.
    #[cfg(unix)]
    #[test]
    fn a_uri_list_gives_its_local_files_in_order() {
        let list =
            b"# from the file manager\r\nfile:///home/ada/a.png\r\nfile:///tmp/b%20c.txt\r\n";
        assert_eq!(
            parse_uri_list(list),
            [
                PathBuf::from("/home/ada/a.png"),
                PathBuf::from("/tmp/b c.txt")
            ]
        );
    }

    // Linux paths: `Url::to_file_path` wants a drive letter on Windows, and drops are
    // read only under Wayland.
    #[cfg(unix)]
    #[test]
    fn percent_encoded_bytes_are_decoded() {
        // "é" as UTF-8, "#" and "%" themselves.
        let list = b"file:///tmp/caf%C3%A9%20%23%25.jpg\n";
        assert_eq!(parse_uri_list(list), [PathBuf::from("/tmp/café #%.jpg")]);
    }

    // Linux paths: `Url::to_file_path` wants a drive letter on Windows, and drops are
    // read only under Wayland.
    #[cfg(unix)]
    #[test]
    fn comments_blank_lines_and_other_schemes_are_skipped() {
        let list = b"\r\n#file:///commented\r\nhttps://example.com/cat.png\r\n  file:///a  \r\n\
                     not a uri\r\nfile://localhost/b\r\nfile://elsewhere/c\r\n";
        assert_eq!(
            parse_uri_list(list),
            [PathBuf::from("/a"), PathBuf::from("/b")]
        );
    }

    #[test]
    fn an_empty_or_unreadable_list_gives_nothing() {
        assert!(parse_uri_list(b"").is_empty());
        assert!(parse_uri_list(&[0xff, 0xfe, b'\n']).is_empty());
    }

    #[test]
    fn a_drag_on_another_surface_is_not_taken() {
        let (target, _, mut receiver) = target();
        assert!(!target.entered(0x2000));
        assert!(sent(&mut receiver).is_empty());
    }

    #[test]
    fn without_an_open_window_nothing_is_taken() {
        let (target, window, mut receiver) = target();
        window.set(None);
        assert!(!target.entered(0x1000));
        assert!(sent(&mut receiver).is_empty());
    }

    #[test]
    fn a_drag_that_leaves_hovers_then_leaves() {
        let (target, _, mut receiver) = target();
        assert!(target.entered(0x1000));
        target.left();
        assert_eq!(sent(&mut receiver), [FileDrop::Hovered, FileDrop::Left]);
    }

    // Linux paths: `Url::to_file_path` wants a drive letter on Windows, and drops are
    // read only under Wayland.
    #[cfg(unix)]
    #[test]
    fn several_files_are_one_drop() {
        let (target, _, mut receiver) = target();
        target.entered(0x1000);
        target.dropped(Ok(b"file:///a\r\nfile:///b\r\nfile:///c\r\n".to_vec()));
        assert_eq!(
            sent(&mut receiver),
            [
                FileDrop::Hovered,
                FileDrop::Dropped(vec![
                    PathBuf::from("/a"),
                    PathBuf::from("/b"),
                    PathBuf::from("/c")
                ])
            ]
        );
    }

    #[test]
    fn a_drop_without_a_local_file_ends_the_hover() {
        let (target, _, mut receiver) = target();
        target.entered(0x1000);
        target.dropped(Ok(b"https://example.com/cat.png\r\n".to_vec()));
        assert_eq!(sent(&mut receiver), [FileDrop::Hovered, FileDrop::Left]);
    }

    #[test]
    fn a_drop_that_fails_partway_attaches_nothing() {
        let (target, _, mut receiver) = target();
        target.entered(0x1000);
        // The pipe broke after part of the list: nothing of it is kept.
        target.dropped(Err(std::io::Error::other("broken pipe")));
        assert_eq!(sent(&mut receiver), [FileDrop::Hovered, FileDrop::Left]);
    }

    #[test]
    fn the_debug_of_a_drop_counts_its_files() {
        let drop = FileDrop::Dropped(vec![PathBuf::from("/home/ada/secret.png")]);
        assert_eq!(format!("{drop:?}"), "Dropped(1)");
    }
}
