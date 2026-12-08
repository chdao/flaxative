//! The bundled selfie segmentation model (spec §3.2, §6.1): Google's MediaPipe Selfie
//! Segmentation as onnx-community converted it, Apache-2.0, copied byte for byte from the
//! original client (effects `models/selfie_segmentation_256x256.onnx`) and compiled in. The
//! source, the licence and the commit it was copied from are in `assets/NOTICE.txt`. Nothing is
//! downloaded.

/// The model's bytes; [`crate::segment::OrtSegmenter`] builds its session from them.
pub const MODEL: &[u8] = include_bytes!("../assets/selfie_segmentation_256x256.onnx");

/// The model's size in bytes (spec §0).
pub const MODEL_SIZE: usize = 462_352;

/// The model's SHA-256, as the original's `models/NOTICE.txt` gives it.
pub const MODEL_SHA256: &str = "3241ac4ad8aa35bdaf33946776db29f7c283a413aa0b0dacb9483594b4531aad";

/// The input tensor: float32 `[batch, 3, 256, 256]`, NCHW RGB in 0..=1 (`WebSelfieSegmenter.ts`).
pub const INPUT_NAME: &str = "pixel_values";

/// The output tensor: float32 `[batch, 1, 256, 256]`, the probability of "person".
pub const OUTPUT_NAME: &str = "alphas";
