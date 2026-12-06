//! A sound system without sound: virtual devices on a virtual clock.
//!
//! Every test uses it, and so does the devserver mode, so nothing needs a sound card. Time
//! passes only when [`NullControl::advance`] says so; that call runs the device callbacks on
//! the calling thread, in 10 ms periods, exactly as a real device's thread would.

use std::collections::VecDeque;
use std::f64::consts::TAU;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::host::{
    AudioHost, AudioStream, DeviceInfo, Direction, ErrorCallback, HostError, HostEvent,
    HostListener, InputCallback, InputCallbackFactory, OutputCallback, OutputCallbackFactory,
    StreamError, StreamFormat,
};

/// Device callbacks run once per this many milliseconds of virtual time.
const PERIOD_MS: u32 = 10;

/// How much played audio [`NullControl::take_output`] can return; older audio is dropped.
const PLAYED_SECONDS: usize = 10;

/// The formats of the virtual devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NullConfig {
    /// Sample rate of the microphones, in Hz.
    pub input_rate: u32,
    /// Channels of the microphones.
    pub input_channels: u16,
    /// Sample rate of the loudspeakers, in Hz.
    pub output_rate: u32,
    /// Channels of the loudspeakers.
    pub output_channels: u16,
}

impl Default for NullConfig {
    /// 48 kHz, a mono microphone and stereo loudspeakers: no conversion needed.
    fn default() -> Self {
        Self {
            input_rate: 48_000,
            input_channels: 1,
            output_rate: 48_000,
            output_channels: 2,
        }
    }
}

enum Callback {
    Input(InputCallback),
    Output(OutputCallback),
}

struct OpenStream {
    token: u64,
    device: String,
    callback: Callback,
    error: ErrorCallback,
    /// `false` once the device was unplugged: the callbacks no longer run.
    alive: bool,
}

impl OpenStream {
    fn direction(&self) -> Direction {
        match self.callback {
            Callback::Input(_) => Direction::Input,
            Callback::Output(_) => Direction::Output,
        }
    }
}

struct State {
    config: NullConfig,
    inputs: Vec<DeviceInfo>,
    outputs: Vec<DeviceInfo>,
    streams: Vec<OpenStream>,
    next_token: u64,
    listener: Option<HostListener>,
    /// Virtual time since the host was created, in nanoseconds.
    clock_ns: u128,
    /// Sample frames delivered to input streams / requested from output streams so far.
    input_frames: u128,
    output_frames: u128,
    /// Microphone signal waiting to be captured: mono samples at the input rate.
    fed: VecDeque<i16>,
    /// The tone the microphones pick up when nothing is fed: (frequency in Hz, peak 0–1).
    tone: Option<(f32, f32)>,
    tone_phase: u64,
    /// Input devices that are stereo and deliver a tone per channel instead of the shared
    /// signal: (device id, [left, right] as (frequency in Hz, peak 0–1)).
    stereo_tones: Vec<(String, [(f32, f32); 2])>,
    /// One period of such a device's input.
    stereo_period: Vec<i16>,
    /// What the loudspeakers played: interleaved samples at the output format.
    played: Vec<i16>,
    /// The same by output device, for the devices a stream was ever opened on: a second
    /// loudspeaker (#933) is told apart from the first.
    played_by: Vec<(String, Vec<i16>)>,
    /// One period of input, one of output, and the sum of all output streams.
    input_period: Vec<i16>,
    output_period: Vec<i16>,
    output_sum: Vec<i16>,
}

/// Append what a loudspeaker played, dropping the oldest audio beyond the buffer's capacity:
/// bounded, and never grown here, since this runs where a device callback would.
fn record(played: &mut Vec<i16>, period: &[i16]) {
    let capacity = played.capacity();
    if played.len() + period.len() > capacity {
        let excess = (played.len() + period.len() - capacity).min(played.len());
        played.drain(..excess);
    }
    played.extend_from_slice(period);
}

fn period_frames(rate: u32) -> usize {
    (rate / (1000 / PERIOD_MS)).max(1) as usize
}

fn played_capacity(config: &NullConfig) -> usize {
    PLAYED_SECONDS * config.output_rate as usize * usize::from(config.output_channels)
}

