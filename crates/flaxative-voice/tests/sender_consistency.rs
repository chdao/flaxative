//! Sender-side consistency, stage by stage (#589): is every frame a viewer gets one picture,
//! and if not, which stage of the sender mixed it?
//!
//! The source is a [`RowCounter`]: every row of frame `n` carries `n`, so every frame is
//! checked row by row ([`read_rows`]) at each stage:
//!
//! - **raw**: the BGRA pixels the capture thread copied out of libwebrtc's frame
//!   (`flaxative_capture::desktop::probe`), before conversion, trusted or not; `torn` counts the
//!   copies that changed while they were made and `moved_on` those whose buffer libwebrtc had
//!   moved on from (both dropped). Mixed frames here that do not reach "converted" were caught.
//! - **converted**: the I420 frames `DesktopScreenCapturer` delivers (what the runtime hands to
//!   the session and the `FrameBus`).
//! - **received**: what a second session in the same room decodes, after the screen share's
//!   encoder (H.264 with the chosen encoder path), the server and the viewer's decoder.
//!
//! With `SC_SOURCE=capture` (the default) the frames come from the real Wayland capture path:
//! libwebrtc's portal capturer, its PipeWire stream, this crate's conversion. That needs the
//! private D-Bus, PipeWire daemon, synthetic source and stand-in portal of
//! `tools/capture-consistency/run.sh --chain`, which runs this test. `SC_SOURCE=pattern` feeds
//! the same frames, generated in-process, straight to the session (encoder only). Nothing here
//! touches a real screen or the live instance.
//!
//! Not part of `cargo xtask ci`: `#[ignore]`d, and it does nothing unless
//! `FLUXER_SENDER_CONSISTENCY=1`. It needs a local `livekit-server --dev`
//! (`FLUXER_LIVEKIT_URL`, default `ws://127.0.0.1:7880`; the key pair of
//! `support/livekit_server.rs`; `cargo xtask livekit-server -- <command>` starts one for the run).
//!
//! Environment: `SC_SIZE` (`1920x1080`, the capture target and the published size),
//! `SC_FPS` (60), `SC_SECONDS` (60), `SC_ENCODER_GPU` (a GPU id: the "Encoding GPU" setting,
//! #857), `SC_BACKEND` (`auto`, `hardware` or `software`: the
//! "Encoder path" setting), `SC_CODEC` (`h264`, `h265`, `av1`, `vp8` or `vp9`; the codec
//! published), `SC_BITRATE` (6 000 000), `SC_EXPECT_CLEAN=1` to fail on any mixed frame at any
//! stage. `cpu` reports the process's CPU time over the measured window (capture,
//! conversion, encoder and the viewer's decoder together). With a build that has the
//! `webrtc-sys` patch of #764, `FLUXER_H264_DUMP=<file>` keeps what the H.264 encoder
//! produced, for `ffprobe` (profile, level).
//!
//! `SC_SETTING` (`480p`, `720p`, `1080p`, `1440p` or `source`, #876) sizes the share as the
//! app does for that resolution setting instead of `SC_SIZE`: the capture is asked for the
//! preset's box (`params::preset_size`, what `capture_target` asks for), and the share is
//! published at what `params::fit_to_preset` makes of the size the capture delivers (what
//! `encode_params` gives the session). With `tools/capture-consistency/run.sh --chain
//! --setting …` the source is the monitor size given to run.sh. A line
//! `SENDER_CONSISTENCY dims` then names the setting, the captured and the published size;
//! the received sizes are in the `received` stage's `sizes`, and black or unreadable rows
//! (bars inside the frame) count as `mixed`.
#![cfg(target_os = "linux")]

#[path = "support/livekit_server.rs"]
mod livekit_server;

use std::collections::BTreeMap;
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flaxative_capture::desktop::probe::{RawPull, Verdict, set_raw_probe};
use flaxative_capture::{
    CaptureOutput, CaptureTarget, DesktopScreenCapturer, ScreenCapturer, SourceChoice,
};
use flaxative_core::voice::{
    Degradation, EncodeParams, EncoderBackend, TrackSource, VideoCodec, VoiceCommand, VoiceEvent,
};
use flaxative_video::VideoFrame;
use flaxative_video::check::{RowCounter, RowsVerdict, read_rows};
use flaxative_voice::{VoiceHandle, VoiceSession};
use livekit_api::access_token::VideoGrants;
use secrecy::SecretString;
use tokio::sync::mpsc;
use tokio::time::Instant;
use url::Url;

