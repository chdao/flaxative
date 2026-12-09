//! The `test` step of `ci`: the workspace's test binaries, several at a time.
//!
//! `cargo test --workspace` runs its test binaries one after another, so the step took as
//! long as all of them together (43 minutes on the Linux runner, run 416), while most of
//! them wait on a few cores. Here the binaries are built first, exactly as `cargo test`
//! builds them (`cargo test --workspace --no-run`, whose JSON messages name every test
//! executable), then run [`JOBS_ENV`] at a time, in the environment `cargo test` gives them
//! (working directory = the package's directory, `CARGO_MANIFEST_DIR`, `CARGO_PKG_*`, the
//! build's library directories on the library search path). Each binary's output goes to its
//! own log file and is printed in one piece when it finishes, so the libtest output reads as
//! it did under `cargo test` (`---- name stdout ----`, `panicked at`, `failures:`, `test
//! result: FAILED`), which is what the Windows job's log filter looks for. The doctests then
//! run as before, with `cargo test --workspace --doc`.
//!
//! As with `--no-fail-fast`, every binary runs even when one fails; the step fails at the
//! end, after a summary that names each failed binary with the `cargo test` command that
//! reruns it (`error: test failed, to rerun pass `-p <package> --test <name>``, cargo's own
//! wording). It also prints each binary's wall time and the slowest binaries, and records
//! the times in the target directory so that the next run starts the slowest ones first.
//!
//! Binaries in [`SERIAL`] run afterwards, one at a time and alone: tests that measure time
//! in real time or need the machine to themselves.
//!
//! A binary that failed is run once more, alone, after the others, with only the tests that
//! failed (`<names> --exact`; the whole binary when it crashed or named none): the log says
//! `FAILED (...), retrying once`, then `passed on retry` or `FAILED again on retry`, and the
//! step ends with the list of everything that needed a retry. A test that passed on retry does
//! not fail the step (`FLUXER_TEST_RETRY=0` turns the second run off). The doctests are retried
//! the same way, as one command.
//!
//! Quarantined tests ([`crate::quarantine`], `tools/ci/quarantine.toml`) are left out of every
//! binary (`--skip <test> --exact`) and run on their own after the others, outside the verdict.
//!
//! Turning it off: `FLUXER_TEST_SCHEDULER=0` runs `cargo test --workspace --no-fail-fast` as
//! before; `FLUXER_TEST_JOBS=1` keeps the scheduler (times, summary) but runs one binary at a
//! time.
//!
//! `FLUXER_RENDERER_TESTS=0` ([`RENDERER_ENV`]) leaves the renderer tests out: the integration
//! test binaries of [`RENDERER_PACKAGE`] are neither built nor run (the Windows job of every
//! push but the nightly one, `.forgejo/workflows/ci.yaml`). Unset, everything runs.

use std::collections::{BTreeMap, HashMap};
use std::env;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail, ensure};

/// How many test binaries run at once. Unset: half the logical cores, at most
/// [`DEFAULT_JOBS_CAP`]: each binary runs its own tests on every core already, and the
/// runners are small virtual machines where a test that measures time in real time is the
/// first thing to suffer from an overloaded machine.
pub const JOBS_ENV: &str = "FLUXER_TEST_JOBS";
/// `0` turns the scheduler off: `cargo test --workspace --no-fail-fast`, as before.
pub const SCHEDULER_ENV: &str = "FLUXER_TEST_SCHEDULER";
/// A binary that runs longer than this many minutes is killed, with every process it started,
/// and counted as failed (a hang); default [`DEFAULT_BINARY_TIMEOUT`].
pub const TIMEOUT_ENV: &str = "FLUXER_TEST_BINARY_TIMEOUT_MINUTES";
/// The whole step's limit in minutes, counted from the first binary's start (the build is not
/// in it): binaries still running then are killed and counted as failed, those not started yet
/// are not run (failed too), and neither retries, quarantined tests nor doctests start
/// afterwards. Default [`DEFAULT_STEP_TIMEOUT`]; `0` means no limit.
pub const STEP_TIMEOUT_ENV: &str = "FLUXER_TEST_STEP_TIMEOUT_MINUTES";
/// `0` turns off the second run of a failed binary (its first failure then fails the step).
pub const RETRY_ENV: &str = "FLUXER_TEST_RETRY";
/// `0` leaves out the renderer tests ([`RENDERER_PACKAGE`]'s integration test binaries);
/// unset or anything else, every test binary is built and run.
pub const RENDERER_ENV: &str = "FLUXER_RENDERER_TESTS";
/// The package whose integration tests are the renderer tests: its headless suites lay views
/// out with iced's renderers, and some draw with wgpu (on the Windows runner through Mesa's
/// `opengl32.dll`, #93). They are 195 of the workspace's ~690 test binaries, and on the
/// Windows runner building and running them took the job from 15-30 to 75-79 minutes (runs
/// 607 and 608).
pub const RENDERER_PACKAGE: &str = "flaxative-ui";
const DEFAULT_JOBS_CAP: usize = 4;
/// The slowest binary took 7 minutes (Linux, 4 at a time; run 546) and 2 on Windows: 20 leaves
/// room and still reports a hang well inside the jobs' own time limits (it was 40 until a
/// nightly's Windows job hung for hours, run 661).
const DEFAULT_BINARY_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const DEFAULT_STEP_TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// How long a killed binary may take to end before the step stops waiting for it (it is then
/// left behind, and named so in its failure).
const KILL_GRACE: Duration = Duration::from_secs(30);
/// The file in [`LOG_DIR`] that names the binaries running now, each with its start time:
/// rewritten whenever one starts or ends, so that a step that never ends (a job cancelled by
/// the runner, whose log is gone) leaves the culprit on disk.
pub const RUNNING_FILE: &str = "running.txt";
/// The file in the target directory that keeps the last run's time of each binary in `step`:
/// one per step, since a binary's time in the pass of the `#[ignore]`d tests says nothing of
/// its time in the test step. With one file for both, the screenshot step, which runs after
/// the test step, recorded about 0.1 s for nearly every binary, and the next test step started
/// its slowest binaries (`webp_decode_bounds`, the acceptance tests) last instead of first.
pub fn times_file(step: &str) -> String {
    format!("xtask-test-times.{step}.tsv")
}
/// Each binary's output, kept after the run, in the target directory.
const LOG_DIR: &str = "xtask-test-logs";
/// How many of the slowest binaries the end-of-step table lists.
const SLOWEST_SHOWN: usize = 20;

/// Test binaries (`<package>/<target name>`) that run after the others, one at a time and with
/// no other test binary beside them.
///
/// None of the workspace's test binaries shares a port, a fixed file, a session bus name or a
/// display with another: the D-Bus tests run their own `dbus-daemon`, the servers bind port 0,
/// the scratch files are per test (`tempfile`, process ids), the screenshot tests (the only
/// ones that use a GPU) are `#[ignore]`d and run in their own step. Serial are the binaries
/// that run cargo themselves on the shared target directory:
///
/// - `xtask/ci_smoke` runs `cargo run -p xtask`, which relinks `target/debug/xtask` when its
///   features differ from the workspace build's (see ci.yaml's Windows job), while
///   `parity`, `gen_theme` and `promote_stable` start that very executable;
/// - `xtask/package` (with `FLUXER_PACKAGE_TESTS=1`) runs a whole release build.
///
/// and the binaries with tests that bound a real-time delay in milliseconds, which another
/// binary using the same cores breaks (first seen on the 4-core Windows runner):
///
/// - `flaxative-video/bus`: a bus read or write never blocks for 5 ms;
/// - `flaxative-status-api/server`: a push reaches every client within 100 ms;
/// - `flaxative-media-playback/player`: dropping a player joins its threads within 200 ms;
/// - `flaxative/voice_acceptance`: a speaking change is pushed within 250 ms.
pub const SERIAL: &[&str] = &[
    "xtask/ci_smoke",
    "xtask/package",
    "flaxative-video/bus",
    "flaxative-status-api/server",
    "flaxative-media-playback/player",
    "flaxative/voice_acceptance",
];

/// The binaries the pass of the `#[ignore]`d tests (the screenshot step) runs after the others,
/// one at a time and alone, besides [`SERIAL`]: those whose ignored tests draw with wgpu on
/// lavapipe, which takes every core (`screenshots`, `video_widget`, `client_view`,
/// `flag_banners`), and those whose ignored tests time something (`inline_flow`,
/// `preset_art`, `overlay_spike`, `captcha`, `camera_formats`). Every other binary's ignored
/// tests skip themselves unless a variable asks for them, so those run [`JOBS_ENV`] at a time: run one
/// at a time, the 670 or so binaries that run no test at all took about 75 s of the step.
/// `ignored_drawing_and_measuring_tests_run_alone` fails for a test binary missing here.
pub const IGNORED_ALONE: &[&str] = &[
    "flaxative-ui/screenshots",
    "flaxative-ui/video_widget",
    "flaxative-ui/client_view",
    "flaxative-ui/flag_banners",
    "flaxative-ui/preset_art",
    "flaxative-ui/inline_flow",
    "flaxative-ui/overlay_spike",
    "fluxer-api/captcha",
    "flaxative-video/camera_formats",
];

