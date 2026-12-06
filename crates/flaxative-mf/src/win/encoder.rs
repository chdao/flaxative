//! One encoder transform on a thread of its own (#888).
//!
//! The thread owns everything: COM's multithreaded apartment and `MFStartup` ([`Apartment`]),
//! the D3D11 device and its DXGI device manager, the transform and its activation object. The
//! [`Handle`] talks to it through channels, and every wait on it is bounded: opening by
//! [`bounds::OPEN`], each frame by the caller's wait, closing by [`bounds::CLOSE`]. A thread
//! stuck in a driver is left behind, never waited for.
//!
//! On the thread, as Microsoft documents it (see `crate::driver` and `crate::rate` for the
//! pages):
//!
//! 1. The transform of the adapter, by `MFTEnum2` with `MFT_ENUM_ADAPTER_LUID`, activated;
//!    an asynchronous one unlocked (`MF_TRANSFORM_ASYNC_UNLOCK`).
//! 2. When it is D3D11-aware (`MF_SA_D3D11_AWARE`): a D3D11 device on the same adapter, made
//!    with `D3D11_CREATE_DEVICE_VIDEO_SUPPORT` and multithread protection, given through a
//!    DXGI device manager (`MFT_MESSAGE_SET_D3D_MANAGER`), and each frame uploaded to an NV12
//!    texture (`D3D11_BIND_VIDEO_ENCODER`, flushed: NVIDIA's transform may not see the data
//!    otherwise, per Chromium). When it is not, or refuses the manager: NV12 in system memory.
//!    <https://learn.microsoft.com/en-us/windows/win32/medfound/mft-message-set-d3d-manager>,
//!    <https://learn.microsoft.com/en-us/windows/win32/api/mfapi/nf-mfapi-mfcreatedxgidevicemanager>.
//! 3. The codec properties (`crate::rate::initial_settings`), then the output type, then the
//!    input type; flush, begin streaming, start of stream (required for asynchronous
//!    transforms before they ask for input).
//! 4. Events through `BeginGetEvent` with a callback that forwards them to the thread (the
//!    documented way, never a blocking `GetEvent` nor polling); the thread answers them with
//!    `crate::driver::AsyncDriver`.
//! 5. Closing: flush, end of streaming, `IMFActivate::ShutdownObject` (the owner of
//!    `ActivateObject` must call it), then `MFShutdown` and `CoUninitialize`.

use std::mem::ManuallyDrop;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError};
use std::sync::{Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{E_NOTIMPL, HMODULE, LUID};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_VIDEO_ENCODER, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11CreateDevice,
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4};
use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVEncCommonBufferSize, CODECAPI_AVEncCommonMaxBitRate,
    CODECAPI_AVEncCommonMeanBitRate, CODECAPI_AVEncCommonRateControlMode,
    CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize,
    CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVEncVideoTemporalLayerCount,
    CODECAPI_AVLowLatencyMode, CODECAPI_AVScenarioInfo, ICodecAPI, IMFActivate, IMFAsyncCallback,
    IMFAsyncCallback_Impl, IMFAsyncResult, IMFDXGIDeviceManager, IMFMediaEventGenerator,
    IMFMediaType, IMFSample, IMFTransform, METransformDrainComplete, METransformHaveOutput,
    METransformNeedInput, MF_E_SHUTDOWN, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_E_TRANSFORM_STREAM_CHANGE, MF_LOW_LATENCY, MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE,
    MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE,
    MF_MT_MPEG_SEQUENCE_HEADER, MF_MT_MPEG2_LEVEL, MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO,
    MF_MT_SUBTYPE, MF_SA_D3D11_AWARE, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK,
    MFCreateDXGIDeviceManager, MFCreateDXGISurfaceBuffer, MFCreateMediaType, MFCreateMemoryBuffer,
    MFCreateSample, MFMediaType_Video, MFSampleExtension_CleanPoint, MFT_MESSAGE_COMMAND_FLUSH,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_END_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFVideoFormat_H264,
    MFVideoFormat_NV12, MFVideoInterlace_Progressive, eAVEncH264VProfile_Base,
};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, Interface, implement};
use windows_core::IUnknownImpl;

use super::com::Apartment;
use super::enumerate::{activates, friendly_name, hardware_flags, software_flags};
use super::{Context, fault, hresult_text};
use crate::diag::{self, Step};
use crate::driver::{self, AsyncDriver, Event, Fault, Pulled, Queued};
use crate::rate::{self, Property, Setting, Value};
use crate::{EncoderSpec, MfError, OpenInfo, Output, Settings, bounds};

/// Frames waiting for an asynchronous transform's `METransformNeedInput`, at most: more and
/// the oldest is dropped (the transform cannot keep up; the share's own thread already keeps
/// only the latest frame).
const MAX_QUEUED: usize = 2;

/// What the handle and the event callback tell the thread.
enum Command {
    Frame {
        nv12: Vec<u8>,
        time_hns: i64,
        keyframe: bool,
    },
    Rates {
        target_bps: u32,
        fps: f64,
    },
    Event(Event),
    Stop,
}

