//! The GPUs of this machine and their hardware encoders, and the order a screen share tries
//! them in (#857). The rule is `flaxative_core::voice::gpu`'s ([`encoder_order`]); this module
//! finds what it decides on and hands the result to WebRTC's encoder factory
//! (`webrtc-sys`'s `set_hardware_encoder_order`).
//!
//! On Linux, each GPU is a DRM card (`/sys/class/drm/cardN`), named by its PCI ids and bus
//! address:
//!
//! - **kind**: discrete or integrated as the Vulkan driver reports it (wgpu's
//!   `DeviceType`, matched by PCI vendor and device id); unknown when no Vulkan adapter
//!   matches. Never guessed from the name.
//! - **display**: the card whose connectors have a monitor connected
//!   (`/sys/class/drm/cardN-*/status`); with monitors on several cards, the one the firmware
//!   booted on (`boot_vga`) among them; unknown otherwise. The compositor renders (and the
//!   screencast hands over) the display's frames on that GPU.
//! - **encoder**: NVENC on an NVIDIA card when this build has it and CUDA starts (CUDA's
//!   device 0; one NVIDIA GPU is assumed), else VAAPI on the card's render node when a VAAPI
//!   driver encodes H.264 there (the default driver, then the one of the card's kernel
//!   driver, so `LIBVA_DRIVER_NAME=nvidia` no longer hides an AMD or Intel encoder).
//!
//! On Windows with the `mf-encoder` feature (#229), each GPU is a DXGI adapter (software
//! adapters left out), named by its PCI ids and its rank among adapters of the same ids:
//!
//! - **kind**: discrete or integrated as wgpu's DirectX 12 adapter reports it (`DeviceType`,
//!   matched by PCI vendor and device id); unknown when none matches.
//! - **display**: the adapter that owns the output (monitor) being captured, as the capture
//!   reports it ([`set_captured_display`]); without one, the adapter of the primary monitor;
//!   unknown otherwise.
//! - **encoder**: `mft` when a hardware H.264 encoder transform of MediaFoundation belongs to
//!   the adapter (`MFT_ENUM_ADAPTER_LUID`; by vendor where the transform does not say and
//!   one adapter of that vendor exists). The share's own encoder thread walks the order
//!   (`rtc::pre_encoded`), each transform self-tested first (`crate::selftest`).
//!
//! On Windows nothing here scans: the GPUs are what `crate::hwenc`'s background discovery
//! found (empty until a share that may use hardware asked for it, #888); [`windows_kinds`]
//! and [`primary_output`] are its pieces.
//!
//! Other systems report no GPU, and WebRTC's encoder factory keeps its own order.
//!
//! `FLUXER_ENCODER_GPU=<id or render node>` picks a GPU the way the "Encoding GPU" setting
//! does, when the setting is "Automatic": a diagnostic for measurements.

#[cfg(not(all(windows, feature = "mf-encoder")))]
use std::sync::OnceLock;
use std::sync::{Mutex, PoisonError};

use flaxative_core::voice::{EncoderBackend, EncoderGpu, describe_order, encoder_order};

/// Picks a GPU like the setting does (diagnostic).
const OVERRIDE_ENV: &str = "FLUXER_ENCODER_GPU";

/// A GPU and what the encoder factory needs to address its encoder.
#[derive(Clone, Debug)]
pub(crate) struct LocalGpu {
    pub(crate) gpu: EncoderGpu,
    /// `/dev/dri/renderD129`, for VAAPI.
    pub(crate) render_node: Option<String>,
    /// Windows: the DXGI adapter's LUID, which its encoder transforms name.
    pub(crate) luid: Option<u64>,
    /// Windows: the outputs (GDI device names, `\\.\DISPLAY1`) the adapter drives.
    pub(crate) outputs: Vec<String>,
}

/// The output being captured, as the capture backend names it (Windows: the GDI device
/// name of its monitor).
static CAPTURED: Mutex<Option<String>> = Mutex::new(None);

/// The output the screen share captures (Windows: `\\.\DISPLAY1`), for the display GPU of
/// the next share's encoder order; `None` when not known. Set by the application when a
/// capture starts or switches; ignored where the GPUs are found otherwise (Linux).
pub fn set_captured_display(output: Option<String>) {
    *CAPTURED.lock().unwrap_or_else(PoisonError::into_inner) = output;
}

