//! The Media Foundation camera releases its device whenever a capture stops, so that it can
//! start again (#1262: on Windows the camera worked once and then not until the app was
//! restarted). Over the strict in-memory `MemoryIo` (see its module documentation): a device
//! is held until its source is shut down and its reader released, a pending read ends only
//! with a sample or a flush, and a source shut down while a read is pending leaves that read
//! blocked. Every step runs under a time limit: a capturer that cannot stop fails the test
//! instead of hanging it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use flaxative_capture::camera::format::FrameInterval;
use flaxative_capture::camera::media_foundation::memory::{
    MemoryCounters, MemoryDevice, MemoryIo, MemoryRead,
};
use flaxative_capture::camera::media_foundation::{MfCamera, MfType, fourcc};
use flaxative_capture::camera::{
    CameraCapturer, CameraChoice, CameraError, CameraOutput, CameraSink, CameraTarget,
};

const WEBCAM: &str = r"\\?\usb#vid_046d&pid_0825&mi_00#7&1a2b3c4d&0&0000#{e5323777-f976-4f5b-9b55-b94699c46e44}\global";
const CARD: &str = r"\\?\usb#vid_0fd9&pid_0066#0001#{65e8773d-8f56-11d0-a3b9-00a0c9223196}\global";
const E_FAIL: i32 = 0x8000_4005_u32 as i32;

/// How long one step (a start, a stop) may take before the test calls it hung.
const STEP_LIMIT: Duration = Duration::from_secs(8);

/// A running webcam (a frame every 33 ms once the script is spent) and a capture card.
fn live_io() -> MemoryIo {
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
    io.set_live(Some(Duration::from_millis(33)));
    io.set_first_frame_wait(Duration::from_millis(300));
    io
}

fn capturer(io: &MemoryIo) -> MfCamera<MemoryIo> {
    let mut camera = MfCamera::with_io(io.clone());
    camera.set_stall_after(Duration::from_secs(2));
    camera
}

fn preview() -> CameraTarget {
    CameraTarget {
        width: 640,
        height: 360,
        fps: 30,
    }
}

fn hd() -> CameraTarget {
    CameraTarget {
        width: 1280,
        height: 720,
        fps: 30,
    }
}

fn sink() -> (CameraSink, Receiver<CameraOutput>) {
    let (tx, rx) = channel();
    (
        Box::new(move |out| {
            let _ = tx.send(out);
        }),
        rx,
    )
}

/// Runs `f` on a thread of its own and returns what it returns, or fails the test when it
/// does not end within `limit` (the thread is left behind, blocked).
fn within<T: Send + 'static>(
    what: &str,
    limit: Duration,
    f: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(limit)
        .unwrap_or_else(|_| panic!("{what} did not return within {limit:?}"))
}

/// Starts `camera` on `choice` at `target` under the time limit, and waits for a frame.
fn start_and_see_a_frame(
    camera: MfCamera<MemoryIo>,
    choice: CameraChoice,
    target: CameraTarget,
) -> (MfCamera<MemoryIo>, Result<(), CameraError>) {
    within("start", STEP_LIMIT, move || {
        let mut camera = camera;
        let (sink, rx) = sink();
        let result = camera.start(&choice, target, sink);
        if result.is_ok() {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                match rx.recv_timeout(left) {
                    Ok(CameraOutput::Frame(_)) => break,
                    Ok(_) => {}
                    Err(e) => panic!("no frame after the start: {e:?}"),
                }
            }
        }
        (camera, result)
    })
}

fn stop(camera: MfCamera<MemoryIo>) -> MfCamera<MemoryIo> {
    within("stop", STEP_LIMIT, move || {
        let mut camera = camera;
        camera.stop();
        camera
    })
}

