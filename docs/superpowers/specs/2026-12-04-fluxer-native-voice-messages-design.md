# Fluxer Native — Voice messages design (sub-project 15)

Date: 2026-12-04. Status: **Approved by Charles, 2026-12-04.**
**Amended 2026-12-04 (coordinator):** Q1–Q4 settled as our calls (§15); a failed or
cancelled voice upload has its own path (§9.2); a slowmode-blocked send is disabled, not
queued (§5.7). **Q5 settled by Charles on 2026-12-04:** the call is muted while a voice
message records, a deviation from the original (§6.1).
**Amended 2026-12-05 (Charles):** no mic button on desktop, as in the original. Flaxative is
desktop-only, so a voice message is recorded only in the modal, opened from the plus menu and
Ctrl+Alt+V (§5.1, §15 Q1). The button's rules are gone from this design; §3.2 still describes
the original's mobile recorder, for reference.
Tracking issue #1238 ("User settings follow-up 15: Voice messages"). Proposed in the Settings
spec §4.2 (`2026-11-22-fluxer-native-settings-design.md:335-341`) and row 15 of the program
overview (`2026-11-11-fluxer-native-program-overview.md:70`).

Decisions are marked like this:
- **[Charles]**: Charles decided it (2026-12-04), and it is binding.
- **[our call]**: this design chose it. Charles may overrule it; the questions that need him
  are in §15.

Paths:
- "Original" means the web client at `~/src/fluxer-soundboard/fluxer_app` (`ba98441b4`, read
  only). Its paths start at `src/features/` unless they say otherwise. Server paths start at
  `~/src/fluxer-soundboard/`.
- Client paths are relative to `origin/settings` at `86286426f`.

Evidence: every claim about the original or the client was read in the source at those
commits. Things nobody could verify without a machine or a browser are marked
*(unverified)* and listed again in §14.

---

## 0. Decided

Charles, 2026-12-04 **[Charles]**:

- **Parity with the web app.** Hold the mic button to record and release to send. Drag up to
  lock, then send or discard from the lock. Show a live waveform and a timer. Respect the
  server limit `max_voice_message_duration` (fallback 1200 s) and the minimum send duration.
  Add the plus menu's "Send voice message" and the keybind Ctrl+Alt+V.
  *Amended 2026-12-05 (Charles): no mic button on desktop, as in the original; the plus menu
  and Ctrl+Alt+V open the modal, which is the original desktop app's way (§5.1).*
- **Recording is not blocked during a call.** It shares the microphone with the call the way
  the original does (§3.6).
- **The call is muted while a voice message records** (Charles, 2026-12-04, answering Q5;
  a deviation from the original). This is the normal self-mute, so the others see the mute
  icon. The previous mute state comes back exactly afterwards, push-to-talk sends nothing to
  the call meanwhile, and "Muted while recording" is shown (§6.1).
- **File format: AAC in `.m4a`**, as the original's preferred `audio/mp4` path. It is encoded
  by Flaxative's bundled FFmpeg with FFmpeg's native `aac` encoder and an `mp4`/`ipod` muxer.
  The license must stay LGPL, so libfdk is not used. Two formats were rejected:
  - Opus/Ogg through a library: iOS and Safari cannot play it.
  - WAV: 115 MB for 20 minutes.

  This supersedes "Opus in Ogg" in the issue text and in the Settings spec §4.2. The plan's
  parity task corrects those two lines (§12).

### Five findings that change the picture (read before §5)

1. **The hold-to-record button is the original's mobile UI.**
   - It is drawn only when `isMobile` (`channel/components/textarea/TextareaButtons.tsx:188-207`).
   - On desktop, both the plus menu item and Ctrl+Alt+V open a different UI: a **modal
     composer** (`voice/components/VoiceMessageComposerModal.tsx`). The modal records, stops,
     trims with two handles, previews and then sends.
   - This design first built **both**: the button Charles asked for, and the modal behind the
     menu item and the keybind. On 2026-12-05 Charles dropped the button: Flaxative is
     desktop-only, so only the modal is built, as in the original desktop app (§5.1, §15 Q1).
2. **The original's desktop modal uploads WAV.** It sends `voice-message.wav`: 16-bit mono at
   the context rate, cut to the selection (`VoiceMessageComposerModal.tsx:496-500`). Only the
   mobile recorder uploads `.m4a`, and only when the browser records `audio/mp4`. Flaxative
   uses AAC/m4a for both paths **[Charles]**; for the modal this deviates from the original
   (§13).
3. **The archives already contain the AAC encoder and the mp4 muxer.** Revision 1 has
   `--enable-encoder=mpeg4,aac` and `--enable-muxer=mp4` "for the test clips only"
   (`tools/ffmpeg/configure-flags.txt:31-33`). Only the `ipod` muxer (the `.m4a` brand) is
   missing. So r3 is a one-word change plus a comment, and the work does not have to wait for
   it (§7.3; §15 Q2: build on `mp4`, r3 adds `ipod` after w3-ci).
4. **The microphone has a single consumer.** `AudioEngine::start_capture` "replaces the
   previous receiver" (`crates/fluxer-audio/src/engine.rs:370-378`). Recording during a call
   therefore needs a second tap on the engine (§6).
5. **The player draws no waveform yet.** A voice message is shown with the ordinary audio card
   (`docs/parity/dailyuse.md:337`, "Partial … (#635)"). #635 is folded in as the last task **[our call]** (§5.8).

## 1. Goal

