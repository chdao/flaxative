//! Screen share through an encoder of this crate instead of WebRTC's (Screen share 19,
//! spikes §6): H.264 access units from MediaFoundation's hardware encoder transforms
//! (`crate::mf_encoder`, Windows, feature `mf-encoder`) are handed to a pre-encoded
//! `NativeVideoSource`, which WebRTC's pass-through encoder packetises as they are.
//!
//! The pass-through owns no encoder, so what a real encoder would do on WebRTC's behalf is
//! done here, on one thread per share ([`EncoderThread`]):
//!
//! - a **keyframe** whenever the pass-through asks for one (a viewer's PLI or FIR, a new
//!   subscriber, a gap in the chain of frames it forwarded), and for the first frame;
//! - the **rate** WebRTC's bandwidth estimate allots (`SetRates`), capped by the share's
//!   bitrate ceiling and frame rate; a target of 0 (the layer paused, as dynacast does for a
//!   share nobody watches) encodes nothing until it is raised again;
//! - a new encoder when the frame size changes (a resized window), starting on a keyframe.
//!
//! Compiled where the MediaFoundation encoder is, and for this file's tests everywhere: the
//! rules above are tested with a scripted encoder and sink on every OS.
#![cfg_attr(not(all(windows, feature = "mf-encoder")), allow(dead_code))]

use std::sync::{Arc, Condvar, Mutex, PoisonError};

use flaxative_video::{FrameData, VideoFrame};
use livekit::options::TrackPublishOptions;
use livekit::webrtc::prelude::VideoEncoderBackend;
use livekit::webrtc::video_frame::{EncodedFrameType, EncodedVideoCodec, EncodedVideoFrame};
use livekit::webrtc::video_source::VideoResolution;
use livekit::webrtc::video_source::native::NativeVideoSource;

/// One encoded H.264 access unit, Annex B (start codes), as the pass-through takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedUnit {
    pub data: Vec<u8>,
    /// An IDR access unit, with its SPS and PPS in front.
    pub keyframe: bool,
    /// The capture time of the frame it encodes, in microseconds.
    pub timestamp_us: i64,
    pub width: u32,
    pub height: u32,
}

/// What an encoder is opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncoderConfig {
    /// Even sizes: H.264 4:2:0 codes whole chroma samples.
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_bps: u32,
}

/// An H.264 encoder of a fixed frame size, fed raw frames.
pub(crate) trait UnitEncoder: Send {
    /// Encodes `frame` (an IDR if `keyframe`); returns what came out, which a hardware
    /// encoder may hold back by a frame or two.
    fn encode(&mut self, frame: &VideoFrame, keyframe: bool) -> Result<Vec<EncodedUnit>, String>;
    /// A new target bitrate and frame rate, from the next frame on.
    fn set_rate(&mut self, bitrate_bps: u32, fps: u32) -> Result<(), String>;
    /// What is still inside after the last frame (the self-test's end); waits a little.
    fn drain(&mut self) -> Result<Vec<EncodedUnit>, String> {
        Ok(Vec::new())
    }
    /// How it runs, for the self-test's report (asynchronous, D3D11, settings refused).
    fn describe(&self) -> String {
        String::new()
    }
}

/// Opens an encoder; called again whenever the frame size changes, and by the self-test on
/// its own thread (`crate::selftest`).
pub(crate) type EncoderFactory =
    Arc<dyn Fn(EncoderConfig) -> Result<Box<dyn UnitEncoder>, String> + Send + Sync>;

/// Where encoded units go, and where WebRTC's requests come from: the pre-encoded
/// `NativeVideoSource` (a scripted one in the tests).
pub(crate) trait EncodedSink {
    fn take_keyframe_request(&self) -> bool;
    /// The bitrate (bit/s) and frame rate WebRTC wants, if it asked since the last call.
    fn take_rate_request(&self) -> Option<(u64, f64)>;
    /// Whether the source took the unit.
    fn capture(&self, unit: &EncodedUnit) -> bool;
}

impl EncodedSink for NativeVideoSource {
    fn take_keyframe_request(&self) -> bool {
        NativeVideoSource::take_keyframe_request(self)
    }

    fn take_rate_request(&self) -> Option<(u64, f64)> {
        self.take_rate_control_request()
            .map(|rate| (rate.target_bitrate_bps, rate.framerate_fps))
    }

    fn capture(&self, unit: &EncodedUnit) -> bool {
        self.capture_encoded_frame(&EncodedVideoFrame {
            codec: EncodedVideoCodec::H264,
            payload: &unit.data,
            timestamp_us: unit.timestamp_us,
            frame_type: if unit.keyframe {
                EncodedFrameType::Key
            } else {
                EncodedFrameType::Delta
            },
            resolution: VideoResolution {
                width: unit.width,
                height: unit.height,
            },
            frame_metadata: None,
        })
    }
}

/// The share's publish options with WebRTC's encoder replaced by the pass-through.
pub(crate) fn pre_encoded_options(options: TrackPublishOptions) -> TrackPublishOptions {
    TrackPublishOptions {
        video_encoder: VideoEncoderBackend::PreEncoded,
        ..options
    }
}

