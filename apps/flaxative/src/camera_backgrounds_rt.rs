//! The store of custom camera backgrounds (camera backgrounds spec §5.3, §7, §12; plan Task 9):
//! the files the user added, their thumbnails on the bus, and the picture behind the person.
//!
//! ```text
//! Effect::CameraFx(List | Import | Replace | Delete) ─▶ thread `flaxative-camera-backgrounds`
//!     ─▶ BackgroundStore (data_dir/camera-backgrounds/) ─▶ CoreEvent::CameraFx(Listed | Imported | …)
//!                                                       └▶ FrameBus[CameraBackground { id }] (thumbnails)
//! Effect::CameraFx(Configure { Custom, image }) ─▶ StoredBackground (a BackgroundSource)
//!     ─▶ read and decoded on the effect's thread, the first time a frame needs it
//!        (an MP4 or WebM: a VideoBackground, a looping silent Player ─▶ its latest frame)
//! ```
//!
//! - **The folder** is the machine's: `index.toml` names each background (its id,
//!   `created_at_ms`, kind and extension; written to a temporary file and renamed), and each
//!   file is `<id>.<ext>`, mode 0600 on Unix. At the first command the folder's files that the
//!   index does not name are removed, and an entry whose file is missing is dropped. Opening a
//!   store whose folder does not exist writes nothing.
//! - **Import** checks before it copies: the size first (over 10 MiB is "too large" and
//!   nothing is read or decoded), then the first bytes decide the type whatever the file is called (JPEG,
//!   PNG, GIF, WebP, MP4, WebM: [`sniff`]), then the picture is decoded once, with its size read
//!   from the header before any pixel (`flaxative_camera_fx::background::Still`; a GIF or an
//!   animated WebP is opened as the `Animated` it will play, its structure scanned and its first
//!   frame decoded; an MP4 or a WebM is opened once with `flaxative_media_playback`, its
//!   first frame read and its duration checked: at most a minute, [`MAX_VIDEO_DURATION`]). A
//!   file that is none of these or does not decode is "Unsupported file format.". The file
//!   is one on disk (the dialog, a drop) or one kept in memory under a
//!   `FileSource::Clipboard` handle in the runtime's [`PastedImages`] (a GIF the GIF picker
//!   downloaded, `LocalFiles::keep_downloaded`; a pasted image): a handle no longer kept is
//!   "Failed", and text is "Unsupported".
//! - **Delete** removes only a file inside the folder named by an id of the index.
//! - **Replace** (the gallery's limit of one) removes the old background only once the new
//!   one is stored.
//! - **Thumbnails** are the first frame covering 320 × 180, published on
//!   `VideoKey::CameraBackground { id }` after `Listed` and `Imported` and removed on
//!   `Deleted`; the UI gets no I/O path (spec §5.3).
//! - **The chosen background** reaches the effect as a [`StoredBackground`]: `Configure` hands
//!   it over at once without touching the disk, and the effect's own thread reads and decodes
//!   the file the first time a frame needs it: a still once, a GIF or an animated WebP as an
//!   `Animated` that loops by time and decodes forward (spec §3.5), an MP4 or a WebM as a
//!   [`VideoBackground`] (plan Task 13, Decision 6). A background whose file is gone or does
//!   not decode gives no picture, and the effect then blurs the whole frame and says it is
//!   unavailable (spec §5.5), never the raw camera.
//! - **A video background** is a `flaxative_media_playback::Player` over the file's bytes in
//!   memory, looping, without sound (no `AudioOut`: a video's sound is never opened), decoding
//!   in software. Its pictures go into a one-frame slot; the effect's thread takes the latest
//!   one and scales it to cover the camera's frame (converted again only when the video's
//!   frame or the camera's size changed). The player is opened the first time a frame needs
//!   the background, so only while the capture is open, and closed when the capture stops or
//!   "No background" is chosen (the stage calls the background idle) and when the choice
//!   changes (the background is dropped). It counts as one of the process's
//!   `MAX_PLAYERS`; when it cannot open (that limit, a file that stopped decoding) the effect
//!   fails closed. Its first frame is waited for, at most [`FIRST_FRAME_WAIT`], so that a
//!   camera turned on with a video background does not start with a blurred frame.
//! - The commands run in order on one thread of their own, never on the runtime's task.
//! - **Privacy** (spec §12): logs carry sizes, counts, kinds and error kinds. A background's id
//!   is printed as a short hash (`BackgroundId`'s `Debug`), and no path or file name is ever
//!   logged or printed by `Debug`.

use std::collections::BTreeSet;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use flaxative_camera_fx::Planes;
use flaxative_camera_fx::background::{
    Animated, BackgroundError, BackgroundSource, MAX_FRAME_EDGE, Still, cover, webp_is_animated,
};
use flaxative_core::CoreEvent;
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::voice::camera::backgrounds::{
    BackgroundEntry, BackgroundId, CameraFxCommand, CameraFxEvent, ImportFailure,
    MAX_BACKGROUND_BYTES, MediaKind,
};
use flaxative_media_playback::{
    HwPreference, MemorySource, OpenOptions, PlaybackError, Player, PlayerEvent,
};
use flaxative_video::convert::to_i420;
use flaxative_video::{FrameBus, VideoFrame, VideoKey};
use serde::{Deserialize, Serialize};

use crate::audio_rt::Sink;
use crate::camera_rt::CustomBackground;
use crate::upload_rt::PastedImages;

/// The index of the folder.
pub const INDEX_FILE: &str = "index.toml";

/// A thumbnail's size: the first frame scaled to cover it (spec §5.3).
pub const THUMBNAIL_SIZE: (u32, u32) = (320, 180);

/// The hex digits of an id (spec §7: 16, made by the runtime).
const ID_DIGITS: usize = 16;

