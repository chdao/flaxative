//! MediaFoundation H.264 encoder transforms for the screen share (#229, #888).
//!
//! - [`rate`]: what the transform is told (rate control, low latency, GOP, keyframes) and the
//!   rate arithmetic behind it, pure.
//! - [`driver`]: how a transform is driven, pure: the asynchronous model of hardware
//!   transforms (`METransformNeedInput` / `METransformHaveOutput`) and the synchronous one,
//!   over a [`driver::Transform`] that the tests fake.
//! - [`Encoder`], [`adapters`], [`transforms`], [`windows_build`]: the Windows implementation.
//!   Each encoder runs on a thread of its own, which owns COM, `MFStartup` and the
//!   transform; every call that waits on it is bounded. Elsewhere these find nothing and
//!   [`Encoder::open`] fails with [`MfError::Unsupported`].
//!
//! Nothing here runs unless it is called: no enumeration at load, no global start-up.

use std::time::Duration;

pub mod diag;
pub mod driver;
pub mod rate;

#[cfg(windows)]
mod win;

/// What an encoder is opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Even.
    pub width: u32,
    /// Even.
    pub height: u32,
    /// The frame rate the transform is configured with; it never changes while it runs (see
    /// [`rate::encoder_bitrate`]).
    pub fps: u32,
    /// The target bitrate, bit/s.
    pub bitrate_bps: u32,
}

impl Settings {
    /// Whether a transform can be opened for these settings.
    #[must_use]
    pub fn valid(&self) -> bool {
        self.width >= 2
            && self.height >= 2
            && self.width.is_multiple_of(2)
            && self.height.is_multiple_of(2)
            && self.fps > 0
            && self.bitrate_bps > 0
    }
}

/// One output sample of the transform: H.264 as it came out (Annex B or length-prefixed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    pub data: Vec<u8>,
    /// `MFSampleExtension_CleanPoint`.
    pub clean_point: bool,
    /// The sample time, 100 ns units (the input's).
    pub time_hns: i64,
    /// At a clean point: the output type's sequence header (SPS, PPS) as the transform
    /// reports it, for a keyframe that comes without them; empty otherwise.
    pub header: Vec<u8>,
}

/// A DXGI adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    pub luid: u64,
    pub vendor: u32,
    pub device: u32,
    /// `DXGI_ADAPTER_DESC1::Description`.
    pub name: String,
    /// `DXGI_ADAPTER_FLAG_SOFTWARE`.
    pub software: bool,
    /// Its outputs' GDI device names (`\\.\DISPLAY1`).
    pub outputs: Vec<String>,
    /// The user-mode driver version (`31.0.15.5222`), when DXGI reports it.
    pub driver_version: Option<String>,
    /// `DedicatedVideoMemory`, bytes.
    pub dedicated_memory: u64,
}

/// An H.264 encoder transform as its activation object describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransformInfo {
    /// `MFT_FRIENDLY_NAME_Attribute`: "NVIDIA H.264 Encoder MFT".
    pub name: String,
    /// `MFT_ENUM_HARDWARE_VENDOR_ID_Attribute`: `VEN_10DE`.
    pub vendor: Option<String>,
    /// The adapter it was listed for (`MFTEnum2` with `MFT_ENUM_ADAPTER_LUID`).
    pub luid: Option<u64>,
    /// `MFT_ENUM_FLAG_HARDWARE` in its flags.
    pub hardware: bool,
    /// `MFT_ENUM_FLAG_ASYNCMFT` in its flags (hardware transforms always are).
    pub asynchronous: bool,
}

/// Which transform to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncoderSpec {
    /// The adapter to list it for; `None`: of any adapter (or a software transform).
    pub luid: Option<u64>,
    /// Its friendly name, as [`transforms`] lists it.
    pub name: String,
    /// A hardware transform (else a synchronous software one, as on the CI runner).
    pub hardware: bool,
}

/// How the transform was opened, for the log and the diagnostic.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenInfo {
    pub name: String,
    /// Driven by its events (`MF_TRANSFORM_ASYNC`).
    pub asynchronous: bool,
    /// It took the D3D11 device manager (`MF_SA_D3D11_AWARE`): input is NV12 textures;
    /// otherwise NV12 in system memory.
    pub d3d11: bool,
    /// Optional properties it refused (see [`rate::Setting::required`]).
    pub refused: Vec<&'static str>,
    /// The output type it settled on.
    pub output_type: String,
    pub input_type: String,
    pub open_ms: u64,
}

/// Bounds of the waits on the encoder's thread.
pub mod bounds {
    use std::time::Duration;
    /// Opening: enumeration, activation, the D3D11 device, types, start of stream.
    pub const OPEN: Duration = Duration::from_secs(5);
    /// Closing: end of stream, `Shutdown`, `MFShutdown`. Past it the thread is left to end on
    /// its own (it owns nothing anybody waits for).
    pub const CLOSE: Duration = Duration::from_secs(2);
}

