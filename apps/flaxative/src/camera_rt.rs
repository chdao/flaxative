//! The camera runtime (Camera spec §5.5, §13): `Effect::Camera` carried out on a camera
//! back end (`flaxative_capture::camera`), its reports turned into `CoreEvent::Camera`, its
//! frames handed to the own tile and, while the camera is published, to the voice session.
//!
//! ```text
//! Effect::Camera ─▶ worker thread ─▶ CameraCapturer (V4L2 | Media Foundation | fake)
//! CameraOutput::Frame ─▶ FrameFilter (identity) ─▶ FrameBus[LocalCamera]                    (always)
//!                                               ─▶ VoiceHandle::push_camera (only while published)
//! Started / Stalled / Resumed / Ended, start failures, the camera list ─▶ CoreEvent::Camera
//! ```
//!
//! - The back end is driven from one worker thread of its own, as the screen capture's:
//!   opening a camera can take a moment, and must not hold up the runtime's task. The
//!   session's sink runs on the back end's capture thread and never blocks: a frame is a
//!   reference-counted buffer handed on, an event goes into the runtime's unbounded queue.
//! - **Opened only on request** (spec §13.1): the device is opened by
//!   [`CameraCommand::Start`] and nothing else. At startup the worker lists the cameras and
//!   watches for hot-plugs, and the runtime has them listed again when an account logs in
//!   (the store takes the list only then); none of this opens a device. Joining or
//!   reconnecting a call sends no command here.
//! - **Released at once** (spec §13.2): [`CameraCommand::Stop`] closes the device before the
//!   worker takes the next command; [`CameraRuntime::shutdown`] is called by the runtime's
//!   shutdown before anything that can wait (the gateway, local storage, the install on
//!   quit), and [`CameraRuntime`]'s `Drop` does the same, so a runtime task that is aborted or
//!   panics releases the camera too.
//! - **The room gets frames only while published**: between the room's confirmation of the
//!   camera's publication and its unpublish, as the store says
//!   ([`CameraRuntime::set_published`], from `voice.camera.is_published()` after every
//!   event). The bus gets every frame while the capture is open (preview and live); its key is
//!   removed when the capture stops or ends.
//! - **No frame leaves memory except to the encoder** (spec §13.4): frames go to the bus and
//!   the voice session, nowhere else; logs carry device names, sizes and rates, and device
//!   ids only as a short hash ([`flaxative_capture::camera::id_hash`]). The stream-preview
//!   uploader reads `FrameBus[LocalCapture]`, which the camera never writes.
//! - **A [`FrameFilter`] slot** sits between the capturer and its two sinks (spec §15): the
//!   identity today; background blur would go there, so that what is shown is what is sent.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;

use flaxative_capture as capture;
use flaxative_capture::camera::{
    CameraCapturer, CameraChoice, CameraError, CameraOutput, CameraSink, id_hash,
};
use flaxative_core::CoreEvent;
use flaxative_core::voice::DeviceId;
use flaxative_core::voice::camera::{
    CameraCommand, CameraDeviceInfo, CameraEnd, CameraEvent, CameraFailure, CameraTarget,
};
use flaxative_video::{FrameBus, VideoFrame, VideoKey};
use flaxative_voice::VoiceHandle;

use crate::audio_rt::Sink;

/// The camera back end the runtime uses.
///
/// By default ([`Runtime`](crate::Runtime) without
/// [`with_camera_backend`](crate::Runtime::with_camera_backend)): with `--devserver` or
/// `--camera-fake`, the fake camera (the camera test pattern); otherwise this OS's
/// ([`CameraBackend::system`]).
pub struct CameraBackend {
    camera: Box<dyn CameraCapturer>,
    name: String,
}

impl std::fmt::Debug for CameraBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CameraBackend")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// What a [`CameraBackend`] is, for `--debug-info`: its name (or why there is none) and the
/// names of the cameras it lists. Never a device id: those can carry a serial number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraInfo {
    /// The back end, or why there is none (`unavailable: …`).
    pub backend: String,
    /// The cameras' names, as the camera menu shows them.
    pub devices: Vec<String>,
}

/// The name of this OS's camera back end.
const SYSTEM_NAME: &str = if cfg!(target_os = "linux") {
    "V4L2"
} else if cfg!(windows) {
    "Media Foundation"
} else {
    "none"
};

impl CameraBackend {
    /// Captures with `camera`, named `name` in the debug information.
    pub fn new(camera: Box<dyn CameraCapturer>, name: impl Into<String>) -> Self {
        Self {
            camera,
            name: name.into(),
        }
    }