fn captured_display() -> Option<String> {
    CAPTURED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// `gpus` with their `display` flag for the output captured now: on Windows the adapter
/// that owns it (else the primary monitor's, from the scan); elsewhere as scanned.
pub(crate) fn with_captured_display(mut gpus: Vec<LocalGpu>) -> Vec<LocalGpu> {
    if let Some(captured) = captured_display()
        && let Some(index) = rules::display_by_output(&gpus, &captured)
    {
        for (i, local) in gpus.iter_mut().enumerate() {
            local.gpu.display = i == index;
        }
    }
    gpus
}

fn current_gpus() -> Vec<LocalGpu> {
    with_captured_display(local_gpus())
}

/// Windows: what the hardware encoders' discovery found, never waiting for it (#888).
#[cfg(all(windows, feature = "mf-encoder"))]
fn local_gpus() -> Vec<LocalGpu> {
    crate::hwenc::manager().gpus()
}

#[cfg(not(all(windows, feature = "mf-encoder")))]
fn local_gpus() -> Vec<LocalGpu> {
    scanned().to_vec()
}

#[cfg(not(all(windows, feature = "mf-encoder")))]
static GPUS: OnceLock<Vec<LocalGpu>> = OnceLock::new();

#[cfg(not(all(windows, feature = "mf-encoder")))]
fn scanned() -> &'static [LocalGpu] {
    GPUS.get_or_init(|| {
        let gpus = scan();
        for local in &gpus {
            tracing::info!(
                id = %local.gpu.id,
                name = %local.gpu.name,
                kind = local.gpu.kind.word(),
                display = local.gpu.display,
                encoder = local.gpu.encoder.as_deref().unwrap_or("none"),
                render_node = local.render_node.as_deref().unwrap_or(""),
                "voice: gpu found"
            );
        }
        gpus
    })
}

/// The GPUs and their hardware encoders: on Linux found once per process (blocking: Vulkan's
/// adapter list and the encoders' checks take a moment); on Windows those the background
/// discovery found so far (never blocks).
#[must_use]
pub fn encoder_gpus() -> Vec<EncoderGpu> {
    local_gpus().iter().map(|local| local.gpu.clone()).collect()
}

/// The diagnostic override: a GPU id, or the render node of one.
fn override_pick(gpus: &[LocalGpu]) -> Option<String> {
    let wanted = std::env::var(OVERRIDE_ENV).ok()?;
    let wanted = wanted.trim();
    gpus.iter()
        .find(|local| local.gpu.id == wanted || local.render_node.as_deref() == Some(wanted))
        .map(|local| local.gpu.id.clone())
}

/// The GPUs whose encoders a share tries, in order, for `picked` (the "Encoding GPU"
/// setting), and the line that says why. `None` when this machine reported no GPU: the
/// factory keeps its own order.
pub(crate) fn ordered(picked: Option<&str>) -> Option<(Vec<LocalGpu>, String)> {
    let gpus = current_gpus();
    if gpus.is_empty() {
        return None;
    }
    let from_env = picked.is_none().then(|| override_pick(&gpus)).flatten();
    let picked = picked.map(str::to_owned).or(from_env);
    let public: Vec<EncoderGpu> = gpus.iter().map(|local| local.gpu.clone()).collect();
    let order = encoder_order(&public, picked.as_deref());
    let line = describe_order(&public, &order);
    let steps = order
        .steps
        .iter()
        .map(|(index, _)| gpus[*index].clone())
        .collect();
    Some((steps, line))
}

/// The step of the encoder factory (`nvenc`, `vaapi:<node>`, `mft:<LUID>`) for a GPU.
fn factory_step(local: &LocalGpu) -> Option<String> {
    match local.gpu.encoder.as_deref()? {
        "nvenc" => Some("nvenc".to_owned()),
        "vaapi" => local
            .render_node
            .as_ref()
            .map(|node| format!("vaapi:{node}")),
        "mft" => local.luid.map(|luid| format!("mft:{luid:016x}")),
        _ => None,
    }
}

/// Before a share is published: tells the encoder factory the order of its hardware
/// encoders and logs it (once per share); returns the GPUs in that order (Windows: the
/// share's own encoder thread walks them). "Prefer software" needs none: nothing is
/// looked at, nothing is returned.
pub(crate) fn install_order(picked: Option<&str>, backend: EncoderBackend) -> Vec<LocalGpu> {
    if backend == EncoderBackend::PreferSoftware {
        return Vec::new();
    }
    let Some((gpus, line)) = ordered(picked) else {
        return Vec::new();
    };
    tracing::info!(
        picked = picked.unwrap_or("automatic"),
        encoder_path = ?backend,
        "voice: screen share encoder order {line}"
    );
    install(gpus.iter().filter_map(factory_step).collect());
    gpus
}