/// The NAL unit types of an Annex B buffer, in order.
pub fn nal_types(data: &[u8]) -> Vec<u8> {
    let mut types = Vec::new();
    let mut i = 0;
    while i + 3 < data.len() {
        if data[i..i + 3] == [0, 0, 1] {
            types.push(data[i + 3] & 0x1f);
            i += 3;
        } else {
            i += 1;
        }
    }
    types
}

/// Whether `data` starts with a 3- or 4-byte start code.
fn starts_with_start_code(data: &[u8]) -> bool {
    data.starts_with(&[0, 0, 1]) || data.starts_with(&[0, 0, 0, 1])
}

/// `data` as Annex B: unchanged if it starts with a start code, else read as 4-byte
/// length-prefixed NAL units (the MP4 layout some encoders produce) and rewritten with
/// start codes. A buffer that is neither is returned unchanged.
pub fn to_annex_b(data: Vec<u8>) -> Vec<u8> {
    if data.is_empty() || starts_with_start_code(&data) {
        return data;
    }
    let mut out = Vec::with_capacity(data.len() + 16);
    let mut rest = data.as_slice();
    while !rest.is_empty() {
        let Some((length, tail)) = rest.split_first_chunk::<4>() else {
            return data;
        };
        let length = u32::from_be_bytes(*length) as usize;
        if length == 0 || length > tail.len() {
            return data;
        }
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&tail[..length]);
        rest = &tail[length..];
    }
    out
}

/// A keyframe without its parameter sets gets `header` (the SPS and PPS the encoder
/// reports for its output type) in front; anything else is unchanged.
pub fn with_parameter_sets(data: Vec<u8>, keyframe: bool, header: &[u8]) -> Vec<u8> {
    const SPS: u8 = 7;
    if !keyframe || header.is_empty() || nal_types(&data).contains(&SPS) {
        return data;
    }
    let mut out = Vec::with_capacity(header.len() + data.len());
    out.extend_from_slice(header);
    out.extend_from_slice(&data);
    out
}

/// `frame` as NV12 of `width` × `height` (even, at most the frame's size: an odd last
/// row or column is cropped), Y rows then interleaved U, V rows, no padding. `None` for a
/// malformed or too small frame.
pub fn nv12_from(frame: &VideoFrame, width: u32, height: u32) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return None;
    }
    if width > frame.width || height > frame.height {
        return None;
    }
    let i420 = flaxative_video::convert::to_i420(frame).ok()?;
    let FrameData::I420 { y, u, v, strides } = &i420.data else {
        return None;
    };
    let (w, h) = (width as usize, height as usize);
    let [stride_y, stride_u, stride_v] = strides.map(|stride| stride as usize);
    let mut out = Vec::with_capacity(w * h * 3 / 2);
    for row in 0..h {
        out.extend_from_slice(y.get(row * stride_y..row * stride_y + w)?);
    }
    for row in 0..h / 2 {
        let u = u.get(row * stride_u..row * stride_u + w / 2)?;
        let v = v.get(row * stride_v..row * stride_v + w / 2)?;
        for (u, v) in u.iter().zip(v) {
            out.push(*u);
            out.push(*v);
        }
    }
    Some(out)
}

/// What one frame did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Encoded; this many units went to the source.
    Sent(usize),
    /// WebRTC allots no bitrate: nothing encoded.
    Paused,
    /// Nothing sent for this frame: it cannot be encoded, or the encoder failed on it (the
    /// next frame goes to the next encoder of the order, on a keyframe).
    Failed,
    /// Every hardware encoder of the order failed: the share has to go to the software
    /// encoder (the room republishes it, #229).
    Exhausted,
}

/// One hardware encoder of the share's order (#229): the GPU's encoder transform, in the
/// order of `flaxative_core::voice::encoder_order`.
#[derive(Clone)]
pub(crate) struct EncoderStep {
    /// What the self-test results are remembered by: the GPU's id and the transform's name.
    pub key: String,
    /// For the logs: the transform and its GPU.
    pub label: String,
    pub factory: EncoderFactory,
}

impl std::fmt::Debug for EncoderStep {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EncoderStep")
            .field("key", &self.key)
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

/// Checks a step before its first use at a size (the self-test of `crate::selftest`):
/// `Err` with the failed check makes the pump skip the step.
pub(crate) type Verifier = Box<dyn FnMut(&EncoderStep, EncoderConfig) -> Result<(), String> + Send>;

/// A hardware encoder given up on during a share.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fallback {
    /// The step given up ([`EncoderStep::key`]) and its label.
    pub key: String,
    pub from: String,
    pub reason: String,
    /// The next step's label; `None`: the software encoder.
    pub to: Option<String>,
}

/// How long an encoder may take frames without giving anything back before it counts as
/// stalled, in capture time (#229). Hardware encoders hold a frame or two at most.
pub(crate) const STALL_US: i64 = 2_000_000;