impl State {
    fn new(config: NullConfig) -> Self {
        let config = NullConfig {
            input_rate: config.input_rate.max(1),
            input_channels: config.input_channels.max(1),
            output_rate: config.output_rate.max(1),
            output_channels: config.output_channels.max(1),
        };
        let device = |id: &str, name: &str, is_default| DeviceInfo {
            id: id.to_owned(),
            name: name.to_owned(),
            is_default,
        };
        let input_period = period_frames(config.input_rate) * usize::from(config.input_channels);
        let output_period = period_frames(config.output_rate) * usize::from(config.output_channels);
        Self {
            config,
            inputs: vec![
                device("null-input", "Null microphone", true),
                device("null-input-headset", "Null headset microphone", false),
            ],
            outputs: vec![
                device("null-output", "Null speakers", true),
                device("null-output-headset", "Null headset", false),
            ],
            streams: Vec::new(),
            next_token: 0,
            listener: None,
            clock_ns: 0,
            input_frames: 0,
            output_frames: 0,
            fed: VecDeque::new(),
            tone: None,
            tone_phase: 0,
            stereo_tones: Vec::new(),
            stereo_period: vec![0; period_frames(config.input_rate) * 2],
            played: Vec::with_capacity(played_capacity(&config)),
            played_by: Vec::new(),
            input_period: vec![0; input_period],
            output_period: vec![0; output_period],
            output_sum: vec![0; output_period],
        }
    }

    fn devices(&self, direction: Direction) -> &Vec<DeviceInfo> {
        match direction {
            Direction::Input => &self.inputs,
            Direction::Output => &self.outputs,
        }
    }

    fn devices_mut(&mut self, direction: Direction) -> &mut Vec<DeviceInfo> {
        match direction {
            Direction::Input => &mut self.inputs,
            Direction::Output => &mut self.outputs,
        }
    }

    fn format(&self, direction: Direction, device: &str) -> StreamFormat {
        if direction == Direction::Input && self.stereo_tones.iter().any(|(id, _)| id == device) {
            return StreamFormat {
                sample_rate: self.config.input_rate,
                channels: 2,
            };
        }
        match direction {
            Direction::Input => StreamFormat {
                sample_rate: self.config.input_rate,
                channels: self.config.input_channels,
            },
            Direction::Output => StreamFormat {
                sample_rate: self.config.output_rate,
                channels: self.config.output_channels,
            },
        }
    }

    /// The id to open for a request: the named device if it exists, the default for `None`.
    fn resolve(&self, direction: Direction, device: Option<&str>) -> Result<String, HostError> {
        let devices = self.devices(direction);
        match device {
            Some(id) => devices
                .iter()
                .find(|candidate| candidate.id == id)
                .map(|found| found.id.clone())
                .ok_or_else(|| HostError::DeviceNotAvailable(id.to_owned())),
            None => devices
                .iter()
                .find(|candidate| candidate.is_default)
                .map(|found| found.id.clone())
                .ok_or(HostError::NoDevice(direction)),
        }
    }

    fn has_live(&self, direction: Direction) -> bool {
        self.streams
            .iter()
            .any(|stream| stream.alive && stream.direction() == direction)
    }

    fn open_device(&self, direction: Direction) -> Option<&str> {
        self.streams
            .iter()
            .rev()
            .find(|stream| stream.alive && stream.direction() == direction)
            .map(|stream| stream.device.as_str())
    }

    fn notify(&self) {
        if let Some(listener) = &self.listener {
            listener(HostEvent::DevicesChanged);
        }
    }

