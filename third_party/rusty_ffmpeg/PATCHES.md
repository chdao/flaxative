# Changes against `rusty_ffmpeg` 0.16.7+ffmpeg.8

The published package (`rusty_ffmpeg-0.16.7+ffmpeg.8.crate`, sha256
`f25d40a46450059278c9f9f2616018910b647877a66a2093a83f115f59763967`, upstream
[CCExtractor/rusty_ffmpeg](https://github.com/CCExtractor/rusty_ffmpeg)) with the changes
below. Line numbers name the published files. Every change in the source is marked
`fluxer-native patch (PATCHES.md)`. See `../README.md` for how to upgrade.

The first version also left libavdevice out (Text chat 64, #404); since revision 2 of
`tools/ffmpeg` the bundled FFmpeg has it (with no device compiled in), so that change and the
vendored `rsmpeg` that went with it are gone (#458).

## bindgen 0.72 (Text chat 64, #404)

- `Cargo.toml:63` (`[build-dependencies.bindgen]`): `0.71` → `0.72`, the version the workspace
  already builds for `pipewire`, so no second bindgen is compiled. bindgen 0.71 also generates
  every struct that is named through a typedef (`AVFormatContext`, …) as an opaque one-byte
  type with libclang 22 or newer (LLVM removed `ElaboratedType`), which breaks `rsmpeg` on
  current distributions; 0.72.1 handles it. The build script's use of bindgen is unchanged.
- `Cargo.toml` (end): `[lints.rust] suspicious_runtime_symbol_definitions = "allow"`. The
  generated bindings declare libc's `memcpy`, `strlen` & co. with `size_t` as `u64`, which
  rustc flags on every build; nothing calls them through these declarations.

## Rebuild when the pre-generated binding changes (Text chat 64, #404)

The Windows jobs have no libclang, so they build from the committed bindings
(`tools/ffmpeg/bindings/`, installed by `cargo xtask ffmpeg fetch` and named by
`FFMPEG_BINDING_PATH`). The published build script reruns only when that variable changes,
not when the file it names does, so a regenerated binding at the same path was ignored by a
warm target dir (the Windows runner's persists).

- `build.rs:310` (`EnvVars::init`): `cargo:rerun-if-changed=<FFMPEG_BINDING_PATH>` when the
  variable is set.

Covered by `crates/flaxative-media-playback` (it compiles only against these bindings); the crate has no unit tests of its own that touch the change, so it
is not in `VENDORED_CRATES`.

## Windows: avutil, avcodec and avformat called through the bundled DLLs (#1577)

LiveKit's prebuilt Windows `webrtc.lib` carries Chromium's own FFmpeg (avutil, avcodec,
avformat; decoders and demuxers only) as static objects. rustc puts that static library inside
`webrtc-sys`'s rlib, ahead of every upstream `dylib` library on the linker's command line, so
in any binary that also links `webrtc-sys` the MSVC linker resolved the plain references of
these bindings (`avcodec_send_packet`, …) to Chromium's copy instead of the bundled DLLs'
import libraries: the shipped `flaxative.exe` imported nothing from `avcodec-62.dll`,
`avformat-62.dll` or `avutil-60.dll`, and playback had no VP8, VP9, AV1 or HEVC decoder.

- `build.rs` (`main`, new module `dll_calls`): when the target is Windows, after the binding is
  in `OUT_DIR/binding.rs` (generated or `FFMPEG_BINDING_PATH`, unchanged, so
  `tools/ffmpeg/gen-binding.sh` still commits the plain binding), it is parsed with `syn` and
  written to `OUT_DIR/binding_dll.rs` with every non-variadic function whose name starts with
  `av` (but not avfilter's or avdevice's: `avfilter_`, `avdevice_`, `av_buffersink_`,
  `av_buffersrc_`, `av_filter_`, `av_input_`, `av_output_`, `av_device_`) and that has no
  `link_name` turned into a Rust `unsafe extern "C" fn` of the same name, attributes and
  signature. Its body looks the export up once by name (`crate::fluxer_dll::address`, kept in
  a static `AtomicPtr`) and calls it. Such a function has a mangled symbol, so nothing of these
  three libraries is left for the linker to resolve. The build fails if fewer than 500
  functions are forwarded. Those three libraries' functions that cannot be forwarded (the
  variadic `av_log`, `av_log_once`, `avio_printf`, `av_strlcatf`, `av_asprintf`, `av_sscanf`,
  `av_bprintf`…) are left out of `binding_dll.rs`, so a call of one is a compile error instead
  of a silent link to Chromium's copy (the build fails unless `av_log` is among them).
  swscale, swresample, avfilter, avdevice (not in Chromium's copy), the C runtime's functions
  and statics stay `extern`.
- `src/lib.rs`: `ffi` includes `binding_dll.rs` on Windows, `binding.rs` elsewhere; allows
  `improper_ctypes_definitions` there; declares `pub mod fluxer_dll` on Windows.
- `src/fluxer_dll.rs` (new, Windows only): loads `avcodec-62.dll`, `avformat-62.dll`,
  `avutil-60.dll` (then avfilter, avdevice, swscale, swresample, searched only for a name none
  of the first three exports) once, each by its full path with `LOAD_WITH_ALTERED_SEARCH_PATH`:
  from the executable's folder, else from the first absolute `PATH` entry that has it (test
  binaries). Never by bare name, whose default search order includes the current directory. `load()` says which of the first three is missing (an application checks it
  before any call: `flaxative_media_playback::ffmpeg_check`); a function no DLL exports panics
  with its name, which aborts in the `extern "C"` function, as a missing import would have
  stopped the process at load time.
- `Cargo.toml`: build-dependencies `syn` 2 (`full`), `quote` 1, `proc-macro2` 1, the versions
  bindgen already builds with (no new crate in `Cargo.lock`).

Covered by `flaxative-media-playback`'s tests (`ffmpeg_check`, the VP9 and AV1 fixtures) and, in a
binary that links libwebrtc, `apps/flaxative`'s
`media_rt::tests::playback_reaches_the_bundled_ffmpeg_beside_libwebrtc`, on the Windows runner.
