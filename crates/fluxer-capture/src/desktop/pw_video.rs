//! A PipeWire video stream read in Rust: the frames of a ScreenCast node that KWin made for
//! this process ([`kwin`](super::kwin), `zkde_screencast_unstable_v1`), on a thread of its
//! own.
//!
//! The stream asks for BGRx or BGRA (libyuv's ARGB in memory order, what
//! [`bgra_to_i420_fit`](super::bgra_to_i420_fit) takes) and offers no DRM modifier, so the
//! compositor negotiates MemFd buffers: it reads its picture back itself once drawn, and the
//! copy here is of finished pixels (the reason libwebrtc's portal stream is MemFd on the
//! NVIDIA driver, #589). `process` copies the newest buffer into a slot that the capture
//! thread takes ([`PwVideo::take`]); a buffer flagged corrupted or without data (KWin sends
//! those when only the cursor moved) is skipped.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use pipewire as pw;
use pw::context::ContextRc;
use pw::main_loop::MainLoopRc;
use pw::properties::properties;
use pw::spa;

use crate::error::CaptureError;

/// How long [`PwVideo::start`] waits for the stream's thread to connect.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// One copied picture: tightly or loosely packed BGRx/BGRA rows, `stride` bytes apart.
#[derive(Debug, Default)]
pub(crate) struct Picture {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) stride: u32,
    pub(crate) data: Vec<u8>,
}

#[derive(Debug, Default)]
struct Shared {
    /// The newest picture not yet taken.
    latest: Mutex<Option<Picture>>,
    /// The stream failed or was disconnected after it had streamed.
    ended: AtomicBool,
}

/// A running video stream on one PipeWire node. Dropping it stops the stream and joins its
/// thread.
pub(crate) struct PwVideo {
    shared: Arc<Shared>,
    stop: Option<pw::channel::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for PwVideo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PwVideo")
            .field("ended", &self.has_ended())
            .finish_non_exhaustive()
    }
}

impl PwVideo {
    /// Connects a stream to `node` on this session's PipeWire daemon.
    pub(crate) fn start(node: u32) -> Result<Self, CaptureError> {
        if !super::initialize_pipewire() {
            return Err(CaptureError::Unsupported(
                "no PipeWire (libpipewire-0.3.so.0 cannot be loaded)".into(),
            ));
        }
        let shared = Arc::new(Shared::default());
        let (stop_tx, stop_rx) = pw::channel::channel::<()>();
        let (ready_tx, ready_rx) = sync_channel(1);
        let thread_shared = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("fluxer-pw-video".into())
            .spawn(move || run(node, &thread_shared, stop_rx, &ready_tx))
            .map_err(|e| CaptureError::Backend(format!("cannot start the PipeWire thread: {e}")))?;
        let mut video = PwVideo {
            shared,
            stop: Some(stop_tx),
            thread: Some(thread),
        };
        match ready_rx.recv_timeout(CONNECT_TIMEOUT) {
            Ok(Ok(())) => Ok(video),
            Ok(Err(error)) => {
                video.shut_down();
                Err(error)
            }
            Err(_) => {
                video.shut_down();
                Err(CaptureError::Backend(
                    "PipeWire did not answer in time".into(),
                ))
            }
        }
    }

    /// The newest picture since the last call, if any.
    pub(crate) fn take(&self) -> Option<Picture> {
        self.shared
            .latest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }

    /// The stream failed, or the node went away.
    pub(crate) fn has_ended(&self) -> bool {
        self.shared.ended.load(Ordering::Acquire)
    }