#[cfg(target_os = "linux")]
fn install(steps: Vec<String>) {
    webrtc_sys::hw_encoder_order::ffi::set_hardware_encoder_order(steps);
}

#[cfg(not(target_os = "linux"))]
fn install(_steps: Vec<String>) {}

#[cfg(target_os = "linux")]
fn scan() -> Vec<LocalGpu> {
    linux::scan()
}

#[cfg(not(any(target_os = "linux", all(windows, feature = "mf-encoder"))))]
fn scan() -> Vec<LocalGpu> {
    Vec::new()
}

#[cfg(all(windows, feature = "mf-encoder"))]
pub(crate) use windows::{primary_output, windows_kinds};

/// The Windows rules (#229), pure so that they are tested on every OS: which adapter drives
/// the captured output, which encoder transforms belong to which adapter, and the GPUs that
/// result. The DXGI, wgpu and MediaFoundation calls that feed them are in `windows` below
/// and `crate::mf_encoder`.
pub(crate) mod rules {
    #![cfg_attr(not(all(windows, feature = "mf-encoder")), allow(dead_code))]

    use flaxative_core::voice::{EncoderGpu, GpuKind};

    use super::LocalGpu;

    /// Microsoft's PCI vendor id: the Basic Render Driver (WARP), never an encoder.
    pub(crate) const MICROSOFT: u32 = 0x1414;

