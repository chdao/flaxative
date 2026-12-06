//! What can be captured: sources, the choice the person made, and the size and rate wanted.

use flaxative_video::VideoFrame;

/// The kind of a [`CaptureSource`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SourceKind {
    /// A whole screen (monitor).
    Screen,
    /// One application window.
    Window,
    /// The OS's own picker (the Wayland ScreenCast portal): the source is chosen there, not
    /// in the client's picker.
    SystemPicker,
}

/// A screen or window the person can share, as the source picker lists it.
#[derive(Clone, Debug)]
pub struct CaptureSource {
    /// The backend's id, stable while the source exists; what [`SourceChoice::Source`] names.
    pub id: String,
    pub kind: SourceKind,
    /// The screen's name ("Screen 1") or the window's title.
    pub title: String,
    /// The owning application's name, for windows where the OS tells it.
    pub app_name: Option<String>,
    /// The owning process, for windows where the OS tells it (application audio, Screen
    /// share 15).
    pub pid: Option<u32>,
    /// One captured frame scaled to fit 480×270, when the list was asked for with
    /// thumbnails and the OS allows it.
    pub thumbnail: Option<VideoFrame>,
    /// What the OS tells of a window's state, for choosing a game's main window among
    /// several (quick share); all unknown for screens.
    pub hints: WindowHints,
}

/// A window's state where the OS tells it: its size and whether it is fullscreen, minimized
/// or the active window. Unknown is `None` / `false`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct WindowHints {
    /// The window's size in pixels (logical on Wayland).
    pub size: Option<(u32, u32)>,
    pub fullscreen: bool,
    pub minimized: bool,
    pub active: bool,
}

/// What to capture: a listed source, or whatever the person picks in the OS's picker.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SourceChoice {
    /// A [`CaptureSource::id`].
    Source(String),
    /// The OS's picker (Wayland portal).
    SystemPicker,
}

/// The size and rate a session delivers: frames of at most `max_width` × `max_height`, at up
/// to `fps` frames per second (0 counts as 1). `CaptureOutput::Started` says which size the
/// backend chose; the fake delivers exactly `max_width` × `max_height`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CaptureTarget {
    pub max_width: u32,
    pub max_height: u32,
    pub fps: u32,
}

/// Size of source-picker thumbnails (spec §7.1: the original asks Chromium for 960×540; the
/// cards are at most ~580 px wide).
pub const THUMBNAIL_WIDTH: u32 = 480;
/// See [`THUMBNAIL_WIDTH`].
pub const THUMBNAIL_HEIGHT: u32 = 270;
