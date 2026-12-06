# Capture card acceptance (Capture card sub-project, #183)

The acceptance of the Capture card spec
(`docs/superpowers/specs/2026-11-20-fluxer-native-capture-card-design.md`, an addendum to the
Camera and Screen share specs): what the automated suite covers, the "Charles must check"
lists the tasks left, the known gaps, and **the owner checklist** only Charles can run with
his card, one section for Linux and one for Windows. Written by Task 9 of
`docs/superpowers/plans/2026-11-20-capture-card.md` (issue #1018).

Owner decisions of 2026-11-19 apply: streaming console gameplay through a capture card
(#183) is built right after the Camera sub-project, with the card's audio as the stream's
sound, and every open question of spec §12 is built as its recommended answer (monitoring
off by default with "Listen to this device"; no sound rather than the microphone when the
card has no paired input; the stream's own quality with "Screen share" treated as "Gaming";
no audio delay setting; no black-picture detection; the new strings as written; webcams
listed in the Devices tab, the camera's own disabled).

**Result: not accepted yet.** Everything an agent can check without a capture card, a
camera, a sound card, a display or an account is covered by tests against the fake camera,
the virtual sound card, the fake room, fixtures, the devserver and a local LiveKit server,
and is green locally. No real device has ever been opened by this work (by rule: no agent
opens a camera, a capture card, a microphone or a sound card, runs the probe or runs the
client). The first real run is Charles's, below; until he has run it no box is ticked, the
PR of Task 9 stays open and #183 stays open.

## What was tested

- **By an agent, without credentials or devices:** `FLUXER_SCREENSHOT_TESTS=1 cargo xtask
  ci` (fmt, clippy, deny, core isolation, parity, tests, screenshot suite) on Linux, with
  `FLUXER_CAMERA_FORBID=1` set by `xtask` for every cargo step. Capture card 4 and 7 also ran
  it with `FLUXER_LIVEKIT_TESTS=1` against a local `livekit-server --dev` (as CI's Linux job
  does). Not set: `FLUXER_CAMERA_TESTS`, `FLUXER_CAPTURE_TESTS`, `FLUXER_DESKTOP_TESTS`.
  Nothing was run against `fluxer.forked.io`, on Windows, or with a real camera, card,
  screen, microphone or sound card.
- **Windows:** compiled and linted by the Windows runner only (`cargo clippy -D warnings`
  and the tests, which reach Media Foundation and the configuration manager only through
  `memory::MemoryIo` and `pair::MemoryContainers`).

### The end-to-end test

`apps/flaxative/tests/capture_card_acceptance.rs::capture_card_session_end_to_end` runs the
whole client (runtime, store, capture runtime with its device capturer, audio runtime with
the line input, camera runtime, gateway and REST over loopback) against the in-process
devserver playing `fixtures/scenarios/capture-card.toml`. The fake camera stands for the
scenario's two video devices ("USB Video", a USB 3 card: NV12 up to 1080p60, MJPEG up to
4K60; "Integrated Camera", a webcam) on one control, so a device open as the camera is busy
to the share as a real one is; the virtual `NullHost` stands for its two inputs (the card's
"Digital Audio Interface (USB Video)", stereo, 440 Hz left and 880 Hz right at half scale;
a "USB Microphone"); `FakeRoom` stands for LiveKit; the fake screen capture and a `FakeTray`
complete it. No device, no window. Like the camera's, it runs only under
`FLUXER_CAMERA_FORBID=1` (it skips without it). One session, in order (about 12 s):

| Step | What is asserted |
| --- | --- |
| Login | Both devices listed; the store's pairs are exactly (card, its input): not the microphone, nothing for the webcam; the rig's devices are the scenario's (ids, names, mode lists, inputs); `opened == 0`, no input opened. |
| Join Hangout | Connected; the microphone reaches the room; nothing opened. |
| The Devices list | The picker open and the cameras listed again: "USB Video" and "Integrated Camera", neither "In use as your camera" (`device::devices`); still `opened == 0`. |
| "Select" | The card opens once (`open_now == 1`) for the preview, whose frames go to `DevicePreview` only; the footer's summary is "Device audio (Digital Audio Interface (USB Video))" (`device::audio_summary`); nothing published or sent; no sound input opened for a preview. |
| "Stream" | The preview's capture is kept (`opened` unchanged); without the entitlement the stream is 720p30, and the card's 720p NV12 mode is chosen with the target 1280×720 at 30 (not 4K scaled down); the store's `DeviceMode` says 1280×720 at 30; the room's publication is a `motion` share with its sound track; frames reach the room and the own tile, the preview's key is gone; the line input opens on the card's input; the share's sound is stereo with 440 Hz on the left and 880 Hz on the right (Goertzel per channel, each side under 1 % of the other's tone) at its own level (peak 14 000–18 500 for a half-scale tone: no gain, no gate). hedy watches (`hedy-watches-charlie`): the own stream's viewers are exactly hedy. |
| Another "Audio device", and back | "USB Microphone" chosen: the line input moves to it, the summary reads "Microphone (USB Microphone)", the card's input closes and its tones leave the share, which goes on; "Device audio only" again: back on the card's input, its tones on their sides. |
| "Listen to this device" | Off (the default): the card is not played locally; on: the loudspeaker plays it in stereo, a tone per side; off again: silent; the watchers' sound unchanged throughout. |
| No picture | The fake card stops delivering: the "no picture" notice (`device::no_picture`), the share stays live and the card open; frames again: the notice goes and frames reach the room. |
| "Change stream" to a screen, and back | The switch picker lists the screens; `screen:0` streamed: the card closed, its sound closed (`LineInput::Closed`), the share still published. The Devices picker (switching), "Select" the card, change to it: the card streamed again with its sound. |
| The card as the camera while it streams | The camera's device set to the card and the camera toggled on: refused with the toast "This device is being streamed. Stop the stream to use it as your camera.", nothing opened, the share untouched. |
| The webcam as the camera beside it | Both devices open (`open_now == 2`), the camera published, the share untouched. Choosing the card for the camera while it is on: the camera goes off with the same sentence, the card stays streamed, one device open. The webcam on again. |
| The webcam in the Devices list while it is the camera | Listed with `in_use_as_camera` ("In use as your camera"); "Select" on it opens nothing and previews nothing; closing the switch picker leaves the card's share as it was. |
| The card's sound unplugged, and back | The toast "The stream's audio device was disconnected.", the share live and silent (`LineInput::Closed`), the picture going on; plugged back: the line input opens again by itself and the tones are heard. Over the whole session the microphone's track carried neither tone, and its mute state is as it was. |
| The card unplugged | The share ends (`Idle`) and is unpublished, the card and its sound are closed, the own tile's frames leave the bus, the card leaves the list; the webcam stays on. |
| Quit | The tray's "Quit", then the shutdown the window does: `open_now == 0`, no line input open. |
| Log and `--record` | The run's whole log and every recorded file hold no run of the stream's frame bytes and no run of the card's samples (raw, or as `Debug` prints them), no video device id (the log names the chosen device by its hash), and not the session token; the log has "screen share: capture device mode chosen" and "stream sound: line input opened". |

### What else the suite covers

- **Core** (`crates/flaxative-core/tests/stream_device.rs`, `stream_params.rs`,
  `stream_golive.rs`; Capture card 1): the device context's quality mapping, `motion` and
  `Balanced`, go-live with a device through the same machine, both same-device rules,
  pairing → chosen input → summary strings, audio failure keeps the share, `Stalled` /
  `Resumed`, and the property test `no_device_or_line_input_is_open_with_no_use`.
- **Capture** (`crates/flaxative-capture/tests/camera_stream_modes.rs`, `camera/pair.rs`;
  Capture card 2): `choose_for_stream` over the transcribed card mode lists and its
  agreement with `format::choose`; pairing on udev strings, temporary sysfs trees, in-memory
  container ids and names; `listing_and_pairing_open_nothing`.
- **Audio** (`crates/flaxative-audio/tests/line_input.rs`; Capture card 3): 48 kHz stereo 10 ms
  frames, a mono input doubled, other rates resampled, a tone below the gate threshold
  unchanged, the microphone bit for bit unaffected, the monitor routed to the sounds output
  and absent when off, loss, close, no allocation in the callbacks.
- **Voice** (`crates/flaxative-voice`, Capture card 4): a `motion` share from a non-screencast
  source; `livekit_interop.rs` (`FLUXER_LIVEKIT_TESTS=1`): a 1080p60 motion share received as
  a `screen_share` track per codec, measured against a screencast share (spikes doc,
  "Motion shares").
- **Runtime** (`apps/flaxative/tests/device_share_runtime.rs`, Capture card 5 and 7): the mode
  per quality (1080p60 from a 1080p60 + 4K30 card with the entitlement, 720p30 without, a
  30-only card's rate), frames only while live, the preview's own key, `open_now == 0` and
  the line input closed after every ending, stereo sound and never the microphone, the
  sound's loss, the device's loss, `Busy` both ways, pairing on list changes opening nothing,
  no bytes in the log or the recording, the shutdown, the Wayland row before any share.
- **Interop** (`apps/flaxative/tests/voice_livekit.rs`, `FLUXER_LIVEKIT_TESTS=1`, Capture card
  7): the real runtime with the fake card streams to a second native session on a local
  `livekit-server`: the picture at the captured size, a stereo `screen_share_audio` track
  with a tone per channel, none in the microphone's track; the motion flag in the room;
  stopping unpublishes both and releases the devices.
- **UI** (`crates/flaxative-ui/tests/screenshare_picker.rs`, Capture card 6): the Devices tab,
  "Select" and "Stream", the disabled camera device, the Wayland rows, the "Audio device"
  submenu, the summaries; goldens `picker_devices`, `picker_devices_selected`,
  `picker_devices_empty`, `picker_devices_in_use_as_camera`, `picker_devices_no_picture`,
  `picker_devices_only_modal`, `stream_menu_audio_device`, `stream_tile_no_picture` (in
  `SCREENSHARE_SCREENS` since Task 9, with their reference images in `docs/screenshots/`).
- **Parity** (`docs/parity/screenshare.md`, "Capture devices" and its platform matrix;
  `docs/parity/camera.md` row 51; `docs/parity/settings.toml`; Capture card 8).

## What the tasks left for Charles

Collected from the PRs of Capture card 2 to 7 (#1034, #1033, #1039, #1040, #1041, #1046);
each is also an item of the checklist below.

- **Capture card 2 (#1034, the mode rule, pairing, the probe):** on Linux,
  `camera_probe pair` with the card plugged in, then with `--inputs` made from `pw-dump`:
  the card's line names its `alsa_input.usb-…` input (the udev key line may carry the
  card's serial number: remove it before pasting). On Windows, the same `pair`: the card's
  audio endpoint by container id (or by name for "USB Video" cards); an integrated webcam
  pairs with nothing. The Windows container code (`pair::win::SystemContainers`) has never
  run.
- **Capture card 3 (#1033, the line input):** no platform code; the sound checks below.
- **Capture card 4 (#1039, motion share):** on Windows, the software republish
  (`screen_to_software`, `mf-encoder`) creates its source with the motion flag; compiled
  only. The log line `voice: screen share published` carries `motion`, and a change of the
  sender's quality limitation is logged (`voice: screen share quality limitation`): useful
  for item 4.
- **Capture card 5 (#1040, the runtime):** on Windows a second Media Foundation capturer is
  made for the share and pairing goes through the configuration manager: compiled and
  linted only. With the card, the log line `screen share: capture device mode chosen` shows
  1080 at 60 under the default quality (with the entitlement), and
  `stream sound: line input opened` names the card's input.
- **Capture card 6 (#1041, the UI):** no Electron side-by-side was made (agents do not run
  the client); the goldens are the native side. The new strings may still be reworded.
- **Capture card 7 (#1046, interop):** nothing needs the hardware.

## The owner checklist

Nothing below has been run. Every command opens a real device only when Charles runs it.
Before starting, make sure `FLUXER_CAMERA_FORBID` is **not** set in the shell (the probe's
`modes` and `capture` refuse to run under it). The probe writes nothing and prints no
picture: names, modes, counts and timings only. **Paste into #183:** the output of the probe
commands of section 2 (remove serial numbers first), the two log lines of item 4, the
`flaxative --debug-info` line `share device:`, and a line per item saying what you
saw; then tick the boxes in this file (or say which to tick).

The client's log is `flaxative.<date>.log` in its log directory (and stderr when started
from a terminal); `FLUXER_LOG=info` is the default and shows every line named here.

### Linux

1. **Prerequisites**
   - [ ] The card on a **USB 3** port (a blue or SS port; `lsusb -t` shows `5000M` for it).
   - [ ] The console's **HDCP off** (PS5: Settings → System → HDMI → Enable HDCP, off).
   - [ ] Your account has the higher stream quality (`feature_higher_video_quality`), else
     expect 720p30 everywhere below instead of 1080p60 (spec §11, "The entitlement").
2. **The probe** (from the repository, card plugged in, console on):

   ```text
   cargo run -p flaxative-capture --example camera_probe -- list
   cargo run -p flaxative-capture --example camera_probe -- modes <n>
   pw-dump | jq -r '.[] | select(.info.props["media.class"] == "Audio/Source") | "pipewire:\(.info.props["node.name"])\t\(.info.props["node.description"])"' > /tmp/inputs.tsv
   cargo run -p flaxative-capture --example camera_probe -- pair --inputs /tmp/inputs.tsv
   cargo run -p flaxative-capture --example camera_probe -- pair
   ```

   (`<n>` is the card's number in `list`'s camera list.)
   - [ ] `list` shows the card by name (and its other nodes as not cameras), the by-id link
     as a short hash; **nothing lights up** on the card.
   - [ ] `modes <n>`: the card's formats with sizes and rates (expect NV12 or YUYV and
     MJPEG, 1080p at 60 among them). Paste it: it tells which mode the stream will choose.
   - [ ] `pair --inputs …` names the card's audio input on the card's line
     (`alsa_input.usb-…`); `pair` alone prints the udev key and the ALSA card on the same
     USB device. Nothing opened.
3. **The Devices list** (in a voice channel; Wayland: the screen-share menu's "Share a
   capture device…", available from the start of the session; X11: the picker's third tab
   "Devices")
   - [ ] The card is listed by name, with the HDCP hint; listing lit nothing.
   - [ ] "Select" shows the console's picture in the card; leaving the tab or closing the
     picker turns the card's light (if any) off.
   - [ ] The footer says "Device audio (<the card's input name>)".
4. **"Stream" with the default quality**
   - [ ] The log's `screen share: capture device mode chosen` says 1920×1080 at 60 (with the
     entitlement; 1280×720 for 30 without), and `voice: screen share published` says
     `motion=true`. Paste both.
   - [ ] A watcher sees smooth motion (a game in motion, not a menu).
   - [ ] Note the client's CPU use while streaming (`top -H -p $(pgrep -n flaxative)`: the
     capture/decode thread and the encoder threads), and the encoder path in the stream's
     statistics.
5. **Sound**
   - [ ] A watcher hears the game in **stereo** (a left/right test in a game, or the
     console's audio settings), not thin and not gated in quiet scenes.
   - [ ] With your microphone muted the game is still heard.
   - [ ] With "Capture device audio" off (stream settings menu) the stream is silent; on
     again: heard.
   - [ ] Your microphone track carries no game sound: the watcher mutes your stream
     (its volume slider at 0) and hears only you.
6. **Sync**
   - [ ] A watcher (or a second client of yours) checks a sharp sound against its picture:
     a menu click, or a clap in front of a camera fed through the card. Note the direction
     if it is off (sound early or late) and roughly by how much (spec §5.3; an "Audio
     delay" setting is the follow-up, §12 Q4).
7. **Monitoring**
   - [ ] "Listen to this device" (stream settings → "Audio device") on: you hear the game on
     the "Sounds and streams output device" (or with everything else when none is set);
     off: silence.
   - [ ] With speakers and the microphone open, note the echo the subtext warns about
     ("Use headphones, or your microphone will pick it up.").
8. **HDCP**
   - [ ] HDCP on: a black picture or the notice "No picture from this device. Check that the
     source is on and that HDCP is off." (on your stream tile and in the picker's preview);
     the stream stays live.
   - [ ] HDCP off again: the picture returns without restarting the stream.
9. **Console off / HDMI out while live**
   - [ ] The notice after about 3 s; the stream stays live.
   - [ ] Console on / cable back: the stream resumes by itself.
10. **Unplugging the card's USB while live**
    - [ ] The stream ends (as any share whose source closed); nothing stays open: the
      card's light (if any) goes off, the log says `screen share: capture device closed`,
      and only the microphone's recording stream is left in
      `pactl list short source-outputs`.
    - [ ] Only the card's sound (if your card has a separate audio cable or a USB audio
      dongle): the toast "The stream's audio device was disconnected.", the picture goes
      on; plugged back, the sound comes back by itself.
11. **Camera and card together**
    - [ ] Your webcam on as the camera while the card streams: both work, the watcher sees
      both.
    - [ ] The card chosen as the camera while it streams: "This device is being streamed.
      Stop the stream to use it as your camera." and the camera stays off.
    - [ ] The webcam in the Devices list while it is your camera: disabled, "In use as your
      camera".
12. **Other clients**
    - [ ] An Electron, a web and an Android watcher see and hear the stream; their stream
      volume slider works.

### Windows

The Media Foundation capture of a card, the WASAPI line input and the container-id pairing
have never run (no agent can run Windows code). In a Developer prompt, card plugged in,
console on:

1. **Prerequisites:** as on Linux (USB 3 port, HDCP off, the entitlement).
2. **The probe**

   ```text
   cargo run -p flaxative-capture --example camera_probe_win -- list
   cargo run -p flaxative-capture --example camera_probe_win -- modes <n>
   cargo run -p flaxative-capture --example camera_probe -- pair
   ```

   - [ ] `camera_probe_win list`: the card by its friendly name and a short hash of its
     link; nothing activated, **nothing lights up**.
   - [ ] `camera_probe_win modes <n>`: the card's native media types (subtype, size, rate);
     paste it. Vendor drivers (Elgato 4K, AVerMedia) may list more than one source: paste
     all of them.
   - [ ] `camera_probe pair`: each camera's container id (without an inputs file the probe
     prints the video half only); paste it. The pairing itself shows in item 3: the footer
     says "Device audio (<the card's endpoint>)", found by container id or else by the name
     ("Digital Audio Interface (USB Video)" for a "USB Video" card); an integrated webcam
     pairs with nothing ("No audio from this device").
3. **Items 3 to 12 of the Linux list**, on Windows:
   - [ ] 3 The Devices tab (the third tab of the picker).
   - [ ] 4 "Stream": the chosen mode and `motion=true` from the log; **note the encoder path
     used** (the stream's statistics: Media Foundation H.264 or software) and the CPU use.
   - [ ] 5 Sound in stereo, unaffected by the microphone's mute, silent with "Capture device
     audio" off, absent from the microphone track.
   - [ ] 6 Sync.
   - [ ] 7 Monitoring on and off.
   - [ ] 8 HDCP on and off.
   - [ ] 9 Console off and on while live.
   - [ ] 10 Unplugging while live: the stream ends, nothing stays open.
   - [ ] 11 Camera and card together, and the two refusals.
   - [ ] 12 Electron, web and Android watchers.

## Known gaps

- **No capture card, camera or sound card was used**, by rule. The card mode lists come from
  vendor documentation; the back ends have never streamed 60 FPS or a card's MJPEG on a real
  device; MJPEG decode at 1080p60 (in the client on Linux, in the source reader on Windows)
  is unmeasured on game frames.
- **Pairing** relies on WirePlumber's and udev's naming agreeing on a capture card (not
  confirmed), and on Windows on `ContainerId` from documentation only; two identical cards
  pair with the first input in list order. A card without a pair is silent until an input
  is chosen in "Audio device" (§12 Q2).
- **The unplugged card ends the stream without a toast of its own**: it ends as any share
  whose source closed (`EndReason::SourceClosed`), and the store has no message for that
  (the plan's "source-closed message"); the stream simply stops. A toast would be a
  follow-up if wanted.
- **The device's mode is reported at the stream's rate**: `DeviceMode` carries the capture
  target (a 60 fps mode paced to a 30 fps stream says 30), not the mode's own rate; the
  log line `screen share: capture device mode chosen` has both.
- **Lip-sync** is an estimate (spec §5.3); no compensation is built (§12 Q4).
- **A black picture** (HDCP on some cards) is not detected (§12 Q5); only a picture that
  stops shows the notice.
- **The entitlement**: 1080p60 needs `feature_higher_video_quality`; whether the instance
  grants it to Charles was not checked.
- **libwebrtc's balanced degradation and a non-screencast source** were measured on the
  test pattern against a local server (Capture card 4), not on game frames or over the
  internet.
- **Cards with vendor drivers on Windows** and multi-input cards were not considered beyond
  "listed as the system names them".
- **In tests the virtual sound card names an input by its id**, so the test log names the
  line input by its id; a real host gives the device's name, which is what the log carries.

## Open questions and follow-ups

Questions: none open for this sub-project; spec §12's were built as recommended (owner
decision of 2026-11-19). #183 is closed by Task 9's PR once Charles has run the checklist
above.

Related: #246 (the own stream tile and `CaptureEvent::Stalled`, for screen shares), #880
(screen capture at 60 fps at large sizes), #999 (camera device formats beyond YUYV, MJPEG
and NV12, which a card may also need).
