# Fluxer Native — Voice design (sub-project 2)

Date: 2026-11-11
Status: written by the orchestrator under Charles's standing instruction to move on when a
sub-project's workflow completes. **Not yet reviewed by Charles.** Choices he may want to
overrule are listed in §12 and raised as `question` issues; none of them blocks the build.

Inputs: program overview, Foundation design, and the fork investigation in
`docs/superpowers/research/2026-11-11-voice-interop-facts.md` (cited below as *facts §n*).

## 1. Goal

A user of the native client can join a voice channel on `fluxer.forked.io`, talk and listen
alongside Electron, web and Android clients, see who is speaking, adjust per-user volume, use
the soundboard, and control all of it from a UI that looks like the original. Companion apps
get the real voice status over the local status API.

Not in this sub-project (built in the sub-project named): sending or watching screen shares
and stream audio (3), camera (5), global push-to-talk outside the focused window, tray and the
Mirabox bridge write operations (6), Kokoro TTS and the remaining settings panels (7).

## 2. Acceptance

1. Join, move between and leave guild voice channels; the Electron client shows the native
   user with correct mute/deaf icons, and the native client shows everyone else.
2. Two-way audio with an Electron client in the same channel, both directions intelligible,
   no echo with speakers at normal volume, under 150 ms added latency on a LAN.
3. Mute, deafen, server mute/deafen and "suppress" behave as in the original (facts §3):
   deafen implies mute, deafened clients receive no microphone audio.
4. Speaking rings on avatars in the sidebar and the call view, for self and others.
5. Per-user volume 0–200 % with the original gain curve, local mute, persisted.
6. Soundboard: open the picker, play a sound, hear others' sounds, favourites, cooldown on
   HTTP 429, upload/rename/delete with the fork's limits. Entrance sounds play.
7. A screen sharer in the same channel is **not** pushed to the compatibility codecs by the
   native client being present (codec advertisement, facts §6).
8. Device selection, input/output volume, noise suppression, echo cancellation, automatic
   gain, voice-activity gate and push-to-talk (window focused) work and persist.
9. DM calls: ring, incoming-call prompt, accept, decline, hang up.
10. `GET 127.0.0.1:21863/status` returns the same payload shape the Electron app produces.
11. Losing the network for 10 s reconnects without user action; a 600 s token expiry does not
    drop the call.
12. `cargo xtask ci` green on both runners; an interop test against a real `livekit-server`
    v1.12.0 runs on the Linux runner.

Items 1–2, 6–7 and 9 need the live instance and a second client; no agent has credentials, so
those are verified by Charles from a release build (checklist in the acceptance task). All
other behaviour is covered by tests against fakes, fixtures and the local LiveKit server.

## 3. Architecture

```
fluxer-ui ──CoreEvent──▶ fluxer-core ──Effect::Voice(VoiceCommand)──▶ apps/fluxer runtime
    ▲                        ▲                                            │
    └──── &App ──────────────┴──CoreEvent::Voice(VoiceEvent)──────────────┤
                                                                           ▼
                                           fluxer-voice (LiveKit room)  ◀─▶  fluxer-audio (devices, DSP, mixer)
```

- **`fluxer-core::voice`** owns every decision: voice states, the connection state machine,
  what to subscribe to, gains, when a chime or a sound plays. No I/O, as before.
- **`fluxer-voice`** (new crate) is transport: one LiveKit room, driven by commands, reporting
  events. It does not know about guilds or settings.
- **`fluxer-audio`** (new crate) is local sound: devices, capture, the microphone DSP chain,
  the playback mixer, clip decoding. It has no network code and does not depend on LiveKit.
- **`apps/fluxer`** connects them: capture frames → DSP → `fluxer-voice`; remote audio frames
  → mixer; executes `VoiceCommand`s; turns the other crates' callbacks into `CoreEvent`s.

The port types (`VoiceCommand`, `VoiceEvent`, `AudioCommand`, `AudioEvent`) are defined in
`fluxer-core::voice::port`. `fluxer-voice` depends on `fluxer-core` for those types only;
`fluxer-audio` depends on neither (the runtime translates), so it stays reusable for screen
share audio in sub-project 3.

### 3.1 Dependencies (new)