/// The caller's side.
pub(crate) struct Handle {
    commands: Sender<Command>,
    outputs: Receiver<Result<Output, MfError>>,
    info: OpenInfo,
    thread: Option<JoinHandle<()>>,
}

impl Handle {
    pub(crate) fn open(spec: &EncoderSpec, settings: Settings) -> Result<Self, MfError> {
        let (commands, inbox) = mpsc::channel();
        let (sink, outputs) = mpsc::channel();
        let (opened, opening) = mpsc::sync_channel(1);
        let name = spec.name.clone();
        let spec = spec.clone();
        let events = commands.clone();
        let thread = std::thread::Builder::new()
            .name("flaxative-mf-encoder".to_owned())
            .spawn(move || {
                // A panic on this thread (ours or inside a callback of the transform's) is
                // said, and reported to the caller as an error; never an abort.
                let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run(&spec, settings, &inbox, events, &sink, &opened);
                }));
                if let Err(panic) = caught {
                    let message = panic_message(&*panic);
                    eprintln!("flaxative-mf: the encoder thread panicked: {message}");
                    let error = MfError::Panicked(message);
                    let _ = opened.try_send(Err(error.clone()));
                    let _ = sink.send(Err(error));
                }
                diag::step(diag::Step::Idle, 0);
            })
            .map_err(|_| MfError::Closed)?;
        match opening.recv_timeout(bounds::OPEN) {
            Ok(Ok(info)) => Ok(Self {
                commands,
                outputs,
                info,
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                // The thread ends by itself after a failed open.
                join_bounded(thread, &name);
                Err(error)
            }
            Err(RecvTimeoutError::Timeout) => {
                // Left behind: it closes what it opened if it ever gets there, since nobody
                // waits for its answer any more.
                tracing::warn!(
                    %name,
                    "voice: an encoder transform did not open in time; left behind"
                );
                Err(MfError::Stuck {
                    what: "opening",
                    after: bounds::OPEN,
                })
            }
            Err(RecvTimeoutError::Disconnected) => {
                join_bounded(thread, &name);
                Err(MfError::Closed)
            }
        }
    }

    pub(crate) fn info(&self) -> &OpenInfo {
        &self.info
    }

    pub(crate) fn encode(
        &mut self,
        nv12: Vec<u8>,
        time_hns: i64,
        keyframe: bool,
        wait: Duration,
    ) -> Result<Vec<Output>, MfError> {
        self.commands
            .send(Command::Frame {
                nv12,
                time_hns,
                keyframe,
            })
            .map_err(|_| MfError::Closed)?;
        let mut out = Vec::new();
        match self.outputs.recv_timeout(wait) {
            Ok(output) => out.push(output?),
            Err(RecvTimeoutError::Timeout) => return Ok(out),
            Err(RecvTimeoutError::Disconnected) => return Err(MfError::Closed),
        }
        loop {
            match self.outputs.try_recv() {
                Ok(output) => out.push(output?),
                Err(TryRecvError::Empty) => return Ok(out),
                Err(TryRecvError::Disconnected) => return Err(MfError::Closed),
            }
        }
    }

    /// What came out since the last call, waiting up to `wait` for the first.
    pub(crate) fn collect(&mut self, wait: Duration) -> Result<Vec<Output>, MfError> {
        let mut out = Vec::new();
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.outputs.recv_timeout(left) {
                Ok(output) => out.push(output?),
                Err(RecvTimeoutError::Timeout) => return Ok(out),
                Err(RecvTimeoutError::Disconnected) => return Err(MfError::Closed),
            }
        }
    }

    pub(crate) fn set_rates(&mut self, target_bps: u32, fps: f64) -> Result<(), MfError> {
        self.commands
            .send(Command::Rates { target_bps, fps })
            .map_err(|_| MfError::Closed)
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
        if let Some(thread) = self.thread.take() {
            join_bounded(thread, &self.info.name);
        }
    }
}