/// Each local package's manifest path → (name, version), from `cargo metadata`.
pub type Packages = HashMap<PathBuf, (String, String)>;

/// One test executable, as `cargo test --no-run` built it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestBinary {
    pub package: String,
    pub version: String,
    /// `lib`, `bin`, `test`, `bench` or `example`.
    pub kind: String,
    pub name: String,
    pub executable: PathBuf,
    pub manifest_path: PathBuf,
}

impl TestBinary {
    /// `<package>/<target>`, the name used in [`SERIAL`] and the times file. The library's
    /// unit tests are `<package>/lib`.
    pub fn key(&self) -> String {
        if self.kind == "lib" {
            format!("{}/lib", self.package)
        } else {
            format!("{}/{}", self.package, self.name)
        }
    }

    /// What to pass to `cargo test` to run this binary alone.
    pub fn rerun_args(&self) -> String {
        match self.kind.as_str() {
            "lib" => format!("-p {} --lib", self.package),
            kind => format!("-p {} --{kind} {}", self.package, self.name),
        }
    }
}

/// The test binaries of `cargo test --message-format=json --no-run` output (`stdout`):
/// every `compiler-artifact` of the test profile with an executable. `packages` maps each
/// manifest path to the package's name and version (`cargo metadata`).
pub fn parse_artifacts(
    stdout: &str,
    packages: &Packages,
) -> Result<(Vec<TestBinary>, Vec<PathBuf>)> {
    let mut binaries = Vec::new();
    let mut native_dirs = Vec::new();
    for line in stdout.lines().filter(|line| line.starts_with('{')) {
        let message: serde_json::Value =
            serde_json::from_str(line).with_context(|| format!("parse cargo message {line}"))?;
        match message["reason"].as_str() {
            Some("compiler-artifact") => {
                if message["profile"]["test"] != true {
                    continue;
                }
                let Some(executable) = message["executable"].as_str() else {
                    continue;
                };
                let manifest_path = PathBuf::from(
                    message["manifest_path"]
                        .as_str()
                        .context("compiler-artifact without manifest_path")?,
                );
                let (package, version) = packages
                    .get(&manifest_path)
                    .cloned()
                    .with_context(|| format!("no package for {}", manifest_path.display()))?;
                let kinds: Vec<&str> = message["target"]["kind"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|kind| kind.as_str())
                    .collect();
                // A library is `lib`, `rlib`, `cdylib`, …; cargo test selects it with `--lib`.
                let kind = match kinds.first() {
                    Some(&("bin" | "test" | "bench" | "example")) => kinds[0].to_owned(),
                    _ => "lib".to_owned(),
                };
                binaries.push(TestBinary {
                    package,
                    version,
                    kind,
                    name: message["target"]["name"]
                        .as_str()
                        .context("compiler-artifact without a target name")?
                        .to_owned(),
                    executable: PathBuf::from(executable),
                    manifest_path,
                });
            }
            Some("build-script-executed") => {
                // `cargo:rustc-link-search` of build scripts, which cargo also puts on the
                // library search path of the tests it runs (those inside the target dir).
                for path in message["linked_paths"].as_array().into_iter().flatten() {
                    let Some(path) = path.as_str() else { continue };
                    let dir = path.split_once('=').map_or(path, |(_, dir)| dir);
                    native_dirs.push(PathBuf::from(dir));
                }
            }
            _ => {}
        }
    }
    binaries.sort_by_key(TestBinary::key);
    binaries.dedup_by(|a, b| a.executable == b.executable);
    Ok((binaries, native_dirs))
}

/// The number of binaries to run at once: [`JOBS_ENV`] if set to a positive number, else half
/// of `cores`, between 1 and [`DEFAULT_JOBS_CAP`].
pub fn jobs(setting: Option<&str>, cores: usize) -> Result<usize> {
    match setting.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => {
            let jobs: usize = value
                .parse()
                .with_context(|| format!("{JOBS_ENV}={value} is not a number"))?;
            ensure!(jobs > 0, "{JOBS_ENV} must be at least 1");
            Ok(jobs)
        }
        None => Ok((cores / 2).clamp(1, DEFAULT_JOBS_CAP)),
    }
}

/// The order binaries start in: the slowest of the last run first (so the longest one does not
/// start last and run alone at the end), unknown ones (new binaries) before known fast ones,
/// then by name.
pub fn order(binaries: &mut [TestBinary], last: &HashMap<String, f64>) {
    binaries.sort_by(|a, b| {
        let time = |binary: &TestBinary| last.get(&binary.key()).copied().unwrap_or(f64::MAX);
        time(b)
            .total_cmp(&time(a))
            .then_with(|| a.key().cmp(&b.key()))
    });
}

/// `key<TAB>seconds` lines.
pub fn parse_times(text: &str) -> HashMap<String, f64> {
    text.lines()
        .filter_map(|line| {
            let (key, seconds) = line.split_once('\t')?;
            Some((key.to_owned(), seconds.trim().parse().ok()?))
        })
        .collect()
}

/// The outcome of one binary.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub binary: TestBinary,
    pub elapsed: Duration,
    /// `None`: passed. Otherwise why not.
    pub failure: Option<String>,
    /// The exit code (`None`: killed by a signal, never started, or killed for hanging).
    pub code: Option<i32>,
    /// Its output (stdout and stderr), kept in the log directory.
    pub log: PathBuf,
}

/// libtest's exit code when the harness ran and tests failed (a panic in a test, not a crash
/// of the process).
const LIBTEST_FAILED: i32 = 101;

