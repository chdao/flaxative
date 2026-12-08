//! The `FrameBus`: the latest frame of every video on screen, shared between the threads that
//! produce frames (capture, the LiveKit receive tasks, the preview downloader, media players)
//! and the views that draw them.
//!
//! It is bounded by construction: one frame per key, a new frame replaces the old one, and
//! nothing is ever queued for the UI (spec §4, §8.1). Each publish takes a new generation from
//! one counter shared by all keys, so a view redraws (and re-uploads textures) only when the
//! generation it last drew has moved, and a key that is removed and comes back never reuses
//! a generation.
//!
//! Readers never wait for a writer. Each key holds two slots and an atomic index of the
//! current one; a writer fills the other slot and then flips the index (the "one atomic swap
//! per write"), so a reader holds the current slot's read lock only for an `Arc` clone and
//! does not contend with the writer unless two publishes happen within that clone. The frame
//! a publish replaces is dropped after its lock is released. Built on `std` only.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use crate::frame::VideoFrame;

/// Which video a frame belongs to.
///
/// `Debug` prints [`VideoKey::CameraBackground`]'s id as a short hash (camera backgrounds
/// spec §12: no background id in clear in a log); every other key prints as derived.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum VideoKey {
    /// A remote participant's video track, by LiveKit track sid.
    Remote { sid: String },
    /// What this client is capturing (its own stream tile).
    LocalCapture,
    /// A stream's preview thumbnail, by stream key.
    Preview { stream_key: String },
    /// A capture source's thumbnail in the source picker, by source id.
    Source { id: String },
    /// A playing video attachment, video embed or GIFV (`flaxative-media-playback`), by the
    /// player id the store hands out.
    Media { id: u64 },
    /// This client's own camera, live or in the camera preview (Camera spec §5.1). Remote
    /// cameras use [`VideoKey::Remote`].
    LocalCamera,
    /// The capture device selected in the share picker's Devices tab, before it is streamed
    /// (capture card spec §3). Never published to the room.
    DevicePreview,
    /// A custom camera background's thumbnail in the background gallery, by the background's
    /// id (camera backgrounds spec §5.3, D15): a still frame published by the runtime's
    /// background store, never animated and never sent to the room.
    CameraBackground { id: String },
}

impl std::fmt::Debug for VideoKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VideoKey::Remote { sid } => f.debug_struct("Remote").field("sid", sid).finish(),
            VideoKey::LocalCapture => f.write_str("LocalCapture"),
            VideoKey::Preview { stream_key } => f
                .debug_struct("Preview")
                .field("stream_key", stream_key)
                .finish(),
            VideoKey::Source { id } => f.debug_struct("Source").field("id", id).finish(),
            VideoKey::Media { id } => f.debug_struct("Media").field("id", id).finish(),
            VideoKey::LocalCamera => f.write_str("LocalCamera"),
            VideoKey::DevicePreview => f.write_str("DevicePreview"),
            VideoKey::CameraBackground { id } => f
                .debug_struct("CameraBackground")
                .field("id", &format_args!("{}", id_hash(id)))
                .finish(),
        }
    }
}

/// A short, stable stand-in for an id in `Debug` output: FNV-1a 32 as `#xxxxxxxx`, the format
/// `flaxative_capture::camera::id_hash` gives device ids.
fn id_hash(id: &str) -> String {
    let hash = id.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    format!("#{hash:08x}")
}

type Entry = Option<Arc<(u64, VideoFrame)>>;

/// One key's frame: two slots, the current one named by `current`.
struct Slot {
    slots: [RwLock<Entry>; 2],
    current: AtomicUsize,
    generation: AtomicU64,
    /// Serialises writers of this key (readers never take it).
    writer: Mutex<()>,
}

impl Slot {
    fn new() -> Self {
        Slot {
            slots: [RwLock::new(None), RwLock::new(None)],
            current: AtomicUsize::new(0),
            generation: AtomicU64::new(0),
            writer: Mutex::new(()),
        }
    }

    fn publish(&self, counter: &AtomicU64, frame: VideoFrame) {
        let _writer = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        // Taken under the writer lock, so a key's generations only ever grow.
        let generation = counter.fetch_add(1, Ordering::Relaxed);
        let next = 1 - self.current.load(Ordering::Acquire);
        let replaced = {
            let mut slot = self.slots[next]
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            slot.replace(Arc::new((generation, frame)))
        };
        self.generation.store(generation, Ordering::Release);
        self.current.store(next, Ordering::Release);
        // Clear the slot that is now the spare, so the frame it held is not kept alive by the
        // bus (readers that cloned it keep their own reference).
        let stale = {
            let mut spare = self.slots[1 - next]
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            spare.take()
        };
        drop(replaced);
        drop(stale);
    }

    fn get(&self) -> Option<(u64, VideoFrame)> {
        loop {
            let current = self.current.load(Ordering::Acquire);
            let entry = self.slots[current]
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            // An empty slot that is no longer current was cleared by a publish that happened
            // since the index was read: the frame is in the other slot now.
            if entry.is_some() || self.current.load(Ordering::Acquire) == current {
                return entry.map(|e| (e.0, e.1.clone()));
            }
        }
    }
}

struct Inner {
    keys: RwLock<HashMap<VideoKey, Arc<Slot>>>,
    next_generation: AtomicU64,
}

