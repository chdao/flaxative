//! The V4L2 camera back end (Camera 10) over its in-memory I/O
//! (`camera::v4l2::memory::MemoryIo`, feature `fake`): recorded mode lists and buffers, a
//! temporary sysfs tree, and counters of what was opened. Opens no device: nothing here
//! touches `/dev` or the real `/sys`, except `real_back_end_refuses_under_the_switch`, which
//! runs only when `FLUXER_CAMERA_FORBID` is set and then asserts that nothing is opened.
#![cfg(target_os = "linux")]

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use flaxative_capture::camera::format::{FrameInterval, Mode, PixelLayout};
use flaxative_capture::camera::v4l2::memory::{MemoryDevice, MemoryFrame, MemoryIo};
use flaxative_capture::camera::v4l2::{
    CAP_META_CAPTURE, CAP_STREAMING, CAP_VIDEO_CAPTURE, V4l2Camera,
};
use flaxative_capture::camera::v4l2_errors::{self, EACCES, EBUSY, ENODEV, ENOENT, EPERM};
use flaxative_capture::camera::{
    CameraCapturer, CameraChoice, CameraEnd, CameraError, CameraOutput, CameraSink, CameraTarget,
};
use flaxative_video::FrameData;

const JPEG_420: &[u8] = include_bytes!("../../../fixtures/media/camera_frame_420.jpg");

fn fourcc(code: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*code)
}

fn target(width: u32, height: u32, fps: u32) -> CameraTarget {
    CameraTarget { width, height, fps }
}

fn mode(layout: PixelLayout, width: u32, height: u32, fps: u32) -> Mode {
    Mode {
        layout,
        width,
        height,
        interval: FrameInterval::fps(fps),
    }
}

fn make_sink() -> (CameraSink, Receiver<CameraOutput>) {
    let (tx, rx) = channel();
    (
        Box::new(move |out| {
            let _ = tx.send(out);
        }),
        rx,
    )
}

/// The next output that is not a frame, or `None` within `window`. (The tests' windows for
/// what is expected only bound a hang: generous for a loaded or parallel CI runner.)
fn next_event(rx: &Receiver<CameraOutput>, window: Duration) -> Option<CameraOutput> {
    let deadline = Instant::now() + window;
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        match rx.recv_timeout(left) {
            Ok(CameraOutput::Frame(_)) => continue,
            Ok(other) => return Some(other),
            Err(_) => return None,
        }
    }
}

/// The next frame, skipping everything else, or `None` within `window`.
fn next_frame(
    rx: &Receiver<CameraOutput>,
    window: Duration,
) -> Option<flaxative_video::VideoFrame> {
    let deadline = Instant::now() + window;
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        match rx.recv_timeout(left) {
            Ok(CameraOutput::Frame(frame)) => return Some(frame),
            Ok(_) => continue,
            Err(_) => return None,
        }
    }
}

/// A sysfs and `/dev` tree in a temporary directory: `video0` (a UVC camera's capture node,
/// with a by-id link), `video1` (its metadata node, index 1), `video2` (a loopback, no
/// by-id link). The device files are never created: nothing could open them.
struct Tree {
    dir: tempfile::TempDir,
}

impl Tree {
    fn new() -> Tree {
        let tree = Tree {
            dir: tempfile::tempdir().expect("temp dir"),
        };
        tree.node("video0", "Integrated Camera: Integrated C\n", Some(0));
        tree.node("video1", "Integrated Camera: Integrated C\n", Some(1));
        tree.node("video2", "Dummy video device (0x0000)\n", Some(0));
        let by_id = tree.root().join("dev/v4l/by-id");
        fs::create_dir_all(&by_id).unwrap();
        std::os::unix::fs::symlink(
            "../../video0",
            by_id.join("usb-Vendor_Integrated_Camera_SERIAL-video-index0"),
        )
        .unwrap();
        std::os::unix::fs::symlink(
            "../../video1",
            by_id.join("usb-Vendor_Integrated_Camera_SERIAL-video-index1"),
        )
        .unwrap();
        tree
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn node(&self, node: &str, name: &str, index: Option<u32>) {
        let dir = self.root().join("sys/class/video4linux").join(node);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("name"), name).unwrap();
        if let Some(index) = index {
            fs::write(dir.join("index"), format!("{index}\n")).unwrap();
        }
    }