/// Waits at most [`bounds::CLOSE`] for the encoder thread; past it, leaves it behind.
fn join_bounded(thread: JoinHandle<()>, name: &str) {
    let deadline = Instant::now() + bounds::CLOSE;
    while !thread.is_finished() {
        if Instant::now() >= deadline {
            tracing::warn!(%name, "voice: an encoder transform did not close in time; left behind");
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = thread.join();
}

/// The text of a panic's payload.
fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic without a message".to_owned())
}

/// The encoder thread.
fn run(
    spec: &EncoderSpec,
    settings: Settings,
    inbox: &Receiver<Command>,
    events: Sender<Command>,
    sink: &Sender<Result<Output, MfError>>,
    opened: &SyncSender<Result<OpenInfo, MfError>>,
) {
    let started = Instant::now();
    diag::step(diag::Step::Startup, 0);
    let apartment = match Apartment::enter() {
        Ok(apartment) => apartment,
        Err(error) => {
            let _ = opened.send(Err(error));
            return;
        }
    };
    let mut session = match Session::open(spec, settings, events) {
        Ok(session) => session,
        Err(error) => {
            let _ = opened.send(Err(error));
            drop(apartment);
            return;
        }
    };
    session.info.open_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    if opened.send(Ok(session.info.clone())).is_err() {
        // Every MediaFoundation object goes before MediaFoundation and COM do.
        drop(session);
        diag::step(diag::Step::Shutdown, 0);
        drop(apartment);
        return;
    }
    let mut out = Vec::new();
    while let Ok(command) = inbox.recv() {
        let result = match command {
            Command::Frame {
                nv12,
                time_hns,
                keyframe,
            } => session.frame(&nv12, time_hns, keyframe, &mut out),
            Command::Rates { target_bps, fps } => session.rates(target_bps, fps),
            Command::Event(event) => session.event(event, &mut out),
            Command::Stop => break,
        };
        for output in out.drain(..) {
            let _ = sink.send(Ok(output));
        }
        if let Err(error) = result {
            tracing::warn!(name = %session.info.name, %error, "voice: the encoder transform failed");
            let _ = sink.send(Err(error));
            break;
        }
    }
    // Every MediaFoundation object goes before MediaFoundation and COM do: the transform,
    // its codec interface and the device were released after `MFShutdown` and
    // `CoUninitialize` before (#888), when the last apartment may already have unloaded the
    // transform's DLL.
    drop(session);
    diag::step(diag::Step::Shutdown, 0);
    drop(apartment);
}

/// The D3D11 device the transform shares.
struct D3d {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    _manager: IMFDXGIDeviceManager,
}

impl D3d {
    /// A video-capable device on the adapter `luid`, behind a DXGI device manager.
    fn new(luid: u64) -> Result<Self, MfError> {
        // SAFETY: plain DXGI and D3D11 creation calls; every out-value is owned on return.
        unsafe {
            let factory: IDXGIFactory4 = CreateDXGIFactory1().context("DXGI factory")?;
            let adapter: IDXGIAdapter = factory
                .EnumAdapterByLuid(LUID {
                    LowPart: luid as u32,
                    HighPart: (luid >> 32) as i32,
                })
                .context("adapter by LUID")?;
            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .context("D3D11CreateDevice")?;
            let device: ID3D11Device = device.ok_or(MfError::Closed)?;
            let context: ID3D11DeviceContext = context.ok_or(MfError::Closed)?;
            // The transform's threads use the device too.
            let multithread: ID3D10Multithread = device.cast().context("multithread")?;
            let _ = multithread.SetMultithreadProtected(true);
            let mut token = 0u32;
            let mut manager = None;
            MFCreateDXGIDeviceManager(&mut token, &mut manager).context("device manager")?;
            let manager: IMFDXGIDeviceManager = manager.ok_or(MfError::Closed)?;
            manager.ResetDevice(&device, token).context("ResetDevice")?;
            Ok(Self {
                device,
                context,
                _manager: manager,
            })
        }
    }
}

/// [`D3d::new`], marked as a diagnostic step.
fn d3d_for(luid: u64) -> Result<D3d, MfError> {
    diag::step(Step::D3d, 0);
    D3d::new(luid)
}

/// The transform's calls (`crate::driver::Transform`).
struct Mft {
    transform: IMFTransform,
    codec: ICodecAPI,
    input_id: u32,
    output_id: u32,
    settings: Settings,
    provides_samples: bool,
    output_size: u32,
    /// The output type's SPS and PPS, as the transform reports them.
    header: Vec<u8>,
    /// `ProcessInput` and `ProcessOutput` calls so far, for the diagnostic steps.
    inputs: u64,
    outputs: u64,
}

/// Sets one property; `Err` with its name when the transform refuses it.
fn apply(codec: &ICodecAPI, setting: Setting) -> Result<(), &'static str> {
    let guid = match setting.property {
        Property::RateControlMode => CODECAPI_AVEncCommonRateControlMode,
        Property::MeanBitRate => CODECAPI_AVEncCommonMeanBitRate,
        Property::MaxBitRate => CODECAPI_AVEncCommonMaxBitRate,
        Property::BufferSize => CODECAPI_AVEncCommonBufferSize,
        Property::LowLatency => CODECAPI_AVLowLatencyMode,
        Property::GopSize => CODECAPI_AVEncMPVGOPSize,
        Property::BFrames => CODECAPI_AVEncMPVDefaultBPictureCount,
        Property::TemporalLayers => CODECAPI_AVEncVideoTemporalLayerCount,
        Property::Scenario => CODECAPI_AVScenarioInfo,
        Property::ForceKeyFrame => CODECAPI_AVEncVideoForceKeyFrame,
    };
    let value = match setting.value {
        Value::U32(value) => VARIANT::from(value),
        Value::Bool(value) => VARIANT::from(value),
    };
    // SAFETY: a property GUID and a VARIANT that live across the call.
    match unsafe { codec.SetValue(&guid, &value) } {
        Ok(()) => Ok(()),
        Err(error) => {
            tracing::debug!(%error, property = setting.property.name(), "voice: the encoder transform refused a setting");
            Err(setting.property.name())
        }
    }
}

/// Applies `settings`: `Err` for a required one refused; the optional ones refused go to
/// `refused`.
fn apply_all(
    codec: &ICodecAPI,
    settings: &[Setting],
    refused: &mut Vec<&'static str>,
) -> Result<(), MfError> {
    for setting in settings {
        if let Err(name) = apply(codec, *setting) {
            if setting.required {
                return Err(MfError::Refused(name));
            }
            if !refused.contains(&name) {
                refused.push(name);
            }
        }
    }
    Ok(())
}

