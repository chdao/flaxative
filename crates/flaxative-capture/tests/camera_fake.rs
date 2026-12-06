//! The fake camera (feature `fake`) and the `Unsupported` camera of `default_camera()`: the
//! contract every camera back end keeps (Camera spec §5.2), on the reference implementation
//! the runtime tests drive. Opens no device.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use flaxative_capture::camera::fake::{FakeCamera, FakeCameraControl};
use flaxative_capture::camera::format::{FrameInterval, Mode, PixelLayout};
use flaxative_capture::camera::{
    CameraCapturer, CameraChoice, CameraDevice, CameraEnd, CameraError, CameraOutput, CameraTarget,
};
use flaxative_video::pattern::{is_mirrored, read_counter};

fn target(width: u32, height: u32, fps: u32) -> CameraTarget {
    CameraTarget { width, height, fps }
}

/// A small target, so that the pattern is cheap to draw in a debug build.
fn small() -> CameraTarget {
    target(320, 180, 30)
}

fn make_sink() -> (
    flaxative_capture::camera::CameraSink,
    Receiver<CameraOutput>,
) {
    let (tx, rx) = channel();
    (
        Box::new(move |out| {
            let _ = tx.send(out);
        }),
        rx,
    )
}

/// Drains `rx` for `window`, returning everything that arrived.
fn collect(rx: &Receiver<CameraOutput>, window: Duration) -> Vec<CameraOutput> {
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

/// Waits for the first output matching `want`, up to 30 s (a hang bound, generous for a
/// loaded or parallel CI runner).
fn wait_for(rx: &Receiver<CameraOutput>, want: impl Fn(&CameraOutput) -> bool) -> CameraOutput {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(o) if want(&o) => return o,
            Ok(_) => {}
            Err(e) => panic!("no matching output: {e:?}"),
        }
    }
}

fn frames(outputs: &[CameraOutput]) -> usize {
    outputs
        .iter()
        .filter(|o| matches!(o, CameraOutput::Frame(_)))
        .count()
}

#[test]
fn listing_opens_nothing() {
    let control = FakeCameraControl::new();
    let mut camera = FakeCamera::new(control.clone());
    let devices = camera.list().expect("lists");
    assert_eq!(devices.len(), 2);
    assert!(
        devices
            .iter()
            .all(|d| !d.name.is_empty() && !d.id.is_empty())
    );
    camera.list().expect("lists again");
    camera.watch(Box::new(|| {})).expect("watches");
    control.plug(CameraDevice {
        id: "fake:third".into(),
        name: "Third Camera".into(),
    });
    assert_eq!(camera.list().expect("lists").len(), 3);
    assert_eq!(control.listed(), 3);
    assert_eq!(control.opened(), 0);
    assert_eq!(control.open_now(), 0);
}

#[test]
fn device_ids_are_hashed_in_debug() {
    let device = CameraDevice {
        id: "/dev/v4l/by-id/usb-Vendor_Cam_SERIAL123-video-index0".into(),
        name: "Cam".into(),
    };
    let printed = format!("{device:?}");
    assert!(!printed.contains("SERIAL123"), "{printed}");
    assert!(printed.contains("Cam"), "{printed}");
    let choice = format!("{:?}", CameraChoice::Device(device.id.clone()));
    assert!(!choice.contains("SERIAL123"), "{choice}");
}

#[test]
fn start_delivers_started_then_frames_at_rate() {
    let control = FakeCameraControl::new();
    let mut camera = FakeCamera::new(control.clone());
    let (sink, rx) = make_sink();
    camera
        .start(&CameraChoice::Default, target(320, 180, 20), sink)
        .expect("starts");
    assert_eq!(control.opened(), 1);
    assert_eq!(control.open_now(), 1);
    let first = rx.recv_timeout(Duration::from_secs(30)).expect("output");
    assert!(
        matches!(
            first,
            CameraOutput::Started {
                width: 320,
                height: 180,
                fps: 20
            }
        ),
        "{first:?}"
    );
    let outputs = collect(&rx, Duration::from_millis(1000));
    let n = frames(&outputs);
    assert!((10..=26).contains(&n), "{n} frames in 1 s at 20 fps");
    let mut last = None;
    for out in &outputs {
        if let CameraOutput::Frame(frame) = out {
            assert_eq!((frame.width, frame.height), (320, 180));
            assert_eq!(is_mirrored(frame), Some(false), "capture never mirrors");
            let counter = read_counter(frame).expect("the pattern's counter");
            if let Some(last) = last {
                assert!(counter > last, "counters increase");
            }
            last = Some(counter);
        }
    }
    camera.stop();
}

#[test]
fn start_on_a_named_device_and_unknown_device() {
    let control = FakeCameraControl::new();
    let mut camera = FakeCamera::new(control.clone());
    let second = camera.list().expect("lists")[1].clone();
    let (sink, _rx) = make_sink();
    camera
        .start(&CameraChoice::Device(second.id.clone()), small(), sink)
        .expect("starts");
    assert_eq!(control.running_device(), Some(second.id));
    camera.stop();
    let (sink, rx) = make_sink();
    assert_eq!(
        camera.start(&CameraChoice::Device("fake:nowhere".into()), small(), sink),
        Err(CameraError::NotFound)
    );
    assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    assert_eq!(control.open_now(), 0);
}