/// What a file's first bytes say it is (spec §3.5, §7).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sniffed {
    Jpeg,
    Png,
    Gif,
    /// `animated`: its `VP8X` header has the animation flag, or an `ANMF` chunk is present.
    WebP {
        animated: bool,
    },
    Mp4,
    WebM,
}

impl Sniffed {
    /// The extension the file is stored under.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Gif => "gif",
            Self::WebP { .. } => "webp",
            Self::Mp4 => "mp4",
            Self::WebM => "webm",
        }
    }

    /// What the gallery calls it: a GIF is animated, a WebP when it says so, an MP4 or WebM
    /// is a video (the original's `mediaKind`, spec §3.5).
    #[must_use]
    pub const fn kind(self) -> MediaKind {
        match self {
            Self::Jpeg | Self::Png | Self::WebP { animated: false } => MediaKind::Static,
            Self::Gif | Self::WebP { animated: true } => MediaKind::Animated,
            Self::Mp4 | Self::WebM => MediaKind::Video,
        }
    }
}

/// The extensions a stored file may have.
const EXTENSIONS: [&str; 6] = ["jpg", "png", "gif", "webp", "mp4", "webm"];

/// The type of a file from its first bytes, whatever its name says: JPEG, PNG, GIF, WebP
/// (`RIFF…WEBP`), MP4 (`ftyp` at offset 4), WebM or Matroska (EBML). `None` for anything else.
#[must_use]
pub fn sniff(head: &[u8]) -> Option<Sniffed> {
    if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(Sniffed::Jpeg)
    } else if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(Sniffed::Png)
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Some(Sniffed::Gif)
    } else if head.len() >= 12 && head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        Some(Sniffed::WebP {
            animated: webp_is_animated(head),
        })
    } else if head.get(4..8) == Some(b"ftyp") {
        Some(Sniffed::Mp4)
    } else if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        Some(Sniffed::WebM)
    } else {
        None
    }
}

/// A file that passed the checks of an import, ready to be stored.
pub struct Checked {
    sniffed: Sniffed,
    bytes: Arc<[u8]>,
    /// The first frame covering [`THUMBNAIL_SIZE`].
    thumbnail: Option<VideoFrame>,
}

impl fmt::Debug for Checked {
    // Its kind and size: never its bytes (spec §12).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Checked")
            .field("sniffed", &self.sniffed)
            .field("bytes", &self.bytes.len())
            .finish_non_exhaustive()
    }
}

impl Checked {
    /// What the file is.
    #[must_use]
    pub fn sniffed(&self) -> Sniffed {
        self.sniffed
    }
}

/// Reads a background file: at most [`MAX_BACKGROUND_BYTES`]. Over that it is
/// [`ImportFailure::TooLarge`], decided from its size before anything is read.
fn read_bounded(path: &Path) -> Result<Vec<u8>, ImportFailure> {
    let file = File::open(path).map_err(|_| ImportFailure::Failed)?;
    let metadata = file.metadata().map_err(|_| ImportFailure::Failed)?;
    if !metadata.is_file() {
        return Err(ImportFailure::Failed);
    }
    if metadata.len() > MAX_BACKGROUND_BYTES {
        return Err(ImportFailure::TooLarge);
    }
    let capacity = usize::try_from(metadata.len()).unwrap_or(0);
    let mut bytes = Vec::with_capacity(capacity);
    // A file that grew since: never more than one byte over the limit is read.
    file.take(MAX_BACKGROUND_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ImportFailure::Failed)?;
    if bytes.len() as u64 > MAX_BACKGROUND_BYTES {
        return Err(ImportFailure::TooLarge);
    }
    Ok(bytes)
}

/// Checks the file `source` names (spec §7): its size, its type by its bytes, and that it
/// decodes. A file on disk is read, at most 10 MiB; a kept file (`Clipboard`: a GIF the GIF
/// picker downloaded, a pasted image) is taken from `pasted`, its size checked before it is
/// copied or decoded. Never panics on what the file holds.
pub fn check(source: &FileSource, pasted: &PastedImages) -> Result<Checked, ImportFailure> {
    match source {
        FileSource::Path(path) => check_bytes(read_bounded(path)?),
        // Text is no picture.
        FileSource::Text(_) => Err(ImportFailure::Unsupported),
        FileSource::Clipboard(handle) => {
            let kept = pasted.get(*handle).ok_or(ImportFailure::Failed)?;
            if kept.len() as u64 > MAX_BACKGROUND_BYTES {
                return Err(ImportFailure::TooLarge);
            }
            check_bytes(kept.to_vec())
        }
    }
}

/// [`check`] for bytes already read.
pub fn check_bytes(bytes: Vec<u8>) -> Result<Checked, ImportFailure> {
    if bytes.len() as u64 > MAX_BACKGROUND_BYTES {
        return Err(ImportFailure::TooLarge);
    }
    let sniffed = sniff(&bytes).ok_or(ImportFailure::Unsupported)?;
    let bytes: Arc<[u8]> = Arc::from(bytes);
    let thumbnail = match sniffed.kind() {
        // Opened once, one frame read, the duration checked (spec §7).
        MediaKind::Video => check_video(&bytes)?,
        // Too large by its header, or not decoding: unsupported (spec §7).
        kind => {
            let mut source = decode(kind, &bytes).map_err(|_| ImportFailure::Unsupported)?;
            thumbnail_of(source.as_mut())
        }
    };
    Ok(Checked {
        sniffed,
        thumbnail,
        bytes,
    })
}

/// The source that plays a background of `kind`: a still, a GIF or an animated WebP, or a
/// video (whose player opens at once).
fn decode(
    kind: MediaKind,
    bytes: &Arc<[u8]>,
) -> Result<Box<dyn BackgroundSource>, BackgroundError> {
    Ok(match kind {
        MediaKind::Animated => Box::new(Animated::open(Arc::clone(bytes))?),
        MediaKind::Video => Box::new(VideoBackground::open(Arc::clone(bytes))),
        MediaKind::Static => Box::new(Still::decode(bytes)?),
    })
}

