# Fluxer Native — Audio devices and PipeWire sources design

Date: 2026-11-12
Status: written by the orchestrator after Charles asked for "the audio device filter/pipewire".
**Not yet reviewed by Charles.** Open choices are in §9.

Closes the gaps of #220 (voice device lists), #233 (Linux "Audio sources" and "Audio settings"
submenus of the stream settings menu) and the parts of #225 that block them. Built as Text chat
Tasks 49–53 (`docs/superpowers/plans/2026-11-12-textchat.md`, "Audio devices and PipeWire"),
independent of text chat.

Inputs: `origin/textchat` at cfbc399; the fork at `~/src/fluxer-soundboard` (read-only), cited
as `app/` = `fluxer_app/src/features/voice/`, `desk/` = `fluxer_desktop/`; `cpal` 0.18.2 and
`pipewire` 0.10.1 sources under `~/.cargo/registry/src/index.crates.io-*/`.

## 1. What the original does

**Device lists** (Settings → Voice & video → Input and output). The Electron app lists what
Chromium's `enumerateDevices()` returns; on Linux Chromium asks PulseAudio (PipeWire's
`pipewire-pulse`), so the list is one entry per sink (outputs) or source (inputs) with its
description, and no ALSA PCM names. Then `app/utils/VoiceDeviceManager.ts`:
- drops the client's own virtual devices: labels containing `fluxer-screen-share`,
  `fluxer screen share`, `fluxer-direct-capture`, `fluxer direct capture`
  (`INTERNAL_VIRTUAL_AUDIO_DEVICE_LABELS`, `:53-63`, applied at `:703-708`);
- strips a USB id suffix ` (1b3f:2008)` from labels (`cleanAudioDeviceLabel`, `:120,140`);
- puts a synthetic `default` entry first, labelled on the desktop app "Linux default
  (&lt;endpoint&gt;)" / "Windows default (…)" / "macOS default (…)", where the endpoint is the
  current default device's label (`formatVoiceAudioDeviceLabel`,
  `app/utils/VoiceMessageDescriptors.ts:24-35,300-312`);
- sorts: default route, then the system-default device, then by label (`sortDevices`, `:65-79`);
  de-duplicates by id (`dedupeAudioDeviceInfos`).
The stored choice is a device id or `'default'`; a missing device falls back to the default.

**"Audio sources" submenu** (`app/components/AudioSourcePickerLinux.tsx`,
`app/utils/LinuxAudioSourceRules.ts`). Shown on Linux while stream sound is captured and the
PipeWire bridge is available. It asks the desktop for the PipeWire inventory (`virtmic:list`,
`desk/src/main/LinuxAudioCapture.ts:43-58,134-155`): every routable node, projected to 14
properties (`media.class`, `media.name`, `media.title`, `node.name`, `node.nick`,
`node.description`, `node.virtual`, `device.id`, `application.name`,
`application.process.binary`, `application.process.id`, `pipewire.sec.pid`, `client.id`,
`object.serial`), minus the client's own nodes (`FluxerAudioIdentity.ts:78-91`). The app maps
each node to menu items (`mapLinuxAudioNodeToItems`): playback streams by `application.name`;
with "Granular selection" also by `node.name` / binary, a `(pid)` item, a `[media.name]` item and
a `[media.class]` item; with "Device selection" every `Audio/Sink` as a target pattern
`{fluxer.target.objects: "<serial>\n<node.name>", fluxer.display.name: …}`; "Ignore virtual"
hides `node.virtual=true`. Items are de-duplicated; selected patterns no longer listed stay in
the menu (`withSelectedLinuxAudioSources`). The submenu: "Capture" (radios "Entire system
audio", "None"), "Include apps" (checkboxes; checking sets mode `specific`, unchecking the last
sets `system`), "Exclude from system" (only in `system` mode), "Refresh audio sources". Its label
is "Audio sources: &lt;summary&gt;" — "No audio", "Entire system", the one source's name,
"Custom", or "N apps" (`ScreenShareAudioSummary.ts:114-168`). Patterns go to the routing rule
after dropping `fluxer.display.*` keys and, for app patterns without the preserve flag, the
volatile keys `application.process.id`, `pipewire.sec.pid`, `client.id`, `object.serial`
(`toNativeLinuxAudioPatterns`).

**"Audio settings" submenu** (`StreamSettingsMenuContent.tsx:1068-1170`): seven checkboxes on
the stored `linuxAudioCapture*` flags — Only speakers (default on), Only default speakers (on),
Ignore input media (on), Ignore virtual (off), Ignore hardware devices (on), Granular selection
(off), Device selection (off). Turning "Ignore hardware devices" on turns "Device selection" off
and the reverse.

## 2. What the native client does today

