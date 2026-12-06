# Fluxer Native — Read aloud (design)

**Status: implemented on `feat-read-aloud` (2026-12-04).** Deviations found during the build,
each marked where it applies: eSpeak NG ships all of its data (a pruned set crashed on scripts
whose dictionary was missing; §8.1); ONNX Runtime comes from Microsoft's NuGet package
(GitHub's repository answered 404; §7.1); `th` maps to eSpeak NG's Thai voice (§8.1); the
first chunk of a message is at most 70 characters and the next item's first chunk is
pre-rendered (Charles, §14); on Windows, ONNX Runtime needs the Visual C++ runtime, whose
DLLs ship app-local next to the exe (Charles, 2026-12-04; `tools/onnxruntime/README.md`). Acceptance: `docs/acceptance/read-aloud.md`.

Date: 2026-12-04. Status: **Approved by Charles, 2026-12-04** (Q1–Q4 settled the same day, §14). Plan: `docs/superpowers/plans/2026-12-04-fluxer-native-read-aloud.md`. Amended the same day with the builder check (go/no-go bar, eSpeak NG on Windows, `open_speech`, system-message text in core, no app locale) and with Charles's answers (`/tts` from every channel, the `/tts` queue, eSpeak NG as the Linux system voice, the account's `locale`).
Issue: #1239 ("User settings follow-up 16: Read aloud"). It absorbs #928 (the Notifications
placeholder names the wrong sub-project).

This is the follow-up sub-project 16 of User settings, proposed in Settings spec §4.2
(`2026-11-22-fluxer-native-settings-design.md:343-347`, cited as *Settings §n*). It covers:
- "Speak message";
- `/tts` (sending it and hearing it);
- automatic narration;
- Notifications → Text-to-speech;
- the Accessibility tab's speech speed;
- the fork's "Natural voice" (Kokoro-82M) and "Narrator voice";
- the system voice as fallback.

Decisions are marked like this:
- **[Charles]**: Charles decided it on 2026-12-04 when he assigned this design. It is binding.
- **[our call]**: this design chose it. Charles may overrule it.

Paths:
- **Original**: the web app and the desktop shell of Charles's fork, read only at
  `~/src/fluxer-soundboard` (`main`). The natural voice is commit `838631e63`.
  - `A/` is `fluxer_app/src/features/`.
  - `VT` is `A/voice/utils/VoiceTtsUtils.tsx`.
  - `KC` is `packages/desktop_ipc/src/NaturalTtsContract.ts`.
- **Flaxative**: paths are relative to `origin/settings` at `86286426f`.

Evidence marks:
- **source**: read in one of the two trees.
- *(unverified)*: from memory or third-party documentation, not checked for this document. The
  plan's first tasks measure or check each of these (§12).

Why this matters: Charles and his server's members use read-aloud for fun (`/tts` jokes), so
the quality of the voice is the point of the sub-project, not only accessibility. **[Charles]**

---

## 1. Intent and scope

Flaxative reads messages aloud as the original does. In English it uses the same natural voice
as Charles's fork (Kokoro-82M, 12 US and UK voices), run on the CPU inside the app. The system
voice speaks while that voice is not ready yet, and for languages other than English.
**[Charles]**

**Goals**
- G1, parity triggers: "Speak message" in the message context menu (§3.1). `/tts` sent from
  the composer (§3.2) and heard when it arrives (§3.3). Automatic narration (§3.4).
- G2, parity settings: Accessibility → Text-to-speech (speed, "Natural voice", "Narrator
  voice", "Play sample"). Notifications → Text-to-speech ("Enable /tts speech playback", the
  narration mode). Synced keys stay compatible with the web app (§5).
- G3, `/tts` from **every** channel: a `/tts` message is read aloud by default from **any**
  channel, not only the one being viewed **[Charles, Q1]**.
  - The exceptions are the existing gates: the channel, its category or its server is muted
    for the user; the author is blocked; the user is self-deafened.
  - The opt-out is the original's "Enable /tts speech playback" (field 49, default on).
  - This deliberately undoes the original's fe4bb4386 (#3484) for `/tts`. Narration keeps the
    original's modes (§3.3, §5.2).
- G3b, `/tts` queue: `/tts` messages queue and each plays in full, one after the other. At
  most 10 wait; when an 11th arrives, the oldest waiting one is dropped. "Stop speaking"
  clears the queue **[Charles, Q2]** (§4.1).