/// The first frame of `source` covering [`THUMBNAIL_SIZE`], as the bus carries it.
fn thumbnail_of(source: &mut dyn BackgroundSource) -> Option<VideoFrame> {
    let (width, height) = THUMBNAIL_SIZE;
    source
        .frame(Duration::ZERO, width, height)
        .map(|planes| planes.to_frame(0))
}

/// Whether `id` is one the store makes: 16 lowercase hex digits (and so never a path).
fn valid_id(id: &str) -> bool {
    id.len() == ID_DIGITS
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A new id: 16 random hex digits.
fn new_id() -> Option<String> {
    let mut bytes = [0u8; ID_DIGITS / 2];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The milliseconds since the Unix epoch, by this machine's clock.
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// `index.toml`.
#[derive(Debug, Default, Deserialize, Serialize)]
struct Index {
    #[serde(default)]
    background: Vec<IndexEntry>,
}

#[derive(Debug, Deserialize, Serialize)]
struct IndexEntry {
    id: String,
    created_at_ms: u64,
    kind: String,
    ext: String,
}

fn kind_name(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Static => "static",
        MediaKind::Animated => "animated",
        MediaKind::Video => "video",
    }
}

fn kind_of(name: &str) -> Option<MediaKind> {
    match name {
        "static" => Some(MediaKind::Static),
        "animated" => Some(MediaKind::Animated),
        "video" => Some(MediaKind::Video),
        _ => None,
    }
}

/// One background of the store, with its file's extension.
#[derive(Clone)]
struct Stored {
    entry: BackgroundEntry,
    ext: &'static str,
}

impl Stored {
    fn file_name(&self) -> String {
        format!("{}.{}", self.entry.id.0, self.ext)
    }
}

/// The folder of custom backgrounds (spec §7). Not shared between threads by itself: the
/// runtime holds it behind a lock.
pub struct BackgroundStore {
    dir: PathBuf,
    /// In the order they were added.
    entries: Vec<Stored>,
}

impl fmt::Debug for BackgroundStore {
    // A count: never the folder, a name or an id (spec §12).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BackgroundStore({} entries)", self.entries.len())
    }
}

