//! The Media Foundation camera back end's logic (Camera 11, spec §5.2, §7, §11, §13), on
//! every OS: `MfCamera` over the in-memory `MemoryIo`, which stands for the Media Foundation
//! calls (enumeration, activation, the source reader) and counts every object the real
//! implementation would have to release. No device is listed, activated or read: the real
//! implementation only compiles on Windows, and `tests/camera_real_win.rs` (ignored, Charles
//! only) is its device test.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use flaxative_capture::camera::format::{FrameInterval, PixelLayout};
use flaxative_capture::camera::media_foundation::memory::{
    MemoryCounters, MemoryDevice, MemoryIo, MemoryRead, MfStep,
};
use flaxative_capture::camera::media_foundation::{
    MfCamera, MfType, RELEASE_WAIT, fourcc, frame_from_buffer,
};
use flaxative_capture::camera::{
    CameraCapturer, CameraChoice, CameraEnd, CameraError, CameraOutput, CameraSink, CameraTarget,
};
use flaxative_video::FrameData;

const E_ACCESSDENIED: i32 = 0x8007_0005_u32 as i32;
const PREEMPTED: i32 = 0xC00D_3EA3_u32 as i32;
const INVALIDATED: i32 = 0xC00D_3EA2_u32 as i32;
const E_FAIL: i32 = 0x8000_4005_u32 as i32;

const WEBCAM: &str = r"\\?\usb#vid_046d&pid_0825&mi_00#7&1a2b3c4d&0&0000#{e5323777-f976-4f5b-9b55-b94699c46e44}\global";
const CARD: &str = r"\\?\usb#vid_0fd9&pid_0066#0001#{65e8773d-8f56-11d0-a3b9-00a0c9223196}\global";

fn target(width: u32, height: u32, fps: u32) -> CameraTarget {
    CameraTarget { width, height, fps }
}

/// A webcam (NV12 output supported) and a capture card offering YUY2 1080p60 only.
fn io() -> MemoryIo {
    let io = MemoryIo::new();
    io.add_device(MemoryDevice::webcam("Integrated Camera", WEBCAM));
    io.add_device(MemoryDevice::new(
        "Game Capture HD60 S (0fd9:0066)",
        CARD,
        vec![MfType::new(
            fourcc(b"YUY2"),
            1920,
            1080,
            FrameInterval::fps(60),
        )],
    ));
    io.set_first_frame_wait(Duration::from_millis(300));
    io
}

/// How long a start waits for a device held elsewhere before it is refused busy (#1262), set
/// only around the starts that must be refused: the same wait bounds a stop's wait for its
/// capture thread, and under load a thread can take longer than this to release, which stop
/// then leaves to it (#1325). Everything else keeps [`RELEASE_WAIT`].
const BUSY_WAIT: Duration = Duration::from_millis(300);

fn camera(io: &MemoryIo) -> MfCamera<MemoryIo> {
    let mut camera = MfCamera::with_io(io.clone());
    camera.set_stall_after(Duration::from_millis(150));
    camera
}

/// A sink that forwards every output with how many sources were alive when it arrived, and
/// a flag set when the sink is dropped.
fn make_sink(io: &MemoryIo) -> (CameraSink, Receiver<(CameraOutput, usize)>, Arc<AtomicBool>) {
    struct Dropped(Arc<AtomicBool>);
    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let (tx, rx) = channel();
    let dropped = Arc::new(AtomicBool::new(false));
    let guard = Dropped(dropped.clone());
    let io = io.clone();
    (
        Box::new(move |out| {
            let _ = &guard;
            let _ = tx.send((out, io.counters().sources_alive));
        }),
        rx,
        dropped,
    )
}

/// Everything that arrives within `window`.
fn collect(rx: &Receiver<(CameraOutput, usize)>, window: Duration) -> Vec<(CameraOutput, usize)> {
    let deadline = Instant::now() + window;
    let mut out = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return out;
        }
        match rx.recv_timeout(left) {
            Ok(o) => out.push(o),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return out,
        }
    }
}

