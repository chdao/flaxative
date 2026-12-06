//! The OS-neutral part of the `desktop` backend, on scripted grabbers: these run on Linux
//! and Windows alike. Tests from Screen share 4 (the session loop driven directly) and
//! Screen share 5 (the whole capturer over a scripted lister and opener).

use std::collections::VecDeque;
use std::sync::Mutex;

use flaxative_video::FrameData;
use flaxative_video::convert::bgra_to_i420;

use super::*;

fn solid_bgra(width: u32, height: u32, stride: u32, bgra: [u8; 4]) -> Vec<u8> {
    let mut data = vec![0u8; (stride * height) as usize];
    for row in data.chunks_exact_mut(stride as usize) {
        for px in row[..(width * 4) as usize].as_chunks_mut::<4>().0 {
            px.copy_from_slice(&bgra);
        }
    }
    data
}

/// A BGRA [`VideoFrame`], as a source delivers it before conversion.
fn bgra(width: u32, height: u32, stride: u32, value: [u8; 4]) -> VideoFrame {
    VideoFrame {
        width,
        height,
        timestamp_us: 0,
        data: FrameData::Bgra {
            data: solid_bgra(width, height, stride, value).into(),
            stride,
        },
    }
}

/// What a real grabber does with a BGRA frame: [`bgra_to_i420_fit`].
fn fit_to_target(raw: &VideoFrame, max_width: u32, max_height: u32) -> Option<VideoFrame> {
    let FrameData::Bgra { data, stride } = &raw.data else {
        return None;
    };
    bgra_to_i420_fit(raw.width, raw.height, *stride, data, max_width, max_height)
}

/// A picker thumbnail of a BGRA frame.
fn thumbnail_of(raw: &VideoFrame) -> Option<VideoFrame> {
    fit_to_target(raw, THUMBNAIL_WIDTH, THUMBNAIL_HEIGHT)
}

fn i420_planes(frame: &VideoFrame) -> (&[u8], &[u8], &[u8], [u32; 3]) {
    match &frame.data {
        FrameData::I420 { y, u, v, strides } => (y, u, v, *strides),
        other => panic!("not I420: {other:?}"),
    }
}

fn target(max_width: u32, max_height: u32, fps: u32) -> CaptureTarget {
    CaptureTarget {
        max_width,
        max_height,
        fps,
    }
}

// ---- ids, conversion, scaling ----

#[test]
fn source_ids_round_trip() {
    assert_eq!(
        parse_source_id(&window_id(42)),
        Some((SourceKind::Window, 42))
    );
    assert_eq!(
        parse_source_id(&screen_id(0)),
        Some((SourceKind::Screen, 0))
    );
    assert_eq!(parse_source_id("portal"), None);
    assert_eq!(parse_source_id("screen:x"), None);
}

#[test]
fn source_ids_round_trip_and_reject_garbage() {
    assert_eq!(
        parse_source_id(&screen_id(0)),
        Some((SourceKind::Screen, 0))
    );
    assert_eq!(
        parse_source_id(&window_id(0x1234_5678_9abc)),
        Some((SourceKind::Window, 0x1234_5678_9abc))
    );
    for bad in [
        "",
        "screen",
        "screen:",
        "screen:x",
        "tab:1",
        "window:-1",
        "1",
    ] {
        assert_eq!(parse_source_id(bad), None, "{bad:?}");
    }
}

#[test]
fn fit_even_keeps_aspect_never_upscales_and_rounds_to_even() {
    assert_eq!(fit_even(3840, 2160, 1920, 1080), (1920, 1080));
    assert_eq!(fit_even(2560, 1600, 1920, 1080), (1728, 1080));
    assert_eq!(fit_even(1280, 720, 1920, 1080), (1280, 720));
    assert_eq!(fit_even(1001, 501, 1920, 1080), (1000, 500));
    assert_eq!(fit_even(1, 1, 1920, 1080), (2, 2));
    assert_eq!(fit_even(1920, 1080, 0, 0), (2, 2));
}

