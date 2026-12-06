# Fluxer Native — Capture card as a stream source (addendum to Camera and Screen share)

Date: 2026-11-20
Status: written by an orchestrator sub-agent for issue **#183** (scheduled by Charles on
2026-11-19 as the follow-up right after Camera). **Not yet reviewed by Charles.** Choices he
may want to overrule are in §12; none of them blocks the build.

This is an addendum. It does not repeat the Camera design
(`2026-11-19-fluxer-native-camera-design.md`, cited as *Cam §n*), the Screen share design
(`2026-11-11-fluxer-native-screenshare-design.md`, *SS §n*) or the audio devices design
(`2026-11-12-fluxer-native-audio-devices-design.md`, *AD §n*); it says what is added and what
differs. Camera spikes are *spikes §n* (`research/2026-11-19-camera-spikes.md`).

Inputs: issue #183 and its comment of 2026-11-19; the code on `origin/textchat` (348eb6b0d);
the original at `~/src/fluxer-soundboard` (branch `main`, ba98441b4, read-only). Path prefix
`app/` = `fluxer_app/src/features/voice/`. A fact marked *(unverified)* could not be confirmed
in a source or on a machine and is repeated in §11.

No capture device, camera or sound card was opened to write this document, and none may be
opened to build it (§8).

## 1. Goal

A Flaxative user streams console gameplay (a PS5 through an HDMI capture card) into a voice
channel: the card's picture is published as his **stream** (the screen-share track, not the
camera), the card's sound is the **stream's sound**, and watchers see and hear it as any
other stream, with their stream volume controls unchanged. Linux and Windows.

Non-goals: recording; a mode menu (resolution and rate are picked from the stream quality,
§4); application or system audio mixed into a device share (§10 D3); HDR; 4K publishing
(the original caps a device share at 1440p, §4); cards that deliver only formats the capture
cannot read (H.264, Bayer, 10-bit: *Cam §15*).

## 2. What the original does

The original has this feature; the native client clones it rather than inventing one.

| # | Item | Where |
|---|---|---|
| 1 | Picker tab "Devices": cameras and capture devices; a card has "Select" (preview, no stream yet), the footer button is "Stream" | `app/components/modals/ScreenSharePickerModal.tsx:196-212,430-436` |
| 2 | A device share is a third share context, `device`, next to `display` and `app` | `app/utils/ScreenShareOptions.ts:265` |
| 3 | In the `device` context the mode "Screen share" behaves as "Gaming", and the resolution "Source" as "1440p" (720p without the entitlement) | `ScreenShareOptions.ts:267-286` |
| 4 | Content hint `motion` reaches the encoder **only** for a device share ("Gaming", or the custom mode's setting); degradation preference is `balanced` for a device share, whatever the hint | `ScreenShareOptions.ts:333-341,381-397` |
| 5 | Sound: setting `shareDeviceAudio` (on by default); the audio input is the one chosen in "Audio device", else the microphone device if `screenShareDeviceAudioUsesMicrophone`, else **the audio input with the video device's `groupId`**, else none | `app/utils/ScreenShareStartFlow.ts:856-880`, `ScreenShareAudioSummary.ts:68-92` |
| 6 | The input is captured with `echoCancellation`, `noiseSuppression` and `autoGainControl` off, 2 channels, 48 kHz, and published as the stream's audio track | `app/engine/v2/VoiceEngineV2AppScreenShareLiveKitFlows.ts:382-387` |
| 7 | Stream settings menu, device context: the audio switch is labelled "Capture device audio"; submenu "Audio device" with "Device audio only" (subtext "Silent when the capture device has no audio input of its own") and then every audio input by name | `app/components/StreamSettingsMenuContent.tsx:139,812,850-915` |
| 8 | Footer summary of the sound: "Device audio ({deviceLabel})", "Device audio only", "No audio from this device", "Microphone ({deviceLabel})", "Audio muted" | `ScreenShareAudioSummary.ts:43-60,133-143`, `ScreenSharePickerModal.tsx:251` |

The original has no local monitoring, no "no signal" message and no HDCP note; those are
native additions (§10).

## 3. Where the source appears

- **X11 and Windows (in-app picker):** a third tab **"Devices"** after "Applications" and
  "Entire screen" (row 1). It lists the video devices of `voice.camera`'s device list — the
  same enumeration the camera uses (`CameraCapturer::list`, which opens nothing), without
  the synthetic "Default" entry. Cards show the device name and a placeholder icon; no
  device is opened to draw the list.
- **Selecting** a card ("Select") opens that device for a live preview in the card
  (`VideoKey::DevicePreview`, appended) and shows the footer's **"Stream"** button and the
  sound summary (§5). Selecting another card, switching tab, or closing the picker closes
  the device before anything else happens. The preview has no sound. Going live keeps the
  preview's capture when the mode is the same, else reopens once (*Cam §16 D1*).
- **Wayland** (the picker is the portal's, so `OpenScreenSharePicker` never shows the
  modal): a row **"Share a capture device…"** in the screen-share menu (not sharing) and in
  the active-share menu (after "Change stream") opens the same modal showing only the
  Devices content (*Cam §16 D13*). The owner's Linux desktop is expected to be this case.
- **Empty list:** the original's device empty state (copied from
  `screen_share_picker_modal/useDeviceEmptyStateCopy.ts` by the task).