    fn shut_down(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for PwVideo {
    fn drop(&mut self) {
        self.shut_down();
    }
}

/// What the stream's callbacks keep.
struct StreamData {
    shared: Arc<Shared>,
    format: spa::param::video::VideoInfoRaw,
    streamed: bool,
}

fn run(
    node: u32,
    shared: &Arc<Shared>,
    stop: pw::channel::Receiver<()>,
    ready: &std::sync::mpsc::SyncSender<Result<(), CaptureError>>,
) {
    let fail = |error: CaptureError| {
        let _ = ready.send(Err(error));
    };
    let Ok(mainloop) = MainLoopRc::new(None) else {
        return fail(CaptureError::Backend("PipeWire main loop".into()));
    };
    let Ok(context) = ContextRc::new(&mainloop, None) else {
        return fail(CaptureError::Backend("PipeWire context".into()));
    };
    let Ok(core) = context.connect_rc(None) else {
        return fail(CaptureError::Unsupported(
            "no PipeWire daemon (cannot connect)".into(),
        ));
    };
    let stream = match build_stream(&core, node, shared) {
        Ok(stream) => stream,
        Err(error) => {
            return fail(CaptureError::Backend(format!(
                "cannot connect to the window's PipeWire stream: {error}"
            )));
        }
    };
    let mainloop_for_stop = mainloop.downgrade();
    let _stop = stop.attach(mainloop.loop_(), move |()| {
        if let Some(mainloop) = mainloop_for_stop.upgrade() {
            mainloop.quit();
        }
    });
    let _ = ready.send(Ok(()));
    mainloop.run();
    let (stream, _listener) = stream;
    let _ = stream.disconnect();
}

fn build_stream(
    core: &pw::core::CoreRc,
    node: u32,
    shared: &Arc<Shared>,
) -> Result<(pw::stream::StreamRc, pw::stream::StreamListener<StreamData>), pw::Error> {
    let props = properties! {
        *pw::keys::MEDIA_TYPE => "Video",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Screen",
        *pw::keys::APP_NAME => crate::pipewire_audio::self_identity::CLIENT_APPLICATION_NAME,
        "node.dont-reconnect" => "true",
    };
    let stream = pw::stream::StreamRc::new(core.clone(), "flaxative-window-capture", props)?;
    let data = StreamData {
        shared: Arc::clone(shared),
        format: spa::param::video::VideoInfoRaw::new(),
        streamed: false,
    };
    let listener = stream
        .add_local_listener_with_user_data(data)
        .state_changed(|_, data, old, new| match new {
            pw::stream::StreamState::Error(message) => {
                tracing::warn!(%message, "screen capture: the KWin stream failed");
                data.shared.ended.store(true, Ordering::Release);
            }
            pw::stream::StreamState::Unconnected if data.streamed => {
                tracing::debug!("screen capture: the KWin stream was disconnected");
                data.shared.ended.store(true, Ordering::Release);
            }
            pw::stream::StreamState::Streaming if !data.streamed => {
                data.streamed = true;
                tracing::debug!("screen capture: the KWin stream is streaming");
            }
            new => tracing::trace!(?old, ?new, "screen capture: KWin stream state"),
        })
        .param_changed(|_, data, id, param| {
            let Some(param) = param else { return };
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let Ok((media_type, media_subtype)) = spa::param::format_utils::parse_format(param)
            else {
                return;
            };
            if media_type != spa::param::format::MediaType::Video
                || media_subtype != spa::param::format::MediaSubtype::Raw
            {
                return;
            }
            if data.format.parse(param).is_ok() {
                tracing::debug!(
                    format = ?data.format.format(),
                    width = data.format.size().width,
                    height = data.format.size().height,
                    "screen capture: KWin stream format"
                );
            }
        })
        .process(|stream, data| {
            // The newest buffer only: older queued ones are returned unread.
            let mut newest = None;
            while let Some(buffer) = stream.dequeue_buffer() {
                newest = Some(buffer);
            }
            let Some(mut buffer) = newest else { return };
            let size = data.format.size();
            let datas = buffer.datas_mut();
            let Some(first) = datas.first_mut() else {
                return;
            };
            let chunk = first.chunk();
            let corrupted = chunk.flags().contains(spa::buffer::ChunkFlags::CORRUPTED);
            let offset = chunk.offset() as usize;
            let chunk_size = chunk.size() as usize;
            let stride = u32::try_from(chunk.stride()).unwrap_or(0);
            if corrupted || chunk_size == 0 || stride == 0 || size.width == 0 || size.height == 0 {
                return;
            }
            let Some(raw) = first.data() else { return };
            let needed = stride as usize * size.height as usize;
            let Some(bytes) = offset
                .checked_add(needed)
                .filter(|end| *end <= raw.len())
                .map(|end| &raw[offset..end])
            else {
                return;
            };
            let mut slot = data
                .shared
                .latest
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut picture = slot.take().unwrap_or_default();
            picture.width = size.width;
            picture.height = size.height;
            picture.stride = stride;
            picture.data.clear();
            picture.data.extend_from_slice(bytes);
            *slot = Some(picture);
        })
        .register()?;

    let format = pw::spa::pod::object!(
        pw::spa::utils::SpaTypes::ObjectParamFormat,
        pw::spa::param::ParamType::EnumFormat,
        pw::spa::pod::property!(
            pw::spa::param::format::FormatProperties::MediaType,
            Id,
            pw::spa::param::format::MediaType::Video
        ),
        pw::spa::pod::property!(
            pw::spa::param::format::FormatProperties::MediaSubtype,
            Id,
            pw::spa::param::format::MediaSubtype::Raw
        ),
        pw::spa::pod::property!(
            pw::spa::param::format::FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            pw::spa::param::video::VideoFormat::BGRx,
            pw::spa::param::video::VideoFormat::BGRx,
            pw::spa::param::video::VideoFormat::BGRA
        ),
        pw::spa::pod::property!(
            pw::spa::param::format::FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            pw::spa::utils::Rectangle {
                width: 1280,
                height: 720
            },
            pw::spa::utils::Rectangle {
                width: 1,
                height: 1
            },
            pw::spa::utils::Rectangle {
                width: 16384,
                height: 16384
            }
        ),
        pw::spa::pod::property!(
            pw::spa::param::format::FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            pw::spa::utils::Fraction { num: 60, denom: 1 },
            pw::spa::utils::Fraction { num: 0, denom: 1 },
            pw::spa::utils::Fraction {
                num: 1000,
                denom: 1
            }
        ),
    );
    let bytes = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(format),
    )
    .map_err(|_| pw::Error::CreationFailed)?
    .0
    .into_inner();
    let mut params = [spa::pod::Pod::from_bytes(&bytes).ok_or(pw::Error::CreationFailed)?];
    stream.connect(
        spa::utils::Direction::Input,
        Some(node),
        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
        &mut params,
    )?;
    Ok((stream, listener))
}
