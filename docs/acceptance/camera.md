# Camera acceptance (sub-project 5)

The acceptance list of the Camera spec §2
(`docs/superpowers/specs/2026-11-19-fluxer-native-camera-design.md`): what the automated
suite covers, the checklist only Charles can run (one section for Linux, one for Windows),
the known gaps and the open issues. Written by Task 21 of
`docs/superpowers/plans/2026-11-19-camera.md` (issue #972).

Owner decisions of 2026-11-19 apply: the screen-share picker's "Devices" tab (capture cards
as a stream source, plan Task 19) is **not built** in this sub-project and stays with #183,
so this checklist has no capture-card item and nothing here closes #183. The capture trait
is kept general for it (any mode a device offers is listed and selectable, mirroring is a
display concern only, the frames do not know their consumer, a device is opened by id and a
second consumer is refused).

**Result: not accepted yet.** Everything an agent can check without a camera, a display or
an account is covered by tests against the fake camera, the fake room, fixtures and the
devserver, and is green locally. No real camera has ever been opened by this work (by rule:
no agent opens a camera, runs the probe or runs the client). The back ends' first real run
is Charles's, below; until he has run it the boxes stay unticked and the PR stays open.

## What was tested

- **By an agent, without credentials or devices:** `FLUXER_SCREENSHOT_TESTS=1 cargo xtask
  ci` (fmt, clippy, deny, core isolation, parity, tests, screenshot suite) on Linux, with
  `FLUXER_CAMERA_FORBID=1` set by `xtask` for every cargo step. Not set:
  `FLUXER_CAMERA_TESTS`, `FLUXER_CAPTURE_TESTS`, `FLUXER_LIVEKIT_TESTS`,
  `FLUXER_DESKTOP_TESTS`. Nothing was run against `fluxer.forked.io`, on Windows, or with a
  real camera, screen, microphone or sound card.
- **Windows:** compiled and linted by the Windows runner only (`cargo clippy -D warnings`
  and the tests, which reach Media Foundation only through `memory::MemoryIo`).

### The end-to-end test

`apps/flaxative/tests/camera_acceptance.rs::camera_session_end_to_end` runs the whole client
(runtime, store, camera runtime, capture runtime, gateway and REST over loopback) against the
in-process devserver playing `fixtures/scenarios/camera.toml`, with the fake camera (two
scripted cameras, "Integrated Camera" and "USB Camera", drawing the camera test pattern) in
place of a camera, `FakeRoom` in place of LiveKit, the virtual `NullHost` in place of the
sound card, the fake screen capture and a `FakeTray`. No device and no window. One session,
in order:

| Step | What is asserted |
| --- | --- |
| Login | ada's sidebar row has the camera icon (`voice_channel_participants(..).video`); the device list holds the fake's two cameras; `opened == 0`. |
| Outside a call | The camera button is disabled with "Waiting for connection..."; the shortcut and "Turn on camera" open nothing. |
| Join Hangout | Nothing opened; the button is "Turn on camera"; no op 4 says `self_video`. |
| ada's camera shown | Not subscribed before the call view shows it; `SetShown([ada])` subscribes it, her frames reach the bus under her track's key and her tile is `Video`. |
| "Disable video locally" and back | Unsubscribed at once (before the 2 s grace), tile `DisabledLocally`; enabled again: subscribed, tile `Video`. |
| Call view hidden | Still subscribed after 1 s, unsubscribed after the 2 s grace and not before; her frames leave the bus. |
| Preview | `open_now == 1` on the system default (the first camera), frames on `LocalCamera` (unmirrored on the bus), state `Previewing`, nothing published, no frame sent, no op 4 with `self_video`, status `selfVideo` false. |
| "Turn on camera" | The same capture (`opened` still 1); `Starting` shows as `selfVideo: true` in the status payload at once; while the room has not confirmed: no op 4 with `self_video`, no chime; once it does: the publication has the preset's codec (`params::codec`), encoding and layers (VP9/AV1: SVC `L3T3_KEY`, else simulcast), then an op 4 with `self_video: true` that still carries mute, deafen, stream and viewer keys, then the camera-on sound; frames reach the room; closing the modal keeps the capture. |
| Mirror off and on | The own tile follows ("Mirror camera"); every frame the room gets is unmirrored both ways (`pattern::is_mirrored == Some(false)`). |
| 480p | The capture runs at 640×360, 20 fps; `UpdateCameraEncoding` with the low preset; the same publication, not published again. |
| Another device | The capture restarts on "USB Camera" (`opened == 2`, `open_now == 1`), its frames reach the room, the same publication. |
| Screen share beside it | The share publishes; both publications and both frames on the bus. |
| Shortcut off | Capture closed, the camera off, unpublished, an op 4 with `self_video: false`, the camera-off sound; the share goes on with its publication untouched. |
| Shortcut on | Live again without the preview, on the chosen device; the share untouched. |
| Device lost | Capture closed, off, the toast "Your camera was disconnected.", unpublished. |
| Gaming (no STREAM) | The button is disabled with "You can't turn on your camera in this channel"; the shortcut opens nothing. |
| The cap | Back in Hangout the shortcut turns the camera on while the room is slow; meanwhile 25 others turn theirs on (`fill-hangout-cameras`); the op 4 that announces the camera is answered with the gateway's `VOICE_CAMERA_USER_LIMIT`: off, the cap toast, closed. Then the voice panel's tooltip is the cap string and the control bar's "Cameras are off above 25 participants" (27 participants); the shortcut opens nothing. |
| `Busy`, then `NotAllowed` | The fake scripted to refuse: the toast "Your camera is being used by another app. Close it and try again.", then the "Camera permission required" modal with the desktop body; each time `Off`, nothing open, nothing published. |
| Window hidden, camera on | The camera stays on; the tray's menu has "Turn off camera" and its tooltip ends with " - Camera on"; `indication(..)` is `Tray`; the tray row turns the camera off (closed), and the row and the suffix go. |
| Leave with the camera on | Closed, off. |
| STREAM taken away while live | `hangout-loses-stream`: closed, off, no message, unpublished, the button disabled for permission. |
| DM call | `ada-calls`, accept: the button is "Turn on camera" (no permission needed); the shortcut turns it on and an op 4 with `self_video: true` and no guild goes out. |
| Shutdown | With the camera on and a room that never confirms the publication: the shutdown does not wait for the room, and `open_now == 0` when it returns. |
| Log and `--record` | The run's whole log and every recorded file hold no run of the pattern's frame bytes (raw or as `Debug` prints them), no device id (`fake:integrated`, `fake:usb`; the log names the chosen one by its hash), and not the session token. |

Two places where the run differs from the plan's order, because the scenario's steps are one
way: the plan takes STREAM away right after the device loss and then goes back to Hangout to
fill it, but `hangout-loses-stream` cannot be undone and a channel without STREAM cannot be
filled with cameras, so STREAM is taken away after the leave instead; and the gateway's
`VOICE_CAMERA_USER_LIMIT` can only answer a camera the client did not know to be over the cap
(the client refuses the shortcut itself once it sees 25 others on camera), so the shortcut
goes first, the fill second, and the room confirms last.

### What else the suite covers

- **The CI switch:** `xtask/src/main.rs` sets `FLUXER_CAMERA_FORBID=1` for every cargo step
  of `ci` (its own test, `ci_sets_camera_forbid`, checks it); under it
  `camera_acceptance.rs::real_back_end_refuses_under_the_ci_switch` starts this OS's real
  back end (V4L2 on the Linux runner, Media Foundation on the Windows runner) and sees it
  refuse with `Unsupported("forbidden by FLUXER_CAMERA_FORBID")` before anything is opened;
  `flaxative-capture`'s `camera_v4l2.rs::forbidden_env_refuses_before_open` and
  `camera_mf.rs::forbidden_env_refuses_before_activation` prove the refusal comes before any
  open or activation on recorded devices. Without the switch the acceptance test skips, so
  it can never reach a camera.
