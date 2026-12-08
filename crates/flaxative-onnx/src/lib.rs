//! The one place Flaxative loads ONNX Runtime (camera backgrounds spec §6.2, D3).
//!
//! Microsoft's ONNX Runtime is loaded at run time (`ort`'s `load-dynamic`) from the pinned
//! library of `tools/onnxruntime`: [`library_path`] says where it is, [`init_runtime`] loads it
//! once for the process, and [`session_builder`] gives a session builder with the house settings
//! (graph optimisation level 3, [`INTRA_THREADS`] intra-op threads, 1 inter-op thread, no
//! intra-op spinning, so an idle session uses no core). Read aloud's Kokoro session
//! (`flaxative-speech`) and the camera effect's segmenter (`flaxative-camera-fx`) both start
//! here; they share the library and nothing else.

use std::path::{Path, PathBuf};

use ort::session::Session;
use ort::session::builder::{GraphOptimizationLevel, SessionBuilder};

/// The variable naming the library in development and tests (`cargo xtask ci` sets it to the
/// pinned library, `xtask/src/onnxruntime.rs`).
pub const DYLIB_ENV: &str = "FLUXER_ORT_DYLIB";

/// Intra-op threads of every session (Charles's cap, read aloud spec G4; camera backgrounds
/// spike: 2 threads meet every target).
pub const INTRA_THREADS: usize = 2;

/// ONNX Runtime could not be loaded or a session builder could not be made. Holds the
/// runtime's message, never user data.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("ONNX Runtime unavailable: {0}")]
pub struct RuntimeError(pub String);

/// Where ONNX Runtime's library is: [`DYLIB_ENV`] when set, else the packaged library next to
/// the executable (`onnxruntime.dll` beside it on Windows, `../lib/flaxative/libonnxruntime.so.1`
/// on Linux).
#[must_use]
pub fn library_path() -> PathBuf {
    if let Some(path) = std::env::var_os(DYLIB_ENV) {
        return PathBuf::from(path);
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    if cfg!(windows) {
        exe_dir.join("onnxruntime.dll")
    } else {
        exe_dir
            .join("..")
            .join("lib")
            .join("flaxative")
            .join("libonnxruntime.so.1")
    }
}

/// Loads ONNX Runtime from `library` (normally [`library_path`]), or by its default name when
/// `None`. Idempotent: the first library loaded stays for the process, and a second call is
/// `Ok` without loading anything.
///
/// `ort` panics when the library cannot be loaded; that panic is caught here and becomes a
/// [`RuntimeError`], so a missing or broken library never takes the client down. `ort` keeps the
/// first path it was given even when loading it failed, so a process whose first attempt failed
/// keeps failing.
pub fn init_runtime(library: Option<&Path>) -> Result<(), RuntimeError> {
    if let Some(path) = library
        && !path.is_file()
    {
        return Err(RuntimeError("the library file is missing".to_owned()));
    }
    let path = library.map(|path| path.to_string_lossy().into_owned());
    let attempt = std::panic::catch_unwind(move || {
        let builder = match path {
            Some(path) => ort::init_from(path),
            None => ort::init(),
        };
        builder.with_name("flaxative").commit().map(|_| ())
    });
    match attempt {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(RuntimeError(error.to_string())),
        Err(_) => Err(RuntimeError("the library did not load".to_owned())),
    }
}

/// A session builder with the house settings: graph optimisation level 3, [`INTRA_THREADS`]
/// intra-op threads, 1 inter-op thread, no intra-op spinning. Call [`init_runtime`] first.
pub fn session_builder() -> Result<SessionBuilder, RuntimeError> {
    let error = |error: ort::Error| RuntimeError(error.to_string());
    Session::builder()
        .map_err(error)?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(error)?
        .with_intra_threads(INTRA_THREADS)
        .map_err(error)?
        .with_inter_threads(1)
        .map_err(error)?
        .with_intra_op_spinning(false)
        .map_err(error)
}