    fn remove(&self, node: &str) {
        fs::remove_dir_all(self.root().join("sys/class/video4linux").join(node)).unwrap();
    }

    fn dev(&self, node: &str) -> PathBuf {
        self.root().join("dev").join(node)
    }

    fn by_id(&self) -> String {
        self.root()
            .join("dev/v4l/by-id/usb-Vendor_Integrated_Camera_SERIAL-video-index0")
            .to_string_lossy()
            .into_owned()
    }
}

/// A YUYV buffer of `width` × `height`, every pixel `y`, neutral chroma.
fn yuyv(width: u32, height: u32, y: u8) -> Vec<u8> {
    [y, 128, y, 128].repeat((width * height / 2) as usize)
}

/// A webcam with a 640×360 YUYV mode and 720p MJPEG, streaming `frames` on repeat.
fn webcam(frames: Vec<MemoryFrame>) -> MemoryDevice {
    let mut device = MemoryDevice::webcam(&[
        mode(PixelLayout::Yuyv, 640, 360, 30),
        mode(PixelLayout::Mjpeg, 1280, 720, 30),
        mode(PixelLayout::Mjpeg, 1920, 1080, 30),
    ]);
    device.frames = frames;
    device
}

fn camera(tree: &Tree, io: &MemoryIo) -> V4l2Camera<MemoryIo> {
    let mut camera = V4l2Camera::with_io(io.clone(), tree.root());
    camera.set_stall_after(Duration::from_millis(300));
    camera
}

#[test]
fn errno_table() {
    assert_eq!(
        v4l2_errors::to_camera_error(Some(EBUSY), "VIDIOC_REQBUFS"),
        CameraError::Busy
    );
    for errno in [EACCES, EPERM] {
        assert_eq!(
            v4l2_errors::to_camera_error(Some(errno), "open"),
            CameraError::NotAllowed
        );
    }
    for errno in [ENOENT, ENODEV] {
        assert_eq!(
            v4l2_errors::to_camera_error(Some(errno), "open"),
            CameraError::NotFound
        );
    }
    assert_eq!(
        v4l2_errors::to_camera_error(Some(22), "VIDIOC_S_FMT"),
        CameraError::Backend("VIDIOC_S_FMT: EINVAL".into())
    );
    assert_eq!(
        v4l2_errors::to_camera_error(None, "VIDIOC_DQBUF"),
        CameraError::Backend("VIDIOC_DQBUF: error".into())
    );
    assert!(v4l2_errors::is_device_gone(Some(ENODEV)));
    assert!(!v4l2_errors::is_device_gone(Some(EBUSY)));
    assert_eq!(v4l2_errors::name(Some(EBUSY)), "EBUSY");
    assert_eq!(v4l2_errors::name(Some(9999)), "errno 9999");
}

#[test]
fn list_reads_sysfs_only() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    io.add(tree.dev("video0"), webcam(Vec::new()));
    let mut camera = camera(&tree, &io);
    let devices = camera.list().expect("listing works without a device");
    let names: Vec<&str> = devices.iter().map(|d| d.name.as_str()).collect();
    // The metadata node is left out; the loopback is listed; names are cleaned.
    assert_eq!(names, ["Integrated Camera", "Dummy video device (0x0000)"]);
    assert_eq!(
        devices[0].id,
        tree.by_id(),
        "the by-id link is the stable id"
    );
    assert_eq!(
        devices[1].id,
        tree.dev("video2").to_string_lossy(),
        "without a by-id link, the node is the id"
    );
    assert_eq!(io.opened(), 0, "listing opened a device");
    assert_eq!(io.open_now(), 0);
}

#[test]
fn listing_without_video4linux_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let io = MemoryIo::new();
    let mut camera = V4l2Camera::with_io(io.clone(), dir.path());
    assert_eq!(camera.list(), Ok(Vec::new()));
    let (sink, rx) = make_sink();
    assert_eq!(
        camera.start(&CameraChoice::Default, target(640, 360, 30), sink),
        Err(CameraError::NotFound)
    );
    assert!(rx.recv_timeout(Duration::from_millis(20)).is_err());
    assert_eq!(io.opened(), 0);
}