impl Mft {
    fn read_header(&mut self) {
        // SAFETY: reads a blob of the size the media type reports.
        let header = unsafe {
            self.transform
                .GetOutputCurrentType(self.output_id)
                .ok()
                .and_then(|media| {
                    let size = media.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER).ok()?;
                    let mut blob = vec![0; size as usize];
                    media
                        .GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut blob, None)
                        .ok()?;
                    Some(blob)
                })
        };
        if let Some(header) = header.filter(|header| !header.is_empty()) {
            self.header = header;
        }
    }

    fn negotiated(&self, output: bool) -> String {
        // SAFETY: plain reads of the transform's current type.
        unsafe {
            let media = if output {
                self.transform.GetOutputCurrentType(self.output_id)
            } else {
                self.transform.GetInputCurrentType(self.input_id)
            };
            let Ok(media) = media else {
                return "unknown".to_owned();
            };
            describe(&media)
        }
    }
}

/// A media type in one line.
fn describe(media: &IMFMediaType) -> String {
    // SAFETY: plain attribute reads.
    unsafe {
        let subtype = match media.GetGUID(&MF_MT_SUBTYPE).ok() {
            Some(guid) if guid == MFVideoFormat_H264 => "H264".to_owned(),
            Some(guid) if guid == MFVideoFormat_NV12 => "NV12".to_owned(),
            Some(guid) => format!("{guid:?}"),
            None => "?".to_owned(),
        };
        let unpack = |value: u64| (value >> 32, value & 0xffff_ffff);
        let size = media.GetUINT64(&MF_MT_FRAME_SIZE).ok().map(unpack);
        let rate = media.GetUINT64(&MF_MT_FRAME_RATE).ok().map(unpack);
        let profile = media.GetUINT32(&MF_MT_MPEG2_PROFILE).ok();
        let level = media.GetUINT32(&MF_MT_MPEG2_LEVEL).ok();
        let bitrate = media.GetUINT32(&MF_MT_AVG_BITRATE).ok();
        format!(
            "{subtype} size={size:?} rate={rate:?} profile={profile:?} level={level:?} \
             avg_bitrate={bitrate:?}"
        )
    }
}

impl driver::Transform for Mft {
    type Input = IMFSample;

    fn process_input(&mut self, input: Queued<IMFSample>) -> Result<(), Fault> {
        self.inputs += 1;
        if input.keyframe {
            diag::step(Step::Keyframe, self.inputs);
            // "applies to the next frame passed to ProcessInput": set just before it.
            let _ = apply(&self.codec, rate::keyframe_setting());
        }
        diag::step(Step::Input, self.inputs);
        // SAFETY: a sample of the negotiated input type, given when asked for.
        unsafe { self.transform.ProcessInput(self.input_id, &input.input, 0) }
            .map_err(|error| fault("ProcessInput", &error))
    }

    fn process_output(&mut self) -> Result<Pulled, Fault> {
        let sample = if self.provides_samples {
            None
        } else {
            let size = self
                .output_size
                .max(self.settings.width * self.settings.height * 3 / 2);
            // SAFETY: an empty sample with one buffer of the size asked for.
            Some(unsafe {
                let buffer =
                    MFCreateMemoryBuffer(size).map_err(|error| fault("output buffer", &error))?;
                let sample = MFCreateSample().map_err(|error| fault("output sample", &error))?;
                sample
                    .AddBuffer(&buffer)
                    .map_err(|error| fault("add output buffer", &error))?;
                sample
            })
        };
        let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: self.output_id,
            pSample: ManuallyDrop::new(sample),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        }];
        let mut status = 0u32;
        // SAFETY: one output buffer for the one output stream; what the call leaves in it is
        // taken back out (and released) below whatever the result.
        self.outputs += 1;
        diag::step(Step::Output, self.outputs);
        let result = unsafe { self.transform.ProcessOutput(0, &mut buffers, &mut status) };
        // SAFETY: each field is taken exactly once.
        let sample = unsafe { ManuallyDrop::take(&mut buffers[0].pSample) };
        // SAFETY: as above.
        drop(unsafe { ManuallyDrop::take(&mut buffers[0].pEvents) });
        match result {
            Ok(()) => {}
            Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => {
                return Ok(Pulled::NeedMoreInput);
            }
            Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                // The transform's first offered type, as the change asks; the next
                // `METransformHaveOutput` brings the sample.
                // SAFETY: a type the transform offers.
                unsafe {
                    let media = self
                        .transform
                        .GetOutputAvailableType(self.output_id, 0)
                        .map_err(|error| fault("changed output type", &error))?;
                    self.transform
                        .SetOutputType(self.output_id, &media, 0)
                        .map_err(|error| fault("set changed output type", &error))?;
                }
                self.read_header();
                return Ok(Pulled::Nothing);
            }
            Err(error) => return Err(fault("ProcessOutput", &error)),
        }
        let Some(sample) = sample else {
            return Ok(Pulled::Nothing);
        };
        // SAFETY: the buffer is locked while its current length is copied out; plain
        // attribute reads.
        let (data, clean_point, time_hns) = unsafe {
            let buffer = sample
                .ConvertToContiguousBuffer()
                .map_err(|error| fault("contiguous output", &error))?;
            let mut data = std::ptr::null_mut();
            let mut length = 0u32;
            buffer
                .Lock(&mut data, None, Some(&mut length))
                .map_err(|error| fault("lock output", &error))?;
            let bytes = std::slice::from_raw_parts(data, length as usize).to_vec();
            buffer
                .Unlock()
                .map_err(|error| fault("unlock output", &error))?;
            (
                bytes,
                sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0,
                sample.GetSampleTime().unwrap_or(0),
            )
        };
        if data.is_empty() {
            return Ok(Pulled::Nothing);
        }
        if clean_point && self.header.is_empty() {
            self.read_header();
        }
        Ok(Pulled::Output(Output {
            data,
            clean_point,
            time_hns,
            header: if clean_point {
                self.header.clone()
            } else {
                Vec::new()
            },
        }))
    }
}

