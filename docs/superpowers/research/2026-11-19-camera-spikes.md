# Camera spikes

Findings of the spike tasks of the camera plan (`docs/superpowers/plans/2026-11-19-camera.md`),
one section per spike task, cited by the plan and later tasks as *spikes §n*. Each section says
what was read or measured, on what, and what later tasks should build on.

By rule (Camera plan, Global Constraints) no agent opens a camera: nothing below comes from
streaming a real device. Facts about devices come from documentation and kernel sources, and
from sysfs, which can be read without opening anything. What only a camera can answer is
handed to Charles as probe commands (§1.6).

## 1. Camera capture on Linux (Camera 1, #953)

**Choice: V4L2 through the `v4l` crate 0.14.0, feature `v4l2` only** (plain `libc` ioctls, not
`libv4l`), with the usage rules of §1.3. It passes the four tests of the plan's decision rule.
The rule did not ask about panics, and the crate panics on some device answers; §1.3 lists
those calls and what Camera 10 does instead. The fallback (direct ioctls over `rustix`) is not
needed. PipeWire was not considered further: spec §19 Q1 recommends V4L2 and Charles has not
answered otherwise.

Crate sources read at the versions `cargo` resolves today, from the local registry
(`~/.cargo/registry/src/index.crates.io-*/`): `v4l` 0.14.0, `v4l2-sys-mit` 0.3.0, `nokhwa`
0.10.11, `nokhwa-bindings-linux` 0.1.4. Kernel sources were read from `torvalds/linux` master
on 2026-11-19, not from the running kernel: `drivers/media/usb/uvc/uvc_v4l2.c`,
`drivers/media/v4l2-core/v4l2-dev.c`, `drivers/media/common/videobuf2/videobuf2-v4l2.c`,
`Documentation/userspace-api/media/v4l/func-open.rst`. The header is the system's
`/usr/include/linux/videodev2.h`.

### 1.1 The decision rule, test by test