| Crate | Use | Notes |
|---|---|---|
| `livekit` (+ `libwebrtc`, `livekit-api` not needed) | SFU client | Rust SDK; downloads a prebuilt WebRTC at build time. Pin the exact version in `Cargo.lock`; record the WebRTC build it fetched in the crate README. Must talk to server v1.12.0 through the `/livekit` path prefix (facts §10) — covered by a test. |
| `cpal` | Audio devices | ALSA on Linux (PipeWire and PulseAudio expose ALSA devices), WASAPI on Windows. |
| `nnnoiseless` | RNNoise in pure Rust | Default noise suppression backend, as in the original. |
| `rubato` | Resampling | Device rate ↔ 48 kHz. |
| `symphonia` | Decode mp3/ogg/m4a/wav clips | Soundboard, entrance sounds, chimes. |
| `ringbuf` | Lock-free audio queues | Between device callbacks and worker threads. |

Before adding any of these, the owning task checks the current API on docs.rs; the plan names
what is needed, not exact signatures. If the LiveKit SDK exposes WebRTC's audio processing
module, echo cancellation and automatic gain use it; otherwise see §12 Q3.

## 4. Protocol (`fluxer-proto`)

Everything in this section is typed from facts §1, §5, §6 with a fixture each.

- Op 4 payload `VoiceStateUpdateParams { guild_id, channel_id, self_mute, self_deaf,
  self_video, self_stream, viewer_stream_keys, connection_id }`. The client never sends `p2p`.
- Dispatches: `VOICE_STATE_UPDATE` (`VoiceState`), `VOICE_SERVER_UPDATE` (SFU form; the P2P
  form deserialises to a variant the client ignores), `CALL_CREATE/UPDATE/DELETE`,
  `GUILD_SOUNDBOARD_SOUND_CREATE/UPDATE/DELETE`, `VOICE_CHANNEL_EFFECT_SEND`,
  `ENTRANCE_SOUND_PLAY`, gateway error op 12 voice codes. `READY`/guild payloads gain their
  `voice_states` arrays.
- REST models: `SoundboardSound`, `RtcRegion`, `CallEligibility`, entrance-sound types.
- `fluxer_proto::rtc`: the data-channel messages of topic `fluxer.rtc.codec-negotiation.v1`
  (op 1 `SelectProtocol`, op 14 `SessionUpdate`) with the validation limits of facts §6.
- `IdentifyProperties.e2ee_capable` becomes a field the caller sets (see §8).

## 5. Core (`fluxer-core::voice`)

### 5.1 State

```rust
pub struct Voice {
    pub states: VoiceStates,            // every known VoiceState, by guild/channel/connection
    pub connection: VoiceConnection,    // this client's own connection
    pub local: LocalVoiceState,         // self mute/deaf, persisted
    pub settings: VoiceSettings,        // facts §8, persisted
    pub volumes: ParticipantVolumes,    // per-user volume + local mute, persisted
    pub soundboard: Soundboard,         // sounds per guild, favourites, cooldown, listener prefs
    pub calls: Calls,                   // DM calls, ringing
    pub devices: AudioDevices,          // last list reported by the runtime
    pub live: LiveRoom,                 // participants in the LiveKit room: speaking, tracks, rtt
}

pub enum VoiceConnection {
    Idle,
    AwaitingServer { guild_id, channel_id, since: TimerId },   // op 4 sent
    Connecting { target, connection_id, endpoint },            // VOICE_SERVER_UPDATE received
    Connected { target, connection_id, since: Timestamp },
    Reconnecting { target, connection_id },
    Failed { target, reason: VoiceFailure },                   // "Connection failed · Try again"
}
```

### 5.2 Rules (each is a reducer test)

- Join: op 4 with `connection_id: null` → wait up to 15 s for `VOICE_SERVER_UPDATE` → emit
  `VoiceCommand::Connect { url, token, e2ee_key }`. Timeout or gateway error 12 → `Failed`.
- Leave: `VoiceCommand::Disconnect`, then op 4 with `channel_id: null` (facts §1 leave form).
- Move: op 4 with the new channel and the same `connection_id`; the new
  `VOICE_SERVER_UPDATE` reconnects the room.
- A `VOICE_STATE_UPDATE` for our own `connection_id` with `channel_id: null` (kicked, moved by
  a moderator, channel deleted) ends or retargets the connection.