const ENABLE_ENV: &str = "FLUXER_SENDER_CONSISTENCY";

const ALICE: &str = "user_1001_quiet-otter";
const BOB: &str = "user_1002_brave-finch";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const VIDEO_TIMEOUT: Duration = Duration::from_secs(30);
/// Mixed frames whose rows are printed.
const EXAMPLES: usize = 10;

fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn token(room: &str, identity: &str) -> SecretString {
    let jwt = livekit_server::access_token()
        .with_identity(identity)
        .with_name(identity)
        .with_grants(VideoGrants {
            room_join: true,
            room: room.to_owned(),
            ..VideoGrants::default()
        })
        .to_jwt()
        .expect("a token signed with the dev key");
    SecretString::from(jwt)
}

/// The name and CPU time (user and system) of a `/proc/.../stat` file, in clock ticks of
/// 10 ms.
fn stat_cpu(path: &str) -> Option<(String, u64)> {
    let stat = std::fs::read_to_string(path).ok()?;
    // The command name is in parentheses and may hold spaces.
    let (head, rest) = stat.rsplit_once(')')?;
    let name = head.split_once('(').map_or("", |(_, name)| name).to_owned();
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // utime and stime are fields 14 and 15 of proc(5); `fields` starts at field 3.
    let ticks = [11, 12]
        .iter()
        .filter_map(|i| fields.get(*i).and_then(|v| v.parse::<u64>().ok()))
        .sum();
    Some((name, ticks))
}

/// The CPU time this process has used so far: the capture, the conversion, the encoder,
/// the viewer's decoder and this test's checkers together.
fn cpu_time() -> Duration {
    Duration::from_millis(stat_cpu("/proc/self/stat").map_or(0, |(_, ticks)| ticks) * 10)
}

/// The CPU time of each thread of this process so far, in clock ticks, by thread id.
fn thread_times() -> BTreeMap<String, (String, u64)> {
    let mut threads = BTreeMap::new();
    for entry in std::fs::read_dir("/proc/self/task")
        .into_iter()
        .flatten()
        .flatten()
    {
        let tid = entry.file_name().to_string_lossy().into_owned();
        if let Some(stat) = stat_cpu(&format!("/proc/self/task/{tid}/stat")) {
            threads.insert(tid, stat);
        }
    }
    threads
}

/// The CPU seconds each thread name used between `from` and now, the busiest first (the
/// encoder runs on libwebrtc's `EncoderQueue`).
fn busiest_threads(from: &BTreeMap<String, (String, u64)>) -> Vec<(String, f64)> {
    let mut by_name: BTreeMap<String, u64> = BTreeMap::new();
    for (tid, (name, ticks)) in thread_times() {
        let before = from.get(&tid).map_or(0, |(_, ticks)| *ticks);
        *by_name.entry(name).or_default() += ticks.saturating_sub(before);
    }
    let mut busiest: Vec<(String, f64)> = by_name
        .into_iter()
        .map(|(name, ticks)| (name, ticks as f64 / 100.0))
        .filter(|(_, seconds)| *seconds >= 0.5)
        .collect();
    busiest.sort_by(|a, b| b.1.total_cmp(&a.1));
    busiest
}

/// Each encoder implementation the sender's statistics named: hardware, reports, best fps.
type Encoders = BTreeMap<String, (bool, u64, f32)>;

/// What one stage saw.
#[derive(Debug, Default)]
struct Stage {
    frames: u64,
    /// Frames whose rows do not all carry one counter (two pictures, black or unreadable
    /// rows).
    mixed: u64,
    /// Of those, frames whose top rows are black.
    black_top: u64,
    /// Frames too small or malformed to read.
    unreadable: u64,
    /// Copies that changed while they were made (raw stage only).
    torn: u64,
    /// Copies whose buffer libwebrtc had moved on from once they were compared (raw only).
    moved_on: u64,
    /// Raw stage: mixed copies by what the capture did with them (0 trusted, 1 dropped as
    /// torn, 2 dropped as moved on). Mixed copies under 2 passed the comparison: without the
    /// second look they would have been converted and encoded.
    mixed_by_verdict: BTreeMap<i64, u64>,
    /// This is the raw stage.
    raw: bool,
    /// Frames whose counter is lower than the frame before (received stage only).
    backwards: u64,
    /// The distance between the two pictures of a two-picture frame (top minus bottom),
    /// counted.
    distances: BTreeMap<i64, u64>,
    examples: Vec<String>,
    last: Option<u32>,
    sizes: BTreeMap<(u32, u32), u64>,
}

