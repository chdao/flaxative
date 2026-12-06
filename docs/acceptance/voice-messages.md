# Voice messages acceptance checklist (sub-project 15)

Charles's steps for the twelve items of the voice messages spec §2
(`docs/superpowers/specs/2026-12-04-fluxer-native-voice-messages-design.md`), written by Task 15
of `docs/superpowers/plans/2026-12-04-fluxer-native-voice-messages.md` (#1238). Each item says
what to do, what to look for, and which automated test already covers it; "Charles only" marks
what no agent can check (a real microphone, a second person's ears, the web app, a real
unplug).

There is no mic button on desktop, as in the original (Charles, 2026-12-05; spec §5.1): every
voice message is recorded in the modal, opened from the plus menu or Ctrl+Alt+V.

Agents never recorded from a microphone: every test feeds a generated tone through the
`NullHost` or uses the devserver's voice message scenarios (`fixtures/scenarios/voice_messages*.toml`).

## Before you start

- A build of `feat-voice-messages` (or `settings` once merged), signed in to `fluxer.forked.io`.
- A text channel where you may send and attach files, a DM, and the web app open in Chrome
  (and Safari on an iPhone if one is at hand).
- For item 5, a second account in a voice channel (the web app on another machine is fine).

## 1. A voice message from the modal

1. Open a text channel. Plus menu → "Send voice message": the "Voice message" modal opens and
   records at once.
2. Speak for 3 s, press Stop, then Send.
3. Look for: the modal closes at once, then the message in the channel with 32 bars and
   "0:03".
4. In the web app (Chrome; Safari on iOS): the message plays as a voice message with its
   waveform and "0:03". **Charles only** (the web app and iOS).
5. Media proxy (spec §14): in the web app's network panel, the attachment's `content_type` is
   `audio/mp4` and the file plays; Flaxative's `.m4a` is accepted as sent. **Charles only.**

Covered by: `apps/flaxative/tests/voice_message_runtime.rs::modal_sends_the_selection`
(flag 8192, `audio/mp4`, decodes as AAC), `both_upload_paths_send_audio_mp4`,
`crates/flaxative-media-playback/tests/encode.rs` (AAC-LC 48 kHz mono, moov before mdat).

## 2. A selection under half a second

In review, drag the handles to less than half a second. Look for: "Selection must be at least
0.5s." and Send greyed; nothing is sent.

Covered by: `flaxative-core/tests/voice_note_machine.rs::selection_clamps`,
`flaxative-ui/tests/voice_note_modal.rs`.

## 3. Cancel sends nothing

Open the modal, then press Cancel while it records; open it again, Stop, and press × (or
Escape) in review. Look for: no message.

Covered by: `voice_note_machine.rs::close_modal_discards`, `spool_discarded_on_every_exit`;
`voice_message_runtime.rs::every_exit_leaves_the_folder_empty`.

## 4. The modal

1. Plus menu → "Send voice message" (with "Ctrl+Alt+V" under it): the "Voice message" modal
   opens and records at once.
2. Close it, then press Ctrl+Alt+V while typing in the composer: the same.
3. Record a few seconds, press Stop, drag the handles, press Play (the playhead moves over the
   selection), Re-record once, then Stop, trim and Send.
4. Look for: the modal closes at once; the sent message is as long as the selection.

Covered by: `voice_message_runtime.rs::modal_sends_the_selection` (`duration: 2` for a 1–3 s
selection, 20 points), `voice_note_machine.rs::stop_goes_to_review`, `selection_clamps`,
`toggle_play_previews_the_selection`, `rerecord_discards_and_opens_again`;
`flaxative-ui/tests/voice_note_modal.rs`, `keybinds.rs::ctrl_alt_v_is_bound_and_listed`.

## 5. In a voice call

1. Join a voice channel with the second account there.
2. Record a voice message. Look for, on the second account: you show as
   muted and nothing of what you say is heard, also with push-to-talk held. In Flaxative, the
   voice panel says "Muted while recording" under the connection line, and your mute button
   still shows your own choice.
3. After the send: you are unmuted again (or still muted if you were before).
4. Press mute during a recording: after it, you are muted; press it twice: as before.

Covered by: `flaxative-core/tests/voice_note_hold.rs` (every transition, the property
`wire_self_mute_returns_to_local`), `voice_message_runtime.rs::call_gets_no_audio_while_recording`
(the room receives no microphone frame, the track is muted, then audio again),
`flaxative-ui/tests/voice_panel.rs::label_shows_only_while_held`. What the second person hears is
**Charles only**.

## 6. Without Attach Files

In a channel where you may send but not attach: the plus menu's "Send voice message" is greyed
with "You can't upload files in this channel." and Ctrl+Alt+V does nothing.

Covered by: `voice_note_modal.rs::plus_menu_items_and_hints`, `voice_note_uploads.rs::allowed_follows_the_gates`,
`keybinds.rs::keybind_gating`.

## 7. No microphone

With the microphone unplugged or disabled in the system: the modal shows "Microphone access
was denied. Enable it in your system settings and try again." with "Start recording".

Covered by: `voice_note_machine.rs::open_failed_shows_the_permission_error`,
`voice_message_runtime.rs::an_unwritable_folder_refuses_the_start` (a recording that cannot
start), `flaxative-audio/tests/recording_tap.rs::unplug_ends_the_tap`. A real unplug is
**Charles only**.

## 8. The limit

With `max_voice_message_duration` at 60 s on the instance (or the devserver's
`voice_messages_limit` scenario, 2 s): the modal stops into review at 1:00.

Covered by: `voice_message_runtime.rs::limit_stops_into_review`,
`voice_note_machine.rs::modal_limit_stops_into_review`, `voice_note_uploads.rs::limit_resolves_with_fallback`.

## 9. Leaving mid-recording

Record, then log out (or show another account): nothing is sent, and
`~/.cache/flaxative/voice-messages/` holds no file afterwards. Switching channel leaves the
modal open, bound to its channel.

Covered by: `voice_note_machine.rs::logout_discards_the_recording_and_the_review`,
`channel_switch_keeps_the_modal`, `voice_note_accounts.rs::leaving_the_front_discards_the_recording`,
`voice_message_runtime.rs::logout_mid_recording`, `every_exit_leaves_the_folder_empty`,
`startup_sweep_removes_leftovers`.

## 10. A failed upload

Cut the network during the upload: the message shows as failed. "Try again" after reconnecting
sends it as a voice message (bars and duration intact). Dismiss another failed one: no file is
left, nothing appears in the composer.

Covered by: `voice_message_runtime.rs::failed_upload_then_retry`, `cancel_mid_upload`,
`voice_note_uploads.rs::retry_reruns_the_voice_job_unchanged`,
`dismissing_a_failed_voice_message_deletes_its_file`,
`cancel_of_a_voice_job_deletes_instead_of_restoring`.

## 11. Slowmode

In a slowmode channel, right after a message: the modal's Send is greyed with "Slowmode is
active (mm:ss)" and becomes usable when it ends.

Covered by: `voice_note_machine.rs::send_refused_while_slowmode`, `nothing_queued_while_blocked`,
`encoded_under_slowmode_waits`;
`voice_message_runtime.rs::slowmode_sends_nothing`.

## 12. Bars in the player

Voice messages, your own and those sent from the web app, show 32 waveform bars in
Flaxative's player; the played part is in the brand colour and a click on a bar seeks there.

Covered by: `flaxative-ui/tests/voice_message_player.rs` (the original's decode, resample,
played bars and bar heights; a click on bar 16 seeks to half). Messages sent from the web app
are **Charles only**.

## The file (spec §5.5, Q2)

Until FFmpeg revision 3 ships, the file is muxed with `mp4` (major brand `isom`); revision 3
switches to `ipod` (major brand `M4A `, Task 14). Both play in browsers; the brand only
matters if a client rejects `isom` for `.m4a`.