impl BackgroundStore {
    /// The store in `dir`: reads `index.toml` (a torn or unreadable one is an empty gallery),
    /// drops the entries whose file is missing and removes the folder's files the index does
    /// not name. A folder that does not exist is an empty store, and nothing is written.
    #[must_use]
    pub fn open(dir: PathBuf) -> Self {
        let mut torn = false;
        let index = match fs::read_to_string(dir.join(INDEX_FILE)) {
            // The parser's message can quote the file (an id): not logged.
            Ok(text) => toml::from_str::<Index>(&text).unwrap_or_else(|_| {
                torn = true;
                tracing::warn!("camera backgrounds: the index does not read; the gallery is empty");
                Index::default()
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Index::default(),
            Err(error) => {
                torn = true;
                tracing::warn!(kind = ?error.kind(), "camera backgrounds: the index cannot be read");
                Index::default()
            }
        };
        let listed = index.background.len();
        let mut seen = BTreeSet::new();
        let entries: Vec<Stored> = index
            .background
            .into_iter()
            .filter_map(|entry| {
                let ext = EXTENSIONS.iter().find(|ext| **ext == entry.ext)?;
                let kind = kind_of(&entry.kind)?;
                if !valid_id(&entry.id) || !seen.insert(entry.id.clone()) {
                    return None;
                }
                let stored = Stored {
                    entry: BackgroundEntry {
                        id: BackgroundId(entry.id),
                        created_at_ms: entry.created_at_ms,
                        kind,
                    },
                    ext,
                };
                // A regular file of the folder (never a link to somewhere else).
                fs::symlink_metadata(dir.join(stored.file_name()))
                    .is_ok_and(|metadata| metadata.is_file())
                    .then_some(stored)
            })
            .collect();
        let store = Self { dir, entries };
        let dropped = listed - store.entries.len();
        let swept = store.sweep();
        if (dropped > 0 || torn) && store.dir.is_dir() && store.save().is_err() {
            tracing::warn!("camera backgrounds: the index could not be written");
        }
        tracing::info!(
            count = store.entries.len(),
            dropped,
            swept,
            "camera backgrounds: the store is open"
        );
        store
    }

    /// Removes the folder's files that are not the index or a background's; returns how many.
    fn sweep(&self) -> usize {
        let Ok(read) = fs::read_dir(&self.dir) else {
            return 0;
        };
        let keep: BTreeSet<String> = self
            .entries
            .iter()
            .map(Stored::file_name)
            .chain([INDEX_FILE.to_owned()])
            .collect();
        let mut swept = 0;
        for item in read.flatten() {
            let name = item.file_name();
            if name.to_str().is_some_and(|name| keep.contains(name)) {
                continue;
            }
            // Files and links only: a folder someone put here is left alone.
            if item.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            if fs::remove_file(item.path()).is_ok() {
                swept += 1;
            }
        }
        swept
    }

    /// The stored backgrounds, in the order they were added.
    #[must_use]
    pub fn list(&self) -> Vec<BackgroundEntry> {
        self.entries
            .iter()
            .map(|stored| stored.entry.clone())
            .collect()
    }

    /// Checks the file `source` names and copies it into the folder (spec §7). The store
    /// holds no kept files: a `Clipboard` source is "Failed" here (the runtime [`check`]s it
    /// against its [`PastedImages`], then [`add`](Self::add)s it).
    pub fn import(
        &mut self,
        source: &FileSource,
        now_ms: u64,
    ) -> Result<BackgroundEntry, ImportFailure> {
        let checked = check(source, &PastedImages::default())?;
        self.add(&checked, now_ms)
    }

    /// Stores a file that passed [`check`]: under a new id, written privately and atomically,
    /// then named in the index. Nothing is left behind when it fails.
    pub fn add(
        &mut self,
        checked: &Checked,
        now_ms: u64,
    ) -> Result<BackgroundEntry, ImportFailure> {
        create_private_dir(&self.dir).map_err(|error| {
            tracing::warn!(kind = ?error.kind(), "camera backgrounds: the folder cannot be made");
            ImportFailure::Failed
        })?;
        let id = loop {
            let id = new_id().ok_or(ImportFailure::Failed)?;
            if !self.entries.iter().any(|stored| stored.entry.id.0 == id) {
                break id;
            }
        };
        let stored = Stored {
            entry: BackgroundEntry {
                id: BackgroundId(id),
                created_at_ms: now_ms,
                kind: checked.sniffed.kind(),
            },
            ext: checked.sniffed.extension(),
        };
        let path = self.dir.join(stored.file_name());
        write_private(&path, &checked.bytes).map_err(|error| {
            tracing::warn!(kind = ?error.kind(), "camera backgrounds: the file cannot be written");
            ImportFailure::Failed
        })?;
        self.entries.push(stored.clone());
        if let Err(error) = self.save() {
            tracing::warn!(kind = ?error.kind(), "camera backgrounds: the index cannot be written");
            self.entries.pop();
            let _ = fs::remove_file(&path);
            return Err(ImportFailure::Failed);
        }
        tracing::info!(
            id = ?stored.entry.id,
            kind = ?stored.entry.kind,
            bytes = checked.bytes.len(),
            "camera backgrounds: added"
        );
        Ok(stored.entry)
    }

    /// Adds the file `source` names and only then removes `old` (the gallery's limit of one):
    /// the new entry, and whether `old` is gone. When the new file is refused `old` stays.
    pub fn replace(
        &mut self,
        old: &BackgroundId,
        source: &FileSource,
        now_ms: u64,
    ) -> Result<(BackgroundEntry, bool), ImportFailure> {
        let entry = self.import(source, now_ms)?;
        let replaced = self.delete(old).is_ok();
        Ok((entry, replaced))
    }

    /// Removes a background: its file and its entry. Only a file of this folder named by an id
    /// of the index is ever removed.
    #[allow(
        clippy::result_unit_err,
        reason = "the plan's port: the store says only no"
    )]
    pub fn delete(&mut self, id: &BackgroundId) -> Result<(), ()> {
        if !valid_id(&id.0) {
            return Err(());
        }
        let Some(at) = self
            .entries
            .iter()
            .position(|stored| stored.entry.id == *id)
        else {
            return Err(());
        };
        let path = self.dir.join(self.entries[at].file_name());
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::warn!(kind = ?error.kind(), "camera backgrounds: the file cannot be removed");
                return Err(());
            }
        }
        self.entries.remove(at);
        if let Err(error) = self.save() {
            // The file is gone: the next start drops the entry the index still names.
            tracing::warn!(kind = ?error.kind(), "camera backgrounds: the index cannot be written");
        }
        tracing::info!(?id, "camera backgrounds: removed");
        Ok(())
    }

    /// A background's kind and bytes, read from its file (at most 10 MiB); `None` when it is
    /// not in the index or its file is gone.
    #[must_use]
    pub fn bytes(&self, id: &BackgroundId) -> Option<(MediaKind, Arc<[u8]>)> {
        let stored = self.entries.iter().find(|stored| stored.entry.id == *id)?;
        let bytes = read_bounded(&self.dir.join(stored.file_name())).ok()?;
        Some((stored.entry.kind, bytes.into()))
    }

    /// A background's thumbnail: its first frame covering 320 × 180. `None` when its file is
    /// gone or does not decode.
    #[must_use]
    pub fn thumbnail(&self, id: &BackgroundId) -> Option<VideoFrame> {
        let (_, bytes) = self.bytes(id)?;
        check_bytes(bytes.to_vec()).ok()?.thumbnail
    }

    /// Writes the index: a temporary file, then renamed over the old one.
    fn save(&self) -> io::Result<()> {
        let index = Index {
            background: self
                .entries
                .iter()
                .map(|stored| IndexEntry {
                    id: stored.entry.id.0.clone(),
                    created_at_ms: stored.entry.created_at_ms,
                    kind: kind_name(stored.entry.kind).to_owned(),
                    ext: stored.ext.to_owned(),
                })
                .collect(),
        };
        let text = toml::to_string(&index).map_err(io::Error::other)?;
        write_private(&self.dir.join(INDEX_FILE), text.as_bytes())
    }
}

/// Makes the folder (mode 0700 on Unix) if it is not there.
fn create_private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Writes `bytes` to `path` through a temporary file beside it, mode 0600 on Unix, renamed
/// into place once it is whole.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".part");
    let temporary = PathBuf::from(temporary);
    let written = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

// --- Video backgrounds ------------------------------------------------------------------------

/// The longest video a background may be (spec §3.5, §7: the original's limit,
/// effects `WebCameraEffectVideoFrameSource.ts:16-26`); a longer one is refused as unsupported.
pub const MAX_VIDEO_DURATION: Duration = Duration::from_secs(60);

/// How long an import waits for a video to open and show its first frame before it is refused.
const VIDEO_CHECK_WAIT: Duration = Duration::from_secs(10);

/// How long a video background's first picture is waited for, on the effect's thread, the
/// first time a frame needs it. Frames that come meanwhile wait in the stage's mailbox (the
/// newest one is kept); nothing raw goes out.
pub const FIRST_FRAME_WAIT: Duration = Duration::from_secs(2);