/// Drives the hardware encoders of the order from frames and the source's requests (see
/// the module's rules): the first step that passes its check and opens encodes; one that
/// errors, stalls or produces a stream the receiver-side checks reject
/// (`h264_check::UnitChecker`) is given up for the rest of the share and the next one
/// takes over on a keyframe; when none is left the share goes to software.
pub(crate) struct Pump {
    steps: std::collections::VecDeque<EncoderStep>,
    verify: Verifier,
    /// The encoder and the frame size it was opened for.
    encoder: Option<(Box<dyn UnitEncoder>, (u32, u32))>,
    /// The receiver-side checks of the encoder's output.
    checker: Option<crate::h264_check::UnitChecker>,
    /// The share's bitrate ceiling and frame rate.
    limits: (u32, u32),
    /// WebRTC's latest rate request.
    requested: Option<(u64, f64)>,
    /// The rate the encoder runs at.
    applied: (u32, u32),
    /// A keyframe is owed.
    keyframe: bool,
    /// The capture time of the first frame given since the encoder last gave something.
    waiting_since: Option<i64>,
    /// Steps given up and not yet reported.
    fallbacks: Vec<Fallback>,
}

impl Pump {
    /// A pump over `steps` for a share of at most `max_bitrate` bit/s and `max_fps` frames a
    /// second; every step is used without a check (see [`Pump::with_verifier`]).
    pub(crate) fn new(steps: Vec<EncoderStep>, max_bitrate: u32, max_fps: u32) -> Self {
        let limits = (max_bitrate, max_fps.max(1));
        Self {
            steps: steps.into(),
            verify: Box::new(|_, _| Ok(())),
            encoder: None,
            checker: None,
            limits,
            requested: None,
            applied: limits,
            keyframe: true,
            waiting_since: None,
            fallbacks: Vec::new(),
        }
    }

    /// Each step is checked by `verify` before it is opened at a size.
    pub(crate) fn with_verifier(mut self, verify: Verifier) -> Self {
        self.verify = verify;
        self
    }

    /// New ceilings (the share's encoding was updated).
    pub(crate) fn set_limits(&mut self, max_bitrate: u32, max_fps: u32) {
        self.limits = (max_bitrate, max_fps.max(1));
    }

    /// The label of the step in use, or next in line.
    pub(crate) fn current(&self) -> Option<&str> {
        self.steps.front().map(|step| step.label.as_str())
    }

    /// No step is left: the software encoder has to take over.
    pub(crate) fn exhausted(&self) -> bool {
        self.steps.is_empty()
    }

    /// The steps given up since the last call.
    pub(crate) fn take_fallbacks(&mut self) -> Vec<Fallback> {
        std::mem::take(&mut self.fallbacks)
    }

    /// The bitrate and frame rate to encode at: WebRTC's request within the ceilings.
    fn target(&self) -> (u32, u32) {
        let (max_bitrate, max_fps) = self.limits;
        match self.requested {
            None => self.limits,
            Some((bitrate, fps)) => {
                let bitrate = u32::try_from(bitrate).unwrap_or(u32::MAX).min(max_bitrate);
                // Rates of a real stream fit; the cast saturates otherwise.
                let fps = (fps.round() as u32).clamp(1, max_fps);
                (bitrate, fps)
            }
        }
    }

    /// Gives up the step in use: logged, remembered for the room, the next one (if any)
    /// opens for the next frame, on a keyframe.
    fn give_up(&mut self, reason: String) {
        self.encoder = None;
        self.checker = None;
        self.keyframe = true;
        self.waiting_since = None;
        let Some(step) = self.steps.pop_front() else {
            return;
        };
        let to = self.steps.front().map(|next| next.label.clone());
        tracing::warn!(
            encoder = %step.label,
            %reason,
            next = to.as_deref().unwrap_or("software encoder"),
            "voice: screen share hardware encoder given up"
        );
        self.fallbacks.push(Fallback {
            key: step.key,
            from: step.label,
            reason,
            to,
        });
    }

    /// Opens the first step that passes its check and opens for `config`.
    fn open(&mut self, config: EncoderConfig, size: (u32, u32)) -> bool {
        while let Some(step) = self.steps.front() {
            if let Err(reason) = (self.verify)(step, config) {
                self.give_up(format!("self-test failed: {reason}"));
                continue;
            }
            match (step.factory)(config) {
                Ok(encoder) => {
                    tracing::info!(encoder = %step.label, ?config, "voice: screen share encoder opened");
                    self.encoder = Some((encoder, size));
                    self.checker = Some(crate::h264_check::UnitChecker::new(size.0, size.1));
                    self.applied = (config.bitrate_bps, config.fps);
                    self.keyframe = true;
                    self.waiting_since = None;
                    return true;
                }
                Err(error) => self.give_up(format!("did not open: {error}")),
            }
        }
        false
    }