impl Stage {
    fn observe(&mut self, frame: &VideoFrame) {
        self.frames += 1;
        *self.sizes.entry((frame.width, frame.height)).or_default() += 1;
        let Some(verdict) = read_rows(frame) else {
            self.unreadable += 1;
            return;
        };
        let mixed = self.mixed;
        self.judge(&verdict);
        if self.raw && self.mixed > mixed {
            // Raw stage: what the capture made of the mixed copy (0 trusted, 1 torn, 2 moved on).
            *self.mixed_by_verdict.entry(frame.timestamp_us).or_default() += 1;
        }
    }

    fn judge(&mut self, verdict: &RowsVerdict) {
        if let Some(counter) = verdict.whole() {
            if let Some(last) = self.last {
                // Modulo 4096; a step back of less than half the range is a step back.
                let back = (last + 4096 - counter) % 4096;
                if back != 0 && back < 2048 {
                    self.backwards += 1;
                }
            }
            self.last = Some(counter);
            return;
        }
        self.mixed += 1;
        if verdict.black_top() {
            self.black_top += 1;
        }
        let counters: Vec<u32> = verdict
            .runs()
            .iter()
            .filter_map(|(_, _, what)| match what {
                flaxative_video::check::RowRead::Counter(c) => Some(*c),
                _ => None,
            })
            .collect();
        if let (Some(top), Some(bottom)) = (counters.first(), counters.last())
            && top != bottom
        {
            let d = (i64::from(*top) - i64::from(*bottom) + 4096 + 2048) % 4096 - 2048;
            *self.distances.entry(d).or_default() += 1;
        }
        if self.examples.len() < EXAMPLES {
            self.examples.push(verdict.describe());
        }
    }

    fn report(&self, name: &str) {
        eprintln!(
            "SENDER_CONSISTENCY stage={name} frames={} mixed={} black_top={} unreadable={} \
             torn={} moved_on={} mixed_by_verdict={:?} backwards={} distances={:?} sizes={:?}",
            self.frames,
            self.mixed,
            self.black_top,
            self.unreadable,
            self.torn,
            self.moved_on,
            self.mixed_by_verdict,
            self.backwards,
            self.distances,
            self.sizes
        );
        for example in &self.examples {
            eprintln!("  {name} mixed frame rows: {example}");
        }
    }
}

/// Checks frames off the thread that produced them, so the check does not change the
/// timing it measures; frames that come while it is busy are counted, not checked.
struct Checker {
    tx: std_mpsc::SyncSender<VideoFrame>,
    stage: Arc<Mutex<Stage>>,
    skipped: Arc<Mutex<u64>>,
}

impl Checker {
    fn spawn() -> Self {
        let (tx, rx) = std_mpsc::sync_channel::<VideoFrame>(8);
        let stage = Arc::new(Mutex::new(Stage::default()));
        let seen = Arc::clone(&stage);
        std::thread::spawn(move || {
            while let Ok(frame) = rx.recv() {
                seen.lock().unwrap().observe(&frame);
            }
        });
        Self {
            tx,
            stage,
            skipped: Arc::new(Mutex::new(0)),
        }
    }
}

struct Peer {
    identity: &'static str,
    handle: Arc<VoiceHandle>,
    events: mpsc::Receiver<VoiceEvent>,
}

impl Peer {
    async fn join(server: &Url, room: &str, identity: &'static str) -> Self {
        let (sender, events) = mpsc::channel(1024);
        let handle = Arc::new(VoiceSession::livekit(sender));
        handle.send(VoiceCommand::Connect {
            url: server.clone(),
            token: token(room, identity),
            e2ee_key: None,
            max_bitrate: 64_000,
            stereo: false,
        });
        let mut peer = Self {
            identity,
            handle,
            events,
        };
        let first = peer.wait_for(CONNECT_TIMEOUT, |_| true).await;
        assert_eq!(first, VoiceEvent::Connected, "{identity} did not connect");
        peer
    }

    async fn wait_for(
        &mut self,
        within: Duration,
        wanted: impl Fn(&VoiceEvent) -> bool,
    ) -> VoiceEvent {
        let deadline = Instant::now() + within;
        loop {
            let event = tokio::time::timeout_at(deadline, self.events.recv())
                .await
                .unwrap_or_else(|_| panic!("{}: no expected event in {within:?}", self.identity))
                .unwrap_or_else(|| panic!("{}: the session ended", self.identity));
            if wanted(&event) {
                return event;
            }
        }
    }
}