/// What went wrong.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MfError {
    #[error("MediaFoundation encoders exist on Windows only")]
    Unsupported,
    #[error("no encoder transform called {0:?}")]
    NotFound(String),
    #[error("unusable settings {0:?}")]
    Settings(Settings),
    #[error("{context}: {message} (0x{code:08x})")]
    Windows {
        context: &'static str,
        code: u32,
        message: String,
    },
    #[error("a required setting was refused: {0}")]
    Refused(&'static str),
    #[error("the encoder thread did not answer within {after:?} while {what}")]
    Stuck { what: &'static str, after: Duration },
    #[error("the encoder thread is gone")]
    Closed,
    #[error("the encoder thread panicked: {0}")]
    Panicked(String),
}

impl From<driver::Fault> for MfError {
    fn from(fault: driver::Fault) -> Self {
        MfError::Windows {
            context: fault.context,
            code: fault.code as u32,
            message: String::new(),
        }
    }
}

/// The DXGI adapters, in DXGI's order (fast: no device is created). Empty off Windows.
#[must_use]
pub fn adapters() -> Vec<Adapter> {
    #[cfg(windows)]
    {
        win::enumerate::adapters()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// The H.264 encoder transforms: the hardware ones of each adapter of `luids` (`MFTEnum2`),
/// or of any adapter where that lists none (`MFTEnumEx`), then, with `software`, the
/// synchronous software ones. Loads the transforms' DLLs: call it off the UI thread. Empty off
/// Windows.
#[must_use]
pub fn transforms(luids: &[u64], software: bool) -> Vec<TransformInfo> {
    #[cfg(windows)]
    {
        win::enumerate::transforms(luids, software)
    }
    #[cfg(not(windows))]
    {
        let _ = (luids, software);
        Vec::new()
    }
}

/// The Windows build, `10.0.22631.4460 (23H2)`; `None` off Windows.
#[must_use]
pub fn windows_build() -> Option<String> {
    #[cfg(windows)]
    {
        win::system::build()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// One open encoder transform, on its own thread.
pub struct Encoder {
    #[cfg(windows)]
    inner: win::encoder::Handle,
    #[cfg(not(windows))]
    _never: std::convert::Infallible,
}

impl std::fmt::Debug for Encoder {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Encoder").finish_non_exhaustive()
    }
}

impl Encoder {
    /// Opens `spec` for `settings` on a new thread; waits at most [`bounds::OPEN`].
    pub fn open(spec: &EncoderSpec, settings: Settings) -> Result<Self, MfError> {
        if !settings.valid() {
            return Err(MfError::Settings(settings));
        }
        #[cfg(windows)]
        {
            win::encoder::Handle::open(spec, settings).map(|inner| Self { inner })
        }
        #[cfg(not(windows))]
        {
            let _ = spec;
            Err(MfError::Unsupported)
        }
    }

    /// How it was opened.
    #[must_use]
    pub fn info(&self) -> &OpenInfo {
        #[cfg(windows)]
        {
            self.inner.info()
        }
        #[cfg(not(windows))]
        {
            match self._never {}
        }
    }

    /// Hands one NV12 frame (`width * height * 3 / 2` bytes, no padding) at `time_hns` to the
    /// transform (an IDR if `keyframe`), then returns what came out: waits up to `wait` for the
    /// first output, takes the rest that is ready. An error of the transform comes back here.
    pub fn encode(
        &mut self,
        nv12: Vec<u8>,
        time_hns: i64,
        keyframe: bool,
        wait: Duration,
    ) -> Result<Vec<Output>, MfError> {
        #[cfg(windows)]
        {
            self.inner.encode(nv12, time_hns, keyframe, wait)
        }
        #[cfg(not(windows))]
        {
            let _ = (nv12, time_hns, keyframe, wait);
            match self._never {}
        }
    }

    /// Everything that comes out within `wait` without giving a frame (draining at the end).
    pub fn collect(&mut self, wait: Duration) -> Result<Vec<Output>, MfError> {
        #[cfg(windows)]
        {
            self.inner.collect(wait)
        }
        #[cfg(not(windows))]
        {
            let _ = wait;
            match self._never {}
        }
    }

    /// WebRTC's new target bitrate (bit/s) and frame rate: applied from the next frame, as
    /// [`rate::encoder_bitrate`] says.
    pub fn set_rates(&mut self, target_bps: u32, fps: f64) -> Result<(), MfError> {
        #[cfg(windows)]
        {
            self.inner.set_rates(target_bps, fps)
        }
        #[cfg(not(windows))]
        {
            let _ = (target_bps, fps);
            match self._never {}
        }
    }
}