#[test]
fn bgra_frames_become_i420_at_target_size() {
    // A 1920×1080 capture with padded rows, red on the left half, blue on the right.
    let (w, h, stride) = (1920u32, 1080u32, 1920 * 4 + 64);
    let mut data = solid_bgra(w, h, stride, [0, 0, 255, 255]);
    for row in data.chunks_exact_mut(stride as usize) {
        for px in row[(w * 2) as usize..(w * 4) as usize]
            .as_chunks_mut::<4>()
            .0
        {
            px.copy_from_slice(&[255, 0, 0, 255]);
        }
    }
    let frame = bgra_to_i420_fit(w, h, stride, &data, 1280, 720).expect("converted");
    assert_eq!((frame.width, frame.height), (1280, 720));
    frame.validate().expect("valid I420");
    let (y, u, v, strides) = i420_planes(&frame);
    assert_eq!(strides, [1280, 640, 640]);

    // The same colours flaxative-video's BT.601 conversion gives (the libyuv convention).
    let reference = |bgra: [u8; 4]| {
        let one = bgra_to_i420(&VideoFrame::bgra(2, 2, 0, bgra.repeat(4))).unwrap();
        let (y, u, v, _) = i420_planes(&one);
        (y[0], u[0], v[0])
    };
    let near = |a: u8, b: u8| a.abs_diff(b) <= 1;
    let (ry, ru, rv) = reference([0, 0, 255, 255]);
    let (by, bu, bv) = reference([255, 0, 0, 255]);
    let (row, crow) = (360 * 1280, 180 * 640);
    assert!(near(y[row + 100], ry) && near(u[crow + 50], ru) && near(v[crow + 50], rv));
    assert!(near(y[row + 1100], by) && near(u[crow + 550], bu) && near(v[crow + 550], bv));
}

#[test]
fn bgra_frame_that_fits_keeps_its_size_and_odd_sizes_become_even() {
    let data = solid_bgra(1001, 501, 1001 * 4, [0, 255, 0, 255]);
    let frame = bgra_to_i420_fit(1001, 501, 1001 * 4, &data, 1920, 1080).unwrap();
    assert_eq!((frame.width, frame.height), (1000, 500));
    frame.validate().unwrap();

    let data = solid_bgra(640, 360, 640 * 4, [0, 255, 0, 255]);
    let frame = bgra_to_i420_fit(640, 360, 640 * 4, &data, 1920, 1080).unwrap();
    assert_eq!((frame.width, frame.height), (640, 360));
}

#[test]
fn malformed_bgra_is_refused_not_a_panic() {
    let data = vec![0u8; 100];
    assert!(bgra_to_i420_fit(64, 64, 256, &data, 1920, 1080).is_none());
    assert!(bgra_to_i420_fit(64, 64, 100, &vec![0u8; 64 * 100], 1920, 1080).is_none());
    assert!(bgra_to_i420_fit(0, 64, 256, &data, 1920, 1080).is_none());
}

#[test]
fn bgra_frames_become_even_i420_at_target_size() {
    // A padded 2561×1441 grey frame into a 1920×1080 target.
    let raw = bgra(2561, 1441, 2561 * 4 + 64, [128, 128, 128, 255]);
    let out = fit_to_target(&raw, 1920, 1080).expect("a frame");
    assert_eq!(out.format(), flaxative_video::PixelFormat::I420);
    assert!(out.width <= 1920 && out.height <= 1080);
    assert_eq!((out.width % 2, out.height % 2), (0, 0));
    assert_eq!(out.width, 1920);
    let FrameData::I420 { y, .. } = &out.data else {
        unreachable!()
    };
    // BT.601 limited range grey 128 → Y ≈ 126.
    assert!(y.iter().all(|&v| (124..=128).contains(&v)));

    // A small odd window is cropped, not scaled up.
    let small =
        fit_to_target(&bgra(301, 201, 301 * 4, [0, 0, 255, 255]), 1920, 1080).expect("a frame");
    assert_eq!((small.width, small.height), (300, 200));
}

#[test]
fn empty_or_malformed_frames_are_dropped() {
    assert!(fit_to_target(&bgra(1, 1, 4, [0; 4]), 1920, 1080).is_none());
    let short = VideoFrame {
        width: 640,
        height: 480,
        timestamp_us: 0,
        data: FrameData::Bgra {
            data: vec![0u8; 100].into(),
            stride: 640 * 4,
        },
    };
    assert!(fit_to_target(&short, 1920, 1080).is_none());
    assert!(thumbnail_of(&short).is_none());
}

#[test]
fn thumbnails_fit_480_by_270() {
    let t = thumbnail_of(&bgra(1920, 1200, 1920 * 4, [10, 20, 30, 255])).expect("a frame");
    assert!(t.width <= THUMBNAIL_WIDTH && t.height <= THUMBNAIL_HEIGHT);
    assert_eq!(t.height, 270);
}

// ---- scripted grabbers ----

/// A scripted [`Grabber`]: plays `script`, then repeats `then`. BGRA frames are converted to
/// fit the size asked for, as the real grabber does; I420 frames pass as they are.
struct Script {
    script: VecDeque<Grab>,
    then: fn() -> Grab,
    pulls: Arc<Mutex<u32>>,
}