/// A video background's frames are decoded at most this large (keeping their aspect ratio):
/// a camera sends at most 1080p.
const VIDEO_MAX_SIZE: (u32, u32) = (1920, 1080);

/// Video backgrounds whose player is open, process-wide.
static VIDEO_PLAYERS: AtomicUsize = AtomicUsize::new(0);

/// How many video backgrounds have their player open now, in this process (for the tests and
/// the log: a background's player is open only while the camera's capture needs it).
#[must_use]
pub fn video_players_open() -> usize {
    VIDEO_PLAYERS.load(Ordering::SeqCst)
}

/// The options a video background's player is opened with: looping, playing, software
/// decoding (a small file; the camera's encoder may be using the GPU), frames at most 1080p.
fn video_options(autoplay: bool) -> OpenOptions {
    OpenOptions {
        autoplay,
        looping: autoplay,
        hardware: HwPreference::Off,
        max_size: VIDEO_MAX_SIZE,
        ..OpenOptions::default()
    }
}

/// The newest picture of a player: a slot of one frame, numbered.
#[derive(Default)]
struct Latest {
    frame: Mutex<Option<(u64, VideoFrame)>>,
    arrived: Condvar,
}

impl Latest {
    /// The player's `VideoOut`: each picture replaces the one before.
    fn output(self: &Arc<Self>) -> flaxative_media_playback::VideoOut {
        let latest = Arc::clone(self);
        Box::new(move |frame| {
            let mut slot = locked(&latest.frame);
            let number = slot.as_ref().map_or(1, |(number, _)| number + 1);
            *slot = Some((number, frame));
            drop(slot);
            latest.arrived.notify_all();
        })
    }

    fn get(&self) -> Option<(u64, VideoFrame)> {
        locked(&self.frame).clone()
    }

