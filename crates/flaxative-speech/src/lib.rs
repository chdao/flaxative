//! Speech for read aloud (read aloud spec §6–§8): the I/O half that `flaxative-core`'s pure
//! `read_aloud` module drives through `apps/flaxative`'s speech runtime.
//!
//! - [`espeak`]: eSpeak NG through hand-written FFI (phonemes for Kokoro, the system voice's
//!   samples), one process-wide instance behind one lock.
//! - [`kokoro`]: Kokoro-82M's text pipeline (kokoro-js, Apache-2.0, as the fork ports it) and
//!   its ONNX Runtime session.
//! - [`assets`]: the natural voice's pinned model and voice files.
//! - [`system`]: the system voice: eSpeak NG's own (Linux, and Windows without a WinRT voice
//!   for the language) and WinRT's (Windows).
//!
//! No text a user wrote ever reaches a log, an error or a `Debug` output of this crate
//! (spec §9.3): errors carry codes and lengths only.

pub mod assets;
pub mod espeak;
pub mod kokoro;
pub mod system;