/// The first output matching `want`, within 5 s.
fn wait_for(
    rx: &Receiver<(CameraOutput, usize)>,
    want: impl Fn(&CameraOutput) -> bool,
) -> (CameraOutput, usize) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(o) if want(&o.0) => return o,
            Ok(_) => {}
            Err(e) => panic!("no matching output within 5 s: {e:?}"),
        }
    }
}

fn is_frame(o: &CameraOutput) -> bool {
    matches!(o, CameraOutput::Frame(_))
}

fn assert_all_released(counters: &MemoryCounters) {
    assert_eq!(
        counters.sources_alive, 0,
        "a source is still alive: {counters:?}"
    );
    assert_eq!(
        counters.threads_alive, 0,
        "COM is still initialised: {counters:?}"
    );
    assert_eq!(
        counters.locks_alive, 0,
        "a buffer is still locked: {counters:?}"
    );
    assert_eq!(
        counters.watches_alive, 0,
        "a notification is registered: {counters:?}"
    );
}

#[test]
fn list_activates_nothing() {
    let io = io();
    io.add_device(MemoryDevice::webcam(WEBCAM, r"\\?\root#image#0000"));
    let mut camera = camera(&io);
    let devices = camera.list().expect("list");
    let names: Vec<&str> = devices.iter().map(|d| d.name.as_str()).collect();
    let ids: Vec<&str> = devices.iter().map(|d| d.id.as_str()).collect();
    // Cleaned as the original cleans its labels: the USB suffix goes, a path is "Camera".
    assert_eq!(
        names,
        ["Integrated Camera", "Game Capture HD60 S", "Camera"]
    );
    assert_eq!(ids, [WEBCAM, CARD, r"\\?\root#image#0000"]);
    let counters = io.counters();
    assert_eq!(counters.enumerations, 1);
    assert_eq!(counters.activations, 0);
    assert_eq!(counters.thread_inits, 0);
    assert_all_released(&counters);
    // A failed enumeration is the table's error, and still activates nothing.
    io.fail_once(MfStep::Enumerate, E_ACCESSDENIED);
    assert_eq!(camera.list(), Err(CameraError::NotAllowed));
    assert_eq!(io.counters().activations, 0);
}

/// A 6 × 4 NV12 picture with distinct bytes, tightly packed: Y rows then UV rows.
fn nv12_tight() -> (Vec<u8>, u32, u32) {
    let (w, h) = (6u32, 4u32);
    let mut data = Vec::new();
    for row in 0..h {
        for col in 0..w {
            data.push((16 + row * 30 + col * 4) as u8);
        }
    }
    for row in 0..h / 2 {
        for col in 0..w / 2 {
            data.push((60 + row * 40 + col * 10) as u8); // U
            data.push((200 - row * 40 - col * 10) as u8); // V
        }
    }
    (data, w, h)
}

/// `rows` of `width` bytes, each padded to `stride` with 0xEE, in the given order.
fn padded(rows: &[&[u8]], stride: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for row in rows {
        out.extend_from_slice(row);
        out.resize(out.len() + stride - row.len(), 0xEE);
    }
    out
}

/// The I420 planes of a frame, without stride padding.
fn planes(frame: &flaxative_video::VideoFrame) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let FrameData::I420 { y, u, v, strides } = &frame.data else {
        panic!("not I420");
    };
    let (w, h) = (frame.width as usize, frame.height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let take = |plane: &[u8], stride: u32, width: usize, rows: usize| {
        (0..rows)
            .flat_map(|r| plane[r * stride as usize..r * stride as usize + width].to_vec())
            .collect::<Vec<u8>>()
    };
    (
        take(y, strides[0], w, h),
        take(u, strides[1], cw, ch),
        take(v, strides[2], cw, ch),
    )
}

