# Fluxer Native Read Aloud Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Flaxative reads messages aloud as Charles's fork does: "Speak message" in the message menu, `/tts` sent from the composer and heard from **every** unmuted channel in a queue of at most 10, automatic narration, and the Accessibility and Notifications "Text-to-speech" sections. English speaks with the fork's natural voice (Kokoro-82M q8, 12 voices, on the CPU with at most 2 threads, downloaded on first use); other locales and the wait for the model speak with the system voice (WinRT on Windows, eSpeak NG's own voice on Linux). All speech plays through `fluxer-audio` on the sounds route. Sub-project 16 of User settings; issue #1239 (absorbs #928).

**Architecture:**
- `fluxer-core::chat::system_text` (moved out of `fluxer-ui`) gives the system-message text to both the message list and narration.
- `fluxer-core::read_aloud` is pure: the hearing gates, the formatter and chunker, the voice and locale rules, and a machine-wide state machine (`Machine::read_aloud`) that turns triggers into `Effect::Speech(SpeechCommand)` and takes `CoreEvent::Speech(SpeechEvent)` back.
- `fluxer-speech` (new I/O crate): eSpeak NG FFI (phonemes and the system voice), the Kokoro text pipeline and ONNX session, the asset catalogue, the WinRT voice.
- `fluxer-audio` gains `SourceId::Speech` on `OutputRoute::Sound` and `AudioEngine::open_speech`.
- `apps/fluxer/src/speech_rt.rs` runs the commands on the `fluxer-tts` thread, downloads the model through `fluxer-platform`'s `Downloader` with a host allow-list, resamples to 48 kHz and feeds `MediaAudio`.
- eSpeak NG (shared library plus data for Fluxer's 34 locales) and ONNX Runtime ship as pinned prebuilt archives, exactly like FFmpeg (`tools/<lib>/<lib>.lock`, `cargo xtask <lib> fetch`, `.forgejo/workflows/<lib>.yaml`).

**Tech Stack:** Rust 1.98.1, iced 0.14, tokio, as before. New: `ort` 2.x with `load-dynamic` (only if Task 1 picks it; else none, `tract-onnx` is already in the tree); the `windows` crate features `Media_SpeechSynthesis`, `Storage_Streams`, `Foundation`; eSpeak NG (C, GPL-3.0-or-later) and Microsoft's ONNX Runtime (MIT) as prebuilt shared libraries. Any other new crate: the task stops and asks.

**Spec:** `docs/superpowers/specs/2026-12-04-fluxer-native-read-aloud-design.md` (cited as *spec §n*; Charles's answers are *spec §14 Q1–Q4*). The original is `~/src/fluxer-soundboard` (`main`), read only, with the spec's path prefixes (`A/`, `VT`, `KC`). The agent contract is `CLAUDE.md`.

## Global Constraints

- **Tracking issue #1239.** Task issues: label `task`, milestone `User settings`, title `Read aloud N: <name>`, body linking #1239. PR title `Read aloud N: <name> (#<issue>)`, body `Closes #<issue>` and `Refs #1239`. Every commit carries `Refs #<issue>` and the attribution lines the executing session is given.
- **Go/no-go [spec §7.1].** Nothing after Task 1 starts until Task 1 reports **go**. The bar, measured in a **release build on the Linux dev machine**, with the **q8 model at 2 intra-op threads**: **time to first audio ≤ 1.5 s** for a 140-character English chunk (from the call to the first sample ready to push) and **real-time factor ≤ 0.5** (synthesis time ÷ audio duration). If no runtime meets it, the work stops and Charles gets first audio and RTF for **q8 and fp32**. The model and the thread cap stay unchanged until he decides.
- **Earlier plans' constraints still apply:** the crate rules of `CLAUDE.md` (`fluxer-core` has no I/O, no clock, no randomness: time is the injected `Clock`; `fluxer-ui` has no I/O path but the sanctioned ones, and this plan adds none); server data never panics the client; no tokens anywhere.
- **Nothing on Charles's desktop.** Every `cargo` command outside `cargo xtask ci` runs under `dbus-run-session` with `FLUXER_GAMES_FORBID=1 FLUXER_OVERLAY_FORBID=1 FLUXER_CAMERA_FORBID=1 FLUXER_KWIN_FORBID=1 FLUXER_NO_DESKTOP_NOTIFICATIONS=1 FLUXER_TTS_FORBID=1` (the last one once Task 13 adds it). No test plays sound on a real device: playback tests use `NullHost` / `--audio-null`. No screenshot of a live desktop.
- **No network in tests.** Never Hugging Face, never `fluxer.forked.io`, never Microsoft or GitHub from a test. Downloads are tested against a local `wiremock` server serving fixture bytes (as `crates/fluxer-platform/tests/update_download.rs` does). The real model is used only by the `#[ignore]`d tests gated on `FLUXER_KOKORO_MODEL=<path>`, and only Task 1 and a person ever fetch it from Hugging Face.
- **Privacy [spec §9.3].** No message text, phoneme string, chunk or sentence in any `tracing` call, `Debug` output, panic message or test artefact: lengths, counts, ids of the engine's own counter and timings only. Types that carry text implement `Debug` by hand (`Item(tts, 42 chars)`).
- **Goldens are never rendered on the host.** New screenshot scenes ship as code (test, suite entry, README row) with **no PNG**; the executor lists the scene names in its report and the main session draws them on lavapipe in the `fluxer-native-shots:u2204` container and commits them on the task branch. Never `UPDATE_GOLDEN=1` on the host. Existing goldens must not change; the main session's container run proves it for Tasks 2, 14 and 15.
- **The gate, per task:**
  1. `cargo xtask ci` on the host (without `FLUXER_SCREENSHOT_TESTS=1`: the host GPU is not lavapipe);
  2. the Windows clippy: `cargo clippy --target x86_64-pc-windows-msvc --workspace --all-targets -- -D warnings`;
  3. for a task that touches drawing, the screenshot suite in the container (the main session runs it);
  4. green on both runners after push.
- **Windows code cannot be run by agents.** It must compile and pass clippy (gate 2 and the Windows runner); `unsafe` blocks carry a `SAFETY:` comment; COM/WinRT objects are released on every path. The PR lists what Charles must check by hand; Task 16 collects the lists.
- **Resources (2026-11-24 incident).** At most 4 compiling agents across all workflows, each with `CARGO_BUILD_JOBS=6 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0`. Check `free -g` (≥ 20 GB available) and `df -h /home` (≥ 300 GB free) before a wave. One target dir per worktree under `~/src/fluxer-native-target/ra-<N>`, deleted at merge. Models, archives, binaries and large logs go under `~/src/fluxer-native-target/`, never `/tmp` or the scratchpad.
- **Forgejo runner:** never two CI runs at once. The `espeak-ng` and `onnxruntime` workflows (Tasks 3, 4) are dispatched by the orchestrator when the runner is idle, not by the task agent.
- **Branching.** The orchestrator cuts `feat-read-aloud` from `origin/settings` and pushes it after Task 1 reports go. Task branches `ra-<N>-<slug>` from `origin/feat-read-aloud`; worktrees `~/src/fluxer-native-wt/ra-<N>`; PRs target `feat-read-aloud` and merge under the fluxer-native merge authority (reviewed, green, labelled). Merging `feat-read-aloud` into `settings` is Charles's. Never `git stash`; never merge your own branch; delete the task branch and worktree at merge.
- **Append-only registries; registration files take short additions and conflicts keep both sides:** `UserAction`, `CoreEvent`, `Effect`, `MachineRequest`, `PrefsMember`, `PrefsChange`, `LocalChange`, the fields of `Machine`, `MachineSettings` and `LocalSettings`, `SourceId`; `lib.rs`/`mod.rs`, READMEs, `Cargo.toml`s, `crates/fluxer-core/src/{app.rs,event.rs,effect.rs}`, `crates/fluxer-core/src/machine/{reduce.rs,scope.rs,request.rs}`, `apps/fluxer/src/{lib.rs,machine_rt.rs}`, `crates/fluxer-ui/tests/{screenshots.rs,screenshot_suite.rs}`, `xtask/src/{main.rs,package/libs.rs,package/notices.rs}`, `docs/parity/*`.
- **Strings are the original's English, word for word,** copied with file and line into the PR. The ones this plan fixes:
  - menu: "Speak message", "Stop speaking";
  - Accessibility: "Speech playback speed", "Choose a speed for spoken text.", presets `x0.1 x0.5 x1.0 x1.5 x2.0`; "Natural voice", "Read messages aloud with a lifelike voice that runs on this device. The voice model (92 MB) downloads the first time it is needed."; "Narrator voice", options "{name} · English (United States)" / "{name} · English (United Kingdom)"; "Downloading the voice model… {N}%"; "The voice model couldn't be downloaded, so your system voice is used for now."; "Natural voices aren't available in your language yet, so your system voice is used."; "The natural voice couldn't start on this device."; "Play sample" / "Silence sample", "Hear the sample line spoken at your chosen speed.";
  - the sample: "Doc, I'm from the future. I came here in a time machine that you invented. Now, I need your help to get back to the year 1985.";
  - Notifications: "Enable /tts speech playback" with its description (`TextToSpeech.tsx:41-48`); "Adjust playback speed in Accessibility."; "Automatic message narration", "Converts incoming content to speech, regardless of whether it came from /tts."; the three options and descriptions of spec §3.4;
  - spoken frames: "{author} said: {text}", "Replying to {reply author}, {author} said: {text}", "{author} sent a sticker", "{author} sent an attachment", "{author} sent {n} attachments", "{author} sent an embed", " code block ", "spoiler", "unknown user", "unknown role", "unknown channel", "emoji {name}", "slash {name}";
  - **new (Decision 7):** "There isn't enough free disk space to download the voice model, so your system voice is used for now."
- **Numbers, exactly:** chunks 140 characters (natural) and 180 (system); sample cap 2000; queue ≤ 10 waiting, 11th drops the oldest waiting; narration slot 1; recent ring 10; model wait 3 s; retry after a failed load 5 min; phoneme chunks ≤ 509; model speed clamped 0.5–2.0; synced `tts_rate` clamped 0.1–2.0 and snapped to the nearest preset; eSpeak `wpm = round(175 × rate)` clamped 80–450; WinRT `SpeakingRate` = rate clamped 0.5–2.0; ORT `intra_op_num_threads(2)`, `inter_op_num_threads(1)`, `session.intra_op.allow_spinning = 0`; progress to the core at most every 250 ms; free-space floor 200 MB; Kokoro output 24,000 Hz mono f32; mixer 48 kHz stereo i16.
- **Assets [spec §6.1]:** base `https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX/resolve/1939ad2a8e416c0acfeecc08a694d14ef25f2231`; `onnx/model_quantized.onnx`, 92,361,116 bytes, SHA-256 `fbae9257e1e05ffc727e951ef9b9c98418e6d79f1c9b6b13bd59f5c9028a1478`; `voices/<id>.bin`, 522,240 bytes each, SHA-256s from `KC:43-116`; the 12 voices in `KC:42` order: `af_heart`, `af_bella`, `af_nicole`, `af_sarah`, `af_kore`, `am_michael`, `am_fenrir`, `am_puck`, `bf_emma`, `bf_isabella`, `bm_george`, `bm_fable`. Cache dir `Paths::data_dir/natural-voice/`, files `<sha256>.onnx` / `<sha256>.bin`.

## Decisions made in the plan

1. **The model wait is a runtime timer, decided by the core.** `Timer` events are account-scoped, and read-aloud is machine-wide. So the core emits `SpeechCommand::WaitForNatural { id, after: 3 s }` and the runtime answers `SpeechEvent::WaitElapsed { id }`, a machine event; the core then decides natural or system. The 5-minute retry reads `Machine::clock`.
2. **Account gates, machine queue.** A `MESSAGE_CREATE` is judged by its own account's reducers (`read_aloud::rules::hear`, with that account's mutes, blocks, field 49, locale and rate); a hit becomes `MachineRequest::ReadAloud(ReadAloudRequest::Heard(Item))`, applied by `machine::apply_request`. Deletes, bulk deletes, channel switches and synced-setting changes travel the same way. The menu, the sample, settings and deafen are machine-scoped user actions.
3. **Voice catalogue split.** `fluxer-core::read_aloud::voices::NarratorVoice` holds ids, names and accents (the settings and the rules need them, and the core may not depend on an I/O crate); `fluxer-speech::assets` holds URLs, sizes and SHA-256s keyed by the same ids. A test in Task 13 pins that both list the same 12 ids in the same order.
4. **`narrator_voice` is `Option<NarratorVoice>`**, default `Some(AfHeart)`; an unknown stored id reads as `None`, which `resolve_voice` turns into the locale's first voice (`bf_emma` for `en-GB`, else `af_heart`), as `resolveKokoroVoice` does. A known choice wins whatever the English locale (the voice decides the accent and its eSpeak language `en-us` / `en`). `LocalChange` stays `Copy`.
5. **`Part::User.color` becomes `Option<u32>` (`0xRRGGBB`)** in `fluxer-core::chat::system_text`; the UI converts it with its existing `rgb`. `author_name` and `author_color` move with the builders; `SystemIcon`'s icon and colour become UI free functions.
6. **The host allow-list lives in `UpdateHttp`.** `UpdateHttp::with_hosts(user_agent, HostPolicy)` follows a redirect only to an allowed host (HTTPS unless the policy is a test's) and refuses the first request otherwise; cookies stay off, no `Referer`. The updater keeps `UpdateHttp::new`, unchanged.
7. **The disk-space line** is the one string the spec leaves to the plan: "There isn't enough free disk space to download the voice model, so your system voice is used for now." It shows when the volume of `natural-voice/` has less than 200 MB free.
8. **The prebuilt-archive code is shared, not copied.** Task 3 moves the lock parsing and `fetch_into` out of `xtask/src/ffmpeg.rs` into `xtask/src/prebuilt.rs`; FFmpeg, eSpeak NG and ONNX Runtime use it. FFmpeg's behaviour and lock are unchanged.
9. **ONNX Runtime is mirrored, not rebuilt.** `.forgejo/workflows/onnxruntime.yaml` downloads Microsoft's official CPU archives, checks their upstream SHA-256 from the lock, repacks only the library, `LICENSE` and `ThirdPartyNotices.txt` into `onnxruntime-<v>-r<n>-<target>.tar.gz`, and attaches them to the release `onnxruntime-<v>-r<n>`. CI and packaging fetch from Forgejo only. If Task 1 picks tract, Task 4 is dropped and Task 6 uses tract.
10. **Spike code is not merged.** Task 1 pushes its probe to branch `ra-1-spike-code` for reference; only the research note and the spec amendments merge.
11. **Settled by Charles after Task 1 (spec §7.1, §14).** Task 1's verdict was NO-GO on first audio (1.60 s); Charles chose: **first chunk of each message ≤ 70 characters** at a natural break (sentence end, then `;:,`, then a word boundary, else a hard cut), later chunks 140/180; q8, 2 threads, `ort`. `chunk::FIRST_CHUNK = 70` and `chunks_for_message(text, limit)` (Task 11, test `first_chunk_is_short_at_a_break`); `kokoro_smoke::prints_first_chunk_time` (Task 6, gated). **Pre-render:** while an item plays, the runtime renders the first chunk of the next item (the next waiting `/tts`, else the narration slot) and keeps it keyed by that item's id; `SpeechCommand::Prerender { id, engine, rate, chunk }` and `SpeechCommand::DropPrerender { id }` (Task 12) — the core emits `DropPrerender` when that item is removed, dropped by the cap, deleted, or the queue is cleared or interrupted; a `Speak` whose id has a pre-render uses it for chunk 0 (Task 13, test `prerendered_first_chunk_is_used_and_dropped`). Nothing further ahead is rendered.
12. **Other Task 1 rulings stand (Charles):** eSpeak NG pinned at master `890071ff30` (byte-identical to `phonemizer` 1.2.1's data; GitHub archive as the source tarball); ONNX Runtime 1.32.0 from nuget.org (`Microsoft.ML.OnnxRuntime`, GitHub's repo answered 404); `th` → `th`; host allow-list `huggingface.co` plus any host under `.hf.co`.

---

## Review Focus

1. **A message's text leaks into a log, `Debug` or a test artefact** (every trigger, every engine, every failure path). Expected: lengths and timings only. Pinned: `item_and_command_debug_carry_no_text` (Task 12), `speech_logs_carry_no_text` (Task 13).
2. **The queue sticks:** a later chunk fails, the audio engine restarts, the model fails mid-utterance, the account logs out or is removed while its item plays or waits. Expected: the item ends with an event, the next one starts, `is_busy()` goes false when nothing is left, and a removed account's items are gone. Pinned: `every_failure_frees_the_speaker` and `logout_drops_that_accounts_items` (Task 12), `engine_restart_reports_failed` (Task 13).
3. **A flood:** 200 messages in a second with "Every channel", a `/tts` spam, a 4000-character message. Expected: at most 10 waiting plus one slot, memory bounded, synthesis never more than one chunk ahead, the UI thread never blocked. Pinned: `flood_stays_bounded` (Task 12), `synthesis_stays_one_chunk_ahead` (Task 13).
4. **Hostile text reaches C code or the chunker:** NUL, control characters, RTL marks, a 4000-character word, combining-mark stacks, Thai, only punctuation, only emoji. Expected: no panic, no FFI crash, the chunker always makes progress, nothing or something short is said. Pinned: `hostile_text_never_panics` (proptest, Tasks 5 and 11), `nul_and_controls_are_stripped_before_ffi` (Task 5).
5. **The download goes wrong:** quit mid-download, a corrupted cached file, a redirect to an unlisted host, plain HTTP, the disk fills. Expected: resume, re-fetch after the session-time hash check, refusal before the request, the matching status line, never a crash. Pinned: `redirect_off_the_list_is_refused` and `plain_http_is_refused` (Task 7), `corrupt_cache_is_refetched` and `low_disk_reports_disk_space` (Task 13).

## Dependency graph and waves

```text
Task ← depends on
1  ← —                 7  ← 1             13 ← 6, 7, 8, 9, 12
2  ← 1 (go)            8  ← 1             14 ← 13
3  ← 1                 9  ← 5             15 ← 12
4  ← 1 (only if ort)   10 ← 1             16 ← 14, 15
5  ← 3                 11 ← 2
6  ← 5, 4 (if ort)     12 ← 10, 11
```

| Wave | Tasks | What lands |
|---|---|---|
| 0 | 1 | the spike and the go/no-go |
| 1 | 2, 3, 4 | system text in core; eSpeak NG and ONNX Runtime archives, fetch and bundling |
| 2 | 5, 8, 10 | `fluxer-speech` eSpeak FFI and Kokoro text; `SourceId::Speech`; prefs 49/50 and the local table |
| 3 | 6, 7, 11 | the Kokoro session; the host allow-list; the formatter and chunker |
| 4 | 9, 12 | system voices; the core state machine |
| 5 | 13, 15 | the runtime; the settings UI |
| 6 | 14 | `/tts`, the menu, the devserver end to end |
| 7 | 16 | parity, licences, acceptance |

16 tasks, 1 spike.

## File structure

New:
- `docs/superpowers/research/2026-12-04-read-aloud-spike.md`
- `crates/fluxer-core/src/chat/system_text.rs`; `crates/fluxer-core/tests/chat_system_text.rs`
- `crates/fluxer-core/src/read_aloud/{mod.rs,voices.rs,locale.rs,format.rs,chunk.rs,rules.rs,machine.rs,settings.rs}`; `crates/fluxer-core/tests/{read_aloud_format,read_aloud_rules,read_aloud_machine,read_aloud_settings}.rs`
- `crates/fluxer-speech/{Cargo.toml,README.md,src/lib.rs,src/espeak.rs,src/kokoro/{mod.rs,text.rs,vocab.rs,session.rs},src/assets.rs,src/system/{mod.rs,espeak_voice.rs,winrt.rs,wav.rs}}`; `crates/fluxer-speech/tests/{phonemes,kokoro_smoke,espeak_voice,assets}.rs`
- `fixtures/kokoro/{phonemes.json,SOURCE}`; `tools/kokoro-fixtures/{generate.mjs,KokoroTtsPhonemes.ts,README.md}`
- `tools/espeak-ng/{build.sh,espeak-ng.lock,README.md}`; `.forgejo/workflows/espeak-ng.yaml`; `tools/onnxruntime/{onnxruntime.lock,repack.sh,README.md}`; `.forgejo/workflows/onnxruntime.yaml`; `xtask/src/{prebuilt.rs,espeak_ng.rs,onnxruntime.rs}`; `packaging/licenses/{espeak-ng,onnxruntime}/`
- `apps/fluxer/src/speech_rt.rs`; `apps/fluxer/tests/{read_aloud_audio,read_aloud_e2e}.rs`
- `docs/acceptance/read-aloud.md`

---

### Task 1: Spike — Kokoro q8 on ORT and tract, eSpeak NG data and voices, the unknowns

**Depends on:** — · **Crates:** none merged (probe on branch `ra-1-spike-code`)

**Files:**
- Create: `docs/superpowers/research/2026-12-04-read-aloud-spike.md` (*spike §n*)
- Modify: the spec, sections §7.1, §7.4, §8.1 and §14 (results written back, each changed line marked "Measured 2026-12-0x (plan Task 1)")
- Probe (not merged): a scratch crate under `~/src/fluxer-native-wt/ra-1/spike/`, outside the workspace, release profile, pushed to `ra-1-spike-code`

**Interfaces:**
- Consumes: nothing.
- Produces: the verdict **go** (with the runtime: `ort` or `tract`) or **no-go**; the ONNX Runtime version and its two Microsoft archive URLs and SHA-256s (Task 4); the eSpeak NG version `phonemizer` 1.2.1 embeds (Task 3); the Hugging Face CDN host list (Task 7); the WinRT `SpeakingRate` range (Task 9); the eSpeak NG voice for each of the 34 locales with a verdict (Tasks 3, 9); the data size (Task 3); the RSS of a loaded q8 session.

- [ ] **Step 1: Fetch inputs** into `~/src/fluxer-native-target/ra-1/`: the q8 model and `af_heart.bin` from the pinned revision (check both SHA-256s against the Global Constraints), and the fp32 `onnx/model.onnx` of the same revision for the no-go comparison; Microsoft's newest stable `onnxruntime-linux-x64-<v>.tgz`; the eSpeak NG release tarball matching `phonemizer` 1.2.1 (read the version from `~/src/fluxer-soundboard/fluxer_app/node_modules/phonemizer/dist/phonemizer.js`; record where it is stated).
- [ ] **Step 2: Build eSpeak NG** from that tarball in the `ubuntu:22.04` image (`--user "$(id -u):$(id -g)"`, the configure flags of spec §8.1), into the target dir. For each Fluxer locale in spec §8.1's table run `espeak-ng -v <voice> -q --ipa "<a short native sentence>"` and `espeak-ng -v <voice> -w <file>.wav "<same>"`; record per row: voice present, IPA non-empty, audio non-silent, notes (`ja` kanji, `th`). Measure the data for the shared files plus every `<lang>_dict` and `lang/` file: uncompressed, `tar.gz -9`, and `xz -9` (the AppImage's squashfs compressor). Over 25 MB uncompressed: record which `_listx` drops bring it under.
- [ ] **Step 3: Phonemize** the 140-character chunk `"Hello there! This is the natural voice of Flaxative, reading a message aloud at normal speed, to check how quickly it starts."` (pad or trim to exactly 140 characters; record the final text) with the kokoro-js steps of spec §6.2 (a direct port in the probe is fine), giving the token ids.
- [ ] **Step 4: Run `ort`** (`load-dynamic`, `init_from` the downloaded library, `intra_op_num_threads(2)`, `inter_op_num_threads(1)`, `session.intra_op.allow_spinning = "0"`) on the q8 model. Measure, 1 warm-up then median of 5: time from `run` call to waveform ready (= first audio for one chunk), audio seconds, RTF; session load time; RSS after load (`/proc/self/status` `VmRSS`); library file size. Same for fp32 at 2 threads.
- [ ] **Step 5: Run `tract-onnx` 0.23.10** on the q8 model (record the first unsupported op if it fails), and if it runs: the same numbers and the maximum absolute difference of its waveform against ORT's (tolerance: 1e-3 on the peak-normalised signal). Tract wins only under spec §7.1's three conditions.
- [ ] **Step 6: Look up, don't run:**
  - the hosts `huggingface.co/.../resolve/<rev>/onnx/model_quantized.onnx` redirects to (`curl -sI`, follow each `Location`, record every host);
  - `SpeechSynthesizerOptions.SpeakingRate`'s documented range (Microsoft Learn page, cited);
  - whether the official ONNX Runtime Linux build's newest required `GLIBC_` symbol is ≤ 2.35 (`objdump -T | grep GLIBC_ | sort -V | tail -1`);
  - `onnxruntime-win-x64-<v>.zip`'s URL and SHA-256 (download it, hash it, record).
- [ ] **Step 7: Write *spike §1–§6*** (ORT, tract, verdict, eSpeak NG voices table with the 34 rows, data size, the lookups) and the spec amendments. The verdict line reads exactly `GO with <ort|tract>` or `NO-GO`, followed by a table: runtime × model (q8, fp32) × first audio × RTF × load time × RSS.
- [ ] **Step 8: Commit** `spike: read aloud runtime, eSpeak NG voices and sizes` (research note and spec only); push `ra-1-spike-code` with the probe. **If NO-GO: stop.** Report the table to the orchestrator for Charles; no further task starts.

### Task 2: `fluxer-core::chat::system_text` — the system-message text moves to core

**Depends on:** 1 (go) · **Crates:** `fluxer-core`, `fluxer-ui` (a move between the two; no behaviour change)

**Files:**
- Create: `crates/fluxer-core/src/chat/system_text.rs`; `crates/fluxer-core/tests/chat_system_text.rs`
- Modify: `crates/fluxer-core/src/chat/mod.rs` (module); `crates/fluxer-ui/src/widgets/message_content/system.rs` (keeps `icon`, `content`, `words`, `strong`, the layout constants, and `icon_name(SystemIcon) -> IconName`, `icon_color(SystemIcon, &Theme) -> Option<Color>`; re-exports the moved items with `pub use fluxer_core::chat::system_text::*` so callers compile unchanged); `crates/fluxer-ui/src/widgets/message_row.rs` (`author_name`, `author_color` call core; `author_color` wraps with `rgb`); READMEs

**Interfaces:**
- Produces (Decision 5):
```rust
// fluxer_core::chat::system_text
pub const JOIN_MESSAGES: [&str; 17];  pub const SEE_ALL_THREADS: &str;  pub const JOIN_THE_CALL: &str;  pub const A_FEW_SECONDS: &str;
pub enum SystemIcon { Join, Pin, RecipientAdd, RecipientRemove, NameChange, IconChange, Call, MissedCall, ThreadCreated, FollowAdd }
pub enum Link { JumpToMessage { channel_id: Snowflake, message_id: Snowflake }, OpenPins(Snowflake), OpenThread(Snowflake), SeeAllThreads(Snowflake), JoinCall(Snowflake) }
pub enum Part { Text(String), User { user_id: Snowflake, name: String, color: Option<u32> }, Name(String), Link { label: String, link: Link } }
pub struct SystemModel { pub icon: SystemIcon, pub parts: Vec<Part> }
impl SystemModel { pub fn text(&self) -> String; }
pub fn model(app: &App, message: &Message, guild: Option<Snowflake>) -> Option<SystemModel>;
pub fn call_duration(seconds: u64) -> String;
pub fn join_message_index(id: Snowflake) -> usize;
pub fn is_thread_starter(message: &Message) -> bool;
pub fn author_name(app: &App, guild: Option<Snowflake>, author: &UserPartial) -> String;
pub fn author_color(app: &App, guild: Option<Snowflake>, user: Snowflake) -> Option<u32>;   // 0xRRGGBB, highest coloured role
```

- [ ] **Step 1: Failing tests** in `chat_system_text.rs`: `model_text_matches_ui_table` (the cases of `crates/fluxer-ui/tests/message_row_content.rs::system_message_strings_table`, asserted on `model(..).text()` in core: same strings); `user_part_carries_raw_role_color` (a member with roles coloured `0x00ff00` at position 2 and `0xff0000` at 1 → `Some(0x00ff00)`; no coloured role → `None`); `call_duration_units` (0 → "a few seconds", 61 → the original's minute form, as today's UI tests); `join_index_is_stable` (same id → same index, `< 17`).
- [ ] **Step 2–4:** FAIL → move (cut and paste, then fix imports; `iced::Color` only in the UI) → PASS → gate. The existing UI tests pass unchanged. **No existing golden changes** (the main session's container run).
- [ ] **Step 5: Commit** `refactor(core): system-message text builders move to chat::system_text`.

### Task 3: eSpeak NG archives — build, lock, fetch, bundle, notice

**Depends on:** 1 · **Crates:** `xtask`; workflows and tools

**Files:**
- Create: `tools/espeak-ng/build.sh` (`linux` | `windows`; Linux native shared `libespeak-ng.so.1`; Windows mingw-w64 shared `libespeak-ng.dll` plus `espeak-ng.lib` from a `.def` with `llvm-dlltool`, as `tools/ffmpeg/build.sh:17,106-120`; configure flags of spec §8.1; data compiled by the Linux build's own `espeak-ng`, then pruned to the shared files plus the dictionaries of *spike §4*'s table; a `buildinfo.txt` listing version, flags and the data files), `tools/espeak-ng/espeak-ng.lock` (version from *spike*, `source_url`, `source_sha256`, `revision = 1`, `[artifacts.linux-x86_64]` and `[artifacts.win-x64]`, as `ffmpeg.lock`), `tools/espeak-ng/README.md`, `.forgejo/workflows/espeak-ng.yaml` (as `ffmpeg.yaml`: `fluxer-linux` runner, `ubuntu:22.04` container, both targets, release `espeak-ng-<v>-r<n>` with the source tarball, prints the `[artifacts.*]` lines), `xtask/src/prebuilt.rs`, `xtask/src/espeak_ng.rs`, `packaging/licenses/espeak-ng/COPYING`
- Modify: `xtask/src/ffmpeg.rs` (uses `prebuilt`; behaviour unchanged), `xtask/src/main.rs` (`Cmd::EspeakNg { action, target, out_dir }`; `ci` fetches it next to FFmpeg, line 202; env `FLUXER_ESPEAK_NG_DIR`), `xtask/src/package.rs` and `xtask/src/package/libs.rs` (`LINUX_BUNDLED` += `libespeak-ng.so.1`, `WINDOWS_BUNDLED` += `libespeak-ng.dll`; data to `usr/share/flaxative/espeak-ng-data/` and `espeak-ng-data\`), the package checks (shared files and every `<lang>_dict` present), `xtask/src/package/notices.rs`, `deny.toml` (no change unless a crate declares GPL: Task 5 decides), `tools/ci/windows-build.ps1` if the Windows runner needs the fetch, READMEs

**Interfaces:**
- Produces:
```rust
// xtask/src/prebuilt.rs (Decision 8)
pub struct Artifact { pub url: String, pub sha256: String }
pub fn parse_artifacts(text: &str) -> Result<BTreeMap<String, Artifact>>;          // the [artifacts.<target>] tables
pub fn fetch_into(artifact: &Artifact, downloads: &Path, dir: &Path) -> Result<()>; // moved from ffmpeg.rs:375-450
// xtask/src/espeak_ng.rs
pub fn fetch(root: &Path, target: Target) -> Result<PathBuf>;   // <target dir>/espeak-ng/<v>-r<n>-<target>/{lib,espeak-ng-data}
pub const DATA_REQUIRED: &[&str];                               // phontab, phonindex, phondata, intonations, every <lang>_dict
```
- Runtime contract for Task 5: `FLUXER_ESPEAK_NG_DIR` points at the fetched dir in tests and `cargo run`; the packaged app finds the library by RUNPATH `$ORIGIN` / next to the exe, and the data at the packaged path.

- [ ] **Step 1: Failing tests** (xtask unit tests): `espeak_lock_parses` (the committed lock: version, two artifacts, 64-hex SHA-256s); `ffmpeg_lock_still_parses_identically` (the existing FFmpeg tests unchanged, plus `parse_artifacts` on `ffmpeg.lock` equals today's `Lock` artifacts); `bundled_lists_name_espeak` (`LINUX_BUNDLED` and `WINDOWS_BUNDLED` contain it); `package_check_refuses_missing_dict` (a staged data dir missing `fr_dict` fails with a message naming it); `notice_lists_espeak_ng` (the generated notices name eSpeak NG, GPL-3.0-or-later, and the source tarball URL).
- [ ] **Step 2: Build locally** with `tools/espeak-ng/build.sh linux` and `windows` in the `ubuntu:22.04` image into `~/src/fluxer-native-target/ra-3/`; check the `.so` needs no `GLIBC_` above 2.35 and the `.dll` exports `espeak_TextToPhonemes`.
- [ ] **Step 3:** Ask the orchestrator to dispatch `espeak-ng.yaml` (runner idle); commit the printed `[artifacts.*]` lines.
- [ ] **Step 4:** FAIL → implement → PASS → gate (CI fetches the archive on both runners).
- [ ] **Step 5: Commit** `build(espeak-ng): pinned eSpeak NG archives, fetch, bundling and notice`.

### Task 4: ONNX Runtime archives — mirror, lock, fetch, bundle, notice

**Depends on:** 1 (only if *spike* says `GO with ort`; otherwise this task is dropped) · **Crates:** `xtask`; workflows and tools

**Files:**
- Create: `tools/onnxruntime/onnxruntime.lock` (`version`, `[upstream.linux-x86_64]` / `[upstream.win-x64]` Microsoft URL and SHA-256 from *spike §6*, `revision = 1`, `[artifacts.*]` Forgejo URL and SHA-256), `tools/onnxruntime/repack.sh`, `tools/onnxruntime/README.md`, `.forgejo/workflows/onnxruntime.yaml` (Decision 9), `xtask/src/onnxruntime.rs`, `packaging/licenses/onnxruntime/{LICENSE,ThirdPartyNotices.txt}`
- Modify: `xtask/src/main.rs` (`Cmd::Onnxruntime`; `ci` fetches it; env `FLUXER_ORT_DYLIB`), `xtask/src/package/libs.rs` (`LINUX_BUNDLED` += `libonnxruntime.so.1.<minor>`, `WINDOWS_BUNDLED` += `onnxruntime.dll`), `xtask/src/package/notices.rs`, READMEs

**Interfaces:**
- Consumes: `xtask::prebuilt::{parse_artifacts, fetch_into}` (Task 3).
- Produces: `xtask::onnxruntime::fetch(root, target) -> Result<PathBuf>` (the library's path); env `FLUXER_ORT_DYLIB` for tests and `cargo run`; packaged path next to `flaxative.exe` / in `usr/lib/flaxative`.

- [ ] **Step 1: Failing tests:** `ort_lock_parses` (upstream and artifact tables, hex SHA-256s); `repack_keeps_only_lib_and_notices` (run `repack.sh` on a fixture archive of fake files → exactly the library, `LICENSE`, `ThirdPartyNotices.txt`); `bundled_lists_name_onnxruntime`; `notice_lists_onnxruntime_mit`.
- [ ] **Step 2:** Ask the orchestrator to dispatch `onnxruntime.yaml`; commit the `[artifacts.*]` lines.
- [ ] **Step 3–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `build(onnxruntime): mirrored ONNX Runtime archives, fetch, bundling and notice`.

### Task 5: `fluxer-speech` — eSpeak NG FFI and the Kokoro text pipeline

**Depends on:** 3 · **Crates:** `fluxer-speech` (new)

**Files:**
- Create: `crates/fluxer-speech/{Cargo.toml,README.md,src/lib.rs,src/espeak.rs,src/kokoro/mod.rs,src/kokoro/text.rs,src/kokoro/vocab.rs}`; `tools/kokoro-fixtures/{generate.mjs,KokoroTtsPhonemes.ts,README.md}` (the fork's file copied with its licence header; run by hand with Node against the fork's `phonemizer` 1.2.1); `fixtures/kokoro/{phonemes.json,SOURCE}`; `crates/fluxer-speech/tests/phonemes.rs`
- Modify: `Cargo.toml` (member), `xtask/src/package/notices.rs` (credits kokoro-js, Apache-2.0, as the module doc does), `deny.toml` (if `fluxer-speech` declares `GPL-3.0-or-later`, the exception next to `fluxer_markdown_parser` with spec §8.2's note; otherwise the crate is `AGPL-3.0-or-later` like the rest and no change), `xtask/src/main.rs` (`fluxer-speech` is not in `CORE_BANNED_CRATES`' reach: check `core isolation` still passes)

**Interfaces:**
- Consumes: the fetched eSpeak NG dir (Task 3, `FLUXER_ESPEAK_NG_DIR`).
- Produces:
```rust
// fluxer_speech::espeak — one per process; every call holds one global Mutex (spec §8.1 "Threads")
pub struct Espeak { /* private */ }
pub enum EspeakError { Library(String), Init(i32), Voice(String), Synth(i32) }   // Display without text
pub enum Flow { Continue, Abort }
impl Espeak {
    pub fn init(data_dir: &Path) -> Result<&'static Espeak, EspeakError>;   // AUDIO_OUTPUT_SYNCHRONOUS, no playback; idempotent
    pub fn sample_rate(&self) -> u32;
    pub fn phonemize(&self, voice: &str, text: &str) -> Result<String, EspeakError>;   // espeak_TextToPhonemes, espeakPHONEMES_IPA; lines joined by " "
    pub fn synth(&self, voice: &str, wpm: u32, text: &str, out: &mut dyn FnMut(&[i16]) -> Flow) -> Result<(), EspeakError>;
}
pub fn ffi_text(text: &str) -> CString;   // drops NUL and C0/C1 controls except \n and \t
// fluxer_speech::kokoro::text (spec §6.2, steps 1, 2, 4, 5, 6; Apache-2.0 kokoro-js credited in the module doc)
pub enum Accent { Us, Uk }  impl Accent { pub fn espeak_voice(self) -> &'static str; }   // "en-us" | "en"
pub enum Piece { Text(String), Punct(String) }
pub fn normalize(text: &str) -> String;
pub fn split(text: &str) -> Vec<Piece>;
pub fn postprocess(phonemes: &str, accent: Accent) -> String;
pub fn chunk_phonemes(phonemes: &str) -> Vec<String>;        // each ≤ 509 symbols, split at a space past half
pub fn tokens(phonemes: &str) -> Vec<i64>;                   // 114-symbol vocab, unknown dropped, 0 at both ends
pub fn phonemize(espeak: &Espeak, text: &str, accent: Accent) -> Result<Vec<String>, EspeakError>;  // normalise → split → eSpeak per text piece → postprocess → chunk
// fluxer_speech::kokoro::vocab
pub const VOCAB: [(char, i64); 114];
```

- [ ] **Step 1: Generate the fixtures** with `tools/kokoro-fixtures/generate.mjs` over spec §11.1's inputs, for `en-us` and `en-gb`: per input the normalised text, the phonemes, the chunks and the token ids. `SOURCE` names the fork commit, `phonemizer` 1.2.1, its eSpeak version (equal to `espeak-ng.lock`'s) and each file's SHA-256.
- [ ] **Step 2: Failing tests** in `phonemes.rs`:
  - `normalize_cases` (pure, no eSpeak): `$3.50` → the fork's money text, `£2.01`, `1985`, `2000s`, `10:05`, `1-2` → "1 to 2", `Dr.` → "Doctor", `U.S.A.`, `CEO's`, curly quotes, parentheses → `«»`, each equal to the fixture's normalised field;
  - `postprocess_cases` (pure): `ʲ`→`j`, `r`→`ɹ`, `x`→`k`, `ɬ`→`l`, the "kokoro" fix, `" z"` before punctuation, US-only `nˈaɪnti` → `nˈaɪndi`;
  - `vocab_has_114_symbols_and_pads`: `tokens("")` is `[0, 0]`; an unknown symbol is dropped;
  - `matches_kokoro_js` (needs eSpeak: reads `FLUXER_ESPEAK_NG_DIR`, set by `ci`): for every fixture input and accent, `phonemize` and `tokens` are byte-equal to the fixture; a mismatch prints a per-symbol diff;
  - `nul_and_controls_are_stripped_before_ffi` (**Review Focus 4**): `ffi_text("a\0b\u{7}c\u{85}")` is `"abc"`; `phonemize` of it does not panic;
  - `hostile_text_never_panics` (**Review Focus 4**, proptest, 256 cases): any `String` up to 4000 chars, plus fixed cases (4000-char word, RTL marks, 200 combining marks, Thai, only punctuation, only emoji) → `phonemize` returns `Ok` and every chunk ≤ 509 symbols.
- [ ] **Step 3–4:** FAIL → implement (hand-written `extern "C"` for the six functions of spec §8.1, no bindgen; `#[link(name = "espeak-ng")]` with the search path from `build.rs` reading `FLUXER_ESPEAK_NG_DIR`, the import library on Windows) → PASS → gate.
- [ ] **Step 5: Commit** `feat(speech): eSpeak NG FFI and the Kokoro text pipeline`.

### Task 6: `fluxer-speech` — the Kokoro session and the asset catalogue

**Depends on:** 5, and 4 if `ort` · **Crates:** `fluxer-speech`

**Files:**
- Create: `crates/fluxer-speech/src/kokoro/session.rs`, `crates/fluxer-speech/src/assets.rs`; `crates/fluxer-speech/tests/{kokoro_smoke,assets}.rs`
- Modify: `crates/fluxer-speech/Cargo.toml` (`ort = { version = "2.<x>", default-features = false, features = ["load-dynamic"] }`, or the workspace's `tract-onnx`), `Cargo.toml` (`[workspace.dependencies]`), `fixtures/kokoro/phonemes.json` (adds the kokoro-js waveform length for "Hello there." with `af_heart` at speed 1.0, produced by `generate.mjs`)

**Interfaces:**
- Consumes: `kokoro::text::{tokens, phonemize, Accent}` (Task 5); `FLUXER_ORT_DYLIB` (Task 4).
- Produces:
```rust
// fluxer_speech::kokoro::session
pub const SAMPLE_RATE: u32 = 24_000;
pub enum SessionError { Runtime(String), Model(String), Voice(String), Run(String) }
pub fn init_runtime(library: Option<&Path>) -> Result<(), SessionError>;   // ort::init_from(path); a no-op for tract
pub struct Session { /* private */ }
impl Session {
    pub fn load(model: &Path) -> Result<Session, SessionError>;           // 2 intra, 1 inter, no spinning
    pub fn intra_threads(&self) -> usize;
    pub fn synth(&mut self, tokens: &[i64], style: &[f32; 256], speed: f32) -> Result<Vec<f32>, SessionError>;  // speed clamped 0.5–2.0
}
pub struct VoiceTable { /* 510 rows */ }
impl VoiceTable {
    pub fn load(path: &Path) -> Result<VoiceTable, SessionError>;         // exactly 522,240 bytes, LE f32
    pub fn style(&self, phonemes: usize) -> &[f32; 256];                  // row min(phonemes, 509)
}
// fluxer_speech::assets
pub const BASE_URL: &str;
pub struct AssetSpec { pub path: &'static str, pub size: u64, pub sha256: [u8; 32] }
impl AssetSpec { pub fn url_on(&self, base: &Url) -> Url; pub fn file_name(&self) -> String; }   // "<sha256 hex>.onnx" | ".bin"
pub const MODEL: AssetSpec;
pub const VOICES: [(&str, AssetSpec); 12];     // KC:42 order, ids as Global Constraints
pub fn voice(id: &str) -> Option<&'static AssetSpec>;
pub struct Catalogue { pub base: Url, pub model: AssetSpec, pub voices: Vec<(&'static str, AssetSpec)> }
impl Catalogue { pub fn kokoro() -> Catalogue; }   // BASE_URL, MODEL, VOICES; tests build their own against wiremock
```

- [ ] **Step 1: Failing tests:**
  - `assets.rs`: `catalogue_matches_kc` (12 ids in order; every voice size 522,240; model size and SHA-256 as Global Constraints; URLs start with `BASE_URL`; file names are `<hex>.onnx`/`.bin`); `voice_table_rejects_wrong_size` (522,239 bytes → `Err`); `style_row_is_clamped` (`style(0)` row 0, `style(509)` and `style(5000)` row 509, from a synthetic table whose row *i* is filled with *i*).
  - `kokoro_smoke.rs`, `#[ignore = "needs the Kokoro q8 model; FLUXER_KOKORO_MODEL=<path>"]` (spec §11.2; also needs `FLUXER_KOKORO_VOICE=<af_heart.bin>`): `hello_there_sounds` (tokens of "Hello there." from the fixture, speed 1.0: length within ±10 % of the fixture's, RMS > 0.01, no NaN); `uses_two_threads` (`intra_threads() == 2`); `prints_rtf` (a 4 s sentence: prints first-audio and RTF, asserts nothing).
- [ ] **Step 2: Run the ignored tests once** with the files Task 1 fetched; paste the numbers into the PR.
- [ ] **Step 3–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(speech): Kokoro session and the asset catalogue`.

### Task 7: `fluxer-platform` — host allow-list and free-space check

**Depends on:** 1 (the CDN hosts) · **Crates:** `fluxer-platform`

**Files:**
- Modify: `crates/fluxer-platform/src/update/http.rs` (Decision 6), `crates/fluxer-platform/src/paths.rs` (`Paths::natural_voice_dir()`), a new `crates/fluxer-platform/src/disk.rs` (free space), README
- Test: `crates/fluxer-platform/tests/natural_voice_http.rs`

**Interfaces:**
- Produces:
```rust
pub struct HostPolicy { pub hosts: &'static [&'static str], pub https_only: bool }
pub const NATURAL_VOICE_HOSTS: HostPolicy;   // huggingface.co + the hosts of spike §6, https_only: true
impl UpdateHttp { pub fn with_hosts(user_agent: &str, policy: HostPolicy) -> Self; }   // no cookies, no Referer
pub enum DownloadError { /* existing */ , HostRefused }        // appended; the first URL off the list, before any request
impl Paths { pub fn natural_voice_dir(&self) -> PathBuf; }    // data_dir/natural-voice
pub fn free_bytes(dir: &Path) -> std::io::Result<u64>;        // statvfs / GetDiskFreeSpaceExW on the nearest existing ancestor
```

- [ ] **Step 1: Failing tests** (wiremock on `127.0.0.1`, `HostPolicy { hosts: &["127.0.0.1"], https_only: false }`, plus a second server on `localhost` playing the CDN):
  - `allowed_redirect_is_followed` (302 to the listed second host → body downloaded and verified);
  - `redirect_off_the_list_is_refused` (**Review Focus 5**: 302 to an unlisted host → `Err`, the second server sees no request);
  - `first_url_off_the_list_is_refused` (→ `HostRefused`, zero requests);
  - `plain_http_is_refused` (**Review Focus 5**: `https_only: true` and an `http://` URL → `HostRefused`);
  - `no_cookie_or_referer_sent` (the server records the headers; neither present after a `Set-Cookie` and a redirect);
  - `updater_policy_unchanged` (`UpdateHttp::new` still refuses a cross-origin redirect: the existing test, kept);
  - `free_bytes_of_a_missing_dir_reads_its_parent`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(platform): host allow-list for the natural voice download, free space`.

### Task 8: `fluxer-audio` — `SourceId::Speech` and `open_speech`

**Depends on:** 1 · **Crates:** `fluxer-audio`

**Files:**
- Modify: `crates/fluxer-audio/src/mixer.rs` (`SourceId::Speech`, appended), `crates/fluxer-audio/src/engine.rs` (`output_route`: `Speech` → `Sound`; `Command::OpenMedia(SourceId, SharedMedia)` replaces `OpenMedia(u64, …)`, and the engine's `media` map is keyed by `SourceId`; `open_speech`), `crates/fluxer-audio/src/media.rs` (`MediaAudio` holds its `SourceId`), README
- Test: `crates/fluxer-audio/tests/media.rs`

**Interfaces:**
- Produces:
```rust
// SourceId::Speech — one source; starts after one 10 ms frame like Media; no level ring
impl AudioEngine { pub fn open_speech(&self) -> MediaAudio; }   // opening again replaces the source, as open_media does
// MediaAudio::{push, played, queued, flush, set_gain, close} unchanged (push takes 48 kHz interleaved stereo i16, holds ≤ 500 ms)
```

- [ ] **Step 1: Failing tests** (`NullHost`, `advance`, `take_output`):
  - `speech_plays_on_the_sounds_device` (with `StreamOutput::Device(d)` set, pushed samples come out of `d`, not the output device; with `SameAsOutput`, out of the output device);
  - `speech_flush_is_silent_within_one_frame` (push 400 ms, advance 50 ms, `flush`, the next 10 ms frame is silence);
  - `open_speech_twice_replaces` (the first handle's pushes are ignored after the second open);
  - `media_sources_unchanged` (two `open_media` ids still mix independently: today's tests pass).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate (the exhaustive `output_route` makes the new arm compile-checked).
- [ ] **Step 5: Commit** `feat(audio): SourceId::Speech on the sounds route, open_speech`.

### Task 9: `fluxer-speech` — system voices: eSpeak NG voice and WinRT

**Depends on:** 5 · **Crates:** `fluxer-speech`

**Files:**
- Create: `crates/fluxer-speech/src/system/{mod.rs,espeak_voice.rs,winrt.rs,wav.rs}`; `crates/fluxer-speech/tests/espeak_voice.rs`
- Modify: `crates/fluxer-speech/Cargo.toml` (`windows` with `Media_SpeechSynthesis`, `Storage_Streams`, `Foundation` on `cfg(windows)`), `Cargo.toml` (the three features added to the workspace `windows` list, `:195`)

**Interfaces:**
- Consumes: `Espeak::{init, synth}` (Task 5).
- Produces:
```rust
// fluxer_speech::system
pub struct Pcm { pub rate: u32, pub channels: u16, pub samples: Vec<i16> }
pub fn espeak_voice_for(locale: &str) -> &'static str;     // spec §8.1 table; case- and '_'-insensitive; unknown and "th" → "en-us"
pub fn espeak_wpm(rate: f64) -> u32;                        // round(175 × rate), clamped 80–450
pub fn espeak_speak(espeak: &Espeak, locale: &str, rate: f64, text: &str, abort: &AtomicBool) -> Result<Pcm, EspeakError>;  // one 180-char chunk
pub fn decode_wav(bytes: &[u8]) -> Result<Pcm, WavError>;  // PCM16 RIFF, any rate, 1 or 2 channels
#[cfg(windows)] pub mod winrt {
    pub fn has_voice(locale: &str) -> bool;                  // a language match in AllVoices
    pub fn speak(locale: &str, rate: f64, text: &str) -> Result<Pcm, WinRtError>;   // voice: exact Language, else same language, else DefaultVoice; SpeakingRate = rate clamped 0.5–2.0
}
```

- [ ] **Step 1: Failing tests:**
  - `every_fluxer_locale_maps` (the 34 locales of spec §8.1 → the table's voice; `en-GB` → `en`, `en-US` → `en-us`, `es-419`, `pt-BR` → `pt-br`, `zh-CN`/`zh-TW` → `cmn`, `no` → `nb`, `sv-SE` → `sv`, `th` and `xx` → `en-us`; amended by *spike §4* for any voice it found missing);
  - `wpm_formula` (0.1 → 80, 1.0 → 175, 2.0 → 350, 3.0 → 450);
  - `bonjour_in_french` (needs the fetched data: `espeak_speak(.., "fr", 1.0, "bonjour", ..)` → rate = `Espeak::sample_rate()`, mono, ≥ 0.2 s, RMS above a floor);
  - `every_packaged_voice_speaks` (each distinct voice of the table says a short native word: non-empty audio; the voices *spike §4* marked broken are listed in an `EXPECTED_SILENT` const with the spike's reason);
  - `abort_stops_synthesis` (set `abort` from the callback after the first block → returns early with fewer samples than the full run);
  - `decode_wav_cases` (mono 22,050 and stereo 16,000 fixtures written by the test; a truncated header → `Err`, no panic).
  - Windows (compiles everywhere, runs on the Windows runner only, `#[cfg(windows)]`): `winrt_speaks_english` (`speak("en-US", 1.0, "hello")` → non-empty PCM). The PR lists for Charles: a French voice installed and not, Japanese, Thai.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(speech): system voices, eSpeak NG and WinRT`.

### Task 10: Prefs 49 and 50, the `[read_aloud]` table, the voice and locale rules

**Depends on:** 1 · **Crates:** `fluxer-proto`, `fluxer-core` (the prefs glue needs both; the proto half is two fields)

**Files:**
- Modify: `crates/fluxer-proto/src/prefs/accessibility.rs` (owns 49 `enable_tts_command` `optional bool` `VARINT` and 50 `tts_rate` `optional double` `I64`; the module table; `AccessibilityValues { enable_tts_command: bool /* absent = true */, tts_rate: f64 /* absent = 1.0 */ }`), `crates/fluxer-core/src/settings/queue.rs` (`PrefsMember::{EnableTtsCommand, TtsRate}`, `PrefsChange::{EnableTtsCommand(bool), TtsRate(f64)}`), `crates/fluxer-core/src/settings/accessibility.rs` (`values` clamps and snaps the rate), `crates/fluxer-core/src/settings/local.rs` (`ReadAloudLocal`, `ReadAloudKey`, `LocalChange::{NaturalVoice(bool), NarratorVoice(Option<NarratorVoice>), Narration(Narration)}`, `Tables.read_aloud`), `crates/fluxer-core/src/persist.rs` and `crates/fluxer-core/src/machine/settings.rs` (`LocalSettings.read_aloud`, `MachineSettings.read_aloud: Box<ReadAloudLocal>`, `split`/`join`)
- Create: `crates/fluxer-core/src/read_aloud/{mod.rs,voices.rs,locale.rs,settings.rs}` (`settings.rs`: the rate rules only; the table lives in `settings/local.rs`); `crates/fluxer-core/tests/read_aloud_settings.rs`

**Interfaces:**
- Produces:
```rust
// fluxer_core::read_aloud::voices (Decision 3)
pub enum Accent { Us, Uk }
pub enum NarratorVoice { AfHeart, AfBella, AfNicole, AfSarah, AfKore, AmMichael, AmFenrir, AmPuck, BfEmma, BfIsabella, BmGeorge, BmFable }
impl NarratorVoice { pub const ALL: [Self; 12]; pub fn id(self) -> &'static str; pub fn name(self) -> &'static str; pub fn accent(self) -> Accent;
                     pub fn parse(id: &str) -> Option<Self>; pub fn label(self) -> String; }   // "Heart · English (United States)"
// fluxer_core::read_aloud::locale (spec §6.1, Q4)
pub fn speech_locale(session: &Session) -> String;             // reuses report::locale (made pub(crate)): missing/empty → "en-US"
pub fn english_accent(locale: &str) -> Option<Accent>;         // en-gb → Uk; en, en-* → Us; else None ('_' = '-', any case)
pub fn resolve_voice(locale: &str, chosen: Option<NarratorVoice>) -> Option<NarratorVoice>;   // Decision 4
// fluxer_core::read_aloud::settings
pub const TTS_RATES: [f64; 5] = [0.1, 0.5, 1.0, 1.5, 2.0];
pub fn snap_rate(rate: f64) -> f64;                            // non-finite → 1.0; clamp 0.1–2.0; nearest preset (ties to the lower)
// fluxer_core::settings::local (next to AccessibilityLocal, spec §5.3)
pub enum Narration { EveryChannel, CurrentChannel, Never }     // stored "every_channel" | "current_channel" | "never"
pub struct ReadAloudLocal { pub natural_voice: bool, pub narrator_voice: Option<NarratorVoice>, pub narration: Narration }
// Default: true, Some(AfHeart), Never. Table "read_aloud"; each key written only when it differs from its default.
```

- [ ] **Step 1: Failing tests** in `read_aloud_settings.rs` and the proto's tests:
  - `fields_49_50_round_trip_keeping_unknowns` (decode a fixture with fields 49, 50 and an unknown field 99 → set rate 1.5 → encode keeps 99 byte for byte and 49 unchanged);
  - `absent_49_means_on`, `absent_50_means_one`;
  - `rate_snaps` (0.3 → 0.5, 0.29 → 0.1… as the nearest rule gives, 7.0 → 2.0, NaN → 1.0, 1.25 → 1.0);
  - `prefs_change_writes_only_the_member` (a `TtsRate(1.5)` write through the queue touches field 50 only);
  - `local_table_defaults_write_nothing` (a default `ReadAloudLocal` stores no key; `narration = CurrentChannel` stores one key);
  - `unknown_voice_id_reads_none` (`narrator_voice = "zz_nobody"` → `None`);
  - `resolve_voice_cases` (`("en-GB", None)` → `BfEmma`; `("en-US", None)` → `AfHeart`; `("en-GB", Some(AfHeart))` → `AfHeart`; `("fr", Some(AfHeart))` → `None`; `("EN_us", None)` → `AfHeart`);
  - `speech_locale_defaults` (no settings, `""`, `"fr"`).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): read-aloud settings, prefs 49 and 50, voices and locale`.

### Task 11: `fluxer-core::read_aloud` — what is said: formatter, sentences, chunks

**Depends on:** 2 · **Crates:** `fluxer-core`

**Files:**
- Create: `crates/fluxer-core/src/read_aloud/{format.rs,chunk.rs}`; `crates/fluxer-core/tests/read_aloud_format.rs`

**Interfaces:**
- Consumes: `chat::system_text::{model, author_name}` (Task 2); the lookups `notifications::plaintext` uses; `time::format` for `<t:…>`.
- Produces:
```rust
// fluxer_core::read_aloud::format (spec §3.5, §3.6; frames as Global Constraints)
pub fn clean(app: &App, content: &str, guild: Option<Snowflake>) -> String;          // message formatter steps 1–11, in order
pub fn utterance(app: &App, message: &Message, guild: Option<Snowflake>) -> Option<String>;  // the narration / /tts sentence; system types via system_text; None = say nothing
pub fn speak_message_text(app: &App, message: &Message, guild: Option<Snowflake>) -> Option<String>;  // effective content cleaned, no frame (spec §3.1 deviation)
pub const SAMPLE_LINE: &str;
// fluxer_core::read_aloud::chunk
pub const NATURAL_CHUNK: usize = 140;  pub const SYSTEM_CHUNK: usize = 180;  pub const SAMPLE_CAP: usize = 2000;
pub fn generic(text: &str, cap: Option<usize>) -> String;      // bare URL → its domain; collapse whitespace; cap at a word boundary
pub fn chunks(text: &str, limit: usize) -> Vec<String>;        // prefer . ! ? ; : , then a space, past limit/2; else a hard cut at limit
```

- [ ] **Step 1: Failing tests:**
  - `formatter_each_pattern`: one case per step of spec §3.6 — fenced code → " code block ", `||x||` → "spoiler", `<@1>` known → nickname, unknown → "unknown user", `<@&2>` → role name / "unknown role", `<#3>` → channel name / "unknown channel", `<:wave:4>` and `<a:wave:4>` → "emoji wave", `</ping:5>` → "slash ping", `<t:0:R>` → the formatted date with the original's style map, `` `x` ``, `[text](https://a.b)` → "text", `***a***`, `__a__`, `~~a~~`, leading `> ` and `# `/`-# ` dropped, whitespace collapsed;
  - `generic_step`: `see https://x.y/z now` → "see x.y now"; cap 10 on "hello wonderful world" → "hello"; Unicode emoji kept;
  - `sentences`: sticker only → "Ann sent a sticker"; 1 attachment / 3 attachments; embed only; blank with nothing → `None`; text → "Ann said: hi"; reply with the referenced message loaded → "Replying to Bob, Ann said: hi", not loaded → "Ann said: hi"; nickname used in a guild; a pin system message → the same text the message list shows (`system_text::model(..).text()`); a system type with no text → `None`;
  - `speak_message_has_no_frame`: content `<@1> hi` → "Ann hi"; a forward's first snapshot used when content is empty;
  - `chunking`: a 600-char paragraph at 140 → every chunk ≤ 140, split after punctuation where one exists past 70, concatenation equals the input modulo the split spaces; same at 180; `chunks("", 140)` is empty;
  - `hostile_text_never_panics` (**Review Focus 4**, proptest): any string up to 4000 chars → `clean`, `generic`, `chunks` terminate, every chunk ≤ limit, and no chunk is empty.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate.
- [ ] **Step 5: Commit** `feat(core): read-aloud formatter, sentences and chunks`.

### Task 12: `fluxer-core::read_aloud` — hearing rules and the machine-wide speaker

**Depends on:** 10, 11 · **Crates:** `fluxer-core`

**Files:**
- Create: `crates/fluxer-core/src/read_aloud/{rules.rs,machine.rs}`; `crates/fluxer-core/tests/{read_aloud_rules,read_aloud_machine}.rs`
- Modify: `crates/fluxer-core/src/machine/mod.rs` (`Machine.read_aloud: ReadAloud`), `machine/request.rs` (`MachineRequest::ReadAloud(ReadAloudRequest)`, `Debug` prints the variant and lengths), `machine/reduce.rs` (`apply_request` arm), `machine/scope.rs` (`CoreEvent::Speech` → Machine; `UserAction::ReadAloud(_)` → Machine; `Effect::Speech` → Machine), `effect.rs` (`Effect::Speech(SpeechCommand)`), `event.rs` (`CoreEvent::Speech(SpeechEvent)`, `UserAction::ReadAloud(ReadAloudAction)`), `app.rs` (after the reducers, next to `notification_for`: the account's `MessageCreate` / `MessageDelete` / `MessageDeleteBulk` / selected-channel change / its 49 or 50 change / logout → `ReadAloudRequest`s), the machine reducer for `SpeechEvent`, `ReadAloudAction`, `LocalChange` of the `[read_aloud]` table and self-deafen

**Interfaces:**
- Consumes: Task 10's `ReadAloudLocal`, `resolve_voice`, `speech_locale`, `english_accent`, `snap_rate`; Task 11's `utterance`, `speak_message_text`, `chunks`, `generic`, `SAMPLE_LINE`; `notif_settings::{is_muted, is_blocked}`; `machine.voice.local.self_deaf`; `machine.clock`.
- Produces:
```rust
// fluxer_core::read_aloud::rules (spec §3.3 with Q1, §3.4)
pub enum Hear { Tts, Narration { current_channel_only: bool } }
pub fn hear(view: &ClientView<'_>, from: AccountKey, message: &Message, narration: Narration) -> Option<Hear>;
// order: self-deafened → None; field 49 on ∧ message.tts → Tts (any channel, own echo included);
// own message → None; narration Every → someone else's; Current → someone else's in the viewed channel
// ("viewed" = notifications' looking_at_it without window_focused); then: blocked author, unknown channel,
// muted channel / parent category / guild / thread (notif_settings::is_muted and the thread rule of notifications.rs:12-16) → None.

// fluxer_core::read_aloud::machine (spec §4.1, §7.6, §9.2)
pub enum Kind { Manual, Tts, Narration { current_channel_only: bool } }
pub enum Source { Message { account: AccountKey, channel: Snowflake, message: Snowflake }, Manual { account: AccountKey, message: Snowflake }, Sample { account: AccountKey } }
pub struct Item { pub source: Source, pub kind: Kind, pub text: String, pub locale: String, pub rate: f64 }   // Debug: "Item(tts, 42 chars)"
pub enum ReadAloudRequest { Heard(Item), Deleted { account: AccountKey, messages: Vec<Snowflake> },
                            ChannelSelected { account: AccountKey, channel: Option<Snowflake> }, RateChanged { account: AccountKey }, LoggedOut(AccountKey) }
pub enum ReadAloudAction { SpeakMessage { channel_id: Snowflake, message_id: Snowflake }, StopSpeaking, PlaySample, StopSample, LeftTtsPanel }
pub enum NaturalFailure { Download, DiskSpace, Runtime }
pub enum NaturalState { Off, Idle, Fetching { done: u64, total: u64 }, Loading, Ready, Failed { at: Timestamp, why: NaturalFailure } }
pub enum SpeechEngine { Natural(NarratorVoice), System { locale: String } }
pub enum SpeechCommand { PrepareNatural { voice: NarratorVoice }, Speak { id: u64, engine: SpeechEngine, rate: f64, chunks: Vec<String> },
                         WaitForNatural { id: u64, after: Duration }, Stop { id: u64 }, UnloadNatural }   // Debug: no text
pub enum SpeechEvent { Progress { done: u64, total: u64 }, NaturalReady, NaturalFailed(NaturalFailure), WaitElapsed { id: u64 },
                       Finished { id: u64 }, Failed { id: u64, first_chunk: bool } }
pub struct ReadAloud { /* natural, speaking, tts_queue (≤ 10), narration slot, recent ring (10), pending wait, next id */ }
impl ReadAloud { pub fn is_busy(&self) -> bool;  pub fn sample_playing(&self) -> bool;  pub fn natural(&self) -> &NaturalState; }
pub const MAX_WAITING: usize = 10;  pub const MODEL_WAIT: Duration = Duration::from_secs(3);  pub const RETRY_AFTER: Duration = Duration::from_secs(300);
```
- Engine choice for an item (spec §7.6): `resolve_voice(locale, local.narrator_voice)` is `Some(v)` and `natural_voice` on and not `Failed` within `RETRY_AFTER` → natural: `Ready` → `Speak{Natural(v)}` with 140-char chunks; else emit `PrepareNatural` (unless fetching/loading) and `WaitForNatural{after: MODEL_WAIT}`, then on `NaturalReady` speak natural, on `WaitElapsed` speak `System{locale}` with 180-char chunks. `Failed{first_chunk: true}` of a natural item → the same text again as `System{locale}`.

- [ ] **Step 1: Failing tests** in `read_aloud_rules.rs` (two accounts built with the client test support; A in front viewing `#general`):
  - `gate_matrix` (table-driven; each row names inputs and the expected `Option<Hear>`): deafened; `/tts` in `#general`; `/tts` in an unviewed `#other` (**Q1**: `Tts`); `/tts` with 49 off and narration Never → `None`; with 49 off and narration Every → `Narration`; own `/tts` echo → `Tts`; own plain message → `None`; muted channel, muted category, muted guild, muted thread → `None` for `/tts` and narration; a DM not muted → `Tts`; blocked author → `None`; unknown channel → `None`; narration Current in `#other` → `None`, in `#general` → `Narration{current_channel_only: true}`; window unfocused still counts as viewing;
  - `each_account_uses_its_own_mutes_and_49` (B's mute does not affect A's message and the reverse; B not in front: B's `/tts` heard, B's narration Current never).
- [ ] **Step 2: Failing tests** in `read_aloud_machine.rs` (pure: drive `ReadAloud` with requests, actions and events, assert the emitted `SpeechCommand`s):
  - queue (**Q2**): `two_tts_play_in_full_in_order`; `eleventh_drops_oldest_waiting` (1 playing + 11 arrive → waiting ids are 2..=11 minus the oldest → exactly 10, the dropped one is the first waiting); `stop_speaking_clears_queue_and_slot`; `tts_cuts_off_narration`; `narration_waits_behind_tts`; `newer_narration_replaces_waiting`; `narration_interrupts_narration`; `sample_interrupts_and_queue_resumes` (an interrupted `/tts` is dropped, the next waiting one plays after the sample);
  - stops: `delete_waiting_removes_it`; `delete_playing_stops_and_next_starts`; `bulk_delete_including_playing`; `channel_switch_stops_only_current_channel_narration` (a `/tts` playing survives the switch); `deafen_clears_automatic_keeps_manual`; `rate_or_voice_change_stops_current_queue_continues`; `leaving_panel_stops_sample_only`;
  - dedupe: `recent_or_waiting_id_not_queued` (an id among the last 10 spoken, or waiting, is ignored);
  - engine: `english_ready_speaks_natural_140`; `not_ready_waits_then_system` (`PrepareNatural` + `WaitForNatural{3 s}` → `WaitElapsed` → `Speak{System{"en-US"}}` with 180-char chunks); `ready_within_wait_speaks_natural`; `first_chunk_failure_falls_back_to_system`; `later_chunk_failure_ends_item`; `failed_load_retries_after_five_minutes` (Fixed clock: at +4:59 → system without `PrepareNatural`; at +5:00 → `PrepareNatural`); `french_locale_speaks_system_fr`; `en_gb_unknown_voice_uses_emma`; `natural_off_unloads` (switching off emits `UnloadNatural` and sets `Off`); `switching_on_or_choosing_a_voice_prefetches` (`PrepareNatural` at once for either, spec §7.2; nothing at startup);
  - `every_failure_frees_the_speaker` (**Review Focus 2**: for `Failed{first_chunk: false}`, `NaturalFailed(_)` while waiting, and an unknown id's `Finished`, the queue advances and `is_busy()` ends false when empty);
  - `logout_drops_that_accounts_items` (**Review Focus 2**: B's waiting and playing items gone, A's kept);
  - `flood_stays_bounded` (**Review Focus 3**: 200 `/tts` and 200 narrations in one burst → at most 10 waiting + 1 slot + 1 playing; at most one `Speak` outstanding);
  - `item_and_command_debug_carry_no_text` (**Review Focus 1**: `format!("{:?}")` of an `Item`, a `Speak` and a `MachineRequest::ReadAloud` with the text "secret words" contains neither word);
  - `speak_message_uses_front_account_locale` and `sample_uses_rate_cap_and_front_locale` (the sample is `SAMPLE_LINE` through `generic(.., Some(SAMPLE_CAP))`, at the front account's snapped rate).
- [ ] **Step 3–4:** FAIL → implement → PASS → gate. **No existing golden changes.**
- [ ] **Step 5: Commit** `feat(core): read-aloud rules and the machine-wide speaker`.

### Task 13: `apps/fluxer` — `speech_rt`: download, session, synthesis, playback

**Depends on:** 6, 7, 8, 9, 12 · **Crates:** `apps/fluxer`

**Files:**
- Create: `apps/fluxer/src/speech_rt.rs`; `apps/fluxer/tests/read_aloud_audio.rs`
- Modify: `apps/fluxer/src/machine_rt.rs` (the `Effect::Speech` arm, `:227-240`), `apps/fluxer/src/lib.rs`, `apps/fluxer/Cargo.toml` (`fluxer-speech`), `xtask/src/main.rs` (`FLUXER_TTS_FORBID=1` set on every program `ci` runs, next to the other `*_FORBID`s, `:854`), README

**Interfaces:**
- Consumes: Tasks 6, 7, 8, 9 and 12 exactly as their Interfaces blocks state.
- Produces:
```rust
pub(crate) const FORBID_ENV: &str = "FLUXER_TTS_FORBID";
pub(crate) struct Pcm { pub rate: u32, pub samples: Vec<f32> }   // mono
pub(crate) trait Backend: Send {
    fn prepare(&mut self, voice: NarratorVoice, progress: &dyn Fn(u64, u64), cancel: &CancelToken) -> Result<(), NaturalFailure>;
    fn unload(&mut self);
    fn natural(&mut self, chunk: &str, voice: NarratorVoice, rate: f64, abort: &AtomicBool) -> Result<Pcm, SynthError>;
    fn system(&mut self, chunk: &str, locale: &str, rate: f64, abort: &AtomicBool) -> Result<Pcm, SynthError>;
}
pub(crate) struct SpeechRt { /* fluxer-tts thread, generation counter, MediaAudio of open_speech */ }
impl SpeechRt {
    pub(crate) fn new(engine: &AudioEngine, paths: &Paths, events: Sender<CoreEvent>) -> Self;            // RealBackend, or ForbiddenBackend under FORBID_ENV
    pub(crate) fn with_backend(engine: &AudioEngine, backend: Box<dyn Backend>, events: Sender<CoreEvent>) -> Self;  // tests
}
pub(crate) struct RealBackend { /* espeak, session, voice tables */ }
impl RealBackend {
    pub(crate) fn new(dir: PathBuf, catalogue: Catalogue, policy: HostPolicy, free_bytes: fn(&Path) -> io::Result<u64>) -> Self;
    pub(crate) fn execute(&mut self, command: SpeechCommand, output_percent: u8);
}
```
- Behaviour: one `fluxer-tts` thread, one job at a time; `Speak` synthesises chunk *n+1* while *n* drains (`MediaAudio::queued`), resamples with `Resampler::new(rate, 48_000, 1)` and duplicates to stereo i16; `Finished` when `played()` reaches the pushed total; `Stop` bumps the generation, sets `abort`, `flush`es; gain = output volume as chimes (`audio_rt.rs:268`); `prepare` checks `free_bytes ≥ 200 MB`, downloads `MODEL` and the voice through `Downloader` on `UpdateHttp::with_hosts(.., NATURAL_VOICE_HOSTS)` into `natural_voice_dir()`, re-hashes the model once, `init_runtime` + `Session::load`; progress events at most every 250 ms. `RealBackend::system` uses WinRT when `winrt::has_voice(locale)`, else eSpeak NG. Logs: lengths, ids and timings only.

- [ ] **Step 1: Failing tests** in `read_aloud_audio.rs` (`NullHost`, a fake `Backend` returning a 24 kHz sine of 0.5 s per chunk unless told to fail):
  - `natural_pcm_is_resampled_to_48k_stereo` (`take_output` length ≈ 2 × 2 × samples within one frame);
  - `plays_on_the_sounds_device` (`StreamOutput::Device` set → that device);
  - `stop_flushes_within_one_frame`;
  - `synthesis_stays_one_chunk_ahead` (**Review Focus 3**: a 10-chunk `Speak`; the fake records call times against `advance`: never more than one chunk synthesised beyond the playing one);
  - `finished_after_last_sample_played`;
  - `sample_interrupts` (a `Stop` then `Speak` → the old generation's late chunk is never pushed);
  - `first_chunk_failure_reports_first_chunk_true`, `later_failure_reports_false`;
  - `engine_restart_reports_failed` (**Review Focus 2**: the audio engine is closed mid-utterance → `Failed{id, ..}` arrives);
  - `download_progress_then_files_in_place` (`RealBackend` on a test `Catalogue` whose base is a wiremock server serving a 1 MiB fake model and a 522,240-byte voice with their SHA-256s: `Progress` events ≥ 250 ms apart, the files land as `natural-voice/<sha>.onnx` / `.bin`, and the fake model then fails to load as `NaturalFailed(Runtime)`, not `Download`); `Catalogue::kokoro()` is never fetched;
  - `corrupt_cache_is_refetched` (**Review Focus 5**: a cached model with the right size and wrong bytes → hashed at load, deleted, fetched again);
  - `low_disk_reports_disk_space` (**Review Focus 5**: an injected `free_bytes` of 100 MB → `NaturalFailed(DiskSpace)`, no request);
  - `forbid_env_refuses_everything` (under `FLUXER_TTS_FORBID=1`: `PrepareNatural` → `NaturalFailed(Runtime)` with zero requests; `Speak` → `Failed`);
  - `speech_logs_carry_no_text` (**Review Focus 1**: capture `tracing` at trace level during a speak, a failure and a download; the chunk text does not appear);
  - `catalogues_agree` (Decision 3: `NarratorVoice::ALL` ids equal `fluxer_speech::assets::VOICES` ids, in order);
  - `bonjour_through_the_mixer` (spec §11.3, real eSpeak NG from the fetched data: `System{locale: "fr"}` "bonjour" → non-silent 48 kHz output on the sounds route).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. The Windows PR checklist for Charles: the natural voice's first download and first speech; a French account; the sounds device.
- [ ] **Step 5: Commit** `feat(app): speech runtime — download, Kokoro, system voices, playback`.

### Task 14: `/tts` in the composer, the menu items, the devserver end to end

**Depends on:** 13 · **Crates:** `fluxer-core`, `fluxer-ui`, `fluxer-devserver`, `apps/fluxer` (tests); one feature across the send path, the menu and its proof

**Files:**
- Modify: `crates/fluxer-core/src/chat/composer.rs` (`ComposerEnv.tts_command: bool`; `send` parses `/tts`; the pending echo's `tts` at `:1045`), `crates/fluxer-core/src/messages.rs` (`:984`, the echo's `tts`), `crates/fluxer-core/src/chat/autocomplete.rs` (`commands` hides `/tts` without `SEND_TTS_MESSAGES` in the channel), `crates/fluxer-core/src/chat/actions.rs` (`MessageAction::{SpeakMessage, StopSpeaking}` after `CopyText` with its guard; the item is `StopSpeaking` while `app.machine.read_aloud.is_busy()`; remove "Speak message" from the left-out list in the doc at `:500`), `crates/fluxer-ui/src/screens/main/message_actions/mod.rs` (labels `:166`, icons `SpeakerHigh` / `SpeakerSlash`, actions `:425` → `UserAction::ReadAloud(..)`), `crates/fluxer-devserver/src/chat.rs` (`:1413`: keeps `tts` only with `SEND_TTS_MESSAGES`, aligned with the API's rule read in the fork's `fluxer_api`), `crates/fluxer-devserver/src/` (user settings `locale` settable in a scenario)
- Test: `crates/fluxer-core/tests/{chat_composer,chat_actions,chat_autocomplete}.rs`; `crates/fluxer-ui/tests/` (menu labels); `apps/fluxer/tests/read_aloud_e2e.rs`; new scenes `message_menu_speak`, `message_menu_stop_speaking` (code only)

**Interfaces:**
- Consumes: `ReadAloudAction`, `ReadAloud::is_busy` (Task 12); `SpeechRt::with_backend` (Task 13).
- Produces:
```rust
pub fn parse_tts(draft: &str) -> Option<&str>;   // fluxer_core::chat::composer: trim; "/tts " + non-blank rest → Some(rest)
```

- [ ] **Step 1: Failing tests:**
  - composer: `tts_parse_cases` (`"/tts hi"` → `Some("hi")`; `"  /tts  hi "` → `Some("hi")` trimmed as the original; `"/tts "`, `"/tts"`, `"/ttsx hi"` → `None`); `tts_on_sends_rest_with_flag` (request `content == "hi"`, `tts == true`, pending echo `tts == true`); `tts_off_sends_literal` (`content == "/tts hi"`, `tts` absent from the JSON); `tts_runs_mention_confirmation` (`/tts @everyone x` in a big guild asks first, as a plain send);
  - autocomplete: `tts_hidden_without_permission`, `tts_listed_with_permission`;
  - actions: `speak_after_copy_text`, `no_speak_without_text` (blank content, no forward), `stop_speaking_while_busy` (a waiting `/tts` counts), `speak_action_emits_read_aloud_user_action`;
  - devserver: `tts_kept_only_with_permission`;
  - e2e `read_aloud_e2e.rs` (devserver, two users and a guild, the recording fake backend, `FLUXER_TTS_FORBID=1`): each bullet of spec §11.4 as its own test — `tts_in_viewed_channel_spoken`, `tts_in_other_channel_spoken` (Q1), `muted_channel_category_guild_not_spoken`, `two_quick_tts_both_in_order` (Q2), `french_account_uses_system_fr` (Q4), `own_echo_spoken`, `delete_stops`, `switch_off_sends_literal_and_stops_hearing`, `speak_message_speaks_cleaned_text`.
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. List the two new scenes for the main session; existing goldens unchanged.
- [ ] **Step 5: Commit** `feat: /tts send and hear, Speak message, devserver end to end`.

### Task 15: Settings UI — Accessibility and Notifications "Text-to-speech"

**Depends on:** 12 · **Crates:** `fluxer-ui`, `fluxer-core` (`settings_tabs.rs` arms only)

**Files:**
- Modify: `crates/fluxer-ui/src/screens/settings/accessibility.rs` (drop `"tts"` from `folded`, `:242-244`; the section of spec §10.1 in the original's order), `crates/fluxer-ui/src/screens/settings/notifications.rs` (`NotificationsSection::TextToSpeech` for `"text-to-speech"`, spec §10.2; the callout's link opens Accessibility at `tts`), `crates/fluxer-ui/src/screens/settings/mod.rs` (`built()` arms, `:953`), `crates/fluxer-core/src/settings_tabs.rs` (`:335`, `:352` keep the sections; owner stays 16 in the parity data, the arms make them built), `crates/fluxer-ui/tests/screenshots.rs`, `crates/fluxer-ui/tests/screenshot_suite.rs` (`READ_ALOUD_SCREENS` with `read_aloud_screens_are_in_the_suite`), `docs/screenshots/README.md`
- Test: `crates/fluxer-ui/tests/settings_read_aloud.rs`

**Interfaces:**
- Consumes: `ReadAloudLocal`, `NarratorVoice::{ALL, label}`, `TTS_RATES`, `snap_rate`, `english_accent`, `speech_locale` (Task 10); `ReadAloud::{natural, sample_playing}`, `ReadAloudAction::{PlaySample, StopSample, LeftTtsPanel}`, `NaturalState`, `NaturalFailure` (Task 12).
- Produces: scenes `settings_accessibility_tts`, `settings_accessibility_tts_downloading` (42 %), `settings_accessibility_tts_other_language` (front account `locale = "fr"`, natural voice on), `settings_notifications_tts` (switch on, callout, radio on "Never automatically") — code only.

- [ ] **Step 1: Failing tests** (behaviour, besides the goldens):
  - `speed_shows_snapped_rate_and_writes_on_change` (synced 0.3 shows `x0.5`; nothing written on open; picking `x1.5` emits `PrefsChange::TtsRate(1.5)`);
  - `narrator_hidden_when_off_or_not_english` (natural off → no combobox; `fr` → no combobox and the "aren't available in your language" line);
  - `status_line_for_each_state` (`Fetching{42,100}` → "Downloading the voice model… 42%"; `Failed{Download}`, `Failed{DiskSpace}`, `Failed{Runtime}` → their lines; `Ready` → none);
  - `sample_button_toggles` (label "Silence sample" while `sample_playing()`; each emits its action; leaving the panel emits `LeftTtsPanel`);
  - `notifications_switch_writes_49_only_on_change`; `narration_radio_writes_local`; `callout_link_opens_accessibility_tts`;
  - `section_no_longer_placeholder` (Notifications → "text-to-speech" is built, not `placeholder.rs`).
- [ ] **Step 2–4:** FAIL → implement → PASS → gate. List the four scenes for the main session; existing goldens unchanged.
- [ ] **Step 5: Commit** `feat(ui): Text-to-speech settings in Accessibility and Notifications`.

### Task 16: Parity, licences, notices, acceptance

**Depends on:** 14, 15 · **Crates:** docs, `xtask` (notices only if Tasks 3/4 left gaps)

**Files:**
- Modify: `docs/parity/settings.toml` (`accessibility-natural-voice` → `done`; new `accessibility-tts-rate` (synced 50), `accessibility-narrator-voice`, `accessibility-tts-sample`, `notifications-tts-command` (synced 49; note: read from every unmuted channel, Q1, and the queue, Q2), `notifications-tts-narration`), `docs/parity/textchat.md:149`, `docs/parity/shell.md:113`, `docs/parity/usersettings.md:121,155,214,254` (done, with the Q1/Q2 notes), `README.md` "Licences" (`:190-206`: eSpeak NG GPL-3.0-or-later with the library names and the source tarball; ONNX Runtime MIT if used; Kokoro-82M model and voices Apache-2.0, downloaded at run time, not shipped), `docs/superpowers/specs/2026-12-04-fluxer-native-read-aloud-design.md` (status: implemented; any deviation found during the build, marked)
- Create: `docs/acceptance/read-aloud.md` (Charles's checklist: every Windows item the PRs listed; Linux AppImage first download and first speech; the `/tts` jokes in a real channel; the streamer's sounds device)

**Interfaces:**
- Consumes: everything above.
- Produces: #1239 and #928 closable.

- [ ] **Step 1:** `cargo xtask parity-check` fails on the missing rows → add them → passes.
- [ ] **Step 2:** Build both packages locally (`cargo xtask package` for Linux; the Windows package check on the runner) and confirm the package checks list `libespeak-ng`, the data files and (if `ort`) `onnxruntime`.
- [ ] **Step 3:** The gate; the main session's container run shows only the six new scenes added under `fixtures/golden` (`git diff --name-only origin/settings...origin/feat-read-aloud -- fixtures/golden` lists added files only).
- [ ] **Step 4: Commit** `docs: read aloud parity, licences and acceptance (closes #928)`; the orchestrator asks Charles to merge `feat-read-aloud`.