- **Runtime** (`apps/flaxative/tests/camera_runtime.rs`): `open_now == 0` after every ending
  (turn off, toggle, leave, room lost, device lost, publish refused, preview closed, runtime
  dropped, shutdown with a stuck room); listing, hot-plug, joining and reconnecting open
  nothing; the stream-preview uploader never sees the camera; `--debug-info` names the back
  end and the cameras without ids.
- **Core** (`crates/flaxative-core/tests/camera_*.rs`): every rule of spec §6.1 and row of §11,
  the property test (the capture is never open while nothing uses it), the order of the
  endings (capture stopped before the gateway and the room are told), op 4's flags, the
  remote subscriptions with paused time, the limits table, the indication table (camera
  state × where the user is × window shown).
- **Capture** (`crates/flaxative-capture/tests/camera_*.rs`): the trait's contract on the fake;
  V4L2 on recorded mode lists and buffers and a temporary sysfs tree; Media Foundation on
  `MemoryIo` (COM objects released on every path).
- **UI**: screenshot goldens of the buttons, menu, preview, tiles (mirrored against
  unmirrored), layouts and the settings group (`CAMERA_SCREENS`, `docs/parity/camera.md`).

## Charles's checklist

Nothing below has been run. Every command opens a real camera only when Charles runs it.
Before starting, make sure `FLUXER_CAMERA_FORBID` is **not** set in the shell (the probe and
the real-device tests refuse to run under it).

### Linux

#### Probe

```text
cargo run -p flaxative-capture --example camera_probe -- list
cargo run -p flaxative-capture --example camera_probe -- modes 0
cargo run -p flaxative-capture --example camera_probe -- capture 0 5
```

- [ ] `list`: every video node with whether it counts as a camera, the cameras numbered
  from 0 by name, by-id links as short hashes (`#xxxxxxxx`), no path with a serial number.
  **The light stays off.**
- [ ] `modes 0`: the capabilities, then each format (YUYV, MJPEG, …) with its sizes and
  rates. The light may blink once and goes off when it returns.
- [ ] `capture 0 5`: the format the driver gave, the time to the first frame (well under
  2 s), the measured rate close to the mode's, few or no skipped frames, a mean brightness
  well above 16 in a lit room (uncompressed formats), and `closed` after a closing time well
  under a second. **The light goes off when it prints `closed`.** Nothing is written.
- [ ] Real-device test: `FLUXER_CAMERA_TESTS=1 cargo test -p flaxative-capture --test
  camera_real -- --ignored --nocapture`: the camera by name, a mode count,
  `started: WxH at N fps`, the first frame within a second or two, at least 20 frames in
  5 s, `stop took` well under a second, the second open succeeding; the light off when the
  summary prints.

#### Spec §2, on Linux

1. [ ] Settings → Voice & video lists the cameras by name **with the light off**;
   "Start camera test and configure effects" shows the picture, mirrored; closing it turns
   the light off within a second.
2. [ ] In a voice channel with an Electron client: the camera button opens "Camera
   preview"; "Turn on camera" shows the own tile (mirrored here, not mirrored on the
   Electron side); the Electron client sees the video; the sidebar shows the camera icon for
   both.
3. [ ] The Electron client turns its camera on: its tile shows video here; "Disable video
   locally" (the tile shows the slashed camera, the light of the network is quiet) and "Show
   non-video participants" behave as in the original.
4. [ ] Turning the camera off, leaving the call, closing the window to the tray and choosing
   "Quit", and pulling the camera's USB cable each turn the light off at once and clear the
   camera icon for the others. After the cable: the toast "Your camera was disconnected."
5. [ ] With the camera held by another program (`camera_probe capture 0 30` in a terminal):
   turning it on says "Your camera is being used by another app. Close it and try again."
   and leaves the client off.
6. [ ] A screen share and the camera together; the Electron client sees both; a Stream Dock
   plugin (or `curl` on the status API) reads `selfVideo: true`.