#[test]
fn chooses_mode_and_reports_what_driver_gave() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    let mut device = webcam(vec![MemoryFrame::Buffer(JPEG_420.to_vec())]);
    // The driver keeps 720p MJPEG but only reaches 15 fps.
    device.gives_interval = Some(FrameInterval::fps(15));
    io.add(tree.dev("video0"), device);
    let mut camera = camera(&tree, &io);
    let (sink, rx) = make_sink();
    camera
        .start(&CameraChoice::Default, target(1280, 720, 30), sink)
        .expect("starts");
    assert_eq!(
        io.asked_format(),
        Some((fourcc(b"MJPG"), 1280, 720)),
        "the smallest mode that covers the target at its rate"
    );
    assert_eq!(io.asked_interval(), Some(FrameInterval::fps(30)));
    match next_event(&rx, Duration::from_secs(30)) {
        Some(CameraOutput::Started { width, height, fps }) => {
            assert_eq!((width, height, fps), (1280, 720, 15));
        }
        other => panic!("expected Started, got {other:?}"),
    }
    camera.stop();
    assert_eq!(io.open_now(), 0);
}

#[test]
fn driver_adjusted_size_is_what_is_reported() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    let mut device = webcam(vec![MemoryFrame::Buffer(yuyv(320, 180, 100))]);
    // Asked 640×360 YUYV, the driver gives 320×180.
    device.gives_size = Some((320, 180));
    io.add(tree.dev("video0"), device);
    let mut camera = camera(&tree, &io);
    let (sink, rx) = make_sink();
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("starts");
    assert_eq!(io.asked_format(), Some((fourcc(b"YUYV"), 640, 360)));
    match next_event(&rx, Duration::from_secs(30)) {
        Some(CameraOutput::Started { width, height, fps }) => {
            assert_eq!((width, height, fps), (320, 180, 30));
        }
        other => panic!("expected Started, got {other:?}"),
    }
    let frame = next_frame(&rx, Duration::from_secs(30)).expect("a frame");
    assert_eq!((frame.width, frame.height), (320, 180));
    camera.stop();
}

#[test]
fn yuyv_and_mjpeg_buffers_become_i420() {
    let tree = Tree::new();
    // YUYV at 640×360: every luma sample comes through.
    let io = MemoryIo::new();
    io.add(
        tree.dev("video0"),
        webcam(vec![MemoryFrame::Buffer(yuyv(640, 360, 200))]),
    );
    let mut cam = camera(&tree, &io);
    let (sink, rx) = make_sink();
    cam.start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("starts");
    let frame = next_frame(&rx, Duration::from_secs(30)).expect("a YUYV frame");
    assert_eq!((frame.width, frame.height), (640, 360));
    match &frame.data {
        FrameData::I420 { y, u, v, .. } => {
            assert!(y.iter().all(|&s| s == 200), "luma changed");
            assert!(
                u.iter().chain(v.iter()).all(|&s| s == 128),
                "chroma changed"
            );
        }
        other => panic!("not I420: {other:?}"),
    }
    cam.stop();

    // MJPEG at 1080p, fitted down to a 720p target.
    let io = MemoryIo::new();
    io.add(
        tree.dev("video0"),
        webcam(vec![MemoryFrame::Buffer(JPEG_420.to_vec())]),
    );
    let mut cam = camera(&tree, &io);
    let (sink, rx) = make_sink();
    cam.start(&CameraChoice::Default, target(1920, 1080, 30), sink)
        .expect("starts");
    assert_eq!(io.asked_format(), Some((fourcc(b"MJPG"), 1920, 1080)));
    let frame = next_frame(&rx, Duration::from_secs(10)).expect("an MJPEG frame");
    assert_eq!((frame.width, frame.height), (1920, 1080));
    assert!(matches!(frame.data, FrameData::I420 { .. }));
    cam.stop();
    assert_eq!(io.open_now(), 0);
}