#[test]
fn stop_closes_before_returning() {
    let control = FakeCameraControl::new();
    let mut camera = FakeCamera::new(control.clone());
    let (sink, rx) = make_sink();
    camera
        .start(&CameraChoice::Default, small(), sink)
        .expect("starts");
    wait_for(&rx, |o| matches!(o, CameraOutput::Frame(_)));
    camera.stop();
    assert_eq!(control.open_now(), 0);
    // The sink is gone: nothing after stop, and the channel is closed.
    while rx.try_recv().is_ok() {}
    assert!(matches!(
        rx.recv_timeout(Duration::from_millis(200)),
        Err(RecvTimeoutError::Disconnected)
    ));
    camera.stop();
    assert_eq!(control.open_now(), 0);
    // Dropping a running camera closes it too.
    let (sink, _rx) = make_sink();
    camera
        .start(&CameraChoice::Default, small(), sink)
        .expect("starts again");
    assert_eq!(control.open_now(), 1);
    drop(camera);
    assert_eq!(control.open_now(), 0);
    assert_eq!(control.opened(), 2);
}

#[test]
fn busy_and_not_allowed_start_nothing() {
    let control = FakeCameraControl::new();
    let mut camera = FakeCamera::new(control.clone());
    for error in [CameraError::Busy, CameraError::NotAllowed] {
        control.fail_next_start(error.clone());
        let (sink, rx) = make_sink();
        assert_eq!(
            camera.start(&CameraChoice::Default, small(), sink),
            Err(error)
        );
        assert!(matches!(
            rx.recv_timeout(Duration::from_millis(100)),
            Err(RecvTimeoutError::Disconnected)
        ));
        assert_eq!(control.open_now(), 0);
        assert_eq!(control.opened(), 0);
    }
    // The failure was for one start only.
    let (sink, _rx) = make_sink();
    camera
        .start(&CameraChoice::Default, small(), sink)
        .expect("starts");
    camera.stop();
}

#[test]
fn second_consumer_of_a_device_is_refused_cleanly() {
    let control = FakeCameraControl::new();
    let mut first = FakeCamera::new(control.clone());
    let mut second = FakeCamera::new(control.clone());
    let (sink, _rx1) = make_sink();
    first
        .start(&CameraChoice::Default, small(), sink)
        .expect("starts");
    let (sink, rx2) = make_sink();
    assert_eq!(
        second.start(&CameraChoice::Default, small(), sink),
        Err(CameraError::Busy)
    );
    assert!(rx2.recv_timeout(Duration::from_millis(100)).is_err());
    assert_eq!(control.open_now(), 1);
    // Another device is free.
    let other = second.list().expect("lists")[1].id.clone();
    let (sink, _rx3) = make_sink();
    second
        .start(&CameraChoice::Device(other), small(), sink)
        .expect("the other device starts");
    assert_eq!(control.open_now(), 2);
    first.stop();
    second.stop();
    assert_eq!(control.open_now(), 0);
}

#[test]
fn loss_reports_ended_once_and_closes() {
    let control = FakeCameraControl::new();
    let mut camera = FakeCamera::new(control.clone());
    let (sink, rx) = make_sink();
    camera
        .start(&CameraChoice::Default, small(), sink)
        .expect("starts");
    wait_for(&rx, |o| matches!(o, CameraOutput::Frame(_)));
    control.lose_device();
    wait_for(&rx, |o| {
        matches!(o, CameraOutput::Ended(CameraEnd::DeviceLost))
    });
    assert_eq!(control.open_now(), 0);
    let after = collect(&rx, Duration::from_millis(200));
    assert!(after.is_empty(), "nothing after Ended: {after:?}");
    // The session is over: a new start works without a stop.
    let (sink, _rx) = make_sink();
    camera
        .start(&CameraChoice::Default, small(), sink)
        .expect("starts after a loss");
    camera.stop();
}

#[test]
fn unplugging_the_running_camera_ends_it() {
    let control = FakeCameraControl::new();
    let mut camera = FakeCamera::new(control.clone());
    let id = camera.list().expect("lists")[0].id.clone();
    let (sink, rx) = make_sink();
    camera
        .start(&CameraChoice::Device(id.clone()), small(), sink)
        .expect("starts");
    control.unplug(&id);
    wait_for(&rx, |o| {
        matches!(o, CameraOutput::Ended(CameraEnd::DeviceLost))
    });
    assert_eq!(control.open_now(), 0);
    assert!(camera.list().expect("lists").iter().all(|d| d.id != id));
}