7. [ ] Bind "Toggle camera" in Settings → Shortcuts as a global shortcut: it turns the camera
   on (without the preview) and off while a game has the focus.

#### Only on real hardware (spec §14), on Linux

- [ ] Picture right way up, true colours, the asked rate: a **YUYV** camera and an **MJPEG**
  camera (the low preset, 640×360 at 20 fps; 720p30; 1080p30 with the entitlement).
- [ ] The light goes off within a second after: turn off, leave, closing the preview,
  close-to-tray then Quit, unplugging, and a crash (`kill -9` of the client: the kernel
  closes the descriptor).
- [ ] "Not allowed": as a user outside the `video` group (or with the node's mode changed to
  `0600 root`): the "Camera permission required" modal, the client off.
- [ ] Hot-plug: plugging a camera in and out updates the list within about 2 s (the re-list
  interval), with the light off.
- [ ] Mirroring as seen by Charles (the own tile and the preview mirrored) and by the other
  side (not mirrored).
- [ ] Interop both ways with Electron, web and Android clients.
- [ ] CPU use of software VP9 at 720p and at 1080p (with and without a screen share).
- [ ] `flaxative --debug-info` lists the cameras by name, with no path or serial.

From Camera 10's PR (#985, V4L2):

- [ ] With `camera_probe capture 0 20` in one terminal and the real-device test in another:
  the test's `start` fails with "the camera is in use by another program".
- [ ] Unplugging the camera during the 5 s real-device capture shows `Ended(DeviceLost)`;
  plugged back in, `camera_probe list` shows it again.

From Camera 1 (#953) and Camera 12 (#986): paste the probe's output into #953 (it settles
spec §19 Q4, which nodes count as cameras); the light comes on only for the preview or the
camera being on.

### Windows

The Media Foundation code has never run (no agent can run Windows code). With a camera, in
a Developer prompt:

#### Probe

```text
cargo run -p flaxative-capture --example camera_probe_win -- list
cargo run -p flaxative-capture --example camera_probe_win -- modes 0
cargo run -p flaxative-capture --example camera_probe_win -- capture 0 5
```

- [ ] `list`: the cameras by name and a short hash of each symbolic link; nothing
  activated, **the light stays off**.
- [ ] `modes 0`: the native media types (subtype, size, rate).
- [ ] `capture 0 5`: NV12 through the source reader: size, rate, time to the first frame,
  mean brightness; writes nothing; the light off at the end.
- [ ] Run the three of them in three situations and paste the output into #954: the camera
  free; held by the Camera app; Settings → Privacy & security → Camera → "Let desktop apps
  access your camera" off. The `FAILED at <step>: 0x… <name> -> <CameraError>` lines tell
  which `HRESULT` "in use" and the privacy switch really give, and at which step.
- [ ] Real-device test: `set FLUXER_CAMERA_TESTS=1` then `cargo test -p flaxative-capture
  --test camera_real_win -- --ignored --nocapture`.

#### Spec §2, on Windows

1. [ ] Settings → Voice & video lists the cameras with the light off; the camera test shows
   the picture, mirrored; closing it turns the light off within a second.
2. [ ] With an Electron client: the preview, "Turn on camera", the own tile mirrored here
   and not there, the Electron client sees the video, the camera icon for both.
3. [ ] The Electron client's camera shows here; "Disable video locally" and "Show non-video
   participants" as in the original.
4. [ ] Turning off, leaving, closing to the tray and "Quit", and unplugging each turn the
   light off at once and clear the icon for the others.
5. [ ] With the Camera app holding the camera: the "in use" message, the client off.
6. [ ] A screen share and the camera together; `selfVideo` read by a Stream Dock plugin.
7. [ ] The "Toggle camera" shortcut while a game has the focus.

#### Only on real hardware (spec §14), on Windows

- [ ] Picture right way up, true colours, the asked rate, any camera.
- [ ] The light off within a second of every ending, on Quit and after Task Manager's "End
  task".
- [ ] Interop both ways with Electron, web and Android clients; mirroring as seen from both
  sides; camera and screen share together.