- **The same device as the camera.** Blocked, both ways, because the OS gives a device to one
  consumer (V4L2 `EBUSY`, Media Foundation's sharing violation). The core knows both uses,
  so it never lets the back end's `Busy` reach the user with the wrong sentence:
  - the device that is on (or in preview) as the camera is listed **disabled** in the
    Devices tab with the subtitle "In use as your camera";
  - turning the camera on with the device that is being streamed fails at once with "This
    device is being streamed. Stop the stream to use it as your camera." (the camera's
    error line, *Cam §11*).
  A different device may be the camera while a card is streamed. `Busy` from another
  program keeps the camera's existing sentence with "device" for "camera".
- **Listing rules** are the camera's (*Cam §7.2*): names only, sysfs or activation objects,
  refreshed on hot-plug and when the tab opens. A node that turns out not to capture is
  reported when selected ("Camera error" wording of *Cam §11* with "device").

Core: `SourceKind::Device`, `SourceChoice::Device(DeviceId)` and
`UserAction::OpenDevicePicker { switch }` are appended; the go-live machine (SS §6.3) is
otherwise unchanged — a device share is `Starting` → `Live` → `Stopping` like any other,
and "Change stream" switches between a screen, a window and a device.

## 4. Mode, quality and encoding

### 4.1 Quality: the stream's, in the device context

