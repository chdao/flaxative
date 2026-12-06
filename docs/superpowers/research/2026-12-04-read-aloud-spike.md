# Read aloud spike: runtime, eSpeak NG voices and sizes (plan Task 1)

Measured 2026-12-04 on the Linux dev machine (AMD Ryzen 9 9950X, 16 cores / 32 threads,
60 GB RAM), release build, by the probe on branch `ra-1-spike-code` (`spike/probe`, not
merged). The model and voice files are the pinned ones of the spec §6.1, checked against their
SHA-256 after download:

| File | Bytes | SHA-256 |
|---|---|---|
| `onnx/model_quantized.onnx` (q8) | 92,361,116 | `fbae9257e1e05ffc727e951ef9b9c98418e6d79f1c9b6b13bd59f5c9028a1478` (matches) |
| `onnx/model.onnx` (fp32) | 325,532,232 | `8fbea51ea711f2af382e88c833d9e288c6dc82ce5e98421ea61c058ce21a34cb` (matches `NaturalTtsContract.ts`) |
| `voices/af_heart.bin` | 522,240 | `d583ccff3cdca2f7fae535cb998ac07e9fcb90f09737b9a41fa2734ec44a8f0b` (matches) |

The 140-character chunk (the plan's sentence padded with " Thanks, folks!"):

> Hello there! This is the natural voice of Flaxative, reading a message aloud at normal speed, to check how quickly it starts. Thanks, folks!

Its phonemes and token ids came from the fork's own `KokoroTtsPhonemes.ts` run under Node 22
with the fork's `phonemizer` 1.2.1 (`spike/node/tokens.ts`): 150 phonemes, 152 ids with the
pads, one chunk. Kokoro makes 9.375 s of audio from it at speed 1.0.

## 1. ONNX Runtime (`ort` 2.0.0-rc.10, `load-dynamic`)

- Library: ONNX Runtime **1.32.0** (newest stable on 2026-12-04, per PyPI and NuGet).
- **Upstream source.** `github.com/microsoft/onnxruntime` answered **404** (web, API and the
  release download URLs) on 2026-12-04, so the GitHub release archives
  (`onnxruntime-linux-x64-<v>.tgz`, `onnxruntime-win-x64-<v>.zip`) could not be fetched. The
  same official Microsoft build is on nuget.org, and that is what was measured:
  - `https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.32.0/microsoft.ml.onnxruntime.1.32.0.nupkg`,
    184,391,411 bytes, SHA-256 `a9150bc2992cbbb6722070da9910e1ffa989a8bfc67bdd5bb8e745ca755641db`;
  - inside: `runtimes/linux-x64/native/libonnxruntime.so` (34,824,680 bytes, SHA-256
    `4213d6d8c42ac4754865849cb139d31fc39127db6a326babf90bbc81a6eb52fc`, SONAME
    `libonnxruntime.so.1`), `runtimes/win-x64/native/onnxruntime.dll` (20,602,168 bytes,
    SHA-256 `348c3d29d6995eee37e3451825eaddb7ea7400be3afda6ca2286b12bc775f042`), `LICENSE`,
    `ThirdPartyNotices.txt`.
- glibc: the newest `GLIBC_` symbol `libonnxruntime.so` needs is **2.28** (≤ 2.35: fine).
- Session: `intra_op_num_threads(2)`, `inter_op_num_threads(1)`, intra-op spinning off,
  graph optimisation level 3. `ort` rc.10 loads the 1.32 library without complaint.

**Timing** (1 warm-up, then the median of 5 `run` calls; "first audio" is the `run` call to
the waveform, since one chunk comes back whole):

Every process run on 2026-12-04 between 13:45 and 15:10 (the median of 5 warm runs each).
**The machine was never quiet:** another agent's `cargo` builds kept the 1-minute load at
8–24 on 32 threads for the whole spike. A watcher that would have measured whenever the load
fell under 4 waited 45 minutes and never fired. All numbers are therefore under that load.

| Runtime | Model | Threads | Runs | First audio (140 chars), median of runs | Range | RTF (median) | Load time | RSS after load and run |
|---|---|---|---|---|---|---|---|---|
| ort 1.32 | **q8** | 2 | 27 | **1.60 s** | 1.37–2.57 s; 10 of 27 ≤ 1.5 s | **0.17** (0.15–0.27) | 0.13–0.54 s | 360–540 MB |
| ort 1.32 | fp32 | 2 | 14 | **1.69 s** | 1.51–2.00 s; 0 of 14 ≤ 1.5 s | **0.18** (0.16–0.21) | 0.32–0.46 s | 570–770 MB |
| ort 1.32 | q8 | 3 | 2 | 1.30, 1.35 s | | 0.14 | | |
| ort 1.32 | q8 | 4 | 2 | 1.47, 1.13 s | | 0.12–0.16 | | |
| ort 1.32 | q8, **71-char** chunk | 2 | 2 | 0.75, 0.67 s (4.75 s of audio) | | 0.14–0.16 | | |
| tract 0.23.10 | q8 | — | — | does not run (§2) | | | | |
| tract 0.23.10 | fp32 | — | — | does not run (§2) | | | | |

Library size: `libonnxruntime.so` 34.8 MB, `onnxruntime.dll` 20.6 MB (§1).

**Why the two halves of the bar disagree.** One 140-character chunk is about 9.4 s of speech,
and ONNX Runtime returns a chunk's waveform whole, so first audio is RTF × 9.4 s. A first-audio
bar of 1.5 s therefore asks for an RTF of 0.16, three times stricter than the RTF bar (0.5),
which q8 passes easily. The miss is a matter of the first chunk's length, not of speed.

The machine was shared with another agent's `cargo` builds for most of the spike (1-minute
load 8–24 on 32 threads). Under that load the same q8 run measured **1.40–1.91 s** first audio
(RTF 0.15–0.20, 15 process runs), and 2.50 s (RTF 0.27) at a load of 24; fp32 was
1.51–1.76 s. The process used about 2.8–4.3 CPU-seconds per run, so both threads were busy
throughout. q8 and fp32 cost about the same at 2 threads on this CPU: the fork's "fp32 is
about three times faster natively" (`KC:26`) was measured at 4 threads, not 2.