#[test]
fn bad_mjpeg_frame_is_dropped_and_counted() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    let mut device = webcam(vec![
        MemoryFrame::Buffer(b"not a jpeg at all".to_vec()),
        // Start and end of image, nothing between.
        MemoryFrame::Buffer(vec![0xff, 0xd8, 0xff, 0xd9]),
        MemoryFrame::Flagged(JPEG_420.to_vec()),
        MemoryFrame::Buffer(JPEG_420.to_vec()),
    ]);
    device.repeat = false;
    io.add(tree.dev("video0"), device);
    let mut camera = camera(&tree, &io);
    let (sink, rx) = make_sink();
    camera
        .start(&CameraChoice::Default, target(1920, 1080, 30), sink)
        .expect("starts");
    let mut outputs = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(CameraOutput::Frame(frame)) => {
                outputs.push(format!("frame {}x{}", frame.width, frame.height));
                break;
            }
            Ok(CameraOutput::Error(_)) => outputs.push("error".into()),
            Ok(CameraOutput::Started { .. }) => outputs.push("started".into()),
            Ok(other) => outputs.push(format!("{other:?}")),
            Err(_) => {}
        }
    }
    // One `Error` for the first frame that does not decode, not one per frame; the good
    // frame after the bad ones still arrives.
    assert_eq!(outputs, ["started", "error", "frame 1920x1080"]);
    assert_eq!(camera.dropped_frames(), 3, "two undecodable, one flagged");
    camera.stop();
}

#[test]
fn enodev_mid_stream_is_device_lost() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    let mut device = webcam(vec![
        MemoryFrame::Buffer(yuyv(640, 360, 90)),
        MemoryFrame::Errno(ENODEV),
    ]);
    device.repeat = false;
    io.add(tree.dev("video0"), device);
    let mut camera = camera(&tree, &io);
    let (mut inner, rx) = make_sink();
    let probe = io.clone();
    let (closed_tx, closed_rx) = channel();
    let sink: CameraSink = Box::new(move |out| {
        if matches!(out, CameraOutput::Ended(_)) {
            // Closed before it is reported.
            let _ = closed_tx.send(probe.open_now());
        }
        inner(out);
    });
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("starts");
    assert!(next_frame(&rx, Duration::from_secs(30)).is_some());
    assert!(matches!(
        next_event(&rx, Duration::from_secs(30)),
        Some(CameraOutput::Ended(CameraEnd::DeviceLost))
    ));
    assert_eq!(closed_rx.recv_timeout(Duration::from_secs(30)), Ok(0));
    // Nothing follows `Ended`, and a new session may start.
    assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    let (sink, _rx) = make_sink();
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("starts again after a loss");
    camera.stop();
    assert_eq!(io.open_now(), 0);
}

#[test]
fn other_errors_mid_stream_end_the_session() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    let mut device = webcam(vec![MemoryFrame::Errno(5)]);
    device.repeat = false;
    io.add(tree.dev("video0"), device);
    let mut camera = camera(&tree, &io);
    let (sink, rx) = make_sink();
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("starts");
    assert!(matches!(
        next_event(&rx, Duration::from_secs(30)),
        Some(CameraOutput::Started { .. })
    ));
    match next_event(&rx, Duration::from_secs(30)) {
        Some(CameraOutput::Error(text)) => assert!(text.contains("EIO"), "{text}"),
        other => panic!("expected Error, got {other:?}"),
    }
    assert!(matches!(
        next_event(&rx, Duration::from_secs(30)),
        Some(CameraOutput::Ended(CameraEnd::DeviceLost))
    ));
    assert_eq!(io.open_now(), 0);
}

#[test]
fn stop_closes_descriptor_before_returning() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    io.add(
        tree.dev("video0"),
        webcam(vec![MemoryFrame::Buffer(yuyv(640, 360, 50))]),
    );
    let mut camera = camera(&tree, &io);
    let (sink, rx) = make_sink();
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("starts");
    assert!(next_frame(&rx, Duration::from_secs(30)).is_some());
    assert_eq!(io.open_now(), 1);
    assert_eq!(io.streaming_now(), 1);
    camera.stop();
    assert_eq!(io.open_now(), 0, "stop returned with the device open");
    assert_eq!(io.streaming_now(), 0);
    // The sink was dropped with the session: nothing after stop, no `Ended` for it.
    loop {
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(CameraOutput::Frame(_)) => continue,
            Ok(other) => panic!("{other:?} after stop"),
            Err(e) => {
                assert_eq!(e, std::sync::mpsc::RecvTimeoutError::Disconnected);
                break;
            }
        }
    }
    camera.stop();
    assert_eq!(io.opened(), 1);
}

#[test]
fn drop_closes_the_device() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    io.add(
        tree.dev("video0"),
        webcam(vec![MemoryFrame::Buffer(yuyv(640, 360, 50))]),
    );
    let mut camera = camera(&tree, &io);
    let (sink, _rx) = make_sink();
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("starts");
    drop(camera);
    assert_eq!(io.open_now(), 0);
}