    /// A DXGI adapter as `IDXGIAdapter1::GetDesc1` and its outputs describe it.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct Adapter {
        pub(crate) luid: u64,
        pub(crate) vendor: u32,
        pub(crate) device: u32,
        /// `DXGI_ADAPTER_DESC1::Description`.
        pub(crate) name: String,
        /// `DXGI_ADAPTER_FLAG_SOFTWARE`.
        pub(crate) software: bool,
        /// Its outputs' GDI device names (`\\.\DISPLAY1`).
        pub(crate) outputs: Vec<String>,
    }

    /// A hardware H.264 encoder transform as its activation object describes it.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct Transform {
        /// `MFT_FRIENDLY_NAME_Attribute`: "NVIDIA H.264 Encoder MFT".
        pub(crate) name: String,
        /// `MFT_ENUM_HARDWARE_VENDOR_ID_Attribute`: `VEN_10DE`.
        pub(crate) vendor: Option<String>,
        /// `MFT_ENUM_ADAPTER_LUID`, when the transform was listed for one adapter.
        pub(crate) luid: Option<u64>,
    }

    /// The vendor id of a `VEN_xxxx` string.
    fn vendor_of(text: &str) -> Option<u32> {
        let hex = text.trim().strip_prefix("VEN_")?;
        u32::from_str_radix(hex.get(..4)?, 16).ok()
    }

    /// The transforms of `adapters[index]`: those listed for its LUID, and those that name
    /// no adapter but its vendor, when it is the only hardware adapter of that vendor.
    pub(crate) fn transforms_of(
        adapters: &[Adapter],
        index: usize,
        transforms: &[Transform],
    ) -> Vec<Transform> {
        let adapter = &adapters[index];
        let alone = adapters
            .iter()
            .filter(|other| !other.software && other.vendor == adapter.vendor)
            .count()
            == 1;
        transforms
            .iter()
            .filter(|transform| match transform.luid {
                Some(luid) => luid == adapter.luid,
                None => {
                    alone && transform.vendor.as_deref().and_then(vendor_of) == Some(adapter.vendor)
                }
            })
            .cloned()
            .collect()
    }

    /// The adapter that drives `output` (a GDI device name, compared without case).
    pub(crate) fn adapter_of_output(adapters: &[Adapter], output: &str) -> Option<usize> {
        adapters.iter().position(|adapter| {
            adapter
                .outputs
                .iter()
                .any(|name| name.eq_ignore_ascii_case(output))
        })
    }

    /// The display adapter: the one that drives the captured output, else the primary
    /// monitor's, else the only one with outputs.
    pub(crate) fn display_adapter(
        adapters: &[Adapter],
        captured: Option<&str>,
        primary: Option<&str>,
    ) -> Option<usize> {
        captured
            .and_then(|output| adapter_of_output(adapters, output))
            .or_else(|| primary.and_then(|output| adapter_of_output(adapters, output)))
            .or_else(|| {
                let with_outputs: Vec<usize> = (0..adapters.len())
                    .filter(|&i| !adapters[i].outputs.is_empty())
                    .collect();
                match with_outputs.as_slice() {
                    [only] => Some(*only),
                    _ => None,
                }
            })
    }

    /// The GPUs of `adapters` (software adapters left out) with their kinds (`kinds`: PCI
    /// vendor, device and wgpu's kind), the display adapter and their encoder transforms.
    /// Ids are `vendor:device@dxgiN`, N counting adapters of the same ids, which DXGI lists
    /// in the same order from run to run.
    pub(crate) fn gpus(
        adapters: &[Adapter],
        kinds: &[(u32, u32, GpuKind)],
        display: Option<usize>,
        transforms: &[Transform],
    ) -> Vec<(LocalGpu, Vec<Transform>)> {
        let mut out = Vec::new();
        for (index, adapter) in adapters.iter().enumerate() {
            if adapter.software || adapter.vendor == MICROSOFT {
                continue;
            }
            let rank = adapters[..index]
                .iter()
                .filter(|other| other.vendor == adapter.vendor && other.device == adapter.device)
                .count();
            let kind = kinds
                .iter()
                .find(|(vendor, device, _)| *vendor == adapter.vendor && *device == adapter.device)
                .map_or(GpuKind::Unknown, |(.., kind)| *kind);
            let own = transforms_of(adapters, index, transforms);
            out.push((
                LocalGpu {
                    gpu: EncoderGpu {
                        id: format!("{:04x}:{:04x}@dxgi{rank}", adapter.vendor, adapter.device),
                        name: adapter.name.trim().to_owned(),
                        kind,
                        display: display == Some(index),
                        encoder: (!own.is_empty()).then(|| "mft".to_owned()),
                    },
                    render_node: None,
                    luid: Some(adapter.luid),
                    outputs: adapter.outputs.clone(),
                },
                own,
            ));
        }
        out
    }

    /// The GPU that drives `output`, among GPUs already scanned.
    pub(crate) fn display_by_output(gpus: &[LocalGpu], output: &str) -> Option<usize> {
        gpus.iter().position(|local| {
            local
                .outputs
                .iter()
                .any(|name| name.eq_ignore_ascii_case(output))
        })
    }

    #[cfg(test)]
    mod tests {
        use flaxative_core::voice::{GpuKind, describe_order, encoder_order};

        use super::*;

        const NVIDIA: u32 = 0x10de;
        const AMD: u32 = 0x1002;
        const INTEL: u32 = 0x8086;

        fn adapter(luid: u64, vendor: u32, name: &str, outputs: &[&str]) -> Adapter {
            Adapter {
                luid,
                vendor,
                device: 0x1000 + luid as u32,
                name: name.to_owned(),
                software: false,
                outputs: outputs.iter().map(|o| (*o).to_owned()).collect(),
            }
        }

        fn transform(name: &str, vendor: u32, luid: Option<u64>) -> Transform {
            Transform {
                name: name.to_owned(),
                vendor: Some(format!("VEN_{vendor:04X}")),
                luid,
            }
        }

        fn warp() -> Adapter {
            Adapter {
                luid: 99,
                vendor: MICROSOFT,
                device: 0x8c,
                name: "Microsoft Basic Render Driver".to_owned(),
                software: true,
                outputs: Vec::new(),
            }
        }

        /// The order of `gpus` as `flaxative_core`'s rule makes it: encoder names.
        fn order(gpus: &[(LocalGpu, Vec<Transform>)], picked: Option<&str>) -> Vec<String> {
            let public: Vec<_> = gpus.iter().map(|(local, _)| local.gpu.clone()).collect();
            encoder_order(&public, picked)
                .steps
                .iter()
                .map(|(index, _)| gpus[*index].1[0].name.clone())
                .collect()
        }

        /// A desktop: monitors on the discrete NVIDIA card, an AMD iGPU with an encoder too,
        /// WARP listed last.
        #[test]
        fn desktop_with_monitors_on_the_discrete_gpu() {
            let adapters = [
                adapter(
                    1,
                    NVIDIA,
                    "NVIDIA GeForce RTX 4070",
                    &["\\\\.\\DISPLAY1", "\\\\.\\DISPLAY2"],
                ),
                adapter(2, AMD, "AMD Radeon(TM) Graphics", &[]),
                warp(),
            ];
            let transforms = [
                transform("NVIDIA H.264 Encoder MFT", NVIDIA, Some(1)),
                transform("AMDh264Encoder", AMD, Some(2)),
            ];
            let kinds = [
                (NVIDIA, 0x1001, GpuKind::Discrete),
                (AMD, 0x1002, GpuKind::Integrated),
            ];
            let display =
                display_adapter(&adapters, Some("\\\\.\\DISPLAY2"), Some("\\\\.\\DISPLAY1"));
            assert_eq!(display, Some(0));
            let gpus = gpus(&adapters, &kinds, display, &transforms);
            assert_eq!(gpus.len(), 2, "WARP is not a GPU here");
            assert_eq!(gpus[0].0.gpu.id, "10de:1001@dxgi0");
            assert_eq!(gpus[0].0.gpu.encoder.as_deref(), Some("mft"));
            assert!(gpus[0].0.gpu.display);
            assert_eq!(gpus[0].0.luid, Some(1));
            assert_eq!(
                order(&gpus, None),
                ["NVIDIA H.264 Encoder MFT", "AMDh264Encoder"]
            );
            // The "Encoding GPU" setting: the AMD one alone.
            assert_eq!(order(&gpus, Some("1002:1002@dxgi0")), ["AMDh264Encoder"]);
            // The same line as on Linux.
            let public: Vec<_> = gpus.iter().map(|(local, _)| local.gpu.clone()).collect();
            let line = describe_order(&public, &encoder_order(&public, None));
            assert!(
                line.contains(
                    "order=[mft on NVIDIA GeForce RTX 4070 (display GPU) > mft on AMD Radeon(TM) \
                     Graphics (other GPU, integrated) > software (last resort)]"
                ),
                "{line}"
            );
        }

        /// A hybrid laptop: the panel on the Intel iGPU, the NVIDIA dGPU renders offscreen
        /// (no outputs). The captured screen decides: the iGPU first.
        #[test]
        fn hybrid_laptop_captures_on_the_integrated_gpu() {
            let adapters = [
                adapter(
                    5,
                    INTEL,
                    "Intel(R) Iris(R) Xe Graphics",
                    &["\\\\.\\DISPLAY1"],
                ),
                adapter(6, NVIDIA, "NVIDIA GeForce RTX 3050 Laptop GPU", &[]),
            ];
            let transforms = [
                transform("NVIDIA H.264 Encoder MFT", NVIDIA, Some(6)),
                transform("Intel® Quick Sync Video H.264 Encoder MFT", INTEL, Some(5)),
            ];
            let kinds = [
                (INTEL, 0x1005, GpuKind::Integrated),
                (NVIDIA, 0x1006, GpuKind::Discrete),
            ];
            let display = display_adapter(&adapters, Some("\\\\.\\display1"), None);
            assert_eq!(display, Some(0), "names compare without case");
            let gpus = gpus(&adapters, &kinds, display, &transforms);
            assert_eq!(
                order(&gpus, None),
                [
                    "Intel® Quick Sync Video H.264 Encoder MFT",
                    "NVIDIA H.264 Encoder MFT"
                ]
            );
        }

        /// Monitors on two GPUs: the captured one's GPU first, whichever it is.
        #[test]
        fn the_captured_monitor_picks_the_display_gpu() {
            let adapters = [
                adapter(1, NVIDIA, "A", &["\\\\.\\DISPLAY1"]),
                adapter(2, AMD, "B", &["\\\\.\\DISPLAY2"]),
            ];
            assert_eq!(
                display_adapter(&adapters, Some("\\\\.\\DISPLAY2"), Some("\\\\.\\DISPLAY1")),
                Some(1)
            );
            // Capture unknown (a window on no monitor, the system picker): the primary.
            assert_eq!(
                display_adapter(&adapters, None, Some("\\\\.\\DISPLAY1")),
                Some(0)
            );
            assert_eq!(
                display_adapter(&adapters, Some("\\\\.\\DISPLAY9"), Some("\\\\.\\DISPLAY1")),
                Some(0)
            );
            // Nothing known and two adapters with outputs: unknown, discrete first.
            assert_eq!(display_adapter(&adapters, None, None), None);
            let kinds = [
                (NVIDIA, 0x1001, GpuKind::Integrated),
                (AMD, 0x1002, GpuKind::Discrete),
            ];
            let transforms = [
                transform("N", NVIDIA, Some(1)),
                transform("A", AMD, Some(2)),
            ];
            assert_eq!(
                order(&gpus(&adapters, &kinds, None, &transforms), None),
                ["A", "N"]
            );
        }

        /// Transforms that name no adapter (`MFTEnumEx` without `MFTEnum2`, older systems):
        /// matched by vendor when one adapter of that vendor exists, else not at all.
        #[test]
        fn transforms_without_an_adapter_match_by_vendor_when_unambiguous() {
            let adapters = [
                adapter(1, NVIDIA, "A", &["\\\\.\\DISPLAY1"]),
                adapter(2, AMD, "B", &[]),
                adapter(3, AMD, "C", &[]),
            ];
            let transforms = [
                transform("NVIDIA H.264 Encoder MFT", NVIDIA, None),
                transform("AMDh264Encoder", AMD, None),
            ];
            assert_eq!(transforms_of(&adapters, 0, &transforms).len(), 1);
            assert!(transforms_of(&adapters, 1, &transforms).is_empty());
            assert!(transforms_of(&adapters, 2, &transforms).is_empty());
            // A transform of another adapter's LUID never counts.
            let other = [transform("NVIDIA H.264 Encoder MFT", NVIDIA, Some(7))];
            assert!(transforms_of(&adapters, 0, &other).is_empty());
        }

        /// Two identical cards get distinct, stable ids; a GPU without a transform has no
        /// encoder and is not in the order; none at all: software only.
        #[test]
        fn ids_and_gpus_without_encoders() {
            let mut first = adapter(1, NVIDIA, "Same", &["\\\\.\\DISPLAY1"]);
            let mut second = adapter(2, NVIDIA, "Same", &[]);
            first.device = 0x2484;
            second.device = 0x2484;
            let adapters = [first, second];
            let transforms = [transform("NVIDIA H.264 Encoder MFT", NVIDIA, Some(2))];
            let gpus = gpus(&adapters, &[], Some(0), &transforms);
            assert_eq!(gpus[0].0.gpu.id, "10de:2484@dxgi0");
            assert_eq!(gpus[1].0.gpu.id, "10de:2484@dxgi1");
            assert_eq!(gpus[0].0.gpu.encoder, None);
            assert_eq!(gpus[1].0.gpu.kind, GpuKind::Unknown);
            assert_eq!(order(&gpus, None), ["NVIDIA H.264 Encoder MFT"]);
            assert!(order(&super::gpus(&adapters, &[], Some(0), &[]), None).is_empty());
        }

        /// The display flag follows the captured output (`super::super::current_gpus`).
        #[test]
        fn display_by_output_of_scanned_gpus() {
            let adapters = [
                adapter(1, NVIDIA, "A", &["\\\\.\\DISPLAY1"]),
                adapter(2, AMD, "B", &["\\\\.\\DISPLAY2"]),
            ];
            let gpus: Vec<LocalGpu> = gpus(&adapters, &[], Some(0), &[])
                .into_iter()
                .map(|(local, _)| local)
                .collect();
            assert_eq!(display_by_output(&gpus, "\\\\.\\DISPLAY2"), Some(1));
            assert_eq!(display_by_output(&gpus, "\\\\.\\DISPLAY3"), None);
        }
    }
}