From the composer of any text channel or DM where the user may send messages and attach
files, the user records their voice and sends it as a voice message. On every client, the
message plays as a voice message. As in the original desktop app, there is one way in: **the
modal** (the original's desktop composer), opened by the plus menu's "Send voice message" or
Ctrl+Alt+V. There is no mic button on desktop (§5.1).
- Recording starts at once and shows a scrolling live waveform and an `m:ss.t` timer.
- Stop leads to review: a trimmable waveform, Play/Pause, Re-record, then Send.
- A selection shorter than 0.5 s cannot be sent.

It produces one AAC-LC `.m4a` file, upload it through the existing attachment pipeline
(presigned or multipart), and send a message with:
- `flags: VOICE_MESSAGE`;
- empty content;
- one attachment carrying `duration` (whole seconds) and `waveform` (base64), computed
  exactly as the original computes them (§3.4).

### Non-goals

- **A voice-message setting.** The original has none.
- **Recording in a thread draft or in a forum post's first message.** The original refuses
  both: `draftChannelId != null` (`LexicalChannelTextareaContent.tsx:1050, 1131`).
- **Transcription, speed changes on send, or re-encoding received files.**
- **Opus, Ogg or WAV output** **[Charles]**.

## 2. Acceptance

Charles's checklist is `docs/acceptance/voice-messages.md`, written by the last task. In
short:

1. In a text channel, the modal (plus menu → "Send voice message") records 3 s; Stop and Send
   send a voice message. In the web app (Chrome, and Safari on iOS if he has one at hand),
   the message plays as a voice message with a waveform and "0:03".
2. A selection shorter than half a second cannot be sent: "Selection must be at least 0.5s."
   and Send stays greyed.
3. Cancel (or ×, or Escape), while recording or in review, discards the recording; nothing is
   sent.
4. Plus menu → "Send voice message" (with the hint "Ctrl+Alt+V") and Ctrl+Alt+V while typing
   both open the "Voice message" modal, which records at once. Stop, trim with the handles,
   Play, Re-record and Send all work. The sent file is the trimmed part.
5. In a voice call, recording works (§6.1):
   - while he records, a second account in the call sees him muted and hears nothing, even
     with push-to-talk held, and his user area shows "Muted while recording";
   - afterwards he is unmuted again, or still muted if he was muted before;
   - if he presses mute or unmute during the recording, that choice is what he has afterwards.
6. In a channel without Attach Files: the plus menu item is greyed with "You can't upload files
   in this channel." and Ctrl+Alt+V does nothing.
7. With the microphone unplugged or unavailable, the modal shows "Microphone access was
   denied. Enable it in your system settings and try again." with "Start recording".
8. With a limit of 60 s set on the instance, the modal stops by itself at 1:00 and goes to
   review (§5.4).
9. Logging out mid-recording sends nothing and leaves no file behind in the cache directory
   (§8).
10. With the network cut during the upload, the voice message shows as failed. "Try again"
    after reconnecting sends it as a voice message (waveform and duration intact). Dismissing
    a failed one leaves no file behind, and nothing appears in the composer.
11. In a slowmode channel, right after a message: the modal's Send is greyed with "Slowmode
    is active (m:ss)" and becomes usable when it ends.
12. Voice messages, his own and those sent from the web app, show 32 waveform bars in
    Flaxative's player (§5.8).

## 3. The original, pinned down

### 3.1 Constants (`packages/constants/src/VoiceMessageConstants.ts:3-9`)

| Constant | Value | Used for |
|---|---|---|
| `VOICE_MESSAGE_HOLD_TOOLTIP_DURATION_MS` | 2000 | how long the hold hint and the error tooltips stay |
| `VOICE_MESSAGE_MIN_SEND_DURATION_MS` | 500 | below this, release discards; the modal's minimum selection |
| `VOICE_MESSAGE_RECORDING_TICK_MS` | 120 | timer refresh of the mic recorder |
| `VOICE_MESSAGE_WAVEFORM_BAR_COUNT` | 24 | live bars of the mic recorder |
| `VOICE_MESSAGE_WAVEFORM_UPDATE_INTERVAL_MS` | 70 | live bar refresh |
| `VOICE_MESSAGE_LOCK_DRAG_MIN_VERTICAL_DELTA_PX` | 52 | upward drag that previews the lock |
| `VOICE_MESSAGE_LOCK_DRAG_MAX_HORIZONTAL_DELTA_PX` | 96 | the drag may stray this far sideways |

The modal's own constants (`VoiceMessageComposerModal.tsx:94-97`):

| Constant | Value |
|---|---|
| `MAX_LIVE_BARS` | 600 |
| `ANALYSER_SAMPLE_INTERVAL_MS` | 60 |
| `MIN_DURATION_SECONDS` | 0.5 |
| `PEAK_BIN_COUNT` | 600 |

The limit is resolved with `LimitResolver.resolve({key: 'max_voice_message_duration',
fallback: 1200})` (`channel/components/VoiceMessageRecorder.tsx:164-167`). The server default
is `MAX_VOICE_MESSAGE_DURATION = 1200` (`packages/constants/src/LimitConstants.ts:74`).

### 3.2 The mic recorder (`channel/components/VoiceMessageRecorder.tsx`)

The original's mobile layout. Flaxative does not build it (§5.1); it is described here because
the modal shares its constants and its error texts.

**State** (:137-143): `isRecording`, `isLocked`, `isSending`, `lockPreview`, `tooltipText`,
`recordingDurationMs` and `waveformBars[24]`.

**Press** (`handlePointerDown`, :475-486):
- Ignored if `disabled`, sending or already recording.
- Captures the pointer and remembers the start point.
- Shows the tooltip "Hold to record. Drag up to lock, or release to send." for 2 s, then
  starts recording.

**Start** (`startRecording`, :390-444):
- Calls `getUserMedia({audio: true})`, which opens **the system default input, with the
  browser's default processing**. No device id is given (§3.6).
- Creates `new MediaRecorder(stream, {mimeType})`. `selectRecordingMimeType` (:78-83) prefers
  `audio/mp4`, then `audio/ogg;codecs=opus`, then `audio/webm;codecs=opus`.
- **No bitrate, sample rate or channel count is set**, so all three are the browser's
  defaults *(unverified which ones Chromium/Electron picks; §14)*.
- Starts the 120 ms timer and the waveform analyser.

On failure:
- "Unable to start recording. Allow microphone access." (:431).
- When there is no MediaRecorder or no supported type: "Voice recording is not supported in
  this browser." (:393-399).

**Move** (`updateLockPreview`, :453-467): the lock preview is on when either of these holds:
- the pointer is inside the lock indicator;
- `start.y − y ≥ 52` and `|start.x − x| ≤ 96`.

**Release** (`handlePointerUp`, :494-523):
- With the preview on and not yet locked: **lock**. Recording continues.
- When already locked: nothing happens.
- Otherwise: `shouldSend = duration ≥ 500 ms`, and the recorder stops with `send` or
  `discard`.

**Cancel** (`handlePointerCancel`, :524-535): when not locked, the same as release (send if
≥ 500 ms).

**Locked overlay** (:619-680):
- A bar across the bottom of the screen in `--brand-primary`
  (`VoiceMessageRecorder.module.css:51-59`).
- It holds a **trash** button ("Discard voice message"), a red dot, the timer
  (`formatDuration`: `m:ss`, or `h:mm:ss`; `packages/date_utils/src/DateDuration.ts:28-41`),
  the 24 bars and a **send** button ("Send voice message").
- Send applies the same 500 ms rule (:540-545).
- The overlay shows from the first frame of recording, not only once locked. The trash and
  send buttons are therefore always there.

**Lock indicator** (:681-714):
- Floats above the button while recording.
- Before locking: an open padlock and a caret up, on black.
- With the preview on, or locked: a closed padlock, on white with the success colour
  (`.module.css:172-190`).

**Live bars** (`updateWaveform`, :268-298):
- The analyser has `fftSize = 256` and `smoothingTimeConstant = 0.8` (:306-307).
  `getByteTimeDomainData` fills 128 samples.
- At most every 70 ms, the samples are split into 24 slices of `step = max(1, floor(128/24))
  = 5`.
- For each slice: `peak = max |s − 128| / 128`, `shaped = sqrt(peak)`,
  `bar = prev × 0.55 + shaped × 0.45`.
- Bars are drawn at `max(0.2, bar) × 100 %` of the height (:181-184), 3 px wide, white at
  0.85 opacity (`.module.css:122-129`).

**Limit**: when the timer reaches the limit, the recorder stops with **`send`** (:337-346).

**Stop** (`handleRecorderStop`, :347-389):
- **Discard**: reset; nothing is sent.
- **No data**: tooltip "Recording failed. Try again."
- **Otherwise**: sending state. The blob is decoded, `computeVoiceWaveformFromAudioBuffer` is
  run on it, then `sendVoiceMessage`.
  - The upload is the m4a blob as-is, named `voice-message-<Date.now()>.m4a`. A non-mp4 blob is
    converted to WAV instead (`prepareVoiceMessageUpload`, :104-110).
  - On error: tooltip "Unable to send voice message. Try again."

**Disabled while recording** (:561-566): discards. **Unmount** (:546-560), for example a
channel switch: discards.

**When it is shown** (`MobileTextareaButtonStateMachine.ts:43-70`; inputs from
`LexicalChannelTextareaContent.tsx:1447`):
- Shown when `canRecordVoice && !editing && no text, attachment or sticker`, in place of the
  send button.
- `canRecordVoice = draftChannelId == null && canAttachFilesInChannel(channel)`.
- Disabled while `disabled || slowmode active || over the character limit`.

### 3.3 The modal (`voice/components/VoiceMessageComposerModal.tsx`)

**Stages** (:99): `idle | permission_error | recording | reviewing`.

**Open**: records at once (:518-522), through `getUserMedia({audio: true})` (:279). The MIME
type comes from `pickRecorderMime`: webm/opus first, then webm, then mp4 (:105-112).

**Recording**:
- Live waveform: every 60 ms, the RMS of the last 1024 time-domain samples is multiplied by
  2.5 and capped at 1 (:232-249). At most 600 bars are kept.
- Drawing (`LiveRecordingWaveform.tsx:9-15, 39-65`): bars 3 px wide with a 2 px gap in a
  96 px viewport. The height is `max(3 px, amp × 0.85 × 96)`. The newest 8 bars are styled as
  "recent". The track scrolls left with a spring.
- Status "Recording" and the timer `m:ss.t` (`formatElapsedMs`, :114-120).
- Hint: "Speak now. Press Stop when you are done — you can trim afterwards."
- Footer: Cancel, **Stop**.

**No limit in the modal.** It has no `max_voice_message_duration` check. A 25-minute recording
is accepted and the server refuses the send (§3.5). Our deviation is in §5.4.

**Stop** (:346-404): the recording is decoded.
- An empty or undecodable recording, or a failure, opens the generic error modal:
  "Something went wrong" / "Recording failed. Try again.".

**Reviewing**:
- `AudioWaveform` with 600 min/max peaks (`AudioWaveform.tsx:27-55`), the channels averaged.
- Two handles: `role="slider"`, "Selection start" and "Selection end". Dragging the region
  moves both.
- The minimum selection is 0.5 s. The maximum is the whole recording.
- A playhead is drawn while playing.
- "Selection: {n.nn s}" and "{start} → {end}", in seconds with two decimals (:420-430).
- Buttons:
  - Play/Pause plays the selection (:442-482).
  - Re-record discards and starts again.
  - Send is disabled below 0.5 s. With a too-short selection: "Selection must be at least
    {seconds}s.".
- Hint: "Drag the handles to trim, then press Send."

**Send** (:484-505):
- WAV of the selection, mono.
- `computeVoiceWaveformFromAudioBuffer(buffer, start, end)`.
- `sendVoiceMessage(...)`, then **the modal closes at once**. A failure afterwards opens the
  error modal "Unable to send voice message. Try again.".

**Permission error**:
- "Microphone access was denied. Enable it in your system settings and try again." with a
  **Start recording** button.
- With no recorder at all: "Voice recording is not supported in this browser.".

**Cancel, ×, or Escape**: stop and release everything, and send nothing (:202-216).

### 3.4 The waveform and the duration (`voice/utils/VoiceMessageRecordingUtils.ts`)

`computeVoiceWaveformFromAudioBuffer(buffer, start, end)` (:84-98) reads **channel 0 only**,
over the sample range `[floor(start × rate), ceil(end × rate))`. `buildWaveformBytes` (:22-58)
then works as follows:

```
points          = min(256, max(1, ceil(duration_s / 0.1)))
samplesPerPoint = max(1, floor(len / points))
rms[i]          = sqrt(mean(x²)) over [i·spp, min(len, i·spp + spp))   (0 when empty)
max             = max(rms)
byte[i]         = max == 0 ? 0 : min(255, round(sqrt(clamp(rms[i]/max, 0, 1)) × 255))
waveform        = base64(bytes)        (standard alphabet, padded: btoa)
duration        = max(1, round(duration_s))     (integer seconds)
```

So a 2.04 s message has 21 points, and anything of 25.6 s or more has 256. The request rounds
`duration` up again (`Math.ceil`, `messaging/state/MessageQueue.tsx:506`,
`messaging/utils/MessageAttachmentUtils.ts:36`). That changes nothing, because the value is
already an integer.

### 3.5 The send (`voice/utils/VoiceMessageSendUtils.ts:20-68`) and the server

- The upload goes through the normal cloud upload. The attachment gets `waveform`, `duration`
  and `isVoiceMessage = true`.
- The message has `content: ''` and `flags: MessageFlags.VOICE_MESSAGE` (= `1 << 13`,
  `packages/constants/src/ChannelConstants.ts:122`), with `hasAttachments`. An optimistic
  pending message is shown.
- On the wire, the attachment metadata is `{id, filename, title: filename, description,
  flags, duration, waveform}`, plus `upload_filename` on the presigned path
  (`MessageQueue.tsx:500-508`).
- The upload's content type is the file's type (`AttachmentUploadPlan.ts:86`), which is
  `audio/mp4` for the m4a.

Server rules (`fluxer_api/src/api/channel/services/message/MessageValidationService.ts:61-70,
230-293`) for a message with the flag:
- No content, embeds, favourite meme or stickers.
- **Exactly one** attachment.
- `waveform` is required and non-empty, and so is `duration`.
- `duration ≤ floor(max_voice_message_duration)`, checked against the **client's** value.
  The error carries `{maxDuration}`.

`AttachmentProcessingService.ts:189, 319-324`: the content type is the presigned upload's
type, otherwise the one guessed from the filename. Then the media proxy's metadata may replace
it. An attachment with a waveform must be `audio/*`.

### 3.6 Permissions, slowmode and the microphone in a call

- **Permissions.** There is no `SEND_VOICE_MESSAGES`, in the original or on the server. The
  gates are `SEND_MESSAGES` and `ATTACH_FILES`, and a DM always passes:
  - Plus menu item (`textarea/TextareaPlusMenu.tsx:153-163`): disabled when `!canSendMessages
    || !canAttachFiles`. The hint is "You can't send messages in this channel.", or "You
    can't upload files in this channel.", or otherwise the keybind (Ctrl+Alt+V).
  - Keybind (`app/keybindings/keybind_manager/handlers/defaultHandlers.ts:507-521`): it asks
    the mounted composer first (`TEXTAREA_SEND_VOICE_MESSAGE`). The composer refuses only when
    its input is disabled (no `SEND_MESSAGES`), in mobile layout or in a draft
    (`LexicalChannelTextareaContent.tsx:1046-1053`). **It does not check `ATTACH_FILES`.**
    Only when no composer answers does the handler check both permissions (:66-71).
  - Keybind definition (`input/state/InputKeybind.ts:844-851`): `chat_send_voice_message`,
    `{key: 'v', ctrlOrMeta, alt}`, `editableFocusBehavior: 'allow'` (it works while typing),
    and rebindable.
- **Slowmode.** The mic button is disabled while slowmode is active (§3.2). The modal ignores
  slowmode, and the send goes through the ordinary message queue.
- **The microphone during a call.** Both UIs call `getUserMedia({audio: true})` themselves.
  Nothing shares, mutes or pauses the call's track (no other caller and no override of
  `getUserMedia` anywhere in `src/`). The call keeps sending, mute and push-to-talk keep
  working on the call's own track, and the recording gets a second stream:
  - from the **system default** input, not the device chosen for voice;
  - with Chromium's default processing *(unverified: echo cancellation, noise suppression
    and AGC are on by default for `audio: true`)*.