/// The share's frames: from the real capture path, or generated here.
enum Source {
    Capture(DesktopScreenCapturer),
    Pattern(
        std::thread::JoinHandle<()>,
        Arc<std::sync::atomic::AtomicBool>,
    ),
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a local livekit-server and, for capture, tools/capture-consistency/run.sh --chain"]
async fn every_stage_of_the_sender_keeps_frames_whole() {
    if std::env::var(ENABLE_ENV).as_deref() != Ok("1") {
        eprintln!("skipped: {ENABLE_ENV} is not 1");
        return;
    }
    // What libwebrtc says about the encoder (NVENC failing to start, the switch away from
    // it), on stderr next to the results.
    struct RtcLog;
    impl log::Log for RtcLog {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            true
        }
        fn log(&self, record: &log::Record<'_>) {
            let msg = record.args().to_string();
            if record.target() == "libwebrtc"
                && [
                    "NVENC",
                    "NvEncoder",
                    "CUDA",
                    "RequestEncoderSwitch",
                    "Failed to initialize",
                    "FLUXER_H264_DUMP",
                    "falling back",
                    "software encoder",
                    // #857: the VAAPI devices, the hardware encoder order, its steps.
                    "VAAPI",
                    "Hardware encoder",
                    "hardware encoder order",
                ]
                .iter()
                .any(|k| msg.contains(k))
            {
                eprintln!("libwebrtc: {msg}");
            }
        }
        fn flush(&self) {}
    }
    let _ = log::set_boxed_logger(Box::new(RtcLog));
    log::set_max_level(log::LevelFilter::Debug);
    let server = Url::parse(&livekit_server::server()).expect("server URL");
    let setting = std::env::var("SC_SETTING").ok().map(|name| {
        use flaxative_core::voice::ScreenshareResolution as R;
        match name.as_str() {
            "480p" => R::Low480p,
            "720p" => R::Medium,
            "1080p" => R::High,
            "1440p" => R::Ultra,
            "source" => R::Source,
            other => panic!("SC_SETTING {other}: 480p, 720p, 1080p, 1440p or source"),
        }
    });
    let (width, height) = if let Some(setting) = setting {
        flaxative_core::voice::stream::params::preset_size(setting)
    } else {
        let size = env_or("SC_SIZE", "1920x1080".to_owned());
        let (w, h) = size.split_once('x').expect("SC_SIZE is WxH");
        (
            w.parse::<u32>().expect("width"),
            h.parse::<u32>().expect("height"),
        )
    };
    let fps: u32 = env_or("SC_FPS", 60);
    let seconds: u64 = env_or("SC_SECONDS", 60);
    let bitrate: u32 = env_or("SC_BITRATE", 6_000_000);
    let backend = match env_or("SC_BACKEND", "auto".to_owned()).as_str() {
        "hardware" => EncoderBackend::PreferHardware,
        "software" => EncoderBackend::PreferSoftware,
        _ => EncoderBackend::Auto,
    };
    let capture = env_or("SC_SOURCE", "capture".to_owned()) != "pattern";
    let codec = match env_or("SC_CODEC", "h264".to_owned()).as_str() {
        "h265" => VideoCodec::H265,
        "av1" => VideoCodec::Av1,
        "vp8" => VideoCodec::Vp8,
        "vp9" => VideoCodec::Vp9,
        _ => VideoCodec::H264,
    };

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let room = format!("fluxer-sc-{}-{nanos}", std::process::id());
    let mut alice = Peer::join(&server, &room, ALICE).await;
    let bob = Peer::join(&server, &room, BOB).await;
    let mut video = bob.handle.remote_video();
    bob.handle.send(VoiceCommand::SetSubscribed {
        identity: ALICE.to_owned(),
        source: TrackSource::ScreenShare,
        subscribed: true,
    });