| Test | `v4l` 0.14.0 | Evidence |
|---|---|---|
| `cargo deny` green | **pass** | `cargo deny check`: `advisories ok, bans ok, licenses ok, sources ok`. New in `Cargo.lock`: `v4l` 0.14.0, `v4l2-sys-mit` 0.3.0 (MIT), and the build-time-only `bindgen` 0.65.1, `home`, `lazycell`, `peeking_take_while`, `which` 4.4.2. Duplicates are warnings only (`multiple-versions = "warn"`): `bindgen` 0.65 next to 0.72, `bitflags` 1 (already in the tree) next to 2. |
| Builds on the Linux runner with the packages already there | **pass here; the runner confirms it** | `v4l2-sys-mit`'s `build.rs` runs bindgen over `wrapper.h` (`#include <linux/videodev2.h>`): it needs libclang, which the runner installs for `pipewire`, and the kernel headers, which `libc6-dev` brings on Ubuntu 22.04. Built and linted here (`cargo clippy -p fluxer-capture --all-targets`) and in `cargo xtask ci`. It is a Linux-only dependency: the Windows runner never builds it. |
| Mode enumeration (pixel format, frame size, frame interval) | **pass** | `video/macros.rs:84` `enum_formats` (`VIDIOC_ENUM_FMT`), `:47` `enum_framesizes` (`VIDIOC_ENUM_FRAMESIZES`), `:3` `enum_frameintervals` (`VIDIOC_ENUM_FRAMEINTERVALS`); both discrete and stepwise answers are kept (`framesize.rs:24`, `frameinterval.rs:25`). `video/capture/mod.rs:40` `set_params` (`VIDIOC_S_PARM`, the frame interval). |
| Memory-mapped streaming | **pass** | `io/mmap/arena.rs:53` `allocate` (`VIDIOC_REQBUFS`, `VIDIOC_QUERYBUF`, `mmap`), `io/mmap/stream.rs:113` `start` (`VIDIOC_STREAMON`), `:160` `dequeue` (`poll` with the stream's timeout, then `VIDIOC_DQBUF`), `:190` `next`. |
| The raw `errno` of `open` and `STREAMON` | **pass** | `v4l2/api.rs:116` `open` and `:201` `ioctl` return `io::Error::last_os_error()`, so `raw_os_error()` is the kernel's `errno` for `open` and for every ioctl, `STREAMON` included (`Stream::start`, or the first `next`). |
| Dropping the stream and the device closes the descriptor synchronously | **pass** | `device.rs:421`: `Handle`'s `Drop` calls `close(fd)` at once. The `Device` and the `Stream` share the handle through an `Arc` (`stream.rs:57`), so the descriptor closes when the later of the two is dropped, in that `drop`. Before that the stream's `Drop` sends `VIDIOC_STREAMOFF` (`stream.rs:92`) and the arena's unmaps the buffers and frees them with `VIDIOC_REQBUFS(0)` (`arena.rs:121`). Closing the descriptor alone would release the camera anyway: the owner's close runs `vb2_fop_release` → `vb2_queue_release` (`videobuf2-v4l2.c`), which stops streaming and frees the buffers. |

### 1.2 The other candidates

- **Direct ioctls over `rustix`** (the fallback): not needed. It would have meant hand-written
  `v4l2_capability`, `v4l2_fmtdesc`, `v4l2_frmsizeenum`, `v4l2_frmivalenum`, `v4l2_format`,
  `v4l2_streamparm`, `v4l2_requestbuffers` and `v4l2_buffer` (with its unions and `timeval`),
  checked against `videodev2.h` sizes in a test. `v4l` gives the same structures generated
  from the header itself (`v4l::v4l_sys`) and the ioctl numbers (`v4l::v4l2::vidioc`), which
  §1.3 uses where the crate's own wrappers fall short.
- **`nokhwa`** 0.10.11: its Linux back end is `nokhwa-bindings-linux` 0.1.4, which is built on
  `v4l` 0.14 itself (`Cargo.toml:47`), so it carries every hazard of §1.3 plus its own
  threading and format model and `image`, `flume`, `paste`. Its listing
  (`nokhwa-bindings-linux` `src/lib.rs:101-118`) is `v4l::context::enum_devices()`: a
  `read_dir("/dev")` of `video*` names with the name from sysfs, so it **opens no device**
  (spec §7.1 had this as unverified), but it lists every node, metadata nodes included, and
  `Node::index` panics on a node name without digits (`context.rs:72-84`). Its errors are
  strings (`OpenDeviceError(index, format!("V4L2 Error: {}", why))`, `lib.rs:177`): no
  "busy" / "not allowed" distinction. Not chosen.
- **PipeWire camera nodes**: not chosen (spec §19 Q1, §7.1: the camera is released seconds late,
  CI has no daemon).

### 1.3 How Camera 10 uses `v4l` (the calls to avoid)

`v4l` turns some kernel answers into panics. A camera is device data, and like server data it
must never panic the client:

| Call | Panics when | Instead |
|---|---|---|
| `Device::query_caps` (`capability.rs:83-93`) | `driver`, `card` or `bus_info` is not UTF-8: the UVC driver copies the USB product string into a 32-byte field, so a non-ASCII name can be cut inside a character | `VIDIOC_QUERYCAP` through `v4l::v4l2::ioctl` into a `v4l::v4l_sys::v4l2_capability`, strings read with `String::from_utf8_lossy` up to the first NUL (the probe's `query_caps`) |
| `Capture::format`, `Capture::set_format` (`format/mod.rs:129-135`) | the driver reports a field order, colour space, quantization or transfer function the crate does not know: `colorspace.rs:62-74` lacks `V4L2_COLORSPACE_BT878` (4, `videodev2.h:221`), and any value a later kernel adds | `VIDIOC_G_FMT` / `VIDIOC_S_FMT` through the raw ioctl with a `v4l2_format` whose `type_` is `V4L2_BUF_TYPE_VIDEO_CAPTURE`, reading `fmt.pix` (the probe's `get_format` / `set_format`) |
| `Capture::enum_formats` (`format/description.rs:63`) | a driver-written format description is not UTF-8 (the V4L2 core fills it for known formats, a driver may override it) | `VIDIOC_ENUM_FMT` through the raw ioctl, until `EINVAL` |
| `FrameSizeEnum::to_discrete` (`framesize.rs:30`) | a stepwise size with step 0 (`step_by(0)`); a continuous range expands to millions of sizes | keep the stepwise range and let `camera::format` pick inside it |
| `Drop` of `MmapStream` and its arena (`stream.rs:92-108`, `arena.rs:121-140`), `Drop` of the handle (`device.rs:423`) | `VIDIOC_STREAMOFF`, `munmap` or `VIDIOC_REQBUFS(0)` fails with anything but `ENODEV`; `close` fails | call `Stream::stop` before dropping (the drop's second `STREAMOFF` on a stopped queue returns 0), and run the session body under `catch_unwind` on the capture thread so that such a panic becomes `Error` then `Ended`. Unwinding still drops the `Arc<Handle>` and closes the descriptor; release builds unwind (`[profile.release]` sets no `panic`) |
| `MmapStream::set_timeout` (`stream.rs:74`) | a timeout over `i32::MAX` milliseconds | timeouts of seconds only |
| `v4l::context` | (see `nokhwa` above) | `camera::v4l2_sysfs` |

Safe as they are: `Device::with_path` (opens `O_RDWR | O_NONBLOCK`, `device.rs:63`),
`enum_framesizes`, `enum_frameintervals`, `params` / `set_params`, `MmapStream::with_buffers`,
`Stream::start` / `stop`, `CaptureStream::next`. Note for `next`: it returns the whole mapped
buffer; the frame is the first `Metadata::bytesused` bytes (a must for MJPEG). The probe
(`examples/camera_probe.rs`) follows these rules and is the template.

### 1.4 Listing without opening (spec §7.2, §19 Q4)

`camera::v4l2_sysfs::list(root) -> Vec<(name, node, by_id)>` reads `sys/class/video4linux`
and lists the `video<N>` entries whose `index` attribute is 0 (or missing), with the cleaned
`name` attribute, the node `dev/video<N>` and the `dev/v4l/by-id` link that points at it. It
reads directory entries, attribute files and links; it opens nothing under `dev/`. Tested on
temporary trees: a UVC camera's two nodes and a v4l2loopback node give two cameras (the
camera's capture node, the loopback), a `v4l-subdev` entry is ignored, a missing directory is
an empty list, by-id links to other nodes or dangling ones are ignored.

- **Metadata nodes.** Since Linux 4.16 the UVC driver registers a second node per camera, a
  metadata capture node (`uvc_metadata.c`, device capability `V4L2_CAP_META_CAPTURE`). sysfs
  shows it with the same `name` and `index` 1; its by-id link ends in `-video-index1`. sysfs
  does not carry the capabilities, so the index is the only test that needs no `open`.
  Observed on this machine by reading sysfs only (no device opened): one USB webcam
  (`uvcvideo`), `video0` index 0 and `video1` index 1, same name, by-id links `…-video-index0`
  and `…-video-index1`. That matches the rule; Charles's `camera_probe list` and `modes` output
  (§1.6) is what settles Q4.
- **Other node types.** `v4l-subdev<N>`, `vbi<N>`, `radio<N>`, `swradio<N>` and `v4l-touch<N>`
  share the class directory and are never listed.
- **Known gaps** (stay as Q4's risk): a laptop whose camera goes through an image processing
  unit (Intel IPU6) shows many `video<N>` nodes with index 0 ("Intel IPU6 ISYS Capture N")
  that deliver raw sensor data only usable through libcamera; they are listed and fail when
  chosen. A v4l2loopback device (OBS's virtual camera) is listed, as browsers list it. A
  capture card's node is listed like a camera (index 0), which suits the owner decision to
  keep capture cards easy to add.
- **Ids.** udev's `by-id` links exist for USB devices with a serial (`usb-<vendor>_<product>_<serial>-video-index0`);
  they survive re-plugging, so they are the `CameraDevice::id` where present, and the node path
  where not (a loopback, a built-in camera without a serial). The serial must not reach a log
  (spec §13.5): log a short hash, as the probe prints.
- **Names.** `clean_name` trims whitespace, removes NULs and control characters, and reduces
  the UVC driver's `"<product>: <product truncated>"` form (seen as `Integrated Camera:
  Integrated C`) to the product. An empty name stays empty; Camera 6's `names::clean` replaces
  it with "Camera" (row 13).
- **Hot-plug** (Camera 10): the nodes come and go under `/dev` and `/sys/class/video4linux`;
  watching `/dev` (inotify) or re-listing every 2 s, as the plan says.

### 1.5 V4L2 facts Camera 10 relies on

| Situation | Where it shows | `errno` → `CameraError` |
|---|---|---|
| **Not allowed** | `open` (`func-open.rst`: "EACCES: The caller has no permission to access the device"). The nodes are `root:video` mode 0660 with a logind ACL for the user of the active seat; a user outside both gets `EACCES`. An LSM may answer `EPERM`. | `EACCES`, `EPERM` → `NotAllowed` |
| **Busy** | The UVC driver never refuses a second `open` (`uvc_v4l2_open` only allocates a handle). The first file handle that allocates buffers owns the queue; any other handle then gets `EBUSY` from `VIDIOC_REQBUFS`, `VIDIOC_CREATE_BUFS`, `VIDIOC_STREAMON`, `VIDIOC_STREAMOFF`, `VIDIOC_QBUF`, `VIDIOC_DQBUF` (`vb2_queue_is_busy`, `videobuf2-v4l2.c`), from `VIDIOC_S_FMT` while the queue has buffers (`uvc_ioctl_s_fmt`: `vb2_is_busy`) and from `VIDIOC_S_PARM` while it streams (`uvc_ioctl_s_parm`). `open` itself answers `EBUSY` only on drivers that allow one open (`func-open.rst`). So "busy" usually arrives at `S_FMT`, `S_PARM` or `REQBUFS`, not at `open`. | `EBUSY` at any step before the first frame → `Busy`, the descriptor closed before `start` returns |
| **Gone** (unplugged) | Once the node is unregistered: every ioctl returns `ENODEV` (`v4l2_ioctl`), `poll` returns `EPOLLERR \| EPOLLHUP \| EPOLLPRI` (`v4l2_poll`), `read` returns `ENODEV`, a new `open` returns `ENODEV` (`v4l2_open`). After udev removes the node, `open` returns `ENOENT`. `v4l`'s `dequeue` polls, sees the error bits, and its `DQBUF` returns `ENODEV`. | `ENODEV` mid-stream → `Ended(DeviceLost)`; `ENOENT` / `ENODEV` at `open` → `NotFound` |
| **Releasing** | `close` of the owner's descriptor stops streaming and frees the buffers (`uvc_v4l2_release` → `vb2_fop_release` → `vb2_queue_release`). | — |
| Not a capture node | `VIDIOC_QUERYCAP`'s `device_caps` (when `V4L2_CAP_DEVICE_CAPS` is set in `capabilities`) lacks `V4L2_CAP_VIDEO_CAPTURE`; a metadata node has `V4L2_CAP_META_CAPTURE`. Multi-planar-only devices (`V4L2_CAP_VIDEO_CAPTURE_MPLANE`, IPU6, many ARM boards) need the `_MPLANE` buffer type, which this back end does not do. | → `Backend("not a video capture device")`, reported when chosen (Q4) |

These are read from the sources and documents listed at the top of §1, not observed on a
device; the probe's output (§1.6) confirms them on Charles's camera.

### 1.6 What Charles runs (spec §19 Q10)

On the Linux machine, with the camera plugged in (nothing else needs to be closed):

```text
cargo run -p fluxer-capture --example camera_probe -- list
cargo run -p fluxer-capture --example camera_probe -- modes 0
cargo run -p fluxer-capture --example camera_probe -- capture 0
```

Expected: `list` prints each `video<N>` node with its index, the metadata node marked
`skipped`, and the camera once under `cameras:`, without its light coming on. `modes 0` prints
the driver (`uvcvideo`), device caps with `VIDEO_CAPTURE` and `STREAMING` but not
`META_CAPTURE`, and the formats (typically YUYV and MJPG) with sizes and rates; the light stays
off. `capture 0` turns the light on for about five seconds, prints the format, a time to first
frame under a second or two, a rate near the asked one, a mean brightness well above 16 in a lit
room, and the light goes off when it prints `closed`. Optional, for Camera 10's `Busy` row:
`capture 0 20` in one terminal and `capture 0` in another while the first runs (the second
should print `EBUSY` at `VIDIOC_G_FMT / VIDIOC_S_FMT` only if a format was asked, else at
`VIDIOC_REQBUFS`).

The request is a comment on #953; Camera 10 does not wait for the answer.

## 2. Camera capture on Windows: Media Foundation (Camera 2, #954)

### Question

Can the Media Foundation source reader give NV12 frames from any camera, list cameras
without activating them, and report "in use", "not allowed" and "unplugged" distinctly, and
does that code compile and lint on the Windows runner?

### Choice

**The Media Foundation source reader with NV12 output**, as the plan's decision rule
prefers: `MFEnumDeviceSources` to list, `IMFActivate::ActivateObject` to open,
`MFCreateSourceReaderFromMediaSource` with `MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING`
= 1, the native mode picked with `camera::format::choose` (Camera 6) and set with
`IMFSourceReader::SetCurrentMediaType`, then an output type of `MFMediaType_Video` /
`MFVideoFormat_NV12`, and synchronous `ReadSample` on the back end's own thread, which
initialises COM (`COINIT_MULTITHREADED`) and Media Foundation (`MFStartup(MF_VERSION,
MFSTARTUP_NOSOCKET)`). `windows` 0.62 (already in the tree) with the one new feature
`Win32_Media_MediaFoundation`; no new crate. `nokhwa` is not needed: the `windows`-crate
route compiles and lints clean (below).

**With a documented fallback for Camera 11:** the NV12 path for an MJPEG camera is
documented in two halves (the reader loads a decoder for compressed sources; the video
processor converts the decoder's YUV output to NV12), not as one sentence. If
`SetCurrentMediaType(NV12)` fails for a native type, Camera 11 sets the native type
itself (NV12, YUY2 or MJPG, in `format::choose`'s order) and converts with `camera::decode`
(Camera 4 and 6), which the trait hides. The probe's `capture` line tells Charles's
camera's answer.

### What the documentation states (read 2026-11-19)

| Capability | Page | What it says |
|---|---|---|
| Listing without activating | *Enumerating Video Capture Devices* (learn.microsoft.com/windows/win32/medfound/enumerating-video-capture-devices) | `MFCreateAttributes` + `SetGUID(MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)` + `MFEnumDeviceSources` give an array of `IMFActivate`, one per device; "to create an instance of a capture device, call `IMFActivate::ActivateObject`". The caller releases each pointer and frees the array with `CoTaskMemFree`. Names come from the activation object's attributes: `MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME`, `MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK` (the stable id of spec §5.2), read with `GetAllocatedString` (freed with `CoTaskMemFree`). |
| Decoding compressed sources | *Source Reader* (…/medfound/source-reader) | "If the media source delivers compressed data, you can use the source reader to decode the data. In that case, the source reader will load the correct decoder." |
| Conversion to NV12 | *MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING* (…/medfound/mf-source-reader-enable-advanced-video-processing); *Video Processor MFT* (…/medfound/video-processor-mft) | With the attribute TRUE "the Source Reader can insert a video processor" (colour space conversion, resizing, deinterlacing, frame-rate conversion; it matches the output type's `MF_MT_SUBTYPE`, `MF_MT_FRAME_SIZE`, `MF_MT_FRAME_RATE`); Windows 8+; `MF_READWRITE_DISABLE_CONVERTERS` must then be FALSE. The video processor takes YUY2, NV12, I420, UYVY, RGB… in and gives NV12 out ("not every combination … is supported"). |
| "Not allowed" | *Enumerating Video Capture Devices* (note); *Handle the Windows camera privacy setting* (…/uwp/audio-video-camera/camera-privacy-setting) | Settings → Privacy & Security → Camera can deny access; apps "must also handle `E_ACCESSDENIED` when camera initialization fails". Which call returns it (activation, reader creation or the first read) is not stated. |
| "Unplugged" | *Handling Video Device Loss* (…/medfound/handling-video-device-loss) | `RegisterDeviceNotification` for `KSCATEGORY_CAPTURE` with a window handle (`DEVICE_NOTIFY_WINDOW_HANDLE`); on `WM_DEVICECHANGE`, compare `DEV_BROADCAST_DEVICEINTERFACE::dbcc_name` with the device's symbolic link (case-insensitive); unregister with `UnregisterDeviceNotification`. Mid-capture, `ReadSample` fails or sets `MF_SOURCE_READERF_ERROR`; the SDK names `MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED` for it. |
| "In use" | the SDK header (`mferror.h`, as the `windows` crate transcribes it) | `MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED` ("the video recording device is preempted by another immersive application"). Drivers that refuse a second stream are known to answer `MF_E_HW_MFT_FAILED_START_STREAMING` or a sharing violation instead; no page states which. |

### The error table (`fluxer_capture::camera::mf_errors`)

Pure, compiled and unit tested on every OS (`hresult_table_maps_busy_denied_gone`,
`unknown_hresult_is_backend_error`, `table_has_no_duplicate_codes`); on Windows,
`table_codes_are_the_sdks` checks every number against the `windows` 0.62 constants
(`src/Windows/Win32/Media/MediaFoundation/mod.rs:45696, 45803, 45860, 45942, 45943`;
`src/Windows/Win32/Foundation/mod.rs:1298, 1737, 1739, 1743, 2355, 3477, 3988, 4716`).

| `HRESULT` | Name | `MfFailure` | `CameraError` (start) |
|---|---|---|---|
| `0x80070005` | `E_ACCESSDENIED` | `NotAllowed` | `NotAllowed` |
| `0xC00D3EA3` | `MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED` | `Busy` | `Busy` |
| `0xC00D3704` | `MF_E_HW_MFT_FAILED_START_STREAMING` | `Busy` | `Busy` |
| `0x80070020` | `HRESULT_FROM_WIN32(ERROR_SHARING_VIOLATION)` | `Busy` | `Busy` |
| `0x80070964` | `HRESULT_FROM_WIN32(ERROR_DEVICE_IN_USE)` | `Busy` | `Busy` |
| `0x800700AA` | `HRESULT_FROM_WIN32(ERROR_BUSY)` | `Busy` | `Busy` |
| `0xC00D3EA2` | `MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED` | `Gone` | `NotFound` |
| `0x8007048F` | `HRESULT_FROM_WIN32(ERROR_DEVICE_NOT_CONNECTED)` | `Gone` | `NotFound` |
| `0x80070651` | `HRESULT_FROM_WIN32(ERROR_DEVICE_REMOVED)` | `Gone` | `NotFound` |
| `0x80070002` | `HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND)` | `Gone` | `NotFound` |
| `0x80070490` | `HRESULT_FROM_WIN32(ERROR_NOT_FOUND)` | `Gone` | `NotFound` |
| `0xC00DABE0` | `MF_E_NO_CAPTURE_DEVICES_AVAILABLE` | `Gone` | `NotFound` |
| `0xC00D3E85` | `MF_E_SHUTDOWN` | `Other` (our own shutdown racing a read) | `Backend("… (MF_E_SHUTDOWN)")` |
| anything else | — | `Other` | `Backend("Media Foundation error 0x…")` |

While capturing, `mf_errors::is_device_lost(hr)` (`Gone`) turns a failed `ReadSample` into
`CameraOutput::Ended(CameraEnd::DeviceLost)`; `Busy` mid-stream (preempted) ends the
session with the "in use" error. `CameraError` itself (spec §5.2's five variants) lands
here, in `camera/mod.rs`, because the table needs it; Camera 6 adds the trait around it.

### Hot-plug

`RegisterDeviceNotification` needs a window or service handle; a **message-only window**
(`HWND_MESSAGE` parent) on the watcher's own thread receives the targeted
`WM_DEVICECHANGE` notifications (broadcasts are not sent to message-only windows, but
registered device-interface notifications are). The plan accepts that, so Camera 11 uses
it: register `KSCATEGORY_CAPTURE` (the page's class, which also covers capture cards) and
`KSCATEGORY_VIDEO_CAMERA`, and on any `DBT_DEVICEARRIVAL` / `DBT_DEVICEREMOVECOMPLETE`
call `on_change` once (debounced), the listing being re-read with `MFEnumDeviceSources`, the
single source of truth. If the window cannot be created, fall back to a re-list every 2 s
while a list is on screen. (`CM_Register_Notification`, windowless, Windows 8+, is a
documented alternative Camera 11 may take instead; it needs the feature
`Win32_Devices_DeviceAndDriverInstallation`.)

### Capture cards (owner decision of 2026-11-19)

Nothing above assumes a webcam: the enumeration is by source type `VIDCAP`, which lists
capture cards too; the native media types are listed as the device gives them (any size,
aspect ratio, rate); the source reader output is NV12 at the native size; mirroring is not
done in capture; a second activation of a device that is in use comes back as `Busy`.

### Compiled and linted

The table and the probe (`crates/fluxer-capture/examples/camera_probe_win.rs`) were
type-checked and linted for `x86_64-pc-windows-msvc` on Linux with the pinned toolchain
(`cargo clippy --target x86_64-pc-windows-msvc --all-targets -- -D warnings`, in a scratch
crate holding the same `camera` module and example against `windows` =0.62.2): clean, and
a deliberate type error in the Windows block was reported, so the block is really
checked. The Windows CI runner compiles and lints them in the workspace after merge.

### What only a machine can answer (for Charles, on Windows)

Run, from the repository, on Windows (`FLUXER_CAMERA_FORBID` unset):

```text
cargo run -p fluxer-capture --example camera_probe_win -- list
cargo run -p fluxer-capture --example camera_probe_win -- modes 0
cargo run -p fluxer-capture --example camera_probe_win -- capture 0 5
```

1. With the camera free: `list` must not turn the light on; `modes 0` lists the native
   types (is there NV12 or YUY2, or only MJPG at 1280×720@30?); `capture 0 5` reports
   NV12 at the device's size, the rate, the time to first frame and a non-zero brightness
   (proves the MJPEG → NV12 chain on this camera), and the light goes off when it prints
   "source shut down".
2. With the Windows Camera app holding the camera: `capture 0 5`. The `FAILED at <step>:
   0x… <name> -> <CameraError>` line says which code "in use" really gives and at which
   step (activation, `SetCurrentMediaType` or `ReadSample`).
3. With Settings → Privacy & Security → Camera → "Let desktop apps access your camera"
   off: `list` (does the camera still list?) and `capture 0 5` (the same `FAILED` line:
   `E_ACCESSDENIED` at activation, or at the first read?).
4. Optional: unplug a USB camera during `capture 0 30`: the "read failed …; device lost:
   true/false" line says which code removal gives.

## 4. The cost of MJPEG decoding (Camera 4, #956)

**Question** (spec §7.4): does `fluxer_video::convert::mjpeg_to_i420` (`zune-jpeg` 0.5.15 to
Y, Cb, Cr, 4:2:0 subsampling, full to limited range) stay under 8 ms a frame at 1080p on one
core? Over that, the MJPEG path would move to the bundled FFmpeg in a follow-up and Linux would
prefer uncompressed modes meanwhile.

**Decision: it stays under; `fluxer_video::convert::PREFER_UNCOMPRESSED` is `false`** (Camera 6's
mode selection keeps the usual rule of spec §7.3), and no follow-up issue is opened.

**How it was measured.** `crates/fluxer-video/tests/camera_formats.rs`, test
`measure_mjpeg_1080p` (`#[ignore]`, release build, 60 decodes after one warm-up, one thread:
`zune-jpeg` does not spread one frame over several):

```text
FLUXER_MEASURE=1 cargo test --release -p fluxer-video --test camera_formats -- --ignored --nocapture measure
```

No camera was involved: the inputs are the committed fixtures (frame 5 of
`TestPattern::camera(1920, 1080)`, FFmpeg's MJPEG encoder at 4:2:2 and 4:2:0 with the standard
Huffman tables) and, because those compress far better than a camera's picture, the same frame
with random noise added and encoded in memory by `image`'s JPEG encoder at quality 85. The
decoder's cost follows the bytes it reads, so the noisy frames stand for a typical (≈ 240 kB)
and a heavy (≈ 600 kB) 1080p camera frame. Each case is measured as it is and with its DHT
segments stripped (the way UVC cameras send MJPEG; `mjpeg_to_i420` then inserts the standard
tables, at no measurable cost).

| Input (1920 × 1080) | Bytes | Mean | p95 |
|---|---|---|---|
| `camera_frame_422.jpg` | 64 182 | 2.8 ms | 3.1 ms |
| `camera_frame_420.jpg` | 54 270 | 2.7 ms | 3.2 ms |
| pattern + noise ±6, 4:2:0, q85 | 244 213 | 5.1 ms | 5.4 ms |
| pattern + noise ±20, 4:2:0, q85 | 618 455 | 7.3 ms | 7.7 ms |

Of that, the conversion after the decoder (luma range table, chroma 2 × 2 mean and range table,
one pass per pair of rows) is about 0.9 ms; the rest is `zune-jpeg` (its YCbCr output upsamples
the chroma to every pixel, which this crate then averages back; the API offers no raw planes).

**On what.** This machine (AMD Ryzen 9 9950X, under a load average of 14–16 from other builds
at the time), not the Linux CI runner: the runner runs no `#[ignore]` test and this task does
not wait on CI. A runner core slower by more than about 1.5× would put the heavy case over 8 ms
while the typical one stays under. **To confirm on the runner** (or on any slower machine),
run the command above there: if the ±6 row passes 8 ms, flip `PREFER_UNCOMPRESSED` to `true`
and open the `follow-up` issue for the FFmpeg route of spec §7.4.

**Malformed frames.** `mjpeg_to_i420` returns `FrameError::Undecodable` for anything the
decoder rejects, catches a decoder panic as the same error, caps the size at 7680 × 4320 so a
corrupt header cannot allocate more, and inserts the standard Huffman tables only when a
frame has none before its first scan. `mjpeg_garbage_is_an_error_not_a_panic` (proptest, 256
random byte strings, bare and after a JPEG start marker) and the truncation cases of
`mjpeg_garbage_is_an_error_not_a_panic_on_fixture_damage` pass. `zune-jpeg` decodes a frame cut
short with the missing blocks filled rather than failing it; such a frame is shown, not
dropped.
## 3. A camera track through the publish path (Camera 3, #955)

**Result: the decision rule passes. The camera's default is the original's rule — VP9, one
encoding in `L3T3_KEY` — and VP8 and H264 are simulcast in three layers.** A second
`NativeVideoSource` (`is_screencast: false`) published as `TrackSource::Camera` beside a
running 1080p30 software VP9 share goes through the existing SDK path unchanged; nothing in
`third_party/livekit` needs patching. The fallback (VP8 simulcast by default) is not needed;
VP8 stays reachable through `preferred_video_codec`.

Measured 2026-11-19 with `crates/fluxer-voice/tests/livekit_camera_spike.rs` against a local
`livekit-server` 1.12.0 (`tools/livekit-test-server.sh`, loopback only), one sender and one
viewer session in the same process, the test pattern of that file at 1280×720@30 (a moving
gradient with four bits of noise; no camera was opened, no frame was written anywhere). The
machine: AMD Ryzen 9 9950X (16 cores, 32 threads), shared with other builds (load average
10–22 during the runs); the test build is unoptimised but the encoders are the prebuilt
libwebrtc's (`webrtc-a545de4`, optimised).

### 3.1 The decision rule, test by test

| Rule | Result | Evidence |
|---|---|---|
| A second session receives decodable frames | **pass**, every codec | `camera_pattern_is_received_per_codec`: VP9 30.0 fps decoded at 1280×720 (first frame 51 ms after subscription), VP8 30.0 fps, H264 25–29 fps (VAAPI here, see §3.4). |
| The published track has more than one spatial layer | **pass**, every codec | `layers_reported_per_codec`: the viewer asks for `Low`, `Medium`, `High` in turn (`RemoteTrackPublication::set_video_quality`) and decodes 320×180, 640×360, 1280×720. VP9: one RTP stream (`rid` empty, libvpx), 30 fps at every layer (`L3T3_KEY` keeps the frame rate on the lower spatial layers). VP8 and H264: three RTP streams `f`/`h`/`q` (`SimulcastEncoderAdapter`), 30/20/20 fps. The remote publication reports `simulcasted: true` for all three, so the SFU and the subscribe-quality call treat SVC like simulcast. |
| A 1080p30 software VP9 share keeps its rate within 10 % with the camera on | **pass** | `camera_beside_share_keeps_share_rate`: the share decodes 30.0 fps alone and 30.0 fps beside a VP9 camera and beside a VP8 camera; the sender's outbound stats say 30–31 fps, quality limitation `None` throughout. |
| The camera's encoder threads average under 50 % of one core | **pass** | Over 20 s, threads that appeared when the camera was published, less the viewer's receive threads (`VideoDecoderQueue`, `IncomingVideoStream`): VP9 `L3T3_KEY` 29.5 % and 34.7 % (two runs; its `VideoEncoderQueue` plus three `vpx enc worker`s); VP8 simulcast 16.2 % and 20.3 % (four `VideoEncoderQueue`s, one per layer plus the adapter's). The share alone costs 73–88 % (its encoder about 75 %). Decoding the camera in the viewer: about 6 %. |

On a slower CPU VP9's cost grows first. The plan's lever stays: Camera 9 keeps the codec a
parameter (`preferred_video_codec`), and §17's risk is now bounded by these figures: about
1.5–2× VP8's cost for VP9 with three spatial layers.

### 3.2 What the SDKs compute for a camera (read)

Read: `third_party/livekit/src/room/options.rs` (the vendored `livekit` 0.10.1) and
`src/room/participant/local_participant.rs:400-500`; the JavaScript SDK the original bundles,
`livekit-client` **2.22.3** vendored in the fork at `fluxer_app/pkgs/livekit-client`
(`src/room/track/options.ts`, `src/room/participant/publishUtils.ts`,
`src/room/participant/LocalParticipant.ts`, `src/room/defaults.ts`).

- **VP9 and AV1 cameras are sent as SVC `L3T3_KEY`** by the JavaScript SDK:
  `LocalParticipant.ts:1068` sets `opts.scalabilityMode ?? 'L3T3_KEY'` for an SVC codec that
  is not a screen share; `computeVideoEncodings` (`publishUtils.ts:105-133`) then returns one
  encoding with the mode and the preset's bitrate. The spec's *(unverified in the fork's
  bundle)* is now verified. The Rust SDK does the same when `scalability_mode` is set
  (`options.rs` `compute_video_encodings`: one encoding, the mode on it, before any
  simulcast; `video_layers_from_encodings` announces one layer per spatial layer, each half
  the one above; `local_participant.rs:452` fills `simulcast_codecs` for it). `simulcast` is
  ignored when a mode is set.
- **Presets** (`options.ts:274-296`): `VideoPresets` h90 160×90 90 kbit/s 20 fps, h180
  320×180 160k 20, h216 384×216 180k 20, h360 640×360 450k 20, h540 960×540 800k 25,
  **h720 1280×720 1.7 Mbit/s 30**, **h1080 1920×1080 3 Mbit/s 30**, h1440 5M 30, h2160 8M 30;
  `VideoPresets43` h120 70k, h180 125k, h240 140k, h360 330k, h480 500k (20 fps), h540 600k
  (25), h720 960×720 1.3M, h1080 1440×1080 2.3M, h1440 3.8M (30). So the spec's three
  qualities hold: high 1080p30 3 Mbit/s, medium 720p30 1.7 Mbit/s, low 360p20 450 kbit/s.
  The Rust SDK's tables (`options.rs:539-571`) have the same sizes and 16:9 bitrates but
  run h90–h216 at **15** fps, and its 4:3 bitrates differ (h120 80k, h180 100k, h240 150k,
  h360 225k, h480 300k, h540 450k, h720 1.5M, h1080 2.5M, h1440 3.5M).
- **Codec factor**: both SDKs take 85 % of the preset for VP9 and 70 % for AV1
  (`publishUtils.ts:243-252`, `compute_appropriate_encoding`). A 720p VP9 camera: 1.445
  Mbit/s for the whole SVC stream.
- **Which preset**: the JavaScript SDK takes the first preset at least as wide as the source
  (`publishUtils.ts:236`, `preset.width >= size`); the Rust SDK the first one *wider*
  (`compute_appropriate_encoding`, `preset.width > size`), so for 1280×720 it picks h1080's
  3 Mbit/s instead of 1.7. **Camera 9 must set `video_encoding` itself** (the preset of
  the quality, with the codec factor); `camera_encodings_as_the_js_sdk` pins the Rust
  SDK's value so an SDK upgrade that fixes it shows.
- **Simulcast layers** (VP8, H264): the JavaScript SDK's defaults for 16:9 are
  `[h180, h360]` (`publishUtils.ts:43`), for 4:3 `VideoPresets43` `[h180, h360]`; with the
  source of 960 px or more on its long side there are three encodings (`q` `h` `f`), from
  480 px two, below that one (`publishUtils.ts:157-179`); each layer's rate is the lower of
  the preset's and the source's. The Rust SDK has the same rule (`compute_video_encodings`)
  but its own presets (h180 at 15 fps). **`simulcast_layers` should be given** to match the
  original: `[VideoPreset::new(320, 180, 160_000, 20.0), VideoPreset::new(640, 360,
  450_000, 20.0)]` for 16:9 and the `VideoPresets43` values for 4:3 (the Rust SDK never
  caps a layer's rate at the source's: Camera 9 does when the source is slower).
- **Backup codec**: the JavaScript SDK's default is H264 simulcast
  (`defaults.ts:19-20`); the original keeps it when H264 is allowed. Not built (spec §16
  D2). The Rust SDK has no backup codec.
- **Degradation preference**: both SDKs default a camera to **maintain-framerate**
  (`publishUtils.ts:390` `getDefaultDegradationPreference`; `options.rs`
  `get_default_degradation_preference`, applied in `local_participant.rs:497`). Spec §8.1
  says "balanced": it is not; leaving `degradation_preference` unset still gives the
  original's behaviour, which is what §8.1 asks.
- **Room options** stay as the client has them (`dynacast: true`, `adaptive_stream:
  false`): with dynacast the SFU pauses the layers nobody watches.

### 3.3 End-to-end encryption

`camera_frame_decrypts_with_e2ee`: both sessions with the original's key parameters (the
client's `e2ee_options`: GCM, PBKDF2, salt `LKFrameEncryptionKey`, no ratchet window,
failure tolerance −1). With the same key, VP9 and VP8 cameras decode at 29–30 fps (first
frame about 100 ms), the viewer gets `E2eeStateChanged(Ok)` for the sender, and the SFU
still switches layers on an encrypted stream (`Low` → 320×180 for both: the SFU does not
need the payload). With another key, nothing decodes and no state is reported (the
client's `DecryptWatch` covers that case, Voice). Nothing camera-specific is needed.

### 3.4 Other findings for Camera 9

- **VP9 SVC works for a camera, not for a screencast.** The Screen share spike found that
  libvpx in the SDK encodes no frame for VP9 `L2T3_KEY`/`L3T3_KEY` on an `is_screencast`
  source (`livekit_video_spike.rs` `svc_matrix`); with `is_screencast: false` it encodes
  all three layers. The camera must be created with `is_screencast: false`.
- **H264 with `VideoEncoderBackend::Auto` took VAAPI here** (this machine has a VAAPI
  H264 encoder; OpenH264 is the software fallback): three hardware encoder sessions for
  one simulcast camera (`SimulcastEncoderAdapter (VAAPI H264 Encoder ×3)`). Next to a
  hardware-encoded share that is four sessions on one GPU; not measured here (spec §17
  risk, and the camera's H264 default applies to Windows only, where VAAPI does not exist).
- **The SVC mode cannot be read back from the stats**: `libwebrtc` 0.4.0's
  `OutboundRtpStreamStats::scalibility_mode` is misspelled, so its camel-case name never
  matches what the stats carry (`scalabilityMode`) and it is always empty. A test that wants
  to know the layers exist switches layers at the viewer, as `layers_reported_per_codec`
  does.
- **Default layers, as Camera 9's `camera_video_options` should build them** (720p30, the
  medium quality; the other qualities scale the same way):

  | Codec | `scalability_mode` | `simulcast` | `simulcast_layers` | `video_encoding` |
  |---|---|---|---|---|
  | VP9 | `L3T3_KEY` | (ignored) | — | 1.445 Mbit/s, 30 fps |
  | AV1 (only if preferred) | `L3T3_KEY` | (ignored) | — | 1.19 Mbit/s, 30 fps |
  | VP8 | — | `true` | h180@20, h360@20 | 1.7 Mbit/s, 30 fps |
  | H264 | — | `true` | h180@20, h360@20 | 1.7 Mbit/s, 30 fps |

  `source: Camera`, track name `camera`, `stream` empty, `video_encoder: Auto`,
  `degradation_preference: None`. AV1 was not run in this spike (the original never sends
  a camera in AV1 unless chosen; the screen share's interop test covers AV1 encoding).

### 3.5 How to run it again

```text
tools/livekit-test-server.sh &
FLUXER_CAMERA_FORBID=1 FLUXER_LIVEKIT_TESTS=1 cargo test -p fluxer-voice \
    --test livekit_camera_spike -- --ignored --nocapture --test-threads=1
```

`camera_encodings_as_the_js_sdk` needs no server and runs in `cargo xtask ci`.

## Motion shares (Capture card 4, #1013)

### Question

A capture card's game feed is published as the screen share (`screen_share` track and
stream) but from a `NativeVideoSource` that is **not** a screencast (Capture card spec §4.4):
is it received like any share, and what does it cost against the same picture sent as a
screencast share?

### Read in the SDK

- `livekit` 0.10.1 has a balanced degradation preference
  (`third_party/livekit/src/room/options.rs:160`, `DegradationPreference::Balanced`), and an
  explicit preference is handed to the RTP sender as it is (`get_default_degradation_preference`,
  `:205`; `local_participant.rs:494`). `Degradation::Balanced` maps to it; there is no
  fallback to `MaintainFramerate` to make.
- `is_screencast` is only stored by `webrtc-sys` (`video_track.cpp:141`, returned by
  `VideoTrackSource::InternalSource::is_screencast`): what libwebrtc does with it (content
  type, the encoders' screen-content modes) happens inside the prebuilt library and was not
  read; it is measured below.
- `TrackPublishOptions` does not depend on it: the publish options of a motion share are
  those of a screen share with the same parameters (`screen_share_options_unchanged_without_motion`).

### Measured

`tests/livekit_interop.rs` `motion_share_measured_against_a_screencast_share`, on the build
machine (AMD Ryzen 9 9950X, VAAPI H.264 on the AMD GPU, no H.265 encoder), local
`livekit-server` v1.12.0, both sessions in one test process (debug build of the test; the
prebuilt libwebrtc is optimised). `fluxer-video`'s bars pattern at 1920×1080, fed at 60 FPS,
encoded at 6 Mbit/s (the 1080p rung at 60 FPS), `L1T3` for VP9 and AV1, "Encoder path"
Auto; the screencast share with `MaintainFramerate` (a "Gaming" screen), the motion share
with `Balanced`. Received rate over 3 s once the pattern arrived, at the viewer; encoder
from the sender's statistics; CPU per thread from `/proc/self/task`, percent of one core.

| Codec | Share | Received | Size received | Encoder | Sent | Encoder threads (% of a core) | Quality limitation |
|---|---|---|---|---|---|---|---|
| AV1 | screencast | 59.7 fps | 1920×1080 | libaom | 0.36 Mbit/s | aom enc worker 54, VideoEncoderQueue 19 | none |
| AV1 | motion | 60.0 fps | 1920×1080 | libaom | 0.43 Mbit/s | aom enc worker 54, VideoEncoderQueue 19 | none |
| H264 | screencast | 60.0 fps | 1920×1080 | VAAPI H264 Encoder (hardware) | 0.67 Mbit/s | VideoEncoderQueue 11 | none |
| H264 | motion | 60.0 fps | 1920×1080 | VAAPI H264 Encoder (hardware) | 0.67 Mbit/s | VideoEncoderQueue 12 | none |
| VP9 | screencast | 59.9 fps | 1920×1080 | libvpx | 1.02 Mbit/s | vpx enc worker 41, VideoEncoderQueue 26, vpx tile worker 21 | none |
| VP9 | motion | 58.0 fps | 1920×1080 | libvpx | 2.16 Mbit/s | vpx enc worker 36, VideoEncoderQueue 25, vpx tile worker 18 | none |
| VP8 | screencast | 59.6 fps | 1920×1080 | libvpx | 0.84 Mbit/s | VideoEncoderQueue 63 | none |
| VP8 | motion | 59.3 fps | 1920×1080 | libvpx | 0.80 Mbit/s | VideoEncoderQueue 55 | none |

("Quality limitation" is the sender's `qualityLimitationReason`, which the room now logs when
it changes, `voice: screen share quality limitation`: it stayed `none` throughout.)

### What it says

- **A motion share is received as a screen share in every codec this machine encodes**:
  source `screen_share`, track name `screen_share`, no simulcast, the pattern decodable
  (`motion_share_is_received_as_screen_share_track_per_codec`, in `cargo xtask ci` on the
  Linux runner), and beside the camera (`motion_share_beside_camera`). No reason to fall
  back to a screencast source (the plan's "if a measurement goes against the plan" case
  does not arise).
- **It costs no more than a screencast share**: the encoder threads used the same or less
  CPU in every codec; 1080p60 was held at full size and rate in all four. libvpx VP9 spends
  about twice the bits on the motion share (screen-content mode off), within the ceiling.
- **Limits of the measurement**: the bars pattern is far easier to encode than game frames
  (every codec stayed far below the 6 Mbit/s ceiling), so these are lower bounds on cost;
  H.265 was not run (no encoder here); NVENC and Media Foundation were not run; the CI
  runner's rates are printed by the CI test (`motion-measure` lines), not asserted. A real
  card at 1080p60 is Charles's check (`docs/acceptance/capture-card.md`, Task 9).

### How to run it again

```text
tools/livekit-test-server.sh &
FLUXER_CAMERA_FORBID=1 FLUXER_LIVEKIT_TESTS=1 FLUXER_MOTION_MEASURE=1 cargo test -p fluxer-voice \
    --test livekit_interop -- --ignored --nocapture --test-threads=1 motion_share
```
