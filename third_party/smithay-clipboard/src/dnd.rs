//! fluxer-native patch (PATCHES.md): files dropped on the application's window.
//!
//! The clipboard's `wl_data_device` is the only one the application creates for a seat, and
//! some compositors (Mutter) send drag and drop to one data device per client only, so the
//! drops are taken here, on the same device, instead of on a second one.
//!
//! Nothing changes until the application calls [`set_drop_target`]: without a target, a drag
//! is neither accepted nor refused, as upstream. With one, a drag that offers
//! [`URI_LIST`] is offered to [`DropTarget::entered`] with its surface; when that takes it,
//! the offer accepts [`URI_LIST`] with the copy action, and its drop is read on the
//! clipboard's own thread (never the caller's) and handed to [`DropTarget::dropped`], after
//! which the offer is finished and destroyed. The clipboard itself behaves as upstream.

use std::ffi::c_void;
use std::io;
use std::sync::{Arc, OnceLock};

/// The one MIME type taken: a list of URIs (RFC 2483), one per line.
pub const URI_LIST: &str = "text/uri-list";

/// The most a drop's URI list may hold: a longer one is an error.
pub const MAX_URI_LIST: usize = 1 << 20;

/// Where drops go. Its methods run on the clipboard's thread: they must not block.
pub trait DropTarget: Send + Sync {
    /// A drag offering [`URI_LIST`] entered `surface` (the `wl_surface` proxy, as the
    /// window's raw handle carries it). Returns whether to take it: `false` refuses it.
    fn entered(&self, surface: *mut c_void) -> bool;
    /// A drag this target took left without being dropped.
    fn left(&self);
    /// A drag this target took was dropped: the URI list as the source sent it, or why it
    /// could not be read. Neither `left` nor anything else follows for this drag.
    fn dropped(&self, uri_list: io::Result<Vec<u8>>);
}

static TARGET: OnceLock<Arc<dyn DropTarget>> = OnceLock::new();

/// Sends the drops of every clipboard in the process to `target`, from now on. Set once:
/// returns `false`, changing nothing, when a target is already set.
pub fn set_drop_target(target: Arc<dyn DropTarget>) -> bool {
    TARGET.set(target).is_ok()
}

pub(crate) fn drop_target() -> Option<&'static Arc<dyn DropTarget>> {
    TARGET.get()
}

/// Whether an offer with these MIME types is one to show the target.
pub(crate) fn offers_files(mime_types: &[String]) -> bool {
    mime_types.iter().any(|mime| mime == URI_LIST)
}

/// A drag on one data device, as far as the target goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Drag {
    /// No drag, or one the target did not take.
    #[default]
    None,
    /// The target took it: it hovers.
    Taken,
    /// It was dropped: its list is being read; the leave that follows is not a cancel.
    Dropped,
}

/// What the data device does about an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Nothing.
    Nothing,
    /// Accept [`URI_LIST`] with the copy action.
    Accept,
    /// Refuse the offer (accept no MIME type).
    Refuse,
    /// Tell the target the drag left.
    Left,
    /// Receive the list and read it.
    Receive,
}

impl Drag {
    /// A drag entered a surface; `taken` is the target's answer, `None` without a target or
    /// without [`URI_LIST`] (then nothing is said to the compositor, as upstream). A drag
    /// the target had taken and that enters another surface without a leave is left first
    /// by the caller ([`Drag::leave`]).
    pub(crate) fn enter(&mut self, taken: Option<bool>) -> Step {
        match taken {
            Some(true) => {
                *self = Drag::Taken;
                Step::Accept
            },
            Some(false) => {
                *self = Drag::None;
                Step::Refuse
            },
            None => {
                *self = Drag::None;
                Step::Nothing
            },
        }
    }

    /// The drag left the surface (also sent after a drop).
    pub(crate) fn leave(&mut self) -> Step {
        let step = if *self == Drag::Taken { Step::Left } else { Step::Nothing };
        if *self == Drag::Taken {
            *self = Drag::None;
        }
        step
    }

    /// The drag was dropped.
    pub(crate) fn drop_performed(&mut self) -> Step {
        if *self == Drag::Taken {
            *self = Drag::Dropped;
            Step::Receive
        } else {
            Step::Nothing
        }
    }