- `fluxer-audio::CpalHost` lists `cpal::default_host()` devices: ALSA on Linux, so every PCM
  (`hw:`, `plughw:`, `front:`, `surround51:`, `dmix:` …) of every card (#220). I/O goes through
  ALSA too (the `pipewire`/`pulse` PCM for the default).
- `fluxer-core` already has the plumbing: `AudioEvent::Devices(AudioDevices)`,
  `VoiceSettings::{input_device, output_device}: DeviceId`, the fallback to `'default'` for a
  device not listed (`Voice::usable`), and the dropdowns (`fluxer-ui` `voice_video/devices.rs`).
- Stream audio routing is ported (`fluxer-capture::pipewire_audio`), but the store sends
  `AudioRule::default()` for every share (`voice/stream/golive.rs:343-360`): the stored
  `audio_source_mode`, include and exclude lists are not applied, and the seven flags are not
  stored. `list_applications` is not reachable through the trait (#225.1) and returns a lossy
  `AudioApp`.

## 3. Design

### 3.1 Device lists (#220) — `fluxer-audio`

On Linux, when a PipeWire daemon answers, `CpalHost` uses PipeWire for both halves:

- **Listing**: a registry snapshot (one round trip, 2 s deadline enforced by a loop timer so the
  thread always ends) of the nodes and of the `default` metadata. Pure filter
  `pipewire_devices::devices_from_nodes`:
  outputs = `media.class` `Audio/Sink` or `Audio/Duplex`; inputs = `Audio/Source`,
  `Audio/Source/Virtual`, `Audio/Duplex`; never monitors (PipeWire has no monitor nodes; a sink
  is never offered as an input), never `node.hidden=true`, never the client's own
  (`node.name` starting `fluxer-native-stream-audio-`, or a description matching the
  original's internal labels or `Fluxer Native Stream Audio`). Id `pipewire:<node.name>` (cpal's
  `DeviceId` text form; stable across reboots for ALSA and Bluetooth nodes). Name
  `node.description` ∥ `node.nick` ∥ `node.name`, USB id suffix stripped. `is_default` from
  `default.audio.sink` / `default.audio.source` (`{"name":"…"}`). De-duplicated by id.
- **I/O**: cpal 0.18's PipeWire host (feature `pipewire`, same `pipewire` 0.10 crate as
  `fluxer-capture`). A chosen id opens that node (`device_by_id`, re-creating the host when
  the node appeared after it was made); `'default'` opens cpal's synthetic default device,
  which follows WirePlumber's default when it changes, as Chromium's `default` does.
- **Fallback**: no daemon, or `FLUXER_AUDIO_HOST=alsa`: ALSA as today, list filtered to
  `default`, `pipewire`, `pulse` and one `sysdefault:CARD=…` per card.
- **Change detection**: unchanged (compare snapshots every 3 s, `HostEvent::DevicesChanged`).
- Windows/macOS: unchanged (WASAPI/CoreAudio through cpal).

**libwebrtc's PipeWire stubs.** In any binary that links libwebrtc, `pw_*` calls land in its
static stubs until `webrtc::InitializePipeWire()` ran (`fluxer-capture`
`pipewire_audio/mod.rs:212-236`). `fluxer-audio` must not declare that symbol (its own tests do
not link libwebrtc), so `CpalHost::with_pipewire_init(init: fn() -> bool)` takes the initialiser
and calls it before any PipeWire use; `CpalHost::new()` uses plain `pipewire::init`. The app
passes `fluxer_capture::initialize_pipewire` (#225.7 moves the extern into
`fluxer-capture/src/desktop/rtc.rs` and exports it).

### 3.2 Display (#220) — `fluxer-ui`

`voice_video/devices.rs` keeps the "Default" option first, labelled "Linux default (X)" /
"Windows default (X)" / "macOS default (X)" (X = the listed default device; bare when none),
then the system-default device, then the rest by name (case-insensitive). Stored ids are
plain data; an old ALSA id is simply not listed, so the existing fallback shows and uses the
default and the choice is kept (no migration needed; picking a device overwrites it).

### 3.3 Audio sources (#233) — protocol-free, three crates

- `fluxer-capture` (#225.1): `StreamAudioCapturer::list_targets(&mut self) ->
  Result<Vec<AudioTarget>, CaptureError>` (default: `Unsupported`; PipeWire: the routable
  nodes of a snapshot minus the client's own (`SelfIdentity`) and its private sink, projected to
  the 14 fields; fake backend: a fixed list). `AudioTarget { props: BTreeMap<String, String> }`.
  The rule gains `AppMatch::Props(BTreeMap)` (an include pattern, verbatim minus
  `fluxer.display.*`) and `AudioRule.exclude: Vec<BTreeMap>` (never-route patterns). WASAPI
  ignores both (Windows has its own menu).
- `fluxer-core` holds data only: `CaptureCommand::ListAudioTargets`,
  `CaptureEvent::AudioTargets(Option<Vec<AudioNode>>)` (`None` = no PipeWire: hide the submenu),
  `Streams::audio_targets: AudioTargets::{NotAsked, Loading, Unavailable, Listed(Vec<AudioNode>)}`,
  `UserAction::RefreshAudioSources`. The ports of `mapLinuxAudioNodeToItems`,
  `withSelectedLinuxAudioSources`, `uniqueLinuxAudioSourceItems`, `toNativeLinuxAudioPatterns`
  and the summary are pure functions in `voice::stream::audio_sources`. The seven flags are
  stored as `VideoSettings::linux_capture: LinuxAudioCapture` with the original's defaults and
  persisted like the other video settings (old files load with defaults). `stream_audio_rule`
  builds the rule from the settings for a screen share (`none` → no stream audio; `specific`
  with routable patterns → `Applications(Props…)`; otherwise `System` with
  `exclude` = the exclude list; flags from `linux_capture`). Window shares keep today's rule.
- `fluxer-ui` renders both submenus in `screenshare/settings_menu.rs` from the store, writing
  `VoiceSettingChange::{AudioSourceMode, AudioIncludeSources, AudioExcludeSources,
  LinuxAudioCapture(..)}`; opening the menu or "Refresh audio sources" sends
  `RefreshAudioSources`.
- `apps/fluxer` answers `ListAudioTargets` on the capture thread (`list_targets`, ≤ 2 s) and
  converts the new rule fields.

Events: `RefreshAudioSources` → `Effect::Capture(ListAudioTargets)` (state `Loading`) →
`CoreEvent::Capture(CaptureEvent::AudioTargets(..))` → `Listed`/`Unavailable`. A setting change
while live re-sends `CaptureCommand::Update` with the new rule (the existing path).

## 4. Settings persistence

Device ids: unchanged keys, new values `pipewire:<node.name>` on Linux. Stream audio: new keys
`linux_audio_capture_{only_speakers,only_default_speakers,ignore_input_media,ignore_virtual,
ignore_devices,granular_select,device_select}` next to `screen_share_audio_source_mode`; absent
keys take the defaults of §1. Include/exclude patterns keep their existing encoding
(`AudioSourceMatch`, separators U+001E/U+001F); `fluxer.target.objects` values contain `\n`,
which that encoding keeps — a round-trip test pins it.

## 5. Tests

- Pure logic everywhere CI runs: node-list filters (`fluxer-audio`), node → item mapping,
  summary, pattern normalisation, rule building (`fluxer-core`), routing of `Props`/`exclude`
  (`fluxer-capture`), menu models and screenshots (`fluxer-ui`), with property maps as input.
- PipeWire-dependent tests only with `FLUXER_CAPTURE_TESTS=1` (capture) or
  `FLUXER_AUDIO_DEVICE_TESTS=1` (audio devices, as today); they return early otherwise. CI needs
  no PipeWire daemon (it already builds against the PPA's libpipewire headers).

## 6. Not done here

- #223 (stream audio published mono): no fix without forking `livekit` 0.10.1
  (`AddTrackRequest` never sets `stereo`/`TfStereo`, `TrackPublishOptions` has no field, and
  there is no hook on the publisher's answer). That is a dependency-policy choice the issue
  leaves to Charles (option 2) and is unrelated to device lists.
- #225 items 2 (recompute cost), 3 (PID set fixed at start), 4 (silent sink loss),
  5 (per-buffer allocation): they affect a running stream-audio session, not listing or device
  selection.
- The "Shared window audio" radio (window-scope choice) and the device-share
  "Microphone (device)" item: the native client has no window-audio scope choice and no capture
  devices yet (Screen share spec §1).
- New-device alerts (`voice-video-new-device-alerts`, #142).

## 7. Crate placement summary

| Crate | Change |
|---|---|
| `fluxer-capture` | `list_targets`, `AudioTarget`, `AppMatch::Props`, `AudioRule.exclude`, exported `initialize_pipewire`, list-thread deadline |
| `fluxer-audio` | PipeWire listing (`pipewire` dep, Linux), cpal `pipewire` feature, ALSA fallback filter, `with_pipewire_init` |
| `fluxer-core` | ports, `AudioTargets`, `LinuxAudioCapture` settings, pure mapping, rule building |
| `fluxer-ui` | both submenus, default label and sort |
| `apps/fluxer` | initialiser order, `ListAudioTargets`, rule conversion |

## 8. Risks

- cpal's PipeWire host is new in 0.18: latency or format surprises. Mitigation: the
  `FLUXER_AUDIO_HOST=alsa` escape hatch and the existing device-loss fallback; Charles tests
  the mic test and a call on his desktop before merge.
- Turning on cpal's `pipewire` feature enables `pipewire/v0_3_53` for the whole workspace
  (feature unification). CI builds against the PPA's 1.0 headers, so it compiles; Ubuntu
  22.04's stock 0.3.48 would not (already true for `fluxer-capture`).
- The libwebrtc stub ordering (§3.1): a missed initialiser call jumps to address 0. The app
  task adds a test that the Linux voice backend is built through `with_pipewire_init`.
- Our own playback/capture streams become PipeWire nodes of this process: the stream-audio
  self-exclusion already matches by PID tree.

## 9. Open choices for Charles

1. PipeWire I/O through cpal's host (proposed) vs. PipeWire listing with ALSA I/O through the
   `pipewire` PCM (no target-node selection without ALSA config tricks).
2. ALSA fallback list: `default` + `pipewire`/`pulse` + one `sysdefault` per card (proposed).