#[test]
fn nv12_with_stride_and_negative_height() {
    let (tight, w, h) = nv12_tight();
    let expected = frame_from_buffer(PixelLayout::Nv12, w, h, w as i32, &tight, 7).expect("tight");
    assert_eq!(
        (expected.width, expected.height, expected.timestamp_us),
        (6, 4, 7)
    );
    let (ey, eu, ev) = planes(&expected);
    assert_eq!(&ey[..6], &tight[..6]);
    assert_eq!(eu[0], 60);
    assert_eq!(ev[0], 200);

    let y_rows: Vec<&[u8]> = tight[..24].chunks(6).collect();
    let uv_rows: Vec<&[u8]> = tight[24..].chunks(6).collect();

    // A stride longer than a row (padding at the end of each row, both planes).
    let mut top_down = padded(&y_rows, 8);
    top_down.extend(padded(&uv_rows, 8));
    let frame = frame_from_buffer(PixelLayout::Nv12, w, h, 8, &top_down, 7).expect("padded");
    assert_eq!(planes(&frame), (ey.clone(), eu.clone(), ev.clone()));

    // A negative stride: a bottom-up image, each plane's last row first in memory.
    let mut bottom_up = padded(&y_rows.iter().rev().copied().collect::<Vec<_>>(), 8);
    bottom_up.extend(padded(
        &uv_rows.iter().rev().copied().collect::<Vec<_>>(),
        8,
    ));
    let frame = frame_from_buffer(PixelLayout::Nv12, w, h, -8, &bottom_up, 7).expect("bottom-up");
    assert_eq!(planes(&frame), (ey, eu, ev));

    // Stride 0 is "the type did not say": the layout's minimum (the width for NV12).
    let frame = frame_from_buffer(PixelLayout::Nv12, w, h, 0, &tight, 7).expect("default");
    assert_eq!(frame.width, 6);

    // Too short a buffer is an error, never a panic, whatever the stride's sign.
    assert!(frame_from_buffer(PixelLayout::Nv12, w, h, -8, &bottom_up[..30], 7).is_err());
    assert!(frame_from_buffer(PixelLayout::Nv12, w, h, 8, &top_down[..30], 7).is_err());
    assert!(frame_from_buffer(PixelLayout::Nv12, w, h, -3, &bottom_up, 7).is_err());
}

#[test]
fn packed_bottom_up_is_flipped() {
    // YUY2, 2 × 2: two macropixels, one per row.
    let top = [10u8, 128, 20, 128];
    let bottom = [200u8, 128, 210, 128];
    let mut tight = top.to_vec();
    tight.extend(bottom);
    let mut flipped = bottom.to_vec();
    flipped.extend(top);
    let a = frame_from_buffer(PixelLayout::Yuyv, 2, 2, 4, &tight, 0).expect("top-down");
    let b = frame_from_buffer(PixelLayout::Yuyv, 2, 2, -4, &flipped, 0).expect("bottom-up");
    assert_eq!(planes(&a), planes(&b));
    assert_eq!(planes(&a).0, vec![10, 20, 200, 210]);
}

/// #999: an RGB type without a stated stride is a bottom-up DIB; with a positive stride it
/// is top-down.
#[test]
fn rgb_without_a_stride_is_bottom_up() {
    // RGB24 (B, G, R), 2 × 2: a white row over a black one.
    let white = [255u8; 6];
    let black = [0u8; 6];
    let mut bottom_up = black.to_vec();
    bottom_up.extend(white);
    let mut top_down = white.to_vec();
    top_down.extend(black);
    let a = frame_from_buffer(PixelLayout::Bgr24, 2, 2, 0, &bottom_up, 0).expect("bottom-up");
    let b = frame_from_buffer(PixelLayout::Bgr24, 2, 2, 6, &top_down, 0).expect("top-down");
    assert_eq!(planes(&a), planes(&b));
    assert_eq!(planes(&a).0, vec![235, 235, 16, 16]);
    // RGB32 is the D3D format 22 in the subtype.
    let rgb32 = MfType::new(22, 2, 2, FrameInterval::fps(30));
    assert_eq!(rgb32.layout(), PixelLayout::Bgrx);
    assert!(rgb32.mode().is_usable());
}