- Gateway reconnect while in voice: after `READY`/`RESUMED`, re-send op 4 with the current
  `connection_id`; the room stays up meanwhile.
- A fresh `VOICE_SERVER_UPDATE` for the current connection (token refresh, region change)
  replaces the room connection without leaving.
- Effective mute = server mute ∨ server deaf ∨ suppress ∨ self mute ∨ self deaf; effective
  deaf = server deaf ∨ self deaf. The microphone track is muted, not unpublished.
- Subscription policy: microphone tracks subscribed iff not effectively deaf and the user is
  not locally muted; other sources never (until sub-projects 3 and 5).
- Gain for a remote user = curve(user volume) × output volume (facts §3 curve, exact).
- Speaking (display) = LiveKit active speaker ∨ local level detector, and not while the user
  shows as muted. Self speaking comes from the post-gate microphone level.
- Chimes: join/leave of others in my channel (2000 ms duplicate window), my own join (`user-join`
  when the room of a fresh join is connected, also while deafened), my own move (`user-move` at
  the click, not while deafened; no join sound after it), mute, unmute, deafen, undeafen,
  disconnect (whenever a room had been asked for) — emitted as `AudioCommand::PlayChime`.
  Added in #1527 (not in the original): someone else in my channel starting a stream
  (`self_stream` off → on while they stay: `stream-start`) or ending it (on → off:
  `stream-stop`), under the join/leave rules (not for the channel's first snapshot, other
  channels, unchanged states or my own connection; a streamer leaving plays the leave sound
  alone), each with its own switch.
- Soundboard: `VOICE_CHANNEL_EFFECT_SEND` → play unless disabled, sender muted for soundboard,
  or deafened; gain = sound volume × soundboard volume × output volume, capped at 3. The sender
  is shown speaking for the clip duration + 80 ms. 429 → cooldown from `retry_after`
  (2000 ms fallback). Favourites: up to 100 keys `"<guild|default>:<sound>"`, stored locally
  (syncing them to the server's user preferences is listed in the parity file as later work).
- Entrance sounds: after connect, POST the user's selected entrance sound; play others'
  `ENTRANCE_SOUND_PLAY` after the join chime.
- Codec advertisement: on connect, on each participant joining, on reconnect, and once in
  reply to each identity's first advertisement, publish op 1 with opus encode+decode and every
  video codec `encode:false, decode:false`. (Sub-project 3 flips the decode flags.)
- Push-to-talk: while the transmit mode is PTT, self-mute follows the key (release delay
  20–2000 ms). The key is captured by the window in this sub-project.
- Status payload: `selectors::voice_status(&App) -> Option<VoiceStatusPayload>` with the
  merge and sort rules of facts §9.

### 5.3 Port

```rust
pub enum VoiceCommand {
    Connect { url: Url, token: SecretString, e2ee_key: Option<SecretString> },
    Disconnect,
    SetMicrophoneMuted(bool),
    SetSubscribed { identity: String, source: TrackSource, subscribed: bool },
    PublishData { topic: String, payload: Vec<u8>, reliable: bool },
}
pub enum VoiceEvent {
    Connected, Reconnecting, Reconnected,
    Disconnected { reason: DisconnectReason },
    ConnectFailed { error: String },
    ParticipantJoined { identity: String }, ParticipantLeft { identity: String },
    TrackPublished { identity: String, sid: String, source: TrackSource },
    TrackUnpublished { identity: String, sid: String },
    TrackMuted { identity: String, sid: String, muted: bool },
    ActiveSpeakers(Vec<String>),
    Data { identity: String, topic: String, payload: Vec<u8> },
    Rtt(Duration),
    E2eeState { identity: String, ok: bool },
}
pub enum AudioCommand {
    RefreshDevices, SetInputDevice(DeviceId), SetOutputDevice(DeviceId),
    StartCapture(CaptureConfig), StopCapture, SetCaptureConfig(CaptureConfig),
    SetGain { source: PlaybackSource, gain: f32 },
    PlayClip { clip: ClipRef, gain: f32, tag: ClipTag }, PlayChime(Chime),
    StartMicTest, StopMicTest,
}
pub enum AudioEvent {
    Devices(AudioDevices), DeviceLost { input: bool },
    LocalLevel { rms: f32, gate_open: bool },         // ~20 Hz
    RemoteLevels(Vec<(String, f32)>),                 // ~20 Hz, by identity
    ClipFinished { tag: ClipTag }, Error(String),
}
```

`Effect::Voice(VoiceCommand)`, `Effect::Audio(AudioCommand)`, `CoreEvent::Voice(VoiceEvent)`,
`CoreEvent::Audio(AudioEvent)` are added; all existing variants stay.

## 6. `fluxer-audio`

- **Frames:** 48 kHz, 10 ms, `i16`, mono for the microphone (stereo when "stereo microphone"
  is on and the bitrate allows it, facts §3), stereo for playback.
- **Capture chain:** device → resample → echo cancellation → noise suppression (`rnnoise`
  default; `none`) → voice-activity gate (auto noise floor or manual threshold, attack 5 ms,
  release 20 ms, hold 180 ms, 10 ms lookahead; off in studio mode and for stereo capture) →
  input volume 0–200 % → soft clip → level meter → out. Constants from facts §3.
  The original's other suppression backends (`speex`, `gtcrn`, `deep_filter`, `gate`,
  `standard`) appear in the settings UI as in the original; choosing one the native client
  does not implement falls back to `rnnoise` and the parity file records each as missing.
