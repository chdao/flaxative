//! The GPUs a screen share can be encoded on, and the order their hardware encoders are tried
//! in (#857). Pure: `flaxative-voice` finds the GPUs (DRM, wgpu, the encoders), this module
//! decides.
//!
//! The order of "Automatic" (and "Prefer hardware"):
//!
//! 1. the encoder of the GPU the display is bound to (the GPU the captured frames come
//!    from), whatever its type;
//! 2. then the other GPUs' encoders: discrete, then of unknown type, then integrated;
//! 3. the software encoder last, always (WebRTC's encoder selector walks the list when an
//!    encoder cannot start or breaks mid-share, then takes software).
//!
//! When the display GPU is not known, the order is the same without step 1. A GPU picked in
//! the "Encoding GPU" setting ([`EncoderGpu::id`]) is tried alone, then software; a picked GPU
//! that is not (or no longer) there is "Automatic".

use flaxative_i18n::{msg, t, tf};

/// What kind of GPU, as the graphics driver reports it (Vulkan's `VkPhysicalDeviceType`
/// through wgpu, DXGI on Windows).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GpuKind {
    Discrete,
    Integrated,
    /// No driver said: never guessed from the name.
    Unknown,
}

impl GpuKind {
    /// The word the logs and the settings use, in English (the settings translate it,
    /// [`EncoderGpu::label`]).
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Discrete => msg!("discrete"),
            Self::Integrated => msg!("integrated"),
            Self::Unknown => msg!("unknown type"),
        }
    }

    /// The rank after the display GPU: discrete, unknown, integrated.
    const fn rank(self) -> u8 {
        match self {
            Self::Discrete => 0,
            Self::Unknown => 1,
            Self::Integrated => 2,
        }
    }
}

/// A GPU of this machine and whether it can encode a screen share.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EncoderGpu {
    /// Stable across runs: PCI `vendor:device@bus address` (`10de:2b85@0000:01:00.0`). What
    /// the setting stores.
    pub id: String,
    /// The driver's name for it (`NVIDIA GeForce RTX 5090`).
    pub name: String,
    pub kind: GpuKind,
    /// The display the session shows (and captures) is driven by this GPU.
    pub display: bool,
    /// Its hardware encoder, when it has one this build can use (`nvenc`, `vaapi`).
    pub encoder: Option<String>,
}

impl EncoderGpu {
    /// Its entry in the "Encoding GPU" setting: `NVIDIA GeForce RTX 5090 (discrete, display)`.
    #[must_use]
    pub fn label(&self) -> String {
        let kind = t(self.kind.word());
        if self.display {
            tf!("{name} ({kind}, display)", name = self.name, kind = kind)
        } else {
            tf!("{name} ({kind})", name = self.name, kind = kind)
        }
    }
}

/// Why a GPU's encoder has its place in the order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OrderRule {
    /// Picked in the "Encoding GPU" setting.
    Picked,
    /// The display is bound to it.
    Display,
    /// Another GPU, by its kind.
    Other(GpuKind),
}

/// The hardware encoders of a share, in the order they are tried; the software encoder
/// comes after the last one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EncoderOrder {
    /// Indices into the GPU list, with the rule that placed each.
    pub steps: Vec<(usize, OrderRule)>,
    /// Some GPU is known to drive the display.
    pub display_known: bool,
    /// A GPU was picked but is not there (or cannot encode): the order is "Automatic".
    pub picked_missing: bool,
}

/// The picked GPU, if it is in `gpus` and can encode; `None` for "Automatic".
#[must_use]
pub fn picked_gpu<'a>(gpus: &'a [EncoderGpu], picked: Option<&str>) -> Option<&'a EncoderGpu> {
    let picked = picked?;
    gpus.iter()
        .find(|gpu| gpu.id == picked && gpu.encoder.is_some())
}