impl Grabber for Script {
    fn grab(&mut self, max_width: u32, max_height: u32) -> Grab {
        *self.pulls.lock().unwrap() += 1;
        match self.script.pop_front().unwrap_or_else(self.then) {
            Grab::Frame(raw) if matches!(raw.data, FrameData::Bgra { .. }) => {
                fit_to_target(&raw, max_width, max_height).map_or(Grab::Temporary, Grab::Frame)
            }
            other => other,
        }
    }
}

fn script(script: Vec<Grab>, then: fn() -> Grab) -> Script {
    Script {
        script: script.into(),
        then,
        pulls: Arc::default(),
    }
}

/// An I420 frame of 64×36, as a real grabber hands it to the session.
fn small_frame() -> Grab {
    Grab::Frame(VideoFrame::i420(
        64,
        36,
        0,
        vec![16; 64 * 36],
        vec![128; 32 * 18],
        vec![128; 32 * 18],
    ))
}

/// A BGRA frame of 64×36, as libwebrtc delivers it.
fn frame() -> Grab {
    Grab::Frame(bgra(64, 36, 64 * 4, [200, 100, 50, 255]))
}

fn big_frame() -> Grab {
    Grab::Frame(bgra(128, 72, 128 * 4, [200, 100, 50, 255]))
}

fn temporary() -> Grab {
    Grab::Temporary
}

fn permanent() -> Grab {
    Grab::Permanent
}

// ---- the session loop on its own (Screen share 4) ----

type Outputs = Arc<Mutex<Vec<(Instant, CaptureOutput)>>>;

/// Runs a session loop on `grabber` on a thread; returns its outputs, collected so far.
fn spawn(
    grabber: Script,
    choice: SourceChoice,
    fps: u32,
) -> (mpsc::Sender<Command>, JoinHandle<()>, Outputs) {
    let outputs = Arc::new(Mutex::new(Vec::new()));
    let sink_outputs = Arc::clone(&outputs);
    let (tx, rx) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let open: Opener = Arc::new(|_: &SourceChoice| {
            Ok(Box::new(script(Vec::new(), small_frame)) as Box<dyn Grabber>)
        });
        capture_loop(
            Box::new(grabber),
            choice,
            &open,
            target(1920, 1080, fps),
            Timeouts::default(),
            rx,
            Box::new(move |out| sink_outputs.lock().unwrap().push((Instant::now(), out))),
            &AtomicBool::new(false),
        )
    });
    (tx, thread, outputs)
}

#[test]
fn pacing_holds_target_fps() {
    let grabber = script(Vec::new(), small_frame);
    let pulls = Arc::clone(&grabber.pulls);
    let (tx, thread, outputs) = spawn(grabber, SourceChoice::Source("screen:0".into()), 50);
    std::thread::sleep(Duration::from_millis(1000));
    tx.send(Command::Stop).unwrap();
    thread.join().unwrap();
    let outputs = outputs.lock().unwrap();
    assert!(matches!(
        outputs[0].1,
        CaptureOutput::Started {
            width: 64,
            height: 36
        }
    ));
    let frames: Vec<_> = outputs
        .iter()
        .filter_map(|(at, out)| match out {
            CaptureOutput::Frame(f) => Some((*at, f.timestamp_us)),
            _ => None,
        })
        .collect();
    assert!(
        (40..=52).contains(&frames.len()),
        "{} frames in 1 s at 50 fps",
        frames.len()
    );
    assert_eq!(*pulls.lock().unwrap() as usize, frames.len());
    assert!(frames.windows(2).all(|w| w[1].1 > w[0].1));
    // No bursts after a late tick: at most one frame per 20 ms deadline, so never more
    // than 6 within any 100 ms (thread scheduling may still bunch two of them).
    assert!(frames.windows(7).all(|w| { w[6].1 - w[0].1 >= 100_000 }));
}

#[test]
fn update_changes_the_rate_on_the_fly() {
    let (tx, thread, outputs) = spawn(
        script(Vec::new(), small_frame),
        SourceChoice::SystemPicker,
        10,
    );
    std::thread::sleep(Duration::from_millis(500));
    tx.send(Command::Update(target(1280, 720, 60))).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    tx.send(Command::Stop).unwrap();
    thread.join().unwrap();
    let frames = outputs
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, o)| matches!(o, CaptureOutput::Frame(_)))
        .count();
    // ~5 at 10 fps, then ~30 at 60 fps.
    assert!((25..=40).contains(&frames), "{frames} frames");
}

