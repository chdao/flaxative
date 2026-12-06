//! The Kokoro-82M session (read aloud spec §6.1, §7.1, §7.2): Microsoft's ONNX Runtime,
//! loaded at run time (`ort`'s `load-dynamic`, read aloud Task 1's verdict: tract runs neither
//! model), with 2 intra-op threads, 1 inter-op thread and no spinning, so an idle session uses
//! no core. One inference at a time, on the speech runtime's `fluxer-tts` thread.
//!
//! Inputs: `input_ids` int64 `[1, n]` (0 at both ends), `style` f32 `[1, 256]` (row
//! `min(phonemes, 509)` of the voice's table), `speed` f32 `[1]` (0.5–2.0). Output:
//! `waveform`, f32 mono at [`SAMPLE_RATE`].

use std::path::Path;

use ort::session::Session as OrtSession;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;

/// The model's output rate.
pub const SAMPLE_RATE: u32 = 24_000;
/// Intra-op threads (Charles's cap, spec G4).
pub const INTRA_THREADS: usize = 2;
/// Rows of a voice table, and its width.
pub const STYLE_ROWS: usize = 510;
pub const STYLE_DIM: usize = 256;

/// What went wrong; never holds text.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SessionError {
    /// ONNX Runtime's library did not load.
    #[error("ONNX Runtime unavailable: {0}")]
    Runtime(String),
    /// The model did not load.
    #[error("the Kokoro model did not load: {0}")]
    Model(String),
    /// A voice table is not one.
    #[error("bad voice table: {0}")]
    Voice(String),
    /// An inference failed.
    #[error("synthesis failed: {0}")]
    Run(String),
}

/// Loads ONNX Runtime from `library` (`FLUXER_ORT_DYLIB` in tests, the packaged file in the
/// app), or by its default name when `None`. Idempotent: the first library loaded stays.
///
/// `ort` panics when the library cannot be loaded; that panic is caught here and becomes
/// [`SessionError::Runtime`], so a missing or broken library never takes the client down.
pub fn init_runtime(library: Option<&Path>) -> Result<(), SessionError> {
    if let Some(path) = library
        && !path.is_file()
    {
        return Err(SessionError::Runtime(
            "the library file is missing".to_owned(),
        ));
    }
    let path = library.map(|path| path.to_string_lossy().into_owned());
    let attempt = std::panic::catch_unwind(move || {
        let builder = match path {
            Some(path) => ort::init_from(path),
            None => ort::init(),
        };
        builder.with_name("flaxative-kokoro").commit().map(|_| ())
    });
    match attempt {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(SessionError::Runtime(error.to_string())),
        Err(_) => Err(SessionError::Runtime("the library did not load".to_owned())),
    }
}

/// A loaded Kokoro model.
pub struct Session {
    inner: OrtSession,
    threads: usize,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("intra_threads", &self.threads)
            .finish()
    }
}

impl Session {
    /// Loads `model` (after [`init_runtime`]) with the thread cap.
    pub fn load(model: &Path) -> Result<Session, SessionError> {
        let model_error = |error: ort::Error| SessionError::Model(error.to_string());
        let inner = OrtSession::builder()
            .map_err(model_error)?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(model_error)?
            .with_intra_threads(INTRA_THREADS)
            .map_err(model_error)?
            .with_inter_threads(1)
            .map_err(model_error)?
            .with_intra_op_spinning(false)
            .map_err(model_error)?
            .commit_from_file(model)
            .map_err(model_error)?;
        Ok(Session {
            inner,
            threads: INTRA_THREADS,
        })
    }

    /// The intra-op threads the session was built with.
    #[must_use]
    pub fn intra_threads(&self) -> usize {
        self.threads
    }

    /// The waveform (f32 mono at [`SAMPLE_RATE`]) of one chunk's `tokens` with `style`, at
    /// `speed` (clamped to 0.5–2.0).
    pub fn synth(
        &mut self,
        tokens: &[i64],
        style: &[f32; STYLE_DIM],
        speed: f32,
    ) -> Result<Vec<f32>, SessionError> {
        let run = |error: ort::Error| SessionError::Run(error.to_string());
        let speed = if speed.is_finite() {
            speed.clamp(0.5, 2.0)
        } else {
            1.0
        };
        let ids = Tensor::from_array(([1usize, tokens.len()], tokens.to_vec())).map_err(run)?;
        let style = Tensor::from_array(([1usize, STYLE_DIM], style.to_vec())).map_err(run)?;
        let speed = Tensor::from_array(([1usize], vec![speed])).map_err(run)?;
        let outputs = self
            .inner
            .run(ort::inputs!["input_ids" => ids, "style" => style, "speed" => speed])
            .map_err(run)?;
        let (_, waveform) = outputs["waveform"]
            .try_extract_tensor::<f32>()
            .map_err(run)?;
        Ok(waveform.to_vec())
    }
}

/// A voice's style table: [`STYLE_ROWS`] rows of [`STYLE_DIM`] floats.
#[derive(Clone)]
pub struct VoiceTable {
    rows: Vec<[f32; STYLE_DIM]>,
}

impl std::fmt::Debug for VoiceTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "VoiceTable({} rows)", self.rows.len())
    }
}

impl VoiceTable {
    /// Reads a voice file: exactly 522,240 bytes of little-endian `f32`.
    pub fn load(path: &Path) -> Result<VoiceTable, SessionError> {
        let bytes =
            std::fs::read(path).map_err(|error| SessionError::Voice(error.kind().to_string()))?;
        Self::from_bytes(&bytes)
    }

    /// A table from the bytes of a voice file.
    pub fn from_bytes(bytes: &[u8]) -> Result<VoiceTable, SessionError> {
        let expected = STYLE_ROWS * STYLE_DIM * 4;
        if bytes.len() != expected {
            return Err(SessionError::Voice(format!(
                "{} bytes, expected {expected}",
                bytes.len()
            )));
        }
        let (floats, _) = bytes.as_chunks::<4>();
        let rows = floats
            .chunks(STYLE_DIM)
            .map(|row| {
                let mut out = [0f32; STYLE_DIM];
                for (value, b) in out.iter_mut().zip(row) {
                    *value = f32::from_le_bytes(*b);
                }
                out
            })
            .collect();
        Ok(VoiceTable { rows })
    }

    /// The style of a chunk of `phonemes` symbols: row `min(phonemes, 509)`.
    #[must_use]
    pub fn style(&self, phonemes: usize) -> &[f32; STYLE_DIM] {
        &self.rows[phonemes.min(STYLE_ROWS - 1)]
    }
}
