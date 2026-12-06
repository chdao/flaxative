//! The fake camera (feature `fake`): the camera test pattern
//! ([`TestPattern::camera`], left-right asymmetric, with the frame counter) from a scripted
//! device list, scripted through [`FakeCameraControl`], with counters of what was opened. For
//! this crate's tests, the runtime's tests, `--camera-fake` and the devserver. Never part of a
//! release build, and not a camera: it ignores `FLUXER_CAMERA_FORBID`.
//!
//! ```text
//! let control = FakeCameraControl::new();
//! let camera = FakeCamera::new(control.clone());
//! // … hand it to the runtime, then script the devices:
//! control.fail_next_start(CameraError::Busy); // the next start fails, nothing opens
//! control.stall();                             // Stalled after the stall timeout
//! control.lose_device();                       // Ended(DeviceLost), once, and closed
//! control.unplug("fake:integrated");           // the watchers fire
//! assert_eq!(control.open_now(), 0);
//! ```
//!
//! Several `FakeCamera`s on one control share its devices: a device open in one is
//! [`CameraError::Busy`] to the others, as a real camera held by another program.

use std::fmt;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use flaxative_video::convert::PREFER_UNCOMPRESSED;
use flaxative_video::pattern::TestPattern;

use super::format::{self, FrameInterval, Mode, PixelLayout};
use super::{
    CameraCapturer, CameraChoice, CameraDevice, CameraEnd, CameraError, CameraOutput, CameraSink,
    CameraTarget,
};
use crate::screen::{Pacer, STALL_AFTER, StallDetector};

/// The modes of the fake's webcams unless scripted otherwise: a small 16:9 YUYV mode (cheap
/// to draw in tests), 4:3 and 720p YUYV, and MJPEG up to 1080p at 30 fps.
#[must_use]
pub fn webcam_modes() -> Vec<Mode> {
    let mode = |layout, width, height, fps| Mode {
        layout,
        width,
        height,
        interval: FrameInterval::fps(fps),
    };
    vec![
        mode(PixelLayout::Yuyv, 640, 360, 30),
        mode(PixelLayout::Yuyv, 640, 480, 30),
        mode(PixelLayout::Yuyv, 1280, 720, 10),
        mode(PixelLayout::Mjpeg, 1280, 720, 30),
        mode(PixelLayout::Mjpeg, 1920, 1080, 30),
    ]
}

fn card_mode(layout: PixelLayout, width: u32, height: u32, fps: u32) -> Mode {
    Mode {
        layout,
        width,
        height,
        interval: FrameInterval::fps(fps),
    }
}

/// A typical USB 2 capture card (capture card spec §4.2, §9; the modes of the common
/// MS2130-class HDMI cards as their documentation lists them): MJPEG from 640 × 480 to 4K,
/// 1080p and 720p at 60, 1440p and 4K at 30, and the slow YUYV modes USB 2 leaves room for.
#[must_use]
pub fn capture_card_modes() -> Vec<Mode> {
    vec![
        card_mode(PixelLayout::Yuyv, 640, 480, 30),
        card_mode(PixelLayout::Yuyv, 1280, 720, 10),
        card_mode(PixelLayout::Yuyv, 1920, 1080, 5),
        card_mode(PixelLayout::Mjpeg, 640, 480, 60),
        card_mode(PixelLayout::Mjpeg, 1280, 720, 60),
        card_mode(PixelLayout::Mjpeg, 1920, 1080, 30),
        card_mode(PixelLayout::Mjpeg, 1920, 1080, 60),
        card_mode(PixelLayout::Mjpeg, 2560, 1440, 30),
        card_mode(PixelLayout::Mjpeg, 3840, 2160, 30),
    ]
}

/// A capture card that sends MJPEG only, up to 1080p60.
#[must_use]
pub fn capture_card_mjpeg_1080p60_modes() -> Vec<Mode> {
    vec![
        card_mode(PixelLayout::Mjpeg, 640, 480, 60),
        card_mode(PixelLayout::Mjpeg, 1280, 720, 60),
        card_mode(PixelLayout::Mjpeg, 1920, 1080, 30),
        card_mode(PixelLayout::Mjpeg, 1920, 1080, 60),
    ]
}

/// A USB 3 capture card: NV12 up to 1080p60, MJPEG up to 4K at 30 and 60.
#[must_use]
pub fn capture_card_usb3_modes() -> Vec<Mode> {
    vec![
        card_mode(PixelLayout::Nv12, 1280, 720, 60),
        card_mode(PixelLayout::Nv12, 1920, 1080, 60),
        card_mode(PixelLayout::Mjpeg, 1280, 720, 60),
        card_mode(PixelLayout::Mjpeg, 1920, 1080, 60),
        card_mode(PixelLayout::Mjpeg, 2560, 1440, 60),
        card_mode(PixelLayout::Mjpeg, 3840, 2160, 30),
        card_mode(PixelLayout::Mjpeg, 3840, 2160, 60),
    ]
}