#[test]
fn source_failure_ends_session_once() {
    let (_tx, thread, outputs) = spawn(
        script(
            vec![small_frame(), small_frame(), Grab::Permanent],
            small_frame,
        ),
        SourceChoice::Source("window:7".into()),
        100,
    );
    thread.join().unwrap();
    let outputs = outputs.lock().unwrap();
    let kinds: Vec<_> = outputs
        .iter()
        .map(|(_, o)| match o {
            CaptureOutput::Started { .. } => "started",
            CaptureOutput::Frame(_) => "frame",
            CaptureOutput::Ended(EndReason::SourceClosed) => "ended",
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(kinds, ["started", "frame", "frame", "ended"]);
}

#[test]
fn portal_failure_is_cancelled_before_frames_and_session_ended_after() {
    let (_tx, thread, outputs) = spawn(
        script(
            vec![Grab::Temporary, Grab::Temporary, Grab::Permanent],
            small_frame,
        ),
        SourceChoice::SystemPicker,
        100,
    );
    thread.join().unwrap();
    let outputs = outputs.lock().unwrap();
    assert_eq!(outputs.len(), 1);
    assert!(matches!(
        outputs[0].1,
        CaptureOutput::Ended(EndReason::Cancelled)
    ));

    let (_tx, thread, outputs) = spawn(
        script(vec![small_frame(), Grab::Permanent], small_frame),
        SourceChoice::SystemPicker,
        100,
    );
    thread.join().unwrap();
    assert!(matches!(
        outputs.lock().unwrap().last().unwrap().1,
        CaptureOutput::Ended(EndReason::SessionEnded)
    ));
}

#[test]
fn no_stall_while_the_portal_picker_is_open() {
    // Nothing for 3.5 s before the first frame: the picker is open, not a stall.
    let (tx, thread, outputs) = spawn(
        script(Vec::new(), temporary),
        SourceChoice::SystemPicker,
        20,
    );
    std::thread::sleep(STALL_AFTER + Duration::from_millis(500));
    tx.send(Command::Stop).unwrap();
    thread.join().unwrap();
    assert!(outputs.lock().unwrap().is_empty());
}

#[test]
fn size_change_reports_started_again() {
    let big = || {
        Grab::Frame(VideoFrame::i420(
            128,
            72,
            0,
            vec![16; 128 * 72],
            vec![128; 64 * 36],
            vec![128; 64 * 36],
        ))
    };
    let (_tx, thread, outputs) = spawn(
        script(
            vec![small_frame(), big(), big(), Grab::Permanent],
            small_frame,
        ),
        SourceChoice::Source("screen:1".into()),
        100,
    );
    thread.join().unwrap();
    let started: Vec<_> = outputs
        .lock()
        .unwrap()
        .iter()
        .filter_map(|(_, o)| match o {
            CaptureOutput::Started { width, height } => Some((*width, *height)),
            _ => None,
        })
        .collect();
    assert_eq!(started, [(64, 36), (128, 72)]);
}

// ---- the whole capturer over a scripted backend (Screen share 5) ----

/// Sources `screen:1` (frames forever), `window:2` (frames, then closes), `window:3`
/// (never a frame), `window:4` (bigger frames), `window:5` (nothing, forever), `window:6`
/// (a frame, a gap, frames); anything else is not found, and there is no system picker (as on
/// Windows and X11). Records what was opened.
fn backend(opened: Arc<Mutex<Vec<String>>>) -> DesktopScreenCapturer {
    let list: Lister = Arc::new(|| {
        Ok(["screen:1", "window:2", "window:3", "window:4"]
            .iter()
            .map(|id| CaptureSource {
                id: id.to_string(),
                kind: parse_source_id(id).unwrap().0,
                title: id.to_string(),
                app_name: None,
                pid: None,
                thumbnail: None,
                hints: Default::default(),
            })
            .collect())
    });
    let open: Opener = Arc::new(move |choice| {
        let SourceChoice::Source(id) = choice else {
            return Err(CaptureError::Unsupported("no picker".into()));
        };
        let id = id.clone();
        opened.lock().unwrap().push(id.clone());
        let script = match id.as_str() {
            "screen:1" => script(vec![temporary()], frame),
            "window:2" => script(vec![frame(), frame(), frame()], permanent),
            "window:3" => script(Vec::new(), permanent),
            "window:4" => script(Vec::new(), big_frame),
            "window:5" => script(Vec::new(), temporary),
            "window:6" => script(
                std::iter::once(frame())
                    .chain(std::iter::repeat_with(temporary).take(40))
                    .collect(),
                frame,
            ),
            _ => return Err(CaptureError::SourceNotFound(id)),
        };
        Ok(Box::new(script) as Box<dyn Grabber>)
    });
    DesktopScreenCapturer::with_backend(
        CaptureCapabilities {
            in_app_picker: true,
            window_audio: false,
        },
        list,
        open,
    )
}

/// A Wayland-like backend: only the system picker, whose picker is cancelled after a few
/// pulls, or the source `screen:1`.
fn portal_backend() -> DesktopScreenCapturer {
    let open: Opener = Arc::new(|choice: &SourceChoice| {
        let script = match choice {
            SourceChoice::SystemPicker => script(vec![temporary(), temporary()], permanent),
            SourceChoice::Source(_) => script(Vec::new(), frame),
        };
        Ok(Box::new(script) as Box<dyn Grabber>)
    });
    DesktopScreenCapturer::with_backend(
        CaptureCapabilities {
            in_app_picker: false,
            window_audio: false,
        },
        Arc::new(|| Ok(Vec::new())),
        open,
    )
}

fn start(
    capturer: &mut DesktopScreenCapturer,
    id: &str,
    fps: u32,
) -> (Result<(), CaptureError>, mpsc::Receiver<CaptureOutput>) {
    start_choice(capturer, &SourceChoice::Source(id.into()), fps)
}

fn start_choice(
    capturer: &mut DesktopScreenCapturer,
    choice: &SourceChoice,
    fps: u32,
) -> (Result<(), CaptureError>, mpsc::Receiver<CaptureOutput>) {
    let (tx, rx) = mpsc::channel();
    let result = capturer.start(
        choice,
        target(1920, 1080, fps),
        Box::new(move |out| {
            let _ = tx.send(out);
        }),
    );
    (result, rx)
}

/// The next output. The wait only bounds a hang, so it is generous for a loaded or parallel
/// CI runner.
fn next(rx: &mpsc::Receiver<CaptureOutput>) -> CaptureOutput {
    rx.recv_timeout(Duration::from_secs(30)).expect("an output")
}

#[test]
fn session_reports_started_then_frames_at_their_size() {
    let mut c = backend(Arc::default());
    let (result, rx) = start(&mut c, "screen:1", 100);
    result.expect("started");
    assert!(matches!(
        next(&rx),
        CaptureOutput::Started {
            width: 64,
            height: 36
        }
    ));
    for _ in 0..3 {
        let CaptureOutput::Frame(f) = next(&rx) else {
            panic!("a frame")
        };
        assert_eq!((f.width, f.height), (64, 36));
        assert_eq!(f.format(), flaxative_video::PixelFormat::I420);
    }
    c.stop();
    // Stop drops the sink before it returns.
    while rx.try_recv().is_ok() {}
    assert!(matches!(
        rx.recv_timeout(Duration::from_millis(50)),
        Err(RecvTimeoutError::Disconnected)
    ));
    c.stop();
}

#[test]
fn capturer_pacing_never_exceeds_target_fps() {
    let mut c = backend(Arc::default());
    let began = Instant::now();
    let (result, rx) = start(&mut c, "screen:1", 20);
    result.expect("started");
    std::thread::sleep(Duration::from_millis(1000));
    c.stop();
    let elapsed = began.elapsed().as_secs_f64();
    let frames = rx
        .try_iter()
        .filter(|o| matches!(o, CaptureOutput::Frame(_)))
        .count() as f64;
    // Never faster than the target (plus the first frame and a tick of slack); a loaded
    // runner may deliver fewer, but not a fraction of them.
    let expected = elapsed * 20.0;
    assert!(
        frames <= expected + 2.0 && frames >= expected * 0.5,
        "{frames} frames in {elapsed:.2} s at 20 fps"
    );
}

#[test]
fn closed_window_reports_ended_once() {
    let mut c = backend(Arc::default());
    let (result, rx) = start(&mut c, "window:2", 100);
    result.expect("started");
    let outputs: Vec<_> = rx.iter().collect(); // ends when the thread drops the sink
    assert!(matches!(outputs[0], CaptureOutput::Started { .. }));
    let ended = outputs
        .iter()
        .filter(|o| matches!(o, CaptureOutput::Ended(_)))
        .count();
    assert_eq!(ended, 1);
    assert!(matches!(
        outputs.last(),
        Some(CaptureOutput::Ended(EndReason::SourceClosed))
    ));
    assert!(!outputs.iter().any(|o| matches!(o, CaptureOutput::Error(_))));
    // The ended session is forgotten: a new one starts.
    let (again, _rx) = start(&mut c, "screen:1", 30);
    again.expect("a new session after Ended");
}

/// A sink whose drop takes a while, like one that owns a channel with a slow receiver:
/// the capture thread is still running after it delivered `Ended`.
struct SlowDrop;

impl Drop for SlowDrop {
    fn drop(&mut self) {
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Starts `choice` with a sink that is slow to drop, waits for its `Ended`, and starts
/// again at once: the session is over although its thread is still dropping the sink.
fn restart_right_after_ended(mut c: DesktopScreenCapturer, choice: SourceChoice) -> EndReason {
    let (tx, rx) = mpsc::channel();
    let guard = SlowDrop;
    c.start(
        &choice,
        target(1920, 1080, 100),
        Box::new(move |out| {
            let _ = &guard;
            let _ = tx.send(out);
        }),
    )
    .expect("started");
    let reason = loop {
        if let CaptureOutput::Ended(reason) = next(&rx) {
            break reason;
        }
    };
    let (again, _rx) = start(&mut c, "screen:1", 30);
    again.expect("a new session right after Ended");
    reason
}

#[test]
fn start_right_after_ended_is_not_already_started() {
    assert_eq!(
        restart_right_after_ended(
            backend(Arc::default()),
            SourceChoice::Source("window:2".into())
        ),
        EndReason::SourceClosed
    );
}

#[test]
fn start_right_after_a_cancelled_portal_is_not_already_started() {
    // The Linux ends (picker cancelled, portal session ended) mark the session over before
    // `Ended` as well.
    assert_eq!(
        restart_right_after_ended(portal_backend(), SourceChoice::SystemPicker),
        EndReason::Cancelled
    );
}

#[test]
fn source_that_never_starts_times_out_with_error_then_ended() {
    let mut c = backend(Arc::default());
    c.timeouts.first_frame = Duration::from_millis(200);
    let began = Instant::now();
    let (result, rx) = start(&mut c, "window:5", 100);
    result.expect("started");
    let outputs: Vec<_> = rx.iter().collect();
    assert!(began.elapsed() >= Duration::from_millis(200));
    assert_eq!(outputs.len(), 2, "{outputs:?}");
    assert!(matches!(outputs[0], CaptureOutput::Error(_)));
    assert!(matches!(
        outputs[1],
        CaptureOutput::Ended(EndReason::SourceClosed)
    ));
}

#[test]
fn portal_picker_has_no_first_frame_timeout() {
    // The first-frame timeout is for listed sources: the portal's picker stays open as long
    // as the person likes, and a session on it reports nothing meanwhile.
    let open: Opener =
        Arc::new(
            |_: &SourceChoice| Ok(Box::new(script(Vec::new(), temporary)) as Box<dyn Grabber>),
        );
    let mut c = DesktopScreenCapturer::with_backend(
        CaptureCapabilities {
            in_app_picker: false,
            window_audio: false,
        },
        Arc::new(|| Ok(Vec::new())),
        open,
    );
    c.timeouts.first_frame = Duration::from_millis(100);
    c.timeouts.stall = Duration::from_millis(100);
    let (result, rx) = start_choice(&mut c, &SourceChoice::SystemPicker, 100);
    result.expect("started");
    assert!(matches!(
        rx.recv_timeout(Duration::from_millis(500)),
        Err(RecvTimeoutError::Timeout)
    ));
    c.stop();
}

#[test]
fn stalled_source_reports_stalled_then_resumed_before_its_next_frame() {
    let mut c = backend(Arc::default());
    c.timeouts.stall = Duration::from_millis(100);
    let (result, rx) = start(&mut c, "window:6", 100);
    result.expect("started");
    let mut seen = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(30);
    while seen.len() < 5 {
        assert!(Instant::now() < deadline, "{seen:?}");
        seen.push(match next(&rx) {
            CaptureOutput::Started { .. } => "started",
            CaptureOutput::Frame(_) => "frame",
            CaptureOutput::Stalled => "stalled",
            CaptureOutput::Resumed => "resumed",
            other => panic!("unexpected {other:?}"),
        });
    }
    c.stop();
    assert_eq!(seen, ["started", "frame", "stalled", "resumed", "frame"]);
}

#[test]
fn source_that_never_delivers_reports_error_then_ended() {
    let mut c = backend(Arc::default());
    let (result, rx) = start(&mut c, "window:3", 100);
    result.expect("started");
    let outputs: Vec<_> = rx.iter().collect();
    assert!(matches!(outputs[0], CaptureOutput::Error(_)));
    assert!(matches!(
        outputs[1],
        CaptureOutput::Ended(EndReason::SourceClosed)
    ));
    assert_eq!(outputs.len(), 2);
}

#[test]
fn start_errors_are_synchronous_and_drop_the_sink() {
    let mut c = backend(Arc::default());
    let (result, rx) = start(&mut c, "window:99", 30);
    assert_eq!(
        result,
        Err(CaptureError::SourceNotFound("window:99".into()))
    );
    assert!(matches!(rx.recv(), Err(mpsc::RecvError)));
    let (result, _) = start_choice(&mut c, &SourceChoice::SystemPicker, 30);
    assert!(matches!(result, Err(CaptureError::Unsupported(_))));

    let (ok, _rx) = start(&mut c, "screen:1", 30);
    ok.expect("started");
    let (twice, _rx2) = start(&mut c, "screen:1", 30);
    assert_eq!(twice, Err(CaptureError::AlreadyStarted));
}

#[test]
fn switch_changes_source_without_ended_and_reports_unknown_sources() {
    let opened = Arc::new(Mutex::new(Vec::new()));
    let mut c = backend(opened.clone());
    let (result, rx) = start(&mut c, "screen:1", 100);
    result.expect("started");
    assert!(matches!(next(&rx), CaptureOutput::Started { .. }));
    c.switch(&SourceChoice::Source("window:4".into()));
    let deadline = Instant::now() + Duration::from_secs(30);
    // The new source's size is announced before its first frame (the crate's contract).
    let mut announced = false;
    loop {
        assert!(Instant::now() < deadline, "no frame of the new source");
        match next(&rx) {
            CaptureOutput::Started {
                width: 128,
                height: 72,
            } => announced = true,
            CaptureOutput::Frame(f) if f.width == 128 => {
                assert!(announced, "Started before the new size's frames");
                break;
            }
            CaptureOutput::Frame(_) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    c.switch(&SourceChoice::Source("window:99".into()));
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(Instant::now() < deadline, "no error for an unknown source");
        match next(&rx) {
            CaptureOutput::Error(_) => break,
            CaptureOutput::Frame(_) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    // Still capturing the previous source.
    assert!(matches!(next(&rx), CaptureOutput::Frame(f) if f.width == 128));
    c.stop();
    assert_eq!(
        *opened.lock().unwrap(),
        ["screen:1", "window:4", "window:99"]
    );
}

#[test]
fn update_changes_size_on_the_fly() {
    let mut c = backend(Arc::default());
    let (result, rx) = start(&mut c, "screen:1", 100);
    result.expect("started");
    assert!(matches!(next(&rx), CaptureOutput::Started { .. }));
    c.update(target(32, 32, 100));
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(Instant::now() < deadline, "no frame at the new size");
        if let CaptureOutput::Frame(f) = next(&rx)
            && f.width == 32
        {
            assert_eq!(f.height, 18);
            break;
        }
    }
}

#[test]
fn list_with_thumbnails_captures_one_frame_per_source() {
    let mut c = backend(Arc::default());
    let plain = c.list_sources(false).expect("a list");
    assert!(plain.iter().all(|s| s.thumbnail.is_none()));
    let sources = c.list_sources(true).expect("a list");
    let thumbs: Vec<_> = sources
        .iter()
        .map(|s| s.thumbnail.as_ref().map(|t| (t.width, t.height)))
        .collect();
    // screen:1 needs a retry; window:3 never delivers.
    assert_eq!(
        thumbs,
        [Some((64, 36)), Some((64, 36)), None, Some((128, 72))]
    );
}

#[test]
fn dropping_a_capturer_stops_its_session() {
    let mut c = backend(Arc::default());
    let (result, rx) = start(&mut c, "screen:1", 100);
    result.expect("started");
    drop(c);
    while rx.try_recv().is_ok() {}
    assert!(matches!(
        rx.recv_timeout(Duration::from_millis(50)),
        Err(RecvTimeoutError::Disconnected)
    ));
}

/// libwebrtc's two-buffer queue on Wayland, scripted (#589): `buffers[i]` holds one byte per
/// row (the picture number), `latest` is the published buffer, and `script` says what the
/// PipeWire thread does between the moment a pull shares the latest buffer and the moment it
/// copies it: write a whole picture into the other buffer and publish it, or start writing a
/// picture into a buffer and stall after some rows.
struct ScriptedQueue {
    buffers: [Vec<u8>; 2],
    latest: usize,
    script: std::collections::VecDeque<Vec<Writer>>,
    copies: usize,
}

#[derive(Clone, Copy)]
enum Writer {
    /// Writes picture `.1` into buffer `.0` and publishes it.
    Publish(usize, u8),
    /// Writes picture `.1` into the first `.2` rows of buffer `.0`, then stalls.
    Stall(usize, u8, usize),
}

impl ScriptedQueue {
    const ADDRESS: [usize; 2] = [0x1000, 0x2000];

    fn new(rows: usize) -> Self {
        Self {
            buffers: [vec![4; rows], vec![5; rows]],
            latest: 1,
            script: std::collections::VecDeque::new(),
            copies: 0,
        }
    }
}

impl super::rtc::LatestFrame for ScriptedQueue {
    type Copy = Vec<u8>;

    fn copy(&mut self) -> super::rtc::Pulled<Vec<u8>> {
        self.copies += 1;
        let shared = self.latest;
        for writer in self.script.pop_front().unwrap_or_default() {
            match writer {
                Writer::Publish(buffer, picture) => {
                    self.buffers[buffer].fill(picture);
                    self.latest = buffer;
                }
                Writer::Stall(buffer, picture, rows) => self.buffers[buffer][..rows].fill(picture),
            }
        }
        // The writer is stalled: the copy and the comparison see the same bytes.
        let mut copy = Vec::new();
        assert!(stable_copy(&self.buffers[shared], &mut copy));
        super::rtc::Pulled::Copied {
            address: Self::ADDRESS[shared],
            copy,
        }
    }

    fn latest(&mut self) -> Option<usize> {
        Some(Self::ADDRESS[self.latest])
    }
}

/// #589, the ownership rule: a copy of a buffer libwebrtc's PipeWire thread stalled in the
/// middle of writing matches the buffer after it is made, so only the second look tells:
/// the latest frame is no longer the buffer that was copied. That copy is pulled again;
/// without the second look (X11, Windows), it would be handed on with the next picture but
/// one in its top rows.
#[test]
fn a_copy_of_a_buffer_the_writer_stalls_in_is_pulled_again() {
    use super::rtc::pull_stable;
    // Buffer 1 holds picture 5, the latest. While the pull shares it, picture 6 goes into
    // buffer 0 and is published, and picture 7 starts into buffer 1 and stalls after 3 rows.
    let script = || {
        let mut queue = ScriptedQueue::new(8);
        queue
            .script
            .push_back(vec![Writer::Publish(0, 6), Writer::Stall(1, 7, 3)]);
        queue
    };

    let mut queue = script();
    assert_eq!(pull_stable(&mut queue, true).ok(), Some(vec![6; 8]));
    assert_eq!(queue.copies, 2);

    let mut queue = script();
    assert_eq!(
        pull_stable(&mut queue, false).ok(),
        Some(vec![7, 7, 7, 5, 5, 5, 5, 5]),
        "without the second look the mixed copy goes through"
    );
}

/// #589: a frame that changed while it was copied, or that libwebrtc moved on from every
/// time, is pulled again and skipped after `TORN_RETRIES` more pulls.
#[test]
fn a_torn_frame_is_pulled_again_and_skipped_if_it_stays_torn() {
    use super::rtc::{LatestFrame, Pulled, TORN_RETRIES, pull_stable};
    struct Torn(usize, usize);
    impl LatestFrame for Torn {
        type Copy = u8;
        fn copy(&mut self) -> Pulled<u8> {
            self.0 += 1;
            if self.0 <= self.1 {
                Pulled::Torn
            } else {
                Pulled::Copied {
                    address: 1,
                    copy: 9,
                }
            }
        }
        fn latest(&mut self) -> Option<usize> {
            Some(1)
        }
    }
    let mut frames = Torn(0, 2);
    assert_eq!(pull_stable(&mut frames, true).ok(), Some(9));
    assert_eq!(frames.0, 3);
    let mut frames = Torn(0, usize::MAX);
    assert!(matches!(
        pull_stable(&mut frames, true),
        Err(Grab::Temporary)
    ));
    assert_eq!(frames.0, TORN_RETRIES + 1);

    // Moved on every time: the writer keeps publishing a buffer while it is copied.
    let mut queue = ScriptedQueue::new(4);
    for picture in 6..20 {
        let other = usize::from(picture % 2 == 1);
        queue
            .script
            .push_back(vec![Writer::Publish(other, picture)]);
    }
    assert!(matches!(
        pull_stable(&mut queue, true),
        Err(Grab::Temporary)
    ));
    assert_eq!(queue.copies, TORN_RETRIES + 1);
}

#[test]
fn stable_copy_returns_the_bytes_of_a_frame_nobody_writes() {
    let data: Vec<u8> = (0..=255).cycle().take(4096).collect();
    let mut copy = vec![7; 10];
    assert!(stable_copy(&data, &mut copy));
    assert_eq!(copy, data);
}