#[test]
fn media_types_become_modes() {
    let ntsc = MfType::new(
        fourcc(b"MJPG"),
        1280,
        720,
        FrameInterval {
            numerator: 1001,
            denominator: 30000,
        },
    );
    let mode = ntsc.mode();
    assert_eq!(mode.layout, PixelLayout::Mjpeg);
    assert_eq!((mode.width, mode.height), (1280, 720));
    assert!(mode.interval.reaches(30));
    // A subtype that is neither a FourCC nor an RGB D3DFORMAT number is listed but never
    // chosen (RGB32, 22, is read since #999).
    let unknown = MfType::new(23, 640, 480, FrameInterval::fps(30)).mode();
    assert!(!unknown.is_usable());
    // MF_MT_FRAME_RATE is frames per second as numerator/denominator.
    assert_eq!(
        MfType::from_attributes(
            fourcc(b"NV12"),
            (640 << 32) | 480,
            (30000 << 32) | 1001,
            None
        )
        .interval,
        FrameInterval {
            numerator: 1001,
            denominator: 30000
        }
    );
    // MF_MT_DEFAULT_STRIDE is a signed number stored in a UINT32.
    assert_eq!(
        MfType::from_attributes(
            fourcc(b"NV12"),
            (640 << 32) | 480,
            30 << 32 | 1,
            Some(-640i32 as u32)
        )
        .stride,
        -640
    );
}

#[test]
fn chooses_mode_and_reports_what_the_reader_gave() {
    let io = io();
    io.push_reads((0..3).map(|n| MemoryRead::frame_at_fps(n, 30)));
    let mut camera = camera(&io);
    let (sink, rx, _) = make_sink(&io);
    camera
        .start(&CameraChoice::Default, target(1280, 720, 30), sink)
        .expect("start");
    let (started, _) = wait_for(&rx, |o| matches!(o, CameraOutput::Started { .. }));
    let CameraOutput::Started { width, height, fps } = started else {
        unreachable!()
    };
    assert_eq!((width, height, fps), (1280, 720, 30));
    // `format::choose` over the webcam's native types: MJPG 1280×720@30 (index 2), then NV12.
    assert_eq!(io.selected_type(), Some(2));
    assert!(io.nv12_requested());
    let (frame, _) = wait_for(&rx, is_frame);
    let CameraOutput::Frame(frame) = frame else {
        unreachable!()
    };
    assert_eq!((frame.width, frame.height), (1280, 720));
    assert!(matches!(frame.data, FrameData::I420 { .. }));
    camera.stop();
    assert_all_released(&io.counters());
}

#[test]
fn larger_modes_are_fitted_never_cropped() {
    let io = io();
    io.push_reads((0..2).map(|n| MemoryRead::frame_at_fps(n, 60)));
    let mut camera = camera(&io);
    let (sink, rx, _) = make_sink(&io);
    // The capture card: 1080p60 YUY2 only, asked for 640×480 → fitted to 640×360.
    camera
        .start(
            &CameraChoice::Device(CARD.into()),
            target(640, 480, 30),
            sink,
        )
        .expect("start");
    let (started, _) = wait_for(&rx, |o| matches!(o, CameraOutput::Started { .. }));
    assert!(
        matches!(
            started,
            CameraOutput::Started {
                width: 640,
                height: 360,
                fps: 30
            }
        ),
        "{started:?}"
    );
    let (CameraOutput::Frame(frame), _) = wait_for(&rx, is_frame) else {
        unreachable!()
    };
    assert_eq!((frame.width, frame.height), (640, 360));
    camera.stop();
}

#[test]
fn nv12_refused_falls_back_to_native_decode() {
    let io = MemoryIo::new();
    io.set_first_frame_wait(Duration::from_millis(300));
    let mut device = MemoryDevice::new(
        "USB Video Device",
        WEBCAM,
        vec![MfType::new(
            fourcc(b"YUY2"),
            640,
            480,
            FrameInterval::fps(30),
        )],
    );
    device.nv12 = false;
    io.add_device(device);
    io.push_reads((0..2).map(|n| MemoryRead::frame_at_fps(n, 30)));
    let mut camera = camera(&io);
    let (sink, rx, _) = make_sink(&io);
    camera
        .start(&CameraChoice::Default, target(640, 480, 30), sink)
        .expect("start");
    assert!(io.nv12_requested());
    let (CameraOutput::Frame(frame), _) = wait_for(&rx, is_frame) else {
        unreachable!()
    };
    assert_eq!((frame.width, frame.height), (640, 480));
    camera.stop();
    assert_all_released(&io.counters());
}

