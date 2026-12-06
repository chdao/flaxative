# Screen share acceptance (sub-project 3)

The acceptance list of the Screen share spec §2
(`docs/superpowers/specs/2026-11-11-fluxer-native-screenshare-design.md`): what the automated
suite covers, the live checklist only Charles can run, the open questions and follow-ups,
and the known gaps. Written by Task 31 of `docs/superpowers/plans/2026-11-11-screenshare.md`
(issue #178).

**Result: not accepted yet.** Everything an agent can check without an account is covered
by tests against fakes, fixtures, the devserver and the fake capture backends, and is green
locally. Items 1–7 and 9 need the live instance, a second client and real screens (the
checklist below); item 10 needs the remote runners and a `livekit-server` run (#120). One gap
blocks part of the live checklist before it starts: **the running app does not hand its
`FrameBus` to the views yet (#237)**, so the native client publishes, receives and decodes
video, but its own tile, the stream tiles, the focused stream and the hover card's preview
show their placeholder instead of the picture. Items 3 and 5 (the native side's view) can
only be checked once #237 lands. A second gap makes item 9 hard to read: the encoder
statistics reach the store but nothing shows or logs them (#288).

## What was tested

- **Commit:** `origin/screenshare` at `e4e18fb` with the reviewed branches
  `screenshare-21-app-screenshare-runtime`, `screenshare-29-parity-screenshots`,
  `screenshare-30-packaging-ci` and `screenshare-19-spike-hw-encode-windows` merged in
  (`7fc45fd`), plus this task.
- **By an agent, without credentials:** `FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci`
  (fmt, clippy, deny, core isolation, parity, tests, screenshot suite) on Linux. Not set:
  `FLUXER_LIVEKIT_TESTS` (#120), `FLUXER_CAPTURE_TESTS`, `FLUXER_HW_ENCODER_TESTS`. Nothing
  was run against `fluxer.forked.io`, on Windows, or with a real screen or sound card in
  this task (the capture and hardware-encoder tasks recorded their own real-device runs in
  `docs/superpowers/research/2026-11-11-screenshare-spikes.md`).

### The end-to-end test

`apps/flaxative/tests/screenshare_acceptance.rs::screenshare_session_end_to_end` runs the whole
client (runtime, store, capture runtime, preview uploader, gateway and REST over loopback)
against the in-process devserver playing `fixtures/scenarios/screenshare.toml`, with
`FakeRoom` in place of LiveKit, the virtual `NullHost` in place of the sound card and the
fake capture backends (a counting test pattern and a tone) in place of the screen. One
session, in order:

| Step | What is asserted |
| --- | --- |
| Login | ada is LIVE (`is_streaming`); going live is refused outside a voice channel (`can_stream`). |
| Join Hangout | Connected; Hangout allows STREAM. |
| Go live | The in-app picker opens and lists the fake sources; choosing `screen:0` publishes video and audio in the room with the codec the store holds; the capture and the stream audio run, with this process excluded from the stream audio. |
| Op 4 sequence | From the `--record` gateway log: no `self_stream: true` before the publication; every op 4 after the first `self_stream: true` keeps it; the own key comes with or after it. The devserver lists the stream; the sidebar selector shows the own LIVE row with no viewers. |
| Frames | The own tile key (`LocalCapture`) has the fake's test pattern on the bus; frames reach the room. |
| Preview upload | `StreamPreviewUploaded` is applied (the devserver accepted the `PUT`). |
| A viewer joins and leaves | relay joins Hangout and adds the own key to his viewer keys (devserver step): the own row's viewers and `spectators` are exactly relay, the server counts 1, the share stays published; he stops watching: back to 0. |
| Quality changed live | Custom mode, 480p, 15 fps: the capture target becomes 15 fps at ≤ 480 px high and the room's encoding 15 fps at ≤ 480 px, with the same video publication (changed in place, not republished). |
| Stop | `GoLive::Idle`; no LIVE row; unpublished; capture and stream audio stopped; own tile gone from the bus; the server no longer lists the stream; an op 4 then drops the own key, and the last one says `self_stream: false`. |
| Watch ada | Her screen and sound are subscribed; the watch went out in the last op 4; her server-side viewer count goes from 2 to 3; her frames (640×360 test pattern) are on the bus under her track's key. |
| Stream volume | ada's user volume at 0 does not touch her stream; the stream at 50 % plays at the store's curve ratio (±0.05) of 100 %. |
| Stop watching | No longer watching; her frames leave the bus; screen and sound unsubscribed; her viewer count back to 2; her stream tone no longer heard. |
| STREAM revoked mid-share | Go live again, then the devserver's `hangout-loses-stream` (a `CHANNEL_UPDATE` denying STREAM, then the gateway's `VOICE_STATE_UPDATE` clearing `self_stream`): the share stops (`Idle`), the voice connection stays, going live is refused, unpublished, capture stopped, the server lists no own stream, the last op 4 does not say streaming. |

It takes about 7.5 s. Three races found while writing it were in the test, not the client,
and are waited for: the LIVE row follows the server's echo of the op 4, the own key leaves
in an op 4 after the `self_stream: false` one, and the viewer-leave chime plays when
watching stops. After that it passed 48 runs out of 48, six at a time.

### Spec §2, item by item

Legend: **met (automated)** = every part is covered by tests against fakes, fixtures or the
devserver, the live check (if any) is still Charles's; **live** = needs the checklist below;
**gap** = a known shortfall with an issue.

1. **Share a monitor or window, Electron sees and watches it at the preset's size and rate,
   the sharer counts the viewer — live.** Automated: the end-to-end test;
   `flaxative-core/tests/stream_golive.rs` (`start_order_capture_publish_op4_ownkey_chime`,
   `self_stream_never_true_before_publication`), `stream_params.rs` (presets, entitlement,
   bitrate), `flaxative-capture/tests/fake.rs`; Wayland portal and X11 capture by hand
   (`linux_real.rs`, spikes §2; #200 for the portal run); Windows capture never ran on a
   real Windows desktop (#204).
2. **Stream audio, never the client's own voice output — live.** Automated:
   `apps/flaxative/tests/screenshare_runtime.rs::go_live_publishes_and_sends_op4_sequence` and
   the end-to-end test (the process id is excluded); `flaxative-capture/tests/pipewire_real.rs`
   and `wasapi_real.rs` behind `FLUXER_CAPTURE_TESTS=1`. Whether PipeWire tells the cpal
   playback stream apart from other apps is unverified (spec §15). The SDK publishes the
   track mono (#223).
3. **Watch an Electron sharer: video, stream audio at the stream volume, "Stop watching"
   ends both, the sharer's count goes up and down — gap for the picture (#237), live for
   the rest.** Automated: the end-to-end test (frames on the bus, volume, unsubscribe, the
   devserver's count), `flaxative-core/tests/stream_watch.rs`, `flaxative-ui/tests/video_widget.rs`
   and the screenshot suite. Native viewers cannot decode H264 (#179).
4. **Codec chosen with the original's rules; a native viewer does not break a share — met
   (automated) for the rules, live for Electron.** `flaxative-core/tests/stream_codec.rs`
   (`selection_matches_fork_rules`, `advert_switches_to_capabilities_and_never_claims_missing_decoder`,
   `viewers_are_those_watching_or_unknown`, `op14_on_change_only`,
   `republish_command_on_codec_change`), `flaxative-voice/tests/livekit_interop.rs`
   (`republish_with_other_codec_reaches_viewer`, `advert_reaches_newcomer_after_active`; not
   run, #120); the end-to-end test (a viewer joining keeps the share published).
5. **Previews on the original's schedule; other clients show them; the native client shows
   others' — met (automated) for the schedule, gap for the native display (#237).**
   `flaxative-core/tests/stream_previews.rs` (`bootstrap_10_attempts_1s_apart`,
   `then_every_4min_with_bounded_jitter_only_with_viewers`, `no_viewers_polls_every_5s`,
   `privacy_switch_stops_uploads_at_once`, `viewer_fetch_every_60s_for_channel_streams`),
   `fluxer-api/tests/streams.rs`, `screenshare_runtime.rs`
   (`preview_uploaded_after_go_live`, `record_mode_never_contains_upload_url_or_token`), the
   end-to-end test.
6. **Stream settings, change source, stop, mid-stream quality — met (automated), live for
   the look.** The end-to-end test (quality in place, stop); `stream_golive.rs`
   (`change_source_keeps_publication`, `sharer_audio_mute_mutes_published_track`);
   `flaxative-ui/tests/screenshare_controls.rs`, `screenshare_picker.rs`. Bitrate and
   degradation changes in place need an RTP sender the SDK does not expose (#224).
7. **Disconnect, channel move, STREAM revoked, the OS ending the capture — met
   (automated).** The end-to-end test (STREAM revoked); `stream_golive.rs`
   (`permission_loss_stops_share`, `disconnect_and_move_reset_stream`,
   `capture_ended_stops_share`, `portal_cancel_returns_idle_without_op4`,
   `start_timeout_30s`); `screenshare_runtime.rs::capture_end_stops_share`. Live: the
   portal's own "Stop sharing" and closing the shared window.
8. **Settings → Voice & video and Advanced controls, persisted, with parity entries — met
   (automated).** `flaxative-ui/tests/settings_screenshare.rs`, `flaxative-core/tests/voice_settings.rs`,
   `docs/parity/screenshare.md` and `settings.toml` (`cargo xtask parity-check`), with the
   preview privacy switch in Advanced → Media (#240).
9. **1080p30 software encode keeps up on 4 cores; VAAPI used when present — live, and hard
   to read (#288).** Measured by the spikes (§1.4 software cost, §5 VAAPI against
   software); `flaxative-voice/tests/hw_encoder.rs` behind `FLUXER_HW_ENCODER_TESTS=1`.
   Windows hardware encoding is the Screen share 19 spike, unverified on Windows hardware
   (#229, §16 Q2 #180).
10. **CI on both runners; LiveKit interop with video and stream audio — open.** Local Linux
    run green; the remote runs are the integrator's; the interop tests
    (`screen_share_pattern_arrives_for_each_encodable_codec`,
    `screen_audio_tone_arrives_stereo`, `unsubscribe_stops_video_bytes`, …) have never run
    against `livekit-server` (#120).

## Live checklist for Charles

Needs: a build of this branch (`cargo xtask package --target linux` →
`dist/Fluxer-Native-<version>-linux-x86_64.AppImage`, or the Windows artifact of CI), the
Electron client on a second machine logged in as another account, both in the same voice
channel of a guild where both may stream. Before starting, run `flaxative --debug-info` on the
native machine and keep its output: it lists the capture backend, whether the in-app picker
is used, the encodable and decodable codecs and the hardware encoders. Start the native
client with `FLUXER_LOG=info,flaxative_voice=debug` so the encoder lines below are logged; the
logs are in `~/.local/state/fluxer-native/logs` (Linux). Attach the logs and the
`--debug-info` output to any issue you open.

Electron has no `chrome://webrtc-internals` page. Its equivalents:

- **Console** (View → Toggle Developer Tools, Ctrl+Shift+I → Console; set the level filter
  to include "Verbose" for the debug lines). Lines look like
  `[time] [ScreenShareCodecNegotiation] [INFO] Selected screen share codec from XState capability intersection {…}`.
  The ones that matter: `Selected screen share codec from XState capability intersection`
  (a sharer picked or changed its codec, with the reason), `Suppressed a screen share codec
  change inside the change window` (debug), `Received remote codec session update` (debug:
  another sharer's op 14), `Republished active screen share with a different codec`, and
  `Screen share published a codec the connection did not negotiate` (a warning: a failure).
- **Stream statistics**: right-click a stream tile → More options → "Copy stats JSON", then
  paste it into a text editor: it has the codec, frame size and frame rate of what is
  received (or, on the sharer's own tile, sent).
- If a Chromium browser running the web client is available instead of Electron,
  `chrome://webrtc-internals` there shows the same as the `inbound-rtp` video entry
  (`codecId`, `frameWidth`, `frameHeight`, `framesPerSecond`, `framesDropped`).

### 1. Share a screen or window, Electron watches (spec §2 item 1)

Linux Wayland:

1. Native: control bar → "Share your screen" (or the connection panel's media button).
   Look for: no in-app grid; the system's portal dialog opens (GNOME / KDE). Pick a monitor.
2. Look for, on the native side: the control bar button turns into the active-share state;
   the share-start chime; your row in the sidebar shows LIVE.
3. Electron: look for the LIVE badge on the native user in the sidebar and the guild's
   voice badge; hover the native user's row: the hover card shows a preview within about
   10 s (see item 5). Double-click (or "Watch stream") to watch.
4. Electron: "Copy stats JSON" on the native stream. Look for: the default preset (720p30
   without the higher-quality entitlement, 1080p30 in "Screen share" mode with it): a
   16:9 monitor gives 1280×720 or 1920×1080 (other shapes keep the aspect and about the
   same pixel count) and about 30 fps once the picture moves (a static screen may send fewer frames; play a video
   in the shared screen).
5. Native: look for the viewer count on your own stream (the spectators under the tile, or
   the stream pill) going to 1; Electron stops watching → back to 0.
6. Repeat with a window instead of a monitor (portal: the "Window" tab).

Linux X11 (or `XDG_SESSION_TYPE=x11`):

7. Native: "Share your screen". Look for: the in-app picker with "Screens" and
   "Applications" tabs and thumbnails (thumbnails stay placeholders until #237); clicking a
   card starts at once, as in Electron. Check steps 2–5 again.

Windows 10/11:

8. As on X11 (in-app picker). Also try a window that is minimised, then restored. Look
   for: the share goes on (a black or frozen picture while minimised is the original's
   behaviour too). Windows capture has never run on a real Windows desktop (#204): report
   whatever happens.

### 2. Stream audio (spec §2 item 2)

1. Native, Linux: start a share with "Share stream audio" on (stream settings, the
   default). Play music
   in a browser or player on the native machine. Electron, watching: look for the music,
   in stereo if the source is (the SDK publishes mono today, #223: report what you hear).
2. While Electron talks in voice chat, look for: Electron does **not** hear its own voice
   come back through the native stream audio. Have a third participant (or the soundboard)
   make sound: Electron must not hear it twice. This is the self-exclusion check of spec
   §15; if it fails, attach the native log and `pw-dump` output.
3. Linux, a window share (X11 in-app picker, "Applications" tab): look for: only that
   application's sound is heard, not music from another player. The original's Linux
   "Audio sources" submenu is not built (#233).
4. Windows: play music on the native machine; Electron hears it; voice chat from the
   native client's own output is not in the stream (process loopback excluding the client).
   Note the Windows build number (`winver`): process loopback needs build 20348 or later
   (spec §15).
5. Native, while live: stream settings → untick "Share stream audio" (the label reads
   "Capture desktop audio" or "Capture app audio" depending on the source). Look for:
   Electron stops hearing it at once; ticking it again brings it back.

### 3. Watch an Electron sharer (spec §2 item 3)

1. Electron: start a share in the channel, with audio, playing a video with sound.
2. Native: look for the LIVE badge in the sidebar and the stream tile in the call view;
   "Watch stream" (or double-click the sidebar row).
3. Until #237 lands the tile shows its placeholder: **check the rest anyway**. Look for: the
   share's sound plays; Electron's viewer count for its stream goes to 1 (and the native
   user appears in its spectators).
4. Native: right-click the stream → "Stream volume" to 50 %, then 0 %, then 200 %. Look for:
   a clear change each time, the voice chat volume of that user unchanged.
5. Native: "Stop watching". Look for: the sound stops at once; Electron's count goes back to
   0.
6. Once #237 is in: the picture is smooth at the source rate (compare with a second
   Electron viewer), fullscreen and picture-in-picture work, and the focused layout shows
   the stream large.
7. Electron's console (as sharer): look for a `Selected screen share codec` line when the
   native client starts watching. With a native viewer it must not pick H264 unless
   `--debug-info` lists H264 under decode (it usually does not, #179): expect VP9 or VP8
   (never AV1: the original's sharer uses AV1 only with its opt-in on).

### 4. Codec negotiation (spec §2 item 4)

1. Native sharer, Electron viewer: start the share. Native log: look for
   `voice: screen share encoder opened` and the publication; Electron's "Copy stats JSON"
   on the native stream names the codec. It must be one both list (native: `--debug-info`
   encode list; Electron: whatever its own `Selected …` line advertised).
2. Electron sharer: share first, note the codec in the console (`Selected screen share
   codec …`). Native joins the channel and watches. Look for: at most one codec change
   (to one the native client decodes), no second change within 10 s, the share never
   stops on Electron, and the picture/sound come back on the Electron side within a couple
   of seconds after a change. A native viewer that only **joins** the channel without
   watching must not change the codec.
3. Native leaves the channel: look for: Electron keeps its codec (it never upgrades back).
4. AV1 by default (#1535), Advanced → Media untouched (a profile from before the change
   counts: its old opt-in is not read). On a machine whose `--debug-info` lists AV1 as a
   hardware encoder (NVENC on an RTX 40 or newer), the codec picker reads "Automatic (AV1)"
   and a share watched by Electron (which decodes AV1) is AV1, encoded by NVENC (stream
   details: encoder). On a machine without hardware AV1 the picker reads "Automatic" with
   another codec and no share uses AV1 unless AV1 is picked. A viewer whose browser does not
   decode AV1 (Safari without a hardware AV1 decoder) gets a codec it decodes: within 10 s of
   its joining at the latest, the share is republished in that codec. "Allow AV1 for screen
   sharing" off: the picker's AV1 reads "AV1 (turned off in settings)" and AV1 is never used.

### 5. Previews (spec §2 item 5)

1. Native sharer: within about 10 s of starting, Electron's hover card on the native
   user's sidebar row shows a preview of the shared screen, and the stream tile (before
   watching) shows it too.
2. With nobody watching, look for: the preview is not refreshed (the original uploads
   every 4 min ± 1 min only while someone watches). With Electron watching, a new preview
   about every 4 minutes.
3. The privacy switch that stops uploads ("Hide my stream preview thumbnail" in Advanced →
   Media, #240): turning it on must stop new previews at once (an old one may stay up to a
   day on the server). The stream settings'
   "Hide preview thumbnail" is stored and does nothing else, as in the original.
4. Native watching an Electron sharer: the hover card and tile show Electron's preview
   only after #237.

### 6. Stream settings and changes while live (spec §2 item 6)

1. Native, before going live: open the stream settings menu (the caret next to "Share
   your screen"): mode (Gaming / Screen share / Custom), resolution, frame rate, "Share
   stream audio", "Hide preview thumbnail". Compare with Electron's menu side by side:
   same items, same order, premium items locked the same way.
2. While live, switch Custom → 480p 15 fps. Electron's "Copy stats JSON": frame height
   480 and about 15 fps within a few seconds, and the share never stopped (no LIVE badge
   flicker on Electron).
3. Active-share menu → "Change stream": pick another window (Wayland: the portal opens
   again). Look for: Electron's tile switches source without the share ending.
4. Active-share menu → "Stop streaming": the badge goes on Electron, the share-stop chime
   plays on the native side.

### 7. Ending a share (spec §2 item 7)

For each, look for the share ending on Electron within a few seconds, the native control
bar back to "Share your screen", and the native user still in voice with the right mute
state:

1. Disconnect from voice while live.
2. Move to another voice channel while live (the share stops; it does not follow).
3. Electron, as an admin: take STREAM away from @everyone (or the native user's role) in
   the channel's permissions while the native user is live.
4. Wayland: the portal's own "Stop sharing" (GNOME's top bar indicator).
5. Share a window, then close that window.

### 9. Encoder load (spec §2 item 9)

1. On a 4-core machine (or with the client pinned to 4 cores: `taskset -c 0-3 flaxative`),
   software encoding (Settings → Advanced → Media → "Screen share encoder controls" →
   "Configure" → "Encoder path": "Prefer software", or a machine without VAAPI), Screen
   share mode at 1080p30, share a screen playing a 1080p video.
2. Electron watching: "Copy stats JSON" every 30 s for 3 minutes. Look for: frame rate stays
   near 30 and the frame size stays 1080 high; the native machine's CPU in `top` (spikes §1.4
   has the reference figures).
3. The native client's own encoder statistics are not shown or logged yet (#288): until
   then, the viewer's numbers are the measure.
4. Linux with VAAPI (`vainfo` lists an H264 encode entrypoint): `--debug-info` lists the
   VAAPI encoder; with "Prefer hardware" and H264 selected (an all-H264-capable viewer set,
   e.g. Electron only), the native log's `voice: screen share encoder opened` line follows
   a hardware encoder choice and the CPU use drops against step 2.

### 10. Windows hardware encoding (#229)

The MediaFoundation H.264 encoder is on in Windows builds but has **never run on a Windows
machine**. Before its first use in a run, each GPU's encoder encodes 6 frames of a test pattern
and the result is checked and decoded in software; anything wrong and that encoder is not
used (the next GPU's, then software). This checklist is what tells us it works. Any Windows
10/11 PC with an NVIDIA, AMD or Intel GPU (two GPUs, e.g. a laptop, is the most useful).

1. Run `flaxative.exe --debug-info` (Command Prompt, in the install folder
   `%LocalAppData%\Flaxative\current`) and keep the whole output. Check: `hardware encoders:`
   lists H264; one `encoder gpu: … encoder mft` line per GPU with an encoder (`display` on the
   one your monitor is plugged into); `encoder order: mft (…) > … > software`. Note `log dir:`.
2. Start Flaxative, join a voice channel with someone watching (Electron or another native
   client). Settings → Advanced → Media → "Screen share encoder controls" → "Configure":
   "Encoder path" Automatic. Codec H.264 if the codec setting offers it (or Automatic with
   only native/Electron viewers that decode H.264).
3. Share a screen for one minute at 1080p30, then at 1080p60 or 1440p60 if offered.
4. The viewer: the picture is right (no garbage, no green blocks, moving content moves), and
   "Copy stats JSON" on the tile shows H264 at the expected size and frame rate.
5. Stop sharing, quit, and send back from the newest log file in the log dir every line with:
   - `voice: DXGI adapter found` and `voice: hardware H.264 encoder transform found` (what
     was found), `voice: screen share encoder order` (the order chosen);
   - `voice: hardware encoder self-test passed` or `… failed` (encoder, size, check that
     failed, timings);
   - `voice: MediaFoundation H.264 encoder opened` (transform name, vendor, hardware flag,
     output and input type it settled on);
   - `voice: screen share hardware encoder skipped` / `… given up` / `no hardware encoder
     left` (every fallback, with its reason);
   - `voice: screen share encoder implementation=…` (what really ran).
6. If a notice "Hardware encoder unavailable" appeared, say when. If the picture was wrong
   while the log says the self-test passed, that is the most important report: say what it
   looked like.
7. Escape hatch: "Encoder path" → "Prefer software", share again: the log has no
   `self-test`/`MediaFoundation` lines for that share, and `encoder implementation=` names
   OpenH264 or libvpx.
8. With the developer tools (optional, needs a GPU): `$env:FLUXER_HW_ENCODER_TESTS=1;
   cargo test -p flaxative-voice --features mf-encoder --test mf_encoder -- --ignored --nocapture`
   and record the results in spikes §6.

## Open questions (label `question`)

- #179 Screen share Q1: accept that native viewers cannot decode H264?
- #180 Screen share Q2: Windows hardware encoding required, or software baseline?
- #181 Screen share Q3: honour the instance's screen-share quality limits?
- #182 Screen share Q4: pop-out windows now or in sub-project 7?
- #183 Screen share Q5: capture devices (capture cards) as a stream source now or with Camera?
- #184 Screen share Q6: port the fork's desktop audio-capture code, or refactor the fork crates for reuse?
- #223 Screen share: the LiveKit SDK publishes stream audio as mono (no stereo publish option)
- #236 CI: PipeWire headers on Ubuntu 22.04 come from the upstream PPA — keep it?
- #120 Voice 13: interop tests have not been run against livekit-server

## Open follow-ups (label `follow-up`) for screen share

- #288 Screen share: show or log the encoder statistics (live checklist item 9)
- #246 Own stream tile: record `CaptureEvent::Stalled` in the store
- #243 Linux package: PipeWire and GLib are now load-time dependencies (AppRun, release container, README)
- #240 Preview privacy switch in Advanced → Media (after Screen share 13)
- #238 Wire the source picker's previews notice to the privacy switch
- #237 Hand the runtime's `FrameBus` to flaxative-ui and redraw on new frames
- #233 Stream settings menu: Linux "Audio sources" submenu
- #231 Rank H264 as software when Encoder path is Prefer software
- #229 Run the MediaFoundation H.264 encoder on Windows hardware
- #227 FakeRoom script matching the screenshare scenario (`--devserver screenshare` by hand)
- #225 Screen share 14: `list_applications` reach, recompute cost, sink loss, list thread leak
- #224 In-place bitrate/degradation changes need the RTP sender the SDK does not expose
- #204 Verify Windows capture on a real Windows 10/11 desktop
- #200 Run the Wayland portal capture tests by hand
- #193 Bundle the stream-start and stream-stop chimes in flaxative-audio (looks done on this
  base: `audio_rt.rs` maps both to bundled `flaxative_audio` chimes; Charles to confirm and close)
- #185 `UserPrivate.traits` is not modelled; limit resolution sees no traits

Voice and Foundation issues that also touch screen share: #93 (no `opengl32.dll` on the
Windows runner, so renderer tests are skipped there), #125 (`ParticipantJoined` timing, pulled
into Screen share 17), #126 (the SDK's own log records may carry the access token), #127
(Windows target-dir size), #129 (context menus, the stream menu builds on the general one).

## Known gaps

- **No video in the views of the running app** (#237): the runtime's `FrameBus` is not
  handed to `flaxative-ui`. Capture, encode, publication, op 4, previews, receive and decode all
  work and are tested; the views draw only in the screenshot tests. This is the first thing
  to land before the live checklist's items 3 and 5.
- **Encoder statistics are invisible** (#288): `VoiceEvent::EncoderStats` reaches the store
  and is dropped there; neither a view nor a log line shows the encoder's fps, bitrate or
  hardware flag, so item 9 is read from the viewer's side.
- **H264 is never decoded by native viewers** (#179): Electron sharers switch to VP9/VP8
  while a native client watches.
- **Stream audio is mono** (#223) and in-place bitrate/degradation changes are not applied
  (#224).
- **Windows**: capture (#204) and the MediaFoundation H.264 encoder (#229) have never run on
  a real Windows desktop; process loopback's minimum build is unchecked. The encoder is on
  in Windows builds since #229, behind a self-test before its first use (checklist item 10).
- **Never run against a real LiveKit server** (#120).
- **`--devserver screenshare` by hand** shows ada's stream without frames: the app's fake room
  does not follow the scenario's script yet (#227). The tests drive the fake room directly.
- **Deliberate divergences** (spec §14): no backup codec, no publication migration
  messages, single-layer shares without video size requests, omitted surfaces (capture
  devices tab, pop-out windows, stats JSON, screen-share privacy) each with a parity row.
