# Changes against DeepFilterNet's `libDF` 0.5.6

The `deep_filter` crate is not published on crates.io at this version (crates.io stops at
0.2.5, which has no inference), so it is vendored from the release archive
[Rikorose/DeepFilterNet `v0.5.6`](https://github.com/Rikorose/DeepFilterNet/archive/refs/tags/v0.5.6.tar.gz)
(downloaded 2026-11-18, sha256
`0f9a219d06c404bc4200f228e7e224f108cbbca04d7227a6de7d2ce974c2f579`), path `libDF/`, and used
as a path dependency (`deep_filter = { path = "third_party/deep_filter" }` in the workspace
`Cargo.toml`), not through `[patch.crates-io]`. It is not a workspace member. Licence: MIT or
Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE`, as upstream).

Used by `flaxative-audio` (`src/deep_filter.rs`) for the DeepFilterNet noise suppression (#868).

## Files

- `src/lib.rs`, `src/tract.rs`: upstream's `libDF/src/lib.rs` and `libDF/src/tract.rs`, with
  the changes below.
- `models/DeepFilterNet3_onnx.tar.gz`: upstream's `models/DeepFilterNet3_onnx.tar.gz`,
  unchanged (sha256 `c94d91f70911001c946e0fabb4aa9adc37045f45a03b56008cb0c8244cb63616`, the
  file the original client ships in `deepfilternet3/`, same checksum in its `NOTICE.md`).
  `cargo xtask package` checks that the packaged executable contains it byte for byte.
- Not vendored: the binaries, `augmentations.rs`, `capi.rs`, `dataloader.rs`, `dataset.rs`,
  `hdf5_key_cache.rs`, `transforms.rs`, `util.rs`, `wav_utils.rs` (training, datasets, the C
  API, WAV files and resampling, none of which the client uses) and the other models.

## Changes

- `Cargo.toml`: only the `tract` inference. Features `tract` (default) and `timings`; every
  dependency of `tract` is non-optional; tract `0.23.10` instead of upstream's `^0.19.4`
  (0.19 has RUSTSEC-2026-0217 in `tract-nnef`, and its build pulls `liquid`, whose `anymap2`
  is unmaintained and whose `psm` build dependency is not under a licence `deny.toml` allows);
  no own `ndarray` (tract's re-export, see below); no `transforms` (rubato 0.14, thiserror 1), no
  datasets, binaries, C API, jemalloc or audio file codecs; no dev-dependencies and no
  doctests. `license` spelled as an SPDX expression (`MIT OR Apache-2.0`). `[lints.rust]`
  allows `unexpected_cfgs` (upstream's `cfg(feature = "capi"/"default-model")` remain) and
  `mismatched_lifetime_syntaxes` (upstream's signatures, as published).
- `src/lib.rs:15-34`: the module declarations of the files not vendored are removed (the
  `transforms`, `dataset`, `capi` and `wav_utils` blocks); `pub mod tract` stays, and
  `pub use tract_core::ndarray` is added after it so that callers pass buffers in the
  `ndarray` version the API takes. The unit tests at the end (`mod tests`, which need `rand`) are removed.
- `src/tract.rs:68-89` (`impl Default for DfParams`): the model is compiled in from this
  directory as `pub const DEFAULT_MODEL` (`include_bytes!("../models/DeepFilterNet3_onnx.tar.gz")`)
  instead of from `../../models/` behind the `default-model` / `default-model-ll` features;
  `Default` loads it.

- `src/tract.rs`, for tract 0.23 (API only; same graph, same computation):
  - `use ndarray::…` is `use tract_core::ndarray::…`.
  - `TractModel` is `TypedSimpleState` (no generic arguments any more); states are made with
    `into_runnable()?.spawn()?` instead of `SimpleState::new(into_runnable()?)?`.
  - `Tensor::to_array_view{,_mut}` / `into_array` are `to_plain_array_view{,_mut}` /
    `into_plain_array`; the encoder's `lsnr` is read with
    `try_as_plain_ram()?.to_scalar::<f32>()`.
  - `InferenceModel::symbol_table` is `symbols`; `with_output_names` is
    `with_outputs_by_name`; `into_shape` is `into_shape_with_order`.
  - `tvalue_to_array_view_mut`: `TValue` is a struct around `Arc<Tensor>` (no `Var`/`Const`
    variants); the view is made from the tensor's pointer as before.

- `src/tract.rs`, `DfTract::stream` / `DfTract::set_stream` and `pub struct DfStream` (after
  `get_mut_spec_enh`): added for #910. They copy and put back the stream state (the three
  networks' `op_states`, `df_states`, the spectrum and feature buffers, the rolling
  buffers), so `flaxative-audio` can warm the networks up on the instance and thread that will
  run them and then start the call from a clean state; a clone of the model would start new
  tract sessions, cold again. Nothing in upstream's code paths changes.

Formatting: a path dependency is reached by the workspace's `cargo fmt --all`, so the two
source files are formatted by it (edition 2021 rules) from the second commit on; the first
commit that adds them has upstream's formatting.

No change to the algorithm. `flaxative-audio/tests/deep_filter.rs` checks that it starts, keeps a
tone and lowers white noise by the 30 dB attenuation limit.