    /// Waits until a picture is there, at most `limit` or until `stop` says so (checked every
    /// 20 ms).
    fn wait(&self, limit: Duration, mut stop: impl FnMut() -> bool) -> Option<(u64, VideoFrame)> {
        let until = Instant::now() + limit;
        let mut slot = locked(&self.frame);
        loop {
            if let Some(frame) = slot.as_ref() {
                return Some(frame.clone());
            }
            let now = Instant::now();
            if now >= until || stop() {
                return None;
            }
            let step = (until - now).min(Duration::from_millis(20));
            slot = self
                .arrived
                .wait_timeout(slot, step)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// Why a video is refused at import: unsupported, except when it only could not be opened now
/// (every player of the process is taken), which is a failure to try again.
fn refusal(error: &PlaybackError) -> ImportFailure {
    match error {
        PlaybackError::Unsupported(reason) if reason == "too many players" => ImportFailure::Failed,
        _ => ImportFailure::Unsupported,
    }
}

/// Checks a video for an import (spec §7): it opens, has pictures, lasts at most
/// [`MAX_VIDEO_DURATION`] (a video whose length is not known is refused), and its first frame
/// decodes. Returns that frame covering [`THUMBNAIL_SIZE`]. The player is closed before this
/// returns.
fn check_video(bytes: &Arc<[u8]>) -> Result<Option<VideoFrame>, ImportFailure> {
    let latest = Arc::new(Latest::default());
    let (events_tx, events) = mpsc::channel();
    let player = Player::open(
        Arc::new(MemorySource(Arc::clone(bytes))),
        // Paused: a player opened paused shows its first frame, and reads no further.
        video_options(false),
        latest.output(),
        None,
        events_tx,
    );
    let until = Instant::now() + VIDEO_CHECK_WAIT;
    let info = loop {
        let left = until.saturating_duration_since(Instant::now());
        match events.recv_timeout(left) {
            Ok(PlayerEvent::Opened(info)) => break info,
            Ok(PlayerEvent::Error(error)) => {
                tracing::info!(%error, "camera backgrounds: the video does not open");
                return Err(refusal(&error));
            }
            Ok(_) => {}
            Err(_) => {
                tracing::info!("camera backgrounds: the video did not open in time");
                return Err(ImportFailure::Unsupported);
            }
        }
    };
    let duration_ms = info.duration.map(|duration| duration.as_millis());
    if !info.has_video
        || info
            .duration
            .is_none_or(|duration| duration > MAX_VIDEO_DURATION)
    {
        tracing::info!(
            has_video = info.has_video,
            ?duration_ms,
            "camera backgrounds: the video is refused"
        );
        return Err(ImportFailure::Unsupported);
    }
    let mut failed = None;
    let first = latest.wait(until.saturating_duration_since(Instant::now()), || {
        if let Ok(PlayerEvent::Error(error)) = events.try_recv() {
            failed = Some(error);
        }
        failed.is_some()
    });
    drop(player);
    let Some((_, first)) = first else {
        tracing::info!(failed = ?failed, "camera backgrounds: the video's first frame does not decode");
        return Err(failed.as_ref().map_or(ImportFailure::Unsupported, refusal));
    };
    let (width, height) = THUMBNAIL_SIZE;
    tracing::debug!(
        width = info.width,
        height = info.height,
        ?duration_ms,
        codec = %info.video_codec,
        sound = info.has_audio,
        "camera backgrounds: the video is checked"
    );
    Ok(cover_frame(&first, width, height).map(|planes| planes.to_frame(0)))
}

/// `frame` scaled to cover `width × height` (centred, the overflow cropped: the cover fit of
/// `flaxative_camera_fx::background::cover`), bilinear, as I420 planes. `None` for a frame
/// that is not a picture or a size the effect does not take.
fn cover_frame(frame: &VideoFrame, width: u32, height: u32) -> Option<Planes> {
    if width == 0 || height == 0 || width > MAX_FRAME_EDGE || height > MAX_FRAME_EDGE {
        return None;
    }
    let source = Planes::from_frame(&to_i420(frame).ok()?).ok()?;
    let (sw, sh) = (source.width(), source.height());
    let rect = cover((sw, sh), (width, height));
    if rect.width == 0 || rect.height == 0 {
        return None;
    }
    let y = cover_plane(
        source.y(),
        sw,
        (rect.x, rect.y, rect.width, rect.height),
        (width, height),
    );
    // The chroma planes: half the size, the rectangle halved (at least one sample).
    let (scw, sch) = (sw.div_ceil(2), sh.div_ceil(2));
    let (cx, cy) = ((rect.x / 2).min(scw - 1), (rect.y / 2).min(sch - 1));
    let chroma_rect = (
        cx,
        cy,
        rect.width.div_ceil(2).clamp(1, scw - cx),
        rect.height.div_ceil(2).clamp(1, sch - cy),
    );
    let chroma_size = (width.div_ceil(2), height.div_ceil(2));
    let u = cover_plane(source.u(), scw, chroma_rect, chroma_size);
    let v = cover_plane(source.v(), scw, chroma_rect, chroma_size);
    Planes::new(width, height, y, u, v)
}

/// The part `(x, y, width, height)` of a tightly packed plane `stride` wide, resampled to
/// `size` with bilinear filtering (16.16 fixed point, sample centres aligned). Reads outside
/// the plane are 0: a plane shorter than its size never panics.
fn cover_plane(plane: &[u8], stride: u32, rect: (u32, u32, u32, u32), size: (u32, u32)) -> Vec<u8> {
    let (rx, ry, rw, rh) = rect;
    let (ow, oh) = size;
    let at = |x: u32, y: u32| -> u32 {
        let index = u64::from(y) * u64::from(stride) + u64::from(x);
        usize::try_from(index)
            .ok()
            .and_then(|index| plane.get(index))
            .map_or(0, |value| u32::from(*value))
    };
    // The source position of output sample `i` of `n`, over `len` source samples from
    // `start`: its integer part and the fraction (0..=65535).
    let position = |i: u32, n: u32, start: u32, len: u32| -> (u32, u32, u32) {
        let centre = ((2 * u64::from(i) + 1) * u64::from(len) * 65_536) / (2 * u64::from(n));
        let fixed = centre
            .saturating_sub(32_768)
            .min(u64::from(len - 1) * 65_536);
        let whole = (fixed >> 16) as u32;
        let next = (whole + 1).min(len - 1);
        (start + whole, start + next, (fixed & 0xFFFF) as u32)
    };
    let columns: Vec<(u32, u32, u32)> = (0..ow).map(|i| position(i, ow, rx, rw)).collect();
    let mut out = Vec::with_capacity(ow as usize * oh as usize);
    for row in 0..oh {
        let (y0, y1, fy) = position(row, oh, ry, rh);
        for &(x0, x1, fx) in &columns {
            let top = at(x0, y0) * (65_536 - fx) + at(x1, y0) * fx;
            let bottom = at(x0, y1) * (65_536 - fx) + at(x1, y1) * fx;
            let value = (u64::from(top) * u64::from(65_536 - fy)
                + u64::from(bottom) * u64::from(fy)
                + (1 << 31))
                >> 32;
            out.push(value.min(255) as u8);
        }
    }
    out
}

/// Counts an open player in [`VIDEO_PLAYERS`] until it is closed.
struct Counted(Option<Player>);

impl Counted {
    fn new(player: Player) -> Self {
        VIDEO_PLAYERS.fetch_add(1, Ordering::SeqCst);
        Self(Some(player))
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        // Closed first (its threads joined), then no longer counted.
        drop(self.0.take());
        VIDEO_PLAYERS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A looping, silent video behind the person (camera backgrounds plan Task 13, Decision 6): a
/// `flaxative_media_playback::Player` over the file's bytes, its latest picture scaled to
/// cover the camera's frame. Plays by its own clock from when it is opened (the time the
/// effect passes is not used). When the player fails (the file stops decoding, or no player
/// can be opened) it gives no picture any more, and the effect fails closed (spec §5.5).
/// Dropping it closes the player.
pub struct VideoBackground {
    player: Option<Counted>,
    /// What the player was given for sound: nothing.
    audio: Option<Arc<dyn flaxative_media_playback::AudioOut>>,
    latest: Arc<Latest>,
    events: mpsc::Receiver<PlayerEvent>,
    /// Whether the first picture was waited for.
    waited: bool,
    /// The last picture covered, with its number and size.
    covered: Option<(u64, u32, u32, Planes)>,
}

impl fmt::Debug for VideoBackground {
    // Its state: never its bytes or a picture (spec §12).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VideoBackground")
            .field("playing", &self.player.is_some())
            .finish_non_exhaustive()
    }
}

impl VideoBackground {
    /// Opens the player on `bytes` at once: looping, playing, without an `AudioOut` (a video
    /// background is never heard). Returns at once; its pictures follow.
    #[must_use]
    pub fn open(bytes: Arc<[u8]>) -> Self {
        let latest = Arc::new(Latest::default());
        let (events_tx, events) = mpsc::channel();
        let audio = None;
        let player = Player::open(
            Arc::new(MemorySource(bytes)),
            video_options(true),
            latest.output(),
            audio.clone(),
            events_tx,
        );
        tracing::debug!("camera backgrounds: the video's player is open");
        Self {
            player: Some(Counted::new(player)),
            audio,
            latest,
            events,
            waited: false,
            covered: None,
        }
    }

    /// Whether the player is open (it closes for good when it fails).
    #[must_use]
    pub fn is_playing(&self) -> bool {
        self.player.is_some()
    }

    /// Whether its sound is played: never. The player has no `AudioOut`, so a video's sound
    /// is not even decoded (spec §3.5: muted).
    #[must_use]
    pub fn plays_sound(&self) -> bool {
        self.audio.is_some()
    }

    /// Reads the player's events; an error closes it for good.
    fn poll_events(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                PlayerEvent::Error(error) => {
                    tracing::warn!(%error, "camera backgrounds: the video background stopped");
                    self.player = None;
                    *locked(&self.latest.frame) = None;
                    self.covered = None;
                    return;
                }
                PlayerEvent::Opened(info) => tracing::debug!(
                    width = info.width,
                    height = info.height,
                    sound = info.has_audio,
                    "camera backgrounds: the video background plays (muted)"
                ),
                _ => {}
            }
        }
    }
}

impl BackgroundSource for VideoBackground {
    fn frame(&mut self, _at: Duration, width: u32, height: u32) -> Option<Planes> {
        self.poll_events();
        self.player.as_ref()?;
        let latest = if self.waited {
            self.latest.get()
        } else {
            self.waited = true;
            let events = &self.events;
            let mut failed = false;
            let first = self.latest.wait(FIRST_FRAME_WAIT, || {
                // An error means no picture is coming: it is read again below.
                failed = matches!(events.try_recv(), Ok(PlayerEvent::Error(_)));
                failed
            });
            if failed {
                tracing::warn!("camera backgrounds: the video background does not play");
                self.player = None;
                return None;
            }
            first
        };
        let (number, frame) = latest?;
        if let Some((seen, w, h, planes)) = &self.covered
            && (*seen, *w, *h) == (number, width, height)
        {
            return Some(planes.clone());
        }
        let planes = cover_frame(&frame, width, height)?;
        self.covered = Some((number, width, height, planes.clone()));
        Some(planes)
    }
}

// --- The runtime -----------------------------------------------------------------------------

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The store, opened at its first use, shared by the store's thread and the effect's.
struct Shared {
    dir: PathBuf,
    store: Mutex<Option<BackgroundStore>>,
}

impl Shared {
    fn with_store<R>(&self, work: impl FnOnce(&mut BackgroundStore) -> R) -> R {
        let mut store = locked(&self.store);
        work(store.get_or_insert_with(|| BackgroundStore::open(self.dir.clone())))
    }
}

/// The chosen custom background, for the effect (`flaxative_camera_fx::Processor`). Made at
/// once by `Configure`; its file is read and decoded on the effect's thread the first time a
/// frame needs it. A file that is gone or does not decode gives no picture: the effect then
/// fails closed (spec §5.5).
pub struct StoredBackground {
    id: BackgroundId,
    shared: Arc<Shared>,
    /// Shared with the stage's idle call ([`CustomBackground::idle`]), which forgets it.
    state: Arc<Mutex<Loaded>>,
}

enum Loaded {
    NotYet,
    Ready(Box<dyn BackgroundSource>),
    Failed,
}

impl fmt::Debug for StoredBackground {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredBackground")
            .field("id", &self.id)
            .field(
                "loaded",
                &match *locked(&self.state) {
                    Loaded::NotYet => "not yet",
                    Loaded::Ready(_) => "ready",
                    Loaded::Failed => "failed",
                },
            )
            .finish()
    }
}

impl StoredBackground {
    fn load(&self) -> Loaded {
        let Some((kind, bytes)) = self.shared.with_store(|store| store.bytes(&self.id)) else {
            tracing::warn!(id = ?self.id, "camera backgrounds: the chosen background's file is gone");
            return Loaded::Failed;
        };
        match decode(kind, &bytes) {
            Ok(source) => {
                tracing::debug!(id = ?self.id, ?kind, bytes = bytes.len(), "camera backgrounds: the background is loaded");
                Loaded::Ready(source)
            }
            Err(error) => {
                tracing::warn!(id = ?self.id, %error, "camera backgrounds: the chosen background does not decode");
                Loaded::Failed
            }
        }
    }
}

impl BackgroundSource for StoredBackground {
    fn frame(&mut self, at: Duration, width: u32, height: u32) -> Option<Planes> {
        let mut state = locked(&self.state);
        if matches!(*state, Loaded::NotYet) {
            *state = self.load();
        }
        match &mut *state {
            Loaded::Ready(source) => source.frame(at, width, height),
            Loaded::NotYet | Loaded::Failed => None,
        }
    }
}

/// What the stage calls when no frame needs the background for a while (the capture stopped,
/// "No background"): the decoded picture, the animation's decoder or the video's player is let
/// go, and the file is read again the next time a frame needs it.
fn forget(state: &Mutex<Loaded>) {
    let previous = std::mem::replace(&mut *locked(state), Loaded::NotYet);
    if matches!(previous, Loaded::Ready(_)) {
        tracing::debug!("camera backgrounds: the background is idle; let go until it is needed");
    }
    // Dropped outside the lock: a video's player closes here.
    drop(previous);
}

/// The store's runtime: `List`, `Import`, `Replace` and `Delete` on a thread of their own, in
/// order; the chosen background for `Configure`.
pub(crate) struct CameraBackgroundsRuntime {
    shared: Arc<Shared>,
    jobs: Option<mpsc::Sender<CameraFxCommand>>,
    thread: Option<JoinHandle<()>>,
}

impl fmt::Debug for CameraBackgroundsRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CameraBackgroundsRuntime")
            .finish_non_exhaustive()
    }
}