#[test]
fn access_denied_is_not_allowed() {
    // At activation.
    let io = io();
    io.fail_once(MfStep::Activate, E_ACCESSDENIED);
    let mut camera = camera(&io);
    let (sink, _rx, dropped) = make_sink(&io);
    assert_eq!(
        camera.start(&CameraChoice::Default, target(640, 360, 30), sink),
        Err(CameraError::NotAllowed)
    );
    assert!(
        dropped.load(Ordering::SeqCst),
        "the sink outlived a failed start"
    );
    assert_all_released(&io.counters());

    // At the first read (the documentation does not say which call returns it).
    io.push_reads([MemoryRead::Fail(E_ACCESSDENIED)]);
    let (sink, rx, dropped) = make_sink(&io);
    assert_eq!(
        camera.start(&CameraChoice::Default, target(640, 360, 30), sink),
        Err(CameraError::NotAllowed)
    );
    assert!(dropped.load(Ordering::SeqCst));
    assert!(
        collect(&rx, Duration::from_millis(50)).is_empty(),
        "nothing is delivered"
    );
    assert_all_released(&io.counters());
}

#[test]
fn preempted_is_busy() {
    let io = io();
    let mut camera = camera(&io);
    // Refused "in use" for a moment (a device still being released, #1262): waited for.
    io.fail_once(MfStep::Activate, PREEMPTED);
    io.push_reads([MemoryRead::frame_at_fps(0, 30)]);
    let (sink, _rx, _) = make_sink(&io);
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("a moment's refusal is waited for");
    camera.stop();
    assert_all_released(&io.counters());
    // Held by another program beyond the release wait: busy, after a bounded wait.
    for _ in 0..1000 {
        io.fail_once(MfStep::Activate, PREEMPTED);
    }
    io.set_release_wait(BUSY_WAIT);
    let (sink, _rx, _) = make_sink(&io);
    let began = Instant::now();
    assert_eq!(
        camera.start(&CameraChoice::Default, target(640, 360, 30), sink),
        Err(CameraError::Busy)
    );
    assert!(began.elapsed() >= Duration::from_millis(250));
    assert!(began.elapsed() < Duration::from_secs(3));
    io.set_release_wait(RELEASE_WAIT);
    io.clear_fails();
    assert_all_released(&io.counters());

    // Taken by another program while capturing: the "in use" error, then the end, closed.
    io.push_reads([
        MemoryRead::frame_at_fps(0, 30),
        MemoryRead::frame_at_fps(1, 30),
        MemoryRead::Fail(PREEMPTED),
    ]);
    let (sink, rx, _) = make_sink(&io);
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("start");
    let (error, _) = wait_for(&rx, |o| matches!(o, CameraOutput::Error(_)));
    let CameraOutput::Error(text) = error else {
        unreachable!()
    };
    assert_eq!(text, CameraError::Busy.to_string());
    let (_, alive) = wait_for(&rx, |o| matches!(o, CameraOutput::Ended(_)));
    assert_eq!(alive, 0, "Ended before the source was released");
    camera.stop();
    assert_all_released(&io.counters());
}

#[test]
fn removed_is_device_lost() {
    let io = io();
    io.push_reads([
        MemoryRead::frame_at_fps(0, 30),
        MemoryRead::frame_at_fps(1, 30),
        MemoryRead::Fail(INVALIDATED),
    ]);
    let mut camera = camera(&io);
    let (sink, rx, dropped) = make_sink(&io);
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("start");
    let (end, alive) = wait_for(&rx, |o| matches!(o, CameraOutput::Ended(_)));
    assert!(matches!(end, CameraOutput::Ended(CameraEnd::DeviceLost)));
    assert_eq!(alive, 0, "Ended before the source was released");
    // Nothing follows, not even a stall, and the device can be started again.
    let after = collect(&rx, Duration::from_millis(300));
    assert!(after.is_empty(), "{after:?}");
    assert!(
        dropped.load(Ordering::SeqCst),
        "the sink outlived the session's end"
    );
    assert_all_released(&io.counters());

    // The reader's error flag and the end of the stream end the session the same way.
    for read in [MemoryRead::StreamError, MemoryRead::EndOfStream] {
        io.push_reads([MemoryRead::frame_at_fps(0, 30), read]);
        let (sink, rx, _) = make_sink(&io);
        camera
            .start(&CameraChoice::Default, target(640, 360, 30), sink)
            .expect("restart");
        let (end, alive) = wait_for(&rx, |o| matches!(o, CameraOutput::Ended(_)));
        assert!(matches!(end, CameraOutput::Ended(CameraEnd::DeviceLost)));
        assert_eq!(alive, 0);
    }
    camera.stop();
    assert_all_released(&io.counters());
}

