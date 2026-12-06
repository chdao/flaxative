//! Self-tests in a child process (#888): a hardware encoder or its driver that crashes during
//! its self-test can only take the child down. The parent records "crashed" with the child's
//! exit status and last lines (the encoder step it had reached, an exception the crash
//! reporter printed), never uses that encoder, and stays up.
//!
//! The application re-runs itself with [`CHILD_FLAG`] and the encoder and size to test
//! (`flaxative --hardware-encoder-selftest <luid|-> <width> <height> <fps> <bitrate> <name>`),
//! before anything else starts; the child prints the verdict as `fluxer-selftest:` lines
//! ([`render`]) and exits. An encoder that passed in the child is then used in the client's
//! own process for real shares.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use flaxative_mf::EncoderSpec;

use crate::rtc::pre_encoded::EncoderConfig;
use crate::selftest::{Failure, Measurement, Verdict};

/// The hidden first argument of a self-test child.
pub const CHILD_FLAG: &str = "--hardware-encoder-selftest";

/// The prefix of the verdict's lines in the child's output.
const PREFIX: &str = "fluxer-selftest: ";

/// Lines of the child's output kept for a crash report.
const LAST_LINES: usize = 4;

/// The program self-tests run in, when set (the application sets its own executable).
static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// Self-tests run in child processes of `program` (the application's own executable) from
/// now on. Without it they run in this process (tests, tools).
pub fn isolate_self_tests_in(program: PathBuf) {
    let _ = PROGRAM.set(program);
}

#[cfg_attr(not(all(windows, feature = "mf-encoder")), allow(dead_code))]
pub(crate) fn program() -> Option<PathBuf> {
    PROGRAM.get().cloned()
}

/// The child's arguments for `spec` at `config`.
#[must_use]
pub fn child_args(spec: &EncoderSpec, config: EncoderConfig) -> Vec<String> {
    vec![
        CHILD_FLAG.to_owned(),
        spec.luid
            .map_or_else(|| "-".to_owned(), |luid| format!("{luid:016x}")),
        config.width.to_string(),
        config.height.to_string(),
        config.fps.to_string(),
        config.bitrate_bps.to_string(),
        spec.name.clone(),
    ]
}

/// [`child_args`] read back (without the program name); `None` when they are not.
#[must_use]
pub fn parse_child_args(args: &[String]) -> Option<(EncoderSpec, EncoderConfig)> {
    let [flag, luid, width, height, fps, bitrate, name @ ..] = args else {
        return None;
    };
    if flag != CHILD_FLAG || name.is_empty() {
        return None;
    }
    let luid = match luid.as_str() {
        "-" => None,
        hex => Some(u64::from_str_radix(hex, 16).ok()?),
    };
    Some((
        EncoderSpec {
            luid,
            name: name.join(" "),
            hardware: true,
        },
        EncoderConfig {
            width: width.parse().ok()?,
            height: height.parse().ok()?,
            fps: fps.parse().ok()?,
            bitrate_bps: bitrate.parse().ok()?,
        },
    ))
}

/// The verdict as the child prints it.
#[must_use]
pub fn render(verdict: &Verdict) -> String {
    let m = &verdict.measurement;
    let mut out = String::new();
    let mut line = |key: &str, value: String| {
        out.push_str(PREFIX);
        out.push_str(key);
        out.push('=');
        out.push_str(&value.replace(['\n', '\r'], " "));
        out.push('\n');
    };
    let number = |value: Option<u64>| value.map_or_else(String::new, |v| v.to_string());
    let float = |value: Option<f64>| value.map_or_else(String::new, |v| format!("{v}"));
    line("open_ms", number(m.open_ms));
    line("first_output_ms", number(m.first_output_ms));
    line("fps", float(m.fps));
    line("bitrate_a", number(m.bitrate_a));
    line("bitrate_b", number(m.bitrate_b));
    line("psnr_db", float(m.psnr_db));
    line("keyframe_ms", number(m.keyframe_ms));
    line("frames_in", m.frames_in.to_string());
    line("units_out", m.units_out.to_string());
    line("encoder", m.encoder.clone());
    line("total_ms", m.total_ms.to_string());
    for failure in &verdict.failures {
        line("failure", format!("{}\t{failure}", failure.check()));
    }
    line("end", String::new());
    out
}