The stream quality settings apply, not the camera presets (#183). `stream::params` gains
the original's third context (rows 3, 4), today explicitly left out
(`params.rs:5-6`, "the device context is not offered"):

- mode "Screen share" → treated as "Gaming"; resolution "Source" → "1440p";
- so the defaults give a **1440p box at 60 FPS** with the entitlement
  (`feature_higher_video_quality`, #181) and 720p30 without, and the custom mode gives
  what it says (e.g. 1080p60);
- a source smaller than the box is sent at its own size and takes the bitrate of the rung
  it reaches (`fit_to_preset`, unchanged): a 1080p60 feed under the default is sent
  **1080p60**.

### 4.2 Picking the device's mode

Capture cards offer, typically, 1080p60 and 4K30 (often 4K60) in MJPEG, plus NV12 or YUY2
on USB 3. The camera's rule (`format::choose`: the smallest mode that *covers* the target,
else the *largest*) is wrong for a stream: for the default 1440p60 box it picks 4K60 MJPEG
and scales down, or 4K30 when the card has no 4K60 — never 1080p60. A stream gets its own
pure rule, `format::choose_for_stream(modes, box, fps)`:

1. Keep the usable modes whose rate reaches the stream's frame rate; if none does, those
   with the highest rate (**rate before size**: a game feed at 30 is worse than a smaller
   one at 60).
2. Of those, the **largest that fits inside the box** (16:9 preferred); if every one is
   larger than the box, the smallest (it is scaled down to fit, never cropped).
3. Ties: an uncompressed layout (NV12, YUY2, UYVY, I420) before MJPEG; then the lowest
   rate that still reaches the target (fewer frames to drop).

The runtime asks the device for its modes (`CameraCapturer::modes`, which opens it without
streaming — allowed here, the person selected it), applies the rule, and starts the capture
with a `CameraTarget` equal to the chosen mode (the back ends already honour "a target equal
to a mode selects that mode", `camera/mod.rs`), or with the box when the chosen mode is
larger than it. **No back-end change** on either OS is needed for this.

**No matching mode:**

| The card offers | What is captured and sent |
|---|---|
| nothing at the stream's rate (a 1080p30-only card under a 60 FPS setting) | its fastest mode; the stream runs at the device's rate, the bitrate is computed for that rate (`CaptureEvent::DeviceMode { width, height, fps }`, appended), and the picker's summary shows the real rate |
| only modes larger than the box (4K-only under 720p) | the smallest, scaled into the box |
| only modes smaller than the box | the largest; sent at its own size (§4.1) |
| no usable mode (H.264-only, 10-bit) | the share does not start: "This device has no video format Flaxative can read." (new string) |

The chosen mode is logged (layout, size, rate); nothing else about the device is.

### 4.3 What decoding costs

- **MJPEG on Linux** is decoded on the capture thread by `zune-jpeg`. Measured for Camera
  (*spikes §4*, 1080p, one core of a Ryzen 9 9950X under load): 2.8 ms for a clean frame,
  **5.1 ms typical, 7.7 ms heavy**. At 60 FPS that is 17–46 % of one core (about 31 %
  typical) and inside the 16.7 ms a frame allows. A game picture is "heavy" more often than
  a webcam's; a slower CPU by 2× leaves no margin in the heavy case. So: uncompressed wins
  ties (rule 3), and the capture thread counts frames it drops for lateness; if the owner's
  check (§9) shows drops, the follow-up is the FFmpeg decoder *Cam §7.4* already describes.
- **4K MJPEG** would cost about four times that (11–30 ms *(extrapolated, unmeasured)*):
  over budget at 60. The rule never picks 4K while a mode inside the box reaches the rate,
  and the box is at most 1440p (§4.1).
- **YUY2 / NV12 at 1080p60** needs USB 3 (about 250 / 190 MB/s); their conversion to I420
  is a copy-sized pass *(cost at 1080p60 unmeasured)*.
- **Windows:** Media Foundation's source reader decodes MJPEG itself and delivers NV12
  (*Cam §4*); its cost at 1080p60 is unmeasured and is the owner's check.

### 4.4 Encoder tuning: motion, not text

What the code does today (`fluxer-voice/src/rtc.rs:789,1243`,
`fluxer-core/src/voice/stream/params.rs:316-345`): every share is published from a
`NativeVideoSource` created with `is_screencast: true`, the content hint reaches the
encoder only as the degradation preference, and "Gaming" on a screen sets no hint and
`MaintainFramerate`. That is right for screens (the original does the same: `motion` is
dropped unless the context is `device`, row 4). A game feed from a card must not get the
screencast treatment *(libwebrtc's screencast mode switches the software encoders to
screen-content tuning and changes rate control; unverified beyond spikes §3.4, which found
that libvpx encodes no SVC layer for a screencast source)*. For a device share:

- `EncodeParams` gains `motion: bool` (the one reshape of this sub-project, made by Task 1,
  which fixes its constructors). True for a device share in "Gaming" or with the custom
  hint "Motion" or "Auto"; false with the custom hints "Text" and "Detail" (the user asked
  for sharpness: a slideshow fed through a card).
- `fluxer-voice` publishes a `motion` share from a source that is **not** a screencast;
  track source, track name and stream name stay the share's (`screen_share`), so every
  client still shows it as a stream.
- Degradation: `Degradation::Balanced` (appended) for a device share (row 4), mapped to the
  SDK's balanced preference if the pinned SDK has one *(unverified)*, else
  `MaintainFramerate`.
- Scalability stays the share's (`L1T3`); no simulcast.
- The Windows hardware path (`rtc/pre_encoded.rs`, Media Foundation H.264) takes I420
  frames and is unaffected by the flag; "Encoder path" and "Encoding GPU" apply as for any
  share. The existing rule "H.264 without a hardware encoder is held to 720p30" applies.
- **Cost risk:** software VP9 at 1080p30 already takes about 75 % of a core for a share
  (*spikes §3*); 1080p60 is unmeasured. Task 4 measures 1080p60 on the test pattern per
  codec; a hardware encoder (VAAPI / NVENC on Linux, Media Foundation on Windows) is the
  expected path for 1080p60.

## 5. Sound

The card's sound arrives as a **USB audio input device**, not as an application's output,
so the stream-audio capturers (PipeWire routing, WASAPI process loopback: SS §9) do not
apply. A device share's sound is a captured input device instead.

### 5.1 Which input (pairing)

Setting "Audio device" (row 7), stored as `screen_share_audio_device_id`:

- **"Device audio only"** (default): the audio input that belongs to the same physical
  device as the video device, found automatically; **if there is none, no sound** — never
  the microphone, never the system's default input. The summary then reads "No audio from
  this device" (row 8).
- or one input chosen from the list of audio inputs (the list the microphone setting uses);
  the summary reads "Microphone ({deviceLabel})" as the original's. A stored input that is
  gone falls back to "Device audio only".

Automatic pairing (`fluxer_capture::camera::pair`, pure where it can be; it opens nothing):

| | Rule | Fallback |
|---|---|---|
| Linux (PipeWire) | udev names both halves of a USB device from the same string: the video id is `/dev/v4l/by-id/usb-<vendor>_<model>[_<serial>]-video-index0` (*spikes §1.4*) and the input's id is `pipewire:alsa_input.usb-<vendor>_<model>[_<serial>]-<nn>.<profile>` (*AD §3.1*); the input whose node name starts with `alsa_input.usb-<same string>-` is the pair *(the node naming is WirePlumber's convention; unverified on a capture card)* | sysfs: the USB device above `/sys/class/video4linux/video<N>/device` equals the one above `/sys/class/sound/card<M>/device` (also what the ALSA-only host uses, with `sysdefault:CARD=<id>`) |
| Windows | the video device's and the audio endpoint's `ContainerId` are equal (`DEVPKEY_Device_ContainerId`) *(from documentation; agents cannot run it)* | the endpoint whose friendly name contains the video device's name ("Digital Audio Interface (USB Video)") |

Two inputs matching one device: the first in list order. PCIe cards and HDMI-to-CSI bridges
have no USB parent and usually no pair: the user picks the input. The pairs are computed
when either device list changes and reach the core as `CaptureEvent::DevicePairs`
(appended); the core never sees an OS path beyond the ids it already has.

The switch "Capture device audio" (row 7; the stored `share_device_audio`, already in
`VideoSettings`, default on) turns the sound off altogether; "Share stream audio" while
live mutes the published track as today.

### 5.2 Capture

- A **second capture stream** of the audio engine, the "line input"
  (`fluxer-audio`): opened on the chosen input through the existing `AudioHost`, converted
  by the existing `Capture` to **48 kHz stereo** 10 ms frames (a mono input is doubled),
  and handed out raw. It never passes the `CaptureChain`: **no noise suppression, no gate,
  no automatic gain, no echo cancellation**, no input volume, no voice-activity logic.
- The frames go to `VoiceHandle::push_screen_audio`, i.e. the existing
  `screen_share_audio` track (stereo, 128 kbit/s, RED on, DTX off: `rtc.rs:1405`). **They
  are never mixed into the microphone track**, and the microphone's stream, device, mute,
  push-to-talk and processing are untouched. Muting the microphone does not mute the game.
- Opened only while a device share is live with sound on; closed before the share's
  unpublish completes, on device loss and on shutdown.
- If the input cannot be opened or is lost while live, the stream **continues without
  sound** with a toast ("The stream's audio device was disconnected." / "Could not open
  the stream's audio device."), unlike a window share's audio failure, which ends the share
  (SS §9): here the picture is the point.
- The input may also be the user's microphone device (they chose it in "Audio device"):
  two shared-mode streams on one device, which PipeWire and WASAPI allow.

### 5.3 Lip-sync

Picture and sound leave the card together and reach the client by two paths: video through
the UVC buffers, MJPEG decode and the encoder; audio through the sound server's period, the
engine's ring and 10 ms framing. Both tracks carry the stream name `screen_share`, so a
receiver plays them against each other by capture time. Expected skew is a few tens of
milliseconds, sound early *(estimated; unmeasured)* — inside what is tolerable (sound up
to about 45 ms early or 125 ms late). **Built: no compensation.** The engine's line input
takes a fixed delay parameter (0 ms) so that a later setting costs one line. The owner's
check (§9) uses a clap or a menu sound; if it is visibly off, the follow-up is an "Audio
delay" setting (0–300 ms), listed in §12 Q4.

### 5.4 Hearing it locally (monitoring)

Default **off**: gameplay through a capture card is normally watched on the HDMI
pass-through or a TV, where the sound already is; playing it again from the PC doubles it
(late, by the capture path), and if the PC's speakers are what the microphone hears, the
game goes into the microphone track as an echo for everybody. A switch **"Listen to this
device"** in the "Audio device" submenu turns it on: the line input is then also a source
of the playback mixer (`SourceId::LineMonitor`, appended, routed as a *sound* by
`fluxer_audio::output_route`), so it plays on the **"Sounds and streams output device"**
(#1000) when one is set, else with everything else. It is the user's own source: the
volume and mute controls of watched streams do not touch it, deafening does not silence
it, and it stops with the share. The
submenu's subtext warns: "Use headphones, or your microphone will pick it up."

## 6. No signal, unplugged, HDCP

The client cannot tell why a card shows nothing; it can only say that no picture comes.

| Situation | What the card does | What the user sees | State |
|---|---|---|---|
| **HDCP-protected source** (a PS5 with HDCP on, a streaming box) | black frames, or none | a black stream, or the "no picture" notice below. The Devices tab carries the standing hint: "Game consoles: turn off HDCP in the console's settings, or the picture stays black." | live |
| No signal (console off, cable out) | its own "no signal" picture, black, or no frames *(card-dependent)* | no frame for 3 s (`CameraOutput::Stalled`): notice on the own stream tile and in the picker preview — "No picture from this device. Check that the source is on and that HDCP is off." The share **stays live** (the console may be starting) and resumes by itself | live |
| Video device unplugged | `Ended(DeviceLost)` | the share ends as any share whose source closed (SS §6.3), with its toast | idle; both devices closed |
| Audio input unplugged | — | §5.2: the stream goes on silent, toast | live |
| Device busy / not allowed / not a capture node | start fails | the camera's sentences (*Cam §11*) with "device"; §3 for "in use as your camera" | idle |

A black picture is not detected (§12 Q5): that would be a statistic of the picture, which
§8 keeps out of everything but the screen.

## 7. Windows and Linux

| | Linux | Windows 10/11 |
|---|---|---|
| Video capture | V4L2 back end of Camera 10, unchanged | Media Foundation back end of Camera 11, unchanged |
| MJPEG decode | the client (`zune-jpeg`), §4.3 | the source reader (NV12 out) |
| Where the Devices list shows | X11: third tab. **Wayland: menu row + modal** | third tab |
| Audio input | PipeWire source through `cpal` (ALSA fallback) | WASAPI shared-mode capture through `cpal` |
| Pairing | udev string, sysfs fallback (§5.1) | `ContainerId`, name fallback (§5.1) |
| Encoder for 1080p60 | VAAPI / NVENC where built, else software | Media Foundation H.264 (pre-encoded path), else software |
| What agents can run | everything but real devices | compiled and linted only (*Cam §4*) |
| Card-specific | the driver may list one node per input; UVC cards behave as cameras | vendor drivers (Elgato 4K, AVerMedia) may expose more than one video source; listed as the system names them |

## 8. Privacy and safety

The Camera rules (*Cam §13*) carry over; a capture device is a camera to the OS and may
*be* a webcam (the tab lists those too).

1. **Opened only on request:** by "Select" in the Devices tab (preview) and by "Stream".
   Listing and pairing open nothing. The audio input is opened only by a live device share
   with sound on.
2. **Released at once:** on deselect, tab switch, picker close, stream stop, loss, every
   failure, leaving the call, shutdown, and in `Drop` — video and audio.
3. **Indication:** a device open for a stream is a live stream (the control bar's share
   button, the own stream tile, the voice panel); a preview exists only inside the open
   picker.
4. **No frame and no sample is written anywhere:** not to disk, a log, `--record`,
   `--debug-info`, a crash report or a test artefact. A device share *is* a stream, so the
   stream-preview uploader sends its thumbnails like any share's and obeys "Disable stream
   previews" (*Cam §13.4*).
5. **Device names only in logs:** names, the chosen mode, counts, timings; ids as the short
   hash (`camera::id_hash`); for the audio input its name.
6. **CI and agents never open a real device:** `FLUXER_CAMERA_FORBID=1` under
   `cargo xtask ci` refuses every real video start (the share's capturer is a
   `CameraCapturer`); tests use `FakeCamera` with capture-card modes and the virtual
   `NullHost` as the sound card. No agent runs the client, the probe or anything gated by
   `FLUXER_CAMERA_TESTS` / `FLUXER_CAPTURE_TESTS`.

## 9. Testing

| Layer | How (all headless) |
|---|---|
| Capture, pure | `choose_for_stream` tables over capture-card mode lists transcribed from vendor documentation (1080p60 MJPEG only; 1080p60 NV12 + 4K30 MJPEG; 4K60; 1080p30 only; 4K only; nothing usable); the "target equal to the chosen mode selects it" property against `format::choose`; `pair` on id strings and on temporary sysfs trees; the Windows name fallback |
| Audio | line input on `NullHost`: stereo 48 kHz 10 ms frames, a mono device doubled, the chain's processors never run (a tone below the gate threshold arrives unchanged), device loss, the monitor source routed to the sounds output and absent when off |
| Core | reducer tests: the device context's quality mapping and `motion` / `Balanced`; go-live with a device through the same machine; both "same device as camera" rules; pairing → chosen input → summary strings; audio failure keeps the share; `Stalled` sets the notice and `Resumed` clears it; the property "no state where a device is open and nothing uses it" extended to the share |
| Voice | `FakeRoom` records `motion`; behind `FLUXER_LIVEKIT_TESTS=1` on the local `livekit-server --dev` (`tests/livekit_interop.rs`): a non-screencast share at 1080p60 is received as a `screen_share` track per codec, with its measured rate and encoder cost |
| UI | picker model tests and screenshot goldens on lavapipe: Devices tab (list, selected with preview pattern, empty, device in use as camera, no-picture notice), the Wayland modal, the "Audio device" submenu, the footer summaries |
| Runtime | `apps/fluxer/tests/device_share_runtime.rs` with `FakeCamera` (card modes), `NullHost` and `FakeRoom`: the chosen mode per quality; frames reach the bus and the room only while live; sound reaches `push_screen_audio` and **never** the microphone path; `open_now == 0` and the line input closed after every ending; no frame or sample bytes in the log or the recording |
| Interop | new cases in `apps/fluxer/tests/voice_livekit.rs` (`FLUXER_LIVEKIT_TESTS=1`, the file `cargo xtask ci` runs against the local server on the Linux runner): fake card + `NullHost` playing 440 Hz left / 880 Hz right → a second session receives the stream's video and a **stereo** `screen_share_audio` track with the two tones on their own channels |
| Whole app | devserver scenario `capture-card` in-process (the acceptance task) |

**Only the owner, with his card, can check** (`docs/acceptance/capture-card.md`): the card
lists by name without being opened; the pairing finds its audio input (the probe's `pair`
output, names only); a 1080p60 picture arrives and the chosen mode is the expected one;
CPU use of decode and encode at 1080p60; sound in stereo, unprocessed, **in sync** with the
picture as a watcher hears it; the microphone track carries no game sound; monitoring on
and off, and on the "Sounds and streams output device"; HDCP on (black / notice) and off
(PS5: Settings → System → HDMI → Enable HDCP, off); unplugging the card and its sound while
live; the camera and the card at once (different devices) and the same-device refusal; an
Electron, a web and an Android watcher; everything again on Windows.

## 10. Deviations from the original (deliberate)

- **D1 — Monitoring** ("Listen to this device") is a native addition, off by default.
- **D2 — "No picture" notice and the HDCP hint** are native additions (two new strings).
- **D3 — No application or system audio with a device share.** The original lets its Linux
  "specific sources" routing replace the device audio (`ScreenShareStartFlow.ts:842-855`);
  here a device share's sound is the device's or none. Later, if wanted.
- **D4 — No `screenShareDeviceAudioUsesMicrophone` switch**: picking the microphone's device
  in "Audio device" does the same.
- **D5 — A lost or unopenable audio input does not end the stream.**
- **D6 — "In use as your camera"** is decided by the core before a device is touched; the
  original lets the browser fail.
- **D7 — The Devices list on Wayland is a menu row** (*Cam §16 D13*).
- **D8 — No camera-permission state in the tab** (the original's "Camera access is needed
  for device previews"): a desktop permission flow that Linux and Windows desktops do not
  have; `NotAllowed` is reported when a device is selected.

## 11. Risks and what could not be verified

- **No capture card, camera or sound card was used**, by rule. Mode lists are from vendor
  documentation; the back ends have never streamed 60 FPS or a card's MJPEG on a real
  device.
- **Pairing strings** (§5.1): WirePlumber's node naming and udev's by-id naming agree on
  ordinary USB devices; not confirmed on a capture card, on a card without a serial, or
  with two identical cards. Windows `ContainerId` is from documentation only.
- **libwebrtc's treatment of a non-screencast source published as a screen share**, the
  SDK's balanced degradation preference, and software encoder cost at 1080p60 are
  unmeasured; Task 4 measures on the pattern and reports before the UI tasks depend on it.
- **MJPEG at 1080p60** fits on the build machine's CPU (§4.3); slower machines and real
  game frames are unmeasured. Media Foundation's decode cost likewise.
- **Lip-sync** (§5.3) is an estimate.
- **The entitlement:** 1080p60 needs `feature_higher_video_quality` as for any share (#181);
  without it the stream is 720p30. Whether the owner's instance grants it to him was not
  checked (no contact with the live server).
- **What a card sends without signal or under HDCP** differs per card.
- **Cards with vendor drivers on Windows** and multi-input cards were not considered beyond
  "listed as the system names them".
- **`CameraCapturer::modes` opens the device** a first time before `start` opens it again;
  some cards take a second to re-enumerate *(unverified)* — the start timeout is the
  share's 30 s.

## 12. Open questions for the owner (non-blocking; the recommended answer is what the plan builds)

- **Q1 — Local monitoring default.** Recommended: **off**, with the "Listen to this device"
  switch (§5.4). Alternative: on by default (useful only if your card has no HDMI
  pass-through and you play from the PC's picture).
- **Q2 — Default sound when the card has no audio input the client can pair.** Recommended:
  **none** ("No audio from this device"), you pick one under "Audio device". Alternative:
  fall back to the system's default input (risks publishing your microphone as game sound).
- **Q3 — Default quality for a device share.** Recommended: the original's — your stream
  mode, with "Screen share" treated as "Gaming": a 1440p box at 60 FPS, so a 1080p60 feed is
  sent 1080p60. Alternative: a separate stored quality for device shares.
- **Q4 — Audio delay setting.** Recommended: **not built**; you check sync with your card
  first. Alternative: build "Audio delay" (0–300 ms) now.
- **Q5 — Black-picture detection for the HDCP case.** Recommended: **no** — a standing hint
  in the Devices tab and the "no picture" notice when frames stop; a black picture is
  visible in your own tile. Alternative: detect a black picture in memory and show the
  notice then too.
- **Q6 — Wording of the new strings** (§3, §4.2, §5, §6): "In use as your camera"; "This
  device is being streamed. Stop the stream to use it as your camera."; "Listen to this
  device" / "Use headphones, or your microphone will pick it up."; "No picture from this
  device. Check that the source is on and that HDCP is off."; "Game consoles: turn off HDCP
  in the console's settings, or the picture stays black."; "The stream's audio device was
  disconnected."; "This device has no video format Flaxative can read." Recommended: as
  written.
- **Q7 — Webcams in the Devices tab.** Recommended: listed, as the original lists them (a
  second camera as a stream is a use). Alternative: hide the device selected as your camera
  instead of showing it disabled.
- **Q8 — Your hardware runs.** Recommended: once Task 2 is merged you run
  `camera_probe list`, `modes <n>` and `pair` on Linux and on Windows (names and modes
  only, nothing written) and paste the output into #183; then
  `docs/acceptance/capture-card.md` at the end.