impl CameraBackgroundsRuntime {
    /// The store in `dir` (`Paths::camera_backgrounds_dir`), opened at the first command;
    /// thumbnails on `bus`, events to `sink`; kept files (a GIF the GIF picker downloaded)
    /// read from `pasted`, the desktop's.
    pub(crate) fn start(dir: PathBuf, bus: FrameBus, sink: Sink, pasted: PastedImages) -> Self {
        let shared = Arc::new(Shared {
            dir,
            store: Mutex::new(None),
        });
        let (jobs, receiver) = mpsc::channel();
        let thread = {
            let mut worker = Worker {
                shared: Arc::clone(&shared),
                bus,
                sink,
                pasted,
                published: BTreeSet::new(),
            };
            std::thread::Builder::new()
                .name("flaxative-camera-backgrounds".to_owned())
                .spawn(move || {
                    while let Ok(command) = receiver.recv() {
                        worker.execute(command);
                    }
                })
                .map_err(|error| {
                    tracing::error!(%error, "camera backgrounds: the store's thread did not start");
                })
                .ok()
        };
        Self {
            shared,
            jobs: thread.is_some().then_some(jobs),
            thread,
        }
    }

    /// Carries out `List`, `Import`, `Replace` or `Delete` on the store's thread; the answer
    /// comes back as a `CoreEvent::CameraFx`. (`Configure` is the camera's.)
    pub(crate) fn execute(&self, command: CameraFxCommand) {
        // `FileRef` and `BackgroundId` print neither a path, a name nor an id in clear.
        tracing::debug!(?command, "camera backgrounds: command");
        if let Some(jobs) = &self.jobs
            && jobs.send(command).is_err()
        {
            tracing::warn!("camera backgrounds: the store's thread has stopped");
        }
    }