    /// Deliver `frames` sample frames of microphone signal to the live input streams.
    fn run_input(&mut self, frames: usize) {
        if !self.has_live(Direction::Input) {
            return;
        }
        let channels = usize::from(self.config.input_channels);
        let rate = f64::from(self.config.input_rate);
        let start_phase = self.tone_phase;
        for frame in self.input_period[..frames * channels].chunks_exact_mut(channels) {
            let sample = match (self.fed.pop_front(), self.tone) {
                (Some(sample), _) => sample,
                (None, Some((freq, peak))) => {
                    let angle = TAU * f64::from(freq) * self.tone_phase as f64 / rate;
                    (f64::from(peak.clamp(0.0, 1.0)) * 32_767.0 * angle.sin()) as i16
                }
                (None, None) => 0,
            };
            self.tone_phase += 1;
            frame.fill(sample);
        }
        let period = &self.input_period[..frames * channels];
        for stream in &mut self.streams {
            if let (true, Callback::Input(callback)) = (stream.alive, &mut stream.callback) {
                match self
                    .stereo_tones
                    .iter()
                    .find(|(id, _)| *id == stream.device)
                {
                    Some((_, tones)) => {
                        let stereo = &mut self.stereo_period[..frames * 2];
                        for (index, pair) in stereo.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                            let n = (start_phase + index as u64) as f64;
                            for (slot, &(freq, peak)) in pair.iter_mut().zip(tones) {
                                let angle = TAU * f64::from(freq) * n / rate;
                                *slot = (f64::from(peak.clamp(0.0, 1.0)) * 32_767.0 * angle.sin())
                                    as i16;
                            }
                        }
                        callback(stereo);
                    }
                    None => callback(period),
                }
            }
        }
    }

    /// Ask the live output streams for `frames` sample frames and record what they play.
    fn run_output(&mut self, frames: usize) {
        if !self.has_live(Direction::Output) {
            return;
        }
        let len = frames * usize::from(self.config.output_channels);
        self.output_sum[..len].fill(0);
        for stream in &mut self.streams {
            if let (true, Callback::Output(callback)) = (stream.alive, &mut stream.callback) {
                self.output_period[..len].fill(0);
                callback(&mut self.output_period[..len]);
                for (sum, &sample) in self.output_sum[..len].iter_mut().zip(&self.output_period) {
                    *sum = sum.saturating_add(sample);
                }
                if let Some((_, played)) = self
                    .played_by
                    .iter_mut()
                    .find(|(device, _)| *device == stream.device)
                {
                    record(played, &self.output_period[..len]);
                }
            }
        }
        record(&mut self.played, &self.output_sum[..len]);
    }

    fn advance(&mut self, by: Duration) {
        self.clock_ns += by.as_nanos();
        let due = |rate: u32, done: u128, clock_ns: u128| {
            let total = clock_ns * u128::from(rate) / 1_000_000_000;
            usize::try_from(total.saturating_sub(done)).unwrap_or(usize::MAX)
        };
        let mut input_due = due(self.config.input_rate, self.input_frames, self.clock_ns);
        let mut output_due = due(self.config.output_rate, self.output_frames, self.clock_ns);
        let input_period = period_frames(self.config.input_rate);
        let output_period = period_frames(self.config.output_rate);
        while input_due > 0 || output_due > 0 {
            let frames = input_due.min(input_period);
            if frames > 0 {
                self.run_input(frames);
                self.input_frames += frames as u128;
                input_due -= frames;
            }
            let frames = output_due.min(output_period);
            if frames > 0 {
                self.run_output(frames);
                self.output_frames += frames as u128;
                output_due -= frames;
            }
        }
    }

    fn unplug(&mut self, direction: Direction, device: Option<&str>) {
        let Some(id) = device
            .map(str::to_owned)
            .or_else(|| self.open_device(direction).map(str::to_owned))
            .or_else(|| self.resolve(direction, None).ok())
        else {
            return;
        };
        let devices = self.devices_mut(direction);
        let was_default = devices
            .iter()
            .any(|device| device.id == id && device.is_default);
        devices.retain(|device| device.id != id);
        if let (true, Some(next)) = (was_default, devices.first_mut()) {
            next.is_default = true;
        }
        for stream in &mut self.streams {
            if stream.alive && stream.direction() == direction && stream.device == id {
                stream.alive = false;
                (stream.error)(StreamError::DeviceLost);
            }
        }
        self.notify();
    }

    fn fail_stream(&mut self, direction: Direction) {
        let newest = self
            .streams
            .iter_mut()
            .rev()
            .find(|stream| stream.alive && stream.direction() == direction);
        if let Some(stream) = newest {
            stream.alive = false;
            (stream.error)(StreamError::DeviceLost);
        }
    }

    fn set_default(&mut self, direction: Direction, id: &str) {
        let devices = self.devices_mut(direction);
        if !devices.iter().any(|device| device.id == id) {
            return;
        }
        for device in devices {
            device.is_default = device.id == id;
        }
        self.notify();
    }

    fn plug(&mut self, direction: Direction, id: &str, name: &str) {
        let devices = self.devices_mut(direction);
        if devices.iter().any(|device| device.id == id) {
            return;
        }
        let is_default = devices.is_empty();
        devices.push(DeviceInfo {
            id: id.to_owned(),
            name: name.to_owned(),
            is_default,
        });
        self.notify();
    }
}