/// The verdict of a child's output at `config`; `None` without the end line (the child did
/// not finish).
#[must_use]
pub fn parse(stdout: &str, config: EncoderConfig) -> Option<Verdict> {
    let mut m = Measurement {
        config: Some(config),
        ..Measurement::default()
    };
    let mut failures = Vec::new();
    let mut ended = false;
    for line in stdout.lines() {
        let Some((key, value)) = line.strip_prefix(PREFIX).and_then(|l| l.split_once('=')) else {
            continue;
        };
        let number = || value.parse::<u64>().ok();
        let float = || value.parse::<f64>().ok();
        match key {
            "open_ms" => m.open_ms = number(),
            "first_output_ms" => m.first_output_ms = number(),
            "fps" => m.fps = float(),
            "bitrate_a" => m.bitrate_a = number(),
            "bitrate_b" => m.bitrate_b = number(),
            "psnr_db" => m.psnr_db = float(),
            "keyframe_ms" => m.keyframe_ms = number(),
            "frames_in" => m.frames_in = value.parse().unwrap_or(0),
            "units_out" => m.units_out = value.parse().unwrap_or(0),
            "encoder" => m.encoder = value.to_owned(),
            "total_ms" => m.total_ms = value.parse().unwrap_or(0),
            "failure" => {
                let (check, text) = value.split_once('\t').unwrap_or(("isolated", value));
                failures.push(Failure::Isolated {
                    check: check.to_owned(),
                    text: text.to_owned(),
                });
            }
            "end" => ended = true,
            _ => {}
        }
    }
    ended.then_some(Verdict {
        measurement: m,
        failures,
    })
}

/// The last non-empty lines of `text`, joined, for a crash report.
fn last_lines(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    lines[lines.len().saturating_sub(LAST_LINES)..].join(" | ")
}

/// Reads all of a pipe on a thread of its own (a child that fills a pipe nobody reads would
/// block).
/// What a child's pipe has given so far, read on its own thread.
///
/// The reader is never joined: a child that had to be killed may have started processes of
/// its own that still hold the pipe open, and waiting for the end of the pipe would then wait
/// for them (seen on CI: the stuck-child test took a minute where its shell did not `exec`).
struct Drain {
    text: std::sync::Arc<std::sync::Mutex<(Vec<u8>, bool)>>,
}

impl Drain {
    fn start(pipe: Option<impl std::io::Read + Send + 'static>) -> Self {
        let text = std::sync::Arc::new(std::sync::Mutex::new((Vec::new(), pipe.is_none())));
        if let Some(mut pipe) = pipe {
            let shared = std::sync::Arc::clone(&text);
            std::thread::spawn(move || {
                let mut chunk = [0_u8; 4096];
                loop {
                    let read = pipe.read(&mut chunk).unwrap_or(0);
                    let mut state = shared
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if read == 0 {
                        state.1 = true;
                        return;
                    }
                    state.0.extend_from_slice(&chunk[..read]);
                }
            });
        }
        Self { text }
    }