    /// The custom background `id` for the effect; nothing is read until a frame needs it, and
    /// what was read is let go while the background is idle.
    pub(crate) fn source(&self, id: &BackgroundId) -> CustomBackground {
        let state = Arc::new(Mutex::new(Loaded::NotYet));
        let idle = Arc::clone(&state);
        CustomBackground {
            source: Box::new(StoredBackground {
                id: id.clone(),
                shared: Arc::clone(&self.shared),
                state,
            }),
            idle: Box::new(move || forget(&idle)),
        }
    }
}

impl Drop for CameraBackgroundsRuntime {
    fn drop(&mut self) {
        // The thread ends with its queue; a file being written is renamed into place or not
        // at all.
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The store's thread.
struct Worker {
    shared: Arc<Shared>,
    bus: FrameBus,
    sink: Sink,
    /// The kept files a `FileSource::Clipboard` names.
    pasted: PastedImages,
    /// The ids whose thumbnail is on the bus.
    published: BTreeSet<String>,
}

impl Worker {
    fn report(&self, event: CameraFxEvent) {
        (self.sink)(CoreEvent::CameraFx(event));
    }

    fn execute(&mut self, command: CameraFxCommand) {
        match command {
            CameraFxCommand::List => self.list(),
            CameraFxCommand::Import { file } => self.import(&file, None),
            CameraFxCommand::Replace { old, file } => self.import(&file, Some(&old)),
            CameraFxCommand::Delete(id) => self.delete(&id),
            // The camera's (`machine_rt`); never sent here.
            CameraFxCommand::Configure(_) => {}
        }
    }

    fn list(&mut self) {
        let entries = self.shared.with_store(|store| store.list());
        tracing::debug!(count = entries.len(), "camera backgrounds: listed");
        self.report(CameraFxEvent::Listed(entries.clone()));
        let listed: BTreeSet<String> = entries.iter().map(|entry| entry.id.0.clone()).collect();
        for gone in self
            .published
            .difference(&listed)
            .cloned()
            .collect::<Vec<_>>()
        {
            self.unpublish(&gone);
        }
        for entry in entries {
            if self.published.contains(&entry.id.0) {
                continue;
            }
            let thumbnail = self.shared.with_store(|store| store.thumbnail(&entry.id));
            self.publish(&entry.id, thumbnail);
        }
    }

    /// An import, or with `old` a replace (the old one goes only once the new one is stored).
    fn import(&mut self, file: &FileRef, old: Option<&BackgroundId>) {
        // Read and decoded before the store is locked: the effect's thread may need it.
        let checked = match check(&file.source, &self.pasted) {
            Ok(checked) => checked,
            Err(failure) => {
                tracing::info!(?failure, bytes = file.size, "camera backgrounds: refused");
                self.report(CameraFxEvent::ImportFailed(failure));
                return;
            }
        };
        let added = self.shared.with_store(|store| {
            let entry = store.add(&checked, now_ms())?;
            let replaced = old.is_some_and(|old| store.delete(old).is_ok());
            Ok::<_, ImportFailure>((entry, replaced))
        });
        match added {
            Ok((entry, replaced)) => {
                if replaced && let Some(old) = old {
                    self.unpublish(&old.0);
                }
                let id = entry.id.clone();
                self.report(CameraFxEvent::Imported { entry, replaced });
                self.publish(&id, checked.thumbnail);
            }
            Err(failure) => self.report(CameraFxEvent::ImportFailed(failure)),
        }
    }

    fn delete(&mut self, id: &BackgroundId) {
        match self.shared.with_store(|store| store.delete(id)) {
            Ok(()) => {
                self.unpublish(&id.0);
                self.report(CameraFxEvent::Deleted(id.clone()));
            }
            Err(()) => {
                tracing::info!(?id, "camera backgrounds: not removed");
                self.report(CameraFxEvent::DeleteFailed);
            }
        }
    }

    fn publish(&mut self, id: &BackgroundId, thumbnail: Option<VideoFrame>) {
        let Some(frame) = thumbnail else {
            tracing::debug!(?id, "camera backgrounds: no thumbnail");
            return;
        };
        self.bus
            .publish(VideoKey::CameraBackground { id: id.0.clone() }, frame);
        self.published.insert(id.0.clone());
    }

    fn unpublish(&mut self, id: &str) {
        self.bus
            .remove(&VideoKey::CameraBackground { id: id.to_owned() });
        self.published.remove(id);
    }
}