type Shared = Arc<Mutex<State>>;

/// A panic in a test must not turn every later call into a second panic.
fn lock(shared: &Shared) -> MutexGuard<'_, State> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The virtual sound system. Give it to the engine; keep the [`NullControl`] to drive it.
///
/// It starts with two microphones and two loudspeakers (a default and a headset each).
pub struct NullHost {
    shared: Shared,
}

/// The test's side of a [`NullHost`]: the clock, the microphone signal, what was played, and
/// plugging devices in and out.
#[derive(Clone)]
pub struct NullControl {
    shared: Shared,
}

impl NullHost {
    /// A host with 48 kHz devices (mono microphones, stereo loudspeakers) and its control.
    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> (NullHost, NullControl) {
        Self::with_config(NullConfig::default())
    }

    /// A host whose devices run at the given formats, to exercise the conversions.
    pub fn with_config(config: NullConfig) -> (NullHost, NullControl) {
        let shared = Arc::new(Mutex::new(State::new(config)));
        (
            NullHost {
                shared: Arc::clone(&shared),
            },
            NullControl { shared },
        )
    }

    fn open(
        &self,
        direction: Direction,
        device: Option<&str>,
        callback: impl FnOnce(StreamFormat) -> Callback,
        error: ErrorCallback,
    ) -> Result<Box<dyn AudioStream>, HostError> {
        let mut state = lock(&self.shared);
        let device = state.resolve(direction, device)?;
        let format = state.format(direction, &device);
        let token = state.next_token;
        state.next_token += 1;
        if direction == Direction::Output && !state.played_by.iter().any(|(id, _)| *id == device) {
            let capacity = played_capacity(&state.config);
            state
                .played_by
                .push((device.clone(), Vec::with_capacity(capacity)));
        }
        state.streams.push(OpenStream {
            token,
            device: device.clone(),
            callback: callback(format),
            error,
            alive: true,
        });
        Ok(Box::new(NullStream {
            shared: Arc::clone(&self.shared),
            token,
            format,
            device: device.to_string(),
        }))
    }
}

impl AudioHost for NullHost {
    fn devices(&self, direction: Direction) -> Result<Vec<DeviceInfo>, HostError> {
        Ok(lock(&self.shared).devices(direction).clone())
    }

    fn open_input(
        &self,
        device: Option<&str>,
        callback: InputCallbackFactory,
        error: ErrorCallback,
    ) -> Result<Box<dyn AudioStream>, HostError> {
        self.open(
            Direction::Input,
            device,
            |format| Callback::Input(callback(format)),
            error,
        )
    }

    fn open_output(
        &self,
        device: Option<&str>,
        callback: OutputCallbackFactory,
        error: ErrorCallback,
    ) -> Result<Box<dyn AudioStream>, HostError> {
        self.open(
            Direction::Output,
            device,
            |format| Callback::Output(callback(format)),
            error,
        )
    }

    fn set_listener(&self, listener: Option<HostListener>) {
        // The old listener is dropped after the lock is released.
        let _previous = std::mem::replace(&mut lock(&self.shared).listener, listener);
    }
}

struct NullStream {
    shared: Shared,
    token: u64,
    format: StreamFormat,
    device: String,
}

impl AudioStream for NullStream {
    fn format(&self) -> StreamFormat {
        self.format
    }

    fn device_name(&self) -> String {
        self.device.clone()
    }
}

impl Drop for NullStream {
    fn drop(&mut self) {
        let closed = {
            let mut state = lock(&self.shared);
            let index = state
                .streams
                .iter()
                .position(|stream| stream.token == self.token);
            index.map(|index| state.streams.remove(index))
        };
        // The callbacks (and whatever they own) are dropped outside the lock.
        drop(closed);
    }
}

impl NullControl {
    /// Let `by` of virtual time pass: the open streams' callbacks run on this thread, in
    /// 10 ms periods, input before output. Does not allocate.
    pub fn advance(&self, by: Duration) {
        lock(&self.shared).advance(by);
    }