    /// This OS's back end (`flaxative_capture::camera::default_camera`): V4L2 on Linux, Media
    /// Foundation on Windows, or one that says why it cannot capture. Making it opens
    /// nothing.
    #[must_use]
    pub fn system() -> Self {
        Self::new(capture::camera::default_camera(), SYSTEM_NAME)
    }

    /// The fake camera (feature `capture-fake`): the camera test pattern from the devices
    /// `control` scripts.
    #[cfg(feature = "capture-fake")]
    #[must_use]
    pub fn fake(control: capture::camera::fake::FakeCameraControl) -> Self {
        Self::new(
            Box::new(capture::camera::fake::FakeCamera::new(control)),
            "fake (camera test pattern)",
        )
    }

    /// A back end that cannot capture, saying why.
    #[must_use]
    pub fn unsupported(reason: &str) -> Self {
        Self::new(
            Box::new(capture::Unsupported::new(reason)),
            format!("unavailable: {reason}"),
        )
    }

    /// What this back end is, with the names of the cameras it lists now. Listing opens no
    /// device.
    pub fn info(&mut self) -> CameraInfo {
        match self.camera.list() {
            Ok(devices) => CameraInfo {
                backend: self.name.clone(),
                devices: devices.into_iter().map(|device| device.name).collect(),
            },
            Err(CameraError::Unsupported(reason)) => CameraInfo {
                backend: format!("unavailable: {reason}"),
                devices: Vec::new(),
            },
            Err(error) => CameraInfo {
                backend: format!("{} (cannot list the cameras: {error})", self.name),
                devices: Vec::new(),
            },
        }
    }
}

/// A step between the camera and its sinks (spec §15): what it returns is what the own tile
/// shows and what the room is sent. Runs on the back end's capture thread, once per frame;
/// it must not block, and must never write the frame anywhere.
pub trait FrameFilter: Send + Sync {
    fn apply(&self, frame: VideoFrame) -> VideoFrame;
}

/// The filter of this build: frames go through unchanged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Identity;

impl FrameFilter for Identity {
    fn apply(&self, frame: VideoFrame) -> VideoFrame {
        frame
    }
}

/// What the worker is asked.
enum Message {
    /// The store's command.
    Command(CameraCommand),
    /// A camera came or went: list them again.
    Relist,
    /// Close the device and end. The worker answers on the sender once the device is closed.
    Shutdown(mpsc::Sender<()>),
}

/// The running camera worker.
pub(crate) struct CameraRuntime {
    messages: Option<mpsc::Sender<Message>>,
    thread: Option<JoinHandle<()>>,
    /// The room confirmed the camera's publication and it is not being taken down.
    published: Arc<AtomicBool>,
}

impl CameraRuntime {
    /// Starts the worker over `backend`, or over [`CameraBackend::system`], made on the
    /// worker's thread. It lists the cameras and watches for hot-plugs at once (neither
    /// opens a device); frames go to `bus` and, while published, to `voice`; reports to
    /// `sink`.
    pub(crate) fn start(
        backend: Option<CameraBackend>,
        voice: Arc<VoiceHandle>,
        bus: FrameBus,
        sink: Sink,
    ) -> Self {
        let (messages, receiver) = mpsc::channel();
        let published = Arc::new(AtomicBool::new(false));
        let watcher = messages.clone();
        let thread = {
            let published = Arc::clone(&published);
            std::thread::Builder::new()
                .name("fluxer-camera-worker".to_owned())
                .spawn(move || {
                    let backend = backend.unwrap_or_else(CameraBackend::system);
                    tracing::info!(backend = %backend.name, "camera: back end");
                    let mut worker = Worker {
                        camera: backend.camera,
                        voice,
                        bus,
                        sink,
                        published,
                        filter: Arc::new(Identity),
                        capturing: false,
                    };
                    worker.list();
                    worker.watch(watcher);
                    worker.run(&receiver);
                })
                .map_err(|error| tracing::error!(%error, "cannot start the camera worker"))
                .ok()
        };
        Self {
            messages: Some(messages),
            thread,
            published,
        }
    }

    /// Hands a command of the store to the worker; commands are carried out in order.
    pub(crate) fn execute(&self, command: CameraCommand) {
        // `CameraCommand`'s `Debug` prints a device id as a short hash.
        tracing::debug!(?command, "camera: command");
        if let Some(messages) = &self.messages
            && messages.send(Message::Command(command)).is_err()
        {
            tracing::warn!("the camera worker has stopped; a camera command was lost");
        }
    }

