//! The segmenter (spec §6.2): the model's input in, the probability of "person" per texel out.
//!
//! [`Segmenter`] is the seam the processor uses (a fake in tests); [`OrtSegmenter`] runs the
//! bundled model ([`crate::model::MODEL`]) on ONNX Runtime, loaded by `flaxative-onnx`, with the
//! house settings (2 intra-op threads, 1 inter-op, no spinning). The session is built from
//! memory (`commit_from_memory`, camera backgrounds spike §1): no file is written.

use std::fmt;
use std::path::Path;

use ort::session::Session;
use ort::tensor::TensorElementType;
use ort::value::{TensorRef, ValueType};

use crate::input::MODEL_INPUT_LEN;
use crate::model::{INPUT_NAME, MODEL, OUTPUT_NAME};
use crate::{EDGE, MASK_LEN};

/// Why segmentation failed. The strings are ONNX Runtime's messages, never user data.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SegmentError {
    /// ONNX Runtime could not be loaded, or a session could not be configured.
    #[error("ONNX Runtime unavailable: {0}")]
    Runtime(String),
    /// The model did not load, or does not have the expected tensors.
    #[error("the segmentation model did not load: {0}")]
    Model(String),
    /// An inference failed.
    #[error("segmentation failed: {0}")]
    Run(String),
    /// The input is not [`MODEL_INPUT_LEN`] long, the output buffer not [`MASK_LEN`], or the
    /// model's output is not `[1, 1, 256, 256]`.
    #[error("a tensor of the wrong shape")]
    Shape,
}

/// Turns the model's input (`[3 × 256 × 256]` floats, [`crate::input::model_input`]) into the
/// probability of "person" for each of the 256 × 256 texels.
pub trait Segmenter: Send {
    /// `input` is [`MODEL_INPUT_LEN`] long and `alphas` [`MASK_LEN`] long, else
    /// [`SegmentError::Shape`]. On an error, `alphas` is left as it was or partly written.
    fn segment(&mut self, input: &[f32], alphas: &mut [f32]) -> Result<(), SegmentError>;
}

/// The name, element type and shape of one of the model's tensors (a dimension of `-1` is
/// dynamic, the batch).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TensorInfo {
    pub name: String,
    pub float32: bool,
    pub shape: Vec<i64>,
}

/// The bundled model on ONNX Runtime.
pub struct OrtSegmenter {
    session: Session,
}

impl fmt::Debug for OrtSegmenter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OrtSegmenter")
    }
}

impl OrtSegmenter {
    /// Loads ONNX Runtime (`flaxative_onnx::init_runtime(library)`, once for the process),
    /// builds the session from [`MODEL`] in memory, checks that it has the [`INPUT_NAME`] and
    /// [`OUTPUT_NAME`] tensors, and runs it once on zeros (the warm-up of spec §6.2).
    pub fn load(library: Option<&Path>) -> Result<Self, SegmentError> {
        flaxative_onnx::init_runtime(library).map_err(|error| SegmentError::Runtime(error.0))?;
        let session = flaxative_onnx::session_builder()
            .map_err(|error| SegmentError::Runtime(error.0))?
            .commit_from_memory(MODEL)
            .map_err(|error| SegmentError::Model(error.to_string()))?;
        if !session.inputs.iter().any(|input| input.name == INPUT_NAME) {
            return Err(SegmentError::Model(format!("no input named {INPUT_NAME}")));
        }
        if !session
            .outputs
            .iter()
            .any(|output| output.name == OUTPUT_NAME)
        {
            return Err(SegmentError::Model(format!(
                "no output named {OUTPUT_NAME}"
            )));
        }
        let mut segmenter = OrtSegmenter { session };
        let zeros = vec![0.0; MODEL_INPUT_LEN];
        let mut alphas = vec![0.0; MASK_LEN];
        segmenter.segment(&zeros, &mut alphas)?;
        Ok(segmenter)
    }

    /// The model's inputs, as the session reports them.
    pub fn inputs(&self) -> Vec<TensorInfo> {
        self.session
            .inputs
            .iter()
            .map(|input| tensor_info(&input.name, &input.input_type))
            .collect()
    }

    /// The model's outputs, as the session reports them.
    pub fn outputs(&self) -> Vec<TensorInfo> {
        self.session
            .outputs
            .iter()
            .map(|output| tensor_info(&output.name, &output.output_type))
            .collect()
    }
}

fn tensor_info(name: &str, value_type: &ValueType) -> TensorInfo {
    let (float32, shape) = match value_type {
        ValueType::Tensor { ty, shape, .. } => (
            *ty == TensorElementType::Float32,
            shape.iter().copied().collect(),
        ),
        _ => (false, Vec::new()),
    };
    TensorInfo {
        name: name.to_owned(),
        float32,
        shape,
    }
}

/// The shape the model's output must have for one image.
const OUTPUT_SHAPE: [i64; 4] = [1, 1, EDGE as i64, EDGE as i64];

impl Segmenter for OrtSegmenter {
    fn segment(&mut self, input: &[f32], alphas: &mut [f32]) -> Result<(), SegmentError> {
        if input.len() != MODEL_INPUT_LEN || alphas.len() != MASK_LEN {
            return Err(SegmentError::Shape);
        }
        let run = |error: ort::Error| SegmentError::Run(error.to_string());
        let tensor = TensorRef::from_array_view(([1usize, 3, EDGE, EDGE], input)).map_err(run)?;
        let outputs = self
            .session
            .run(ort::inputs![INPUT_NAME => tensor])
            .map_err(run)?;
        let output = outputs
            .get(OUTPUT_NAME)
            .ok_or_else(|| SegmentError::Run(format!("no output named {OUTPUT_NAME}")))?;
        let (shape, data) = output.try_extract_tensor::<f32>().map_err(run)?;
        if !shape.iter().copied().eq(OUTPUT_SHAPE) || data.len() != MASK_LEN {
            return Err(SegmentError::Shape);
        }
        alphas.copy_from_slice(data);
        Ok(())
    }
}