    /// Queue microphone signal: mono samples at the input rate, played to every channel of
    /// the open input streams as time advances. With nothing queued the microphones pick up
    /// the [tone](Self::set_tone), or silence.
    pub fn feed_input(&self, samples: &[i16]) {
        lock(&self.shared).fed.extend(samples);
    }

    /// The tone the microphones pick up when no fed signal is queued: frequency in Hz and
    /// peak level (0–1), or `None` for silence.
    pub fn set_tone(&self, tone: Option<(f32, f32)>) {
        lock(&self.shared).tone = tone;
    }

    /// Make the input device `id` a stereo device whose left and right channels carry a tone
    /// each, (frequency in Hz, peak 0–1), whatever is fed (a capture card playing a game),
    /// or with `None` an ordinary one again. For streams opened after the call; the other
    /// devices go on with the shared signal.
    pub fn set_stereo_tone(&self, id: &str, tones: Option<[(f32, f32); 2]>) {
        let mut state = lock(&self.shared);
        state.stereo_tones.retain(|(device, _)| device != id);
        if let Some(tones) = tones {
            state.stereo_tones.push((id.to_owned(), tones));
        }
    }

    /// Everything the loudspeakers played since the last call: interleaved samples in the
    /// output format. Holds at most the last 10 s. Nothing is recorded while no output
    /// stream is open.
    pub fn take_output(&self) -> Vec<i16> {
        let mut state = lock(&self.shared);
        let capacity = played_capacity(&state.config);
        std::mem::replace(&mut state.played, Vec::with_capacity(capacity))
    }

    /// What the loudspeaker `id` played since the last call (or since a stream was first
    /// opened on it), like [`take_output`](Self::take_output) for one device: tells a second
    /// loudspeaker apart from the first. Empty for a device nothing was ever opened on.
    pub fn take_output_of(&self, id: &str) -> Vec<i16> {
        let mut state = lock(&self.shared);
        let capacity = played_capacity(&state.config);
        state
            .played_by
            .iter_mut()
            .find(|(device, _)| device == id)
            .map(|(_, played)| std::mem::replace(played, Vec::with_capacity(capacity)))
            .unwrap_or_default()
    }

    /// The devices running streams of this direction are on, oldest stream first.
    pub fn open_devices(&self, direction: Direction) -> Vec<String> {
        let state = lock(&self.shared);
        state
            .streams
            .iter()
            .filter(|stream| stream.alive && stream.direction() == direction)
            .map(|stream| stream.device.clone())
            .collect()
    }

    /// Unplug the microphone in use (the one the newest open input stream is on), or the
    /// default microphone when none is open. Its streams get
    /// [`StreamError::DeviceLost`], the next device in the list becomes the default, and the
    /// listener is told.
    pub fn unplug_input(&self) {
        lock(&self.shared).unplug(Direction::Input, None);
    }

    /// Unplug the loudspeaker in use; see [`unplug_input`](Self::unplug_input).
    pub fn unplug_output(&self) {
        lock(&self.shared).unplug(Direction::Output, None);
    }

    /// Unplug this device, whether a stream is open on it or not; see
    /// [`unplug_input`](Self::unplug_input).
    pub fn unplug(&self, direction: Direction, id: &str) {
        lock(&self.shared).unplug(direction, Some(id));
    }

    /// Plug in a new device. It becomes the default if it is the only one.
    pub fn plug(&self, direction: Direction, id: &str, name: &str) {
        lock(&self.shared).plug(direction, id, name);
    }

    /// Make the newest running stream of this direction fail with
    /// [`StreamError::DeviceLost`] while its device stays listed and nobody is told: a
    /// driver that gives up, as opposed to a device that is unplugged.
    pub fn fail_stream(&self, direction: Direction) {
        lock(&self.shared).fail_stream(direction);
    }

    /// Make an existing device the system default, as the user would in the system's sound
    /// settings. Open streams keep running on their device; the listener is told.
    pub fn set_default(&self, direction: Direction, id: &str) {
        lock(&self.shared).set_default(direction, id);
    }

    /// Whether a stream is open and running for this direction.
    pub fn is_open(&self, direction: Direction) -> bool {
        lock(&self.shared).has_live(direction)
    }

    /// The id of the device the newest running stream of this direction is on.
    pub fn open_device(&self, direction: Direction) -> Option<String> {
        lock(&self.shared).open_device(direction).map(str::to_owned)
    }
}