/// The primary monitor and wgpu's kinds of the GPUs (Windows), for the discovery of
/// `crate::hwenc` (the adapters and transforms come from `flaxative_mf`).
#[cfg(all(windows, feature = "mf-encoder"))]
mod windows {
    use flaxative_core::voice::GpuKind;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MONITORINFOEXW, MonitorFromPoint,
    };

    /// A NUL-terminated UTF-16 buffer as text.
    fn text(wide: &[u16]) -> String {
        let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
        String::from_utf16_lossy(&wide[..end])
    }

    /// The GDI device name of the primary monitor.
    pub(crate) fn primary_output() -> Option<String> {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: the monitor handle comes from the system; `info` is as large as `cbSize`
        // says, and `MONITORINFOEXW` starts with the `MONITORINFO` the call fills.
        let ok = unsafe {
            let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>())
        };
        ok.as_bool().then(|| text(&info.szDevice))
    }

    /// DirectX 12's view of the GPUs: PCI vendor and device id, kind. Blocking (an instance
    /// and its adapters): only on the discovery thread.
    pub(crate) fn windows_kinds() -> Vec<(u32, u32, GpuKind)> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            ..wgpu::InstanceDescriptor::default()
        });
        instance
            .enumerate_adapters(wgpu::Backends::DX12)
            .into_iter()
            .map(|adapter| {
                let info = adapter.get_info();
                let kind = match info.device_type {
                    wgpu::DeviceType::DiscreteGpu => GpuKind::Discrete,
                    wgpu::DeviceType::IntegratedGpu => GpuKind::Integrated,
                    _ => GpuKind::Unknown,
                };
                (info.vendor, info.device, kind)
            })
            .collect()
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::path::{Path, PathBuf};

    use flaxative_core::voice::{EncoderGpu, GpuKind};

    use super::LocalGpu;

    const DRM: &str = "/sys/class/drm";
    const NVIDIA: u32 = 0x10de;

    /// A DRM card as sysfs describes it.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(super) struct Card {
        pub(super) vendor: u32,
        pub(super) device: u32,
        /// PCI bus address (`0000:01:00.0`).
        pub(super) address: String,
        pub(super) boot_vga: bool,
        /// A connector of this card has a monitor.
        pub(super) connected: bool,
        pub(super) render_node: Option<String>,
    }

    fn hex(path: &Path) -> Option<u32> {
        let text = fs::read_to_string(path).ok()?;
        u32::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok()
    }

    fn pci_address(device: &Path) -> Option<String> {
        fs::canonicalize(device)
            .ok()?
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
    }

    /// The cards of `/sys/class/drm` (`root` in tests).
    pub(super) fn cards(root: &Path) -> Vec<Card> {
        let Ok(entries) = fs::read_dir(root) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        let render_nodes: Vec<(String, String)> = names
            .iter()
            .filter(|name| name.starts_with("renderD"))
            .filter_map(|name| {
                let address = pci_address(&root.join(name).join("device"))?;
                Some((address, format!("/dev/dri/{name}")))
            })
            .collect();
        names
            .iter()
            .filter(|name| {
                name.strip_prefix("card").is_some_and(|rest| {
                    !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
                })
            })
            .filter_map(|name| {
                let device: PathBuf = root.join(name).join("device");
                let address = pci_address(&device)?;
                let connector_prefix = format!("{name}-");
                let connected = names
                    .iter()
                    .filter(|other| other.starts_with(&connector_prefix))
                    .any(|connector| {
                        fs::read_to_string(root.join(connector).join("status"))
                            .is_ok_and(|status| status.trim() == "connected")
                    });
                Some(Card {
                    vendor: hex(&device.join("vendor"))?,
                    device: hex(&device.join("device"))?,
                    boot_vga: fs::read_to_string(device.join("boot_vga"))
                        .is_ok_and(|value| value.trim() == "1"),
                    connected,
                    render_node: render_nodes
                        .iter()
                        .find(|(node_address, _)| *node_address == address)
                        .map(|(_, node)| node.clone()),
                    address,
                })
            })
            .collect()
    }

    /// The index of the card the display is bound to: the only one with a monitor, or the
    /// boot GPU among several; `None` when that does not say.
    pub(super) fn display_card(cards: &[Card]) -> Option<usize> {
        let connected: Vec<usize> = (0..cards.len()).filter(|&i| cards[i].connected).collect();
        match connected.as_slice() {
            [only] => Some(*only),
            [] => None,
            several => several.iter().copied().find(|&i| cards[i].boot_vga),
        }
    }

    /// Vulkan's view of the GPUs: PCI vendor and device id, name, kind.
    fn vulkan_adapters() -> Vec<(u32, u32, String, GpuKind)> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::default()
        });
        instance
            .enumerate_adapters(wgpu::Backends::VULKAN)
            .into_iter()
            .map(|adapter| {
                let info = adapter.get_info();
                let kind = match info.device_type {
                    wgpu::DeviceType::DiscreteGpu => GpuKind::Discrete,
                    wgpu::DeviceType::IntegratedGpu => GpuKind::Integrated,
                    _ => GpuKind::Unknown,
                };
                (info.vendor, info.device, info.name, kind)
            })
            .collect()
    }

    pub(super) fn scan() -> Vec<LocalGpu> {
        let cards = cards(Path::new(DRM));
        if cards.is_empty() {
            return Vec::new();
        }
        let display = display_card(&cards);
        let adapters = vulkan_adapters();
        let nvenc = cards.iter().any(|card| card.vendor == NVIDIA)
            && webrtc_sys::hw_encoder_order::ffi::nvenc_encoder_available();
        cards
            .iter()
            .enumerate()
            .map(|(index, card)| {
                let adapter = adapters
                    .iter()
                    .find(|(vendor, device, ..)| *vendor == card.vendor && *device == card.device);
                let encoder = if card.vendor == NVIDIA && nvenc {
                    Some("nvenc".to_owned())
                } else {
                    card.render_node.as_deref().and_then(|node| {
                        let driver =
                            webrtc_sys::hw_encoder_order::ffi::vaapi_h264_encoder_driver(node);
                        (!driver.is_empty()).then(|| "vaapi".to_owned())
                    })
                };
                LocalGpu {
                    luid: None,
                    outputs: Vec::new(),
                    gpu: EncoderGpu {
                        id: format!("{:04x}:{:04x}@{}", card.vendor, card.device, card.address),
                        name: adapter.map_or_else(
                            || format!("GPU {:04x}:{:04x}", card.vendor, card.device),
                            |(_, _, name, _)| name.clone(),
                        ),
                        kind: adapter.map_or(GpuKind::Unknown, |(.., kind)| *kind),
                        display: display == Some(index),
                        encoder,
                    },
                    render_node: card.render_node.clone(),
                }
            })
            .collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn card(connected: bool, boot_vga: bool) -> Card {
            Card {
                vendor: 0x1002,
                device: 0x13c0,
                address: "0000:13:00.0".to_owned(),
                boot_vga,
                connected,
                render_node: None,
            }
        }

        #[test]
        fn the_display_card_has_the_monitors() {
            // This machine: monitors on the NVIDIA card (boot VGA), none on the iGPU.
            assert_eq!(
                display_card(&[card(false, false), card(true, true)]),
                Some(1)
            );
            // A hybrid laptop's panel on the iGPU, nothing on the dGPU.
            assert_eq!(
                display_card(&[card(true, true), card(false, false)]),
                Some(0)
            );
            // Monitors on both: the boot GPU among them.
            assert_eq!(
                display_card(&[card(true, false), card(true, true)]),
                Some(1)
            );
            // Monitors on both, neither the boot GPU, or no monitor at all: unknown.
            assert_eq!(display_card(&[card(true, false), card(true, false)]), None);
            assert_eq!(display_card(&[card(false, true), card(false, false)]), None);
        }

        /// The DRM tree of sysfs, faked: two cards, their connectors and render nodes.
        #[test]
        fn cards_are_read_from_sysfs() {
            let root = std::env::temp_dir().join(format!("fluxer-drm-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let pci = root.join("pci");
            for (address, vendor, device, boot) in [
                ("0000:01:00.0", "0x10de", "0x2b85", "1"),
                ("0000:13:00.0", "0x1002", "0x13c0", "0"),
            ] {
                let dir = pci.join(address);
                fs::create_dir_all(&dir).unwrap();
                fs::write(dir.join("vendor"), format!("{vendor}\n")).unwrap();
                fs::write(dir.join("device"), format!("{device}\n")).unwrap();
                fs::write(dir.join("boot_vga"), format!("{boot}\n")).unwrap();
            }
            let drm = root.join("drm");
            for (name, address) in [
                ("card1", "0000:01:00.0"),
                ("renderD128", "0000:01:00.0"),
                ("card0", "0000:13:00.0"),
                ("renderD129", "0000:13:00.0"),
            ] {
                fs::create_dir_all(drm.join(name)).unwrap();
                std::os::unix::fs::symlink(pci.join(address), drm.join(name).join("device"))
                    .unwrap();
            }
            for (connector, status) in [
                ("card1-DP-2", "connected"),
                ("card1-HDMI-A-1", "disconnected"),
                ("card0-DP-4", "disconnected"),
            ] {
                fs::create_dir_all(drm.join(connector)).unwrap();
                fs::write(drm.join(connector).join("status"), format!("{status}\n")).unwrap();
            }
            let cards = cards(&drm);
            let _ = fs::remove_dir_all(&root);
            assert_eq!(
                cards,
                [
                    Card {
                        vendor: 0x1002,
                        device: 0x13c0,
                        address: "0000:13:00.0".to_owned(),
                        boot_vga: false,
                        connected: false,
                        render_node: Some("/dev/dri/renderD129".to_owned()),
                    },
                    Card {
                        vendor: 0x10de,
                        device: 0x2b85,
                        address: "0000:01:00.0".to_owned(),
                        boot_vga: true,
                        connected: true,
                        render_node: Some("/dev/dri/renderD128".to_owned()),
                    },
                ]
            );
            assert_eq!(display_card(&cards), Some(1));
        }
    }
}