    // Stage "raw": every pull of the capture thread, checked on another thread.
    let raw = Checker::spawn();
    raw.stage.lock().unwrap().raw = true;
    // Copies dropped as torn, and as moved on from (`pull_stable`'s second look).
    let raw_torn = Arc::new(Mutex::new((0u64, 0u64)));
    {
        let tx = raw.tx.clone();
        let skipped = Arc::clone(&raw.skipped);
        let torn = Arc::clone(&raw_torn);
        set_raw_probe(Box::new(move |pull: &RawPull<'_>| {
            // Every copy is checked, trusted or not: "raw" is what libwebrtc handed over.
            match pull.verdict {
                Verdict::Trusted => {}
                Verdict::Torn => torn.lock().unwrap().0 += 1,
                Verdict::MovedOn => torn.lock().unwrap().1 += 1,
            }
            let row = pull.width as usize * 4;
            let mut data = Vec::with_capacity(row * pull.height as usize);
            for line in pull
                .bgra
                .chunks(pull.stride as usize)
                .take(pull.height as usize)
            {
                data.extend_from_slice(&line[..row.min(line.len())]);
            }
            // The verdict rides in the timestamp, which this stage does not otherwise use.
            let verdict = match pull.verdict {
                Verdict::Trusted => 0,
                Verdict::Torn => 1,
                Verdict::MovedOn => 2,
            };
            if tx
                .try_send(VideoFrame::bgra(pull.width, pull.height, verdict, data))
                .is_err()
            {
                *skipped.lock().unwrap() += 1;
            }
        }));
    }
    // Stage "converted": what the capturer delivers, handed to the session as the runtime
    // does (`capture_rt::hand_on`) and checked on another thread.
    let converted = Checker::spawn();

    let handle = Arc::clone(&alice.handle);
    // The size the capture delivers (`CaptureOutput::Started`).
    let (started_tx, started_rx) = std_mpsc::channel::<(u32, u32)>();
    let source = if capture {
        let mut capturer = DesktopScreenCapturer::new().expect("a Wayland session (run.sh)");
        let tx = converted.tx.clone();
        let skipped = Arc::clone(&converted.skipped);
        capturer
            .start(
                &SourceChoice::SystemPicker,
                CaptureTarget {
                    max_width: width,
                    max_height: height,
                    fps,
                },
                Box::new(move |out| match out {
                    CaptureOutput::Frame(frame) => {
                        handle.push_video(frame.clone());
                        if tx.try_send(frame).is_err() {
                            *skipped.lock().unwrap() += 1;
                        }
                    }
                    CaptureOutput::Ended(reason) => panic!("capture ended: {reason:?}"),
                    CaptureOutput::Started { width, height } => {
                        eprintln!("capture: started {width}x{height}");
                        let _ = started_tx.send((width, height));
                    }
                    other => eprintln!("capture: {other:?}"),
                }),
            )
            .expect("capture starts");
        Source::Capture(capturer)
    } else {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let tx = converted.tx.clone();
        let thread = std::thread::spawn(move || {
            let pattern = RowCounter { width, height };
            let interval = Duration::from_secs(1) / fps;
            let began = std::time::Instant::now();
            let mut n = 0u32;
            while !stopped.load(std::sync::atomic::Ordering::Relaxed) {
                let mut frame = pattern.frame(n);
                frame.timestamp_us = began.elapsed().as_micros() as i64;
                handle.push_video(frame.clone());
                let _ = tx.try_send(frame);
                n = n.wrapping_add(1);
                std::thread::sleep(
                    (began + interval * n).saturating_duration_since(std::time::Instant::now()),
                );
            }
        });
        Source::Pattern(thread, stop)
    };

    // With a setting: published at what the app makes of the captured size.
    let (published_w, published_h) = match setting {
        Some(setting) => {
            let captured = if capture {
                started_rx
                    .recv_timeout(VIDEO_TIMEOUT)
                    .expect("the capture starts")
            } else {
                (width, height)
            };
            let fit = flaxative_core::voice::stream::params::fit_to_preset(setting, Some(captured));
            eprintln!(
                "SENDER_CONSISTENCY dims setting={setting:?} box={width}x{height} \
                 captured={}x{} published={}x{}",
                captured.0, captured.1, fit.width, fit.height
            );
            (fit.width, fit.height)
        }
        None => (width, height),
    };
    alice.handle.send(VoiceCommand::PublishScreenShare {
        share: flaxative_core::voice::ShareId(1),
        codec,
        params: EncodeParams {
            width: published_w,
            height: published_h,
            fps,
            max_bitrate: bitrate,
            degradation: Degradation::MaintainResolution,
            scalability_mode: None,
            backend,
            // #857: a GPU id, as the "Encoding GPU" setting stores it.
            encoder_gpu: std::env::var("SC_ENCODER_GPU").ok(),
            motion: false,
        },
        with_audio: false,
    });
    let sid = match alice
        .wait_for(VIDEO_TIMEOUT, |event| {
            matches!(
                event,
                VoiceEvent::LocalTrackPublished {
                    source: TrackSource::ScreenShare,
                    ..
                }
            )
        })
        .await
    {
        VoiceEvent::LocalTrackPublished { sid, .. } => sid,
        _ => unreachable!(),
    };

    // The encoder the share really uses, from the sender's statistics.
    let encoders: Arc<Mutex<Encoders>> = Arc::default();
    let seen_encoders = Arc::clone(&encoders);
    let mut alice_events = std::mem::replace(&mut alice.events, mpsc::channel(1).1);
    let stats = tokio::spawn(async move {
        while let Some(event) = alice_events.recv().await {
            if let VoiceEvent::EncoderStats {
                implementation,
                hardware,
                fps,
                ..
            } = event
            {
                let mut map = seen_encoders.lock().unwrap();
                let entry = map.entry(implementation).or_insert((hardware, 0, 0.0));
                entry.1 += 1;
                entry.2 = entry.2.max(fps);
            }
        }
    });

    // Stage "received", from the first frame on.
    let mut received = Stage::default();
    let mut deadline = Instant::now() + VIDEO_TIMEOUT;
    let mut started = false;
    // CPU time and wall time over the measured window (from the first frame received).
    let mut cpu_from = (cpu_time(), std::time::Instant::now());
    let mut threads_from = thread_times();
    while let Ok(Some(remote)) = tokio::time::timeout_at(deadline, video.recv()).await {
        if remote.identity != ALICE || remote.sid != sid {
            continue;
        }
        if !started {
            started = true;
            deadline = Instant::now() + Duration::from_secs(seconds);
            cpu_from = (cpu_time(), std::time::Instant::now());
            threads_from = thread_times();
        }
        received.observe(&remote.frame);
    }
    let cpu = cpu_time().saturating_sub(cpu_from.0);
    let wall = cpu_from.1.elapsed();
    let threads = busiest_threads(&threads_from);

    match source {
        Source::Capture(mut capturer) => capturer.stop(),
        Source::Pattern(thread, stop) => {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let _ = thread.join();
        }
    }
    alice.handle.send(VoiceCommand::UnpublishScreenShare);
    stats.abort();
    alice.handle.send(VoiceCommand::Disconnect);
    bob.handle.send(VoiceCommand::Disconnect);
    tokio::time::sleep(Duration::from_millis(500)).await;

    eprintln!(
        "SENDER_CONSISTENCY config size={width}x{height} fps={fps} seconds={seconds} \
         backend={backend:?} codec={codec:?} bitrate={bitrate} source={} encoders={:?}",
        if capture { "capture" } else { "pattern" },
        encoders.lock().unwrap()
    );
    // #857: the GPUs, their kinds and encoders, as the hardware encoder order sees them.
    for gpu in flaxative_voice::gpu::encoder_gpus() {
        eprintln!(
            "SENDER_CONSISTENCY gpu id={} name={:?} kind={} display={} encoder={:?}",
            gpu.id,
            gpu.name,
            gpu.kind.word(),
            gpu.display,
            gpu.encoder
        );
    }
    eprintln!(
        "SENDER_CONSISTENCY cpu seconds={:.1} wall={:.1} cores={:.2} threads={threads:?}",
        cpu.as_secs_f64(),
        wall.as_secs_f64(),
        cpu.as_secs_f64() / wall.as_secs_f64().max(0.001)
    );
    let raw_skipped = *raw.skipped.lock().unwrap();
    let mut raw = std::mem::take(&mut *raw.stage.lock().unwrap());
    (raw.torn, raw.moved_on) = *raw_torn.lock().unwrap();
    if capture {
        raw.report("raw");
    }
    let converted_stage = std::mem::take(&mut *converted.stage.lock().unwrap());
    converted_stage.report("converted");
    eprintln!(
        "SENDER_CONSISTENCY unchecked raw={} converted={}",
        raw_skipped,
        *converted.skipped.lock().unwrap()
    );
    received.report("received");
    assert!(received.frames > 0, "the viewer got no frame");
    if std::env::var("SC_EXPECT_CLEAN").as_deref() == Ok("1") {
        assert_eq!(
            (raw.mixed, converted_stage.mixed, received.mixed),
            (0, 0, 0),
            "mixed frames at some stage"
        );
    }
}