fn assert_released(counters: &MemoryCounters) {
    assert_eq!(counters.sources_alive, 0, "a source is alive: {counters:?}");
    assert_eq!(
        counters.threads_alive, 0,
        "COM is initialised: {counters:?}"
    );
    assert_eq!(counters.reads_pending, 0, "a read is waiting: {counters:?}");
    assert_eq!(counters.locks_alive, 0, "a buffer is locked: {counters:?}");
    assert_eq!(
        counters.thread_violations, 0,
        "COM went before its objects: {counters:?}"
    );
    assert_eq!(
        counters.activations, counters.shutdowns,
        "a source was not shut down: {counters:?}"
    );
}

#[test]
fn start_stop_start_with_a_running_camera() {
    let io = live_io();
    let (camera, started) = start_and_see_a_frame(capturer(&io), CameraChoice::Default, preview());
    started.expect("first start");
    let camera = stop(camera);
    assert!(!io.held(WEBCAM), "the device is still held after stop");
    assert_released(&io.counters());
    let (camera, started) = start_and_see_a_frame(camera, CameraChoice::Default, preview());
    started.expect("the second start");
    stop(camera);
    let counters = io.counters();
    assert_released(&counters);
    assert_eq!(counters.activations, 2);
    assert_eq!(counters.in_use_refusals, 0, "{counters:?}");
}

/// What the camera runtime issues: the preview's `Start`; "Turn on camera" keeps that
/// capture (no command); closing the preview `Stop`s it; opening it again, a quality or a
/// device change is `Stop` then `Start`, and the worker's `start` stops first once more.
#[test]
fn the_runtimes_sequence_restarts_the_capture() {
    let io = live_io();
    let (camera, started) = start_and_see_a_frame(capturer(&io), CameraChoice::Default, preview());
    started.expect("the preview");
    // Close the preview, open it again (the worker stops before every start).
    let camera = stop(camera);
    let camera = stop(camera);
    let (camera, started) = start_and_see_a_frame(camera, CameraChoice::Default, preview());
    started.expect("the preview again");
    // The quality changes: Stop, then Start at the new target.
    let camera = stop(camera);
    let camera = stop(camera);
    let (camera, started) = start_and_see_a_frame(camera, CameraChoice::Default, hd());
    started.expect("the camera at another quality");
    // Another device, then back.
    let camera = stop(camera);
    let (camera, started) =
        start_and_see_a_frame(camera, CameraChoice::Device(CARD.into()), preview());
    started.expect("the other device");
    let camera = stop(camera);
    let (camera, started) =
        start_and_see_a_frame(camera, CameraChoice::Device(WEBCAM.into()), preview());
    started.expect("the first device again");
    stop(camera);
    assert_released(&io.counters());
}

#[test]
fn a_silent_camera_is_released_by_stop() {
    let io = live_io();
    // The camera sends one frame, then nothing: the reader waits in a pending read.
    io.set_live(None);
    io.push_reads([MemoryRead::frame_at_fps(0, 30)]);
    let (camera, started) = start_and_see_a_frame(capturer(&io), CameraChoice::Default, preview());
    started.expect("start");
    let camera = stop(camera);
    assert!(!io.held(WEBCAM));
    assert_released(&io.counters());
    io.push_reads([MemoryRead::frame_at_fps(0, 30)]);
    let (camera, started) = start_and_see_a_frame(camera, CameraChoice::Default, preview());
    started.expect("the second start");
    stop(camera);
    assert_released(&io.counters());
}

#[test]
fn an_error_in_the_read_loop_releases_the_device() {
    let io = live_io();
    io.push_reads([MemoryRead::frame_at_fps(0, 30), MemoryRead::Fail(E_FAIL)]);
    let ended = within("the error's end", STEP_LIMIT, {
        let io = io.clone();
        move || {
            let mut camera = capturer(&io);
            let (sink, rx) = sink();
            camera
                .start(&CameraChoice::Default, preview(), sink)
                .expect("start");
            loop {
                match rx.recv_timeout(Duration::from_secs(3)) {
                    Ok(CameraOutput::Ended(_)) => break,
                    Ok(_) => {}
                    Err(e) => panic!("no end after the read error: {e:?}"),
                }
            }
            camera
        }
    });
    assert!(!io.held(WEBCAM), "the device is held after the read error");
    let (camera, started) = start_and_see_a_frame(ended, CameraChoice::Default, preview());
    started.expect("a start after the error");
    stop(camera);
    assert_released(&io.counters());
}