#[test]
fn stop_cancels_the_read_and_releases_before_returning() {
    let io = io();
    io.push_reads((0..3).map(|n| MemoryRead::frame_at_fps(n, 30)));
    let mut camera = camera(&io);
    let (sink, rx, dropped) = make_sink(&io);
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("start");
    wait_for(&rx, is_frame);
    let deadline = Instant::now() + Duration::from_secs(5);
    while io.counters().reads_pending == 0 {
        assert!(Instant::now() < deadline, "no read is waiting");
        std::thread::sleep(Duration::from_millis(5));
    }
    // The script is spent: the reader blocks as a camera that sends nothing does, and stop
    // must still get it out: by cancelling the read (a flush), never by shutting the source
    // down under it (#1262); the capture thread shuts the source down itself.
    let counters = io.counters();
    assert_eq!(counters.sources_alive, 1);
    assert_eq!(counters.threads_alive, 1);
    camera.stop();
    let counters = io.counters();
    assert!(counters.flushes >= 1, "{counters:?}");
    assert!(counters.shutdowns >= 1);
    assert!(
        dropped.load(Ordering::SeqCst),
        "stop returned before dropping the sink"
    );
    assert_all_released(&counters);
    // Nothing is delivered after stop; stop again is a no-op.
    while let Ok((out, _)) = rx.try_recv() {
        assert!(!matches!(out, CameraOutput::Ended(_)), "stop is not an end");
    }
    let flushes = io.counters().flushes;
    camera.stop();
    assert_eq!(io.counters().flushes, flushes);
    // Dropping a running capturer stops it.
    io.push_reads([MemoryRead::frame_at_fps(0, 30)]);
    let (sink, rx, dropped) = make_sink(&io);
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("start");
    wait_for(&rx, is_frame);
    drop(camera);
    assert!(dropped.load(Ordering::SeqCst));
    assert_all_released(&io.counters());
}

#[test]
fn forbidden_env_refuses_before_activation() {
    let io = io();
    io.set_forbid_env(Some("1"));
    let mut camera = camera(&io);
    let (sink, _rx, dropped) = make_sink(&io);
    assert_eq!(
        camera.start(&CameraChoice::Default, target(640, 360, 30), sink),
        Err(CameraError::Unsupported(
            "forbidden by FLUXER_CAMERA_FORBID".into()
        ))
    );
    assert!(dropped.load(Ordering::SeqCst));
    let counters = io.counters();
    assert_eq!(counters.thread_inits, 0);
    assert_eq!(counters.enumerations, 0);
    assert_eq!(counters.activations, 0);
    // Listing is not affected: it opens nothing.
    assert_eq!(camera.list().expect("list").len(), 2);
    assert_eq!(io.counters().activations, 0);
    // "0" and empty do not forbid.
    io.set_forbid_env(Some("0"));
    io.push_reads([MemoryRead::frame_at_fps(0, 30)]);
    let (sink, _rx, _) = make_sink(&io);
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("not forbidden");
    camera.stop();
}