- [ ] CPU use of software VP9 at 720p and 1080p (Windows encodes the camera in software,
  spec §16 D11; #996 is the hardware route).

From Camera 11's PR (#984, Media Foundation; this code has never run):

1. [ ] `list` does not turn the light on; the names are right.
2. [ ] A picture within 5 s, right way up and in true colours: an MJPEG-only webcam (does
   NV12 conversion work, or does the fallback decode run?) and a YUY2 one.
3. [ ] The light goes off within a second of `stop`; a covered or silent camera still stops
   promptly (the `Shutdown` from the stopping thread must unblock `ReadSample`).
4. [ ] The Windows Camera app holding the camera gives "in use" (`Busy`), at start or
   mid-stream.
5. [ ] Settings → Privacy → Camera off gives "not allowed" (`NotAllowed`), at activation or
   at the first read: the "Camera permission required" modal.
6. [ ] Unplugging during capture gives `Ended(DeviceLost)` and the light goes off; plugging
   in or unplugging a camera updates the list (`watch`).
7. [ ] Every mode of a device is listed (any size, aspect ratio and rate; this is what a
   capture card will need later, #183).
8. [ ] On an N edition without the Media Feature Pack: the camera button is disabled and its
   tooltip gives the reason.

From Camera 17's PR (#988): the Windows tray takes "Turn off camera" through
`TrayAction::ALL` (id `flaxative-tray-16`); close the window to the tray with the camera on:
the row is there and the tooltip ends with " - Camera on".

## Known gaps (spec §17, and found since)

- **No real camera was used**, by rule. Every statement about what cameras deliver comes
  from documentation and recorded buffers; the back ends' first real run is the checklist
  above.
- **Nothing for Windows has run**; the `HRESULT`s of "in use" and "not allowed" are from
  reading (#954 asks for the probe's output).
- **Simulcast and SVC** in the pinned Rust SDK, and a second video track beside the share,
  were exercised by Camera 3's spike against a local `livekit-server`, not in this suite (the
  fake room records what it is asked).
- **Software VP9 at 720p30** with three spatial layers may be heavy on old CPUs, more so
  with a software-encoded share; the fallback is VP8 simulcast (spec §19 Q2).
- **H264-only publishers** (Safari, some mobile browsers) cannot be decoded without NVDEC
  (#179); their tile ends as `Unavailable`.
- **V4L2 listing from sysfs** may show a node that cannot capture, or miss one (spec §19
  Q4; the probe output in #953 settles it). A chosen node that cannot capture says
  "not a video capture device".
- **Hot-plug on Linux** is a 2 s re-list of sysfs, not inotify.
- **`zune-jpeg`** on 1080p MJPEG and on cameras' malformed frames is unmeasured; a frame that
  does not decode is dropped and counted, never fatal.
- **A quality change while live** keeps the publication's bitrate and layers until the next
  publish (#997).
- **The settings' camera test** does not reuse the preview modal yet (#991).
- **Capture cards as a stream source** ("Devices" tab) are not built (#183, owner decision).
- **Channel switch**: that the original turns the camera off on a move was inferred from its
  connection reset, not traced; the native client turns it off.

## Open questions and follow-ups

Questions (label `question`): none is open for the camera; spec §19's questions were built
as recommended (the plan's owner decisions). #183 (capture cards as a stream source) stays
open for later.

Follow-ups (label `follow-up`, milestone Camera):

- #991 Settings camera test should reuse Camera 14's preview modal
- #993 Background blur and custom backgrounds (sub-project 7)
- #994 Pop out video and pop out user (sub-project 7)
- #995 PipeWire camera back end
- #996 Hardware H.264 encoding on Windows
- #997 A quality change while live keeps the old bitrate and layers until the next publish
- #998 Camera UI follow-ups from Camera 13 to 16
- #999 Device formats beyond YUYV, MJPEG and NV12

Related: #938 (the reserved global shortcuts; its camera part is built, the rest is not),
#916 (keep-awake while hidden: fixed, a hidden or minimised window releases it for cameras and
watched streams).