/// The transform as the thread drives it.
struct Session {
    activate: IMFActivate,
    mft: Mft,
    d3d: Option<D3d>,
    asynchronous: Option<AsyncDriver<IMFSample>>,
    info: OpenInfo,
    /// The bitrate in force (scaled, see `rate::encoder_bitrate`).
    applied_bitrate: u32,
    /// The times of the frames given and not out yet, oldest first.
    pending: crate::driver::PendingTimes,
    closed: bool,
}

/// Two 32-bit values packed as MediaFoundation's size and ratio attributes are.
fn pack(high: u32, low: u32) -> u64 {
    (u64::from(high) << 32) | u64::from(low)
}

/// A video media type of `subtype` at `settings`' size and frame rate, progressive, square.
fn video_type(subtype: GUID, settings: Settings) -> Result<IMFMediaType, MfError> {
    // SAFETY: a new media type, filled with plain values.
    unsafe {
        let media = MFCreateMediaType().context("MFCreateMediaType")?;
        media
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .context("major type")?;
        media.SetGUID(&MF_MT_SUBTYPE, &subtype).context("subtype")?;
        fill_video_type(&media, settings)?;
        Ok(media)
    }
}

fn fill_video_type(media: &IMFMediaType, settings: Settings) -> Result<(), MfError> {
    // SAFETY: plain attribute values on a live media type.
    unsafe {
        media
            .SetUINT64(&MF_MT_FRAME_SIZE, pack(settings.width, settings.height))
            .context("frame size")?;
        media
            .SetUINT64(&MF_MT_FRAME_RATE, pack(settings.fps, 1))
            .context("frame rate")?;
        media
            .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))
            .context("pixel aspect ratio")?;
        media
            .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
            .context("interlace mode")?;
    }
    Ok(())
}

/// The lowest H.264 level (`level_idc`) of Table A-1 for the size and frame rate, as the
/// share announces it; 0 beyond the table. Duplicates `flaxative_voice::h264_check`'s by intent:
/// this crate depends on nothing of the voice crate.
fn level_idc(settings: Settings) -> u32 {
    // (level_idc, MaxMBPS, MaxFS)
    const LEVELS: [(u32, u64, u64); 16] = [
        (10, 1_485, 99),
        (11, 3_000, 396),
        (12, 6_000, 396),
        (13, 11_880, 396),
        (20, 11_880, 396),
        (21, 19_800, 792),
        (22, 20_250, 1_620),
        (30, 40_500, 1_620),
        (31, 108_000, 3_600),
        (32, 216_000, 5_120),
        (40, 245_760, 8_192),
        (41, 245_760, 8_192),
        (42, 522_240, 8_704),
        (50, 589_824, 22_080),
        (51, 983_040, 36_864),
        (52, 2_073_600, 36_864),
    ];
    let mbs = u64::from(settings.width.div_ceil(16)) * u64::from(settings.height.div_ceil(16));
    let mbps = mbs * u64::from(settings.fps);
    LEVELS
        .iter()
        .find(|(_, max_mbps, max_fs)| mbs <= *max_fs && mbps <= *max_mbps)
        .map_or(0, |(level, ..)| *level)
}

impl Session {
    fn open(
        spec: &EncoderSpec,
        settings: Settings,
        events: Sender<Command>,
    ) -> Result<Self, MfError> {
        let flags = if spec.hardware {
            hardware_flags()
        } else {
            software_flags()
        };
        let luid = if spec.hardware { spec.luid } else { None };
        diag::step(Step::Enumerate, 0);
        let activate = activates(luid, flags)?
            .into_iter()
            .find(|activate| friendly_name(activate) == spec.name)
            .ok_or_else(|| MfError::NotFound(spec.name.clone()))?;
        match Self::open_activated(&activate, spec, settings, events) {
            Ok(session) => Ok(session),
            Err(error) => {
                // SAFETY: releases what activation made, used no more.
                let _ = unsafe { activate.ShutdownObject() };
                Err(error)
            }
        }
    }