- **OS permission.** The Electron shell grants `media` to the trusted origin
  (`fluxer_desktop/src/main/Window.ts:84-85, 967-985`). So on Linux and Windows the "denied"
  texts appear only when the device fails to open.

## 4. What Flaxative has (inventory)

| Area | What is there | Where |
|---|---|---|
| Model | `MessageFlags::VOICE_MESSAGE = 1 << 13`; `Attachment.duration: Option<f64>`, `waveform: Option<String>` | `crates/fluxer-proto/src/models/message.rs:26`, `attachment.rs:82-92` |
| Request | `SendMessageRequest.flags: Option<u64>`; `AttachmentPayload.duration: Option<u32>`, `waveform: Option<String>` (serialised, tested) | `message.rs:398-430`, `upload.rs:31-60`, `tests/chat_requests.rs:241-260` |
| Player | `is_voice_message` (flag + audio + waveform); generic audio card with the voice rates `[0.75, 1, 1.5, 2]`; **no bars** | `crates/fluxer-core/src/chat/media.rs:47, 237-244`; `crates/fluxer-ui/src/widgets/message_content/audio.rs` |
| Upload | presigned (`POST …/attachments`, `PUT`, `…/complete`) and multipart; `Effect::Upload(UploadCommand::Start(UploadJobSpec))`; payload fields kept on both paths | `crates/fluxer-api/src/uploads.rs`; `crates/fluxer-core/src/chat/{port.rs:80-152, composer.rs:941-1078, 1170-1197}`; `apps/fluxer/src/upload_rt.rs:577-617` |
| File source | `FileSource::{Path, Clipboard, Text}` | `crates/fluxer-core/src/chat/port.rs:52-60` |
| Audio | engine at 48 kHz, 10 ms `Frame { samples: Vec<i16>, channels }`, processed by `CaptureChain`; **one** capture receiver; a second stream exists only for the line input | `crates/fluxer-audio/src/{frame.rs:5-24, engine.rs:370-381, 621}` |
| App audio | `AudioCommand::StartCapture` spawns `fluxer-capture` → `voice.push_microphone` | `apps/fluxer/src/audio_rt.rs:164-180`; `crates/fluxer-core/src/voice/port.rs:268-330, 542-566` |
| Null host | `--audio-null` (on with `--devserver`); `NullHost`/`NullControl` (`feed_input`, `set_tone`, `advance`, `unplug_input`) | `apps/fluxer/src/config.rs:53, 156`; `crates/fluxer-audio/src/host_null.rs` |
| Sound editing | `edit::outline` (peaks, as `computePeaks`), `edit::trim_to_wav`; soundboard trimmer UI with handles and "Play selection" | `crates/fluxer-audio/src/edit.rs:25-99`; `crates/fluxer-ui/src/screens/main/soundboard/trimmer.rs`; `apps/fluxer/src/sound_edit_rt.rs` |
| Plus menu | `PlusItem::{UploadFile, UploadAsFile}`, `items(can_send, can_attach, has_text)`; doc says voice is not built | `crates/fluxer-ui/src/screens/main/composer/plus_menu.rs:1-55` |
| Buttons | `InputButton::{Gifs, Media, Stickers, Emojis, Send}`, `shown(settings, can_send)` | `crates/fluxer-ui/src/screens/main/composer/buttons.rs:27, 108` |
| Keybinds | fixed in-window table; Ctrl+Shift+U "Upload a file" (`ALLOW` while typing) is the precedent; **Ctrl+Alt+V free** (Ctrl+Alt+Shift+V is taken) | `crates/fluxer-ui/src/keybinds.rs:160-195, 383, 494-499, 759-768`; `app.rs:4065`; `screens/settings/keybinds.rs:610` |
| Gates | `can_send`, `can_attach` (DM passes); slowmode map and `BYPASS_SLOWMODE` | `crates/fluxer-core/src/selectors/composer.rs:104-125`; `chat/composer.rs:50-66, 816-820` |
| Limits | `ChatLimits` from `LimitConfig`; **no `max_voice_message_duration`** | `crates/fluxer-core/src/chat/state.rs:120-235`; `crates/fluxer-proto/src/limits.rs:168-179` |
| FFmpeg | rsmpeg 0.18 in `fluxer-media-playback`; r1 archives already have `aac` and `mpeg4` encoders and the `mp4` muxer; a test-only in-memory AAC/MP4 encoder | `tools/ffmpeg/configure-flags.txt:31-33`; `crates/fluxer-media-playback/tests/support/clips.rs:97, 197, 257-271, 431` |
| Devserver | uploads both ways; keeps flag 8192; **drops `duration`/`waveform` on the echo; `.m4a` is `application/octet-stream`; no voice-message rules** | `crates/fluxer-devserver/src/chat.rs:28-30, 1401-1409, 1490-1515`; `uploads.rs:343-368` |
| Strings | hard-coded English `&'static str`; no catalogue | `docs/parity/usersettings.md:68` |