    /// Whether the room has the camera published: frames go to the voice session only
    /// while this is `true`. The runtime sets it from the store after every event, before
    /// the event's effects run (so an `UnpublishCamera` finds it already `false`).
    pub(crate) fn set_published(&self, published: bool) {
        if self.published.swap(published, Ordering::SeqCst) != published {
            tracing::debug!(published, "camera: frames to the room");
        }
    }

    /// Closes the device and ends the worker; returns once the device is closed. Called by
    /// the runtime's shutdown before anything that can wait, and by `Drop`. Idempotent.
    pub(crate) fn shutdown(&mut self) {
        self.published.store(false, Ordering::SeqCst);
        if let Some(messages) = self.messages.take() {
            let (done, closed) = mpsc::channel();
            if messages.send(Message::Shutdown(done)).is_ok() {
                // The worker answers once the device is closed; it is gone if it cannot.
                let _ = closed.recv();
            }
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for CameraRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Owns the back end on the worker thread.
struct Worker {
    camera: Box<dyn CameraCapturer>,
    voice: Arc<VoiceHandle>,
    bus: FrameBus,
    sink: Sink,
    published: Arc<AtomicBool>,
    filter: Arc<dyn FrameFilter>,
    /// A session was started and not stopped since.
    capturing: bool,
}

impl Worker {
    fn run(&mut self, messages: &mpsc::Receiver<Message>) {
        while let Ok(message) = messages.recv() {
            match message {
                Message::Command(command) => self.execute(command),
                Message::Relist => self.list(),
                Message::Shutdown(done) => {
                    self.stop();
                    let _ = done.send(());
                    return;
                }
            }
        }
        // Every sender is gone (cannot happen while the runtime holds one): close all the
        // same.
        self.stop();
    }

    fn report(&self, event: CameraEvent) {
        (self.sink)(CoreEvent::Camera(event));
    }

    fn execute(&mut self, command: CameraCommand) {
        match command {
            CameraCommand::List => self.list(),
            // The worker watches from its start; asked again, it lists again.
            CameraCommand::Watch => self.list(),
            CameraCommand::Start { device, target } => self.start(&device, target),
            CameraCommand::Stop => self.stop(),
        }
    }

    /// Lists the cameras for the store. Opens nothing.
    fn list(&mut self) {
        match self.camera.list() {
            Ok(devices) => {
                let names: Vec<&str> = devices.iter().map(|device| device.name.as_str()).collect();
                tracing::info!(count = devices.len(), ?names, "camera: cameras listed");
                self.report(CameraEvent::Devices(
                    devices
                        .into_iter()
                        .map(|device| CameraDeviceInfo {
                            id: DeviceId(device.id),
                            name: device.name,
                        })
                        .collect(),
                ));
            }
            Err(CameraError::Unsupported(reason)) => {
                tracing::info!(%reason, "camera: no camera back end");
                self.report(CameraEvent::Devices(Vec::new()));
                // The store disables the camera button with it; nothing was open.
                self.report(CameraEvent::Failed(CameraFailure::Unsupported));
            }
            Err(error) => {
                tracing::warn!(%error, "camera: the cameras could not be listed");
                self.report(CameraEvent::Devices(Vec::new()));
            }
        }
    }

    /// Lists again whenever a camera comes or goes, for as long as the back end lives.
    fn watch(&mut self, messages: mpsc::Sender<Message>) {
        let on_change = Box::new(move || {
            let _ = messages.send(Message::Relist);
        });
        if let Err(error) = self.camera.watch(on_change) {
            tracing::debug!(%error, "camera: hot-plugs are not watched");
        }
    }

    fn start(&mut self, device: &DeviceId, target: CameraTarget) {
        // The store stops before it starts again; a session left over (or one that ended by
        // itself) must not block this one. Harmless without a session.
        self.stop();
        let choice = if device.is_system_default() {
            CameraChoice::Default
        } else {
            CameraChoice::Device(device.0.clone())
        };
        let device_hash = if device.is_system_default() {
            "default".to_owned()
        } else {
            id_hash(&device.0)
        };
        let sink = frame_sink(
            Arc::clone(&self.voice),
            self.bus.clone(),
            Arc::clone(&self.sink),
            Arc::clone(&self.published),
            Arc::clone(&self.filter),
        );
        let wanted = capture::camera::CameraTarget {
            width: target.width,
            height: target.height,
            fps: target.fps,
        };
        match self.camera.start(&choice, wanted, sink) {
            Ok(()) => {
                tracing::info!(
                    device = %device_hash,
                    width = target.width,
                    height = target.height,
                    fps = target.fps,
                    "camera: device opened"
                );
                self.capturing = true;
            }
            Err(error) => {
                tracing::warn!(device = %device_hash, %error, "camera: the capture did not start");
                self.report(CameraEvent::Failed(failure(&error)));
            }
        }
    }

    fn stop(&mut self) {
        // Closes the device and drops the sink before it returns: no frame of this session
        // comes after.
        self.camera.stop();
        if self.capturing {
            tracing::info!("camera: device closed");
            self.capturing = false;
        }
        self.bus.remove(&VideoKey::LocalCamera);
    }
}

/// The sink of a camera session: frames to the own tile and, while published, the room;
/// reports to the store. Runs on the back end's thread.
fn frame_sink(
    voice: Arc<VoiceHandle>,
    bus: FrameBus,
    sink: Sink,
    published: Arc<AtomicBool>,
    filter: Arc<dyn FrameFilter>,
) -> CameraSink {
    Box::new(move |output| match output {
        CameraOutput::Frame(frame) => {
            let frame = filter.apply(frame);
            // Both are reference counts of the same planes.
            bus.publish(VideoKey::LocalCamera, frame.clone());
            if published.load(Ordering::SeqCst) {
                voice.push_camera(frame);
            }
        }
        CameraOutput::Started { width, height, fps } => {
            tracing::info!(width, height, fps, "camera: capture started");
            sink(CoreEvent::Camera(CameraEvent::Started {
                width,
                height,
                fps,
            }));
        }
        CameraOutput::Stalled => {
            tracing::info!("camera: no frame for a while");
            sink(CoreEvent::Camera(CameraEvent::Stalled));
        }
        CameraOutput::Resumed => {
            tracing::info!("camera: frames again");
            sink(CoreEvent::Camera(CameraEvent::Resumed));
        }
        CameraOutput::Ended(end) => {
            tracing::info!(?end, "camera: the capture ended");
            bus.remove(&VideoKey::LocalCamera);
            let reason = match end {
                capture::camera::CameraEnd::DeviceLost => CameraEnd::DeviceLost,
            };
            sink(CoreEvent::Camera(CameraEvent::Ended { reason }));
        }
        // A frame that did not decode, a read that failed before the end, …: the session goes
        // on or ends with `Ended`. At `warn`, so that a normal log shows why a camera sends
        // nothing (#1262); the text holds no frame data, no device name and no path.
        CameraOutput::Error(error) => tracing::warn!(%error, "camera: capture error"),
    })
}

/// The store's word for a back end's refusal (spec §11).
pub(crate) fn failure(error: &CameraError) -> CameraFailure {
    match error {
        CameraError::Unsupported(_) => CameraFailure::Unsupported,
        CameraError::NotFound => CameraFailure::NotFound,
        CameraError::Busy => CameraFailure::Busy,
        CameraError::NotAllowed => CameraFailure::NotAllowed,
        CameraError::Backend(text) => CameraFailure::Other(text.clone()),
        CameraError::AlreadyStarted => CameraFailure::Other(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_map_to_the_stores_failures() {
        assert_eq!(
            failure(&CameraError::Unsupported("no".into())),
            CameraFailure::Unsupported
        );
        assert_eq!(failure(&CameraError::NotFound), CameraFailure::NotFound);
        assert_eq!(failure(&CameraError::Busy), CameraFailure::Busy);
        assert_eq!(failure(&CameraError::NotAllowed), CameraFailure::NotAllowed);
        assert_eq!(
            failure(&CameraError::Backend("ioctl failed".into())),
            CameraFailure::Other("ioctl failed".into())
        );
        assert!(matches!(
            failure(&CameraError::AlreadyStarted),
            CameraFailure::Other(_)
        ));
    }

    #[test]
    fn the_identity_filter_changes_nothing() {
        let frame = flaxative_video::pattern::TestPattern::camera(64, 32).frame(3);
        assert_eq!(Identity.apply(frame.clone()), frame);
    }

    #[test]
    fn an_unsupported_back_end_says_why() {
        let backend = CameraBackend::unsupported("not here");
        assert_eq!(backend.name, "unavailable: not here");
    }
}
