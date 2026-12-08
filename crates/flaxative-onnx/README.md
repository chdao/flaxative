# flaxative-onnx

The one place Flaxative loads Microsoft's ONNX Runtime (camera backgrounds spec §6.2, D3). Read
aloud's Kokoro session (`flaxative-speech`) and the camera effect's segmenter
(`flaxative-camera-fx`) both start here, so the process loads the library once and every
session has the same settings. The two sessions share the library and nothing else.

## What it does

- `library_path()`: where the library is. `FLUXER_ORT_DYLIB` (`DYLIB_ENV`) when set (development
  and tests; `cargo xtask ci` sets it to the pinned library of `tools/onnxruntime`), else the
  packaged one: `onnxruntime.dll` next to `flaxative.exe` on Windows,
  `../lib/flaxative/libonnxruntime.so.1` from the executable on Linux.
- `init_runtime(library)`: loads the library (`ort`'s `load-dynamic`) and commits the
  process's ONNX Runtime environment, named `flaxative`. Idempotent: a second call is `Ok` and
  loads nothing. A missing file, or a file that is no library (`ort` panics; the panic is
  caught), is a `RuntimeError`, never a crash. `ort` keeps the first path it was given even when
  loading it failed, so a process whose first attempt failed keeps failing until it restarts.
- `session_builder()`: an `ort` `SessionBuilder` with the house settings: graph optimisation
  level 3, `INTRA_THREADS` (2) intra-op threads, 1 inter-op thread, no intra-op spinning (an idle
  session uses no core). The caller commits it from a file or from memory.
- `RuntimeError(String)`: "ONNX Runtime unavailable: …", the runtime's message only.

## How to use it

```rust
flaxative_onnx::init_runtime(Some(&flaxative_onnx::library_path()))?;
let session = flaxative_onnx::session_builder()?.commit_from_memory(model_bytes)?;
```

Tests: `tests/runtime.rs` (a missing library is an error, not a panic; initialising twice is
fine, run where `FLUXER_ORT_DYLIB` is set and skipped with a line otherwise; the environment
variable wins over the packaged path, checked in a child process so no test mutates its own
environment).

## Depends on

`ort` (`=2.0.0-rc.10`, `load-dynamic`: no build-time download), `thiserror`; ONNX Runtime 1.32
(prebuilt, `tools/onnxruntime`, loaded at run time).