#[test]
fn busy_at_streamon_closes_descriptor() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    let mut device = webcam(vec![MemoryFrame::Buffer(yuyv(640, 360, 50))]);
    device.fail_stream_on = Some(EBUSY);
    io.add(tree.dev("video0"), device);
    let mut camera = camera(&tree, &io);
    let (sink, rx) = make_sink();
    assert_eq!(
        camera.start(&CameraChoice::Default, target(640, 360, 30), sink),
        Err(CameraError::Busy)
    );
    assert_eq!(io.opened(), 1);
    assert_eq!(io.open_now(), 0, "start returned with the device open");
    assert!(
        matches!(
            rx.recv_timeout(Duration::from_millis(100)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        ),
        "the sink of a failed start is dropped unused"
    );
}

#[test]
fn errors_before_the_first_frame_are_mapped() {
    let tree = Tree::new();
    let cases = [
        ("open", EACCES, CameraError::NotAllowed),
        ("open", ENOENT, CameraError::NotFound),
        ("set_format", EBUSY, CameraError::Busy),
        ("set_interval", EBUSY, CameraError::Busy),
        ("stream_on", EPERM, CameraError::NotAllowed),
    ];
    for (step, errno, expected) in cases {
        let io = MemoryIo::new();
        let mut device = webcam(Vec::new());
        match step {
            "open" => device.fail_open = Some(errno),
            "set_format" => device.fail_set_format = Some(errno),
            "set_interval" => device.fail_set_interval = Some(errno),
            _ => device.fail_stream_on = Some(errno),
        }
        io.add(tree.dev("video0"), device);
        let mut camera = camera(&tree, &io);
        let (sink, _rx) = make_sink();
        assert_eq!(
            camera.start(&CameraChoice::Default, target(640, 360, 30), sink),
            Err(expected),
            "{step}"
        );
        assert_eq!(io.open_now(), 0, "{step}");
    }
}

#[test]
fn a_driver_without_frame_rates_still_starts() {
    // `VIDIOC_S_PARM` is optional for a driver (`ENOTTY`): the mode's rate is assumed.
    let tree = Tree::new();
    let io = MemoryIo::new();
    let mut device = webcam(vec![MemoryFrame::Buffer(yuyv(640, 360, 50))]);
    device.fail_set_interval = Some(25);
    io.add(tree.dev("video0"), device);
    let mut camera = camera(&tree, &io);
    let (sink, rx) = make_sink();
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("starts");
    assert!(matches!(
        next_event(&rx, Duration::from_secs(30)),
        Some(CameraOutput::Started {
            width: 640,
            height: 360,
            fps: 30
        })
    ));
    camera.stop();
}

#[test]
fn not_a_capture_node_is_reported_when_chosen() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    let mut device = webcam(Vec::new());
    device.capabilities = CAP_META_CAPTURE | CAP_STREAMING;
    io.add(tree.dev("video0"), device);
    let mut camera = camera(&tree, &io);
    let (sink, _rx) = make_sink();
    assert_eq!(
        camera.start(&CameraChoice::Default, target(640, 360, 30), sink),
        Err(CameraError::Backend("not a video capture device".into()))
    );
    assert_eq!(io.opened(), 1);
    assert_eq!(io.open_now(), 0);
}

#[test]
fn no_usable_mode_is_a_backend_error() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    let h264 = PixelLayout::from_fourcc(fourcc(b"H264"));
    io.add(
        tree.dev("video0"),
        MemoryDevice::webcam(&[mode(h264, 1280, 720, 30)]),
    );
    let mut camera = camera(&tree, &io);
    let (sink, _rx) = make_sink();
    assert_eq!(
        camera.start(&CameraChoice::Default, target(640, 360, 30), sink),
        Err(CameraError::Backend(
            "the camera offers no usable mode".into()
        ))
    );
    assert_eq!(io.open_now(), 0);
}