#[test]
fn a_panic_in_the_read_loop_releases_the_device() {
    let io = live_io();
    let panicked = Arc::new(AtomicBool::new(false));
    let camera = within("the panicking session", STEP_LIMIT, {
        let (io, panicked) = (io.clone(), panicked.clone());
        move || {
            let mut camera = capturer(&io);
            let sink: CameraSink = Box::new(move |out| {
                if matches!(out, CameraOutput::Frame(_)) && !panicked.swap(true, Ordering::SeqCst) {
                    panic!("a sink that panics (expected by the test)");
                }
            });
            camera
                .start(&CameraChoice::Default, preview(), sink)
                .expect("start");
            camera
        }
    });
    let deadline = Instant::now() + Duration::from_secs(3);
    while !panicked.load(Ordering::SeqCst) || io.held(WEBCAM) {
        assert!(
            Instant::now() < deadline,
            "the device is held after the panic"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let (camera, started) = start_and_see_a_frame(camera, CameraChoice::Default, preview());
    started.expect("a start after the panic");
    stop(camera);
    assert_released(&io.counters());
}

#[test]
fn dropping_the_capturer_releases_the_device() {
    let io = live_io();
    let (camera, started) = start_and_see_a_frame(capturer(&io), CameraChoice::Default, preview());
    started.expect("start");
    within("drop", STEP_LIMIT, move || drop(camera));
    assert!(!io.held(WEBCAM));
    assert_released(&io.counters());
    let (camera, started) = start_and_see_a_frame(capturer(&io), CameraChoice::Default, preview());
    started.expect("a new capturer starts");
    stop(camera);
    assert_released(&io.counters());
}

#[test]
fn a_start_right_after_stop_waits_for_the_release() {
    let io = live_io();
    // The system releases the device a moment after the source is shut down.
    io.set_release_delay(Duration::from_millis(400));
    let (camera, started) = start_and_see_a_frame(capturer(&io), CameraChoice::Default, preview());
    started.expect("start");
    let camera = stop(camera);
    assert!(io.held(WEBCAM), "the scripted delay holds the device");
    let (camera, started) = start_and_see_a_frame(camera, CameraChoice::Default, preview());
    started.expect("the start waits for the release instead of failing");
    stop(camera);
    assert_released(&io.counters());
}

#[test]
fn a_device_held_by_another_capturer_is_still_busy() {
    let io = live_io();
    let (first, started) = start_and_see_a_frame(capturer(&io), CameraChoice::Default, preview());
    started.expect("start");
    // The wait is bounded: a device that stays open is refused, not waited for forever.
    let (second, refused) = within("a second capturer", STEP_LIMIT, {
        let io = io.clone();
        move || {
            let mut second = capturer(&io);
            let (sink, _rx) = sink();
            let refused = second.start(&CameraChoice::Default, preview(), sink);
            (second, refused)
        }
    });
    assert_eq!(refused, Err(CameraError::Busy));
    drop(second);
    stop(first);
    assert_released(&io.counters());
}

#[test]
fn nothing_leaks_over_many_cycles() {
    let io = live_io();
    let mut camera = capturer(&io);
    for cycle in 0..12 {
        let target = if cycle % 2 == 0 { preview() } else { hd() };
        let (next, started) = start_and_see_a_frame(camera, CameraChoice::Default, target);
        started.unwrap_or_else(|e| panic!("cycle {cycle}: {e}"));
        camera = stop(next);
        assert_released(&io.counters());
    }
    let counters = io.counters();
    assert_eq!(counters.activations, 12, "{counters:?}");
    assert_eq!(counters.in_use_refusals, 0, "{counters:?}");
}