- G4, natural voice: the Kokoro-82M **q8** model (`model_quantized.onnx`, 92,361,116 bytes,
  the fork's web asset, `KC:20-24`). It runs on ONNX Runtime on the CPU, **with at most 2
  threads**. **[Charles]**
  - Confirmed on 2026-12-04. The go/no-go bar of §7.1 stays: if it is missed, the numbers go
    to Charles.
  - It is downloaded from Hugging Face the first time it is needed, checked against its
    SHA-256, and cached. **[Charles]**
  - It is loaded on the first speech, not at startup, because Flaxative autostarts at login.
    It then stays loaded until the app quits or the natural voice is switched off. It is never
    unloaded for being idle. **[Charles]**
- G5, phonemes: eSpeak NG, following the kokoro-js algorithm the fork ports
  (`A/voice/utils/kokoro_tts/KokoroTtsPhonemes.ts`). eSpeak NG's GPL-3 licence is acceptable
  **[Charles]** (§8).
- G6, system voice **[Charles, Q3]** (§7.5):
  - Windows: WinRT `SpeechSynthesizer`.
  - Linux: **eSpeak NG's own voice**, the robotic one, as the fork's meSpeak fallback is. It
    is synthesised in-process. There is **no speech-dispatcher**.
- G6b, speech locale **[Charles, Q4]**: the account's synced `locale` user setting decides
  which voice speaks (§6.1).
  - "The account" is the one the message belongs to. For "Speak message" and the settings
    sample, it is the account shown.
  - English locales use the natural voice.
  - Other locales use the system voice in that language: WinRT on Windows, the eSpeak NG voice
    for that language on Linux.
  - eSpeak data ships for the languages Fluxer supports (§8.1).
- G7: **all** speech plays through `fluxer-audio`, on the user's chosen device and the sounds
  route (§7.3). This includes the natural voice, WinRT and eSpeak NG.

**Non-goals**
- Languages other than English for the natural voice. The fork ships only English, because
  its eSpeak build carries English only (`A/voice/utils/kokoro_tts/KokoroTtsCatalog.ts:13`).
- speech-dispatcher, or any other speech service of the desktop (Q3).
- Keyboard-mode `S` ("Read message aloud", `A/input/state/InputKeybind.ts:347-353`). Flaxative
  has no keyboard mode for messages yet. See §13.
- Ducking other audio while speech plays. The original does not duck (§7.3).
- The screen reader's "Announce new messages" (`screenReaderAnnounceNewMessages`). It belongs
  to accessibility, not to read aloud.
- macOS.

## 2. What exists today

### 2.1 The original (source)

The fork's read-aloud is one singleton, `VT`, with three engines behind it. It picks them in
this order:
1. **The natural voice** (`KokoroTtsEngine`, `VT:195-216`), when all of these hold:
   - "Natural voice" is on;
   - the engine is supported;
   - the UI locale is English (`resolveKokoroVoice`, `KokoroTtsCatalog.ts:35-45`).
   - On desktop it runs the **fp32** model on `onnxruntime-node` in the main process
     (`fluxer_desktop/src/main/NaturalTts.ts`). That uses up to 4 threads (`:117-119`), and the
     commit message measures about 0.35 s for a 4 s sentence.
   - On the web it runs the q8 model in a WebAssembly worker (`KokoroTtsWorker.ts:136-152`).
2. **The system voice** (`speechSynthesis`, `VT:218-228`). On Linux it counts as unavailable
   when it has no voices (`VT:134-136`).
3. **meSpeak**, eSpeak compiled to WebAssembly (`VT:229-231`).
4. **Nothing.** "Speak message" then opens `TtsUnsupportedModal` (`VT:79-91, 461-466`).

**Flaxative takes the fork's web choice of model (q8), not its desktop choice (fp32).
[Charles]** The fork's own comment says fp32 is "about three times faster than the quantised
model" on a native multi-threaded runtime (`KC:26`). §10.2 makes the speed of q8 at 2 threads
something the plan measures.

The text-to-tokens path, the catalogue and the download are described where they are
implemented (§6, §7).

### 2.2 Flaxative (source)

- **Nothing speaks.**
  - The Accessibility "tts" section is folded away (`crates/fluxer-ui/src/screens/settings/accessibility.rs:242-244`).
  - Notifications → "text-to-speech" is a placeholder: `settings_tabs.rs:335` and `:352`
    `section!(…, 16)`, drawn by `screens/settings/placeholder.rs:11`.
- **Parity rows marked `later (16)`:**
  - `docs/parity/textchat.md:149` (Speak message);
  - `docs/parity/shell.md:113` (Notification settings 62);
  - `docs/parity/usersettings.md:121` (Accessibility 57), `:155` (Notifications 84), `:214`
    (D17) and `:254`;
  - `docs/parity/settings.toml:1428-1436` (`accessibility-natural-voice`, owner `"16"`).
- **The wire already carries `tts`.**
  - `SendMessageRequest.tts`, skipped when false: `crates/fluxer-proto/src/models/message.rs:424-425`.
  - `Message.tts`: `message.rs:57-58`.
  - The devserver echoes it: `crates/fluxer-devserver/src/chat.rs:1413-1414`.
  - Pending echoes hard-code `tts: false`: `chat/composer.rs:1045`, `messages.rs:984`.
- **Slash commands are autocomplete only.**
  - `/tts` is listed in `chat/autocomplete.rs:138-152`.
  - Choosing it inserts the text. Nothing runs on send, so `/tts hi` goes out as literal
    text today.
- **Synced preferences.**
  - `prefs::accessibility::AccessibilityPrefs` (`crates/fluxer-proto/src/prefs/accessibility.rs:196`)
    keeps the bytes of fields it does not own.
  - It owns 17 fields (table at `:12-31`). It does not own field 49 (`enable_tts_command`) or
    field 50 (`tts_rate`) yet.
- **Notifications.**
  - `notifications::notification_for` (`crates/fluxer-core/src/notifications.rs:67-127`) is
    called from `App::apply` (`app.rs:1600-1604`). It decides on each `MESSAGE_CREATE`, across
    accounts, with "looking at it" defined at `:103-106`.
  - `body` / `plaintext` (`:240-300`) already turn mentions and custom emoji into names.
- **Context menu.** `chat/actions.rs:680-780`.
  - The utility group starts with `CopyText` when `effective_content` (`:469`) is not empty
    (`:729-731`).
  - Labels are in `crates/fluxer-ui/src/screens/main/message_actions/mod.rs:166,425`.
- **Audio.** Covered in §7.3. In short:
  - a 48 kHz mixer;
  - `OutputRoute::{Voice, Sound}` with an exhaustive `output_route` (`crates/fluxer-audio/src/engine.rs:105-130`);
  - the "stream output device" for sounds (`StreamOutput`, `:93`, #1000);
  - streamed PCM through `open_media` → `MediaAudio::push` (`engine.rs:589`, `media.rs:126`);
  - one-shot clips through `play_clip` (`engine.rs:461`);
  - no ducking anywhere.
- **Downloads.** `crates/fluxer-platform/src/update/download.rs` is a resumable downloader
  that checks SHA-256 and reports progress and cancellation (`Downloader::download`, `:169`),
  over `update/http.rs` (same-origin redirects only). FFmpeg is fetched at build time by
  xtask from a lock file (`xtask/src/ffmpeg.rs`, `tools/ffmpeg/ffmpeg.lock`). Game icons use
  the image cache (`crates/fluxer-platform/src/images.rs`).
- **ONNX.**
  - There is no `ort` in `Cargo.lock`.
  - `tract-onnx` 0.23.10 is present through `third_party/deep_filter` (`Cargo.lock:7744`,
    `Cargo.toml:88-91`, opt-level overrides at `:251-265`).
- **Licences.**
  - `deny.toml:73-107` allows permissive licences only. Its one copyleft exception is
    `fluxer_markdown_parser` (AGPL-3.0-or-later), with the note "linking it makes the client
    binary AGPL-3.0-or-later".
  - README "Licences" is `README.md:190-206`.

## 3. Triggers (original, source)

Every trigger goes through `speakText` (`VT:189-216`). That function first calls
`stopSpeaking()` (`VT:192`), so **anything new interrupts whatever was speaking. There is no
queue** (§4).

### 3.1 "Speak message"

- **Where.** The message context menu's utility group, after "Copy text"
  (`A/channel/components/MessageActionMenu.tsx:407-421`). It is shown when:
  - an engine exists (`TtsUtils.isSupported()`);
  - voices are ready (`hasVoices`, polled every 100 ms, `:200-212`);
  - the effective content is not blank (`effectiveContent.trim()`). The effective content is
    the content, or the first forward's (`MessageActionUtils.tsx:98-104`).
- **Toggle.**
  - While anything is speaking, the item reads "Stop speaking", and choosing it stops all
    speech (`VT:467-470`). Otherwise it reads "Speak message".
  - The menu stays open (`closeOnSelect: false`).
  - The keybind is `message_speak`, `S` in keyboard mode (out of scope, §1).
- **Text.** It is the **raw** content (`MessageActionUtils.tsx:723-725`). Only the generic
  cleaning applies (§3.6): it gets no "X said:" prefix, and mentions, markdown and emoji are
  not cleaned. A mention is spoken as `<@123…>`.
  - **Deviation [our call]:** Flaxative runs "Speak message" through the cleaner of §3.6
    (mentions, emoji, markdown, code, spoilers), still without the "X said:" prefix. Reading
    snowflake digits aloud is a defect, not behaviour anyone wants kept.
- **Unsupported.** With no engine at all, the original opens `TtsUnsupportedModal`
  ("Text-to-speech not supported", `A/voice/components/alerts/TtsUnsupportedModal.tsx:9-16`).
  That text is about browsers. Flaxative's equivalent is §7.5.

### 3.2 `/tts` — sending

- **Parse.** `/tts ` followed by text that is not blank (`A/devtools/utils/CommandUtils.ts:150-156`).
  The autocomplete entry needs `SEND_TTS_MESSAGES` (`A/devtools/hooks/useCommands.ts:165-170`).
- **Send** (`A/messaging/hooks/useTextareaSubmit.ts:612-619`). The content without the
  prefix is sent with `tts: true`. Custom emoji availability and mention confirmation are
  checked as for any message.
- **Switch off.** When "Enable /tts speech playback" is off, the `tts` branch is empty
  (`:595`). Control falls through to the plain send (`:647-652`), so `/tts hi` goes out as
  literal text. That matches the switch's description, "Disabling the setting keeps those
  commands as regular text" (`notifications_tab/TextToSpeech.tsx:45-47`).
- **The server** decides whether `tts` sticks for a sender without `SEND_TTS_MESSAGES`
  *(unverified; the plan checks the API and the devserver, §11.4)*.
- **Flaxative.** The composer's send path gains a parsed `/tts` (§9.4).

### 3.3 `/tts` — hearing

`handleIncomingTtsMessage` runs for **every** `MESSAGE_CREATE`
(`A/messaging/events/MessageCreate.ts:45`), including the user's own echo. Its gate,
`shouldSpeakMessage` (`VT:491-504`), works in this order:
1. Self-deafened: nothing is spoken (`:492-494`).
2. **"Enable /tts speech playback" is on, `message.tts` is true, and the user is viewing that
   channel: speak** (`:495-498`). This includes the user's own `/tts`.
3. Otherwise the user's own messages are not spoken (`:499-501`).
4. The narration mode decides (§3.4).

Then `VT:506-578` applies, for both cases:
- skip a message spoken recently (§4);
- skip a blocked author (`:517`);
- skip an unknown channel;
- skip a muted guild, channel or parent category (`:524-529`).

"Viewing" is `Notification.isViewingChannel`: the visible channel, or the open thread
(`A/ui/state/Notification.ts:220-222`). **Window focus does not count.**

The rules do **not** check:
- do-not-disturb;
- `SUPPRESS_NOTIFICATIONS`;
- streamer mode;
- the desktop-notification switch.

Flaxative keeps them as they are **[our call: parity]**.

**Flaxative's rule 2 [Charles, Q1].** "Enable /tts speech playback" is on and `message.tts` is
true: speak it from **any channel**, whether viewed or not. The user's own `/tts` echo is
included, as in the original. The remaining gates are unchanged:
- self-deafened (rule 1);
- a blocked author;
- an unknown channel;
- a muted channel, parent category or server.

A DM that is not muted counts. This deliberately undoes fe4bb4386 (#3484) for `/tts` only.
Rules 3 and 4, and the narration modes of §3.4, stay as the original has them. With the switch off, a `/tts` message
goes on to rules 3 and 4 like any other message, so narration may still read it. That is the
original's behaviour.
- **Threads [our call]:** a muted thread, judged as `notif_settings` judges it for
  notifications (`notifications.rs:12-16`), also counts as muted.
- **Multi-account:** each account's own mutes, blocks and synced field 49 apply to its own
  messages, on every account and not only the one in front.

### 3.4 Automatic narration (Notifications → Text-to-speech)

`TTSNotificationMode` (`A/ui/state/Notification.ts:70-74`) has three values. The default is
`NEVER` (`:103`):

| Value | Label (TextToSpeech.tsx) | Rule (VT:502-503) |
|---|---|---|
| 0 `FOR_ALL_CHANNELS` | "Every channel": "Let every incoming message be spoken, regardless of which channel is open." (`:17-24`) | any message from someone else |
| 1 `FOR_CURRENT_CHANNEL` | "Active channel only": "Narrates only the channel you're viewing. Narration follows you between channels." (`:25-32`) | someone else's message in the viewed channel |
| 2 `NEVER` | "Never automatically": "Remain silent unless someone runs /tts in the channel you're viewing." (`:33-40`) | nothing |

Section title: "Automatic message narration", "Converts incoming content to speech, regardless
of whether it came from /tts." (`:49-56`).

Narration also speaks system messages, as `SystemMessageUtils.stringify` writes them
(`VT:531-539`).

**In Flaxative**, the system-message texts are built in the UI layer, in
`crates/fluxer-ui/src/widgets/message_content/system.rs`:
- `model` at `:255`;
- `call` at `:395`;
- `call_duration` at `:71`;
- `JOIN_MESSAGES` at `:28`;
- the `Part` / `SystemModel` types at `:189-233`.

**[our call]** The text builders move into `fluxer-core`, in a new `chat::system_text`
module, with the model types: `SystemModel`, `Part`, `Link`, `SystemIcon`,
`join_message_index` and the call duration.
- Only the iced rendering stays in `system.rs` (`icon`, `content`, `words`, `strong`). The UI
  calls the core builders.
- `read_aloud` flattens the same `SystemModel` to a sentence. Narration and the message list
  then never disagree on what a system message says.
- The move happens before any read-aloud code. No UI change is expected, and the goldens
  prove it.

### 3.5 What is said

- **Non-user message types** (anything but `DEFAULT`, `REPLY`, `CLIENT_SYSTEM`, `VT:474-476`):
  the stringified system message. If there is no text, nothing is said.
- **Blank content**, checked in this order (`VT:478-489`):
  - a sticker: "{authorName} sent a sticker";
  - attachments: "{authorName} sent an attachment" / "… sent # attachments";
  - an embed: "{authorName} sent an embed";
  - otherwise nothing.
- **Text:** "{authorName} said: {formatted}". A reply whose referenced message is **loaded**
  gets "Replying to {replyAuthorName}, {authorName} said: {formatted}" (`VT:556-577`,
  `A/voice/utils/TtsTextFormatter.ts:47-56, 145-148`).
- `authorName` is the nickname in that guild (`NicknameUtils.getNickname`).

### 3.6 How text is cleaned

**Message formatter** (`TtsTextFormatter.ts:115-149`), in order:

1. A fenced code block becomes " code block ".
2. `||spoiler||` becomes "spoiler".
3. `<@id>` / `<@!id>` becomes the nickname, or "unknown user".
4. `<@&id>` becomes the role name, or "unknown role".
5. `<#id>` becomes the channel name, or "unknown channel".
6. `<:name:id>` / `<a:name:id>` becomes "emoji {name}".
7. `</name:id>` becomes "slash {name}".
8. `<t:unix:style>` becomes the formatted date and time (style map `:57-64`, default
   ShortDateTime).
9. Inline code, masked links (`[text](url)` → text), `***`, `**`, `__`, `~~` and `*`
   are unwrapped.
10. A leading `>` and headers (`#`, `##`, `###`, `-#`) are dropped.
11. Whitespace is collapsed.

**Generic step for every engine** (`A/voice/utils/TtsSpeechUtils.ts:114-131`):
- A bare URL becomes its domain (`https://x.y/z` → "x.y", `:7, 46-48`).
- Whitespace is collapsed.
- An optional cap applies, at a word boundary.

**Chunking** (`TtsSpeechUtils.ts:76-112`):
- It prefers `. ! ? ; : ,` and then a space, past half the limit.
- Chunks are 180 characters for the system voice and **140 for the natural voice**
  (`VT:48-49`), so the first chunk is synthesised quickly.

**Not cleaned:**
- Unicode emoji go to the engine as they are.
- Narration has no length cap. Only `speak()`, the sample, caps at 2000 (`VT:659-668`).

**Kokoro's own normalisation** follows in §6.2.

Flaxative ports this formatter into `fluxer-core` (§9.2). The core already has
`notifications::plaintext` for mention and emoji names, but its output differs: it writes
"@name" and keeps markdown. **[our call]** The read-aloud formatter is a separate function,
with the original's tokens. It shares `resolve`'s lookups.

## 4. Queueing, interruption and stopping (original, source)

- **No queue.**
  - Each new speech stops the current one (`VT:192`).
  - A session counter makes callbacks from older sessions inert (`VT:114-121, 123-132`).
  - So in a busy channel with "Every channel", each message cuts off the one before.
- **Duplicates.** The last 10 spoken message ids are remembered, and a message already among
  them is not spoken again (`VT:47, 157-163`).
- **Stops**, each calling `stopSpeaking`:
  - "Stop speaking" (any speech, `VT:467-470`);
  - the message being spoken is deleted (`VT:580-584`, called from
    `A/messaging/events/MessageDelete.ts:32`);
  - the user switches to a channel other than the speaking message's (`VT:586-590`). Speech
    with no message, such as "Speak message" and the sample, has no `currentMessage` and is
    not stopped this way;
  - the speed is changed while the sample plays (`AccessibilityTab.tsx:265-273`);
  - "Natural voice" or the narrator voice is changed (`NaturalVoiceSettings.tsx:79-86`);
  - the Accessibility TTS panel is left (`AccessibilityTab.tsx:278-282`).
  - Bulk delete does not stop speech (`MessageDeleteBulk.ts` does not call TtsUtils).
    **[our call]** Flaxative stops on a bulk delete that includes the message.
- **Natural voice pipeline.**
  - Every chunk is queued for synthesis up front, and chunk *n+1* is synthesised while
    chunk *n* plays (`VT:261-265`). Playback is chunk after chunk, with a small gap at each
    `onended`.
  - If the **first** chunk fails, the whole text goes to the system voice (`VT:286-289`).
  - If a later chunk fails, speech ends with `synthesis-failed` (`VT:291-294`).
- **While the model loads** (`VT:200-215`). If the engine is not ready, `prepare` starts the
  load, and speech waits **up to 3 s** (`NATURAL_VOICE_LOAD_WAIT_MS`, `VT:50-51`). If the
  model is ready by then, the natural voice speaks; otherwise the system voice speaks this
  utterance. A model already downloaded loads "in about a second" (`VT:204`), so after the
  first download the natural voice speaks from the first speech.
- **After a failed load,** nothing is retried for 5 minutes (`KokoroTtsEngine.ts:18-19,
  103-115`; `NaturalTts.ts:35, 173-178`).

**Flaxative keeps the duplicate rule, the pipeline, the 3 s wait and the retry delay [our call:
parity]. It replaces "no queue" with §4.1.**

### 4.1 Flaxative: the `/tts` queue and how the triggers interact

**[Charles, Q2]** sets the `/tts` queue:
- `/tts` messages play **one after the other, each in full**. They never interrupt each other.
- **At most 10 wait.** When an 11th arrives, the **oldest waiting** one is dropped (the
  playing one is not waiting).
- **"Stop speaking" clears the queue** and stops whatever plays.

**[our call]** Everything else, by kind of speech:

| Kind | When something else plays | What it does to the `/tts` queue |
|---|---|---|
| **Manual** ("Speak message", "Play sample") | The menu only offers "Speak message" when nothing is speaking (it shows "Stop speaking" otherwise, §3.1). The sample interrupts whatever plays, as in the original. | An interrupted `/tts` is dropped, not replayed. The waiting queue resumes after the sample. |
| **`/tts`** | It interrupts a **narration** that is playing, because `/tts` is the point of the feature. It waits behind a manual speech or another `/tts`. | It joins the queue's end. |
| **Narration** (§3.4) | It never interrupts `/tts` or manual speech. It waits in a **single slot**, and a newer narration replaces the waiting one. A narration interrupts a playing narration, as in the original. | It plays only when the queue is empty. |

**Other stops [our call]:**
- **Deleting a message** removes it from the queue or the slot. If it is playing, it stops,
  and the next item starts.
- **Switching channels** stops and drops only a narration taken under "Active channel only".
  `/tts` is read from every channel, so it is not stopped by a channel switch.
- **Self-deafening** stops automatic speech (`/tts` and narration) and clears the queue and
  the slot. Manual speech continues.
- **Changing the speed, "Natural voice" or the narrator voice** stops the current item, as the
  original does. The queue continues with the new settings.
- **Leaving the Accessibility panel** stops the sample only.
- **Duplicates.** An id already among the last 10 spoken, or already waiting, is not queued.

## 5. Settings and their keys

### 5.1 The original (source)

| Setting | UI | Key | Stored | Default |
|---|---|---|---|---|
| Speech playback speed: "Choose a speed for spoken text." | Accessibility → Text to speech, combobox `x0.1 x0.5 x1.0 x1.5 x2.0` (`AccessibilityTab.tsx:65-70, 94, 234-276`) | `ttsRate` → `accessibility.proto` **field 50 `tts_rate`** (double) | **synced** (`Accessibility.ts:799-912, 1003`) | 1.0, clamped 0.1–2.0 (`:745, 1435`) |
| Natural voice | switch (`NaturalVoiceSettings.tsx:22-31, 100-106`) | `NaturalTtsPrefs.enabled` | **local** ("the voice model is downloaded per device", `A/voice/state/NaturalTtsPrefs.ts:8-19`) | on |
| Narrator voice | combobox, shown when on and English (`:107-117`), "{name} · {language}" | `NaturalTtsPrefs.voiceId` | local | `af_heart` (`KC:118`) |
| Play sample / Silence sample | button; line "Doc, I'm from the future. …" (`user/utils/UserMessageDescriptors.ts:128-130`) | — | — | — |
| Enable /tts speech playback | Notifications → Text-to-speech switch (`TextToSpeech.tsx:41-48, 92-98`), with "Adjust playback speed in Accessibility." link (`:99-120`) | `enableTTSCommand` → `accessibility.proto` **field 49 `enable_tts_command`** (bool) | **synced** | **on** (`Accessibility.ts:744`; an absent field keeps it, `:1002`) |
| Automatic message narration | radio, three values (§3.4) | `Notification.ttsNotificationMode` | **local** (`makePersistent`, `Notification.ts:153-159`) | `NEVER` |

**Natural voice status lines** (`NaturalVoiceSettings.tsx:36-48, 88-97`), shown below the
controls:
- "Downloading the voice model… {percent}%";
- "The voice model couldn't be downloaded, so your system voice is used for now.";
- "Natural voices aren't available in your language yet, so your system voice is used."

The switch's description carries the size: "Read messages aloud with a lifelike voice that
runs on this device. The voice model ({size}) downloads the first time it is needed." The
fork's desktop shows "325 MB" (fp32). Flaxative shows "92 MB" (q8).

### 5.2 The `/tts` default: what it flips **[Charles]**

**Charles's assignment** says the original reads `/tts` messages from others only when the
user has turned that on, and Flaxative should read them by default with an opt-out. The source
says otherwise:
- **The original already reads `/tts` by default.**
  - The setting that gates it is `enable_tts_command` (field 49), and it defaults to
    **true** (`Accessibility.ts:744`).
  - A proto without the field keeps that default (`:1002`, `optional bool`,
    `accessibility.proto:65`).
  - `shouldSpeakMessage` speaks a `tts` message whenever the setting is on and the channel is
    viewed (`VT:496`), even with narration on "Never automatically", whose own description
    says so (`TextToSpeech.tsx:37-38`).
  - The default has been `true` since the fork's initial commit (`git log -S`).
  - The last related change in the history was fe4bb4386 "limit /tts playback to the viewed channel
    (#3484)".
- **What a user may have "turned on"** is the narration mode (local, default `NEVER`). That
  setting reads *every* message, not `/tts`.

So, as written, the deviation is already the original's behaviour. **This design maps it
like this:**
- **The opt-out is the original's switch**, "Enable /tts speech playback", stored in synced
  field 49:
  - default on;
  - an absent field means on;
  - Flaxative writes the field only when the user changes it (as `AccessibilityPrefs` does
    for its other fields).
  - Existing values carry over in both directions: a user who turned it off on the web has it
    off in Flaxative, and the reverse.
- **No synced key is reinterpreted**, so the web app and Flaxative never disagree about one
  value.

**[Charles, Q1]** The deviation is where `/tts` is read, not its default:
- It is read from **every channel** that is not muted (§3.3, "Flaxative's rule 2").
- There are **no** separate send and hear switches. "Enable /tts speech playback" stays the one
  opt-out for both, as in the original.

So the only change from the original is that the "viewed channel" condition is dropped. The
synced key is reused with its exact meaning ("let /tts play and send"). A user who switched it
off on the web stays opted out in Flaxative.

### 5.3 Flaxative

**Synced** (`fluxer-proto::prefs::accessibility`): two new owned fields, 49
`enable_tts_command` (bool) and 50 `tts_rate` (f64). They go through the existing write queue
(`crates/fluxer-core/src/settings/queue.rs`).
- Reads clamp `tts_rate` to 0.1–2.0 and snap it to the nearest preset, as
  `getNearestTtsRate` does (`AccessibilityTab.tsx:96-104, 275-276`).
- **[our call]** Flaxative snaps on read and writes the snapped value only when the user
  changes it. The original writes the snapped value back as soon as the panel opens.

**Local** (`LocalSettings`, a new `ReadAloudLocal` table next to `AccessibilityLocal`,
`crates/fluxer-core/src/settings/local.rs`):
- `natural_voice: bool`, default on;
- `narrator_voice: String`, default `af_heart`, and an unknown id falls back as `KC:122-124`
  does;
- `narration: Narration { EveryChannel, CurrentChannel, Never }`, default `Never`.

**Parity rows**, in `docs/parity/settings.toml`:
- `accessibility-natural-voice` becomes `done`;
- new entries: `accessibility-tts-rate` (synced 50), `accessibility-narrator-voice`,
  `accessibility-tts-sample`, `notifications-tts-command` (synced 49) and
  `notifications-tts-narration`. The note of `notifications-tts-command` records the
  all-channels deviation (Q1);
- `docs/parity/shell.md:113` and `usersettings.md:155` note the deviation and the `/tts`
  queue (Q1, Q2);
- `settings_tabs.rs:335,352` keep owner 16 until built, then gain their `built()` arms
  (`screens/settings/mod.rs:953`). This also fixes #928.

## 6. The natural voice: text → phonemes → tokens

### 6.1 Assets (source, `KC`)

- **Base URL**: `https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX/resolve/1939ad2a8e416c0acfeecc08a694d14ef25f2231`.
  The revision is pinned (`KC:6-7`).
- **Model** `onnx/model_quantized.onnx`: 92,361,116 bytes, SHA-256
  `fbae9257e1e05ffc727e951ef9b9c98418e6d79f1c9b6b13bd59f5c9028a1478` (`KC:20-24`).
- **Voices** `voices/<id>.bin`: 510 × 256 little-endian f32 = 522,240 bytes each. Each has its
  own SHA-256 (`KC:43-116, 120-128`). They are downloaded per voice when first needed.
- **The 12 voices**, best first, as in `KC:42`:

| US | UK |
|---|---|
| `af_heart` Heart, `af_bella` Bella, `af_nicole` Nicole, `af_sarah` Sarah, `af_kore` Kore, `am_michael` Michael, `am_fenrir` Fenrir, `am_puck` Puck | `bf_emma` Emma, `bf_isabella` Isabella, `bm_george` George, `bm_fable` Fable |

- **Language.** Any voice may read any English locale (`KokoroTtsCatalog.ts:35-45`).
  - The locale is the **user's app locale** (`UserSettings.locale`), not the message's
    language.
  - `en-GB` maps to the UK accent, and other `en*` locales to the US accent.
  - The eSpeak voice is `en-us` for US voices and `en` for UK ones (`:14-17`).
  - A locale that is not English means the system voice (§7.5).
  - **Flaxative has no app locale.** Its interface is English only, with no i18n catalogue
    (Settings spec D25, `2026-11-22-fluxer-native-settings-design.md:143`).
  - **The speech locale [Charles, Q4]** is the account's synced `locale` user setting
    (`fluxer_proto::models::settings::UserSettings::locale`, `models/settings.rs:104`).
    - For a message, it is the account the message belongs to.
    - For "Speak message" and "Play sample", it is the account shown (the front one).
    - **[our call]** A missing or empty `locale` counts as `en-US`, Fluxer's default.
  - **The voice it chooses:**
    - English (`en`, `en-*`): the natural voice, with the accent mapping above.
    - Any other locale: the system voice in that language (§7.5).
    - "Speech locale" below always means this.
- **Model I/O** (`KokoroTtsWorker.ts:199-212`, `NaturalTts.ts:202-217`):
  - inputs: `input_ids` int64 `[1, n]`, padded with id 0 at both ends; `style` f32 `[1, 256]`,
    which is row `min(n_phonemes, 509)` of the voice table; `speed` f32 `[1]`, clamped to
    0.5–2.0;
  - output: `waveform`, f32 mono at **24,000 Hz** (`KC:9`).

### 6.2 The kokoro-js algorithm, as the fork ports it (`KokoroTtsPhonemes.ts`)

1. **Normalise** (`:170-201`):
   - curly quotes become straight, and `«»` become `“”`, which become `"`;
   - parentheses become `«»`, so that they survive as punctuation;
   - whitespace other than spaces is collapsed;
   - English rules: Dr/Mr/Ms/Mrs, "etc.", "yeah", years and clock times (`splitYear`),
     thousands separators, `$`/`£` money (`flipMoney`), decimal "point" numbers, ranges
     `n-m` → "n to m", possessive `'S`, and acronyms with dots.
2. **Split** on runs of punctuation `;:,.!?¡¿—…"«»“”(){}[]`. Punctuation runs are kept
   verbatim (`:130-131, 203-214`).
3. **Phonemise** each text part with eSpeak NG (IPA), and join each part's lines with spaces
   (`:232-244`).
4. **Post-process** (`:216-228`):
   - the "kokoro" fix;
   - `ʲ`→`j`, `r`→`ɹ`, `x`→`k`, `ɬ`→`l`;
   - a space before "hundred";
   - `" z"` before punctuation becomes `"z"`;
   - US only: `nˈaɪnti` becomes `…di`.
5. **Chunk** to at most 509 phonemes, at a space past half the limit (`:247-259`).
6. **Map** to ids with the 114-symbol vocabulary (`:9-125`). Unknown symbols are dropped,
   and the sequence is padded with 0 at both ends (`:261-269`).

**In Flaxative.** Steps 1, 2, 4, 5 and 6 are pure Rust in `fluxer-speech::kokoro::text`.
Step 3 calls eSpeak NG through FFI (§8.1): `espeak_TextToPhonemes` with IPA output, the way the
`phonemizer` npm package (1.2.1, `fluxer_app/package.json:220`) calls its WebAssembly build.
**[Charles]**

**Fixtures (§11.1)** pin Flaxative's output against the fork's TypeScript run over the same
eSpeak NG version.

## 7. The engine

### 7.1 ONNX Runtime: evaluation

| | `ort` (2.x) + ONNX Runtime | `tract-onnx` (already in the tree) |
|---|---|---|
| Runs Kokoro q8 | yes. ONNX Runtime is what the fork uses (web and node) | **unknown.** The q8 export uses dynamic-quantisation ops (`DynamicQuantizeLinear`, `MatMulInteger`, `ConvInteger`) *(unverified)* and an iSTFT decoder. Whether tract supports all of them is the spike's first question |
| Speed at 2 threads | the reference | usually slower than ORT on quantised convolution *(unverified)* |
| Thread cap | `intra_op_num_threads(2)`, `inter_op_num_threads(1)`, and spinning off (`session.intra_op.allow_spinning = 0`) so that an idle session does not burn a core | its own pool; checked in the spike |
| What ships | the ONNX Runtime shared library: `libonnxruntime.so.1.x` / `onnxruntime.dll`, roughly 15–25 MB each *(unverified, measured in the spike)* | nothing: pure Rust in the binary |
| Licence | `ort` MIT OR Apache-2.0; ONNX Runtime MIT | MIT OR Apache-2.0 |
| glibc | Microsoft's Linux x64 release is built for old glibc (manylinux) *(unverified)*, so it is fine under the Ubuntu 22.04 rule | n/a |

**Recommendation [our call]:** `ort` with the **`load-dynamic`** feature and a pinned official
Microsoft ONNX Runtime release, shipped next to FFmpeg's libraries:
- **Lock**: `tools/onnxruntime/onnxruntime.lock`, like `ffmpeg.lock`, with a version, URL and
  SHA-256 per artifact. It is fetched by `xtask` (`fetch_into`, `xtask/src/ffmpeg.rs:375-450`).
  The CPU-only `onnxruntime-linux-x64-<v>.tgz` and `onnxruntime-win-x64-<v>.zip` are used. No
  GPU providers.
- **Linux AppImage**: `usr/lib/flaxative/libonnxruntime.so.1.x`, with RUNPATH `$ORIGIN`
  (`xtask/src/package.rs:1017`) and an entry in `LINUX_BUNDLED` (`xtask/src/package/libs.rs:63`).
- **Windows** (Velopack): `onnxruntime.dll` next to `flaxative.exe`, plus an entry in
  `WINDOWS_BUNDLED` (`libs.rs:73`). This avoids clashing with the
  `C:\Windows\System32\onnxruntime.dll` that some Windows builds carry *(unverified)*,
  because `ort::init_from(<exe dir>/onnxruntime.dll)` names the path.
- **Licence notice**: MIT text in `packaging/licenses/` and `xtask/src/package/notices.rs`.
- **Why `load-dynamic`**:
  - The library loads only when the natural voice first speaks (G4). A missing or broken
    library is then a runtime error the user sees ("natural voice unavailable"), not a failure
    at start-up.
  - It needs no build-time download from pyke's CDN, which `ort`'s default
    `download-binaries` uses *(unverified)*.
- **Absolute bar, for whichever runtime is chosen [our call].** Measured in plan Task 1 on
  the Linux dev machine, in a release build, with the q8 model at 2 threads:
  - **time to first audio ≤ 1.5 s** for a 140-character English chunk (the natural voice's
    chunk length, §3.6), from the call to the first sample ready to push;
  - **real-time factor ≤ 0.5**: synthesis time divided by audio duration.
  - `ort` must meet this bar itself. It is not only the reference for tract.
- **Settled (Charles, 2026-12-04):** the bar is met with a **first chunk of at most 70
  characters** per message (later chunks 140/180), q8, 2 threads, `ort`; the next waiting
  `/tts` (or the narration slot when next) has its first chunk pre-rendered (§14).
- **Go/no-go.** If neither runtime meets the bar with q8, the work **stops after Task 1**. The
  plan reports both numbers (first audio and real-time factor) for **q8 and fp32** to Charles,
  who decides; the model and the thread cap are his choices (G4).
- **Tract instead.** The spike (plan Task 1) also runs the q8 model through tract. **Tract
  wins** when:
  - it runs the model correctly (waveform within tolerance of ORT's);
  - it meets the absolute bar above;
  - its real-time factor at 2 threads is within 1.5× of ORT's.
  It ships nothing and adds no native library. The plan records the numbers either way.
- **Measured 2026-12-04 (plan Task 1):** tract 0.23.10 runs neither model (q8: `DynamicQuantizeLSTM` unimplemented; fp32:
  type inference fails). ONNX Runtime 1.32.0 through `ort` 2.0.0-rc.10 at 2 threads: q8 first
  audio **1.60 s** median for the 140-character chunk (1.37–2.57 s over 27 runs, under another
  build's load), RTF **0.17**; fp32 1.69 s, RTF 0.18. RSS of a loaded q8 session 360–540 MB.
  **Verdict: NO-GO** on the first-audio bar; the RTF bar is met. Back to Charles
  (`docs/superpowers/research/2026-12-04-read-aloud-spike.md` §1–§3).
- **Measured 2026-12-04 (plan Task 1):** `github.com/microsoft/onnxruntime` answered 404, so the archives above could not
  be fetched; the same official build is on nuget.org (`Microsoft.ML.OnnxRuntime` 1.32.0,
  `runtimes/{linux-x64,win-x64}/native/`). Its Linux library needs glibc ≤ 2.28 and is
  34.8 MB; the DLL is 20.6 MB.

### 7.2 Life cycle (G4) **[Charles]**

```
            first speech in English with "Natural voice" on
  Idle ─────────────────────────────────────────────────────▶ Fetching(progress)
   ▲                                                    │ cached file present: skip
   │ switch "Natural voice" off,                        ▼
   │ or quit                                         Loading ──fail──▶ Failed(at)
   │                                                    │               │ 5 min, then next speech
   └──────────────── Ready (session kept) ◀─────────────┘ ◀─────────────┘
```

- **Not at start-up.** Nothing is fetched or loaded until something is to be spoken with the
  natural voice. That covers "Speak message", `/tts`, narration and "Play sample".
- **Prefetch [our call]:** switching "Natural voice" on in settings, or choosing a narrator
  voice, starts the fetch, as the original's `prepare` does when speech is requested. The
  user is looking at the progress there. Startup still never fetches.
- **Kept loaded** until the app quits or "Natural voice" is switched off. There is no idle
  unload.
- **Unload [our call]:** switching it off also drops the session, which returns its memory.
  The resident size of a loaded q8 session (roughly 150–300 MB *(unverified)*) is measured in
  the spike.
- **Inference** runs on one dedicated thread, `fluxer-tts`, one inference at a time (as
  `NaturalTts.ts:48-49`), with ORT's 2 intra-op threads. It never runs on the UI or audio
  threads.
- **Cancel.** A stop marks a generation. A chunk in flight finishes, but its output is
  dropped. The next chunk is not started.

### 7.3 Playback through `fluxer-audio`

- **New mixer source** `SourceId::Speech`. A single one is enough, because one speech plays
  at a time.
  - **Route** `OutputRoute::Sound` **[our call]**. It goes with the soundboard and the chimes
    (`engine.rs:115-129`), so with a "stream output device" set (#1000), read-aloud plays
    there.
  - That lets a streamer's capture pick up `/tts` jokes, which is the point of them.
  - The match is exhaustive, so this is a one-line, compile-checked addition.
- **Feeding.** Speech is fed as streamed PCM through the `MediaAudio::push` path
  (`media.rs:126`).
  - `AudioEngine::open_media(id)` hard-codes `SourceId::Media(id)` (`engine.rs:585-593`).
  - **[our call]** `fluxer-audio` gains `AudioEngine::open_speech() -> MediaAudio`. It opens
    the same kind of queue under `SourceId::Speech`.
  - Opening it while it is open replaces the source, as `open_media` does.
  - `Command::OpenMedia` gains the `SourceId` it opens, rather than a second command.
  - The 24 kHz mono f32 output is resampled to 48 kHz with the existing
    `Resampler::new(24000, 48000, 1)` (`crates/fluxer-audio/src/resample.rs:55`) and
    duplicated to stereo i16.
  - `push` holds at most 500 ms, so the runtime feeds it from a small pump: chunk *n+1* is
    synthesised while chunk *n* drains, as `VT:261-265` does. Playback is then gapless,
    better than the original's small gap at each `onended`.
  - "Finished" is the `played()` clock reaching the samples pushed.
  - `play_clip` is not used: it takes encoded bytes, caps at 30 s, and caches every clip in
    an LRU, which is wrong for one-off speech.
- **Gain** is the output volume, as for chimes (`audio_rt.rs:226,268`). There is no separate
  speech volume in the original.
- **No ducking.** The original plays Kokoro straight to the destination
  (`KokoroTtsEngine.ts:270-284`) and ducks nothing. Voice chat plays as usual under speech.
  **[our call: parity]**
- **Deafen.** The automatic triggers are suppressed while self-deafened (§3.3). An explicit
  "Speak message" still plays while deafened, as in the original, where `speakMessage` has no
  deafen check. **[our call: parity]**

### 7.4 Download and cache

- **Directory**: `Paths::data_dir/natural-voice/` (`crates/fluxer-platform/src/paths.rs`).
  Files are named `<sha256>.onnx` and `<sha256>.bin`, as the fork's `ensureAsset` names them
  (`NaturalTts.ts:77-115`). **[our call]** `data_dir` rather than `cache_dir`, because the
  user would pay 92 MB again if an OS cleaner emptied the cache.
- **Downloader**: `fluxer-platform::update::download::Downloader` (`download.rs:169`). It
  already gives a resumable `.part` with `.part.meta`, a SHA-256 check before the rename,
  progress at most every 100 ms, and `CancelToken`. A file at its final path has been
  verified.
  - On start-up of the engine, a final file whose **size** matches is trusted, as `KC` assets
    are by `fileHasSize`.
  - **[our call]** Flaxative re-hashes the file once, when the session is created. 92 MB
    takes about 0.1 s, and it catches a corrupted disk copy.
- **HTTP.** `update/http.rs` allows same-origin redirects only, and Hugging Face's `resolve/`
  URLs redirect to its LFS/Xet CDN hosts *(unverified which hosts today)*. The natural-voice
  client gets its own short **host allow-list**:
  - `huggingface.co`;
  - the CDN hosts the spike observes;
  - HTTPS only, no cookies or auth, and no `Referer` (as the fork fetches with
    `credentials: 'omit'`).
  - Any other host is refused before the request.
  - **Measured 2026-12-04 (plan Task 1):** `resolve/<rev>/…` answers 302 to `us.aws.cdn.hf.co` (a regional subdomain of
    Hugging Face's `hf.co`), which answers 200. The list is `huggingface.co` plus any host
    under `.hf.co`.
- **No disk-space precheck** in the original. **[our call]** If the volume has less than
  200 MB free, the download is refused with a status line.
- **Removal.** A "Remove downloaded voice" action is not in the original. Deferred (§13).

### 7.5 System voice

The system voice handles:
- every speech locale that is not English (§14 Q4);
- English while the natural voice is off, loading (after the 3 s wait) or failed;
- the fallback when the first chunk fails.

**Windows** uses WinRT `Windows.Media.SpeechSynthesis.SpeechSynthesizer`:
- `SynthesizeTextToStreamAsync` returns a WAV stream. It is decoded and played through
  `SourceId::Speech` exactly like Kokoro's PCM (§7.3). The system voice therefore also
  honours the output device, the sounds device and the stop rules.
- **Voice.** The first voice in `AllVoices` whose `Language` matches the locale, then one
  that matches the language, then `DefaultVoice`. This mirrors `selectPreferredVoice`
  (`TtsSpeechUtils.ts:205-222`), without the browser-specific name lists.
- **Speed.** `Options.SpeakingRate` (0.5–6.0 *(unverified)*) is set to the setting's rate,
  clamped to 0.5–2.0.
- **Features.** The `windows` crate is already a dependency (`Cargo.toml:195`). It needs the
  features `Media_SpeechSynthesis`, `Storage_Streams` and `Foundation`.

**Linux** uses **eSpeak NG's own voice** **[Charles, Q3]**. This is what the fork's meSpeak
fallback does in the browser (`A/voice/utils/EspeakTtsFallback.ts`), but in-process, with the
library §8.1 already links. There is no speech-dispatcher client.
- **Synthesis.** `espeak_SetVoiceByName(<voice>)` is called first.
  - `espeak_Initialize` runs with `AUDIO_OUTPUT_SYNCHRONOUS` and a callback that collects the
    16-bit mono samples, at the rate it reports (22,050 Hz *(unverified)*).
  - Text is synthesised **per chunk** (180 characters, §3.6) with `espeak_Synth`.
  - The samples are resampled to 48 kHz (`Resampler`) and pushed to `SourceId::Speech`.
  - The output device, the sounds route, the gain and every stop rule therefore apply.
  - A stop sets a flag the callback returns, which aborts synthesis, and the generation
    counter drops anything left.
- **Speed.** As meSpeak: `wpm = round(175 × rate)`, clamped to 80–450
  (`EspeakTtsFallback.ts:10-12, 66-70`), and set with `espeakRATE`.
- **Voice per locale.** The map follows `EspeakTtsFallback.ts:15-45` (`resolveVoiceKey`,
  `:51-64`), extended to every Fluxer locale with eSpeak NG's own language names (table in
  §8.1):
  - `en-GB` → `en` (RP), `en-US` → `en-us`;
  - `es-419` → `es-419`, `pt-BR` → `pt-br`, `zh-CN` / `zh-TW` → `cmn`, `no` → `nb`, …;
  - a locale eSpeak NG has no voice for falls back to `en-us`, as meSpeak's default key
    does (`:13`).
- **Always available.** The library and data ship in the AppImage, so Linux always has a
  system voice. There is no "no system voice" case and no message for it.
- **Windows backup [our call].** If WinRT has no installed voice for the speech locale (no
  language match in `AllVoices`), eSpeak NG speaks it too. The library and data ship on
  Windows anyway (§8.1). The original would have used whatever default voice the browser had.

### 7.6 Engine selection: the core's rule

```
locale = the account's synced `locale`, or en-US (§6.1, Q4)
want natural =  natural_voice on  ∧  locale is English  ∧  natural not Failed-within-5-min
system(locale) = Windows: WinRT voice for locale, else eSpeak NG voice for locale
                 Linux:   eSpeak NG voice for locale (en-us when eSpeak has none)
if want natural:
    Ready                       → natural
    Idle/Fetching/Loading       → start it; wait ≤ 3 s for Ready; then natural, else system(locale)
    first-chunk synthesis fails → system(locale) for this text (VT:286-289)
else:
    system(locale)
```

A system voice always exists, because eSpeak NG ships on both platforms. "Speak message" is
therefore always offered when the message has text.

## 8. eSpeak NG: build, bundling, licence

### 8.1 Build **[our call]**

eSpeak NG follows FFmpeg's proven route: it is built on the Linux runner and pinned by a
lock. FFmpeg's own route is in `tools/ffmpeg/build.sh`: a mingw-w64 cross file at `:106-120`,
and `llvm-dlltool` for the import libraries at `:17`.
- **Workflow.** `.forgejo/workflows/espeak-ng.yaml` (with `tools/espeak-ng/build.sh`) builds
  eSpeak NG from its release tarball, **only on the Linux runner** (Ubuntu 22.04, glibc
  rule). There is no new use of the Windows runner.
  - **Linux**: a **shared** `libespeak-ng.so.1`, as FFmpeg ships shared `.so` files.
  - **Windows**: cross-built with **mingw-w64** (`x86_64-w64-mingw32-gcc`) as a **shared
    `libespeak-ng.dll`**, plus an **MSVC import library** (`espeak-ng.lib`, made with
    `llvm-dlltool` from a `.def`), as FFmpeg's DLLs are.
  - Both are configured with `--without-audio` (no pcaudiolib), `--without-sonic`,
    `--without-klatt`, `--without-speechplayer`, `--without-async` and `--without-mbrola`.
    The translator, the phoneme code and the built-in formant synthesiser stay, which is the
    voice of §7.5. Audio output does not: samples come back through the callback. Sonic is
    not needed, because 2.0× is 350 wpm, within eSpeak's own range.
  - **Shared on both [our call]:** one linking model for both platforms and the same bundling
    code as FFmpeg. It also keeps the GPL component a separate, replaceable library in the
    package.
  - The dictionaries are compiled by the Linux-native build's `espeak-ng` binary. The data is
    platform-independent, so the Windows package uses the same files.
- **Release.** It attaches to a release, as `ffmpeg-<v>-r<n>` is attached:
  - the `.so`;
  - the `.dll` with its `.lib`;
  - the compiled data for **the languages Fluxer supports** **[Charles, Q4]**:
    - the shared files `phontab`, `phonindex`, `phondata`, `intonations`;
    - one `<lang>_dict` per language below, with its `lang/` file.

**Languages.** Fluxer's 34 locales (`fluxer_app/src/features/i18n/locales/`) map to eSpeak NG
voices like this *(the coverage and quality of each row are unverified; the plan checks
each against the pinned version)*:

| Fluxer locale | eSpeak NG voice | Note |
|---|---|---|
| ar, bg, cs, da, de, el, fi, fr, he, hi, hr, hu, id, it, ko, lt, nl, pl, ro, ru, tr, uk, vi | same code | |
| en-US / en-GB | `en-us` / `en` | also the Kokoro phonemizer's |
| es-ES / es-419 | `es` / `es-419` | |
| pt-BR | `pt-br` | |
| sv-SE | `sv` | |
| no | `nb` | |
| zh-CN / zh-TW | `cmn` | Mandarin; `cmn_dict` reads Hanzi |
| ja | `ja` | eSpeak reads kana; kanji are largely not read *(unverified)*. On Windows, WinRT's Japanese voice is used first |
| th | none in eSpeak NG *(unverified)* | falls back to `en-us` on Linux; WinRT Thai on Windows |

**Measured 2026-12-04 (plan Task 1):** every row has its voice, gives IPA and non-silent audio at 22,050 Hz. Two notes:
- `th` **does exist** (`lang/tai/th`), with a stub dictionary: crude, but better than `en-us`,
  which spells Thai letter by letter. So `th` → `th`.
- `ja` reads kana but says "Chinese letter" for each kanji, as feared.

**Size [our call to measure].** The data is estimated at **10–20 MB** uncompressed. Most of it
is the Russian and Mandarin dictionaries, plus `phondata`. The figure is *(unverified)*; plan
Task 1 measures it, compressed in the AppImage and the Velopack package. If it is above
25 MB, the plan reports it before shipping. The fallback would be to drop the
`ru`/`cmn` extended dictionaries ("`_listx`"), not whole languages.
- **Measured 2026-12-04 (plan Task 1):** the pruned data (shared files, 31 dictionaries, 33 `lang/` files) is
  **13.2 MB** uncompressed, 6.9 MB as `tar.gz -9`, 5.1 MB as `tar.xz -9`. Nothing is dropped.
- **Lock.** `tools/espeak-ng/espeak-ng.lock` pins the source tarball and each artifact's
  SHA-256. `xtask` fetches it like FFmpeg.
- **Version.** It is the **one `phonemizer` 1.2.1 embeds**, so that the fixtures of §11.1 match
  exactly. The plan reads the version from `phonemizer`'s dist. *(unverified: probably 1.51 or
  1.52.)*
  - **Measured 2026-12-04 (plan Task 1):** `phonemizer` states no version. Its data (`en_dict`, `phontab`, `phonindex`,
    `phondata`, `intonations`) is byte-identical to a build of eSpeak NG master at
    `890071ff30231883d761e4d59edabd6d69faf159` (2024-03-25, `1.52-dev`), and to no release.
    That commit's GitHub archive is the source tarball. Its `configure` spells
    `--without-audio` as `--without-pcaudiolib`.
- **Crate.** A new `third_party/espeak-ng-sys`, or a `sys` module inside `fluxer-speech`,
  links the shared library. On Windows it links through the import library.
  - It has hand-written FFI for `espeak_Initialize` (with `AUDIO_OUTPUT_SYNCHRONOUS` and no
    playback), `espeak_SetSynthCallback`, `espeak_SetVoiceByName`, `espeak_SetParameter`
    (`espeakRATE`), `espeak_Synth` and `espeak_TextToPhonemes` (with `espeakPHONEMES_IPA`).
    There is no bindgen.
- **Bundling.** Unlike the first draft of this section, the library **is** an extra file to
  place in each package:
  - **AppImage**: `usr/lib/flaxative/libespeak-ng.so.1`, found by RUNPATH `$ORIGIN`
    (`xtask/src/package.rs:1017`), with a `LINUX_BUNDLED` entry
    (`xtask/src/package/libs.rs:63`).
  - **Windows** (Velopack): `libespeak-ng.dll` next to `flaxative.exe`, with a
    `WINDOWS_BUNDLED` entry (`libs.rs:73`).
  - The packaging checks that already list FFmpeg's libraries cover these new entries.
- **Data [our call].** With every language it is too large to embed, so it ships as files
  next to the library:
  - AppImage: `usr/share/flaxative/espeak-ng-data/`;
  - Windows: `espeak-ng-data\` next to `flaxative.exe`.
  - Its path is passed to `espeak_Initialize`.
  - The package checks assert that the shared files and every `<lang>_dict` of the table are
    present.
- **Threads.** eSpeak NG has global state, so all calls go through one mutex on the
  `fluxer-tts` thread.

Building with `cc` from `build.rs` was considered and rejected. eSpeak NG's autotools build
generates `config.h`, and its dictionaries are compiled by running the freshly built
`espeak-ng` binary. Both are awkward to reproduce in `build.rs`, especially under MSVC. The
CI-artifact route, including the Windows mingw-w64 cross-build, is the one FFmpeg already
proved.

### 8.2 Licence

- **eSpeak NG is GPL-3.0-or-later.** Linking it, even as a shared library, makes the program
  as a whole GPL-3.0-or-later. That is compatible with AGPL-3.0-or-later (GPL-3 §13 / AGPL-3
  §13), and the binary is already AGPL-3.0-or-later because of `fluxer_markdown_parser`
  (`deny.toml:73-107`). **[Charles]**
- **`deny.toml`.** If the sys crate declares `license = "GPL-3.0-or-later"`, it gets an
  exception next to `fluxer_markdown_parser`, with the same kind of note: "eSpeak NG, linked
  for Kokoro's phonemes and the system voice; the binary is already AGPL-3.0-or-later". The
  eSpeak NG data files are GPL-3.0-or-later too, and are covered by the same notice.
- **README "Licences"** (`README.md:190-206`) gains three entries:
  - eSpeak NG: GPL-3.0-or-later. The notice says that the library is
    `libespeak-ng.so.1` / `libespeak-ng.dll`, shipped in both packages and cross-built from
    source on the Linux runner, and links to the source tarball in the release.
  - ONNX Runtime: MIT, if `ort` is chosen;
  - the Kokoro-82M model and voices: Apache-2.0, downloaded at run time from Hugging Face and
    not shipped.
- **Packaging.** `packaging/licenses/` gains eSpeak NG's `COPYING` and ONNX Runtime's
  `LICENSE`. GPL-3's source offer is met by the release attaching the exact tarball, as for
  FFmpeg's LGPL.
- The kokoro-js algorithm is Apache-2.0 (`KokoroTtsPhonemes.ts:3`). The Rust port credits it
  in the module doc and in `notices.rs`.

## 9. Flaxative architecture

### 9.1 Crates and modules

| Where | What |
|---|---|
| `crates/fluxer-speech` (new) | I/O crate: `kokoro::{text, vocab, session}` (§6, §7.1), `espeak` (FFI, §8.1), `system::{winrt, espeak_voice}` (§7.5), `assets` (catalogue of `KC`: URLs, sizes, SHA-256s, the 12 voices), and the `fluxer-tts` worker thread. Its README follows the house rule that every crate has one. |
| `crates/fluxer-core/src/read_aloud/` (new) | Pure logic, with no I/O (`CORE_BANNED_CRATES`, `xtask/src/main.rs:75`). `rules.rs` holds the gates of §3.3 and §3.4. `format.rs` is the formatter of §3.6 and the sentences of §3.5. `chunk.rs` covers URL→domain, the cap and the 140/180 chunks. `machine.rs` is §9.2. `settings.rs` holds the local table and the prefs glue. |
| `crates/fluxer-proto/src/prefs/accessibility.rs` | Owns fields 49 and 50 (§5.3). |
| `crates/fluxer-core/src/chat/actions.rs` | `MessageAction::SpeakMessage` and `StopSpeaking`, after `CopyText` (`:729-731`). |
| `crates/fluxer-core/src/chat/composer.rs` | `/tts` parsing on send (§9.4). |
| `crates/fluxer-core/src/chat/system_text.rs` (new) | The system-message text builders and model types, moved from `fluxer-ui`'s `widgets/message_content/system.rs` (§3.4); the UI keeps only their rendering. |
| `crates/fluxer-audio` | `SourceId::Speech`, its route and `AudioEngine::open_speech` (§7.3). |
| `apps/fluxer/src/speech_rt.rs` (new) | Runs `Effect::Speech`, owns the `fluxer-speech` engine, and feeds `MediaAudio`. Dispatched from `machine_rt.rs:227-240`. |
| `crates/fluxer-ui/src/screens/settings/{accessibility,notifications}.rs` | The sections of §5 (§10). |
| `xtask` | Locks for ONNX Runtime and eSpeak NG, the bundling lists, notices, and a `FLUXER_TTS_FORBID` switch (§11). |

### 9.2 Core state machine

Read-aloud is **machine-wide**: there is one speaker. Like notifications, it is decided at
the `ClientView` level across accounts (`notifications.rs:60-73`).
- "Viewing" means the account is in front, the channel is that account's selected channel,
  and no account is being added (`notifications.rs:103-106`), **without** the window-focus
  term (§3.3). It now matters only for "Active channel only" narration; `/tts` does not need
  it (Q1).
- Each account's own blocks, mutes, synced `enable_tts_command` and synced `locale` apply to
  its own messages (Q4).
- The local narration mode applies to every account.

```
ReadAloud {
  engine:    NaturalState = Off | Idle | Fetching{done,total} | Loading | Ready | Failed{at}
  speaking:  Option<Utterance{ id: u64, source: Source, kind: Manual|Tts|Narration,
                               engine: Natural|System, locale, chunks_left }>
  tts_queue: VecDeque<Item>   // ≤ 10 waiting; the 11th drops the oldest (Q2)
  narration: Option<Item>     // one slot; a newer narration replaces it (§4.1)
  recent:    RingBuffer<MessageId, 10>
}
Source = Message{account, channel, message} | Manual{account, message} | Sample{account}
```

**Events in:**
- `GatewayEvent::MessageCreate`, run through the gates of §3.3 and §3.4;
- `MessageDelete` and `MessageDeleteBulk`;
- selected-channel changes;
- `UserAction::{SpeakMessage, StopSpeaking, PlaySample, StopSample}`;
- settings changes;
- `SpeechEvent::{Progress, Ready, Failed, ChunkStarted, Finished, Error}` from the runtime;
- a 3 s `Tick` deadline.

**Effects out** (`Effect::Speech(SpeechCommand)`):
- `PrepareNatural{voice}`;
- `Speak{id, engine, voice|locale, rate, chunks: Vec<String>}`;
- `Stop{id}`;
- `UnloadNatural`.

**Rules** (§4.1):
- **Ordering.** A `/tts` item joins `tts_queue`, and a narration item takes the slot.
  - When `speaking` ends (`Finished`), the next item is the queue's head, else the slot.
  - A `/tts` that arrives while a narration plays emits `Stop` for the narration and starts.
  - The sample emits `Stop` for whatever plays and starts.
- **Stop** on any of:
  - "Stop speaking", which also clears `tts_queue` and the slot;
  - a delete or bulk delete of the item playing (the next one starts), or of a waiting one
    (it is removed);
  - a channel switch away from an "Active channel only" narration;
  - self-deafening, which also clears the queue and the slot;
  - a change of rate, voice or "Natural voice" while speaking (the queue continues);
  - leaving the Accessibility panel while `Sample` plays.
- **Waiting for the model.** `Speak` waits in `pending` with a 3 s deadline (§7.6). A newer
  request replaces it.
- **UI state.** `is_speaking` drives the "Speak message" / "Stop speaking" label. There is
  no polling: the menu reads the store.

### 9.3 Runtime effects

`speech_rt` holds the `fluxer-speech::Engine` on the `fluxer-tts` thread.
- **`PrepareNatural`**: download (§7.4), then create the session (§7.1), then load the
  voice's `.bin`. Progress goes to the core at most every 250 ms (`NaturalTts.ts:34`).
- **`Speak`** with the natural engine: for each chunk, phonemise, chunk to at most 509
  phonemes, run the model, resample and `push`. One chunk is synthesised ahead.
- **`Speak`** with the system engine:
  - WinRT stream → decode → `push`;
  - or eSpeak NG `espeak_Synth` per chunk → resample → `push`.
- **`Stop`**: bumps the generation, aborts an eSpeak synthesis through its callback, and calls
  `MediaAudio::flush`.
- **`UnloadNatural`**: drops the session.
- **Failures.** Each comes back as an event; the core decides on the fallback. Logs carry no
  message text (privacy), only lengths and timings.

### 9.4 `/tts` in the composer

- **Parse** on send, exactly as `CommandUtils.ts:150-156`: trim the draft; it must start with
  `/tts ` and the rest must not be blank.
- **When synced `enable_tts_command` is on:**
  - the content is the rest of the draft, with `SendMessageRequest.tts = true`;
  - the pending echo carries `tts: true` (`composer.rs:1045` and `messages.rs:984` stop
    hard-coding false);
  - mention confirmation and emoji checks run as for any send.
- **When it is off:** the literal text is sent (§3.2).
- **Autocomplete.** `/tts` stays where it is. **[our call]** It is hidden when the user lacks
  `SEND_TTS_MESSAGES`, as the original gates its entry (`useCommands.ts:169`).
- **Echo.** The user's own `/tts` is heard when its gateway echo arrives (§3.3 rule 2), not at
  send. This is the same as the original. It joins the queue like any other `/tts`.
- **Out of scope.** The other action commands (`/me`, `/spoiler`, `/nick`, …) are not
  executed. That is sub-project text chat's business.

### 9.5 Context menu

- **`MessageAction::SpeakMessage` / `StopSpeaking`** sit right after `CopyText`, with
  `CopyText`'s guard. A system voice always exists (§7.6), so that guard is enough.
  - They are labelled "Speak message" and "Stop speaking".
  - "Stop speaking" shows while anything speaks or `/tts` waits, and it clears the queue
    (Q2).
- **The menu stays open** after the click (`closeOnSelect: false`). Flaxative's menu closes on
  every action today. **[our call]** It closes. A "keep open" flag for one item is not worth
  the new menu mechanics; the next right-click shows "Stop speaking".
- **Icons**: the speaker and speaker-off glyphs from the existing icon set *(the plan picks
  them)*.

## 10. UI

### 10.1 Accessibility → Text-to-speech

The fold at `accessibility.rs:242-244` is removed. The section, in the original's order
(`AccessibilityTab.tsx:290-330`), holds:
1. **Speech playback speed**, a combobox `x0.1 … x2.0` (synced 50).
2. **Natural voice**, a switch. Its description has the size: "… The voice model (92 MB)
   downloads the first time it is needed."
3. **Narrator voice**, a combobox ("Heart · English (United States)", …), shown when the
   natural voice is on and the shown account's speech locale is English (Q4).
4. **Status line**, one of:
   - "Downloading the voice model… N%";
   - the failure line;
   - **"Natural voices aren't available in your language yet, so your system voice is
     used."** This shows when the shown account's synced `locale` is not English, as in the
     original (`NaturalVoiceSettings.tsx:45-48, 89-90`).
5. **Play sample / Silence sample**, with "Hear the sample line spoken at your chosen speed."
   or the error lines. The sample is "Doc, I'm from the future…", capped at 2000 characters
   and spoken at the chosen speed.

**While the model downloads**, the user sees the progress line in settings, if they are there,
and **hears the system voice** for anything spoken after the 3 s wait. That is exactly the
original (§4). **[our call]** No toast and no progress elsewhere.

### 10.2 Notifications → Text-to-speech

This replaces the placeholder (`notifications.rs:86-92` gains the arm). It holds:
1. **"Enable /tts speech playback"**, a switch with its description (synced 49).
2. The info callout **"Adjust playback speed in Accessibility."** Its link goes to the
   Accessibility tab's `tts` section, as `TextToSpeech.tsx:66-68` does.
3. **"Automatic message narration"**, a radio with the three options and their descriptions
   (§3.4).

### 10.3 Strings

The strings are the original's English, word for word.
- Flaxative has **no i18n catalogue**: its interface is English only (Settings spec D25).
- The strings are plain Rust constants, as the rest of the UI's are.
- The sentences narration speaks ("{author} said: …", "sent a sticker", …) are English
  constants in `read_aloud::format`. Translating them waits for D25.
  - Until then, a French account hears "Marie said: bonjour" in the French system voice. The
    message text is in the right voice, and only the frame is English.
  - **[our call]** The frame stays English rather than this sub-project adding a catalogue
    for ten sentences.

The only new strings are:
- the disk-space line (§7.4);
- "The natural voice couldn't start on this device." for a library or session failure, which
  is distinct from a download failure.

## 11. Testing

The house conventions apply:
- `NullHost` (`crates/fluxer-audio/src/host_null.rs:423-578`) with `advance` / `take_output`;
- `--audio-null`;
- devserver tests behind `feature = "devserver"`;
- goldens on lavapipe in the `fluxer-native-shots:u2204` container;
- `*_FORBID` switches that block real I/O.

### 11.1 Phonemizer fixtures (vs kokoro-js)

- **The generator** is a one-off script, `tools/kokoro-fixtures/generate.mjs`, run by hand with
  Node. It imports the fork's `KokoroTtsPhonemes.ts`, which is copied with its licence header,
  and `phonemizer` 1.2.1.
- **Output.** It writes `fixtures/kokoro/phonemes.json`: for each input, the normalised text,
  the phoneme string, the chunks and the token ids, for both `en-us` and `en-gb`.
- **Inputs.**
  - Money: `$1`, `$3.50`, `£2.01`.
  - Years and times: `1985`, `2000s`, `10:05`, `9:00`.
  - Numbers: decimals and ranges `1-2`.
  - Titles: Dr/Mr/Mrs.
  - Words: "yeah", acronyms `U.S.A.`, possessives `CEO's`, "Kokoro", "ninety".
  - Punctuation: quotes, parentheses, em dash, ellipsis.
  - Text: a 600-character paragraph that forces chunking, Unicode emoji, and the sample line.
  - Actual `/tts` jokes from Charles's server, if he wants to supply some (optional).
- **The Rust test** asserts the output is byte-equal. A difference fails with a per-symbol
  diff.
- **Text tests.** The post-processing and normalisation steps also get pure unit tests that
  need no eSpeak.

### 11.2 ONNX smoke test (gated)

- **Gate.** `#[ignore = "needs the Kokoro q8 model; FLUXER_KOKORO_MODEL=<path>"]` in
  `fluxer-speech`. CI does not download 92 MB on every run. The nightly job may set it from
  a runner cache.
- **Test.** It loads the model and `af_heart`, synthesises the token ids of "Hello there." from
  the fixture at speed 1.0, and checks the output:
  - the length is within ±10 % of the length kokoro-js gives (committed in the fixture);
  - the RMS is above a floor;
  - there are no NaNs.
- **It also asserts** that the session reports 2 intra-op threads.
- **A second ignored test** prints the real-time factor for a 4 s sentence. It is the number
  §7.1's choice and §14's latency note rest on.

### 11.3 Core and playback

- **Core** (pure):
  - the gate matrix of §3.3 and §3.4:
    - deafened, viewing or not, own message, `tts` flag, switch on and off;
    - `/tts` from an unviewed channel spoken (Q1);
    - `/tts` from a muted channel, category, server or thread not spoken;
    - three narration modes, blocked author, unknown channel;
    - multi-account, front account or not;
  - the queue of §4.1:
    - two `/tts` messages play in full, in order;
    - the 11th waiting drops the oldest waiting;
    - "Stop speaking" clears the queue;
    - a `/tts` cuts off a narration;
    - a narration waits behind `/tts`, and a newer narration replaces the waiting one;
    - deleting a waiting item removes it;
    - deafening clears the queue;
    - a channel switch stops only an "Active channel only" narration;
  - the speech locale (Q4): the message's account's `locale`; a missing one is en-US;
    en-GB gives the UK accent; fr gives the system voice;
  - formatter cases for each pattern of §3.6, and the sentences of §3.5 (sticker,
    attachments, embed, reply loaded or not, system message);
  - chunking (140/180);
  - the dedupe ring;
  - every stop rule of §4 and §4.1;
  - the 3 s fallback and the 5-minute retry;
  - engine selection (§7.6);
  - `/tts` parse and send, on and off.
- **Prefs.** A round-trip of fields 49 and 50 that keeps unknown fields. Absent 49 means on.
  `tts_rate` 0.3 snaps to 0.5.
- **Null-host playback** (`apps/fluxer/tests/read_aloud_audio.rs`):
  - a fake `Synth` returns a 24 kHz sine;
  - the test checks the `take_output` length (≈ 2× the samples at 48 kHz) and the
    route: the sounds device when `StreamOutput::Device` is set;
  - "Stop" flushes within one 10 ms frame;
  - a sample interrupts;
  - the eSpeak NG voice (§7.5) synthesises "bonjour" with the `fr` voice from the packaged
    data, and its samples arrive resampled to 48 kHz on the sounds route. This test needs the
    fetched eSpeak artefacts; xtask provides them, as it provides FFmpeg's.

### 11.4 End to end against the devserver

`apps/fluxer/tests/read_aloud_e2e.rs` uses a scenario with two users and a guild. The speech
engine is a fake that records calls; `FLUXER_TTS_FORBID` refuses the real engine and any
download. The test then checks that:
- user B's `/tts` in the channel A views is spoken as "B said: …", and so is one in another
  channel (Q1);
- after A mutes that other channel, or its category, or the server, it is not;
- two quick `/tts` messages from B are both spoken in full, in order (Q2);
- with B's account `locale` set to `fr` on the devserver, B's `/tts` heard by B goes to the
  system engine with locale `fr` (Q4);
- A's own `/tts` echo is spoken;
- deleting the message stops it;
- turning off "Enable /tts speech playback" sends `/tts x` as literal text without `tts`, and
  B's `/tts` is then not spoken;
- "Speak message" from the context menu speaks the cleaned text.

The devserver's handling of `tts` without `SEND_TTS_MESSAGES` is checked against the real
API's rule (§3.2) and aligned if needed.

### 11.5 Screenshot scenes

Each scene gets a test in `crates/fluxer-ui/tests/screenshots.rs`, a golden, a row in
`docs/screenshots/README.md`, a name in its parity table, and an entry in
`screenshot_suite.rs`'s lists:
- `settings_accessibility_tts`: speed, Natural voice on, Narrator voice, the sample button;
- `settings_accessibility_tts_downloading`: the status line at 42 %;
- `settings_accessibility_tts_other_language`: the shown account's `locale` is `fr`, with
  "Natural voice" on and the line "Natural voices aren't available in your language yet,
  so your system voice is used." (Q4);
- `settings_notifications_tts`: the switch, the callout and the radio on "Never
  automatically";
- `message_menu_speak` and `message_menu_stop_speaking`.

## 12. Plan outline

1. **Spike** (no product code merged):
   - run the q8 model in `ort` and in `tract`;
   - measure time to first audio for a 140-character chunk and the real-time factor at 2
     threads, on the Linux dev machine in a release build;
   - measure the RSS and the library size;
   - pin the HF CDN hosts;
   - read `phonemizer`'s eSpeak version;
   - check the WinRT rate range;
   - check eSpeak NG's voices for every Fluxer locale (§8.1 table) and measure the size of
     their data.
   - The results are written back into §7.1 and §7.4.
   - **Go/no-go (§7.1).** The bar is first audio ≤ 1.5 s and real-time factor ≤ 0.5. If no
     runtime meets it with q8, stop here and report both numbers for q8 and fp32 to Charles.
2. Move the system-message text builders from `fluxer-ui` to `fluxer-core` (§3.4). There
   is no UI change, and the goldens prove it.
3. eSpeak NG workflow (Linux build and mingw-w64 cross-build), lock and xtask fetch;
   bundling entries and notice; the sys crate; the fixtures generator and §11.1.
4. ONNX Runtime lock and bundling (or tract); `fluxer-speech::kokoro` and §11.2.
5. `fluxer-audio` `SourceId::Speech` and `open_speech`; `speech_rt` and the null-host
   tests.
6. Core `read_aloud`: rules, formatter, machine; prefs 49 and 50; local table.
7. System voices: WinRT, and the eSpeak NG voice with the multi-language data (§7.5).
8. Composer `/tts`; context menu; the devserver e2e.
9. Settings UI, goldens, parity rows (#928 closed), README licences, notices.

New dependencies (`ort` or nothing; the `windows` features) are named in the plan tasks that
add them (`Cargo.toml:25-26`). Compiling agents respect the global build cap.

## 13. Deferred

| Item | What it would need |
|---|---|
| Natural voice in other languages | Kokoro has voices for es, fr, hi, it, ja, pt and zh *(unverified)*; it needs eSpeak data per language (and a different G2P for ja and zh) |
| speech-dispatcher as a better-sounding Linux system voice | an SSIP client; it plays on its own output, bypassing the output device (why Q3 chose eSpeak NG) |
| Translated narration frames ("X said: …") | the interface language, Settings spec D25 |
| Keyboard-mode `S` "Read message aloud" | Flaxative's message keyboard mode |
| "Remove downloaded voice" and showing the disk use | a button in the section; deleting `data_dir/natural-voice` |
| A separate speech volume | not in the original |
| Ducking voice chat under speech | not in the original |
| The fp32 model as an option on fast machines | a second asset in the catalogue and a setting |

## 14. Questions for Charles

Only what Charles alone can decide. Everything else above is marked **[our call]**. All four were answered by Charles on 2026-12-04 and are settled.

**Q1. Settled (Charles, 2026-12-04): (a).** `/tts` is read from **every** channel, not only
the viewed one. The exceptions are a muted channel, category or server, and the existing
gates: deafened, blocked author. The user's own echo is spoken. This deliberately undoes
fe4bb4386 (#3484) for `/tts`. The narration modes stay as the original's. There are no
separate send and hear switches: "Enable /tts speech playback" (field 49, default on) stays
the opt-out. Applied in G3, §3.3, §5.2 and §9.2.

**Q2. Settled (Charles, 2026-12-04): queue.** `/tts` messages play one after the other, each
in full. At most 10 wait, and beyond that the oldest waiting is dropped. "Stop speaking"
clears the queue. How "Speak message", the sample and narration fit around the queue is our
call (§4.1). Applied in G3b, §4.1, §9.2 and §9.5.

**Q3. Settled (Charles, 2026-12-04): eSpeak NG on Linux.** The Linux system voice is eSpeak
NG's own (robotic) voice, played through Flaxative's audio engine, so the output device and
the stream route apply. There is no speech-dispatcher. Windows keeps WinRT. Applied in G6,
§7.5, §7.6, §8.1 and §9.3.

**Q4. Settled (Charles, 2026-12-04): (b), the account's synced `locale`.** The locale is the
account the message belongs to. For "Speak message" and the sample, it is the account shown.
- English locales use the natural voice.
- Other locales use the system voice in that language: WinRT on Windows, the eSpeak NG voice
  for that language on Linux.
- eSpeak data ships for every language Fluxer supports, and its size is measured in Task 1.
- The "not available in your language" status line and a non-English golden are restored.
- Applied in G6b, §6.1, §7.5, §7.6, §8.1, §10.1 and §11.

**Model, confirmed (Charles, 2026-12-04):** q8 (about 90 MB) at 2 threads (G4). The fork measured fp32
at 4 threads at about 0.35 s for a 4 s sentence, and says q8 is about 3× slower natively
(`KC:26`). That suggests roughly 1–2 s before the first chunk *(unverified)*. The spike
(§12 step 1) measures it before anything is built on it.
- **The bar [our call]** is time to first audio ≤ 1.5 s for a 140-character English chunk,
  plus a real-time factor ≤ 0.5. It is measured with the chosen runtime at 2 threads, on the
  Linux dev machine, in a release build (§7.1).
- **If the spike misses it,** the work stops after Task 1 and comes back to you with both
  numbers for q8 and fp32. The model and the thread cap stay unchanged until you decide.
- **Measured 2026-12-04 (plan Task 1): missed.** At 2 threads, q8 took 1.60 s median to first audio (RTF 0.17) and fp32
  1.69 s (RTF 0.18), measured under another build's load. The first-audio bar fails because a
  140-character chunk is about 9.4 s of speech, returned whole. A 71-character first chunk
  took 0.67–0.75 s, and 3 threads 1.30–1.35 s. **Open for Charles:** a shorter first chunk, a
  third thread, or accepting about 1.6 s (spike note §3).
- **Settled (Charles, 2026-12-04, after the spike): GO with a short first chunk.**
  1. **The first chunk of each message is at most 70 characters**, cut at a natural break: a
     sentence end (`.` `!` `?`), else `;` `:` `,`, else a word boundary, else a hard cut.
     Later chunks keep the original's rule (140 natural, 180 system). The model stays q8 at
     2 threads on `ort`; tract cannot run it. The bar is met by this (0.67–0.75 s measured for
     a 71-character chunk). A test pins the first-chunk rule; a gated perf test
     (`FLUXER_KOKORO_MODEL`) prints the first chunk's time.
  2. Synthesis runs one chunk ahead while the current one plays (§7.3, unchanged).
  3. **Pre-render of the next queued item [Charles].** While a `/tts` plays, the runtime also
     renders the **first chunk of the next waiting `/tts`**, so queued messages play back to
     back. That audio is dropped when the waiting item is removed, dropped by the cap of 10,
     deleted, or when the queue is cleared or interrupted (stop, sample, deafen, logout).
     **[our call]** The same holds for the narration slot when it is the next item to play
     (it plays after the `/tts` queue empties); nothing further ahead is pre-rendered.