#[test]
fn com_wrappers_release_on_every_path() {
    let io = io();
    let mut camera = camera(&io);
    // A failure at each step of the start: nothing stays alive, COM is uninitialised.
    for step in [
        MfStep::InitThread,
        MfStep::Enumerate,
        MfStep::Activate,
        MfStep::NativeTypes,
        MfStep::Select,
        MfStep::OutputType,
    ] {
        io.fail_once(step, E_FAIL);
        let (sink, _rx, dropped) = make_sink(&io);
        let result = camera.start(&CameraChoice::Default, target(640, 360, 30), sink);
        assert_eq!(
            result,
            Err(CameraError::Backend(
                "Media Foundation error 0x80004005".into()
            )),
            "{step:?}"
        );
        assert!(dropped.load(Ordering::SeqCst), "{step:?}");
        assert_all_released(&io.counters());
    }
    // A refused NV12 output is not a failure: the native type is decoded instead.
    io.fail_once(MfStep::RequestNv12, E_FAIL);
    io.push_reads([MemoryRead::frame_at_fps(0, 30), MemoryRead::Fail(E_FAIL)]);
    let (sink, rx, _) = make_sink(&io);
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("start without NV12");
    // An unknown read error ends the session with the code, released.
    let (error, _) = wait_for(&rx, |o| matches!(o, CameraOutput::Error(_)));
    assert!(
        matches!(error, CameraOutput::Error(ref t) if t.contains("0x80004005")),
        "{error:?}"
    );
    let (_, alive) = wait_for(&rx, |o| matches!(o, CameraOutput::Ended(_)));
    assert_eq!(alive, 0);
    camera.stop();
    // A device with no usable type.
    let odd = MemoryIo::new();
    odd.add_device(MemoryDevice::new(
        "Odd",
        "odd",
        vec![MfType::new(
            fourcc(b"H264"),
            1920,
            1080,
            FrameInterval::fps(30),
        )],
    ));
    let mut odd_camera = MfCamera::with_io(odd.clone());
    let (sink, _rx, _) = make_sink(&odd);
    assert!(matches!(
        odd_camera.start(&CameraChoice::Default, target(640, 360, 30), sink),
        Err(CameraError::Backend(_))
    ));
    assert_all_released(&odd.counters());
    let counters = io.counters();
    assert_all_released(&counters);
    assert_eq!(counters.activations, counters.shutdowns, "{counters:?}");
}

#[test]
fn not_found_and_already_started_and_second_consumer() {
    let io = io();
    let mut camera = camera(&io);
    let (sink, _rx, _) = make_sink(&io);
    assert_eq!(
        camera.start(
            &CameraChoice::Device("gone".into()),
            target(640, 360, 30),
            sink
        ),
        Err(CameraError::NotFound)
    );
    assert_eq!(io.counters().activations, 0);
    // The symbolic link is matched without regard to case.
    io.push_reads([MemoryRead::frame_at_fps(0, 30)]);
    let (sink, _rx, _) = make_sink(&io);
    camera
        .start(
            &CameraChoice::Device(WEBCAM.to_uppercase()),
            target(640, 360, 30),
            sink,
        )
        .expect("start by id");
    let (sink, _rx2, _) = make_sink(&io);
    assert_eq!(
        camera.start(&CameraChoice::Default, target(640, 360, 30), sink),
        Err(CameraError::AlreadyStarted)
    );
    // A second capturer is refused the open device, without activating it.
    let mut other = MfCamera::with_io(io.clone());
    let (sink, _rx3, _) = make_sink(&io);
    io.set_release_wait(BUSY_WAIT);
    assert_eq!(
        other.start(
            &CameraChoice::Device(WEBCAM.into()),
            target(640, 360, 30),
            sink
        ),
        Err(CameraError::Busy)
    );
    io.set_release_wait(RELEASE_WAIT);
    assert_eq!(io.counters().activations, 1);
    // But not the other device.
    io.push_reads([MemoryRead::frame_at_fps(0, 30)]);
    let (sink, _rx4, _) = make_sink(&io);
    other
        .start(
            &CameraChoice::Device(CARD.into()),
            target(640, 360, 30),
            sink,
        )
        .expect("the other device");
    camera.stop();
    other.stop();
    assert_all_released(&io.counters());

    let empty = MemoryIo::new();
    let mut none = MfCamera::with_io(empty.clone());
    let (sink, _rx, _) = make_sink(&empty);
    assert_eq!(
        none.start(&CameraChoice::Default, target(640, 360, 30), sink),
        Err(CameraError::NotFound)
    );
    assert_eq!(none.list(), Ok(Vec::new()));
}