    /// What was read, waiting at most `patience` for the end of the pipe.
    fn take(&self, patience: Duration) -> String {
        let deadline = Instant::now() + patience;
        loop {
            {
                let state = self
                    .text
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if state.1 || Instant::now() >= deadline {
                    return String::from_utf8_lossy(&state.0).into_owned();
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// How long a child's output is waited for once the child itself has ended.
const DRAIN_PATIENCE: Duration = Duration::from_secs(2);

/// Runs `command` (a self-test child) for at most `timeout` and makes its verdict at `config`:
/// what it printed, or "crashed" with its exit status and last lines, or "stuck" when it
/// had to be killed.
pub fn run_child(mut command: Command, config: EncoderConfig, timeout: Duration) -> Verdict {
    let started = Instant::now();
    let measurement = Measurement {
        config: Some(config),
        ..Measurement::default()
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // CREATE_NO_WINDOW: no console window for the child.
        command.creation_flags(0x0800_0000);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return Verdict {
                measurement,
                failures: vec![Failure::Encoder(format!(
                    "the self-test's process did not start: {error}"
                ))],
            };
        }
    };
    let stdout = Drain::start(child.stdout.take());
    let stderr = Drain::start(child.stderr.take());
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let stdout = stdout.take(DRAIN_PATIENCE);
    let stderr = stderr.take(DRAIN_PATIENCE);
    let total_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let measurement = Measurement {
        total_ms,
        ..measurement
    };
    let Some(status) = status else {
        tracing::warn!(last = %last_lines(&format!("{stdout}\n{stderr}")), "voice: a hardware encoder self-test was stuck; its process was killed");
        return Verdict {
            measurement,
            failures: vec![Failure::Timeout {
                after_ms: u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
            }],
        };
    };
    if status.success()
        && let Some(verdict) = parse(&stdout, config)
    {
        return verdict;
    }
    let last = last_lines(&format!("{stdout}\n{stderr}"));
    tracing::warn!(%status, %last, "voice: a hardware encoder self-test crashed its process");
    Verdict {
        measurement,
        failures: vec![Failure::Crashed {
            status: status.to_string(),
            last,
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: EncoderConfig = EncoderConfig {
        width: 1920,
        height: 1080,
        fps: 60,
        bitrate_bps: 6_000_000,
    };

    #[test]
    fn arguments_round_trip() {
        let spec = EncoderSpec {
            luid: Some(0x0000_0001_0000_a1b2),
            name: "NVIDIA H.264 Encoder MFT".to_owned(),
            hardware: true,
        };
        let args = child_args(&spec, CONFIG);
        assert_eq!(args[0], CHILD_FLAG);
        assert_eq!(parse_child_args(&args), Some((spec.clone(), CONFIG)));
        // A name in several arguments (a shell that split it) is joined back.
        let mut split = args[..6].to_vec();
        split.extend(["NVIDIA", "H.264", "Encoder", "MFT"].map(str::to_owned));
        assert_eq!(parse_child_args(&split), Some((spec, CONFIG)));
        let any = EncoderSpec {
            luid: None,
            name: "x".to_owned(),
            hardware: true,
        };
        assert_eq!(parse_child_args(&child_args(&any, CONFIG)).unwrap().0, any);
        assert_eq!(parse_child_args(&args[..6]), None, "no name");
        assert_eq!(parse_child_args(&["--debug-info".to_owned()]), None);
        let mut bad = args.clone();
        bad[2] = "wide".to_owned();
        assert_eq!(parse_child_args(&bad), None);
    }

    #[test]
    fn a_verdict_round_trips_through_the_childs_output() {
        let verdict = Verdict {
            measurement: Measurement {
                config: Some(CONFIG),
                open_ms: Some(120),
                first_output_ms: Some(31),
                fps: Some(212.5),
                bitrate_a: Some(5_990_000),
                bitrate_b: Some(2_700_000),
                psnr_db: Some(33.25),
                keyframe_ms: None,
                frames_in: 120,
                units_out: 118,
                encoder: "asynchronous, D3D11 input".to_owned(),
                total_ms: 4321,
                stream: None,
            },
            failures: vec![
                Failure::Bitrate {
                    phase: "half frame rate",
                    produced: 2_700_000,
                    target: 6_000_000,
                },
                Failure::KeyframeLatency { ms: u64::MAX },
            ],
        };
        let text = format!("flaxative-mf step: input (frame 3)\n{}", render(&verdict));
        let back = parse(&text, CONFIG).expect("ended");
        assert_eq!(back.measurement, verdict.measurement);
        assert_eq!(
            back.failures
                .iter()
                .map(|f| (f.check().to_owned(), f.to_string()))
                .collect::<Vec<_>>(),
            verdict
                .failures
                .iter()
                .map(|f| (f.check().to_owned(), f.to_string()))
                .collect::<Vec<_>>()
        );
        // A passed verdict stays passed; output cut short is no verdict.
        let passed = Verdict {
            measurement: verdict.measurement.clone(),
            failures: Vec::new(),
        };
        assert!(parse(&render(&passed), CONFIG).unwrap().passed());
        let cut = render(&passed).replace("fluxer-selftest: end=\n", "");
        assert_eq!(parse(&cut, CONFIG), None);
    }

    #[cfg(unix)]
    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    /// A child that dies (as on the Windows CI runner: exit code 255 and no verdict) is a
    /// "crashed" verdict with its last lines; the parent goes on.
    #[cfg(unix)]
    #[test]
    fn a_child_that_dies_is_a_crash_with_its_last_lines() {
        let verdict = run_child(
            shell(
                "echo 'flaxative-mf step: input (frame 14)'; \
                 echo 'flaxative-mf: unhandled exception 0xc0000005 at 0x7ff612' >&2; exit 255",
            ),
            CONFIG,
            Duration::from_secs(30),
        );
        assert!(!verdict.passed());
        assert_eq!(verdict.failures[0].check(), "crashed");
        let text = verdict.failures[0].to_string();
        assert!(text.contains("255"), "{text}");
        assert!(
            text.contains("flaxative-mf step: input (frame 14)"),
            "{text}"
        );
        assert!(text.contains("0xc0000005"), "{text}");
    }

    #[cfg(unix)]
    #[test]
    fn a_stuck_child_is_killed_within_its_bound() {
        let started = Instant::now();
        // A grandchild that outlives the kill and holds the pipes, whatever the shell does.
        let verdict = run_child(
            shell("sleep 60 & sleep 60"),
            CONFIG,
            Duration::from_millis(300),
        );
        assert_eq!(verdict.failures[0].check(), "stuck");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[cfg(unix)]
    #[test]
    fn a_childs_verdict_is_taken() {
        let passed = Verdict {
            measurement: Measurement {
                config: Some(CONFIG),
                open_ms: Some(5),
                ..Measurement::default()
            },
            failures: Vec::new(),
        };
        let script = format!("printf '%s' '{}'", render(&passed));
        let verdict = run_child(shell(&script), CONFIG, Duration::from_secs(30));
        assert!(verdict.passed(), "{verdict:?}");
        assert_eq!(verdict.measurement.open_ms, Some(5));
        // Exit 0 without a verdict is a crash too (the child cut short).
        let verdict = run_child(shell("true"), CONFIG, Duration::from_secs(30));
        assert_eq!(verdict.failures[0].check(), "crashed");
        // A program that does not exist.
        let verdict = run_child(
            Command::new("/nonexistent/flaxative"),
            CONFIG,
            Duration::from_secs(30),
        );
        assert_eq!(verdict.failures[0].check(), "encoder-error");
    }
}