    /// Encodes `frame` into `sink`.
    pub(crate) fn step(&mut self, frame: &VideoFrame, sink: &dyn EncodedSink) -> Step {
        if self.steps.is_empty() {
            return Step::Exhausted;
        }
        if let Some(request) = sink.take_rate_request() {
            self.requested = Some(request);
        }
        if sink.take_keyframe_request() {
            self.keyframe = true;
        }
        let (bitrate, fps) = self.target();
        if bitrate == 0 {
            return Step::Paused;
        }
        let size = (frame.width & !1, frame.height & !1);
        if size.0 == 0 || size.1 == 0 {
            return Step::Failed;
        }
        if self.encoder.as_ref().is_none_or(|(_, open)| *open != size) {
            self.encoder = None;
            let config = EncoderConfig {
                width: size.0,
                height: size.1,
                fps,
                bitrate_bps: bitrate,
            };
            if !self.open(config, size) {
                return Step::Exhausted;
            }
        }
        let Some((encoder, _)) = self.encoder.as_mut() else {
            return Step::Failed;
        };
        if self.applied != (bitrate, fps) {
            if let Err(error) = encoder.set_rate(bitrate, fps) {
                tracing::debug!(%error, bitrate, fps, "voice: the encoder kept its rate");
            }
            self.applied = (bitrate, fps);
        }
        let units = match encoder.encode(frame, self.keyframe) {
            Ok(units) => units,
            Err(error) => {
                self.give_up(format!("encoder error: {error}"));
                return Step::Failed;
            }
        };
        self.keyframe = false;
        if units.is_empty() {
            let since = *self.waiting_since.get_or_insert(frame.timestamp_us);
            let waited = frame.timestamp_us.saturating_sub(since);
            if waited > STALL_US {
                let failure = crate::h264_check::CheckFailure::Stalled {
                    ms: u64::try_from(waited / 1000).unwrap_or(0),
                };
                self.give_up(format!("stream rejected: {failure}"));
                return Step::Failed;
            }
            return Step::Sent(0);
        }
        self.waiting_since = None;
        if let Some(checker) = self.checker.as_mut() {
            for unit in &units {
                if let Err(failure) = checker.check(crate::h264_check::Unit {
                    data: &unit.data,
                    keyframe: unit.keyframe,
                }) {
                    // Nothing of it goes out: a viewer would get garbage.
                    self.give_up(format!("stream rejected: {failure}"));
                    return Step::Failed;
                }
            }
        }
        Step::Sent(units.iter().filter(|unit| sink.capture(unit)).count())
    }
}

/// What the room reads of its encoder thread.
#[derive(Debug, Default)]
pub(crate) struct Status {
    /// The label of the encoder in use.
    pub current: Option<String>,
    /// No hardware encoder left: the share must go to software.
    pub exhausted: bool,
    /// Steps given up, not yet read by the room.
    pub fallbacks: Vec<Fallback>,
}

/// The share's encoder thread: frames offered are encoded there, the latest one first
/// (one waiting at most; an older one waiting is replaced). Dropping it stops the thread
/// after the frame in hand, without waiting for it; `main` waits for it before the process
/// exits ([`super::wait_for_webrtc_warm_up`] counts it).
pub(crate) struct EncoderThread {
    shared: Arc<Shared>,
}

struct Shared {
    slot: Mutex<Slot>,
    ready: Condvar,
    status: Mutex<Status>,
}

#[derive(Default)]
struct Slot {
    frame: Option<VideoFrame>,
    limits: Option<(u32, u32)>,
    closed: bool,
}

impl EncoderThread {
    pub(crate) fn spawn<S: EncodedSink + Send + 'static>(
        pump: Pump,
        sink: S,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            slot: Mutex::new(Slot::default()),
            ready: Condvar::new(),
            status: Mutex::new(Status {
                current: pump.current().map(str::to_owned),
                exhausted: pump.exhausted(),
                fallbacks: Vec::new(),
            }),
        });
        let own = shared.clone();
        // Counted for `main` until the thread has dropped its encoder (#1389): the process
        // must not exit while it is in a hardware encoder's driver.
        let running = super::WarmUpRunning::start();
        std::thread::Builder::new()
            .name("fluxer-screen-encoder".to_owned())
            .spawn(move || {
                let _running = running;
                let mut pump = pump;
                let sink = sink;
                loop {
                    let (frame, limits) = {
                        let mut slot = own.slot.lock().unwrap_or_else(PoisonError::into_inner);
                        while slot.frame.is_none() && slot.limits.is_none() && !slot.closed {
                            slot = own.ready.wait(slot).unwrap_or_else(PoisonError::into_inner);
                        }
                        if slot.closed {
                            return;
                        }
                        (slot.frame.take(), slot.limits.take())
                    };
                    if let Some((max_bitrate, max_fps)) = limits {
                        pump.set_limits(max_bitrate, max_fps);
                    }
                    if let Some(frame) = frame {
                        pump.step(&frame, &sink);
                        let mut status = own.status.lock().unwrap_or_else(PoisonError::into_inner);
                        status.current = pump.current().map(str::to_owned);
                        status.exhausted = pump.exhausted();
                        status.fallbacks.extend(pump.take_fallbacks());
                    }
                }
            })?;
        Ok(Self { shared })
    }

    fn update(&self, change: impl FnOnce(&mut Slot)) {
        change(
            &mut self
                .shared
                .slot
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        self.shared.ready.notify_one();
    }

    /// Hands `frame` to the thread, replacing one still waiting.
    pub(crate) fn offer(&self, frame: VideoFrame) {
        self.update(|slot| slot.frame = Some(frame));
    }

    /// New ceilings, from the next frame on.
    pub(crate) fn set_limits(&self, max_bitrate: u32, max_fps: u32) {
        self.update(|slot| slot.limits = Some((max_bitrate, max_fps)));
    }

    /// The label of the encoder in use; whether none is left; the steps given up since the
    /// last call.
    #[cfg_attr(not(all(windows, feature = "mf-encoder")), allow(dead_code))]
    pub(crate) fn status(&self) -> (Option<String>, bool, Vec<Fallback>) {
        let mut status = self
            .shared
            .status
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        (
            status.current.clone(),
            status.exhausted,
            std::mem::take(&mut status.fallbacks),
        )
    }
}