/// A capture card that reaches 30 frames per second at most, up to 1080p.
#[must_use]
pub fn capture_card_1080p30_modes() -> Vec<Mode> {
    vec![
        card_mode(PixelLayout::Yuyv, 1280, 720, 30),
        card_mode(PixelLayout::Mjpeg, 1280, 720, 30),
        card_mode(PixelLayout::Mjpeg, 1920, 1080, 30),
    ]
}

/// A 4:3 webcam's modes.
fn four_three_modes() -> Vec<Mode> {
    let mode = |layout, width, height| Mode {
        layout,
        width,
        height,
        interval: FrameInterval::fps(30),
    };
    vec![
        mode(PixelLayout::Yuyv, 640, 480),
        mode(PixelLayout::Mjpeg, 1280, 960),
    ]
}

#[derive(Clone, Debug)]
struct FakeDevice {
    device: CameraDevice,
    modes: Vec<Mode>,
}

/// An open device, as the control sees it.
#[derive(Debug)]
struct Session {
    /// Tells a session's thread from a later one's.
    id: u64,
    /// The `FakeCamera` that opened it.
    owner: u64,
    device: String,
    mode: Mode,
    target: CameraTarget,
    /// Set by a loss or an unplug; the thread closes the session and reports it.
    end: Option<CameraEnd>,
}

type Watcher = Arc<Mutex<Box<dyn Fn() + Send>>>;

struct Shared {
    devices: Vec<FakeDevice>,
    fail_next: Option<CameraError>,
    stalled: bool,
    stall_after: Duration,
    sessions: Vec<Session>,
    watchers: Vec<(u64, Watcher)>,
    opened: u64,
    listed: u64,
    next_id: u64,
}

impl Shared {
    fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn find(&self, choice: &CameraChoice) -> Option<&FakeDevice> {
        match choice {
            CameraChoice::Default => self.devices.first(),
            CameraChoice::Device(id) => self.devices.iter().find(|d| &d.device.id == id),
        }
    }
}

/// Scripts the fake cameras and reports what was done to them. `Clone`: every clone controls
/// the same devices.
#[derive(Clone)]
pub struct FakeCameraControl {
    inner: Arc<(Mutex<Shared>, Condvar)>,
}

impl fmt::Debug for FakeCameraControl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shared = self.lock();
        f.debug_struct("FakeCameraControl")
            .field("devices", &shared.devices.len())
            .field("open_now", &shared.sessions.len())
            .finish_non_exhaustive()
    }
}

