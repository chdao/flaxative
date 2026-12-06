# tools/voice-note

`waveform-fixtures.mjs` writes `fixtures/voice_note/waveform/*.json`: the waveform and the
duration of a voice message as the original client computes them. It holds a copy, line for
line, of `buildWaveformBytes` and `computeVoiceWaveformFromAudioBuffer`
(`fluxer_app/src/features/voice/utils/VoiceMessageRecordingUtils.ts:22-58` and `:84-98`, at
`ba98441b4`), runs them on generated input and writes one JSON file per case:

```json
{ "input": { "kind": "lcg", "len": 97920, "seed": 7 }, "sample_rate": 48000,
  "start_s": 0, "end_s": 2.04, "points": 21, "waveform": "<base64>", "duration": 2 }
```

The generators (`silence`, `square { period, amp }`, `ramp { amp }`, `lcg { seed }`) use
integer arithmetic only, so JavaScript and Rust build the same `i16` samples; the input is
held as an `AudioBuffer` holds it, `Math.fround(s / 32768)`. `crates/flaxative-audio/tests/voice_note.rs`
(`waveform_matches_the_original`) rebuilds each input and compares
`flaxative_audio::voice_note::waveform` with the bytes here.

Regenerate from the repository root (Node 18 or later, no packages):

```sh
node tools/voice-note/waveform-fixtures.mjs
```

The output only changes when a case is added or the original's algorithm changes.