- **Mixer:** one playback stream; sources are remote participants (by identity) and clips;
  per-source gain; soft clip on the sum; a jitter-tolerant queue per source (drop to catch up
  beyond 120 ms). Remote level meters use the detector constants of facts §4.
- **Clips:** decode with `symphonia` to 48 kHz stereo; LRU of 32 decoded clips; chimes are
  bundled files copied from the fork's sound assets.
- **Devices:** `AudioHost` trait with a `cpal` implementation and a `NullHost` (a virtual
  clock, sine source, capture sink) used by every test and by the devserver mode, so CI needs
  no sound card. Default-device changes and device loss are reported, and capture/playback
  restart on the new default.
- Real-time rule: device callbacks never lock, allocate or log.

## 7. `fluxer-voice`

`VoiceSession::spawn(events: mpsc::Sender<VoiceEvent>) -> VoiceHandle`; the handle takes
`VoiceCommand`s, `push_microphone(frame)` and yields remote audio frames per identity.

- Connect with auto-subscribe **off**; keep the endpoint's path prefix; publish one
  microphone track from a native audio source immediately, muted, with the original's options
  (RED on, DTX off, bitrate = channel bitrate clamped 8–510 kbit/s).
- Subscribed remote audio tracks are exposed as 48 kHz frames tagged with the participant
  identity; the session never plays audio itself.
- Reports active speakers, track and participant changes, signal RTT every 2 s, data packets.
- Reconnection is the SDK's; a full failure surfaces as `Disconnected` and the core decides.
- The LiveKit types stay inside this crate (`rtc.rs`); the rest is a small state machine
  tested against a fake room, as `fluxer-gateway` does for the socket.
- Interop test (Linux runner only, `FLUXER_LIVEKIT_TESTS=1`): start `livekit-server` v1.12.0
  in dev mode behind a path-prefix reverse proxy, connect two sessions, assert that a 440 Hz
  tone published by one arrives at the other, that a data message on the negotiation topic
  round-trips, and that muting and unsubscribing stop the audio.

## 8. End-to-end encryption

LiveKit shared-key E2EE as the original does it (facts §2): key = UTF-8 bytes of the
`e2ee_key` string, PBKDF2-SHA-256, salt `LKFrameEncryptionKey`, ratchet window 0. Implemented
in `fluxer-voice` and covered by the interop test between two native sessions.

Whether the native frames interoperate with the JS client cannot be tested without the live
instance. Therefore `e2ee_capable` is sent as `false` by default and switched by a local
setting ("advanced → experimental"); with it off the client behaves exactly like today's
non-capable clients, and a channel that requires E2EE shows the server's
`VOICE_E2EE_REQUIRED` error as a clear message. Charles's guild does not have the
`VOICE_E2EE` feature, so day-to-day use is unaffected (§12 Q1).

## 9. UI (`fluxer-ui`)

Cloned from the components listed in facts §7; each screen has a screenshot test and a
side-by-side reference in its PR.