## 5. The design

### 5.1 No mic button on desktop, as in the original (Charles, 2026-12-05)

The original draws its mic recorder (§3.2) only on mobile
(`channel/components/textarea/TextareaButtons.tsx:188-207`). Flaxative runs on Linux and
Windows only, so it has none either: a voice message is recorded in the modal (§5.2), opened
from the plus menu and Ctrl+Alt+V (§5.3), as in the original desktop app. The composer's input
row is unchanged.

A first build placed the mobile button in the desktop row (hold to record, drag up to lock,
the recording bar over the composer, the lock indicator, a keyboard toggle). Charles dropped it
on 2026-12-05, before it merged.

### 5.2 The modal

The modal (`widgets/modal`, small, centred, title "Voice message") follows §3.3:
- **Recording.** The live waveform (§3.3 sizes), "Recording", the `m:ss.t` timer, the hint,
  and Cancel and Stop.
- **Reviewing.** Reuses the soundboard trimmer's waveform and handles
  (`soundboard/trimmer.rs`), drawing 600 peaks. The minimum selection is 0.5 s and the
  maximum is the whole recording. Both handles are keyboard sliders ("Selection start",
  "Selection end"). The row "Selection: 1.23s" and "0.00s → 1.23s" follows, then Play/Pause,
  Re-record and, in the footer, Cancel and Send.
  - The playhead moves while the selection plays. The UI animates it from the preview's start
    instant and stops at the end. The soundboard trimmer left the playhead out; this one
    draws it.
- **Permission error.** "Microphone access was denied. Enable it in your system settings and
  try again." with "Start recording".
- **Send** closes the modal at once, as the original. The encode and upload continue. A later
  failure opens the error modal "Something went wrong" / "Unable to send voice message. Try
  again.", and the failed pending message can be retried (§9.2).
- **Slowmode.** While slowmode is active for the channel, Send is disabled and the composer's
  countdown text, "Slowmode is active (m:ss)", is shown beside it until slowmode ends. Nothing
  is queued (§5.7) **[our call]**.
- **Recording failed** (nothing captured): the error modal, and the modal returns to idle, as
  :363-371.
- The modal is bound to the channel it was opened for, as in the original.

### 5.3 The plus menu and the keybind

- `PlusItem::SendVoiceMessage`:
  - Label "Send voice message", microphone icon, after "Upload your message as a file". The
    original also has "Create thread" and "Send gift" between them; neither is on this menu.
  - Disabled when `!can_send || !can_attach`.
  - Hint: the existing "You can't send messages in this channel." / "You can't upload files in
    this channel.", or else the keybind "Ctrl+Alt+V".
  - Not offered in a draft. It opens the modal.
- `keybinds::Command::SendVoiceMessage`:
  - Bound to **Ctrl+Alt+V** in the fixed in-window table, `ALLOW` while typing, as
    Ctrl+Shift+U.
  - Listed under Settings → Keybinds with the label "Send voice message".
  - It opens the modal for the selected channel when the user `can_send && can_attach` and the
    channel is not a draft. Otherwise it does nothing.
  - We check `ATTACH_FILES` in both cases. The original's composer path does not (§3.6). It
    would let a user record and then fail at send **[our call]**.
  - Making it rebindable like the original (`assignable: true`) belongs to the keybind
    sub-project. The fixed table is where Ctrl+Shift+U also lives **[our call]**.

### 5.4 Limits

- `ChatLimits.max_voice_message_duration: u32` comes from the key of the same name through
  `fluxer_proto::limits::resolve`. `default_limit` gains `1200`.
- **Modal**: at the limit, it stops and goes to review **[our call]**. The original's modal
  has no limit (§3.3), so a long recording there ends in a server refusal (§15 Q3).
- **Size**: 20 minutes at 96 kbit/s is about 14.4 MB, below the 25 MiB default
  `max_attachment_size`. If an instance's attachment limit is lower than the encoded file,
  the existing upload refusal applies, with its existing text.

### 5.5 The file

- AAC-LC, **48 kHz, mono, 96 kbit/s CBR** **[our call]**. The original sets nothing (§3.2),
  so there is no number to copy. FFmpeg's native encoder is weak below about 64 kbit/s for
  mono speech *(secondary)*, and 96 kbit/s is safe.