- Graph optimisation level made no clear difference to q8 (levels 3 / 2 / 1 / off: 1.42 /
  1.38 / 1.42 / 1.43 s in one back-to-back series); session load was 0.13–0.30 s.
- **RSS** after the session was loaded and had run: about **540 MB** for q8 (360–540 MB,
  depending on the system's swap pressure at the time) and about **580–770 MB** for fp32.
  The spec's estimate (150–300 MB) was low.
- q8 and fp32 waveforms differ in length (225,000 vs 223,800 samples) and so cannot be
  compared sample by sample; both sound like the sentence.

## 2. tract (`tract-onnx` 0.23.10)

- **q8: does not run.** First unsupported op: `DynamicQuantizeLSTM`
  (`/encoder/text_encoder/lstm/LSTM_quant`: "Unimplemented(DynamicQuantizeLSTM)"). With the
  input facts fixed to `[1, 152]`, analysis already failed earlier, at the quantised `Gather`
  of the word embeddings (symbol `sequence_length` against 152).
- fp32 (for information): fails type inference too ("inputs[0].rank == 3", impossible to
  unify 2 with 3).
- So tract cannot win (spec §7.1's first condition). Task 4 stays; Task 6 uses `ort`.

## 3. Verdict

`NO-GO`

| Runtime × model | First audio (140 chars, 2 threads) | RTF | Load time | RSS |
|---|---|---|---|---|
| ort × q8 | 1.60 s median (1.37–2.57) | 0.17 | 0.13–0.54 s | 360–540 MB |
| ort × fp32 | 1.69 s median (1.51–2.00) | 0.18 | 0.32–0.46 s | 570–770 MB |
| tract × q8 | does not run | — | — | — |
| tract × fp32 | does not run | — | — | — |

q8 at 2 threads **misses the first-audio bar** (median 1.60 s > 1.5 s; it met it in 10 of 27
runs) and **meets the RTF bar** (0.17 ≤ 0.5). fp32 is no better at 2 threads. Under the plan's
rule the work stops here; the model and the thread cap are Charles's choice (G4, §14).

The measurements were all taken under another agent's build load (§1), so a quiet machine
would likely do somewhat better; the best q8 run was 1.37 s. What would meet the bar, for
Charles to choose from (none applied):
- **a shorter first chunk** (for example ≤ 70 characters for the first chunk only, 140 after):
  0.67–0.75 s measured at 2 threads, model and threads unchanged;
- **3 threads**: 1.30–1.35 s in two runs;
- **accepting about 1.6 s** for the first chunk of a long message with the bar as written
  (RTF 0.17 keeps every later chunk gapless);
- ort is the runtime in every case: tract cannot run either model.

## 4. eSpeak NG

### 4.1 The version `phonemizer` 1.2.1 embeds

`phonemizer` 1.2.1 states no eSpeak NG version anywhere (its `package.json`, README and
`dist/phonemizer.js` were read; the source repo `xenova/phonemizer.js` has no build script).
Its data is a gzip'd Emscripten file package inside `dist/phonemizer.js` (base64 at offset
3703), with only English compiled (`en_dict`) plus the shared phoneme files and every
`lang/` voice file. The version was found by comparison:

- its `lang/` list has `miz/mto` and `sem/ti` (newer than 1.51.1) and lacks `art/xex`,
  `gmq/fo` and `gmw/en-Shaw` (in 1.52.0), so it is an eSpeak NG **master snapshot between
  1.51.1 and 1.52.0**;
- built at `a5bacb58c1` (2024-02-29), `phontab`, `phonindex`, `phondata` and `intonations`
  were byte-identical, but `en_dict` was 64 bytes short;
- built at **`890071ff30231883d761e4d59edabd6d69faf159`** (2024-03-25, the merge of "Fix
  more Washington State municipalities", the last `en_list` change before October 2024), all
  five files are **byte-identical** to `phonemizer`'s.

So the pin is eSpeak NG **1.52-dev at commit `890071ff30`** (its `configure.ac` says
`1.52-dev`; the library builds as `libespeak-ng.so.1.1.51`). Source:
`https://github.com/espeak-ng/espeak-ng/archive/890071ff30231883d761e4d59edabd6d69faf159.tar.gz`,
16.3 MB, SHA-256 `5da62c4d6af424cf8236dd4952326f28b328eb37c83f423a1c889435a97b5bc8`. It is
not a release tarball: no release matches `phonemizer`, and the fixtures need exactly this
dictionary. The release attaches this tarball as the GPL source.

### 4.2 Build

In `ubuntu:22.04` as `--user $(id -u):$(id -g)` (`autogen.sh`, then `configure`):

```
--without-pcaudiolib --without-sonic --without-klatt --without-speechplayer --without-async --without-mbrola
```

The spec's `--without-audio` is spelled `--without-pcaudiolib` in this `configure.ac`.
`libespeak-ng.so.1` needs `libm` and `libc` only, newest symbol `GLIBC_2.33` (≤ 2.35).
The system voice's sample rate is **22,050 Hz**.

### 4.3 The 34 locales

Each row: `espeak-ng -v <voice> -q --ipa` and `-w` on "Hello, how are you today?" in the
language, run against the **pruned** data of §5. All 35 runs (34 locales plus a kana-only
Japanese line) gave non-empty IPA and non-silent audio (RMS 0.068–0.112 of full scale,
1.4–6.2 s).

| Fluxer locale | Voice (`lang/` file) | Present | IPA | Audio | Notes |
|---|---|---|---|---|---|
| ar | `ar` (sem/ar) | yes | yes | yes | |
| bg | `bg` (zls/bg) | yes | yes | yes | |
| cs | `cs` (zlw/cs) | yes | yes | yes | |
| da | `da` (gmq/da) | yes | yes | yes | |
| de | `de` (gmw/de) | yes | yes | yes | |
| el | `el` (grk/el) | yes | yes | yes | |
| en-GB | `en` (gmw/en) | yes | yes | yes | |
| en-US | `en-us` (gmw/en-US) | yes | yes | yes | |
| es-419 | `es-419` (roa/es-419) | yes | yes | yes | |
| es-ES | `es` (roa/es) | yes | yes | yes | |
| fi | `fi` (urj/fi) | yes | yes | yes | |
| fr | `fr` (roa/fr) | yes | yes | yes | |
| he | `he` (sem/he) | yes | yes | yes | |
| hi | `hi` (inc/hi) | yes | yes | yes | |
| hr | `hr` (zls/hr) | yes | yes | yes | |
| hu | `hu` (urj/hu) | yes | yes | yes | |
| id | `id` (poz/id) | yes | yes | yes | |
| it | `it` (roa/it) | yes | yes | yes | |
| ja | `ja` (jpx/ja) | yes | yes | yes | **kanji are not read**: each is spoken as "Chinese letter" in English ("(en)tʃˈaɪniːz(ja)lˈetə"); kana read fine. WinRT first on Windows, as the spec says |
| ko | `ko` (ko) | yes | yes | yes | |
| lt | `lt` (bat/lt) | yes | yes | yes | |
| nl | `nl` (gmw/nl) | yes | yes | yes | |
| no | `nb` (gmq/nb, dictionary `no`) | yes | yes | yes | |
| pl | `pl` (zlw/pl) | yes | yes | yes | |
| pt-BR | `pt-br` (roa/pt-BR) | yes | yes | yes | |
| ro | `ro` (roa/ro) | yes | yes | yes | |
| ru | `ru` (zle/ru) | yes | yes | yes | |
| sv-SE | `sv` (gmq/sv) | yes | yes | yes | |
| th | **`th` (tai/th)** | **yes** | yes | yes | the spec assumed none. The voice exists but its dictionary is a 2.3 KB stub and the IPA looks crude (`sˈa5wmsaɜds …`). `en-us` on Thai text is worse: it spells every letter ("Thai letter …"). **Map `th` → `th`** |
| tr | `tr` (trk/tr) | yes | yes | yes | |
| uk | `uk` (zle/uk) | yes | yes | yes | `uk_dict` is small (3.5 KB, rules only); output is plausible |
| vi | `vi` (aav/vi) | yes | yes | yes | |
| zh-CN | `cmn` (sit/cmn) | yes | yes | yes | Hanzi read |
| zh-TW | `cmn` (sit/cmn) | yes | yes | yes | traditional Hanzi read too |

No voice is broken, so Task 9's `EXPECTED_SILENT` is empty. Nobody listened for quality: that
is in Charles's acceptance list.

## 5. Data size

Kept: `phontab`, `phonindex`, `phondata`, `intonations`, the 31 dictionaries the voices use
(`ar bg cs cmn da de el en es fi fr he hi hr hu id it ja ko lt nl no pl pt ro ru sv th tr uk
vi`), and the 33 `lang/` files of the table above.

| | Bytes |
|---|---|
| everything `make install` puts in `espeak-ng-data` | 18,062,596 |
| **pruned, uncompressed** | **13,156,566** |
| pruned, `tar` + `gzip -9` | 6,901,195 |
| pruned, `tar` + `xz -9` (as the AppImage's squashfs) | 5,143,172 |

Under the 25 MB bar, so no `_listx` is dropped. Most of it is `ru_dict` (8.5 MB), `cmn_dict`
(1.6 MB), `phondata` (0.55 MB) and `ar_dict` (0.48 MB). The pruned set was checked to speak
every row above.

## 6. Lookups

- **Hugging Face redirects** (`curl -sI`, each `Location` followed) for
  `resolve/<rev>/onnx/model_quantized.onnx`, `voices/af_heart.bin` and `voices/bf_emma.bin`:
  `huggingface.co` → **302** → `https://us.aws.cdn.hf.co/xet-bridge-us/<repo id>/<hash>?…`
  → 200. Hosts seen: `huggingface.co`, `us.aws.cdn.hf.co`. The `us` label is the region
  served to this machine; other regions get another subdomain of `hf.co`, Hugging Face's own
  CDN domain. Allow-list for Task 7: `huggingface.co` exactly, plus any host under `.hf.co`.
- **`SpeechSynthesizerOptions.SpeakingRate`**: "This value can range from 0.5 (half the
  default rate) to 6.0 (6x the default rate), inclusive. The default value is 1.0 … Some
  voices have minimum speaking rates faster than 0.5 and maximum speaking rates slower than
  6.0." (<https://learn.microsoft.com/en-us/uwp/api/windows.media.speechsynthesis.speechsynthesizeroptions.speakingrate>,
  Windows 10 1709+). Clamping to 0.5–2.0 stays.
- **ONNX Runtime glibc**: newest `GLIBC_2.28` (§1).
- **Windows ONNX Runtime**: `onnxruntime.dll` from the NuGet package of §1, URL and SHA-256
  there. GitHub's `onnxruntime-win-x64-1.32.0.zip` was unreachable (404).