#[test]
fn stall_and_resume() {
    let control = FakeCameraControl::new();
    control.set_stall_after(Duration::from_millis(150));
    let mut camera = FakeCamera::new(control.clone());
    let (sink, rx) = make_sink();
    camera
        .start(&CameraChoice::Default, small(), sink)
        .expect("starts");
    wait_for(&rx, |o| matches!(o, CameraOutput::Frame(_)));
    control.stall();
    wait_for(&rx, |o| matches!(o, CameraOutput::Stalled));
    control.resume();
    wait_for(&rx, |o| matches!(o, CameraOutput::Resumed));
    wait_for(&rx, |o| matches!(o, CameraOutput::Frame(_)));
    camera.stop();
}

#[test]
fn watch_fires_on_plug_and_unplug() {
    let control = FakeCameraControl::new();
    let mut camera = FakeCamera::new(control.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    camera
        .watch(Box::new(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        }))
        .expect("watches");
    control.plug(CameraDevice {
        id: "fake:plugged".into(),
        name: "Plugged".into(),
    });
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    control.unplug("fake:plugged");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    // Unplugging what is not there changes nothing and fires nothing.
    control.unplug("fake:plugged");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    // Until the capturer is dropped.
    drop(camera);
    control.plug(CameraDevice {
        id: "fake:later".into(),
        name: "Later".into(),
    });
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(control.opened(), 0);
}

#[test]
fn second_start_is_already_started() {
    let control = FakeCameraControl::new();
    let mut camera = FakeCamera::new(control.clone());
    let (sink, _rx) = make_sink();
    camera
        .start(&CameraChoice::Default, small(), sink)
        .expect("starts");
    let (sink, _rx2) = make_sink();
    assert_eq!(
        camera.start(&CameraChoice::Default, small(), sink),
        Err(CameraError::AlreadyStarted)
    );
    assert_eq!(control.open_now(), 1);
    assert_eq!(control.opened(), 1);
    camera.stop();
}

#[test]
fn modes_are_listed_per_device_and_selectable() {
    let control = FakeCameraControl::new();
    let card = CameraDevice {
        id: "fake:card".into(),
        name: "Capture Card".into(),
    };
    let modes = vec![
        Mode {
            layout: PixelLayout::Yuyv,
            width: 720,
            height: 576,
            interval: FrameInterval::fps(25),
        },
        Mode {
            layout: PixelLayout::Nv12,
            width: 1920,
            height: 1080,
            interval: FrameInterval::fps(60),
        },
    ];
    control.plug_with_modes(card.clone(), modes.clone());
    let mut camera = FakeCamera::new(control.clone());
    let choice = CameraChoice::Device(card.id.clone());
    assert_eq!(camera.modes(&choice).expect("modes"), modes);
    assert_eq!(control.open_now(), 0, "a mode query leaves nothing open");
    let (sink, rx) = make_sink();
    camera
        .start(&choice, target(720, 576, 25), sink)
        .expect("starts");
    let first = rx.recv_timeout(Duration::from_secs(30)).expect("output");
    assert!(
        matches!(
            first,
            CameraOutput::Started {
                width: 720,
                height: 576,
                fps: 25
            }
        ),
        "{first:?}"
    );
    assert_eq!(control.running_mode(), Some(modes[0]));
    camera.stop();
    assert_eq!(
        camera.modes(&CameraChoice::Device("fake:nowhere".into())),
        Err(CameraError::NotFound)
    );
}

#[test]
fn forbidden_env_is_reported() {
    // `cargo xtask ci` sets the switch for every test it runs; under it, `forbidden()` says so
    // in the words the real back ends refuse with. The fake is not a camera and ignores it.
    let set = std::env::var_os("FLUXER_CAMERA_FORBID")
        .is_some_and(|value| !value.is_empty() && value != "0");
    assert_eq!(
        flaxative_capture::camera::forbidden(),
        set.then(|| CameraError::Unsupported("forbidden by FLUXER_CAMERA_FORBID".into()))
    );
    let control = FakeCameraControl::new();
    let mut camera = FakeCamera::new(control.clone());
    let (sink, _rx) = make_sink();
    camera
        .start(&CameraChoice::Default, small(), sink)
        .expect("the fake starts whatever the switch says");
    camera.stop();
}

// On Linux `default_camera()` is the V4L2 back end (Camera 10, `tests/camera_v4l2.rs`) and on
// Windows Media Foundation (Camera 11, `tests/camera_mf.rs`); a test must not start a real
// back end, so this one runs only where there is none.
#[cfg(not(any(target_os = "linux", windows)))]
#[test]
fn default_camera_is_unsupported_until_the_back_ends_land() {
    let mut camera = flaxative_capture::camera::default_camera();
    assert!(matches!(camera.list(), Err(CameraError::Unsupported(_))));
    assert!(matches!(
        camera.watch(Box::new(|| {})),
        Err(CameraError::Unsupported(_))
    ));
    let (sink, rx) = make_sink();
    assert!(matches!(
        camera.start(&CameraChoice::Default, small(), sink),
        Err(CameraError::Unsupported(_))
    ));
    assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    camera.stop();
}