/// The tests libtest names as failed in `output`: its `test <name> ... FAILED` lines.
pub fn failed_tests(output: &str) -> Vec<String> {
    let mut names: Vec<String> = output
        .lines()
        .filter_map(|line| line.strip_prefix("test ")?.strip_suffix(" ... FAILED"))
        .map(str::to_owned)
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The harness arguments of a second run of a failed binary: only its failed tests
/// (`<names> --exact`) when libtest ran and named them, else the whole binary again (a crash,
/// a signal, or nothing named), with `base` (the pass's own arguments and skips).
pub fn retry_args(base: &[String], code: Option<i32>, failed: &[String]) -> Vec<String> {
    if code != Some(LIBTEST_FAILED) || failed.is_empty() {
        return base.to_vec();
    }
    // The skips are not needed with exact names, and a harness flag (`--ignored`) stays.
    let mut args: Vec<String> = Vec::new();
    let mut base = base.iter();
    while let Some(arg) = base.next() {
        match arg.as_str() {
            "--skip" => {
                base.next();
            }
            "--exact" => {}
            _ => args.push(arg.clone()),
        }
    }
    args.extend(failed.iter().cloned());
    args.push("--exact".to_owned());
    args
}

/// What needed a second run in one step, for the list at the end of the step.
#[derive(Clone, Debug, Default)]
pub struct Retries {
    /// `(what, passed the second time)`.
    pub runs: Vec<(String, bool)>,
}

impl Retries {
    /// Prints and keeps the start of a second run of `what`.
    pub fn retrying(what: &str, why: &str) {
        eprintln!("==> {what}: FAILED ({why}), retrying once");
    }

    /// Prints and keeps how the second run of `what` ended.
    pub fn finished(&mut self, what: &str, passed: bool) {
        if passed {
            eprintln!("==> {what}: passed on retry (flaky: it failed the first time)");
        } else {
            eprintln!("==> {what}: FAILED again on retry");
        }
        self.runs.push((what.to_owned(), passed));
    }

    /// The end-of-step list of everything that needed a retry; empty when nothing did.
    pub fn summary(&self, step: &str) -> String {
        let mut out = String::new();
        if self.runs.is_empty() {
            return out;
        }
        let _ = writeln!(
            out,
            "==> {step}: {} needed a retry:",
            plural(self.runs.len(), "test run", "test runs")
        );
        for (what, passed) in &self.runs {
            let _ = writeln!(
                out,
                "    {}  {what}",
                if *passed {
                    "passed on retry"
                } else {
                    "FAILED again   "
                }
            );
        }
        for (what, _) in self.runs.iter().filter(|(_, passed)| *passed) {
            let _ = writeln!(
                out,
                "warning: flaky test, failed once and passed on retry: `{what}`"
            );
        }
        out
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The end-of-step report: the slowest binaries, then the failed ones with their rerun
/// commands (cargo's wording, so the Windows job's `^error:` filter finds them).
pub fn summary(outcomes: &[Outcome], wall: Duration, jobs: usize) -> String {
    let mut out = String::new();
    let total: Duration = outcomes.iter().map(|outcome| outcome.elapsed).sum();
    let _ = writeln!(
        out,
        "==> test binaries: {} run, {} failed; wall {:.1}s for {:.1}s of binary time ({jobs} at a time)",
        outcomes.len(),
        outcomes.iter().filter(|o| o.failure.is_some()).count(),
        wall.as_secs_f64(),
        total.as_secs_f64(),
    );
    let mut slowest: Vec<&Outcome> = outcomes.iter().collect();
    slowest.sort_by_key(|outcome| std::cmp::Reverse(outcome.elapsed));
    let _ = writeln!(out, "==> slowest test binaries:");
    for outcome in slowest.iter().take(SLOWEST_SHOWN) {
        let _ = writeln!(
            out,
            "    {:>8.1}s  {}{}",
            outcome.elapsed.as_secs_f64(),
            outcome.binary.key(),
            if outcome.failure.is_some() {
                "  (FAILED)"
            } else {
                ""
            }
        );
    }
    for outcome in outcomes.iter().filter(|o| o.failure.is_some()) {
        let _ = writeln!(
            out,
            "error: test failed, to rerun pass `{}` ({})",
            outcome.binary.rerun_args(),
            outcome.failure.as_deref().unwrap_or_default()
        );
    }
    out
}

/// What the step needs from `main.rs`: a `cargo` command with the step's environment
/// (notifications off, cameras forbidden, FFmpeg) and the extra variables of test processes.
pub struct Setup<'a> {
    pub cargo: &'a dyn Fn() -> Command,
    /// Applied to every test process (and to the doctest `cargo test`).
    pub test_env: &'a [(&'a str, &'a str)],
    /// Removed from every test process.
    pub test_env_remove: &'a [&'a str],
    /// The step's name, in the end-of-step list of retries.
    pub step: &'a str,
    /// Harness arguments of every binary and of the doctests (`--ignored` for the pass of the
    /// `#[ignore]`d tests).
    pub harness_args: &'a [&'a str],
    /// `Some(n)`: `n` binaries at a time whatever [`JOBS_ENV`] says.
    pub jobs: Option<usize>,
    /// The binaries that run after the others, one at a time and alone ([`SERIAL`], and for
    /// the `#[ignore]`d tests also [`IGNORED_ALONE`]).
    pub alone: &'a [&'a [&'a str]],
    /// The quarantine list: these tests are left out of every binary (`--skip`).
    pub quarantine: &'a [crate::quarantine::Entry],
    /// Of those, the ones this pass runs on their own afterwards, outside the verdict.
    pub run_quarantined: &'a dyn Fn(&crate::quarantine::Entry) -> bool,
}

/// The `test` step (and, with `--ignored`, the screenshot step).
pub fn run(setup: &Setup<'_>) -> Result<()> {
    let harness: Vec<String> = setup
        .harness_args
        .iter()
        .map(|&arg| arg.to_owned())
        .collect();
    if env::var(SCHEDULER_ENV).is_ok_and(|value| value.trim() == "0") {
        eprintln!(
            "    {SCHEDULER_ENV}=0: `cargo test --workspace --no-fail-fast`, one binary at a time (no retries, no quarantine)"
        );
        let mut cmd = (setup.cargo)();
        cmd.args(["test", "--workspace", "--no-fail-fast"]);
        if !renderer_tests() {
            eprintln!(
                "    {RENDERER_ENV}=0: all of {RENDERER_PACKAGE} left out (`--exclude {RENDERER_PACKAGE}`)"
            );
            cmd.args(["--exclude", RENDERER_PACKAGE]);
        }
        if !harness.is_empty() {
            cmd.arg("--").args(&harness);
        }
        apply_env(&mut cmd, setup);
        return status(cmd);
    }

    let cores = thread::available_parallelism().map_or(1, usize::from);
    let jobs = match setup.jobs {
        Some(jobs) => jobs,
        None => jobs(env::var(JOBS_ENV).ok().as_deref(), cores)?,
    };
    eprintln!(
        "    {cores} logical cores; {jobs} test binaries at a time ({JOBS_ENV}={})",
        env::var(JOBS_ENV).unwrap_or_else(|_| "unset".into())
    );

    let (target_dir, packages) = metadata(setup)?;
    let built = Instant::now();
    let (mut binaries, native_dirs) = build(setup, &packages)?;
    eprintln!(
        "    built {} test binaries in {:.1}s",
        binaries.len(),
        built.elapsed().as_secs_f64()
    );
    ensure!(
        !binaries.is_empty(),
        "`cargo test --no-run` built no test binary"
    );

    let times_path = target_dir.join(times_file(setup.step));
    let last = fs::read_to_string(&times_path)
        .map(|text| parse_times(&text))
        .unwrap_or_default();
    order(&mut binaries, &last);
    let all = binaries.clone();
    let job = |binary: TestBinary| {
        let mut args = harness.clone();
        args.extend(crate::quarantine::skip_args(
            setup.quarantine,
            &binary.key(),
        ));
        Job {
            binary,
            args,
            tag: "",
        }
    };
    let (serial, parallel): (Vec<Job>, Vec<Job>) = binaries.into_iter().map(job).partition(|job| {
        let key = job.binary.key();
        setup.alone.iter().any(|list| list.contains(&key.as_str()))
    });
    for entry in setup.quarantine {
        if all.iter().any(|binary| binary.key() == entry.binary) {
            eprintln!(
                "    quarantined, left out here and run on its own afterwards: {}",
                entry.label()
            );
        }
    }

    let log_dir = target_dir.join(LOG_DIR);
    let _ = fs::remove_dir_all(&log_dir);
    fs::create_dir_all(&log_dir).with_context(|| format!("create {}", log_dir.display()))?;
    let library_path = library_path(&target_dir, &native_dirs, &(setup.cargo)());
    let timeout = minutes_setting(TIMEOUT_ENV).map_or(DEFAULT_BINARY_TIMEOUT, |minutes| {
        Duration::from_secs(minutes.max(1) * 60)
    });
    let step_limit = match minutes_setting(STEP_TIMEOUT_ENV) {
        Some(0) => None,
        Some(minutes) => Some(Duration::from_secs(minutes * 60)),
        None => Some(DEFAULT_STEP_TIMEOUT),
    };
    eprintln!(
        "    a binary is killed after {} ({TIMEOUT_ENV}); the step's limit: {} ({STEP_TIMEOUT_ENV}); what runs is in {}",
        duration_words(timeout),
        step_limit.map_or_else(|| "none".to_owned(), duration_words),
        log_dir.join(RUNNING_FILE).display()
    );
    let started = Instant::now();
    let runner = Runner {
        setup,
        log_dir: &log_dir,
        library_path: &library_path,
        timeout,
        step_limit: step_limit.map(|limit| (started + limit, limit)),
        running_file: log_dir.join(RUNNING_FILE),
    };

    let base_args: HashMap<String, Vec<String>> = parallel
        .iter()
        .chain(&serial)
        .map(|job| (job.binary.key(), job.args.clone()))
        .collect();
    let mut outcomes = runner.run_pool(parallel, jobs)?;
    if !serial.is_empty() {
        eprintln!("==> test binaries run alone: {}", serial.len());
        outcomes.extend(runner.run_pool(serial, 1)?);
    }
    // A binary that failed is run once more, alone, with only the tests that failed (all of
    // it after a crash): a test that only fails while other binaries share the machine (a
    // real-time measurement, an ordering that the load exposes) passes then, and is listed as
    // flaky at the end of the step instead of failing it.
    let mut retries = Retries::default();
    if env::var(RETRY_ENV).map_or(true, |value| value.trim() != "0") {
        let failed: Vec<usize> = outcomes
            .iter()
            .enumerate()
            // Not one that could not start, nor one killed for hanging: that would wait
            // out the whole time limit a second time.
            .filter(|(_, outcome)| {
                outcome.elapsed > Duration::ZERO
                    && outcome
                        .failure
                        .as_deref()
                        .is_some_and(|failure| !failure.starts_with("killed after"))
            })
            .map(|(index, _)| index)
            .collect();
        for index in failed {
            let first = &outcomes[index];
            let key = first.binary.key();
            let output = fs::read_to_string(&first.log).unwrap_or_default();
            let names = failed_tests(&output);
            let args = retry_args(
                base_args.get(&key).map_or(&[][..], Vec::as_slice),
                first.code,
                &names,
            );
            let whole = args == base_args.get(&key).cloned().unwrap_or_default();
            let what = if whole {
                format!("{key} (the whole binary)")
            } else {
                names
                    .iter()
                    .map(|name| format!("{key}::{name}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            Retries::retrying(&what, first.failure.as_deref().unwrap_or_default());
            let again = runner.run_pool(
                vec![Job {
                    binary: first.binary.clone(),
                    args,
                    tag: "retry",
                }],
                1,
            )?;
            let passed = again.first().is_some_and(|again| again.failure.is_none());
            retries.finished(&what, passed);
            if passed {
                outcomes[index].failure = None;
            }
        }
    }
    let wall = started.elapsed();

    // The quarantined tests this pass has, each on its own (alone: they are the flaky ones),
    // after the verdict's binaries; their results go to the report at the end of `ci`.
    let quarantined: Vec<(&crate::quarantine::Entry, &TestBinary)> = setup
        .quarantine
        .iter()
        .filter(|entry| (setup.run_quarantined)(entry))
        .filter_map(|entry| Some((entry, all.iter().find(|b| b.key() == entry.binary)?)))
        .collect();
    if !quarantined.is_empty() {
        eprintln!(
            "==> quarantined tests, run on their own (non-blocking): {}",
            quarantined.len()
        );
    }
    for (entry, binary) in quarantined {
        let mut args = harness.clone();
        args.extend([entry.test.clone(), "--exact".to_owned()]);
        let ran = runner.run_pool(
            vec![Job {
                binary: binary.clone(),
                args,
                tag: "quarantine",
            }],
            1,
        )?;
        let verdict = ran.first().map_or_else(
            || crate::quarantine::Verdict::NotRun("its binary did not run".to_owned()),
            |outcome| {
                let output = fs::read_to_string(&outcome.log).unwrap_or_default();
                crate::quarantine::verdict_of(&output, outcome.failure.is_none())
            },
        );
        crate::quarantine::record(entry, verdict);
    }

    let mut times: BTreeMap<String, f64> = last.into_iter().collect();
    for outcome in &outcomes {
        times.insert(outcome.binary.key(), outcome.elapsed.as_secs_f64());
    }
    let text: String = times
        .iter()
        .map(|(key, seconds)| format!("{key}\t{seconds:.1}\n"))
        .collect();
    if let Err(error) = fs::write(&times_path, text) {
        eprintln!(
            "    could not record the times in {}: {error}",
            times_path.display()
        );
    }

    // The doctests, as `cargo test --workspace` ran them after the binaries, retried once.
    eprintln!("==> doctests");
    // Within what is left of the step's time, and listed in the running file meanwhile.
    let doctests = || {
        let mut doc = (setup.cargo)();
        doc.args(["test", "--workspace", "--doc", "--no-fail-fast"]);
        if !harness.is_empty() {
            doc.arg("--").args(&harness);
        }
        apply_env(&mut doc, setup);
        runner.run_bounded("doctests", doc)
    };
    let mut doc_result = doctests();
    if let Err(error) = &doc_result
        && env::var(RETRY_ENV).map_or(true, |value| value.trim() != "0")
    {
        Retries::retrying("the doctests", &format!("{error:#}"));
        doc_result = doctests();
        retries.finished("the doctests", doc_result.is_ok());
    }

    eprint!("{}", summary(&outcomes, wall, jobs));
    eprint!("{}", retries.summary(setup.step));
    let failed = outcomes.iter().filter(|o| o.failure.is_some()).count();
    if failed > 0 {
        bail!(
            "{failed} test binar{} failed (each one's output is above, and in {})",
            if failed == 1 { "y" } else { "ies" },
            log_dir.display()
        );
    }
    doc_result.context("doctests failed")
}

fn apply_env(cmd: &mut Command, setup: &Setup<'_>) {
    for (name, value) in setup.test_env {
        cmd.env(name, value);
    }
    for name in setup.test_env_remove {
        cmd.env_remove(name);
    }
}

fn status(mut cmd: Command) -> Result<()> {
    let display = format!("{cmd:?}");
    let status = cmd.status().with_context(|| format!("spawn {display}"))?;
    ensure!(status.success(), "{display} exited with {status}");
    Ok(())
}

/// The target directory, and each local package's manifest path → (name, version).
fn metadata(setup: &Setup<'_>) -> Result<(PathBuf, Packages)> {
    let output = (setup.cargo)()
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .output()
        .context("run `cargo metadata`")?;
    ensure!(
        output.status.success(),
        "`cargo metadata` failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).context("parse `cargo metadata` output")?;
    let target_dir = PathBuf::from(
        metadata["target_directory"]
            .as_str()
            .context("`cargo metadata` names no target directory")?,
    );
    let packages = metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|package| {
            Some((
                PathBuf::from(package["manifest_path"].as_str()?),
                (
                    package["name"].as_str()?.to_owned(),
                    package["version"].as_str()?.to_owned(),
                ),
            ))
        })
        .collect();
    Ok((target_dir, packages))
}

/// Whether the renderer tests run: unless [`RENDERER_ENV`] is `0`.
pub fn renderer_tests() -> bool {
    env::var(RENDERER_ENV).map_or(true, |value| value.trim() != "0")
}

/// The `cargo test --no-run` commands (arguments after `cargo`) that build the step's test
/// binaries. With the renderer tests, `cargo test --workspace`'s own selection. Without, the
/// same packages less [`RENDERER_PACKAGE`], then every library's unit tests, so that
/// [`RENDERER_PACKAGE`]'s still run (the second command finds the others built). Both keep
/// `--workspace`'s feature resolution: every unit they build is one the full build makes
/// with the same features, so neither rebuilds nor adds anything to the target dir, and a
/// run with the renderer tests finds all but its renderer binaries built (checked with
/// `cargo test --unit-graph` for Linux and Windows).
pub fn build_commands(renderer_tests: bool) -> Vec<Vec<&'static str>> {
    const BUILD: [&str; 3] = [
        "--workspace",
        "--no-run",
        "--message-format=json-render-diagnostics",
    ];
    let command = |extra: &[&'static str]| {
        let mut args = vec!["test"];
        args.extend(BUILD);
        args.extend(extra);
        args
    };
    if renderer_tests {
        vec![command(&[])]
    } else {
        vec![
            command(&["--exclude", RENDERER_PACKAGE]),
            command(&["--lib"]),
        ]
    }
}

/// Builds what `cargo test --workspace` builds ([`build_commands`]; diagnostics rendered on
/// stderr as usual) and returns the test binaries and the build scripts' library directories.
fn build(setup: &Setup<'_>, packages: &Packages) -> Result<(Vec<TestBinary>, Vec<PathBuf>)> {
    let renderer = renderer_tests();
    if !renderer {
        eprintln!(
            "    {RENDERER_ENV}=0: the renderer tests ({RENDERER_PACKAGE}'s integration test binaries) are neither built nor run"
        );
    }
    let mut stdout = String::new();
    for args in build_commands(renderer) {
        let mut cmd = (setup.cargo)();
        cmd.args(args).stdout(Stdio::piped());
        apply_env(&mut cmd, setup);
        let display = format!("{cmd:?}");
        let mut child = cmd.spawn().with_context(|| format!("spawn {display}"))?;
        child
            .stdout
            .take()
            .context("no stdout")?
            .read_to_string(&mut stdout)
            .context("read cargo's messages")?;
        let status = child.wait().context("wait for cargo")?;
        ensure!(status.success(), "{display} exited with {status}");
    }
    // The second command lists the first one's library test binaries again: parse_artifacts
    // keeps each executable once.
    parse_artifacts(&stdout, packages)
}

/// The library search path of the test processes, as cargo sets it: the deps directory, the
/// build scripts' library directories inside the target directory, then what was there.
fn library_path(target_dir: &Path, native_dirs: &[PathBuf], cargo: &Command) -> (String, OsString) {
    let name = if cfg!(windows) {
        "PATH"
    } else if cfg!(target_os = "macos") {
        "DYLD_FALLBACK_LIBRARY_PATH"
    } else {
        "LD_LIBRARY_PATH"
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    for dir in native_dirs {
        if dir.starts_with(target_dir) && !dirs.contains(dir) {
            dirs.push(dir.clone());
        }
    }
    dirs.push(target_dir.join("debug").join("deps"));
    dirs.push(target_dir.join("debug"));
    // Then the value `cargo_command` gives cargo (FFmpeg's directory in front of the
    // inherited path), or the inherited one.
    let given = cargo
        .get_envs()
        .find(|(key, _)| *key == std::ffi::OsStr::new(name))
        .and_then(|(_, value)| value.map(OsString::from));
    if let Some(current) = given.or_else(|| env::var_os(name)) {
        dirs.extend(env::split_paths(&current));
    }
    let joined = env::join_paths(dirs).unwrap_or_default();
    (name.to_owned(), joined)
}

struct Runner<'a> {
    setup: &'a Setup<'a>,
    log_dir: &'a Path,
    library_path: &'a (String, OsString),
    timeout: Duration,
    /// When the step must end ([`STEP_TIMEOUT_ENV`]), and its limit (for the messages).
    step_limit: Option<(Instant, Duration)>,
    /// [`RUNNING_FILE`].
    running_file: PathBuf,
}

/// One run of a binary: its harness arguments, and a tag that names its log (`retry`,
/// `quarantine`) apart from the first run's.
struct Job {
    binary: TestBinary,
    args: Vec<String>,
    tag: &'static str,
}

struct Running {
    binary: TestBinary,
    /// `<key>` or `<key> (<tag>)`.
    label: String,
    child: Child,
    log: PathBuf,
    started: Instant,
    started_at: SystemTime,
}

impl Runner<'_> {
    /// Runs `queue` (in order) `jobs` at a time; prints each binary's output when it ends.
    fn run_pool(&self, queue: Vec<Job>, jobs: usize) -> Result<Vec<Outcome>> {
        let mut queue = queue.into_iter();
        let mut running: Vec<Running> = Vec::new();
        let mut outcomes = Vec::new();
        loop {
            while running.len() < jobs {
                let Some(job) = queue.next() else { break };
                if let Some(why) = self.step_over() {
                    eprintln!("     not run {}: {why}", job.binary.key());
                    outcomes.push(Outcome {
                        binary: job.binary,
                        elapsed: Duration::ZERO,
                        failure: Some(format!("not run: {why}")),
                        code: None,
                        log: PathBuf::new(),
                    });
                    continue;
                }
                match self.spawn(&job) {
                    Ok(started) => {
                        eprintln!(
                            "     started {} (pid {})",
                            started.label,
                            started.child.id()
                        );
                        running.push(started);
                        self.write_running(&running);
                    }
                    Err(error) => {
                        eprintln!(
                            "     Running {} failed to start: {error:#}",
                            job.binary.key()
                        );
                        outcomes.push(Outcome {
                            binary: job.binary,
                            elapsed: Duration::ZERO,
                            failure: Some(format!("could not start: {error:#}")),
                            code: None,
                            log: PathBuf::new(),
                        });
                    }
                }
            }
            if running.is_empty() {
                self.write_running(&running);
                return Ok(outcomes);
            }
            let step_over = self.step_over();
            let mut index = 0;
            let mut finished_any = false;
            while index < running.len() {
                let entry = &mut running[index];
                let status = entry.child.try_wait().context("poll a test binary")?;
                let elapsed = entry.started.elapsed();
                // Why it is stopped, if it is still running and out of time.
                let limit = match (&status, &step_over) {
                    (Some(_), _) => None,
                    (None, _) if elapsed > self.timeout => Some(format!(
                        "killed after {}: hung? ({TIMEOUT_ENV})",
                        duration_words(self.timeout)
                    )),
                    (None, Some(why)) => {
                        Some(format!("killed after {}: {why}", duration_words(elapsed)))
                    }
                    (None, None) => None,
                };
                if status.is_none() && limit.is_none() {
                    index += 1;
                    continue;
                }
                let mut entry = running.swap_remove(index);
                let code = status.and_then(|status| status.code());
                let failure = match (status, limit) {
                    (Some(status), _) => failure_of(status),
                    (None, why) => {
                        let why = why.unwrap_or_default();
                        eprintln!("     stopping {}: {why}", entry.label);
                        Some(format!("{why}{}", stop(&mut entry.child)))
                    }
                };
                let outcome = Outcome {
                    binary: entry.binary,
                    elapsed: entry.started.elapsed(),
                    failure,
                    code,
                    log: entry.log,
                };
                report(&outcome);
                outcomes.push(outcome);
                finished_any = true;
                self.write_running(&running);
            }
            if !finished_any {
                thread::sleep(Duration::from_millis(50));
            }
        }
    }

    /// Why nothing more may start: the step's limit was reached.
    fn step_over(&self) -> Option<String> {
        let (deadline, limit) = self.step_limit?;
        (Instant::now() >= deadline).then(|| {
            format!(
                "the {} step's {} limit was reached ({STEP_TIMEOUT_ENV})",
                self.setup.step,
                duration_words(limit)
            )
        })
    }

    /// Rewrites [`RUNNING_FILE`] with `running`.
    fn write_running(&self, running: &[Running]) {
        let now = SystemTime::now();
        let lines: Vec<RunningLine> = running
            .iter()
            .map(|entry| RunningLine {
                label: entry.label.clone(),
                pid: entry.child.id(),
                started_at: entry.started_at,
                elapsed: entry.started.elapsed(),
            })
            .collect();
        self.write_running_lines(now, &lines);
    }

    fn write_running_lines(&self, now: SystemTime, lines: &[RunningLine]) {
        let text = running_text(self.setup.step, now, lines);
        if let Err(error) = fs::write(&self.running_file, text) {
            eprintln!(
                "    could not write {}: {error}",
                self.running_file.display()
            );
        }
    }

    /// Runs `cmd` (stdio inherited) to its end, or until the step's limit, when it is killed
    /// with every process it started; listed in [`RUNNING_FILE`] meanwhile as `what`.
    fn run_bounded(&self, what: &str, mut cmd: Command) -> Result<()> {
        let display = format!("{cmd:?}");
        if let Some(why) = self.step_over() {
            bail!("{what} not run: {why}");
        }
        let started = Instant::now();
        let mut child = cmd.spawn().with_context(|| format!("spawn {display}"))?;
        eprintln!("     started {what} (pid {})", child.id());
        self.write_running_lines(
            SystemTime::now(),
            &[RunningLine {
                label: what.to_owned(),
                pid: child.id(),
                started_at: SystemTime::now(),
                elapsed: Duration::ZERO,
            }],
        );
        let deadline = self.step_limit.map(|(deadline, _)| deadline);
        let status = wait_until(&mut child, deadline);
        self.write_running_lines(SystemTime::now(), &[]);
        match status? {
            Some(status) => {
                ensure!(status.success(), "{display} exited with {status}");
                Ok(())
            }
            None => {
                let why = self.step_over().unwrap_or_default();
                let left = stop(&mut child);
                bail!(
                    "{what} killed after {}: {why}{left}",
                    duration_words(started.elapsed())
                )
            }
        }
    }

    fn spawn(&self, job: &Job) -> Result<Running> {
        let binary = &job.binary;
        let tag = if job.tag.is_empty() {
            String::new()
        } else {
            format!(".{}", job.tag)
        };
        let log = self.log_dir.join(format!(
            "{}{tag}.log",
            binary.key().replace(['/', '\\'], "__")
        ));
        let file = File::create(&log).with_context(|| format!("create {}", log.display()))?;
        let package_dir = binary
            .manifest_path
            .parent()
            .context("a manifest path has a directory")?;
        let mut cmd = Command::new(&binary.executable);
        cmd.args(&job.args)
            .current_dir(package_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::from(file.try_clone().context("share the log file")?))
            .stderr(Stdio::from(file))
            // What cargo sets for the tests it runs.
            .env("CARGO_MANIFEST_DIR", package_dir)
            .env("CARGO_MANIFEST_PATH", &binary.manifest_path)
            .env("CARGO_PKG_NAME", &binary.package)
            .env("CARGO_PKG_VERSION", &binary.version)
            .env(&self.library_path.0, &self.library_path.1);
        if let Some(cargo) = env::var_os("CARGO") {
            cmd.env("CARGO", cargo);
        }
        // `cargo_command`'s variables (notifications off, cameras forbidden, FFmpeg).
        let template = (self.setup.cargo)();
        for (name, value) in template.get_envs() {
            if name == self.library_path.0.as_str() {
                continue;
            }
            match value {
                Some(value) => cmd.env(name, value),
                None => cmd.env_remove(name),
            };
        }
        apply_env(&mut cmd, self.setup);
        let child = cmd
            .spawn()
            .with_context(|| format!("spawn {}", binary.executable.display()))?;
        Ok(Running {
            binary: binary.clone(),
            label: if job.tag.is_empty() {
                binary.key()
            } else {
                format!("{} ({})", binary.key(), job.tag)
            },
            child,
            log,
            started: Instant::now(),
            started_at: SystemTime::now(),
        })
    }
}

/// A variable's whole number of minutes, when set to one.
fn minutes_setting(name: &str) -> Option<u64> {
    env::var(name).ok()?.trim().parse().ok()
}

/// `40 minutes`, `1 minute`, `12 seconds`: whole minutes from one minute on.
pub fn duration_words(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds >= 60 {
        plural(
            usize::try_from(seconds / 60).unwrap_or(usize::MAX),
            "minute",
            "minutes",
        )
    } else {
        plural(usize::try_from(seconds).unwrap_or(0), "second", "seconds")
    }
}

/// One line of [`RUNNING_FILE`].
#[derive(Clone, Debug)]
pub struct RunningLine {
    pub label: String,
    pub pid: u32,
    pub started_at: SystemTime,
    pub elapsed: Duration,
}

/// [`RUNNING_FILE`]'s text: when it was written, then one line per running binary.
pub fn running_text(step: &str, now: SystemTime, running: &[RunningLine]) -> String {
    let mut out = format!(
        "# {step} step, written {}: {}\n",
        utc(now),
        if running.is_empty() {
            "nothing running".to_owned()
        } else {
            format!("{} running", running.len())
        }
    );
    for line in running {
        let _ = writeln!(
            out,
            "{}\tpid {}\tstarted {}\t{:.0}s ago",
            line.label,
            line.pid,
            utc(line.started_at),
            line.elapsed.as_secs_f64()
        );
    }
    out
}

/// `2026-12-07 11:35:02 UTC`.
fn utc(at: SystemTime) -> String {
    let at = time::OffsetDateTime::from(at);
    format!(
        "{} {:02}:{:02}:{:02} UTC",
        at.date(),
        at.hour(),
        at.minute(),
        at.second()
    )
}

/// Waits for `child` until `deadline` (`None`: for as long as it runs): its status, or `None`
/// when the deadline came first.
fn wait_until(child: &mut Child, deadline: Option<Instant>) -> Result<Option<ExitStatus>> {
    loop {
        if let Some(status) = child.try_wait().context("poll a child process")? {
            return Ok(Some(status));
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Kills `child` and every process it started, then waits at most [`KILL_GRACE`] for it to
/// end: never forever, as a process that does not end (stuck in the kernel, or a Windows
/// process whose kill has not completed) would hold the whole step. Returns `""`, or a note
/// for the failure when it did not end.
pub fn stop(child: &mut Child) -> String {
    kill_tree(child);
    match wait_until(child, Some(Instant::now() + KILL_GRACE)) {
        Ok(Some(_)) => String::new(),
        Ok(None) => format!(
            "; still not ended {} after being killed, left behind (pid {})",
            duration_words(KILL_GRACE),
            child.id()
        ),
        Err(error) => format!("; could not wait for it after killing it: {error:#}"),
    }
}

/// Kills `child` and its descendants. A test that starts processes of its own (a server, a
/// second run of its own binary) must not leave them running when its binary is killed: on
/// Windows a process's children outlive it, and keep its files and DLLs in use.
fn kill_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        // Before the child itself: `/T` finds the descendants through their parent.
        let taskkill = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut taskkill) = taskkill
            && wait_until(&mut taskkill, Some(Instant::now() + KILL_GRACE))
                .ok()
                .flatten()
                .is_none()
        {
            let _ = taskkill.kill();
        }
    }
    #[cfg(target_os = "linux")]
    {
        let mut pids = descendants(child.id(), &linux_parents());
        if !pids.is_empty() {
            pids.push(child.id());
            let _ = Command::new("kill")
                .arg("-KILL")
                .arg("--")
                .args(pids.iter().map(u32::to_string))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
    let _ = child.kill();
}

/// Every process's parent, from `/proc/<pid>/stat`.
#[cfg(target_os = "linux")]
fn linux_parents() -> Vec<(u32, u32)> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| {
            let pid: u32 = entry.ok()?.file_name().to_str()?.parse().ok()?;
            let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            Some((pid, parent_in_stat(&stat)?))
        })
        .collect()
}

/// The parent pid in a `/proc/<pid>/stat` line: `pid (comm) state ppid ...`, where `comm` may
/// hold spaces and parentheses.
#[cfg(any(target_os = "linux", test))]
pub fn parent_in_stat(stat: &str) -> Option<u32> {
    let after = &stat[stat.rfind(')')? + 1..];
    after.split_whitespace().nth(1)?.parse().ok()
}

/// The descendants of `root` in `(pid, parent)` pairs, nearest first.
#[cfg(any(target_os = "linux", test))]
pub fn descendants(root: u32, parents: &[(u32, u32)]) -> Vec<u32> {
    let mut found = Vec::new();
    let mut next = vec![root];
    while let Some(parent) = next.pop() {
        for &(pid, _) in parents
            .iter()
            .filter(|(pid, of)| *of == parent && *pid != root)
        {
            if !found.contains(&pid) {
                found.push(pid);
                next.push(pid);
            }
        }
    }
    found
}

fn failure_of(status: ExitStatus) -> Option<String> {
    if status.success() {
        None
    } else {
        Some(format!("{status}"))
    }
}

/// Prints the binary's whole output, as `cargo test` shows it, framed by a header and a line
/// with its time.
fn report(outcome: &Outcome) {
    let binary = &outcome.binary;
    let log = &outcome.log;
    let mut text = String::new();
    let _ = writeln!(
        text,
        "     Running {} ({})",
        binary.key(),
        binary.executable.display()
    );
    match File::open(log) {
        Ok(file) => {
            for line in BufReader::new(file).split(b'\n') {
                let Ok(line) = line else { break };
                text.push_str(&String::from_utf8_lossy(&line));
                text.push('\n');
            }
        }
        Err(error) => {
            let _ = writeln!(text, "(no output: {} {error})", log.display());
        }
    }
    let _ = writeln!(
        text,
        "    finished {} in {:.1}s: {}",
        binary.key(),
        outcome.elapsed.as_secs_f64(),
        outcome
            .failure
            .as_deref()
            .map_or_else(|| "ok".to_owned(), |why| format!("FAILED ({why})"))
    );
    // One write, so nothing else lands in the middle.
    eprint!("{text}");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packages() -> Packages {
        HashMap::from([
            (
                PathBuf::from("/w/crates/flaxative-ui/Cargo.toml"),
                ("flaxative-ui".to_owned(), "0.1.0".to_owned()),
            ),
            (
                PathBuf::from("/w/xtask/Cargo.toml"),
                ("xtask".to_owned(), "0.1.0".to_owned()),
            ),
        ])
    }

    const MESSAGES: &str = r#"{"reason":"compiler-artifact","package_id":"path+file:///w/crates/flaxative-ui#0.1.0","manifest_path":"/w/crates/flaxative-ui/Cargo.toml","target":{"kind":["lib"],"crate_types":["lib"],"name":"flaxative_ui","test":true},"profile":{"test":true},"executable":"/t/debug/deps/flaxative_ui-1"}
{"reason":"compiler-artifact","package_id":"path+file:///w/crates/flaxative-ui#0.1.0","manifest_path":"/w/crates/flaxative-ui/Cargo.toml","target":{"kind":["lib"],"crate_types":["lib"],"name":"flaxative_ui","test":true},"profile":{"test":false},"executable":null}
{"reason":"compiler-artifact","package_id":"path+file:///w/crates/flaxative-ui#0.1.0","manifest_path":"/w/crates/flaxative-ui/Cargo.toml","target":{"kind":["test"],"crate_types":["bin"],"name":"calls","test":true},"profile":{"test":true},"executable":"/t/debug/deps/calls-2"}
{"reason":"compiler-artifact","package_id":"path+file:///w/xtask#0.1.0","manifest_path":"/w/xtask/Cargo.toml","target":{"kind":["bin"],"crate_types":["bin"],"name":"xtask","test":true},"profile":{"test":true},"executable":"/t/debug/deps/xtask-3"}
{"reason":"compiler-artifact","package_id":"path+file:///w/xtask#0.1.0","manifest_path":"/w/xtask/Cargo.toml","target":{"kind":["bin"],"crate_types":["bin"],"name":"xtask","test":true},"profile":{"test":false},"executable":"/t/debug/xtask"}
{"reason":"build-script-executed","package_id":"x","linked_libs":[],"linked_paths":["native=/t/debug/build/x/out/lib","/usr/lib"],"cfgs":[],"env":[],"out_dir":"/t/debug/build/x/out"}
{"reason":"build-finished","success":true}"#;

    #[test]
    fn test_binaries_are_the_test_profile_executables() {
        let (binaries, native) = parse_artifacts(MESSAGES, &packages()).expect("parse");
        let keys: Vec<String> = binaries.iter().map(TestBinary::key).collect();
        assert_eq!(
            keys,
            ["flaxative-ui/calls", "flaxative-ui/lib", "xtask/xtask"]
        );
        let rerun: Vec<String> = binaries.iter().map(TestBinary::rerun_args).collect();
        assert_eq!(
            rerun,
            [
                "-p flaxative-ui --test calls",
                "-p flaxative-ui --lib",
                "-p xtask --bin xtask"
            ]
        );
        assert_eq!(
            native,
            [
                PathBuf::from("/t/debug/build/x/out/lib"),
                PathBuf::from("/usr/lib")
            ]
        );
    }

    #[test]
    fn without_the_renderer_tests_their_package_keeps_only_its_unit_tests() {
        let full = build_commands(true);
        assert_eq!(
            full,
            [[
                "test",
                "--workspace",
                "--no-run",
                "--message-format=json-render-diagnostics"
            ]]
        );
        let without = build_commands(false);
        assert_eq!(without.len(), 2);
        // The same package selection and feature resolution as the full build.
        for args in &without {
            assert_eq!(args[..4], full[0][..]);
        }
        assert_eq!(without[0][4..], ["--exclude", RENDERER_PACKAGE]);
        assert_eq!(without[1][4..], ["--lib"]);
        // A library's unit tests listed by both commands are one binary.
        let twice = format!("{MESSAGES}\n{MESSAGES}");
        let (binaries, _) = parse_artifacts(&twice, &packages()).expect("parse");
        assert_eq!(binaries.len(), 3);
    }

    /// The Windows job runs the renderer tests for the pushes that start the release build
    /// (the nightly), and for those only: its `FLUXER_RENDERER_TESTS` holds the release job's
    /// own condition.
    #[test]
    fn the_windows_job_runs_the_renderer_tests_for_the_release_pushes() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.forgejo/workflows/ci.yaml");
        let ci = fs::read_to_string(&path).expect("read ci.yaml");
        let inside = |line: &str| -> String {
            let start = line.find("${{").expect("an expression") + 3;
            let end = line.rfind("}}").expect("an expression's end");
            line[start..end].trim().to_owned()
        };
        let release = ci
            .lines()
            .skip_while(|line| line.trim_end() != "  release:")
            .find(|line| line.trim_start().starts_with("if:"))
            .map(inside)
            .expect("the release job's condition");
        assert!(release.contains("refs/heads/textchat"), "{release}");
        let windows: Vec<&str> = ci
            .lines()
            .skip_while(|line| line.trim_end() != "  windows:")
            .take_while(|line| line.trim_end() != "  release:")
            .collect();
        let renderer = windows
            .iter()
            .find(|line| line.trim_start().starts_with(&format!("{RENDERER_ENV}:")))
            .map(|line| inside(line))
            .expect("the Windows job sets FLUXER_RENDERER_TESTS");
        assert!(
            renderer.starts_with(&format!("(({release})")),
            "{renderer} does not start with the release condition {release}"
        );
        assert!(renderer.ends_with("&& '1' || '0'"), "{renderer}");
        assert!(
            windows
                .iter()
                .any(|line| line.contains("$env:FLUXER_RENDERER_TESTS -eq '1'")),
            "Mesa's opengl32.dll is placed only for the renderer tests"
        );
        // The Linux job runs everything.
        let linux: String = ci
            .lines()
            .skip_while(|line| line.trim_end() != "  linux:")
            .take_while(|line| line.trim_end() != "  windows:")
            .collect();
        assert!(!linux.contains(RENDERER_ENV));
    }

    #[test]
    fn an_unknown_manifest_is_an_error() {
        assert!(parse_artifacts(MESSAGES, &HashMap::new()).is_err());
    }

    #[test]
    fn jobs_default_to_half_the_cores_capped() {
        assert_eq!(jobs(None, 1).unwrap(), 1);
        assert_eq!(jobs(None, 2).unwrap(), 1);
        assert_eq!(jobs(None, 6).unwrap(), 3);
        assert_eq!(jobs(None, 32).unwrap(), DEFAULT_JOBS_CAP);
        assert_eq!(jobs(Some(""), 8).unwrap(), 4);
        assert_eq!(jobs(Some("12"), 2).unwrap(), 12);
        assert!(jobs(Some("0"), 8).is_err());
        assert!(jobs(Some("many"), 8).is_err());
    }

    #[test]
    fn slowest_known_binaries_start_first_and_new_ones_before_fast_ones() {
        let (mut binaries, _) = parse_artifacts(MESSAGES, &packages()).expect("parse");
        let last = parse_times("flaxative-ui/lib\t3.0\nxtask/xtask\t90.5\nbroken line\n");
        order(&mut binaries, &last);
        let keys: Vec<String> = binaries.iter().map(TestBinary::key).collect();
        assert_eq!(
            keys,
            ["flaxative-ui/calls", "xtask/xtask", "flaxative-ui/lib"]
        );
    }

    #[test]
    fn each_step_keeps_its_own_times() {
        assert_ne!(times_file("test"), times_file("screenshot-tests"));
        assert_eq!(times_file("test"), "xtask-test-times.test.tsv");
    }

    #[test]
    fn summary_names_failed_binaries_with_cargos_rerun_wording() {
        let (binaries, _) = parse_artifacts(MESSAGES, &packages()).expect("parse");
        let outcomes = vec![
            Outcome {
                binary: binaries[0].clone(),
                elapsed: Duration::from_secs(70),
                failure: Some("exit status: 101".into()),
                code: Some(101),
                log: PathBuf::new(),
            },
            Outcome {
                binary: binaries[1].clone(),
                elapsed: Duration::from_secs(5),
                failure: None,
                code: Some(0),
                log: PathBuf::new(),
            },
        ];
        let text = summary(&outcomes, Duration::from_secs(71), 4);
        assert!(text.contains("2 run, 1 failed"), "{text}");
        assert!(
            text.contains(
                "error: test failed, to rerun pass `-p flaxative-ui --test calls` (exit status: 101)"
            ),
            "{text}"
        );
        let slow = text
            .find("70.0s  flaxative-ui/calls  (FAILED)")
            .expect("listed");
        let fast = text.find("5.0s  flaxative-ui/lib").expect("listed");
        assert!(slow < fast, "slowest first: {text}");
    }

    #[test]
    fn failed_tests_are_read_from_libtest_output() {
        let output = "running 3 tests\n\
                      test a ... ok\n\
                      test m::b ... FAILED\n\
                      test c has been running for over 60 seconds\n\
                      test c ... FAILED\n\
                      ---- m::b stdout ----\n\
                      failures:\n    m::b\n    c\n\
                      test result: FAILED. 1 passed; 2 failed;\n";
        assert_eq!(failed_tests(output), ["c", "m::b"]);
        assert!(failed_tests("test result: ok. 3 passed").is_empty());
    }

    #[test]
    fn a_retry_runs_only_the_failed_tests_unless_the_binary_crashed() {
        let base: Vec<String> = ["--ignored", "--skip", "q", "--exact"]
            .map(str::to_owned)
            .to_vec();
        let failed = ["m::b".to_owned(), "c".to_owned()];
        assert_eq!(
            retry_args(&base, Some(101), &failed),
            ["--ignored", "m::b", "c", "--exact"]
        );
        // A crash (a signal, an abort) or nothing named: the whole binary again.
        assert_eq!(retry_args(&base, None, &failed), base);
        assert_eq!(retry_args(&base, Some(101), &[]), base);
        assert_eq!(retry_args(&base, Some(1), &failed), base);
    }

    #[test]
    fn the_retry_list_names_each_retry_and_its_end() {
        let mut retries = Retries::default();
        assert!(retries.summary("test").is_empty());
        retries.finished("flaxative/device_share_runtime::sound", true);
        retries.finished("flaxative-ui/lib (the whole binary)", false);
        let text = retries.summary("test");
        assert!(
            text.contains("==> test: 2 test runs needed a retry:"),
            "{text}"
        );
        assert!(
            text.contains("passed on retry  flaxative/device_share_runtime::sound"),
            "{text}"
        );
        assert!(
            text.contains("FAILED again     flaxative-ui/lib (the whole binary)"),
            "{text}"
        );
        assert!(
            text.contains(
                "warning: flaky test, failed once and passed on retry: `flaxative/device_share_runtime::sound`"
            ),
            "{text}"
        );
    }

    /// Every integration test whose `#[ignore]`d tests draw with wgpu or time something, and
    /// run in the screenshot step without a variable that turns them on, is in
    /// [`IGNORED_ALONE`]: run beside other binaries, a drawing test would share lavapipe's
    /// cores and a measurement would measure the load. (The LiveKit suites have a step of
    /// their own and skip themselves in that pass.)
    #[test]
    fn ignored_drawing_and_measuring_tests_run_alone() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("the workspace root");
        let mut missing = Vec::new();
        for group in ["crates", "apps"] {
            for package_dir in fs::read_dir(root.join(group))
                .expect("a directory")
                .flatten()
            {
                let manifest =
                    fs::read_to_string(package_dir.path().join("Cargo.toml")).unwrap_or_default();
                let Some(package) = manifest.lines().find_map(|line| {
                    let value = line.strip_prefix("name = \"")?;
                    value.strip_suffix('"').map(str::to_owned)
                }) else {
                    continue;
                };
                let Ok(tests) = fs::read_dir(package_dir.path().join("tests")) else {
                    continue;
                };
                for file in tests.flatten() {
                    let path = file.path();
                    if path.extension().is_none_or(|ext| ext != "rs") {
                        continue;
                    }
                    let stem = path.file_stem().expect("a name").to_string_lossy();
                    let key = format!("{package}/{stem}");
                    if ["flaxative-voice/livekit_interop", "flaxative/voice_livekit"]
                        .contains(&key.as_str())
                    {
                        continue;
                    }
                    let source = fs::read_to_string(&path).unwrap_or_default();
                    let needs_alone = source
                        .split("#[ignore = \"")
                        .skip(1)
                        .filter_map(|rest| rest.split('"').next())
                        .any(|reason| {
                            let lower = reason.to_lowercase();
                            let drawing_or_timing = ["vulkan", "wgpu", "measurement", "timing"]
                                .iter()
                                .any(|word| lower.contains(word));
                            // A variable other than the screenshot step's own turns it on.
                            let gated = reason
                                .split(|c: char| !(c.is_ascii_uppercase() || c == '_'))
                                .any(|word| word.len() > 4 && word != "FLUXER_SCREENSHOT_TESTS");
                            drawing_or_timing && !gated
                        });
                    if needs_alone && !IGNORED_ALONE.contains(&key.as_str()) {
                        missing.push(key);
                    }
                }
            }
        }
        assert!(
            missing.is_empty(),
            "add to test_runner::IGNORED_ALONE: {missing:?}"
        );
    }

    #[test]
    fn serial_binaries_are_package_slash_target() {
        for key in SERIAL.iter().chain(IGNORED_ALONE) {
            assert!(key.split_once('/').is_some(), "{key}");
        }
    }

    #[test]
    fn durations_read_in_minutes_from_one_minute_on() {
        assert_eq!(duration_words(Duration::from_secs(40 * 60)), "40 minutes");
        assert_eq!(duration_words(Duration::from_secs(61)), "1 minute");
        assert_eq!(duration_words(Duration::from_secs(1)), "1 second");
        assert_eq!(duration_words(Duration::from_millis(1500)), "1 second");
    }

    #[test]
    fn the_running_file_names_each_binary_with_its_start() {
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_796_643_302);
        let text = running_text(
            "test",
            at + Duration::from_secs(90),
            &[RunningLine {
                label: "flaxative/camera_backgrounds (retry)".to_owned(),
                pid: 4242,
                started_at: at,
                elapsed: Duration::from_secs(90),
            }],
        );
        assert_eq!(
            text,
            "# test step, written 2026-12-07 11:36:32 UTC: 1 running\n\
             flaxative/camera_backgrounds (retry)\tpid 4242\tstarted 2026-12-07 11:35:02 UTC\t90s ago\n"
        );
        assert_eq!(
            running_text("test", at, &[]),
            "# test step, written 2026-12-07 11:35:02 UTC: nothing running\n"
        );
    }

    #[test]
    fn descendants_are_found_through_their_parents() {
        assert_eq!(
            parent_in_stat("812 (a (strange) name) S 7 812 812 0 -1"),
            Some(7)
        );
        assert_eq!(parent_in_stat("garbage"), None);
        // 10 → 11 → 13, 10 → 12; 20 is another tree.
        let parents = [(11, 10), (12, 10), (13, 11), (20, 1), (10, 1)];
        let mut found = descendants(10, &parents);
        found.sort_unstable();
        assert_eq!(found, [11, 12, 13]);
        assert!(descendants(20, &parents).is_empty());
    }

    /// A runner over `dir`, whose "test binaries" are shell scripts.
    #[cfg(unix)]
    fn with_runner<T>(
        dir: &Path,
        timeout: Duration,
        step_limit: Option<Duration>,
        body: impl FnOnce(&Runner<'_>) -> T,
    ) -> T {
        let cargo = || Command::new("true");
        let setup = Setup {
            cargo: &cargo,
            test_env: &[],
            test_env_remove: &[],
            step: "test",
            harness_args: &[],
            jobs: None,
            alone: &[],
            quarantine: &[],
            run_quarantined: &|_| false,
        };
        let library_path = ("XTASK_TEST_UNUSED".to_owned(), OsString::new());
        let runner = Runner {
            setup: &setup,
            log_dir: dir,
            library_path: &library_path,
            timeout,
            step_limit: step_limit.map(|limit| (Instant::now() + limit, limit)),
            running_file: dir.join(RUNNING_FILE),
        };
        body(&runner)
    }

    #[cfg(unix)]
    fn shell_job(dir: &Path, name: &str, script: &str) -> Job {
        Job {
            binary: TestBinary {
                package: "pkg".to_owned(),
                version: "0.1.0".to_owned(),
                kind: "test".to_owned(),
                name: name.to_owned(),
                executable: PathBuf::from("/bin/sh"),
                manifest_path: dir.join("Cargo.toml"),
            },
            args: vec!["-c".to_owned(), script.to_owned()],
            tag: "",
        }
    }

    /// The hang of nightly 661: a binary that never ends, and a process it started that holds
    /// its output open, are both killed at the time limit, and the binary is reported as killed.
    #[cfg(unix)]
    #[test]
    fn a_hung_binary_and_what_it_started_are_killed_at_the_limit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pid_file = dir.path().join("grandchild.pid");
        let script = format!(
            "sleep 300 & echo $! > '{}'; echo started; wait",
            pid_file.display()
        );
        let started = Instant::now();
        let outcomes = with_runner(dir.path(), Duration::from_secs(1), None, |runner| {
            runner
                .run_pool(
                    vec![
                        shell_job(dir.path(), "hangs", &script),
                        shell_job(dir.path(), "passes", "echo fine"),
                    ],
                    2,
                )
                .expect("run")
        });
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "took {:?}",
            started.elapsed()
        );
        let hung = outcomes
            .iter()
            .find(|outcome| outcome.binary.name == "hangs")
            .expect("the hung binary's outcome");
        let failure = hung.failure.as_deref().unwrap_or_default();
        assert!(
            failure
                .starts_with("killed after 1 second: hung? (FLUXER_TEST_BINARY_TIMEOUT_MINUTES)"),
            "{failure}"
        );
        assert!(!failure.contains("left behind"), "{failure}");
        let passed = outcomes
            .iter()
            .find(|outcome| outcome.binary.name == "passes")
            .expect("the other binary's outcome");
        assert!(passed.failure.is_none(), "{:?}", passed.failure);
        assert!(
            fs::read_to_string(&hung.log)
                .unwrap_or_default()
                .contains("started")
        );
        let running = fs::read_to_string(dir.path().join(RUNNING_FILE)).expect("running file");
        assert!(running.contains("nothing running"), "{running}");
        #[cfg(target_os = "linux")]
        {
            let grandchild = fs::read_to_string(&pid_file).expect("the grandchild's pid");
            let stat = format!("/proc/{}/stat", grandchild.trim());
            let gone = (0..100).any(|_| {
                // Gone, or a zombie waiting for its new parent to reap it.
                let alive = fs::read_to_string(&stat)
                    .is_ok_and(|stat| !stat[stat.rfind(')').unwrap_or(0)..].starts_with(") Z"));
                if alive {
                    thread::sleep(Duration::from_millis(50));
                }
                !alive
            });
            assert!(gone, "the grandchild {} still runs", grandchild.trim());
        }
    }

    /// While binaries run, the running file names them; past the step's limit the running ones
    /// are killed and the others are not started.
    #[cfg(unix)]
    #[test]
    fn past_the_step_limit_nothing_starts_and_the_running_are_killed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let running_file = dir.path().join(RUNNING_FILE);
        let script = format!("cat '{}'; sleep 300", running_file.display());
        let outcomes = with_runner(
            dir.path(),
            Duration::from_secs(600),
            Some(Duration::from_secs(1)),
            |runner| {
                runner
                    .run_pool(
                        vec![
                            shell_job(dir.path(), "slow", &script),
                            shell_job(dir.path(), "queued", "true"),
                        ],
                        1,
                    )
                    .expect("run")
            },
        );
        assert_eq!(outcomes.len(), 2);
        let slow = &outcomes[0];
        let failure = slow.failure.as_deref().unwrap_or_default();
        assert!(
            failure.starts_with("killed after 1 second: the test step's 1 second limit"),
            "{failure}"
        );
        // It read the running file while it ran: it was listed there.
        let log = fs::read_to_string(&slow.log).unwrap_or_default();
        assert!(log.contains("1 running"), "{log}");
        assert!(log.contains("pkg/slow\tpid "), "{log}");
        assert_eq!(
            outcomes[1].failure.as_deref(),
            Some(
                "not run: the test step's 1 second limit was reached (FLUXER_TEST_STEP_TIMEOUT_MINUTES)"
            )
        );
        assert_eq!(outcomes[1].elapsed, Duration::ZERO);
    }
}