#[test]
fn paces_to_the_target_rate() {
    let io = MemoryIo::new();
    io.add_device(MemoryDevice::new(
        "Capture card",
        CARD,
        vec![MfType::new(
            fourcc(b"YUY2"),
            640,
            360,
            FrameInterval::fps(60),
        )],
    ));
    // One second of a 60 fps capture card, asked for 30 fps. The pace follows the samples'
    // time stamps, not the wall clock: the script delivers them as fast as it can.
    io.push_reads((0..60).map(|n| MemoryRead::frame_at_fps(n, 60)));
    let mut camera = camera(&io);
    let (sink, rx, _) = make_sink(&io);
    camera
        .start(
            &CameraChoice::Device(CARD.into()),
            target(640, 360, 30),
            sink,
        )
        .expect("start");
    let mut frames = 0;
    // Until the script is spent and the stall is reported.
    loop {
        let (out, _) = wait_for(&rx, |_| true);
        match out {
            CameraOutput::Frame(_) => frames += 1,
            CameraOutput::Stalled => break,
            _ => {}
        }
    }
    camera.stop();
    assert!((29..=31).contains(&frames), "{frames} frames delivered");
}

#[test]
fn stall_is_reported_once_then_resumed() {
    let io = io();
    io.push_reads([MemoryRead::frame_at_fps(0, 30)]);
    let mut camera = camera(&io);
    let (sink, rx, _) = make_sink(&io);
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("start");
    wait_for(&rx, is_frame);
    wait_for(&rx, |o| matches!(o, CameraOutput::Stalled));
    let more = collect(&rx, Duration::from_millis(400));
    assert!(
        !more.iter().any(|(o, _)| matches!(o, CameraOutput::Stalled)),
        "Stalled twice"
    );
    io.push_reads([MemoryRead::frame_at_fps(1, 30)]);
    let (resumed, _) = wait_for(&rx, |o| !matches!(o, CameraOutput::Stalled));
    assert!(matches!(resumed, CameraOutput::Resumed), "{resumed:?}");
    wait_for(&rx, is_frame);
    camera.stop();
    assert_all_released(&io.counters());
}

#[test]
fn a_camera_silent_at_start_still_starts() {
    let io = io();
    // No frame at all: start returns once the first frame wait is over, Started first.
    let mut camera = camera(&io);
    let (sink, rx, _) = make_sink(&io);
    let began = Instant::now();
    camera
        .start(&CameraChoice::Default, target(640, 360, 30), sink)
        .expect("start");
    assert!(began.elapsed() >= Duration::from_millis(250));
    let (first, _) = wait_for(&rx, |_| true);
    assert!(matches!(first, CameraOutput::Started { .. }), "{first:?}");
    camera.stop();
    assert_all_released(&io.counters());
}

#[test]
fn modes_lists_every_native_type_and_closes() {
    let io = io();
    let mut camera = camera(&io);
    let modes = camera.modes(&CameraChoice::Default).expect("modes");
    assert_eq!(modes.len(), 4);
    assert!(
        modes
            .iter()
            .any(|m| m.layout == PixelLayout::Mjpeg && m.width == 1920)
    );
    let card = camera
        .modes(&CameraChoice::Device(CARD.into()))
        .expect("card modes");
    assert_eq!((card[0].width, card[0].height), (1920, 1080));
    assert!(card[0].interval.reaches(60));
    let counters = io.counters();
    assert_eq!(counters.activations, 2);
    assert_all_released(&counters);
}

#[test]
fn watch_fires_once_per_burst_and_unregisters() {
    let io = io();
    let mut camera = camera(&io);
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    camera
        .watch(Box::new(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        }))
        .expect("watch");
    assert_eq!(io.counters().watches_alive, 1);
    // One plug: two notifications (KSCATEGORY_CAPTURE and KSCATEGORY_VIDEO_CAMERA).
    io.plug(MemoryDevice::webcam("USB Camera", "usb"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while calls.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(io.counters().activations, 0);
    // A second watch replaces the first.
    camera.watch(Box::new(|| {})).expect("watch again");
    assert_eq!(io.counters().watches_alive, 1);
    drop(camera);
    assert_all_released(&io.counters());
}
