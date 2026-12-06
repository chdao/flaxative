# Voice acceptance (sub-project 2)

The acceptance list of the Voice spec §2
(`docs/superpowers/specs/2026-11-11-fluxer-native-voice-design.md`): what the automated
suite covers, the live checklist only Charles can run, the open questions and follow-ups,
and the known gaps. Written by Task 26 of `docs/superpowers/plans/2026-11-11-voice.md`
(issue #87).

**Result: not accepted yet.** Everything an agent can check without an account is covered
by tests against fakes, fixtures and the devserver and is green locally. Items 1, 2, 6, 7,
9 and 11 need the live instance and a second client (the checklist below); item 12 needs
the remote runners and a `livekit-server` run (#120). Two gaps were found by the
end-to-end test itself: the status API never reported anyone speaking (#115 item 2, fixed
by #732), and the devserver could not resume a gateway session, so a real socket drop
during a call was not tested (#146; now it is: the devserver drops the socket and keeps the
session).

## What was tested

- **Commit:** `origin/voice` at `09de213` with the reviewed branches
  `voice-23-voice-e2ee` and `voice-25-packaging-ci` merged in (`eb88cd0`), plus this task.
- **By an agent, without credentials:** `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci`
  (fmt, clippy, deny, parity, tests, screenshot suite) on Linux. The LiveKit interop step
  was skipped (`FLUXER_LIVEKIT_TESTS` not set; #120). Nothing was run against
  `fluxer.forked.io`, on Windows, or with a real sound card.

### The end-to-end test

`apps/flaxative/tests/voice_acceptance.rs::voice_session_end_to_end` runs the whole client
(runtime, store, status API, gateway and REST over loopback) against the in-process
devserver playing `fixtures/scenarios/voice.toml`, with `FakeRoom` in place of LiveKit and
the virtual `NullHost` in place of the sound card. One session, in order:

| Step | What is asserted |
| --- | --- |
| Login, status API on | `GET /status` over a real TCP socket: `disconnected`. |
| Join Hangout | Connected; this client's row in the sidebar selector; one room connection; microphone track unmuted; 10 ms frames reach the room; status API `connected` in Hangout with `selfUserId`. |
| Remote speaks | ada's track is subscribed; LiveKit active speaker → `is_speaking(ada)` and her sidebar row `speaking`; the microphone tone → `self_speaking` and our row `speaking`; ring off when she stops. |
| Self mute | Server echo shows `self_mute`; track muted; status `selfMute`; ada still heard. Unmute restores the track. |
| Self deafen | Server echo shows deaf and mute; ada's track **unsubscribed**; microphone muted; status `selfDeaf`; nothing of ada reaches the loudspeaker. Undeafen resubscribes and unmutes. |
| Per-user volume | ada at 50 % plays at 10^-0.6 of the tone (±15 %), back to 100 % at full level. |
| Soundboard receive | ada's `VOICE_CHANNEL_EFFECT_SEND` → the clip is downloaded, played and finishes. |
| Soundboard send | The picker lists the airhorn; `PlaySound` → the server's `VOICE_CHANNEL_EFFECT_SEND` from us → our clip plays. |
| Cooldown | Ten sends go through, the eleventh is answered 429; the store's cooldown is the server's `retry-after` (≤ 10 s) and the picker shows it; a send during the cooldown is not made; after it, sending works again. |
| Move to Gaming | Same `connection_id`, announced first without a channel as the gateway does (#1540); row moves from Hangout to Gaming; a new room connection; capture keeps running; status API in Gaming. |
| Room drop | LiveKit reconnecting → `Reconnecting` and status `reconnecting`; back → `Connected`, no new room connection. |
| Gateway drop and resume | See "Known gaps": the drop and `RESUMED` are injected into the store; the op 4 it re-sends goes over the real socket and the devserver confirms the same `connection_id` in Gaming; the room stays up. |
| Leave | `Idle`; row gone; microphone released; room left; status `disconnected`, no channel. |

It takes about 28 s and was run four times in a row without a failure.

### Spec §2, item by item

Legend: **met (automated)** = every part is covered by tests against fakes, fixtures or the
devserver, the live check (if any) is still Charles's; **live** = needs the checklist below;
**gap** = a known shortfall with an issue.

1. **Join, move, leave; others see the right icons — live.** Automated: the end-to-end test;
   `flaxative-core/tests/voice_connection.rs` (`join_sends_op4_then_connects_on_server_update`,
   `move_keeps_connection_id`, `move_survives_the_gateway_leave_announcement`,
   `move_failing_after_the_leave_reports_the_failure`, `leave_disconnects_room_then_sends_null_channel`,
   `kicked_by_moderator_goes_idle_and_plays_disconnect_chime`), `voice_states.rs`,
   `flaxative-ui/tests/voice_sidebar.rs`.
2. **Two-way audio with Electron, no echo, < 150 ms added latency — live.** Automated:
   capture → DSP → room and room → mixer in `apps/flaxative/tests/voice_runtime.rs`, the
   interop tests in `flaxative-voice/tests/livekit_interop.rs` (not yet run, #120). Echo
   cancellation: §12 Q3, #90.
3. **Mute, deafen, server mute/deaf, suppress — met (automated).** The end-to-end test;
   `voice_connection.rs` (`deafen_implies_mute_and_undeafen_restores`,
   `server_mute_blocks_unmute_of_track`), `voice_live.rs`
   (`deafen_unsubscribes_all_mics_and_undeafen_resubscribes`). Moderation actions are not
   sent to the server yet (#134).
4. **Speaking rings — met (automated), views and status API.** The
   end-to-end test, `voice_live.rs::speaking_is_active_speaker_or_level_and_hidden_when_muted`,
   `soundboard.rs::sender_marked_speaking_for_duration_plus_80ms`. The status payload's
   `speaking` follows the rings (#732): `voice_status.rs::status_payload_reports_*`, and the
   end-to-end test reads it over the WebSocket within 250 ms of the window showing it.
5. **Per-user volume, curve, local mute, persisted — met (automated).**
   `flaxative-audio/tests/dsp.rs::user_volume_curve_reference_points`,
   `voice_live.rs::gain_is_curve_times_output_volume`,
   `local_mute_unsubscribes_that_user_only`, `volumes_are_loaded_from_the_settings`, the
   end-to-end test.
6. **Soundboard — live.** Automated: the end-to-end test,
   `flaxative-core/tests/soundboard.rs`, `fluxer-devserver/tests/voice.rs`,
   `flaxative-ui/tests/soundboard.rs`. Favourites stay local (§12 Q5, #92).
7. **A screen sharer keeps its codec — live.** Automated:
   `voice_settings.rs` (`advert_on_connect_participant_join_and_reconnect`,
   `advert_reply_once_per_identity`, `invalid_codec_message_is_dropped`) and the data
   round trip of the interop test (#120).
8. **Devices, volumes, processing, PTT (window focused) — met (automated).**
   `voice_settings.rs`, `flaxative-audio/tests/{dsp,engine}.rs`
   (`unplugging_input_falls_back_to_default_and_reports_device_lost`, ...),
   `flaxative-ui/tests/settings_voice.rs`. No real device was used; global PTT is §12 Q2 (#89).
9. **DM calls — live.** Automated: `flaxative-core/tests/calls.rs`,
   `flaxative-ui/tests/calls.rs`, `fluxer-devserver/tests/voice.rs`
   (`scripted_call_create_rings_and_op4_joins_the_call`).
10. **Status API payload shape — met (automated).**
    `voice_status.rs::status_payload_json_matches_fork_fixture`, the end-to-end test over
    a socket. `avatarUrl` is `null` for users who show a default avatar, where the
    original gives its web build's URL of the bundled image (#732).
11. **10 s network loss and 600 s token expiry — live.** Automated:
    `voice_connection.rs` (`resume_resends_op4`, `fresh_server_update_reconnects_without_leaving`,
    `room_disconnect_goes_reconnecting_then_failed`), the end-to-end test (room reconnect;
    a real gateway drop and resume, #146).
12. **CI on both runners, interop on Linux — open.** Local Linux run green; the remote
    runs are the integrator's; the interop test has never run against `livekit-server`
    (#120).

## Live checklist for Charles

Needs: a build of this branch (`cargo xtask package --target linux` →
`dist/Fluxer-Native-<version>-linux-x86_64.AppImage`, or the Windows artifact of CI), the
Electron client on a second machine (or the web client) logged in as another account,
headphones on at least one side for item 2's latency check, and speakers for its echo
check. The native client's logs are in `~/.local/state/fluxer-native/logs` (Linux); attach
them to any issue you open.

### 1. Join, move between and leave voice channels (spec §2 item 1)

1. Native: log in to `fluxer.forked.io`; in the sidebar, click a guild voice channel (A).
   Look for: the connection panel above the user area goes "Connecting…" → "Voice
   connected" with the channel name and a ping; your avatar appears under A.
2. Electron, same guild: look for the native user under A, without mute or deafen icons.
3. Native: mute, then deafen, then undeafen, then unmute (user-area buttons). Look for, on
   Electron, each icon appearing and going within about a second; deafen shows both
   icons; undeafen goes back to the mute state from before.
4. Electron: join A too. Native: look for the Electron user under A and in the call view
   (click the channel name), with their mute/deaf icons as Electron shows them.
5. Native: click another voice channel (B) of the same guild. Look for: on both clients the
   native user moves from A to B without a "left/joined" pair of chimes on the native
   side and without the connection panel showing "Connection failed".
6. Native: the disconnect button. Look for: the native user leaves B on Electron; the
   panel disappears; the disconnect chime plays.

### 2. Two-way audio (spec §2 item 2)

1. Both in the same channel, both unmuted, native on headphones.
2. Talk on each side in turn. Look for: both directions intelligible, no robotic or
   choppy sound, the speaking ring on the talker's avatar on both clients.
3. Latency: on a LAN, clap once next to the Electron microphone while listening on the
   native side (and the other way round). The clap should be heard with no delay you can
   notice compared to Electron ↔ Electron (≤ 150 ms added). If in doubt, record both
   sides with one phone and compare.
4. Echo: native on **speakers** at normal volume, Electron talks. Look for: Electron does
   not hear itself back. If it does, note it on #90 (§12 Q3, echo cancellation source).
5. Per-user volume while there: right-click the Electron user → user volume to 50 % and
   200 %; look for a clear change, and the setting kept after a restart.

### 6. Soundboard (spec §2 item 6)

1. Native: control bar → soundboard button. Look for: the popout with search, a
   favourites row and the guild's sounds, three per row.
2. Native: play a sound. Look for: both clients hear it; Electron shows the emoji over
   the native user.
3. Electron: play a sound. Look for: the native client hears it and shows the emoji over
   the sender; muting the sender's soundboard (right-click → mute soundboard) stops their
   next sound for the native client only.
4. Native: play sounds quickly (more than 10 in 10 s). Look for: the popout shows a
   cooldown and sending stops until it ends; nothing crashes or sticks.
5. Native: star a sound; look for it in the favourites row after a restart (favourites
   are local and do not match Electron's, §12 Q5, #92).
6. Native: upload a short mp3 (under the fork's size and duration limits) to a guild you
   manage, rename it, delete it. Look for: Electron sees each change live. Try a file over
   the limit: the native client refuses it with a message before sending.
7. Entrance sound: set one in Electron for the native account's guild (or globally) and
   join from the native client. Look for: the Electron side hears it after the join
   chime; when the Electron user joins with an entrance sound, the native side hears it.

### 7. A screen sharer keeps its codec (spec §2 item 7)

The native client advertises opus and decodes no video. A participant that sends no
advertisement within 3 s makes sharers fall back to H264/VP9/VP8; the native client must
not do that.

1. Electron (the sharer), with no native client in the channel: start a screen share.
   Open the developer tools (View → Toggle Developer Tools, Ctrl+Shift+I) → Console and
   find the line `Selected screen share codec from XState capability intersection`: note
   the codec. Also visible in User Settings → Advanced → "Preferred screen share codec",
   whose "Automatic (…)" option names the codec it would pick now.
2. Native: join the same channel while the share runs.
3. Wait 15 s (the codec change window is 10 s). Look for: no new "Selected screen share
   codec" line with a different codec, or a new line with the same codec; the
   "Automatic (…)" label unchanged. A switch to H264/VP9/VP8 right after the native client
   joined is a failure: attach the console lines around it (they name the participants it
   counted).
4. Repeat with the share started after the native client is already in the channel.

### 9. DM calls (spec §2 item 9)

1. Native: open a DM with the Electron account → call button in the header. Look for: the
   call rings on Electron.
2. Electron: accept. Look for: both in the call, audio both ways.
3. Native: hang up. Look for: the call ends on both sides.
4. Electron: call the native account. Look for: the incoming-call prompt on the native
   client with the ring; **Decline** stops the ring on both sides. Call again and
   **Accept**: the call connects.
5. Note how long the native ring keeps playing after answering or declining (up to 4.5 s
   is a known gap, #115 item 1).

### 11. Network loss and token expiry (spec §2 item 11)

1. In a call with Electron, cut the native machine's network for 10 s (unplug the cable or
   `nmcli networking off`, then on). Look for: the panel shows "Reconnecting…" and comes
   back to "Voice connected" by itself, the native user stays in the channel on
   Electron, and audio resumes both ways. If it ends in "Connection failed", attach the
   log: whether the server kept the voice connection of a gateway session it could not
   resume is the open question of #146.
2. Stay in a call for more than 11 minutes (the LiveKit token lasts 600 s). Look for: no
   drop or reconnect around minute 10.

### Voice connection confirmation (#1539)

Automated: `flaxative-core/tests/voice_connection_confirm.rs` (when it asks and when not, each
answer's op 4s, a device leaving while it is open, a disconnect the server does not carry
out, no live gateway, the ghost of the last run after a crash and after the app's own
restart, DM calls), `one_call.rs::the_other_device_question_is_per_account`,
`flaxative-ui/tests/voice_connection_confirm.rs` (the texts with one and two devices, three
stacked buttons, two at the connection limit, the X, the backdrop and Escape), the devserver
scenario `voice_devices` (`fluxer-devserver/tests/voice.rs`) and the goldens
`voice_connection_confirm`, `light_voice_connection_confirm`,
`voice_connection_confirm_devices`. Offline: `cargo run -p flaxative -- --devserver
voice_devices`, then click Hangout (1 other device) or Gaming (2).

On the real instance, with the Electron app or a phone already in a voice channel:

1. Click that channel in Flaxative. Look for: "Voice connection confirmation", "from 1 other
   device", the three buttons. "Do nothing" (and the X, Escape): nothing joins.
2. "Just join (keep other connections)": both connections in the channel, Flaxative with its
   own mute and deafen switches; the other device is not muted or deafened by it.
3. Leave, click again, "Switch to this device": the other device drops out of the call, then
   Flaxative joins.
4. Kill Flaxative while in a call (not "Quit"), start it again and click the same channel at
   once: no question about the old connection; it leaves as Flaxative joins.

### Also worth a look

- `GET http://127.0.0.1:21863/status?token=…` (Settings → Companion apps → "Enable local
  status API", then "Copy" the URL) while in a call: same shape as the Electron app's;
  `speaking` turns on and off with the speaking rings.
- Advanced → Experimental → "End-to-end encrypted voice" stays off; channels of Charles's
  guild do not require it (§12 Q1, #88).

## Open questions (label `question`)

- #88 Voice Q1: advertise E2EE capability by default?
- #89 Voice Q2: global push-to-talk in Voice or in Desktop shell?
- #90 Voice Q3: echo cancellation source
- #91 Voice Q4: noise suppression backends
- #92 Voice Q5: sync soundboard favourites with the server
- #120 Voice 13: interop tests have not been run against livekit-server

## Open follow-ups (label `follow-up`) for voice

- #146 Devserver: support RESUME so a gateway drop during a call can be tested end to end
- #142 Voice parity gaps left after Phase 4 (entrance sound picker, display settings no view reads)
- #141 Soundboard: preview button, guild icons and custom emoji
- #140 Soundboard: rename and delete for sounds of other guilds
- #139 Soundboard: confirm before deleting a sound
- #138 Soundboard: live cooldown countdown in the popout
- #134 Voice: send `ApiRequest::UpdateMemberVoice` (guild member PATCH) from the runtime
- #127 Voice 13: record the Windows target-dir size after a clean build
- #126 Voice 14: the LiveKit SDK's own log records carry the access token
- #125 LiveKitRoom: report `ParticipantJoined` only when the participant can receive data
- #122 Voice: keep the LiveKit endpoint in `VoiceConnection::Connected` for the details popout
- #119 flaxative-audio clips: cache byte budget, stale audio under a cached key, decode cost at odd sample rates
- #115 Voice 11 follow-ups: stop the ring at once, speaking and avatars in the status payload
- #111 Voice sidebar: finish what waits on the connection machine, permissions and the image cache
- #109 `VoiceConnection::Connected.since` has no clock to come from
- #108 Forward gateway error frames (op 12) to the store as `CoreEvent::GatewayError`
- #107 fluxer-proto: model `Channel.user_limit` so the sidebar can show the voice user count

Foundation follow-ups that also touch voice: #93 (no `opengl32.dll` on the Windows runner,
so renderer tests are skipped there), #58 (status API settings).

## Known gaps

- **Gateway errors (op 12) never reach the store** (#108): a refused join (unknown channel,
  channel full, E2EE required) is reported only after the 15 s join timeout, as "Connection
  failed", not with the server's reason; the "requires end-to-end encryption" message of
  Voice 23 cannot show yet.
- **Gateway drop during a call**: the end-to-end test cuts the socket with the devserver's
  `drop_connections(true)` and the client resumes the session over a new one (#146). After a
  session that could not be resumed, the client re-sends op 4 with its old
  `connection_id`; if the server no longer has it, the client shows "Connection failed"
  instead of rejoining (live item 11).
- **Moderation** (server mute, server deafen, disconnect, move) is in the menu but not sent
  to the server (#134).
- **LiveKit SDK logs** may carry the access token in the SDK's own records (#126); the
  client's own logs and `--record` are clean (`voice_runtime.rs::record_mode_never_contains_token_or_e2ee_key`).
- **Never run against a real LiveKit server** (#120), a real sound card, or Windows audio.
- **Echo cancellation, noise suppression backends, global PTT, favourites sync**: §12
  Q1–Q5 (#88–#92), built as the spec's recommended choice.
- **Ring cannot be cut short** (#115 item 1). The details popout's duration (#109) and
  endpoint (#122) are shown for the whole call since those issues were fixed.