    fn open_activated(
        activate: &IMFActivate,
        spec: &EncoderSpec,
        settings: Settings,
        events: Sender<Command>,
    ) -> Result<Self, MfError> {
        let mut info = OpenInfo {
            name: spec.name.clone(),
            ..OpenInfo::default()
        };
        // SAFETY: MediaFoundation calls on the transform just activated, in the documented
        // order (see the module).
        unsafe {
            diag::step(Step::Activate, 0);
            let transform: IMFTransform = activate.ActivateObject().context("activate MFT")?;
            let attributes = transform.GetAttributes().ok();
            let flag = |key: &GUID| {
                attributes
                    .as_ref()
                    .and_then(|attributes| attributes.GetUINT32(key).ok())
                    .is_some_and(|value| value != 0)
            };
            info.asynchronous = flag(&MF_TRANSFORM_ASYNC);
            let d3d11_aware = flag(&MF_SA_D3D11_AWARE);
            if let Some(attributes) = &attributes {
                if info.asynchronous {
                    attributes
                        .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
                        .context("unlock asynchronous MFT")?;
                }
                let _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
            }

            // The device manager before the types and streaming ("before streaming starts").
            let d3d = match (spec.hardware && d3d11_aware, spec.luid) {
                (true, Some(luid)) => match d3d_for(luid) {
                    Ok(d3d) => {
                        let given = transform.ProcessMessage(
                            MFT_MESSAGE_SET_D3D_MANAGER,
                            d3d._manager.as_raw() as usize,
                        );
                        match given {
                            Ok(()) => Some(d3d),
                            Err(error) => {
                                tracing::info!(%error, "voice: the encoder transform refused the D3D11 device; system memory input");
                                None
                            }
                        }
                    }
                    Err(error) => {
                        tracing::info!(%error, "voice: no D3D11 device for the encoder transform; system memory input");
                        None
                    }
                },
                _ => None,
            };
            info.d3d11 = d3d.is_some();

            let (mut inputs, mut outputs) = ([0u32], [0u32]);
            // E_NOTIMPL means fixed ids from 0.
            let (input_id, output_id) = match transform.GetStreamIDs(&mut inputs, &mut outputs) {
                Ok(()) => (inputs[0], outputs[0]),
                Err(_) => (0, 0),
            };

            let codec: ICodecAPI = transform
                .cast()
                .map_err(|_| MfError::Refused("ICodecAPI"))?;
            diag::step(Step::Settings, 0);
            apply_all(
                &codec,
                &rate::initial_settings(settings.fps, settings.bitrate_bps),
                &mut info.refused,
            )?;

            let output = video_type(MFVideoFormat_H264, settings)?;
            output
                .SetUINT32(&MF_MT_AVG_BITRATE, settings.bitrate_bps)
                .context("average bitrate")?;
            output
                .SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)
                .context("profile")?;
            let level = level_idc(settings);
            if level != 0 {
                output
                    .SetUINT32(&MF_MT_MPEG2_LEVEL, level)
                    .context("level")?;
            }
            diag::step(Step::OutputType, 0);
            if let Err(error) = transform.SetOutputType(output_id, &output, 0) {
                if level == 0 {
                    return Err(super::error("output type", &error));
                }
                tracing::info!(%error, level, "voice: the encoder transform refused the level; its own choice");
                output
                    .DeleteItem(&MF_MT_MPEG2_LEVEL)
                    .context("level removed")?;
                transform
                    .SetOutputType(output_id, &output, 0)
                    .context("output type")?;
            }

            let input = video_type(MFVideoFormat_NV12, settings)?;
            input
                .SetUINT32(&MF_MT_DEFAULT_STRIDE, settings.width)
                .context("stride")?;
            diag::step(Step::InputType, 0);
            if let Err(error) = transform.SetInputType(input_id, &input, 0) {
                set_listed_input(&transform, input_id, settings)
                    .map_err(|_| super::error("input type", &error))?;
            }

            let stream = transform
                .GetOutputStreamInfo(output_id)
                .context("output stream info")?;
            let provides = (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0
                | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32;

            diag::step(Step::BeginStreaming, 0);
            // A transform that has taken no input has nothing to flush, and some refuse the
            // message then: Microsoft's software H.264 encoder answers E_FAIL (seen on the
            // Windows CI runner). The flush is a courtesy here, never a reason not to open.
            if let Err(error) = transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0) {
                tracing::debug!(%error, "MediaFoundation encoder: flush before streaming refused");
            }
            transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .context("begin streaming")?;
            transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                .context("start of stream")?;

            let mut mft = Mft {
                transform: transform.clone(),
                codec,
                input_id,
                output_id,
                settings,
                provides_samples: stream.dwFlags & provides != 0,
                output_size: stream.cbSize,
                header: Vec::new(),
                inputs: 0,
                outputs: 0,
            };
            mft.read_header();
            info.output_type = mft.negotiated(true);
            info.input_type = mft.negotiated(false);

            let asynchronous = if info.asynchronous {
                let generator: IMFMediaEventGenerator =
                    transform.cast().context("event generator")?;
                let callback: IMFAsyncCallback = EventCallback {
                    generator: generator.clone(),
                    sink: Mutex::new(events),
                }
                .into();
                generator
                    .BeginGetEvent(&callback, None)
                    .context("BeginGetEvent")?;
                Some(AsyncDriver::new(MAX_QUEUED))
            } else {
                None
            };

            tracing::info!(
                name = %info.name,
                asynchronous = info.asynchronous,
                d3d11 = info.d3d11,
                refused = ?info.refused,
                output_type = %info.output_type,
                input_type = %info.input_type,
                ?settings,
                "voice: MediaFoundation encoder opened"
            );
            Ok(Self {
                activate: activate.clone(),
                mft,
                d3d,
                asynchronous,
                info,
                applied_bitrate: settings.bitrate_bps,
                pending: crate::driver::PendingTimes::default(),
                closed: false,
            })
        }
    }

    /// The sample of one NV12 frame: a texture when the transform has the device, system
    /// memory otherwise.
    fn sample(&self, nv12: &[u8], time_hns: i64) -> Result<IMFSample, MfError> {
        let settings = self.mft.settings;
        let expected = settings.width as usize * settings.height as usize * 3 / 2;
        if nv12.len() != expected {
            return Err(MfError::Settings(settings));
        }
        let duration = 10_000_000 / i64::from(settings.fps.max(1));
        // SAFETY: the buffers are created here and filled within their sizes; the texture's
        // initial data is the NV12 frame, Y rows then UV rows, at a pitch of the width.
        unsafe {
            let buffer = match &self.d3d {
                Some(d3d) => {
                    let desc = D3D11_TEXTURE2D_DESC {
                        Width: settings.width,
                        Height: settings.height,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_NV12,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_VIDEO_ENCODER.0 as u32,
                        CPUAccessFlags: 0,
                        MiscFlags: 0,
                    };
                    let data = D3D11_SUBRESOURCE_DATA {
                        pSysMem: nv12.as_ptr().cast(),
                        SysMemPitch: settings.width,
                        SysMemSlicePitch: 0,
                    };
                    let mut texture: Option<ID3D11Texture2D> = None;
                    d3d.device
                        .CreateTexture2D(&desc, Some(&data), Some(&mut texture))
                        .context("input texture")?;
                    let texture = texture.ok_or(MfError::Closed)?;
                    d3d.context.Flush();
                    let buffer =
                        MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &texture, 0, false)
                            .context("DXGI surface buffer")?;
                    let length = buffer.GetMaxLength().context("buffer length")?;
                    buffer.SetCurrentLength(length).context("input length")?;
                    buffer
                }
                None => {
                    let length =
                        u32::try_from(nv12.len()).map_err(|_| MfError::Settings(settings))?;
                    let buffer = MFCreateMemoryBuffer(length).context("MFCreateMemoryBuffer")?;
                    let mut data = std::ptr::null_mut();
                    buffer.Lock(&mut data, None, None).context("lock input")?;
                    std::ptr::copy_nonoverlapping(nv12.as_ptr(), data, nv12.len());
                    buffer.Unlock().context("unlock input")?;
                    buffer.SetCurrentLength(length).context("input length")?;
                    buffer
                }
            };
            let sample = MFCreateSample().context("MFCreateSample")?;
            sample.AddBuffer(&buffer).context("add buffer")?;
            sample.SetSampleTime(time_hns).context("sample time")?;
            sample
                .SetSampleDuration(duration)
                .context("sample duration")?;
            Ok(sample)
        }
    }

    fn frame(
        &mut self,
        nv12: &[u8],
        time_hns: i64,
        keyframe: bool,
        out: &mut Vec<Output>,
    ) -> Result<(), MfError> {
        let sample = self.sample(nv12, time_hns)?;
        self.pending.given(time_hns);
        let first = out.len();
        let result = self.frame_sample(sample, keyframe, out);
        self.pending.restamp(&mut out[first..]);
        result
    }

    fn frame_sample(
        &mut self,
        sample: IMFSample,
        keyframe: bool,
        out: &mut Vec<Output>,
    ) -> Result<(), MfError> {
        match self.asynchronous.as_mut() {
            Some(driver) => driver.submit(sample, keyframe, &mut self.mft)?,
            None => out.extend(driver::sync_encode(
                &mut self.mft,
                Queued {
                    input: sample,
                    keyframe,
                },
            )?),
        }
        Ok(())
    }

    fn event(&mut self, event: Event, out: &mut Vec<Output>) -> Result<(), MfError> {
        diag::step(Step::Event, self.mft.outputs);
        if let Event::Failed(code) = event {
            return Err(MfError::Windows {
                context: "encoder event",
                code: code as u32,
                message: hresult_text(windows::core::HRESULT(code)),
            });
        }
        if let Some(driver) = self.asynchronous.as_mut() {
            let first = out.len();
            let result = driver.on_event(event, &mut self.mft, out);
            self.pending.restamp(&mut out[first..]);
            result?;
        }
        Ok(())
    }

    fn rates(&mut self, target_bps: u32, fps: f64) -> Result<(), MfError> {
        let settings = rate::rate_settings(target_bps, self.mft.settings.fps, fps);
        let Some(Value::U32(bitrate)) = settings.first().map(|setting| setting.value) else {
            return Ok(());
        };
        if !rate::worth_changing(self.applied_bitrate, bitrate) {
            return Ok(());
        }
        diag::step(Step::Rates, self.mft.inputs);
        apply_all(&self.mft.codec, &settings, &mut self.info.refused)?;
        tracing::debug!(target_bps, fps, bitrate, "voice: encoder transform rate");
        self.applied_bitrate = bitrate;
        Ok(())
    }

    fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        diag::step(Step::Close, self.mft.inputs);
        // SAFETY: ends streaming and shuts the transform down the way its activation object
        // wants (asynchronous transforms hold threads, and the event callback, until then).
        unsafe {
            let _ = self
                .mft
                .transform
                .ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self
                .mft
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            let _ = self.activate.ShutdownObject();
        }
        self.d3d = None;
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