/// The order of the hardware encoders of `gpus` (module docs). Only GPUs with an encoder
/// take part; ties keep the list's order.
#[must_use]
pub fn encoder_order(gpus: &[EncoderGpu], picked: Option<&str>) -> EncoderOrder {
    let display_known = gpus.iter().any(|gpu| gpu.display);
    if let Some(chosen) = picked_gpu(gpus, picked) {
        let index = gpus
            .iter()
            .position(|gpu| gpu.id == chosen.id)
            .unwrap_or_default();
        return EncoderOrder {
            steps: vec![(index, OrderRule::Picked)],
            display_known,
            picked_missing: false,
        };
    }
    let mut steps: Vec<(usize, OrderRule)> = Vec::new();
    if let Some(index) = gpus
        .iter()
        .position(|gpu| gpu.display && gpu.encoder.is_some())
    {
        steps.push((index, OrderRule::Display));
    }
    let mut others: Vec<usize> = (0..gpus.len())
        .filter(|&index| gpus[index].encoder.is_some())
        .filter(|&index| !steps.iter().any(|(taken, _)| *taken == index))
        .collect();
    others.sort_by_key(|&index| gpus[index].kind.rank());
    steps.extend(
        others
            .into_iter()
            .map(|index| (index, OrderRule::Other(gpus[index].kind))),
    );
    EncoderOrder {
        steps,
        display_known,
        picked_missing: picked.is_some(),
    }
}

/// The "Encoding GPU" setting is shown only with a choice to make: two GPUs or more that
/// can encode.
#[must_use]
pub fn gpu_choice_offered(gpus: &[EncoderGpu]) -> bool {
    gpus.iter().filter(|gpu| gpu.encoder.is_some()).count() >= 2
}