/// The latest frame per [`VideoKey`]. `Clone` shares the same bus.
#[derive(Clone)]
pub struct FrameBus {
    inner: Arc<Inner>,
}

impl Default for FrameBus {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for FrameBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrameBus")
            .field("keys", &self.keys())
            .finish()
    }
}

impl FrameBus {
    /// An empty bus.
    pub fn new() -> Self {
        FrameBus {
            inner: Arc::new(Inner {
                keys: RwLock::new(HashMap::new()),
                next_generation: AtomicU64::new(1),
            }),
        }
    }

    fn slot(&self, key: &VideoKey) -> Option<Arc<Slot>> {
        self.inner
            .keys
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .cloned()
    }

    /// Makes `frame` the latest frame of `key`, replacing (and dropping) the previous one.
    pub fn publish(&self, key: VideoKey, frame: VideoFrame) {
        let slot = match self.slot(&key) {
            Some(slot) => slot,
            None => self
                .inner
                .keys
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key)
                .or_insert_with(|| Arc::new(Slot::new()))
                .clone(),
        };
        slot.publish(&self.inner.next_generation, frame);
    }

    /// The latest frame of `key` and its generation, if it has one. Cheap: the frame's planes
    /// are shared, not copied.
    pub fn get(&self, key: &VideoKey) -> Option<(u64, VideoFrame)> {
        self.slot(key)?.get()
    }

    /// The generation of `key`'s latest frame, without touching the frame: what a view checks
    /// to decide whether to redraw.
    pub fn generation(&self, key: &VideoKey) -> Option<u64> {
        let slot = self.slot(key)?;
        match slot.generation.load(Ordering::Acquire) {
            0 => None,
            g => Some(g),
        }
    }

    /// Forgets `key` and drops its frame (views drop their textures when it is gone).
    pub fn remove(&self, key: &VideoKey) {
        let removed = self
            .inner
            .keys
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
        drop(removed);
    }

    /// Every key that currently has a frame, in no particular order.
    pub fn keys(&self) -> Vec<VideoKey> {
        self.inner
            .keys
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_key_is_distinct_from_other_keys() {
        let bus = FrameBus::new();
        let frame = |n: u8| VideoFrame::i420(2, 2, 0, vec![n; 4], vec![128], vec![128]);
        let keys = [
            VideoKey::Media { id: 1 },
            VideoKey::Media { id: 2 },
            VideoKey::Remote { sid: "1".into() },
            VideoKey::Source { id: "1".into() },
            VideoKey::Preview {
                stream_key: "1".into(),
            },
            VideoKey::LocalCapture,
            VideoKey::LocalCamera,
            VideoKey::DevicePreview,
        ];
        for (n, key) in keys.iter().enumerate() {
            bus.publish(key.clone(), frame(n as u8));
        }
        assert_eq!(bus.keys().len(), keys.len());
        for (n, key) in keys.iter().enumerate() {
            let (_, got) = bus.get(key).expect("published");
            assert_eq!(got, frame(n as u8), "{key:?}");
        }
        bus.remove(&VideoKey::Media { id: 1 });
        assert!(bus.get(&VideoKey::Media { id: 1 }).is_none());
        assert!(bus.get(&VideoKey::Media { id: 2 }).is_some());
    }

    #[test]
    fn camera_background_keys_are_distinct_and_removable() {
        let bus = FrameBus::new();
        let frame = |n: u8| VideoFrame::i420(2, 2, 0, vec![n; 4], vec![128], vec![128]);
        let a = VideoKey::CameraBackground {
            id: "0123456789abcdef".into(),
        };
        let b = VideoKey::CameraBackground {
            id: "fedcba9876543210".into(),
        };
        // The same text under another key is another video.
        let source = VideoKey::Source {
            id: "0123456789abcdef".into(),
        };
        bus.publish(a.clone(), frame(1));
        bus.publish(b.clone(), frame(2));
        bus.publish(source.clone(), frame(3));
        bus.publish(VideoKey::LocalCamera, frame(4));
        assert_eq!(bus.keys().len(), 4);
        assert_eq!(bus.get(&a).expect("published").1, frame(1));
        assert_eq!(bus.get(&b).expect("published").1, frame(2));
        assert_eq!(bus.get(&source).expect("published").1, frame(3));

        bus.remove(&a);
        assert!(bus.get(&a).is_none());
        assert!(bus.generation(&a).is_none());
        assert_eq!(bus.get(&b).expect("kept").1, frame(2));
        assert!(bus.get(&source).is_some());
        assert!(bus.get(&VideoKey::LocalCamera).is_some());
        assert_eq!(bus.keys().len(), 3);
    }

    #[test]
    fn camera_background_key_debug_hides_the_id() {
        let key = VideoKey::CameraBackground {
            id: "0123456789abcdef".into(),
        };
        let shown = format!("{key:?}");
        assert!(!shown.contains("0123456789abcdef"), "{shown}");
        assert_eq!(
            shown,
            format!("CameraBackground {{ id: {} }}", id_hash("0123456789abcdef"))
        );
        assert_eq!(id_hash(""), "#811c9dc5");
        assert_eq!(
            format!("{:?}", VideoKey::Source { id: "x".into() }),
            "Source { id: \"x\" }"
        );
        assert_eq!(format!("{:?}", VideoKey::LocalCamera), "LocalCamera");
    }
}