#[test]
fn forbidden_env_refuses_before_open() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    io.add(tree.dev("video0"), webcam(Vec::new()));
    io.forbid(Some(OsStr::new("1")));
    let mut camera = camera(&tree, &io);
    let (sink, _rx) = make_sink();
    assert_eq!(
        camera.start(&CameraChoice::Default, target(640, 360, 30), sink),
        Err(CameraError::Unsupported(
            "forbidden by FLUXER_CAMERA_FORBID".into()
        ))
    );
    assert_eq!(
        camera.modes(&CameraChoice::Default),
        Err(CameraError::Unsupported(
            "forbidden by FLUXER_CAMERA_FORBID".into()
        )),
        "asking the modes opens the device, so it is refused too"
    );
    assert_eq!(io.opened(), 0);
    // Listing opens nothing and is not affected.
    assert_eq!(camera.list().map(|l| l.len()), Ok(2));
}

#[test]
fn real_back_end_refuses_under_the_switch() {
    // Only meaningful (and only run) under the switch, as `cargo xtask ci` sets it: then the
    // real back end refuses before anything is opened. Without it, this test does nothing,
    // so that it can never reach a camera.
    if flaxative_capture::camera::forbidden().is_none() {
        return;
    }
    let mut camera = V4l2Camera::new();
    let (sink, _rx) = make_sink();
    assert_eq!(
        camera.start(&CameraChoice::Default, target(640, 360, 30), sink),
        Err(CameraError::Unsupported(
            "forbidden by FLUXER_CAMERA_FORBID".into()
        ))
    );
    assert!(matches!(
        camera.modes(&CameraChoice::Default),
        Err(CameraError::Unsupported(_))
    ));
}

#[test]
fn device_is_chosen_by_id_and_unknown_ids_are_not_found() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    io.add(tree.dev("video0"), webcam(Vec::new()));
    let mut loopback = webcam(vec![MemoryFrame::Buffer(yuyv(640, 360, 70))]);
    loopback.formats.truncate(1);
    io.add(tree.dev("video2"), loopback);
    let mut camera = camera(&tree, &io);
    let ids: Vec<String> = camera.list().unwrap().into_iter().map(|d| d.id).collect();
    let (sink, rx) = make_sink();
    camera
        .start(
            &CameraChoice::Device(ids[1].clone()),
            target(640, 360, 30),
            sink,
        )
        .expect("starts the second camera");
    assert_eq!(io.opened_nodes(), [tree.dev("video2")]);
    assert!(next_frame(&rx, Duration::from_secs(30)).is_some());
    camera.stop();
    let (sink, _rx) = make_sink();
    assert_eq!(
        camera.start(
            &CameraChoice::Device("/dev/v4l/by-id/gone".into()),
            target(640, 360, 30),
            sink
        ),
        Err(CameraError::NotFound)
    );
    assert_eq!(io.opened(), 1);
}

#[test]
fn second_start_is_already_started() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    io.add(
        tree.dev("video0"),
        webcam(vec![MemoryFrame::Buffer(yuyv(640, 360, 50))]),
    );
    let mut camera = camera(&tree, &io);
    let (sink, _rx) = make_sink();
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("starts");
    let (sink, _rx2) = make_sink();
    assert_eq!(
        camera.start(&CameraChoice::Default, target(640, 360, 30), sink),
        Err(CameraError::AlreadyStarted)
    );
    assert_eq!(io.opened(), 1);
    camera.stop();
}

#[test]
fn modes_opens_and_closes_without_streaming() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    let modes = [
        mode(PixelLayout::Yuyv, 640, 480, 30),
        mode(PixelLayout::Yuyv, 640, 480, 15),
        mode(PixelLayout::Mjpeg, 1920, 1080, 60),
        // A capture card's odd mode: listed as it is.
        mode(PixelLayout::Uyvy, 1366, 768, 50),
    ];
    io.add(tree.dev("video0"), MemoryDevice::webcam(&modes));
    let mut camera = camera(&tree, &io);
    let mut listed = camera.modes(&CameraChoice::Default).expect("modes");
    listed.sort_by_key(|m| (m.width, m.interval.denominator));
    let mut expected = modes.to_vec();
    expected.sort_by_key(|m| (m.width, m.interval.denominator));
    assert_eq!(listed, expected);
    assert_eq!(io.opened(), 1);
    assert_eq!(io.open_now(), 0);
    assert_eq!(io.stream_ons(), 0, "asking the modes streamed");
}