/// Sets the transform's own NV12 input type, at `settings`' size and rate.
fn set_listed_input(
    transform: &IMFTransform,
    input_id: u32,
    settings: Settings,
) -> Result<(), MfError> {
    for index in 0..64 {
        // SAFETY: reads the transform's list until it ends.
        let Ok(media) = (unsafe { transform.GetInputAvailableType(input_id, index) }) else {
            break;
        };
        // SAFETY: plain attribute read.
        if unsafe { media.GetGUID(&MF_MT_SUBTYPE) }
            .is_ok_and(|subtype| subtype == MFVideoFormat_NV12)
        {
            fill_video_type(&media, settings)?;
            // SAFETY: a type the transform listed.
            return unsafe { transform.SetInputType(input_id, &media, 0) }
                .context("listed input type");
        }
    }
    Err(MfError::Settings(settings))
}

/// Forwards the transform's events to its thread, and asks for the next one.
#[implement(IMFAsyncCallback)]
struct EventCallback {
    generator: IMFMediaEventGenerator,
    /// `Sender` is not `Sync`; the callback runs on MediaFoundation's work queue threads.
    sink: Mutex<Sender<Command>>,
}

impl EventCallback {
    fn send(&self, command: Command) -> bool {
        self.sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(command)
            .is_ok()
    }
}

