//! Real devices through `cpal`: PipeWire on Linux (ALSA when no PipeWire daemon answers),
//! WASAPI on Windows, CoreAudio on macOS.
//!
//! On Linux the lists come from a PipeWire registry snapshot filtered like the original's
//! (`pipewire_devices`, audio devices spec §3.1) and the streams from `cpal`'s PipeWire host;
//! the ALSA fallback lists only `default`, `pipewire`, `pulse` and one `sysdefault` per card.
//!
//! `cpal` hands out samples in the device's own format; the callbacks here convert to and
//! from `i16` in a buffer allocated when the stream is built, so nothing is allocated on the
//! real-time thread.

use std::str::FromStr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, Sample, SampleFormat, SizedSample};

use crate::host::{
    AudioHost, AudioStream, DeviceInfo, Direction, ErrorCallback, HostError, HostEvent,
    HostListener, InputCallback, InputCallbackFactory, OutputCallback, OutputCallbackFactory,
    StreamError, StreamFormat,
};
#[cfg(target_os = "linux")]
use crate::pipewire_devices;

/// How often the device lists are compared to notice a change. `cpal` has no notification
/// for it, and listing does not open any device.
const WATCH_INTERVAL: Duration = Duration::from_secs(3);

/// How long stopping the watcher waits for its thread: a listing in progress ends within
/// its deadline (two seconds for PipeWire). A thread still listing then is left behind.
const WATCH_STOP_WAIT: Duration = Duration::from_secs(5);

/// The watcher threads running, process-wide (for the tests).
static WATCHERS_RUNNING: AtomicUsize = AtomicUsize::new(0);

/// Sample frames converted per step inside a callback.
const SCRATCH_FRAMES: usize = 2_048;

/// Setting this environment variable to `alsa` makes [`CpalHost`] use ALSA on Linux even
/// when a PipeWire daemon answers (the escape hatch of audio devices spec §8).
pub const HOST_ENV: &str = "FLUXER_AUDIO_HOST";

/// How long a PipeWire listing may take before it counts as failed.
#[cfg(target_os = "linux")]
const LIST_DEADLINE: Duration = Duration::from_secs(2);

/// The system's sound devices, through `cpal`.
pub struct CpalHost {
    shared: Arc<Shared>,
}

struct Shared {
    backend: Backend,
    listener: Mutex<Option<HostListener>>,
    /// The watcher thread, while one runs.
    watching: Mutex<Option<Watcher>>,
}

/// The thread that compares the device lists. It lists through PipeWire or ALSA, so it is
/// stopped and joined when the listener goes or the host does (#1389): left running, it
/// could be in those libraries while the process exits.
struct Watcher {
    stop: Arc<Stop>,
    /// Closed when the thread ends.
    done: std::sync::mpsc::Receiver<()>,
    thread: std::thread::JoinHandle<()>,
}

/// Tells the watcher to stop, waking it from its pause between listings.
#[derive(Default)]
struct Stop {
    stopped: Mutex<bool>,
    changed: Condvar,
}

impl Stop {
    fn signal(&self) {
        *self.stopped.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.changed.notify_all();
    }

    /// Pauses for `time`; returns whether the watcher was told to stop.
    fn pause(&self, time: Duration) -> bool {
        let stopped = self.stopped.lock().unwrap_or_else(PoisonError::into_inner);
        let (stopped, _) = self
            .changed
            .wait_timeout_while(stopped, time, |stopped| !*stopped)
            .unwrap_or_else(PoisonError::into_inner);
        *stopped
    }
}