#[test]
fn stall_is_reported_once_and_resumed() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    let mut device = webcam(vec![
        MemoryFrame::Buffer(yuyv(640, 360, 50)),
        MemoryFrame::Silence(Duration::from_millis(900)),
        MemoryFrame::Buffer(yuyv(640, 360, 60)),
    ]);
    device.repeat = false;
    io.add(tree.dev("video0"), device);
    let mut camera = camera(&tree, &io);
    let (sink, rx) = make_sink();
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("starts");
    let mut events = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && events.len() < 5 {
        if let Ok(out) = rx.recv_timeout(Duration::from_millis(50)) {
            events.push(match out {
                CameraOutput::Started { .. } => "started",
                CameraOutput::Frame(_) => "frame",
                CameraOutput::Stalled => "stalled",
                CameraOutput::Resumed => "resumed",
                CameraOutput::Ended(_) => "ended",
                CameraOutput::Error(_) => "error",
            });
        }
    }
    assert_eq!(events, ["started", "frame", "stalled", "resumed", "frame"]);
    camera.stop();
}

#[test]
fn frames_faster_than_the_target_are_paced() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    let mut device = MemoryDevice::webcam(&[mode(PixelLayout::Yuyv, 320, 180, 100)]);
    device.frames = vec![MemoryFrame::Buffer(yuyv(320, 180, 50))];
    device.frame_every = Duration::from_millis(10);
    io.add(tree.dev("video0"), device);
    let mut camera = camera(&tree, &io);
    let (sink, rx) = make_sink();
    camera
        .start(&CameraChoice::Default, target(320, 180, 10), sink)
        .expect("starts");
    let started = Instant::now();
    let mut frames = 0;
    while started.elapsed() < Duration::from_millis(1000) {
        if let Ok(CameraOutput::Frame(_)) = rx.recv_timeout(Duration::from_millis(20)) {
            frames += 1;
        }
    }
    camera.stop();
    // 100 fps delivered, 10 fps asked: about ten frames in a second, never a hundred.
    assert!((1..=20).contains(&frames), "{frames} frames");
}

#[test]
fn watch_fires_on_plug_and_unplug() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    let mut camera = camera(&tree, &io);
    camera.set_watch_interval(Duration::from_millis(20));
    let (tx, rx) = channel();
    camera
        .watch(Box::new(move || {
            let _ = tx.send(());
        }))
        .expect("watch");
    assert!(
        rx.recv_timeout(Duration::from_millis(200)).is_err(),
        "fired without a change"
    );
    tree.node("video4", "USB Capture HDMI\n", Some(0));
    assert!(rx.recv_timeout(Duration::from_secs(30)).is_ok(), "plug");
    tree.remove("video4");
    assert!(rx.recv_timeout(Duration::from_secs(30)).is_ok(), "unplug");
    // A metadata node appearing changes no listing.
    tree.node("video5", "USB Capture HDMI\n", Some(1));
    assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    assert_eq!(io.opened(), 0, "watching opened a device");
    drop(camera);
    tree.node("video6", "Another\n", Some(0));
    assert!(
        rx.recv_timeout(Duration::from_millis(200)).is_err(),
        "fired after the capturer was dropped"
    );
}

#[test]
fn second_watch_replaces_the_first() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    let mut camera = camera(&tree, &io);
    camera.set_watch_interval(Duration::from_millis(20));
    let (first_tx, first_rx) = channel();
    let (second_tx, second_rx) = channel();
    camera
        .watch(Box::new(move || {
            let _ = first_tx.send(());
        }))
        .unwrap();
    camera
        .watch(Box::new(move || {
            let _ = second_tx.send(());
        }))
        .unwrap();
    tree.node("video4", "USB Capture HDMI\n", Some(0));
    assert!(second_rx.recv_timeout(Duration::from_secs(30)).is_ok());
    assert!(first_rx.recv_timeout(Duration::from_millis(100)).is_err());
}

#[test]
fn capabilities_without_streaming_are_refused() {
    let tree = Tree::new();
    let io = MemoryIo::new();
    let mut device = webcam(Vec::new());
    device.capabilities = CAP_VIDEO_CAPTURE;
    io.add(tree.dev("video0"), device);
    let mut camera = camera(&tree, &io);
    let (sink, _rx) = make_sink();
    assert_eq!(
        camera.start(&CameraChoice::Default, target(640, 360, 30), sink),
        Err(CameraError::Backend("not a video capture device".into()))
    );
    assert_eq!(io.open_now(), 0);
}