impl IMFAsyncCallback_Impl for EventCallback_Impl {
    fn GetParameters(&self, _flags: *mut u32, _queue: *mut u32) -> windows::core::Result<()> {
        // The defaults: a standard work queue.
        Err(E_NOTIMPL.into())
    }

    fn Invoke(&self, result: windows::core::Ref<IMFAsyncResult>) -> windows::core::Result<()> {
        // Called by MediaFoundation's work queue threads through `extern "system"`: a panic
        // must not unwind out of it (that aborts the process). It is reported to the encoder
        // thread as a failed event instead.
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.invoke(result))) {
            Ok(result) => result,
            Err(panic) => {
                eprintln!(
                    "flaxative-mf: the encoder's event callback panicked: {}",
                    panic_message(&*panic)
                );
                self.send(Command::Event(Event::Failed(E_UNEXPECTED_CODE)));
                Ok(())
            }
        }
    }
}

/// `E_UNEXPECTED`.
const E_UNEXPECTED_CODE: i32 = 0x8000_FFFF_u32 as i32;

impl EventCallback_Impl {
    fn invoke(&self, result: windows::core::Ref<IMFAsyncResult>) -> windows::core::Result<()> {
        let result = result.ok()?;
        // SAFETY: the result of this callback's own `BeginGetEvent`.
        let event = match unsafe { self.generator.EndGetEvent(result) } {
            Ok(event) => event,
            Err(error) if error.code() == MF_E_SHUTDOWN => return Ok(()),
            Err(error) => {
                self.send(Command::Event(Event::Failed(error.code().0)));
                return Ok(());
            }
        };
        // SAFETY: plain reads of the event.
        let (kind, status) = unsafe { (event.GetType(), event.GetStatus()) };
        let kind = kind.unwrap_or(0);
        let event = match status {
            Ok(status) if status.is_err() => Event::Failed(status.0),
            Err(error) => Event::Failed(error.code().0),
            Ok(_) if kind == METransformNeedInput.0 as u32 => Event::NeedInput,
            Ok(_) if kind == METransformHaveOutput.0 as u32 => Event::HaveOutput,
            Ok(_) if kind == METransformDrainComplete.0 as u32 => Event::DrainComplete,
            Ok(_) => Event::Other(kind),
        };
        let failed = matches!(event, Event::Failed(_));
        if self.send(Command::Event(event)) && !failed {
            let me: IMFAsyncCallback = self.to_interface();
            // SAFETY: re-arms the same generator with this callback.
            unsafe { self.generator.BeginGetEvent(&me, None) }?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_follow_table_a1() {
        let at = |width, height, fps| {
            level_idc(Settings {
                width,
                height,
                fps,
                bitrate_bps: 1,
            })
        };
        assert_eq!(at(1280, 720, 30), 31);
        assert_eq!(at(1920, 1080, 60), 42);
        assert_eq!(at(2560, 1440, 60), 51);
        assert_eq!(at(7680, 4320, 60), 0);
    }
}