impl Watcher {
    /// Stops the thread and waits for it, at most [`WATCH_STOP_WAIT`].
    fn finish(self) {
        self.stop.signal();
        match self.done.recv_timeout(WATCH_STOP_WAIT) {
            Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                let _ = self.thread.join();
            }
            // Still listing (a hung sound server): left behind rather than holding the caller.
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

/// Counts a watcher thread in [`WATCHERS_RUNNING`] while held.
struct WatcherRunning;

impl WatcherRunning {
    fn start() -> Self {
        WATCHERS_RUNNING.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for WatcherRunning {
    fn drop(&mut self) {
        WATCHERS_RUNNING.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Drop for CpalHost {
    fn drop(&mut self) {
        self.shared.stop_watching();
    }
}

/// The sound system a [`CpalHost`] talks to, chosen once when it is made.
enum Backend {
    /// Linux with a PipeWire daemon. Lists come from registry snapshots; streams open on
    /// this `cpal` host, kept so PipeWire stays initialised and remade when a device
    /// appeared after it (its device list is fixed when it is made).
    #[cfg(target_os = "linux")]
    PipeWire(Mutex<cpal::Host>),
    /// Linux without PipeWire, or with `FLUXER_AUDIO_HOST=alsa`.
    #[cfg(target_os = "linux")]
    Alsa,
    /// `cpal`'s default host for the platform (WASAPI, CoreAudio), and its name.
    #[cfg(not(target_os = "linux"))]
    Platform(&'static str),
}

/// `pipewire::init`, for a binary in which the `pw_*` symbols are libpipewire's own.
#[cfg(target_os = "linux")]
fn plain_pipewire_init() -> bool {
    pipewire::init();
    true
}

#[cfg(not(target_os = "linux"))]
fn plain_pipewire_init() -> bool {
    false
}

impl Backend {
    #[cfg(target_os = "linux")]
    fn choose(init: fn() -> bool, host_env: Option<&str>) -> Self {
        if host_env.is_some_and(|value| value.trim().eq_ignore_ascii_case("alsa")) {
            return Self::Alsa;
        }
        if !init() {
            return Self::Alsa;
        }
        // Fails at once without a daemon to connect to, and after two seconds when one
        // does not answer (`cpal`'s own deadline).
        match cpal::host_from_id(cpal::HostId::PipeWire) {
            Ok(host) => Self::PipeWire(Mutex::new(host)),
            Err(_) => Self::Alsa,
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn choose(_init: fn() -> bool, _host_env: Option<&str>) -> Self {
        Self::Platform(cpal::default_host().id().name())
    }

    fn name(&self) -> &'static str {
        match self {
            #[cfg(target_os = "linux")]
            Self::PipeWire(_) => "pipewire",
            #[cfg(target_os = "linux")]
            Self::Alsa => "alsa",
            #[cfg(not(target_os = "linux"))]
            Self::Platform(name) => name,
        }
    }

    /// Both device lists, from one look at the system.
    fn snapshot(&self) -> Snapshot {
        match self {
            #[cfg(target_os = "linux")]
            Self::PipeWire(_) => match pipewire_devices::snapshot::take(LIST_DEADLINE) {
                Some((nodes, defaults)) => {
                    let devices = pipewire_devices::devices_from_nodes(&nodes, &defaults);
                    (Some(devices.inputs), Some(devices.outputs))
                }
                None => (None, None),
            },
            _ => (
                self.list(Direction::Input).ok(),
                self.list(Direction::Output).ok(),
            ),
        }
    }

    fn list(&self, direction: Direction) -> Result<Vec<DeviceInfo>, HostError> {
        match self {
            #[cfg(target_os = "linux")]
            Self::PipeWire(_) => {
                let (nodes, defaults) = pipewire_devices::snapshot::take(LIST_DEADLINE)
                    .ok_or_else(|| HostError::Backend("PipeWire did not answer".to_owned()))?;
                let devices = pipewire_devices::devices_from_nodes(&nodes, &defaults);
                Ok(match direction {
                    Direction::Input => devices.inputs,
                    Direction::Output => devices.outputs,
                })
            }
            #[cfg(target_os = "linux")]
            Self::Alsa => {
                let host = cpal::host_from_id(cpal::HostId::Alsa).map_err(backend)?;
                Ok(pipewire_devices::filter_alsa(&list(&host, direction)?))
            }
            #[cfg(not(target_os = "linux"))]
            Self::Platform(_) => list(&cpal::default_host(), direction),
        }
    }

    /// The device for a request and the label to name it by in errors.
    fn find(
        &self,
        direction: Direction,
        device: Option<&str>,
    ) -> Result<(cpal::Device, String), HostError> {
        match self {
            #[cfg(target_os = "linux")]
            Self::PipeWire(host) => find_pipewire(host, direction, device),
            #[cfg(target_os = "linux")]
            Self::Alsa => find(
                &cpal::host_from_id(cpal::HostId::Alsa).map_err(backend)?,
                direction,
                device,
            ),
            #[cfg(not(target_os = "linux"))]
            Self::Platform(_) => find(&cpal::default_host(), direction, device),
        }
    }
}

impl CpalHost {
    /// The platform's sound system. Never fails: a machine without sound has an empty
    /// device list. On Linux this initialises PipeWire with `pipewire::init`; a binary
    /// that links libwebrtc must use [`with_pipewire_init`](Self::with_pipewire_init).
    pub fn new() -> Self {
        Self::with_pipewire_init(plain_pipewire_init)
    }

    /// Like [`new`](Self::new), with the function that initialises PipeWire for this
    /// process. On Linux it is called once, before any PipeWire call, unless
    /// `FLUXER_AUDIO_HOST=alsa` asks for ALSA; `false` means ALSA. In a binary that links
    /// libwebrtc the `pw_*` calls land in libwebrtc's stubs until
    /// `webrtc::InitializePipeWire()` ran, so the application passes
    /// `flaxative_capture::initialize_pipewire`. Other platforms ignore `init`.
    pub fn with_pipewire_init(init: fn() -> bool) -> Self {
        let host_env = std::env::var(HOST_ENV).ok();
        Self::choose(init, host_env.as_deref())
    }

    /// [`with_pipewire_init`](Self::with_pipewire_init) with the value of
    /// [`HOST_ENV`] given rather than read.
    fn choose(init: fn() -> bool, host_env: Option<&str>) -> Self {
        Self {
            shared: Arc::new(Shared {
                backend: Backend::choose(init, host_env),
                listener: Mutex::new(None),
                watching: Mutex::new(None),
            }),
        }
    }

    /// The sound system in use: `"pipewire"` or `"alsa"` on Linux, `cpal`'s host name
    /// (`"WASAPI"`, `"CoreAudio"`) elsewhere.
    pub fn backend(&self) -> &'static str {
        self.shared.backend.name()
    }
}

impl Default for CpalHost {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for CpalHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CpalHost").finish_non_exhaustive()
    }
}

fn backend(error: cpal::Error) -> HostError {
    HostError::Backend(error.to_string())
}

/// An error from opening `label` (a device id, or "default").
fn open_error(error: cpal::Error, label: &str) -> HostError {
    match error.kind() {
        ErrorKind::DeviceNotAvailable => HostError::DeviceNotAvailable(label.to_owned()),
        ErrorKind::UnsupportedConfig => HostError::Unsupported(error.to_string()),
        _ => backend(error),
    }
}

fn stream_error(error: &cpal::Error) -> StreamError {
    match error.kind() {
        // An invalidated stream (WASAPI after a default-device or format change) has to be
        // rebuilt just like one whose device is gone.
        ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated => StreamError::DeviceLost,
        ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => {
            StreamError::Glitch
        }
        _ => StreamError::Other,
    }
}

fn list(host: &cpal::Host, direction: Direction) -> Result<Vec<DeviceInfo>, HostError> {
    let default = match direction {
        Direction::Input => host.default_input_device(),
        Direction::Output => host.default_output_device(),
    }
    .and_then(|device| device.id().ok());
    let devices = match direction {
        Direction::Input => host.input_devices(),
        Direction::Output => host.output_devices(),
    }
    .map_err(backend)?;

    let mut listed: Vec<DeviceInfo> = Vec::new();
    for device in devices {
        // A device that cannot say who it is cannot be chosen either.
        let Ok(id) = device.id() else { continue };
        let name = device
            .description()
            .map(|description| description.name().to_owned())
            .unwrap_or_else(|_| id.id().to_owned());
        let info = DeviceInfo {
            id: id.to_string(),
            name,
            is_default: default.as_ref() == Some(&id),
        };
        if !listed.iter().any(|known| known.id == info.id) {
            listed.push(info);
        }
    }
    Ok(listed)
}

/// The device for a request on `host` and the label to name it by in errors.
fn find(
    host: &cpal::Host,
    direction: Direction,
    device: Option<&str>,
) -> Result<(cpal::Device, String), HostError> {
    match device {
        Some(id) => {
            let gone = || HostError::DeviceNotAvailable(id.to_owned());
            let parsed = cpal::DeviceId::from_str(id).map_err(|_| gone())?;
            let device = host.device_by_id(&parsed).ok_or_else(gone)?;
            Ok((device, id.to_owned()))
        }
        None => default_device(host, direction).map(|device| (device, "default".to_owned())),
    }
}

fn default_device(host: &cpal::Host, direction: Direction) -> Result<cpal::Device, HostError> {
    match direction {
        Direction::Input => host.default_input_device(),
        Direction::Output => host.default_output_device(),
    }
    .ok_or(HostError::NoDevice(direction))
}

/// [`find`] on the PipeWire host. A node id the host does not know may have appeared after
/// the host was made (its list is fixed then): the host is made again once before the id
/// counts as missing. `None` is `cpal`'s default device, which follows WirePlumber's default.
#[cfg(target_os = "linux")]
fn find_pipewire(
    host: &Mutex<cpal::Host>,
    direction: Direction,
    device: Option<&str>,
) -> Result<(cpal::Device, String), HostError> {
    let mut host = host.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(id) = device else {
        return default_device(&host, direction).map(|device| (device, "default".to_owned()));
    };
    let gone = || HostError::DeviceNotAvailable(id.to_owned());
    // An id of another host (an ALSA id stored before PipeWire was used) is never here.
    let parsed = cpal::DeviceId::from_str(id)
        .ok()
        .filter(|parsed| parsed.host() == cpal::HostId::PipeWire)
        .ok_or_else(gone)?;
    if let Some(found) = host.device_by_id(&parsed) {
        return Ok((found, id.to_owned()));
    }
    // The new host is made before the old one is dropped, so PipeWire stays initialised.
    *host = cpal::host_from_id(cpal::HostId::PipeWire).map_err(|_| gone())?;
    let found = host.device_by_id(&parsed).ok_or_else(gone)?;
    Ok((found, id.to_owned()))
}

fn build_input<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut callback: InputCallback,
    mut error: ErrorCallback,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    i16: FromSample<T>,
{
    let step = SCRATCH_FRAMES * usize::from(config.channels.max(1));
    let mut scratch = vec![0i16; step];
    device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            for chunk in data.chunks(step) {
                for (slot, &sample) in scratch.iter_mut().zip(chunk) {
                    *slot = i16::from_sample(sample);
                }
                callback(&scratch[..chunk.len()]);
            }
        },
        move |failure| error(stream_error(&failure)),
        None,
    )
}

fn build_output<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut callback: OutputCallback,
    mut error: ErrorCallback,
    latency_us: Arc<AtomicU64>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + FromSample<i16>,
{
    let step = SCRATCH_FRAMES * usize::from(config.channels.max(1));
    let mut scratch = vec![0i16; step];
    device.build_output_stream(
        config,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            // An atomic store: no lock, no allocation on the real-time thread.
            let timestamp = info.timestamp();
            let latency = timestamp.playback.duration_since(timestamp.callback);
            latency_us.store(
                u64::try_from(latency.as_micros()).unwrap_or(u64::MAX),
                Ordering::Relaxed,
            );
            for chunk in data.chunks_mut(step) {
                let samples = &mut scratch[..chunk.len()];
                samples.fill(0);
                callback(samples);
                for (slot, &sample) in chunk.iter_mut().zip(samples.iter()) {
                    *slot = T::from_sample(sample);
                }
            }
        },
        move |failure| error(stream_error(&failure)),
        None,
    )
}

/// Call `$build::<T>($args…)` with `T` the Rust type of a runtime sample format.
macro_rules! for_sample_format {
    ($format:expr, $build:ident ( $($args:expr),* )) => {
        match $format {
            SampleFormat::I8 => $build::<i8>($($args),*),
            SampleFormat::I16 => $build::<i16>($($args),*),
            SampleFormat::I24 => $build::<cpal::I24>($($args),*),
            SampleFormat::I32 => $build::<i32>($($args),*),
            SampleFormat::I64 => $build::<i64>($($args),*),
            SampleFormat::U8 => $build::<u8>($($args),*),
            SampleFormat::U16 => $build::<u16>($($args),*),
            SampleFormat::U24 => $build::<cpal::U24>($($args),*),
            SampleFormat::U32 => $build::<u32>($($args),*),
            SampleFormat::U64 => $build::<u64>($($args),*),
            SampleFormat::F32 => $build::<f32>($($args),*),
            SampleFormat::F64 => $build::<f64>($($args),*),
            other => Err(cpal::Error::with_message(
                ErrorKind::UnsupportedConfig,
                format!("sample format {other:?} is not handled"),
            )),
        }
    };
}

struct CpalStream {
    /// Dropping the `cpal` stream stops it.
    _stream: cpal::Stream,
    format: StreamFormat,
    name: String,
    /// A playback stream's latency in microseconds, as its callback last saw it (0 = not
    /// reported yet).
    latency_us: Option<Arc<AtomicU64>>,
}

impl AudioStream for CpalStream {
    fn format(&self) -> StreamFormat {
        self.format
    }

    fn device_name(&self) -> String {
        self.name.clone()
    }

    fn latency(&self) -> Option<Duration> {
        let micros = self.latency_us.as_ref()?.load(Ordering::Relaxed);
        (micros > 0).then(|| Duration::from_micros(micros))
    }
}

/// What the system calls `device`.
fn device_name(device: &cpal::Device) -> String {
    device
        .description()
        .map(|description| description.name().to_owned())
        .or_else(|_| device.id().map(|id| id.to_string()))
        .unwrap_or_default()
}

fn started(
    stream: cpal::Stream,
    format: StreamFormat,
    device: &cpal::Device,
    label: &str,
    latency_us: Option<Arc<AtomicU64>>,
) -> Result<Box<dyn AudioStream>, HostError> {
    stream.play().map_err(|error| open_error(error, label))?;
    Ok(Box::new(CpalStream {
        _stream: stream,
        format,
        name: device_name(device),
        latency_us,
    }))
}

impl AudioHost for CpalHost {
    fn devices(&self, direction: Direction) -> Result<Vec<DeviceInfo>, HostError> {
        self.shared.backend.list(direction)
    }

    fn open_input(
        &self,
        device: Option<&str>,
        callback: InputCallbackFactory,
        error: ErrorCallback,
    ) -> Result<Box<dyn AudioStream>, HostError> {
        let (device, label) = self.shared.backend.find(Direction::Input, device)?;
        let supported = device
            .default_input_config()
            .map_err(|error| open_error(error, &label))?;
        let config = supported.config();
        let format = StreamFormat {
            sample_rate: config.sample_rate,
            channels: config.channels,
        };
        let callback = callback(format);
        let stream = for_sample_format!(
            supported.sample_format(),
            build_input(&device, config, callback, error)
        )
        .map_err(|error| open_error(error, &label))?;
        started(stream, format, &device, &label, None)
    }

    fn open_output(
        &self,
        device: Option<&str>,
        callback: OutputCallbackFactory,
        error: ErrorCallback,
    ) -> Result<Box<dyn AudioStream>, HostError> {
        let (device, label) = self.shared.backend.find(Direction::Output, device)?;
        let supported = device
            .default_output_config()
            .map_err(|error| open_error(error, &label))?;
        let config = supported.config();
        let format = StreamFormat {
            sample_rate: config.sample_rate,
            channels: config.channels,
        };
        let callback = callback(format);
        let latency_us = Arc::new(AtomicU64::new(0));
        let stream = for_sample_format!(
            supported.sample_format(),
            build_output(&device, config, callback, error, Arc::clone(&latency_us))
        )
        .map_err(|error| open_error(error, &label))?;
        started(stream, format, &device, &label, Some(latency_us))
    }

    fn set_listener(&self, listener: Option<HostListener>) {
        let wanted = listener.is_some();
        let previous = std::mem::replace(
            &mut *self
                .shared
                .listener
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            listener,
        );
        drop(previous);
        if wanted {
            self.shared.start_watching();
        } else {
            self.shared.stop_watching();
        }
    }
}

type Snapshot = (Option<Vec<DeviceInfo>>, Option<Vec<DeviceInfo>>);

impl Shared {
    /// Start the thread that compares the device lists every few seconds, unless it runs.
    /// It ends when the listener goes or the host does ([`Shared::stop_watching`]).
    fn start_watching(self: &Arc<Self>) {
        let mut watching = self.watching.lock().unwrap_or_else(PoisonError::into_inner);
        if watching.is_some() {
            return;
        }
        let shared = Arc::downgrade(self);
        let stop = Arc::new(Stop::default());
        let (ended, done) = std::sync::mpsc::channel::<()>();
        let running = WatcherRunning::start();
        let thread_stop = Arc::clone(&stop);
        let spawned = std::thread::Builder::new()
            .name("flaxative-audio-devices".to_owned())
            .spawn(move || {
                // Dropped last, once the thread let go of everything it listed with.
                let _ending = (running, ended);
                watch(&shared, &thread_stop);
            });
        // Without the thread device changes go unnoticed; streams still report their own
        // loss, so this is not worth failing over.
        *watching = spawned.ok().map(|thread| Watcher { stop, done, thread });
    }

    /// Stops the watcher thread and waits for it (bounded), when one runs.
    fn stop_watching(&self) {
        let watcher = self
            .watching
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(watcher) = watcher {
            watcher.finish();
        }
    }
}

fn watch(shared: &Weak<Shared>, stop: &Stop) {
    let mut known = match shared.upgrade() {
        Some(shared) => shared.backend.snapshot(),
        None => return,
    };
    while !stop.pause(WATCH_INTERVAL) {
        let Some(shared) = shared.upgrade() else {
            return;
        };
        let listening = || {
            shared
                .listener
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        if listening().is_none() {
            continue;
        }
        // Listing takes a moment: not while holding the listener.
        let now = shared.backend.snapshot();
        if now != known {
            known = now;
            if let Some(listener) = listening().as_ref() {
                listener(HostEvent::DevicesChanged);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Runs on CI, where there is no sound card: listing may be empty or fail, but it must
    /// not panic, and at most one device per direction is the default.
    /// The watcher thread lists through PipeWire or ALSA: it must not outlive its listener
    /// or its host, or the process could exit while it is in those libraries (#1389).
    #[test]
    fn the_device_watcher_stops_with_its_listener_and_its_host() {
        let running = || WATCHERS_RUNNING.load(Ordering::SeqCst);
        let host = CpalHost::new();
        host.set_listener(Some(Box::new(|_| {})));
        assert_eq!(running(), 1, "the watcher runs");
        host.set_listener(None);
        assert_eq!(running(), 0, "it stopped with its listener");
        host.set_listener(Some(Box::new(|_| {})));
        assert_eq!(running(), 1, "a new listener starts it again");
        drop(host);
        assert_eq!(running(), 0, "it stopped with its host");
    }

    #[test]
    fn listing_devices_never_panics() {
        let host = CpalHost::new();
        for direction in [Direction::Input, Direction::Output] {
            if let Ok(devices) = host.devices(direction) {
                assert!(devices.iter().filter(|device| device.is_default).count() <= 1);
            }
        }
        // An id that is not one of `cpal`'s is a missing device, not a panic.
        let result = host.open_input(
            Some("no such device"),
            Box::new(|_| Box::new(|_| {})),
            Box::new(|_| {}),
        );
        assert!(matches!(result, Err(HostError::DeviceNotAvailable(_))));
    }

    // Only the Linux tests below count initialiser calls.
    #[cfg(target_os = "linux")]
    static INIT_CALLS_FORCED: AtomicUsize = AtomicUsize::new(0);
    #[cfg(target_os = "linux")]
    static INIT_CALLS_FAILED: AtomicUsize = AtomicUsize::new(0);

    #[cfg(target_os = "linux")]
    #[test]
    fn alsa_env_forces_the_alsa_backend() {
        fn init() -> bool {
            INIT_CALLS_FORCED.fetch_add(1, Ordering::SeqCst);
            true
        }
        for value in ["alsa", "ALSA", " alsa "] {
            let host = CpalHost::choose(init, Some(value));
            assert_eq!(host.backend(), "alsa", "{value:?}");
        }
        // ALSA makes no PipeWire call, so the initialiser is not needed.
        assert_eq!(INIT_CALLS_FORCED.load(Ordering::SeqCst), 0);
        // The ALSA list is the filtered one.
        let host = CpalHost::choose(init, Some("alsa"));
        for direction in [Direction::Input, Direction::Output] {
            if let Ok(devices) = host.devices(direction) {
                assert_eq!(
                    crate::pipewire_devices::filter_alsa(&devices),
                    devices,
                    "{direction}"
                );
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn failed_pipewire_initialiser_means_alsa() {
        fn init() -> bool {
            INIT_CALLS_FAILED.fetch_add(1, Ordering::SeqCst);
            false
        }
        let host = CpalHost::choose(init, None);
        assert_eq!(host.backend(), "alsa");
        assert_eq!(INIT_CALLS_FAILED.load(Ordering::SeqCst), 1);
        let _ = host.devices(Direction::Output);
        assert_eq!(INIT_CALLS_FAILED.load(Ordering::SeqCst), 1, "called once");
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn other_platforms_name_cpals_host() {
        let host = CpalHost::new();
        assert_eq!(host.backend(), cpal::default_host().id().name());
    }

    fn real_device_tests() -> bool {
        std::env::var("FLUXER_AUDIO_DEVICE_TESTS").as_deref() == Ok("1")
    }

    /// Needs a PipeWire desktop: `FLUXER_AUDIO_DEVICE_TESTS=1`.
    #[cfg(target_os = "linux")]
    #[test]
    fn pipewire_lists_the_default_sink_and_source() {
        if !real_device_tests() {
            return;
        }
        let host = CpalHost::new();
        assert_eq!(host.backend(), "pipewire");
        for direction in [Direction::Input, Direction::Output] {
            let devices = host.devices(direction).expect("PipeWire lists devices");
            eprintln!("{direction}: {devices:#?}");
            assert!(!devices.is_empty(), "no {direction} device");
            assert_eq!(
                devices.iter().filter(|device| device.is_default).count(),
                1,
                "one default {direction}"
            );
            for device in &devices {
                assert!(device.id.starts_with("pipewire:"), "{}", device.id);
                assert!(!device.name.is_empty());
            }
        }
    }

    /// Opens the default sink and source by their listed ids, as a stored choice would.
    /// Needs a PipeWire desktop: `FLUXER_AUDIO_DEVICE_TESTS=1`.
    #[cfg(target_os = "linux")]
    #[test]
    fn opens_a_listed_pipewire_device_by_id() {
        if !real_device_tests() {
            return;
        }
        let host = CpalHost::new();
        let default_id = |direction| {
            host.devices(direction)
                .expect("PipeWire lists devices")
                .into_iter()
                .find(|device| device.is_default)
                .expect("a default device")
                .id
        };
        let output_id = default_id(Direction::Output);
        let input_id = default_id(Direction::Input);
        let captured = Arc::new(AtomicUsize::new(0));
        let requested = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&requested);
        let output = host
            .open_output(
                Some(&output_id),
                Box::new(move |_| {
                    Box::new(move |samples| {
                        counter.fetch_add(samples.len(), Ordering::Relaxed);
                    })
                }),
                Box::new(|_| {}),
            )
            .expect("the listed sink opens");
        let counter = Arc::clone(&captured);
        let input = host
            .open_input(
                Some(&input_id),
                Box::new(move |_| {
                    Box::new(move |samples| {
                        counter.fetch_add(samples.len(), Ordering::Relaxed);
                    })
                }),
                Box::new(|_| {}),
            )
            .expect("the listed source opens");
        eprintln!(
            "{output_id}: {} {:?}; {input_id}: {} {:?}",
            output.device_name(),
            output.format(),
            input.device_name(),
            input.format()
        );
        std::thread::sleep(Duration::from_millis(500));
        assert!(
            requested.load(Ordering::Relaxed) > 0,
            "no audio was requested"
        );
        assert!(
            captured.load(Ordering::Relaxed) > 0,
            "no audio was captured"
        );
        // A node that is not there is a missing device, after one fresh look.
        let missing = host.open_output(
            Some("pipewire:fluxer-no-such-node"),
            Box::new(|_| Box::new(|_| {})),
            Box::new(|_| {}),
        );
        assert!(matches!(missing, Err(HostError::DeviceNotAvailable(_))));
    }

    /// Every listed input opens by its id as itself, a virtual source included
    /// (`Audio/Source/Virtual`, a soundboard's virtual microphone; #344): none is listed that
    /// would then fall back to the default microphone. Needs a PipeWire daemon:
    /// `FLUXER_AUDIO_DEVICE_TESTS=1` (point `PIPEWIRE_RUNTIME_DIR` at a private one to test
    /// with a virtual source of the test's own).
    #[cfg(target_os = "linux")]
    #[test]
    fn every_listed_pipewire_input_opens_as_itself() {
        if !real_device_tests() {
            return;
        }
        let host = CpalHost::new();
        assert_eq!(host.backend(), "pipewire");
        let inputs = host
            .devices(Direction::Input)
            .expect("PipeWire lists devices");
        eprintln!("inputs: {inputs:#?}");
        assert!(!inputs.is_empty(), "no input");
        for listed in &inputs {
            let stream = host
                .open_input(
                    Some(&listed.id),
                    Box::new(|_| Box::new(|_| {})),
                    Box::new(|_| {}),
                )
                .unwrap_or_else(|error| panic!("{} does not open: {error}", listed.id));
            assert_eq!(stream.device_name(), listed.name, "{}", listed.id);
        }
    }

    #[test]
    fn stream_errors_map_to_what_the_engine_acts_on() {
        let kind = |kind: ErrorKind| stream_error(&cpal::Error::new(kind));
        assert_eq!(kind(ErrorKind::DeviceNotAvailable), StreamError::DeviceLost);
        assert_eq!(kind(ErrorKind::StreamInvalidated), StreamError::DeviceLost);
        assert_eq!(kind(ErrorKind::Xrun), StreamError::Glitch);
        assert_eq!(kind(ErrorKind::BackendError), StreamError::Other);
    }

    /// Opens the machine's default devices for a moment. Needs a sound card, so it only
    /// runs with `FLUXER_AUDIO_DEVICE_TESTS=1`.
    #[test]
    fn opens_the_default_devices_when_asked() {
        if !real_device_tests() {
            return;
        }
        let host = CpalHost::new();
        let captured = Arc::new(AtomicUsize::new(0));
        let requested = Arc::new(AtomicUsize::new(0));

        let counter = Arc::clone(&captured);
        let input = host
            .open_input(
                None,
                Box::new(move |_| {
                    Box::new(move |samples| {
                        counter.fetch_add(samples.len(), Ordering::Relaxed);
                    })
                }),
                Box::new(|_| {}),
            )
            .expect("the default microphone opens");
        let counter = Arc::clone(&requested);
        let output = host
            .open_output(
                None,
                Box::new(move |_| {
                    Box::new(move |samples| {
                        counter.fetch_add(samples.len(), Ordering::Relaxed);
                    })
                }),
                Box::new(|_| {}),
            )
            .expect("the default loudspeaker opens");
        eprintln!("input {:?}, output {:?}", input.format(), output.format());
        std::thread::sleep(Duration::from_millis(500));
        assert!(
            captured.load(Ordering::Relaxed) > 0,
            "no audio was captured"
        );
        assert!(
            requested.load(Ordering::Relaxed) > 0,
            "no audio was requested"
        );
    }
}