- The `mp4` family container with `movflags=+faststart` (the `moov` box first, so a browser
  can start playing before the download ends). Muxer `ipod` (major brand `M4A `) once r3 is
  shipped; until then `mp4` (§15 Q2).
- File name `voice-message-<unix ms>.m4a`, as the original's mic recorder. Content type `audio/mp4`.
  Title = file name, as the original's wire format.
- Stereo microphone setting on: the two channels are averaged to mono (the original modal does
  `downmixToMono`).
- `duration` and `waveform` are computed from the recorded PCM of the sent range, the
  selection (§3.4).
  - The original's mobile recorder computes them from the decoded m4a. The difference is the codec's
    loss and its 1024-sample priming, well under one waveform point. Pinned by a test (§10).

### 5.6 Who may record (one rule, used by every entry point)

`voice_message_allowed(app, channel)` is true when all of these hold:
- `can_send` and `can_attach` (a DM always passes);
- not a draft;
- no voice message of this user is being recorded or encoded elsewhere. There is one
  recorder app-wide **[our call]**: one microphone tap and one spool. A second entry point
  while one runs does nothing.

### 5.7 Lifetime rules

| Event | Modal |
|---|---|
| Channel switch or composer gone | the modal stays over the window, bound to its channel |
| Permission lost (role change) while recording | continue; Send still checks the gates and refuses with "Unable to send voice message. Try again." **[our call]** |
| Slowmode active while recording or reviewing | Send is **disabled** with the composer's countdown, "Slowmode is active (m:ss)" (`composer/status_rail.rs:180`), until slowmode ends; nothing is queued. An encode that ends after slowmode began waits and is sent when it ends **[our call]** |
| Logout or session switch | close and discard |
| Window closed or app quit | discard; spool deleted |
| Input device unplugged | the engine follows the device (as in a call); if no input is left, stop with "Recording failed. Try again." when nothing was captured, otherwise keep what was captured for review |
| A call starts or ends during recording | the recording continues; a call joined meanwhile starts muted by the hold; a call left releases it (§6.1) |
| Settings → mic test started | the recording is not paused (§6) |
| Upload or send fails | the pending message shows as failed and keeps its encoded `.m4a`; "Try again" resends it **as a voice message** (§9.2) |
| Upload cancelled, or the failed pending message dismissed | the encoded file is deleted; it never lands in the draft as an ordinary attachment (§9.2) |

### 5.8 Bars in the player (#635, folded in as the last task) **[our call]**

The player half of the waveform, so that a voice message sent from here also shows as one
here. `docs/parity/dailyuse.md:337` names the target: 32 bars drawn from `waveform`, the
remaining time, and the rates `[0.75, 1, 1.5, 2]`, which are built already. The last task
reads the original's `channel/components/embeds/media/VoiceMessagePlayer.tsx` (not pinned
here) for the resampling of the bytes to 32 bars, the progress colouring and the click to
seek. It then replaces the ordinary card for `is_voice_message` attachments
(`crates/fluxer-core/src/chat/media.rs:237-244`) with that player, and adds goldens for it
(§11). Decoding the base64 belongs in `fluxer-ui`, which already has `base64`, or in
`fluxer-proto`; core stays without it.

## 6. The microphone: a second tap

The original opens a second, independent stream (§3.6). Flaxative's engine has one device and
one capture receiver. The equivalent **[our call]**:

- **`AudioEngine::start_recording(RecordingConfig) -> mpsc::Receiver<Frame>`** and
  `stop_recording()` in `fluxer-audio`.
  - A second consumer of the same opened input device. The engine opens the device when
    either consumer wants it and releases it when neither does (the mic test counts too).
  - The tap has **its own `CaptureChain`**. Noise suppression, AGC and echo cancellation
    follow the user's capture settings (the original gets Chromium's defaults, all on).
    **There is no gate, no push-to-talk and no mute.** A voice message records whatever the
    call's state is, as the original's separate stream does.
  - Stereo follows the setting, and the runtime downmixes (§5.5).
  - The tap is **not paused** by the mic test (#1353 pauses only the call's capture).
- The call's capture keeps running, but **the call is muted while the recording runs**
  (§6.1). The original leaves the call alone, so the call hears the message being spoken;
  Charles chose otherwise (Q5).
- **Device.** The tap uses the input device chosen in Voice & Video. The original uses the
  system default. With "Default" chosen, which is the setting's default, the two are the same
  device. Opening a second, different device would mean a second device stream for a rare
  case **[our call]**.

Under `--audio-null` the tap reads the `NullHost`'s input like the call does, so tests feed it
with `feed_input` and `set_tone`.

### 6.1 Muted while recording **[Charles]**, the mechanism **[our call]**

Charles, 2026-12-04: while a voice message records, in a call,
the call's microphone is muted the normal way, so the others see the mute icon. Afterwards
the previous mute state comes back exactly:
- a user who was already muted stays muted;
- a user who toggles mute during the recording keeps their latest choice;
- push-to-talk held during the recording sends nothing to the call.

**Mechanism: a hold on top of the user's switches, not a write to them.**
- `MachineVoice` gains `recording_hold: bool`, next to `hold_muted()`
  (`crates/fluxer-core/src/voice/local.rs:64-73`).
- `machine.local` (`LocalVoiceState`: the user's own `self_mute`/`self_deaf`, kept in the
  local settings) is **never written by the hold**.
- While the hold is on:
  - `effective_mute` is true, so the track sends nothing. This covers push-to-talk,
    priority push-to-talk and voice activity, because the hold wins over a held key.
  - Everything a mute blocks is blocked too, the soundboard among them.
  - The voice state sent to the gateway has `self_mute: true`, so the others see the mute
    icon. The value sent is `local.self_mute || recording_hold`, so the gateway's
    `self_mute` follows the "normal way".
- **Restoring is then nothing but releasing the hold.** The wire and the track go back to
  `machine.local`, which holds exactly the user's state:
  - the state they had before, when they did not touch it;
  - their latest choice, when they pressed mute, unmute or deafen during the recording. The
    buttons act on `machine.local` as usual (`toggle_self_mute`/`toggle_self_deaf`, :34-61).
- A crash during a recording cannot leave the user muted, because the hold is never
  persisted.
- A deafen pressed during the recording takes effect at once for what the user hears.
  Unmute and push-to-talk only take effect once the hold is released **[our call]**: what
  they choose is what they get afterwards, as Charles asked, while the call hears nothing in
  between.

**When the hold is on [our call].** It covers exactly the time the recording's microphone
tap is open, in a call:
- **On:** when core emits `Effect::VoiceNote(Open)`, in `Opening`, before the first frame,
  so nothing of the message leaks into the call. Also when a call is joined while a
  recording runs: the join's first voice state already carries `self_mute: true`.
- **Off:** on
  - cancel (modal Cancel, ×, Escape);
  - failure to start (`OpenFailed`);
  - Stop, or the limit (review is not recording; Re-record turns it on again);
  - logout;
  - the call ending: the hold has nothing to hold, and the next call starts without it
    unless a recording still runs.
- The modal's review and preview do not mute the call **[our call]**. A literal reading of
  "restored on send, cancel or discard" would keep the call muted for the whole review. The
  plan can switch this with one transition if Charles prefers.

**What the user sees.**
- The mute button in the user area and the voice panel keeps showing **the user's own
  choice**, `machine.local`. A click visibly changes what they will have afterwards.
- Under the voice panel's connection line (the user area when there is no panel), the text
  **"Muted while recording"** is shown with the microphone-off icon for as long as the hold
  is on. The original has no such text, since it never mutes.
- The others see the ordinary mute icon on the user's row and tile.
- Server-side mute, deafen and suppress are separate and untouched. The settings' mic test
  (#1353) stays as it is.

**Where it lives.**
- `fluxer-core::voice::local`: `set_recording_hold(bool)`.
- `fluxer-core::chat::voice_note`: calls it on the transitions above, through the
  machine's voice state, the way the voice module reacts to other chat-independent inputs.
- The voice state frame builder uses the OR on `self_mute`.
- `fluxer-ui`: the label.

## 7. Encoding

### 7.1 The spool

The runtime writes the tap's frames as raw 48 kHz mono `i16` to a **spool file**:
- in the app's cache directory (`Paths`), under `voice-messages/`;
- mode 0600 on Unix;
- named by a random id, never by channel or user.

The spool exists because the modal needs every sample for trimming, and 20 minutes of PCM is
115 MB. That is too much to keep in memory, but harmless on disk for the length of one
recording **[our call]**.

While recording, the runtime also keeps:
- the elapsed sample count, which is the clock (core has none, and sample time is exact);
- the modal's amplitude at 60 ms (the RMS of the newest 1024 samples × 2.5, capped at 1).

The meter is a pure function in `fluxer-audio::voice_note::meter`, with its constants named
after the original's.

### 7.2 Encode on send

`voice_note::encode(spool, range, out) -> Result<Encoded, EncodeError>` in
`fluxer-media-playback` (the one crate that links FFmpeg; module `encode`) **[our call]**:

1. Reads `range` from the spool in 1024-sample blocks and converts `i16` to `f32` planar (the
   native encoder's only format, `AV_SAMPLE_FMT_FLTP`). No swresample is needed: the rate is
   already 48 kHz.
2. `avcodec` `aac` with `bit_rate = 96_000`, `sample_rate = 48_000` and a mono layout. Then
   the muxer (`ipod`, or `mp4` before r3) with `movflags=+faststart`. It writes `out` in the
   same cache directory, then flushes and closes it.
3. Returns `Encoded { duration_ms, bytes }`.

The waveform (§3.4) is computed by `fluxer-audio::voice_note::waveform(samples, sample_rate)
-> Vec<u8>`, a pure function, over the same range. The runtime encodes it as base64 (the
`base64` crate is already in `apps/fluxer`).

The encode runs on the blocking pool. Speed is a few seconds for 20 minutes *(unverified;
measured by the plan's encode test)*. The modal is already closed meanwhile.

### 7.3 FFmpeg revision 3

`tools/ffmpeg/configure-flags.txt`:
- `--enable-muxer=mp4` becomes `--enable-muxer=mp4,ipod`.
- The comment above it becomes: "LGPL encoders and the MP4/M4A muxers: the test clips (Task
  64) and voice messages (sub-project 15)".
- `ffmpeg.lock` gets `revision = 3`, on top of w3-ci's r2 (`--enable-avdevice`).
  `.forgejo/workflows/ffmpeg.yaml` builds the archives, a person commits the checksums, and
  `tools/ffmpeg/bindings/8.0.3-r3-win-x64.rs` is regenerated.
- `check_configure_flags` already refuses GPL, nonfree and v3. `aac`, `mp4` and `ipod` are
  LGPL. No new library is needed.

The encoder needs nothing from r3 except the muxer name. The plan therefore builds and tests
everything against r1/r2 with `mp4` and switches one constant when r3 lands (§15 Q2). If w3-ci has
not merged when the plan starts, the r3 task waits for it. The rest does not.

## 8. Privacy

- No audio, file name, path, spool id, channel name or message content goes into a log. Logs
  carry only durations, sizes and error kinds. `Debug` of the new types hides paths, as
  `FileSource::Path` does (`port.rs:66`).
- The **spool** is deleted once the encode has produced the `.m4a`, and on discard, Cancel,
  Re-record and logout.
- The **encoded `.m4a`** lives as long as its upload job (§9.2). It is deleted when the
  message is sent, when the upload is cancelled, or when the failed pending message is
  dismissed. It is **kept** after a failure, so that "Try again" can resend it, as the
  original keeps its blob. It is also deleted on logout, together with the job.
- At start-up, anything left in `voice-messages/` is deleted: a crash, or a failed message
  the previous run never sent. Pending messages do not survive a restart.
- Nothing about the recording is sent anywhere except the one upload.
- Agents and CI never open a real microphone. Every test uses the null host (§10), and the
  runtime tests run with `--audio-null` semantics.

## 9. Architecture

```
fluxer-audio        engine: start_recording / stop_recording (second tap, own chain)
                    voice_note::{meter, waveform, spool::{Writer, Reader}}      (pure + file I/O)
fluxer-media-playback  encode: PCM range → AAC-LC .m4a (rsmpeg)
        ▲
apps/fluxer         voice_note_rt: tap → spool + meters → CoreEvent::VoiceNote;
                    encode on the blocking pool; preview WAV; cleanup at start-up
        │ CoreEvent::VoiceNote(..)            ▲ Effect::VoiceNote(..), Effect::Upload(..)
        ▼                                     │
fluxer-core         chat::voice_note: the state machine (§9.1), voice_message_allowed,
                    send_voice_message (UploadJobSpec with flags + duration + waveform)
                    chat::state: ChatLimits.max_voice_message_duration
fluxer-ui           composer: plus_menu item;
                    voice_note modal (reusing soundboard::trimmer's waveform); keybind
fluxer-proto        limits default 1200; (nothing else: the flag and fields exist)
fluxer-devserver    m4a/aac types; echo duration + waveform; voice-message rules; the limit
```

### 9.1 The core state machine (`fluxer-core::chat::voice_note`)

No I/O and no clock. Time comes in as sample counts from the runtime's events.

```rust
pub enum VoiceNote {
    Idle,
    /// The tap was asked for; no frame yet.
    Opening { channel: Snowflake, session: NoteId },
    Recording {
        channel: Snowflake, session: NoteId,
        elapsed: Samples,            // 48 kHz
        amplitudes: VecDeque<f32>,   // ≤ 600
    },
    Reviewing { channel, session, total: Samples, peaks: Vec<f32>,   // 600
                selection: (Samples, Samples), playing: bool, error: Option<ReviewError> },
    /// The open failed.
    OpenFailed { channel },
    /// The modal is already closed.
    Encoding { channel, session, range: (Samples, Samples) },
    /// Encoded while slowmode began: sent when it ends (§5.7).
    Waiting { channel, session, file, duration_s, waveform },
}
```

There was an `Origin { Button, Modal }` and a button-only `Held` state while the mic button
existed; both went with it (§5.1).

Inputs:
- `UserAction::VoiceNote(..)`: `OpenModal`, `Stop`, `SetSelection`, `TogglePlay`, `Send`,
  `Rerecord`, `CloseModal`, `RetryOpen`, `DismissFailure`, `LeaveFront`.
- Events `CoreEvent::VoiceNote(..)`: `Opened`, `OpenFailed`, `Meter { elapsed, amplitude }`,
  `Stopped { total, peaks }`, `Encoded { file: FileRef, duration_s, waveform }`,
  `EncodeFailed`, `PreviewEnded`.
- Upload events come back through the existing `CoreEvent::Upload`.

Every row of §3.3 and §5.7 is a transition. A few of them:
- `Meter` with `elapsed ≥ limit` → `Stop` (review).
- `Send` with a selection under 0.5 s → `ReviewError::TooShort`; while slowmode is active it
  is refused (the UI shows it disabled). The selector `voice_send_blocked(app, channel) ->
  Option<remaining_s>` is the one the composer's countdown already reads
  (`selectors/composer.rs:104-111`).
- `Encoded` → `send_voice_message`, the recorder is `Idle`, and the pending message is shown
  with `flags: VOICE_MESSAGE`.

Effects (`Effect::VoiceNote(VoiceNoteCommand)`):
- `Open { session, config: RecordingConfig }`
- `Close { session, keep: bool }`. `keep` means the spool stays for review or encode.
- `Outline { session, bins: 600 }`
- `Encode { session, range }`
- `Preview { session, range }` and `StopPreview`
- `Discard { session }`

`send_voice_message(channel, Encoded)` builds the `UploadJobSpec` beside `send_with_files`
(`composer.rs:941`):
- `content: ""`, `flags: Some(VOICE_MESSAGE)`;
- one `AttachmentPayload` with `filename`, `title`, `duration: Some(max(1, round(s)))` and
  `waveform: Some(b64)`;
- `content_type: "audio/mp4"`;
- `FileSource::Path(out)`, with no new variant, because the encoded file is a real file.

It uses the same upload path choice (presigned or multipart) and the same
pending-message handling as any send. Settled on the way: `attachment_payload()`
(`composer.rs:1170-1197`) stops hard-coding `duration: None, waveform: None`. It takes them
from the pending attachment, which gains two optional fields.

### 9.2 A failed or cancelled voice upload

The existing upload reducer (`crates/fluxer-core/src/chat/uploads.rs`) keeps a failed job's
files for "Try again" (`UserAction::RetrySend`, :326) and **puts a cancelled job's files back
in the draft** (`UserAction::CancelUpload`, :339-355, `restore_draft`). Retry already does
what a voice message needs: it reruns the same `UploadJobSpec`, whose request keeps
`flags: VOICE_MESSAGE` and whose payload keeps `duration` and `waveform`. Cancel does not:
the recording would land in the composer as an ordinary attachment, and sending that would be
a plain audio file without the flag **[our call]**.

So:
- **The job knows it is a voice message.** `UploadJob` gains `voice: Option<VoiceNoteFile>`,
  holding the encoded file's `FileRef`, set by `send_voice_message`. A test pins that nothing
  else in the job changes.
- **Failure.** It is the same as any job (`Failed`). The `.m4a` stays on disk, and the
  pending message shows the existing failed state and its "Try again". The modal (closed at
  Send) shows its error modal.
- **Try again.** `RetrySend` reruns the job unchanged: the same file, the same request, flag
  8192, `duration` and `waveform`. The presigned path presigns again, as for any retry.
- **Cancel.** For a job with `voice`, `CancelUpload` does **not** call `restore_draft` with
  the file. It restores only what the draft had before, which for a voice message is nothing,
  emits `Effect::VoiceNote(DeleteFile(file))`, and removes the pending message.
- **Dismissing the failed pending message** (the existing delete of a message that never
  reached the server) emits the same `DeleteFile` when the job had `voice`.
- **Sent.** `UploadEvent::Done` for a job with `voice` emits `DeleteFile`.
- **Logout** drops the jobs and emits `DeleteFile` for each voice file. The start-up sweep
  (§8) catches anything a crash left.

`VoiceNoteCommand` therefore gains `DeleteFile(FileRef)`. The runtime deletes only inside
`voice-messages/` and refuses any other path, which a test pins. The recorder itself is
`Idle` again once `send_voice_message` has handed the job over, so a new recording can start
while a failed one waits for "Try again".

### 9.3 UI

- `composer/plus_menu.rs`: `PlusItem::SendVoiceMessage`.
- `screens/main/voice_note.rs`: the modal. The waveform and handle widget of
  `soundboard/trimmer.rs` moves into `widgets/` so that both use it. The plan decides the
  name; the soundboard goldens must not change.
- `keybinds.rs`: `Command::SendVoiceMessage`, Ctrl+Alt+V.
- Every string is a `pub const` beside its widget, with the original's file:line in its doc
  comment, as the existing composer strings (`composer/mod.rs:88-89`).

## 10. Testing

CI has no microphone. Every test uses the null host, the devserver or fixtures.

| Layer | How |
|---|---|
| `fluxer-audio`, pure | `voice_note::waveform` against **fixtures computed by the original's algorithm** (§3.4): a script reproduces `buildWaveformBytes` in plain JS under `node`, output committed with its input: silence (all zero bytes), a constant tone (all 255), a ramp, 0.05 s (1 point), 2.04 s (21 points), 25.6 s and 1200 s (256 points), a length not divisible by the points. `meter` amplitude on tones and on silence. Spool write/read round trip, ranges at the ends, a torn last frame. Property tests: never panics, length rules hold, bytes 0..=255. |
| `fluxer-audio`, engine | With `NullHost`: `start_recording` while the call's capture runs gives both receivers the same frames; no gate/PTT on the tap (a muted call capture and a live tap); mic test does not pause the tap; stopping one leaves the other; the device closes when the last consumer goes; unplug mid-recording ends the tap. |
| `fluxer-media-playback`, encode round trip | Encode 3 s of a 1 kHz tone at 48 kHz mono, then: decode with FFmpeg (the playback crate's own demuxer) **and** with symphonia (`fluxer-audio::clip::decode`): codec AAC-LC, 48 kHz, 1 channel, duration within 1024 samples of 3 s, the tone's frequency at the peak, RMS within 1 dB; `moov` before `mdat`; major brand `M4A ` with `ipod` (`isom` with `mp4`); a 0.5 s file; a 20-minute file of noise under 15 MB and the encode time recorded; a range in the middle of a spool. Runs where the playback tests run today (the FFmpeg archives are fetched by `cargo xtask ffmpeg fetch`). |
| `fluxer-core` | Table tests of every transition of §9.1 with fake events: limit auto-stop; modal review: selection clamps, min 0.5 s refusal with "Selection must be at least 0.5s.", re-record, close; every §5.7 row; `voice_message_allowed` (DM, no SEND, no ATTACH, draft, busy); `send_voice_message` builds the exact request (flags 8192, empty content, one attachment, duration `max(1, round)`, waveform, content type); spool discarded on every exit. **Slowmode**: Send refused in `Reviewing` while active, accepted when it ends; an encode that ends under slowmode waits and is sent when it ends; no upload job exists while blocked (nothing queued). **Failure/cancel (§9.2)**: a failed voice job keeps its file (no `DeleteFile`); `RetrySend` reruns it with flags 8192, `duration` and `waveform` intact, on both upload paths; `CancelUpload` of a voice job leaves the draft untouched (no attachment appears) and emits `DeleteFile`; dismissing the failed pending message emits `DeleteFile`; `Done` emits `DeleteFile`; logout emits one per voice job; a non-voice job's cancel still restores its files to the draft (the existing tests unchanged); a new recording can start while a failed voice job waits. **Muted while recording (§6.1)**, one case each: not muted before → hold on at `Open`, wire `self_mute` true, `effective_mute` true, `machine.local` unchanged, restored (wire false) on modal Cancel, on `OpenFailed`, on Stop, at the limit, when the microphone goes, on `LeaveFront`, on logout; already muted before → still muted after each of those; mute toggled during → the latest toggle after (toggled twice → the original state); deafen during → deafened at once and after; push-to-talk and priority push-to-talk held during → `effective_mute` stays true, and released after the end → the normal PTT state; a call joined during a recording → its first voice state muted; a call left during → hold off, `local` untouched; no call → no hold and no voice state sent; Re-record → on again; the persisted local voice state never holds the hold's mute. Property test: over any sequence of recorder, mute, deafen, PTT and call events, after the recorder is back in `Idle`/`Reviewing`/`Encoding`/`Uploading` the wire `self_mute` equals `local.self_mute`. Property test: no event sequence leaves a `Close`/`Discard` unissued for an opened session, and no sequence sends twice. |
| `fluxer-proto` | `default_limit("max_voice_message_duration") == 1200`; the request fixture of the original's wire shape (§3.5), byte for byte. |
| `fluxer-devserver` | `.m4a` → `audio/mp4`, `.aac` → `audio/aac`; `duration` and `waveform` echoed; with the flag: content refused, two attachments refused, no waveform refused, no duration refused, duration over the scenario's limit refused with `max_duration`, non-audio refused; the limit published in the scenario's limits. Error codes and texts as the server's (`MessageValidationService.ts`). |
| Runtime, end to end | `apps/fluxer/tests/voice_message_runtime.rs` (`devserver` feature, pattern of `audio_attachment.rs`): the `textchat` scenario, `NullHost` fed a tone. Modal: record 4 s, select 1–3 s, Send → the devserver holds a message with flag 8192, one `audio/mp4` attachment, `duration: 2`, a waveform of 20 points; the uploaded bytes decode as AAC 48 kHz mono. In a call (`FakeRoom`): from the `Open` until the send, the room receives no audio from the microphone (the null host's tone never reaches it) and the devserver's voice state for the user has `self_mute: true`; after the send it has audio and `self_mute: false` again; with push-to-talk held during the recording the room still receives nothing; already muted beforehand → still `self_mute: true` and no audio after; mute toggled during the recording → the toggled state after; the same with the modal's Cancel and with a start failure (`unplug_input` before the start); the local settings file never contains the hold's mute. Presigned scenario and multipart scenario. Limit scenario at 2 s: auto-stop into review. Logout mid-recording: nothing sent, spool gone. A start-up sweep removes a planted leftover. Failed upload (the devserver refuses the first `PUT` or send, a scenario step): the `.m4a` stays; "Try again" sends a message with flag 8192, `duration` and `waveform`; the file is gone afterwards. Cancel mid-upload: no message, the composer's draft has no attachment, the file is gone. Slowmode scenario: Send is refused and no send request reaches the devserver while it runs. `DeleteFile` with a path outside `voice-messages/` deletes nothing. |
| UI | Model tests: the modal's actions; plus menu items and hints by permission; keybind gating. Golden images (§11). |
| Logs | The runtime test captures the log of a whole run and asserts that no file name, path or channel id appears. |

## 11. Screenshot scenes

New goldens in `crates/fluxer-ui/tests/screenshots.rs`, registered in `screenshot_suite.rs`
(a `VOICE_MESSAGE_SCREENS` list), with a row each in `docs/screenshots/README.md`, drawn in
the `fluxer-native-shots:u2204` container (lavapipe):

| Golden | Shows |
|---|---|
| `plus_menu_voice_message` | the item with the "Ctrl+Alt+V" hint |
| `plus_menu_voice_message_no_attach` | greyed, "You can't upload files in this channel." |
| `voice_message_modal_recording` | live waveform, "Recording", 0:12.3; `light_` twin |
| `voice_message_modal_reviewing` | the trim view, a selection, the playhead; `light_` twin |
| `voice_message_modal_too_short` | the error line under the controls |
| `voice_message_modal_permission` | the denied text and "Start recording" |
| `voice_message_modal_slowmode` | review with Send disabled and the countdown |
| `voice_message_failed` | the failed pending voice message with "Try again" |
| `voice_message_player` | the player with 32 bars, half played (§5.8); `light_` twin |
| `voice_panel_muted_while_recording` | the voice panel and user area with "Muted while recording", the mute button in the user's own (unmuted) state; `light_` twin |

Meter values and times are fixed in the scenes. Nothing animates in a golden.

## 12. Parity

Rows updated by the plan's last task:

| File:line | Row | To |
|---|---|---|
| `docs/parity/textchat.md:61` | Plus menu: "Send voice message" | done (modal; goldens `plus_menu_voice_message*`, `voice_message_modal_*`) |
| `docs/parity/dailyuse.md:313` | Keybind: Ctrl+Alt+V: voice message | done; Partial: not rebindable (fixed table, §5.3) |
| `docs/parity/usersettings.md:206, 253` | D9 / 15 Voice messages | done, with this spec and the plan |
| `docs/parity/textchat.md:117`, `dailyuse.md:337` | Voice messages in the player: bars | done (#635, folded in, §5.8) |

New rows in `docs/parity/textchat.md`, under the composer:
- the mic recorder: not built, as in the original desktop app (§5.1);
- the 0.5 s rule;
- the limit;
- the file (AAC/m4a for both paths; the modal deviates from the original's WAV);
- the errors.

Text to correct, so that no document says "Opus in Ogg":
- the Settings spec §4.2 (:335-341) gets a line "Amended 2026-12-04: AAC in .m4a, see the
  voice messages spec";
- the program overview row 15 gets this spec's link;
- the issue #1238 gets a comment.

## 13. Deviations from the original (deliberate)

1. The modal uploads AAC `.m4a` instead of WAV **[Charles]**.
2. The modal stops at `max_voice_message_duration` (§15 Q3).
3. Ctrl+Alt+V checks Attach Files on every path (§5.3), and it is not rebindable.
4. The recording uses the voice input device, not the OS default (§6).
5. Under slowmode, Send is disabled with the countdown in the modal (the original's modal
   ignores slowmode) (§5.7).
6. A failed voice message is retried as a voice message, and a cancelled one is discarded
   rather than put back in the draft as an ordinary attachment (§9.2).
7. In a call, the call is muted while a voice message records, and the previous mute state
   is restored afterwards, with "Muted while recording" shown (§6.1) **[Charles]**. The
   original leaves the call sending.

The first build's desktop mic button and its keyboard toggle were deviations too; they went
with the button (§5.1).

## 14. Risks and what could not be verified

- **Chromium's choices** for `audio/mp4` (AAC or Opus in MP4), bitrate and the default audio
  processing were not observed. The design does not depend on them: §5.5 picks its own
  numbers.
- **The web app and iOS** playing our `.m4a` as a voice message: expected (AAC-LC in an M4A
  container is the most widely supported audio format), but checked only by Charles
  (acceptance 1).
- **The media proxy** may rewrite `content_type` from its own probe (§3.5). For a valid
  m4a it reports `audio/mp4` *(unverified on his instance)*. If it said `video/mp4`, the
  server would refuse the waveform ("must be audio"). The runtime test cannot cover the real
  proxy; acceptance 1 does.
- **Encode time** for 20 minutes on Charles's slowest machine is not known. If it is long,
  the upload starts that much later (the modal is closed by then). Encoding while recording is the fallback (a
  plan-level change, same files).
- **The second tap** is new engine code on the real-time path. Its engine tests run on the
  null host only, so Charles's acceptance item 5 is the first real check.

## 15. Questions for Charles

**Settled on 2026-12-04 (coordinator), as our calls.** Charles may still overrule them.

- **Q1 — Two UIs** — *settled by Charles on 2026-12-05: no mic button on desktop, as in the
  original.* The first call was to build both (the mic button in the empty composer's right
  slot, and the modal); the button was built and then dropped before it merged. The modal
  opens from the plus menu and Ctrl+Alt+V, as in the original desktop app (§5.1).
- **Q2 — `mp4` now, r3 later** **[our call]**. The work builds on the `mp4` muxer that r1 and
  r2 already have. r3 (adds `ipod`, brand `M4A `) ships once w3-ci has merged, and the encoder
  then switches one constant (§7.3).
- **Q3 — The modal stops at the server limit and goes to review** **[our call]** (§5.4).
- **Q4 — #635 is folded in** as the last task: waveform bars in the player (§5.8)
  **[our call]**.

**Settled by Charles (2026-12-04):**

- **Q5 — The call hears you: no.** The call is muted (normal self-mute, visible to others)
  while a voice message records. The previous state is restored exactly, the user's latest
  toggle wins, push-to-talk sends nothing, and "Muted while recording" is shown. This is a
  deviation from the original; the spec is §6.1. Our calls inside it: the hold mechanism,
  the modal's review not muting, and a deafen taking effect at once.

Our other calls, for review but not blocking:
- 96 kbit/s mono at 48 kHz (§5.5);
- the spool on disk (§7.1);
- one recorder app-wide (§5.6);
- the voice input device, not the OS default (§6);
- slowmode disables Send with the countdown and nothing is queued (§5.7);
- the retry and cancel path of a voice upload (§9.2).