impl Default for FakeCameraControl {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeCameraControl {
    /// Two cameras: "Integrated Camera" (`fake:integrated`, [`webcam_modes`]) and
    /// "USB Camera" (`fake:usb`, 4:3 only). Stalls are reported after [`STALL_AFTER`].
    pub fn new() -> Self {
        let device = |id: &str, name: &str, modes| FakeDevice {
            device: CameraDevice {
                id: id.into(),
                name: name.into(),
            },
            modes,
        };
        FakeCameraControl {
            inner: Arc::new((
                Mutex::new(Shared {
                    devices: vec![
                        device("fake:integrated", "Integrated Camera", webcam_modes()),
                        device("fake:usb", "USB Camera", four_three_modes()),
                    ],
                    fail_next: None,
                    stalled: false,
                    stall_after: STALL_AFTER,
                    sessions: Vec::new(),
                    watchers: Vec::new(),
                    opened: 0,
                    listed: 0,
                    next_id: 0,
                }),
                Condvar::new(),
            )),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        // A panicking sink poisons nothing we cannot go on with.
        self.inner.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn notify(&self) {
        self.inner.1.notify_all();
    }

    /// Calls every watcher, outside the lock (a watcher may list the cameras).
    fn fire_watchers(&self) {
        let watchers: Vec<Watcher> = self
            .lock()
            .watchers
            .iter()
            .map(|(_, w)| w.clone())
            .collect();
        for watcher in watchers {
            let on_change = watcher.lock().unwrap_or_else(|e| e.into_inner());
            on_change();
        }
    }

    /// The cameras `list` returns.
    pub fn devices(&self) -> Vec<CameraDevice> {
        self.lock()
            .devices
            .iter()
            .map(|d| d.device.clone())
            .collect()
    }

    /// Replaces the camera list (each with [`webcam_modes`]) without firing the watchers:
    /// for scripting before the test starts.
    pub fn set_devices(&self, devices: Vec<CameraDevice>) {
        self.lock().devices = devices
            .into_iter()
            .map(|device| FakeDevice {
                device,
                modes: webcam_modes(),
            })
            .collect();
    }

    /// A camera with [`webcam_modes`] is plugged in: listed last (or replacing one with the
    /// same id), and the watchers fire.
    pub fn plug(&self, device: CameraDevice) {
        self.plug_with_modes(device, webcam_modes());
    }

    /// A camera with these modes (any size, aspect ratio and rate: a capture card) is plugged
    /// in; the watchers fire.
    pub fn plug_with_modes(&self, device: CameraDevice, modes: Vec<Mode>) {
        {
            let mut shared = self.lock();
            let fake = FakeDevice { device, modes };
            match shared
                .devices
                .iter_mut()
                .find(|d| d.device.id == fake.device.id)
            {
                Some(existing) => *existing = fake,
                None => shared.devices.push(fake),
            }
        }
        self.fire_watchers();
    }

    /// The camera `id` is unplugged: no longer listed, a session on it ends with
    /// `Ended(DeviceLost)`, and the watchers fire. Nothing happens for an unknown id.
    pub fn unplug(&self, id: &str) {
        {
            let mut shared = self.lock();
            let before = shared.devices.len();
            shared.devices.retain(|d| d.device.id != id);
            if shared.devices.len() == before {
                return;
            }
            for session in shared.sessions.iter_mut().filter(|s| s.device == id) {
                session.end.get_or_insert(CameraEnd::DeviceLost);
            }
        }
        self.notify();
        self.fire_watchers();
    }

    /// The next `start` fails with `error` and opens nothing (`Busy`, `NotAllowed`, …).
    pub fn fail_next_start(&self, error: CameraError) {
        self.lock().fail_next = Some(error);
    }

    /// Every running session loses its device (the OS took it away): each reports
    /// `Ended(DeviceLost)` once, after closing. The device stays listed.
    pub fn lose_device(&self) {
        for session in self.lock().sessions.iter_mut() {
            session.end.get_or_insert(CameraEnd::DeviceLost);
        }
        self.notify();
    }

    /// The cameras stop delivering frames; sessions report `Stalled` after the stall timeout.
    pub fn stall(&self) {
        self.lock().stalled = true;
        self.notify();
    }

    /// The cameras deliver frames again (`Resumed` first if `Stalled` was reported).
    pub fn resume(&self) {
        self.lock().stalled = false;
        self.notify();
    }

    /// How long without frames counts as a stall, for sessions started after this
    /// (default [`STALL_AFTER`]).
    pub fn set_stall_after(&self, after: Duration) {
        self.lock().stall_after = after;
    }

    /// How many times a device was opened (`start` that succeeded, and `modes`).
    pub fn opened(&self) -> u64 {
        self.lock().opened
    }

    /// How many devices are open now.
    pub fn open_now(&self) -> usize {
        self.lock().sessions.len()
    }

    /// How many times the cameras were listed.
    pub fn listed(&self) -> u64 {
        self.lock().listed
    }

    /// The device of the first open session.
    pub fn running_device(&self) -> Option<String> {
        self.lock().sessions.first().map(|s| s.device.clone())
    }

    /// The mode the first open session asked the device for.
    pub fn running_mode(&self) -> Option<Mode> {
        self.lock().sessions.first().map(|s| s.mode)
    }

    /// The target of the first open session.
    pub fn running_target(&self) -> Option<CameraTarget> {
        self.lock().sessions.first().map(|s| s.target)
    }
}

/// A [`CameraCapturer`] that captures [`TestPattern::camera`] from the control's devices.
#[derive(Debug)]
pub struct FakeCamera {
    control: FakeCameraControl,
    /// This capturer, among the control's.
    owner: u64,
    thread: Option<JoinHandle<()>>,
}

impl FakeCamera {
    pub fn new(control: FakeCameraControl) -> Self {
        let owner = control.lock().next_id();
        FakeCamera {
            control,
            owner,
            thread: None,
        }
    }

    fn join(&mut self) {
        if let Some(thread) = self.thread.take() {
            // A panic in the sink ends that session only.
            let _ = thread.join();
        }
    }
}

impl CameraCapturer for FakeCamera {
    fn list(&mut self) -> Result<Vec<CameraDevice>, CameraError> {
        let mut shared = self.control.lock();
        shared.listed += 1;
        Ok(shared.devices.iter().map(|d| d.device.clone()).collect())
    }

    fn watch(&mut self, on_change: Box<dyn Fn() + Send>) -> Result<(), CameraError> {
        let mut shared = self.control.lock();
        shared.watchers.retain(|(owner, _)| *owner != self.owner);
        shared
            .watchers
            .push((self.owner, Arc::new(Mutex::new(on_change))));
        Ok(())
    }

    fn modes(&mut self, device: &CameraChoice) -> Result<Vec<Mode>, CameraError> {
        let mut shared = self.control.lock();
        let modes = shared
            .find(device)
            .map(|d| d.modes.clone())
            .ok_or(CameraError::NotFound)?;
        // A real back end opens the device to ask, and closes it before returning.
        shared.opened += 1;
        Ok(modes)
    }

    fn start(
        &mut self,
        device: &CameraChoice,
        target: CameraTarget,
        sink: CameraSink,
    ) -> Result<(), CameraError> {
        let id = {
            let mut shared = self.control.lock();
            if shared.sessions.iter().any(|s| s.owner == self.owner) {
                return Err(CameraError::AlreadyStarted);
            }
            let fake = shared.find(device).cloned().ok_or(CameraError::NotFound)?;
            if let Some(error) = shared.fail_next.take() {
                return Err(error);
            }
            if shared.sessions.iter().any(|s| s.device == fake.device.id) {
                return Err(CameraError::Busy);
            }
            let mode = format::choose(&fake.modes, target, PREFER_UNCOMPRESSED)
                .ok_or_else(|| CameraError::Backend("the camera offers no usable mode".into()))?;
            let id = shared.next_id();
            shared.opened += 1;
            shared.sessions.push(Session {
                id,
                owner: self.owner,
                device: fake.device.id,
                mode,
                target,
                end: None,
            });
            id
        };
        // An earlier session that ended by itself left its thread behind.
        self.join();
        let control = self.control.clone();
        let thread = std::thread::Builder::new()
            .name("fake-camera".into())
            .spawn(move || camera_loop(control, id, sink))
            .map_err(|e| {
                self.control.lock().sessions.retain(|s| s.id != id);
                CameraError::Backend(e.to_string())
            })?;
        self.thread = Some(thread);
        Ok(())
    }

    fn stop(&mut self) {
        self.control
            .lock()
            .sessions
            .retain(|s| s.owner != self.owner);
        self.control.notify();
        self.join();
    }
}

impl Drop for FakeCamera {
    fn drop(&mut self) {
        self.stop();
        self.control
            .lock()
            .watchers
            .retain(|(owner, _)| *owner != self.owner);
    }
}

/// What the camera thread does next, decided under the lock.
enum Step {
    Exit,
    End(CameraEnd),
    Tick { stalled: bool },
}

fn camera_loop(control: FakeCameraControl, id: u64, mut sink: CameraSink) {
    let started = Instant::now();
    let Some((mode, target, stall_after)) = ({
        let shared = control.lock();
        let stall_after = shared.stall_after;
        shared
            .sessions
            .iter()
            .find(|s| s.id == id)
            .map(|s| (s.mode, s.target, stall_after))
    }) else {
        return;
    };
    // What a real back end delivers: the device's mode, fitted to the target, at the lower
    // of the two rates.
    let (width, height) = format::fitted_size(mode.width, mode.height, target);
    let fps = target.fps.min(mode.interval.rounded_fps()).max(1);
    sink(CameraOutput::Started { width, height, fps });
    let pattern = TestPattern::camera(width, height);
    let mut pacer = Pacer::new(fps, started);
    let mut stall = StallDetector::new(stall_after, started);
    let mut n: u32 = 0;
    loop {
        let step = {
            let (lock, condvar) = &*control.inner;
            let mut shared = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                let stalled = shared.stalled;
                let Some(at) = shared.sessions.iter().position(|s| s.id == id) else {
                    break Step::Exit;
                };
                if let Some(end) = shared.sessions[at].end {
                    // Closed before it is reported.
                    shared.sessions.remove(at);
                    break Step::End(end);
                }
                let now = Instant::now();
                if pacer.tick(now) {
                    break Step::Tick { stalled };
                }
                let wait = pacer.deadline().saturating_duration_since(now);
                shared = condvar
                    .wait_timeout(shared, wait)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
        };
        match step {
            Step::Exit => return,
            Step::End(end) => {
                sink(CameraOutput::Ended(end));
                return;
            }
            Step::Tick { stalled } => {
                let now = Instant::now();
                if stalled {
                    if stall.poll(now).is_some() {
                        sink(CameraOutput::Stalled);
                    }
                    continue;
                }
                if stall.frame(now).is_some() {
                    sink(CameraOutput::Resumed);
                }
                let mut frame = pattern.frame(n);
                frame.timestamp_us = now.duration_since(started).as_micros() as i64;
                n = n.wrapping_add(1);
                sink(CameraOutput::Frame(frame));
            }
        }
    }
}