- **Sidebar:** participants under each voice channel (avatar, name, mute/deaf/video/stream
  icons, device icon, speaking ring), user count, grouped devices, collapsed-category avatars.
- **Voice connection panel** (above the user area): state line ("Connecting…", "Voice
  connected", "Reconnecting…", "Connection failed" with Try again / Dismiss), channel name,
  ping, disconnect; details popout with ping graph, duration, endpoint, participants.
- **User area controls:** mute, deafen, settings — with the original's tooltips and states.
- **Call view** (voice channel selected): grid of avatar tiles with speaking ring and state
  icons, compact view, the control bar (soundboard, mute, deafen, disabled camera and screen
  share buttons with "coming in a later version" tooltips, disconnect).
- **Soundboard popout:** search, favourites row, sounds three per row grouped by guild,
  upload button, emoji over the sender's tile when a sound plays.
- **Participant context menu:** user volume slider, mute playback, mute soundboard, entrance
  sound mute/volume, and moderation (server mute, server deafen, disconnect, move to) gated by
  permissions. Items that belong to later sub-projects are omitted, not disabled.
- **Incoming call prompt** and the DM header call button.
- **Settings → Voice & Video:** devices, input/output volume, processing mode
  (voice/studio/custom) with its controls, push-to-talk and release delay, microphone test
  with level meter, entrance sound, soundboard toggle and volume, show connection IDs.
  Screen-share and camera controls stay placeholders with their parity entries.

## 10. Runtime, devserver, status API, packaging

- `apps/fluxer` owns one `VoiceHandle` and one audio engine, executes the two new effect
  kinds, and forwards level events at most 20 times a second. It calls
  `StatusApi::publish(selectors::voice_status(&app))` after every `apply`.
- `fluxer-devserver` gains a `voice` scenario: voice states, a `VOICE_SERVER_UPDATE` pointing
  at a fake endpoint, scripted speaking and soundboard events — enough for every screenshot
  and UI test without LiveKit. With `--devserver voice` the runtime uses a scripted fake
  session and the `NullHost`.
- Release artifacts bundle whatever shared libraries the LiveKit SDK needs; `cargo deny`
  licences are extended only for crates this spec names.
- CI: the Windows runner's disk is small enough to have filled once (#51); the voice crates
  add a large native dependency, so the packaging task measures the target dir and adjusts
  the cleanup threshold.

## 11. Testing

| Layer | How |
|---|---|
| Protocol | Fixture round-trips; spec contract test for the new REST paths. |
| Core | Reducer tests for every rule in §5.2; property test: any event order leaves `VoiceConnection` in a valid state and never panics. |
| Audio | DSP unit tests on synthetic signals (gate timing, gain curve values, soft clip bounds, resampler length); mixer and clip tests on `NullHost`. |
| Voice | State machine against a fake room; LiveKit interop test on Linux. |
| UI | Headless widget tests and screenshot tests per screen. |
| Whole app | Devserver `voice` scenario: join, speak, mute, soundboard, leave, asserted on snapshots. |
| Live | Charles's checklist (acceptance task): Electron ↔ native audio both ways, soundboard both ways, screen sharer keeps its codec, DM call. |

## 12. Questions for Charles (non-blocking; recommended choice is what gets built)

- **Q1 — E2EE advertisement.** Built but off by default until verified against the Electron
  client on the live instance. Alternative: on by default.
- **Q2 — Global push-to-talk.** In this sub-project the key works while the window is
  focused; system-wide capture arrives with the desktop shell (6). Alternative: pull the
  fork's input-hook crate forward into Voice.
- **Q3 — Echo cancellation.** Use WebRTC's audio processing through the LiveKit SDK if it is
  exposed; if not, ship without echo cancellation in this sub-project (headset use is fine,
  speakers echo) and open a follow-up. Alternative: add a separate AEC dependency.
- **Q4 — Noise suppression backends.** Only `rnnoise` and `none` are implemented now; the
  others fall back to `rnnoise`. Alternative: port more backends in this sub-project.
- **Q5 — Favourites sync.** Soundboard favourites are stored locally; syncing with the
  server-side user preferences (so they match the Electron app) is deferred to Text chat's
  user-settings work. Alternative: do it now.
