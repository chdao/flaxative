# flaxative-speech

Speech for read aloud (spec `docs/superpowers/specs/2026-12-04-fluxer-native-read-aloud-design.md`
§6–§8): the I/O half that `flaxative-core::read_aloud` drives through `apps/flaxative`'s speech
runtime. No user text reaches a log, error or `Debug` output of this crate.

## What it does

- `espeak` (GPL-3.0-or-later eSpeak NG, `tools/espeak-ng`, hand-written FFI, no bindgen):
  `Espeak::init(data_dir) -> Result<&'static Espeak, EspeakError>` (once per process,
  synchronous mode, no audio device; `data_dir` holds `espeak-ng-data`), `sample_rate()`
  (22,050 Hz), `phonemize(voice, text)` (`espeak_TextToPhonemes`, IPA, clauses joined by a
  space: equal to `phonemizer` 1.2.1's phoneme trace), `synth(voice, wpm, text, &mut out)`
  (16-bit mono blocks to `out`, which returns `Flow::{Continue, Abort}`). Every call holds one
  lock. `ffi_text(text)` drops NUL and C0/C1 controls (except `\n`, `\t`) before any FFI.
- `kokoro::text` (the fork's `KokoroTtsPhonemes.ts`, after kokoro-js, Apache-2.0):
  `normalize`, `split` (`Piece::{Text, Punct}`), `postprocess(phonemes, Accent)`,
  `chunk_phonemes` (≤ `MAX_PHONEMES` = 509, cut at a space past half), `tokens` (ids, 0 at
  both ends, unknown symbols dropped), `phoneme_string` and `phonemize(espeak, text, accent)`.
  `Accent::{Us, Uk}::espeak_voice()` is `en-us` / `en`. `kokoro::vocab::VOCAB`: the 114
  symbols and the pad.
- `kokoro::session` (ONNX Runtime through `ort` with `load-dynamic`, loaded by the shared
  `flaxative-onnx`): `init_runtime(library)` (`flaxative_onnx::init_runtime`; a missing or
  broken library is `SessionError::Runtime`, never a panic: `ort`'s own panic is caught),
  `Session::load(model)` (`flaxative_onnx::session_builder()`: 2 intra-op threads, 1 inter-op,
  no spinning, level-3 graph optimisation), `intra_threads()`, `synth(tokens, style, speed) -> Vec<f32>` (24 kHz mono,
  speed clamped 0.5–2.0); `VoiceTable::{load, from_bytes}` (exactly 522,240 bytes) and
  `style(phonemes)` (row `min(phonemes, 509)`). `SAMPLE_RATE` = 24,000.
- `assets`: `BASE_URL` (the pinned Hugging Face revision), `MODEL` (q8, 92,361,116 bytes),
  `VOICES` (the 12 ids in the fork's order, 522,240 bytes each, SHA-256s of `KC`), `voice(id)`,
  `AssetSpec::{url_on(base), file_name()}` (`<sha256>.onnx` / `.bin`), `Catalogue::kokoro()`
  (tests build their own on a local server), `hex_string`.
- `system` (the system voice, spec §7.5): `espeak_voice_for(locale)` (spec §8.1's table,
  case and `_` insensitive, a region falls back to its language, `th` → `th` per spike §4.3,
  unknown → `en-us`), `espeak_wpm(rate)` (`round(175 × rate)`, 80–450),
  `espeak_speak(espeak, locale, rate, text, &abort) -> Pcm` (mono at 22,050 Hz; `abort` stops
  it at the next block), `decode_wav(bytes) -> Pcm` (PCM16 RIFF, 1 or 2 channels, any rate;
  a data size past the end reads to the end), `Pcm { rate, channels, samples }`. Windows only:
  `system::winrt::{has_voice(locale), speak(locale, rate, text)}` (WinRT `SpeechSynthesizer`
  on the calling thread's multithreaded apartment: the exact language, else the same language,
  else the default voice; `SpeakingRate` = rate clamped 0.5–2.0; the WAV stream decoded).
  Charles checks WinRT by hand: a French voice installed and not, Japanese, Thai.

## How to use it

Building links eSpeak NG from `FLUXER_ESPEAK_NG_DIR` (`cargo xtask ci` sets it;
`eval "$(cargo xtask espeak-ng env)"` otherwise); without it checking works, linking does not.
Development builds and tests get a `RUNPATH` to the fetched library (`build.rs`), packaging
(`FLAXATIVE_PACKAGE=1`) does not.

Tests: `tests/espeak_voice.rs` (the 34 locales' voices, the speed formula, "bonjour" in
French, every packaged voice audible, abort, WAV cases; `winrt_speaks_english` on Windows);
`tests/assets.rs` (the catalogue against `KC`, voice tables' size and row clamp, a
missing or non-library ONNX Runtime is an error); `tests/kokoro_smoke.rs`, `#[ignore]`d and run
by a person with `FLUXER_KOKORO_MODEL`, `FLUXER_KOKORO_VOICE` (and `FLUXER_ORT_DYLIB`,
`FLUXER_ESPEAK_NG_DIR`): "Hello there." within 10 % of kokoro-js's length
(`fixtures/kokoro/waveform.json`) and audible, 2 threads, the RTF, and the first ~70-character
chunk's first audio (≤ 1.5 s in release; 0.81 s measured 2026-12-04 under load);
`tests/phonemes.rs` (pure normalisation, post-processing and chunking cases; the whole
pipeline byte-equal to `fixtures/kokoro/phonemes.json`, written by the fork's TypeScript with
`tools/kokoro-fixtures`; NUL and controls stripped; 256 proptest cases of hostile text up to
4000 characters plus fixed ones never panic and keep every chunk ≤ 509).

## Depends on

`fancy-regex` (kokoro-js's look-around regexes), `flaxative-onnx` (ONNX Runtime's loader and session settings, shared with the camera effect), `ort` (`load-dynamic`, no build-time download), `url`, `thiserror`; eSpeak NG (prebuilt, linked) and ONNX Runtime (prebuilt, loaded at run time).