/// One line for the log: the GPUs, their kinds, the display GPU, the order and its rules.
#[must_use]
pub fn describe_order(gpus: &[EncoderGpu], order: &EncoderOrder) -> String {
    let listed: Vec<String> = gpus
        .iter()
        .map(|gpu| {
            format!(
                "{} [{}] {}{} encoder={}",
                gpu.name,
                gpu.id,
                gpu.kind.word(),
                if gpu.display { " display" } else { "" },
                gpu.encoder.as_deref().unwrap_or("none"),
            )
        })
        .collect();
    let steps: Vec<String> = order
        .steps
        .iter()
        .map(|(index, rule)| {
            let rule = match rule {
                OrderRule::Picked => "picked in settings".to_owned(),
                OrderRule::Display => "display GPU".to_owned(),
                OrderRule::Other(kind) => format!("other GPU, {}", kind.word()),
            };
            let gpu = &gpus[*index];
            format!(
                "{} on {} ({rule})",
                gpu.encoder.as_deref().unwrap_or("?"),
                gpu.name
            )
        })
        .chain(std::iter::once("software (last resort)".to_owned()))
        .collect();
    let mut line = format!("gpus=[{}] order=[{}]", listed.join("; "), steps.join(" > "));
    if !order.display_known {
        line.push_str(" display GPU unknown: discrete before integrated");
    }
    if order.picked_missing {
        line.push_str(" picked GPU not found: automatic order");
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(id: &str, kind: GpuKind, display: bool, encoder: Option<&str>) -> EncoderGpu {
        EncoderGpu {
            id: id.to_owned(),
            name: format!("GPU {id}"),
            kind,
            display,
            encoder: encoder.map(str::to_owned),
        }
    }

    fn ids(gpus: &[EncoderGpu], order: &EncoderOrder) -> Vec<String> {
        order
            .steps
            .iter()
            .map(|(index, _)| gpus[*index].id.clone())
            .collect()
    }

    use GpuKind::{Discrete, Integrated, Unknown};

    #[test]
    fn discrete_display_gpu_comes_first_then_the_integrated_one() {
        // This machine: monitors on the RTX (NVENC), an AMD iGPU with VAAPI.
        let gpus = [
            gpu("amd", Integrated, false, Some("vaapi")),
            gpu("nvidia", Discrete, true, Some("nvenc")),
        ];
        let order = encoder_order(&gpus, None);
        assert_eq!(ids(&gpus, &order), ["nvidia", "amd"]);
        assert_eq!(order.steps[0].1, OrderRule::Display);
        assert_eq!(order.steps[1].1, OrderRule::Other(Integrated));
        assert!(order.display_known);
    }

    #[test]
    fn integrated_display_gpu_comes_first_on_a_hybrid_laptop() {
        let gpus = [
            gpu("dgpu", Discrete, false, Some("nvenc")),
            gpu("igpu", Integrated, true, Some("vaapi")),
        ];
        assert_eq!(ids(&gpus, &encoder_order(&gpus, None)), ["igpu", "dgpu"]);
    }

    #[test]
    fn two_discrete_gpus_the_display_one_first() {
        let gpus = [
            gpu("a", Discrete, false, Some("vaapi")),
            gpu("b", Discrete, true, Some("nvenc")),
        ];
        assert_eq!(ids(&gpus, &encoder_order(&gpus, None)), ["b", "a"]);
    }

    #[test]
    fn display_gpu_without_an_encoder_is_skipped() {
        let gpus = [
            gpu("display", Discrete, true, None),
            gpu("igpu", Integrated, false, Some("vaapi")),
        ];
        let order = encoder_order(&gpus, None);
        assert_eq!(ids(&gpus, &order), ["igpu"]);
        assert_eq!(order.steps[0].1, OrderRule::Other(Integrated));
    }

    #[test]
    fn unknown_display_gpu_orders_discrete_unknown_integrated() {
        let gpus = [
            gpu("i", Integrated, false, Some("vaapi")),
            gpu("u", Unknown, false, Some("vaapi")),
            gpu("d", Discrete, false, Some("nvenc")),
        ];
        let order = encoder_order(&gpus, None);
        assert_eq!(ids(&gpus, &order), ["d", "u", "i"]);
        assert!(!order.display_known);
        assert!(describe_order(&gpus, &order).contains("display GPU unknown"));
    }

    #[test]
    fn a_single_gpu_of_any_kind_is_used() {
        for kind in [Discrete, Integrated, Unknown] {
            let gpus = [gpu("only", kind, false, Some("vaapi"))];
            assert_eq!(
                ids(&gpus, &encoder_order(&gpus, None)),
                ["only"],
                "{kind:?}"
            );
        }
    }

    #[test]
    fn no_encoder_means_software_only() {
        let gpus = [gpu("d", Discrete, true, None)];
        assert!(encoder_order(&gpus, None).steps.is_empty());
        assert!(encoder_order(&[], None).steps.is_empty());
        assert!(describe_order(&[], &encoder_order(&[], None)).contains("software (last resort)"));
    }

    #[test]
    fn a_picked_gpu_is_tried_alone() {
        let gpus = [
            gpu("igpu", Integrated, false, Some("vaapi")),
            gpu("dgpu", Discrete, true, Some("nvenc")),
        ];
        let order = encoder_order(&gpus, Some("igpu"));
        assert_eq!(ids(&gpus, &order), ["igpu"]);
        assert_eq!(order.steps[0].1, OrderRule::Picked);
        assert!(!order.picked_missing);
    }

    #[test]
    fn a_picked_gpu_that_is_gone_or_cannot_encode_is_automatic() {
        let gpus = [
            gpu("igpu", Integrated, false, Some("vaapi")),
            gpu("dgpu", Discrete, true, Some("nvenc")),
            gpu("none", Discrete, false, None),
        ];
        for picked in ["gone", "none"] {
            let order = encoder_order(&gpus, Some(picked));
            assert_eq!(ids(&gpus, &order), ["dgpu", "igpu"], "{picked}");
            assert!(order.picked_missing);
        }
        assert!(picked_gpu(&gpus, Some("gone")).is_none());
        assert_eq!(
            picked_gpu(&gpus, Some("igpu")).map(|gpu| gpu.id.as_str()),
            Some("igpu")
        );
    }

    #[test]
    fn the_choice_is_offered_with_two_encoding_gpus() {
        let one = [
            gpu("a", Discrete, true, Some("nvenc")),
            gpu("b", Integrated, false, None),
        ];
        assert!(!gpu_choice_offered(&one));
        let two = [
            gpu("a", Discrete, true, Some("nvenc")),
            gpu("b", Integrated, false, Some("vaapi")),
        ];
        assert!(gpu_choice_offered(&two));
    }

    #[test]
    fn labels_name_the_kind_and_the_display() {
        let mut nvidia = gpu("n", Discrete, true, Some("nvenc"));
        nvidia.name = "NVIDIA GeForce RTX 5090".to_owned();
        assert_eq!(
            nvidia.label(),
            "NVIDIA GeForce RTX 5090 (discrete, display)"
        );
        let mut amd = gpu("a", Integrated, false, Some("vaapi"));
        amd.name = "AMD Radeon 610M".to_owned();
        assert_eq!(amd.label(), "AMD Radeon 610M (integrated)");
    }
}