    /// The dropped list was read (or failed): the drag is over.
    /// A drag entered since is left as it is.
    pub(crate) fn read(&mut self) {
        if *self == Drag::Dropped {
            *self = Drag::None;
        }
    }
}

/// Reads a dropped list by pieces, as they come from the pipe.
#[derive(Debug, Default)]
pub(crate) struct ListReader {
    content: Vec<u8>,
}

impl ListReader {
    /// Adds a piece; an error once the list passes [`MAX_URI_LIST`].
    pub(crate) fn push(&mut self, piece: &[u8]) -> io::Result<()> {
        if self.content.len() + piece.len() > MAX_URI_LIST {
            return Err(io::Error::other("the dropped URI list is too long"));
        }
        self.content.extend_from_slice(piece);
        Ok(())
    }

    /// The whole list, at the end of the pipe.
    pub(crate) fn finish(self) -> Vec<u8> {
        self.content
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mimes(list: &[&str]) -> Vec<String> {
        list.iter().map(|mime| (*mime).to_owned()).collect()
    }

    #[test]
    fn only_a_uri_list_is_shown_the_target() {
        assert!(offers_files(&mimes(&["text/plain", URI_LIST])));
        assert!(!offers_files(&mimes(&["text/plain;charset=utf-8", "UTF8_STRING"])));
        assert!(!offers_files(&[]));
    }

    #[test]
    fn a_taken_drag_hovers_then_leaves() {
        let mut drag = Drag::default();
        assert_eq!(drag.enter(Some(true)), Step::Accept);
        assert_eq!(drag.leave(), Step::Left);
        assert_eq!(drag, Drag::None);
        // A second leave says nothing.
        assert_eq!(drag.leave(), Step::Nothing);
    }

    #[test]
    fn a_drag_on_another_surface_is_refused_and_says_nothing() {
        let mut drag = Drag::default();
        assert_eq!(drag.enter(Some(false)), Step::Refuse);
        assert_eq!(drag.drop_performed(), Step::Nothing);
        assert_eq!(drag.leave(), Step::Nothing);
    }

    #[test]
    fn without_a_target_or_a_uri_list_nothing_is_sent() {
        let mut drag = Drag::default();
        assert_eq!(drag.enter(None), Step::Nothing);
        assert_eq!(drag.drop_performed(), Step::Nothing);
        assert_eq!(drag.leave(), Step::Nothing);
    }

    #[test]
    fn the_leave_after_a_drop_is_not_a_cancel() {
        let mut drag = Drag::default();
        drag.enter(Some(true));
        assert_eq!(drag.drop_performed(), Step::Receive);
        assert_eq!(drag.leave(), Step::Nothing);
        assert_eq!(drag, Drag::Dropped);
        drag.read();
        assert_eq!(drag, Drag::None);
    }

    #[test]
    fn a_read_that_ends_late_leaves_the_next_drag_alone() {
        let mut drag = Drag::default();
        drag.enter(Some(true));
        drag.drop_performed();
        drag.leave();
        // The next drag comes in before the first one's list is read.
        drag.enter(Some(true));
        drag.read();
        assert_eq!(drag, Drag::Taken);
        assert_eq!(drag.drop_performed(), Step::Receive);
    }

    #[test]
    fn moving_to_another_surface_takes_the_target_s_new_answer() {
        let mut drag = Drag::default();
        drag.enter(Some(true));
        assert_eq!(drag.leave(), Step::Left);
        assert_eq!(drag.enter(Some(false)), Step::Refuse);
        assert_eq!(drag.drop_performed(), Step::Nothing);
    }

    #[test]
    fn the_list_is_read_in_pieces_and_capped() {
        let mut reader = ListReader::default();
        reader.push(b"file:///a\r\n").unwrap();
        reader.push(b"file:///b\r\n").unwrap();
        assert_eq!(reader.finish(), b"file:///a\r\nfile:///b\r\n");

        let mut reader = ListReader::default();
        reader.push(&vec![b'a'; MAX_URI_LIST]).unwrap();
        assert!(reader.push(b"a").is_err());
    }
}
