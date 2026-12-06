# Kokoro phonemizer fixtures (read aloud)

`generate.mjs` writes `fixtures/kokoro/phonemes.json`, the output of the fork's Kokoro text
pipeline, which `crates/flaxative-speech/tests/phonemes.rs` (`matches_kokoro_js`) compares with
Flaxative's port byte for byte. Run by hand, never by CI:

    node --experimental-strip-types tools/kokoro-fixtures/generate.mjs \
      ~/src/fluxer-soundboard/fluxer_app/node_modules/phonemizer/dist/phonemizer.js

- `KokoroTtsPhonemes.ts` is the fork's `fluxer_app/src/features/voice/utils/kokoro_tts/KokoroTtsPhonemes.ts`
  (AGPL-3.0-or-later, after kokoro-js, Apache-2.0) with its two imports inlined
  (`KOKORO_ESPEAK_LANGUAGE`, `NATURAL_TTS_STYLE_ROWS`) and `normaliseText` exported; nothing
  else changed.
- The fork's `phonemizer` must be 1.2.1: its eSpeak NG data equals the pin of
  `tools/espeak-ng/espeak-ng.lock`. Update `fixtures/kokoro/SOURCE` with the new SHA-256s
  after a run.

`waveform-length.mjs` gives `fixtures/kokoro/waveform.json`: the number of samples the Kokoro q8
model makes from "Hello there." with `af_heart` at speed 1.0 on the fork's `onnxruntime-web`,
which `crates/flaxative-speech/tests/kokoro_smoke.rs` (gated on the model) holds Flaxative to within
10 %.