impl Drop for EncoderThread {
    fn drop(&mut self) {
        self.update(|slot| {
            slot.closed = true;
            slot.frame = None;
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::sync::mpsc;
    use std::time::Duration;

    use flaxative_video::pattern::TestPattern;

    use super::*;

    /// What the scripted encoders were asked to do, shared with the test.
    #[derive(Clone, Debug, Default, PartialEq)]
    struct Log {
        opened: Vec<EncoderConfig>,
        /// Per encode: the frame's timestamp and whether a keyframe was asked for.
        encoded: Vec<(i64, bool)>,
        rates: Vec<(u32, u32)>,
    }

    /// How a scripted encoder misbehaves.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    enum Fault {
        #[default]
        None,
        /// Refuses to open at this size.
        OpenAt(u32, u32),
        /// Errors from this encoded frame on (counted per encoder).
        ErrorAfter(usize),
        /// Gives nothing back from this frame on.
        StallAfter(usize),
        /// Emits a unit of another size from this frame on.
        GarbageAfter(usize),
    }

    /// Opens scripted encoders that emit one valid unit per frame (an IDR with its
    /// parameter sets when asked for one), misbehaving as `fault` says.
    fn factory_with(log: Arc<Mutex<Log>>, fault: Fault) -> EncoderFactory {
        struct Scripted {
            log: Arc<Mutex<Log>>,
            config: EncoderConfig,
            fault: Fault,
            frames: usize,
        }
        impl UnitEncoder for Scripted {
            fn encode(
                &mut self,
                frame: &VideoFrame,
                keyframe: bool,
            ) -> Result<Vec<EncodedUnit>, String> {
                self.log
                    .lock()
                    .unwrap()
                    .encoded
                    .push((frame.timestamp_us, keyframe));
                let n = self.frames;
                self.frames += 1;
                let (mut width, height) = (self.config.width, self.config.height);
                match self.fault {
                    Fault::ErrorAfter(after) if n >= after => {
                        return Err("the device was removed".to_owned());
                    }
                    Fault::StallAfter(after) if n >= after => return Ok(Vec::new()),
                    Fault::GarbageAfter(after) if n >= after => width += 16,
                    _ => {}
                }
                // Garbage is a keyframe of the wrong size, which the checks catch.
                let key = keyframe || matches!(self.fault, Fault::GarbageAfter(a) if n >= a);
                Ok(vec![EncodedUnit {
                    data: crate::h264_check::tests::synthetic_unit(width, height, key),
                    keyframe: key,
                    timestamp_us: frame.timestamp_us,
                    width: self.config.width,
                    height: self.config.height,
                }])
            }

            fn set_rate(&mut self, bitrate_bps: u32, fps: u32) -> Result<(), String> {
                self.log.lock().unwrap().rates.push((bitrate_bps, fps));
                Ok(())
            }
        }
        Arc::new(move |config: EncoderConfig| {
            log.lock().unwrap().opened.push(config);
            if fault == Fault::OpenAt(config.width, config.height) {
                return Err("no encoder for this size".to_owned());
            }
            Ok(Box::new(Scripted {
                log: log.clone(),
                config,
                fault,
                frames: 0,
            }) as Box<dyn UnitEncoder>)
        })
    }

    fn factory(log: Arc<Mutex<Log>>, fail_open: Option<(u32, u32)>) -> EncoderFactory {
        factory_with(
            log,
            fail_open.map_or(Fault::None, |(w, h)| Fault::OpenAt(w, h)),
        )
    }

    fn step(key: &str, factory: EncoderFactory) -> EncoderStep {
        EncoderStep {
            key: key.to_owned(),
            label: format!("encoder {key}"),
            factory,
        }
    }

    /// A pump over one scripted encoder.
    fn one(factory: EncoderFactory, max_bitrate: u32, max_fps: u32) -> Pump {
        Pump::new(vec![step("a", factory)], max_bitrate, max_fps)
    }

    /// A source that records the units and answers requests set by the test.
    #[derive(Default)]
    struct Sink {
        keyframe: Cell<bool>,
        rate: Cell<Option<(u64, f64)>>,
        units: RefCell<Vec<EncodedUnit>>,
    }

    impl EncodedSink for Sink {
        fn take_keyframe_request(&self) -> bool {
            self.keyframe.take()
        }
        fn take_rate_request(&self) -> Option<(u64, f64)> {
            self.rate.take()
        }
        fn capture(&self, unit: &EncodedUnit) -> bool {
            self.units.borrow_mut().push(unit.clone());
            true
        }
    }

    fn frame(n: u32, width: u32, height: u32) -> VideoFrame {
        TestPattern::new(width, height).frame(n)
    }

    fn keyframes(sink: &Sink) -> Vec<bool> {
        sink.units
            .borrow()
            .iter()
            .map(|unit| unit.keyframe)
            .collect()
    }

    #[test]
    fn the_pass_through_replaces_only_the_encoder() {
        let options = pre_encoded_options(TrackPublishOptions {
            video_encoder: VideoEncoderBackend::Hardware,
            stream: "screen_share".to_owned(),
            ..TrackPublishOptions::default()
        });
        assert_eq!(options.video_encoder, VideoEncoderBackend::PreEncoded);
        assert_eq!(options.stream, "screen_share", "the rest is kept");
    }

    #[test]
    fn annex_b_helpers() {
        let annex_b = vec![
            0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 4,
        ];
        assert_eq!(nal_types(&annex_b), vec![7, 8, 5]);
        assert_eq!(nal_types(&[]), Vec::<u8>::new());
        assert_eq!(to_annex_b(annex_b.clone()), annex_b, "already Annex B");

        // Length-prefixed: [len 3] 67 01 02, [len 2] 65 04.
        let prefixed = vec![0, 0, 0, 3, 0x67, 1, 2, 0, 0, 0, 2, 0x65, 4];
        assert_eq!(
            to_annex_b(prefixed),
            vec![0, 0, 0, 1, 0x67, 1, 2, 0, 0, 0, 1, 0x65, 4]
        );
        // Lengths that overrun: neither layout, left alone.
        let garbage = vec![0, 0, 0, 9, 0x65];
        assert_eq!(to_annex_b(garbage.clone()), garbage);

        let header = [0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x68, 2];
        let idr = vec![0, 0, 0, 1, 0x65, 9];
        assert_eq!(
            nal_types(&with_parameter_sets(idr.clone(), true, &header)),
            vec![7, 8, 5]
        );
        assert_eq!(with_parameter_sets(idr.clone(), false, &header), idr);
        assert_eq!(with_parameter_sets(idr.clone(), true, &[]), idr);
        let complete = vec![
            0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x68, 2, 0, 0, 0, 1, 0x65, 9,
        ];
        assert_eq!(
            with_parameter_sets(complete.clone(), true, &header),
            complete,
            "parameter sets are not doubled"
        );
    }

    #[test]
    fn nv12_interleaves_chroma_and_crops_odd_edges() {
        let pattern = frame(3, 6, 4);
        let FrameData::I420 { y, u, v, .. } = &pattern.data else {
            unreachable!()
        };
        let nv12 = nv12_from(&pattern, 6, 4).expect("converts");
        assert_eq!(nv12.len(), 6 * 4 + 6 * 2);
        assert_eq!(&nv12[..24], &y[..]);
        for i in 0..6 {
            assert_eq!(nv12[24 + 2 * i], u[i], "U {i}");
            assert_eq!(nv12[24 + 2 * i + 1], v[i], "V {i}");
        }

        // 7 × 5: the last column and row are cropped.
        let odd = frame(0, 7, 5);
        let FrameData::I420 { y, .. } = &odd.data else {
            unreachable!()
        };
        let nv12 = nv12_from(&odd, 6, 4).expect("converts");
        assert_eq!(nv12.len(), 6 * 4 + 6 * 2);
        assert_eq!(&nv12[6..12], &y[7..13], "row 1 skips the cropped column");

        assert_eq!(nv12_from(&odd, 8, 4), None, "larger than the frame");
        assert_eq!(nv12_from(&odd, 5, 4), None, "odd size");
    }

    #[test]
    fn first_frame_is_a_keyframe_and_requests_make_more() {
        let log = Arc::new(Mutex::new(Log::default()));
        let mut pump = one(factory(log.clone(), None), 4_000_000, 30);
        let sink = Sink::default();
        for n in 0..3 {
            assert_eq!(pump.step(&frame(n, 64, 36), &sink), Step::Sent(1));
        }
        sink.keyframe.set(true);
        pump.step(&frame(3, 64, 36), &sink);
        pump.step(&frame(4, 64, 36), &sink);
        assert_eq!(keyframes(&sink), vec![true, false, false, true, false]);
        assert_eq!(
            log.lock().unwrap().opened,
            vec![EncoderConfig {
                width: 64,
                height: 36,
                fps: 30,
                bitrate_bps: 4_000_000
            }]
        );
        let units = sink.units.borrow();
        assert_eq!(units[1].timestamp_us, frame(1, 64, 36).timestamp_us);
        assert_eq!((units[0].width, units[0].height), (64, 36));
    }

    #[test]
    fn rate_requests_are_capped_by_the_share_s_ceilings() {
        let log = Arc::new(Mutex::new(Log::default()));
        let mut pump = one(factory(log.clone(), None), 4_000_000, 30);
        let sink = Sink::default();
        pump.step(&frame(0, 64, 36), &sink);
        // Below the ceiling: taken as it is.
        sink.rate.set(Some((2_500_000, 30.0)));
        pump.step(&frame(1, 64, 36), &sink);
        // Above it, and at a higher frame rate: capped.
        sink.rate.set(Some((9_000_000, 60.0)));
        pump.step(&frame(2, 64, 36), &sink);
        // The same again: nothing new to apply.
        pump.step(&frame(3, 64, 36), &sink);
        // A lower frame rate, rounded.
        sink.rate.set(Some((1_000_000, 14.6)));
        pump.step(&frame(4, 64, 36), &sink);
        // New ceilings lower the rate in force.
        pump.set_limits(800_000, 10);
        pump.step(&frame(5, 64, 36), &sink);
        assert_eq!(
            log.lock().unwrap().rates,
            vec![
                (2_500_000, 30),
                (4_000_000, 30),
                (1_000_000, 15),
                (800_000, 10)
            ]
        );
    }

    #[test]
    fn zero_bitrate_pauses_and_keeps_a_keyframe_request() {
        let log = Arc::new(Mutex::new(Log::default()));
        let mut pump = one(factory(log.clone(), None), 4_000_000, 30);
        let sink = Sink::default();
        pump.step(&frame(0, 64, 36), &sink);
        sink.rate.set(Some((0, 30.0)));
        assert_eq!(pump.step(&frame(1, 64, 36), &sink), Step::Paused);
        sink.keyframe.set(true);
        assert_eq!(pump.step(&frame(2, 64, 36), &sink), Step::Paused);
        sink.rate.set(Some((3_000_000, 30.0)));
        assert_eq!(pump.step(&frame(3, 64, 36), &sink), Step::Sent(1));
        assert_eq!(
            keyframes(&sink),
            vec![true, true],
            "resumes on the keyframe asked for"
        );
        assert_eq!(
            log.lock().unwrap().encoded.len(),
            2,
            "nothing encoded while paused"
        );
    }

    #[test]
    fn a_new_size_opens_a_new_encoder_on_a_keyframe() {
        let log = Arc::new(Mutex::new(Log::default()));
        let mut pump = one(factory(log.clone(), None), 4_000_000, 30);
        let sink = Sink::default();
        pump.step(&frame(0, 64, 36), &sink);
        pump.step(&frame(1, 64, 36), &sink);
        // An odd size is cropped to even.
        pump.step(&frame(2, 81, 45), &sink);
        pump.step(&frame(3, 80, 44), &sink);
        assert_eq!(keyframes(&sink), vec![true, false, true, false]);
        let opened: Vec<(u32, u32)> = log
            .lock()
            .unwrap()
            .opened
            .iter()
            .map(|config| (config.width, config.height))
            .collect();
        assert_eq!(opened, vec![(64, 36), (80, 44)]);
    }

    #[test]
    fn an_encoder_that_cannot_open_gives_way_to_the_next_then_to_software() {
        let log_a = Arc::new(Mutex::new(Log::default()));
        let log_b = Arc::new(Mutex::new(Log::default()));
        let mut pump = Pump::new(
            vec![
                step("a", factory(log_a.clone(), Some((64, 36)))),
                step("b", factory(log_b.clone(), Some((80, 44)))),
            ],
            4_000_000,
            30,
        );
        let sink = Sink::default();
        assert_eq!(pump.step(&frame(0, 64, 36), &sink), Step::Sent(1));
        assert_eq!(pump.current(), Some("encoder b"));
        assert_eq!(log_a.lock().unwrap().opened.len(), 1);
        let fallbacks = pump.take_fallbacks();
        assert_eq!(fallbacks.len(), 1);
        assert_eq!(fallbacks[0].key, "a");
        assert_eq!(fallbacks[0].to.as_deref(), Some("encoder b"));
        assert!(
            fallbacks[0].reason.starts_with("did not open"),
            "{fallbacks:?}"
        );
        // A size the last one cannot open: nothing is left, software takes over.
        assert_eq!(pump.step(&frame(1, 80, 44), &sink), Step::Exhausted);
        assert!(pump.exhausted());
        assert_eq!(pump.take_fallbacks()[0].to, None);
        assert_eq!(pump.step(&frame(2, 64, 36), &sink), Step::Exhausted);
        assert_eq!(pump.step(&frame(3, 2, 1), &sink), Step::Exhausted);
    }

    #[test]
    fn a_frame_too_small_to_encode_is_dropped() {
        let log = Arc::new(Mutex::new(Log::default()));
        let mut pump = one(factory(log, None), 4_000_000, 30);
        let sink = Sink::default();
        assert_eq!(pump.step(&frame(0, 1, 1), &sink), Step::Failed);
        assert!(!pump.exhausted());
    }

    /// Mid-share (#229): an encoder that errors, stalls or produces a stream the checks
    /// reject is given up for the rest of the share; the next one starts on a keyframe; with
    /// none left the share goes to software.
    #[test]
    fn mid_share_failures_switch_to_the_next_encoder_then_software() {
        for (fault, reason) in [
            (
                Fault::ErrorAfter(3),
                "encoder error: the device was removed",
            ),
            (Fault::StallAfter(3), "stream rejected: stall"),
            (Fault::GarbageAfter(3), "stream rejected: resolution"),
        ] {
            let log_a = Arc::new(Mutex::new(Log::default()));
            let log_b = Arc::new(Mutex::new(Log::default()));
            let mut pump = Pump::new(
                vec![
                    step("a", factory_with(log_a.clone(), fault)),
                    step("b", factory_with(log_b.clone(), fault)),
                ],
                4_000_000,
                30,
            );
            let sink = Sink::default();
            let mut steps = Vec::new();
            // 30 fps: a stall is noticed after 2 s of frames.
            for n in 0..200 {
                steps.push(pump.step(&frame(n, 64, 36), &sink));
                if pump.exhausted() {
                    break;
                }
            }
            assert!(pump.exhausted(), "{fault:?}: {steps:?}");
            assert_eq!(*steps.last().unwrap(), Step::Failed, "{fault:?}");
            assert_eq!(pump.step(&frame(999, 64, 36), &sink), Step::Exhausted);
            let fallbacks = pump.take_fallbacks();
            let keys: Vec<&str> = fallbacks.iter().map(|f| f.key.as_str()).collect();
            assert_eq!(keys, ["a", "b"], "{fault:?}");
            assert!(
                fallbacks[0].reason.starts_with(reason),
                "{fault:?}: {fallbacks:?}"
            );
            assert_eq!(fallbacks[0].to.as_deref(), Some("encoder b"));
            assert_eq!(fallbacks[1].to, None);
            // The second encoder started on a keyframe.
            assert!(log_b.lock().unwrap().encoded[0].1, "{fault:?}");
            // Nothing of the rejected garbage reached the source: every SPS sent is 64x36.
            for unit in sink.units.borrow().iter() {
                for nal in crate::h264_check::nal_units(&unit.data) {
                    if crate::h264_check::nal_type(nal) == crate::h264_check::NAL_SPS {
                        let sps = crate::h264_check::parse_sps(nal).unwrap();
                        assert_eq!((sps.width, sps.height), (64, 36), "{fault:?}");
                    }
                }
            }
        }
    }

    /// A step whose self-test fails is skipped before it encodes anything.
    #[test]
    fn a_step_that_fails_its_check_is_skipped() {
        let log_a = Arc::new(Mutex::new(Log::default()));
        let log_b = Arc::new(Mutex::new(Log::default()));
        let checked = Arc::new(Mutex::new(Vec::new()));
        let seen = checked.clone();
        let mut pump = Pump::new(
            vec![
                step("a", factory(log_a.clone(), None)),
                step("b", factory(log_b.clone(), None)),
            ],
            4_000_000,
            30,
        )
        .with_verifier(Box::new(
            move |step: &EncoderStep, config: EncoderConfig| {
                seen.lock().unwrap().push((step.key.clone(), config.width));
                if step.key == "a" {
                    Err("level: level_idc 31, the size and frame rate need 40".to_owned())
                } else {
                    Ok(())
                }
            },
        ));
        let sink = Sink::default();
        assert_eq!(pump.step(&frame(0, 64, 36), &sink), Step::Sent(1));
        assert!(log_a.lock().unwrap().opened.is_empty(), "never opened");
        assert_eq!(log_b.lock().unwrap().opened.len(), 1);
        assert_eq!(
            *checked.lock().unwrap(),
            [("a".to_owned(), 64), ("b".to_owned(), 64)]
        );
        let fallbacks = pump.take_fallbacks();
        assert_eq!(
            fallbacks[0].reason,
            "self-test failed: level: level_idc 31, the size and frame rate need 40"
        );
    }

    #[test]
    fn the_thread_encodes_offered_frames_and_stops_when_dropped() {
        struct Forward(mpsc::Sender<EncodedUnit>);
        impl EncodedSink for Forward {
            fn take_keyframe_request(&self) -> bool {
                false
            }
            fn take_rate_request(&self) -> Option<(u64, f64)> {
                None
            }
            fn capture(&self, unit: &EncodedUnit) -> bool {
                self.0.send(unit.clone()).is_ok()
            }
        }
        let log = Arc::new(Mutex::new(Log::default()));
        let (units, received) = mpsc::channel();
        let thread = EncoderThread::spawn(
            one(factory(log.clone(), None), 4_000_000, 30),
            Forward(units),
        )
        .expect("thread starts");
        thread.offer(frame(0, 64, 36));
        // The waits only bound a hang: generous for a loaded or parallel CI runner.
        let first = received
            .recv_timeout(Duration::from_secs(30))
            .expect("encoded");
        assert!(first.keyframe);
        thread.set_limits(1_000_000, 15);
        thread.offer(frame(1, 64, 36));
        let second = received
            .recv_timeout(Duration::from_secs(30))
            .expect("encoded");
        assert_eq!(second.timestamp_us, frame(1, 64, 36).timestamp_us);
        assert_eq!(log.lock().unwrap().rates, vec![(1_000_000, 15)]);
        drop(thread);
        // The thread ends and drops its sink, which closes the channel.
        assert!(matches!(
            received.recv_timeout(Duration::from_secs(30)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
    }
}
