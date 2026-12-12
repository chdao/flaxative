//! Repo tasks for fluxer-native, run as `cargo xtask <sub>` (alias in `.cargo/config.toml`).
//!
//! `ci` runs exactly what CI runs; `gen-theme` regenerates the `flaxative-ui` theme tokens;
//! `vendor-spec` and `spec-check` maintain the vendored OpenAPI document; `extract-parity` and
//! `parity-check` maintain the settings parity list; `package` builds the release packages
//! (AppImage, Windows installer); `ffmpeg` fetches, builds or describes the pinned LGPL FFmpeg;
//! `check-manifest` validates an update manifest with the client's parser; `i18n` extracts,
//! syncs and checks the interface language's catalogues.

mod check_manifest;
mod espeak_ng;
mod extract_parity;
mod ffmpeg;
mod i18n;
mod onnxruntime;
mod package;
mod parity_check;
mod prebuilt;
mod quarantine;
mod spec_check;
mod test_runner;
mod vendor_spec;

use std::env;
use std::ffi::OsStr;
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::sync::OnceLock;

use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};

mod gen_theme;
mod livekit;

/// Turns desktop notifications off in every program a step runs
/// (`flaxative_platform::NO_DESKTOP_NOTIFICATIONS_ENV`, #874): no test or gate run shows a
/// notification on the desktop it runs on.
const NO_DESKTOP_NOTIFICATIONS_ENV: &str = "FLUXER_NO_DESKTOP_NOTIFICATIONS";
/// Forbids real cameras in every program a step runs (`flaxative_capture::camera::forbidden`,
/// Camera spec §5.2): the real camera back ends refuse to start, so no test or gate run opens
/// the camera of the machine it runs on. The fake camera ignores it.
const CAMERA_FORBID_ENV: &str = "FLUXER_CAMERA_FORBID";
/// Forbids the in-game overlay's back ends in every program a step runs
/// (`flaxative_platform::overlay::FORBID_ENV`, Overlay spec §5.2): `system_overlay` refuses
/// before touching a display, so no test or gate run shows a window on the desktop it runs on.
const OVERLAY_FORBID_ENV: &str = "FLUXER_OVERLAY_FORBID";
/// Forbids game detection in every program a step runs (`flaxative_platform::games::FORBID_ENV`,
/// Game activity spec §13): `system_games` refuses before it reads `/proc`, the registry or a
/// process snapshot, so no test or gate run lists the processes of the machine it runs on.
const GAMES_FORBID_ENV: &str = "FLUXER_GAMES_FORBID";
/// Forbids the KDE capture back end's look at the compositor in every program a step runs
/// (`flaxative_capture::desktop::kwin::FORBID_ENV`): `kwin::probe` answers "not granted" before
/// connecting, so no test or gate run talks to the Wayland compositor of the desktop it runs
/// on.
const KWIN_FORBID_ENV: &str = "FLUXER_KWIN_FORBID";
/// Read aloud's speech runtime fetches, loads and speaks nothing while set (read aloud plan
/// Task 13): no test downloads the natural voice or plays speech.
const TTS_FORBID_ENV: &str = "FLUXER_TTS_FORBID";
/// Set on the `cargo test` processes `ci` spawns, so the xtask smoke test does not recurse.
const NESTED_ENV: &str = "FLUXER_XTASK_NESTED";
/// When set to `1`, `ci` also runs the `#[ignore]`d tests: the screenshot tests of
/// `crates/flaxative-ui/tests/screenshots.rs`, which need a Vulkan adapter and compare against
/// golden images drawn by lavapipe (`docs/screenshots/README.md`).
const SCREENSHOT_ENV: &str = "FLUXER_SCREENSHOT_TESTS";
/// When set to `1`, `ci` also runs the LiveKit interop tests of
/// `crates/flaxative-voice/tests/livekit_interop.rs` and the end-to-end voice test of
/// `apps/flaxative/tests/voice_livekit.rs` against a local `livekit-server` of its own
/// (`livekit.rs`), or the one `FLUXER_LIVEKIT_URL` names.
const LIVEKIT_ENV: &str = "FLUXER_LIVEKIT_TESTS";
/// Crates vendored under `third_party/`, outside the workspace (`exclude`), whose unit tests
/// `ci` runs on their own (`run_vendored_tests`), and the features to test them with (the
/// workspace's, where the patch is behind one: `cpal`'s PipeWire host).
const VENDORED_CRATES: [(&str, &str); 6] = [
    ("third_party/cosmic-text", ""),
    ("third_party/cpal", "pipewire"),
    ("third_party/image-webp", ""),
    ("third_party/livekit", ""),
    ("third_party/smithay-clipboard", ""),
    ("third_party/webrtc-sys", ""),
];
/// Crates `flaxative-core` must never depend on (Foundation spec §2).
const CORE_BANNED_CRATES: [&str; 5] = ["iced", "wgpu", "winit", "reqwest", "tokio-tungstenite"];

#[derive(Parser)]
#[command(name = "xtask", about = "Repo tasks for fluxer-native", version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Clone, Debug)]
enum Cmd {
    /// Run what CI runs: fmt check, clippy, the Preview build's check, cargo deny, core
    /// isolation, parity check, tests, vendored crates' tests, screenshots, LiveKit interop.
    Ci,
    /// Run `ci`'s LiveKit interop step alone, as `FLUXER_LIVEKIT_TESTS=1` does: a
    /// `livekit-server` of its own on free ports (or the one `FLUXER_LIVEKIT_URL` names), the
    /// interop tests against it, the server stopped.
    LivekitInterop,
    /// Run a command against a `livekit-server` of its own (#1317): free ports, a key pair
    /// made for the run, its URL and key pair in `FLUXER_LIVEKIT_URL`, `FLUXER_LIVEKIT_KEY`
    /// and `FLUXER_LIVEKIT_SECRET`, the server stopped when the command ends. For the manual
    /// LiveKit tests and spikes, e.g. `cargo xtask livekit-server -- cargo test -p
    /// flaxative-voice --test hw_encoder -- --ignored`. With `FLUXER_LIVEKIT_URL` already set,
    /// that server is used and nothing is started.
    LivekitServer {
        /// The command and its arguments.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        command: Vec<String>,
    },
    /// Generate `flaxative-ui` theme tokens from the fork's CSS.
    GenTheme {
        /// Root of the fluxer fork checkout (the directory containing `fluxer_app/`).
        #[arg(long)]
        fork: PathBuf,
        /// Write here instead of `crates/flaxative-ui/src/theme/tokens.rs`.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Vendor the fork's OpenAPI document into `crates/fluxer-proto/spec`.
    VendorSpec {
        /// The generated `openapi.json`: a file (in the fork checkout:
        /// `fluxer_api/src/api/openapi/openapi.json`) or a URL (`{instance}/api/openapi.json`).
        #[arg(long, value_name = "PATH_OR_URL")]
        from: String,
    },
    /// Check the hand-written models against the vendored OpenAPI document.
    SpecCheck,
    /// Merge the fork's settings search index into `docs/parity/settings.toml`.
    ExtractParity {
        /// Root of the fluxer fork checkout (the directory containing `fluxer_app/`).
        #[arg(long)]
        fork: PathBuf,
        /// Print the ids that would be added, one per line, and write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Merge into this file instead of `docs/parity/settings.toml`.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Verify the settings parity list: every setting has a status and an owner.
    ParityCheck {
        /// Also fail if this fork checkout's settings index has ids the list lacks
        /// (default: the `FLUXER_FORK_PATH` environment variable, if set).
        #[arg(long)]
        fork: Option<PathBuf>,
        /// Check this file instead of `docs/parity/settings.toml`.
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Build the release package for this operating system into `dist/`, with `SHA256SUMS`.
    Package {
        /// `linux`: an x86_64 AppImage; `windows`: an x64 Velopack installer. Must match the
        /// operating system this runs on.
        #[arg(long, value_enum)]
        target: package::Target,
        /// Version in the package name (default: the `native-YYYY.MMDD.N` tag on `HEAD`
        /// without its prefix, else `0.0.0-dev+<sha>`).
        #[arg(long)]
        version: Option<String>,
        /// The update channel the build is made for: its default channel, baked into a release
        /// build with the version, and on Windows Velopack's channel (`releases.<channel>.json`).
        /// The release workflow always builds `nightly`; stable is promoted, not rebuilt.
        #[arg(long, value_enum, default_value_t = package::Channel::Nightly)]
        channel: package::Channel,
        /// `standard`: Flaxative. `preview`: Flaxative Preview (multi-instance spec §13), built
        /// with the client's `preview` feature and packaged under its own ids and file names so
        /// it installs beside the daily build (`.forgejo/workflows/preview.yaml`).
        #[arg(long, value_enum, default_value_t = package::Variant::Standard)]
        variant: package::Variant,
        /// Write here instead of `dist/`.
        #[arg(long)]
        out_dir: Option<PathBuf>,
    },
    /// The pinned LGPL FFmpeg (`tools/ffmpeg/ffmpeg.lock`): fetch the prebuilt archive, build
    /// it from source, or print the environment the Rust build needs.
    Ffmpeg {
        #[arg(value_enum)]
        action: ffmpeg::Action,
        /// Default: the operating system this runs on.
        #[arg(long, value_enum)]
        target: Option<package::Target>,
        /// `build` only: write the archive here instead of `<target dir>/ffmpeg/build`.
        #[arg(long)]
        out_dir: Option<PathBuf>,
    },
    /// The pinned eSpeak NG (`tools/espeak-ng/espeak-ng.lock`, read aloud): fetch the prebuilt
    /// archive, build it from source, or print the environment the Rust build needs.
    EspeakNg {
        #[arg(value_enum)]
        action: espeak_ng::Action,
        /// Default: the operating system this runs on.
        #[arg(long, value_enum)]
        target: Option<package::Target>,
        /// `build` only: write the archive here instead of `<target dir>/espeak-ng/build`.
        #[arg(long)]
        out_dir: Option<PathBuf>,
    },
    /// Check an update manifest with the client's own parser, as read from
    /// `<feed-base>/<channel>.json`, and print its version (`tools/release/promote-stable.sh`).
    CheckManifest {
        /// The manifest (`latest.json`, `<channel>.json`).
        file: PathBuf,
        /// The channel whose feed the manifest is published as.
        #[arg(long, value_enum)]
        channel: package::Channel,
        /// The feed release's download URL, e.g.
        /// `https://git.forked.io/charles/fluxer-native/releases/download/update-feed`.
        #[arg(long)]
        feed_base: String,
    },
    /// The interface language (i18n plan, Task 3): `extract` the marked messages, `sync` the
    /// fork's translations of them, `check` the source ratchet and the catalogues, run the
    /// text `ledger`, list the `coverage` gaps under the pseudo-locale.
    I18n {
        /// Work on this tree instead of the workspace (for the tests).
        #[arg(long, global = true, hide = true)]
        root: Option<PathBuf>,
        #[command(subcommand)]
        action: i18n::Action,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let name = subcommand_name(&cli.cmd);
    let result = match cli.cmd {
        Cmd::Ci => run_ci(),
        Cmd::LivekitInterop => {
            let root = workspace_root();
            let result = fetch_ffmpeg(&root).and_then(|()| livekit_interop(&root));
            if let Ok(list) = quarantine::load(&root) {
                let ours: Vec<quarantine::Entry> = list
                    .into_iter()
                    .filter(|entry| {
                        LIVEKIT_SUITES
                            .iter()
                            .any(|(package, test)| entry.binary == format!("{package}/{test}"))
                    })
                    .collect();
                eprint!("{}", quarantine::report(&ours));
            }
            result
        }
        Cmd::LivekitServer { command } => run_with_livekit_server(&workspace_root(), &command),
        Cmd::GenTheme { fork, out } => run_gen_theme(&fork, out.as_deref()),
        Cmd::VendorSpec { from } => vendor_spec::run(&workspace_root(), &from),
        Cmd::SpecCheck => spec_check::run(&workspace_root()),
        Cmd::ExtractParity { fork, dry_run, out } => {
            extract_parity::run(&workspace_root(), &fork, out.as_deref(), dry_run)
        }
        Cmd::ParityCheck { fork, file } => {
            parity_check::run(&workspace_root(), file.as_deref(), fork.as_deref())
        }
        Cmd::Package {
            target,
            version,
            channel,
            variant,
            out_dir,
        } => package::run(
            &workspace_root(),
            target,
            variant,
            version.as_deref(),
            channel,
            out_dir.as_deref(),
        ),
        Cmd::Ffmpeg {
            action,
            target,
            out_dir,
        } => ffmpeg::run(&workspace_root(), action, target, out_dir.as_deref()),
        Cmd::EspeakNg {
            action,
            target,
            out_dir,
        } => espeak_ng::run(&workspace_root(), action, target, out_dir.as_deref()),
        Cmd::CheckManifest {
            file,
            channel,
            feed_base,
        } => check_manifest::run(&file, channel, &feed_base),
        Cmd::I18n { root, action } => {
            let workspace = workspace_root();
            let root = root.unwrap_or_else(|| workspace.clone());
            i18n::run(&root, action, &|| cargo_command(&workspace))
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("xtask {name}: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run_gen_theme(fork: &Path, out: Option<&Path>) -> Result<()> {
    gen_theme::check_fork(fork)?;
    gen_theme::run(&workspace_root(), fork, out)
}

fn subcommand_name(cmd: &Cmd) -> &'static str {
    match cmd {
        Cmd::Ci => "ci",
        Cmd::LivekitInterop => "livekit-interop",
        Cmd::LivekitServer { .. } => "livekit-server",
        Cmd::GenTheme { .. } => "gen-theme",
        Cmd::VendorSpec { .. } => "vendor-spec",
        Cmd::SpecCheck => "spec-check",
        Cmd::ExtractParity { .. } => "extract-parity",
        Cmd::ParityCheck { .. } => "parity-check",
        Cmd::Package { .. } => "package",
        Cmd::Ffmpeg { .. } => "ffmpeg",
        Cmd::EspeakNg { .. } => "espeak-ng",
        Cmd::CheckManifest { .. } => "check-manifest",
        Cmd::I18n { .. } => "i18n",
    }
}

/// One step of the CI pipeline, run from the workspace root.
type Step = fn(&Path) -> Result<()>;

/// The CI pipeline. Steps run in order and the first failure aborts.
fn run_ci() -> Result<()> {
    let root = workspace_root();
    let quarantined = quarantine::load(&root)?;
    let _ = QUARANTINE.set(quarantined.clone());
    let result = run_ci_steps(&root);
    // The quarantined tests' results, after everything else (also when a step failed): they
    // never change the verdict, but they are in the log.
    eprint!("{}", quarantine::report(&quarantined));
    result
}

/// The quarantine list (`tools/ci/quarantine.toml`), read once by [`run_ci`]; empty for a
/// step run on its own (`livekit-interop`), which then reads it itself.
static QUARANTINE: OnceLock<Vec<quarantine::Entry>> = OnceLock::new();

fn quarantine_list(root: &Path) -> Result<Vec<quarantine::Entry>> {
    match QUARANTINE.get() {
        Some(list) => Ok(list.clone()),
        None => quarantine::load(root),
    }
}

fn run_ci_steps(root: &Path) -> Result<()> {
    let root = root.to_path_buf();
    let steps: [(&str, Step); 13] = [
        ("ffmpeg", fetch_ffmpeg),
        ("fmt", run_fmt_check),
        ("clippy", run_clippy),
        ("preview", run_preview_check),
        ("deny", run_deny),
        ("core-isolation", check_core_isolation),
        ("parity", run_parity_check),
        ("i18n-check", i18n::ci_check),
        ("test", run_tests),
        ("i18n-ledger", run_i18n_ledger),
        ("vendored-tests", run_vendored_tests),
        ("screenshot-tests", run_screenshot_tests),
        ("livekit-interop", run_livekit_interop),
    ];
    for (name, step) in steps {
        eprintln!("==> xtask ci: {name}");
        step(&root).with_context(|| format!("step `{name}` failed"))?;
    }
    eprintln!("==> xtask ci: all steps passed");
    Ok(())
}

/// The environment of the pinned FFmpeg (`ffmpeg::env_vars`), applied to every cargo command
/// `ci` runs once [`fetch_ffmpeg`] has set it.
static FFMPEG_ENV: OnceLock<Vec<(String, String)>> = OnceLock::new();

/// Fetches the pinned FFmpeg for this machine (no compiler work; cached in the target dir) and
/// makes the following steps build and test against it.
fn fetch_ffmpeg(root: &Path) -> Result<()> {
    let mut vars = ffmpeg::host_env(root)?;
    // The other pinned prebuilt libraries (read aloud): their search paths go in front.
    espeak_ng::add_host_env(root, &mut vars)?;
    onnxruntime::add_host_env(root, &mut vars)?;
    for (name, value) in &vars {
        eprintln!("    {name}={value}");
    }
    // A second `ci` in the same process (none today) keeps the first value.
    let _ = FFMPEG_ENV.set(vars);
    Ok(())
}

/// `cargo fmt --all -- --check`, one package at a time. `cargo fmt --all` hands every target
/// file of every package to a single `rustfmt` process, and on Windows that command line grew
/// past the 32 767 characters a process may be started with ("The filename or extension is
/// too long", os error 206) once the desktop shell's tests were added. The packages are the
/// workspace's members, which is what `--all` covers here (the vendored crates under
/// `third_party/` are not members and keep their upstream formatting).
fn run_fmt_check(root: &Path) -> Result<()> {
    let output = cargo_command(root)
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
    let packages = local_packages(&metadata);
    ensure!(
        !packages.is_empty(),
        "`cargo metadata` lists no local package"
    );
    for manifest in packages {
        cargo(
            root,
            [
                OsStr::new("fmt"),
                OsStr::new("--manifest-path"),
                manifest.as_os_str(),
                OsStr::new("--"),
                OsStr::new("--check"),
            ],
        )?;
    }
    Ok(())
}

/// The manifests of the packages `cargo metadata --no-deps` lists (the workspace's members;
/// `source` is null for a local package), sorted and without repeats.
fn local_packages(metadata: &serde_json::Value) -> Vec<PathBuf> {
    let mut manifests: Vec<PathBuf> = metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|package| package["source"].is_null())
        .filter_map(|package| package["manifest_path"].as_str())
        .map(PathBuf::from)
        .collect();
    manifests.sort();
    manifests.dedup();
    manifests
}

fn run_clippy(root: &Path) -> Result<()> {
    cargo(
        root,
        [
            "clippy",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
    )
}

/// The Flaxative Preview build (multi-instance plan, Task 0): the client compiles with its
/// `preview` feature, and the Preview's identity differs from the daily build's in every
/// constant (`crates/flaxative-platform/tests/preview_identity.rs`, compiled only with the
/// feature).
fn run_preview_check(root: &Path) -> Result<()> {
    cargo(root, ["check", "-p", "flaxative", "--features", "preview"])?;
    let mut retries = test_runner::Retries::default();
    let result = cargo_test_with_retry(
        "flaxative-platform/preview_identity",
        &|extra| {
            let mut cmd = cargo_command(root);
            cmd.args([
                "test",
                "-p",
                "flaxative-platform",
                "--features",
                "preview",
                "--test",
                "preview_identity",
                "--",
            ])
            .args(extra);
            cmd
        },
        &mut retries,
    );
    eprint!("{}", retries.summary("preview"));
    result
}

/// Runs a `cargo test` command (`make(&[])`), its test output shown as it comes. When it
/// fails it is run once more (unless `FLUXER_TEST_RETRY=0`): with only the tests libtest named
/// as failed (`make(&[<names>, "--exact"])`), or whole when it named none (a build error, a
/// crash). `what` names it in the log and in `retries`, the step's end-of-step list.
fn cargo_test_with_retry(
    what: &str,
    make: &dyn Fn(&[String]) -> Command,
    retries: &mut test_runner::Retries,
) -> Result<()> {
    let first = make(&[]);
    let display = format!("{first:?}");
    let (status, output) = run_captured(first)?;
    if status.success() {
        return Ok(());
    }
    if env::var(test_runner::RETRY_ENV).is_ok_and(|value| value.trim() == "0") {
        bail!("{display} exited with {status}");
    }
    let names = test_runner::failed_tests(&output);
    let (extra, label) = if names.is_empty() {
        (Vec::new(), format!("{what} (the whole command)"))
    } else {
        let label = names
            .iter()
            .map(|name| format!("{what}::{name}"))
            .collect::<Vec<_>>()
            .join(", ");
        (exact_names(names), label)
    };
    test_runner::Retries::retrying(&label, &status.to_string());
    let (again, _) = run_captured(make(&extra))?;
    retries.finished(&label, again.success());
    ensure!(
        again.success(),
        "{display} exited with {status}, and with {again} on retry"
    );
    Ok(())
}

/// The harness arguments that run only the tests `names`, each by its exact name.
fn exact_names(mut names: Vec<String>) -> Vec<String> {
    names.push("--exact".to_owned());
    names
}

/// Runs `cmd` with its stdout passed through to stderr line by line (as every step's output
/// goes) and kept; stderr is inherited.
///
/// The pipe is read on a thread that is waited for at most [`PIPE_GRACE`] once `cmd` has
/// ended: a process `cmd` started and left running (a test's server, a test binary rerun as a
/// child) holds the pipe open, and reading it to its end would wait for that process too.
fn run_captured(mut cmd: Command) -> Result<(ExitStatus, String)> {
    let display = format!("{cmd:?}");
    let mut child = cmd
        .stdout(Stdio::piped())
        .spawn()
        .with_context(|| format!("spawn {display}"))?;
    let kept = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let stdout = child.stdout.take().context("no stdout")?;
    let reader = {
        let kept = std::sync::Arc::clone(&kept);
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).split(b'\n') {
                let Ok(line) = line else { break };
                let line = String::from_utf8_lossy(&line);
                eprintln!("{line}");
                let mut kept = kept
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                kept.push_str(&line);
                kept.push('\n');
            }
        })
    };
    let status = child
        .wait()
        .with_context(|| format!("wait for {display}"))?;
    let until = std::time::Instant::now() + PIPE_GRACE;
    while !reader.is_finished() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    if reader.is_finished() {
        let _ = reader.join();
    } else {
        // Not the command itself: its environment may hold a secret (the LiveKit step's).
        eprintln!(
            "    the command ended ({status}), but a process it started still holds its output open: not waiting for it"
        );
    }
    let kept = kept
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    Ok((status, kept))
}

/// How long [`run_captured`] waits for the end of a command's output once the command ended.
const PIPE_GRACE: std::time::Duration = std::time::Duration::from_secs(30);

/// The workspace's test binaries, several at a time, then the doctests (`test_runner`).
///
/// [`LIVEKIT_ENV`] is not passed on, as in [`cargo_test`].
fn run_tests(root: &Path) -> Result<()> {
    let cargo = || cargo_command(root);
    let quarantined = quarantine_list(root)?;
    test_runner::run(&test_runner::Setup {
        cargo: &cargo,
        test_env: &[(NESTED_ENV, "1")],
        test_env_remove: &[LIVEKIT_ENV],
        step: "test",
        harness_args: &[],
        jobs: None,
        alone: &[test_runner::SERIAL],
        quarantine: &quarantined,
        run_quarantined: &|_| true,
    })
}

/// The suites of the LiveKit step (`livekit_interop`): `(package, test target)`.
const LIVEKIT_SUITES: [(&str, &str); 2] = [
    ("flaxative-voice", "livekit_interop"),
    ("flaxative", "voice_livekit"),
];

/// The unit tests of the crates vendored under `third_party/` (`VENDORED_CRATES`).
///
/// They are not workspace members (a member has every optional feature locked, which would add
/// TLS crates `cargo deny` rejects; see `third_party/README.md`), so `cargo test --workspace`
/// does not reach them. Each is tested as its own package with `--manifest-path`. Its
/// published `Cargo.lock` is replaced by the workspace's for the run, so it builds with the
/// versions the client ships, and is put back afterwards with its modification time, even when
/// the tests fail.
///
/// Not on Windows: the vendored crate builds with other features than the workspace, so this
/// compiles libwebrtc's bindings a second time, which does not fit on the Windows runner's
/// disk (run 238). The vendored changes are platform independent (the publish request and SDP
/// munging, `third_party/livekit/PATCHES.md`; the H.264 level and the encoder selector,
/// `third_party/webrtc-sys/PATCHES.md`) and the Linux runner runs these tests and the stereo
/// interop test.
fn run_vendored_tests(root: &Path) -> Result<()> {
    if cfg!(windows) {
        eprintln!("vendored-tests: skipped on Windows (the Linux runner runs them)");
        return Ok(());
    }
    let mut retries = test_runner::Retries::default();
    let mut result = Ok(());
    for (dir, features) in VENDORED_CRATES {
        let name = dir.rsplit('/').next().unwrap_or(dir);
        let dir = root.join(dir);
        let lock = dir.join("Cargo.lock");
        let published = std::fs::read(&lock).with_context(|| format!("read {}", lock.display()))?;
        // Put back with its time too: a package whose build script names no
        // `rerun-if-changed` (livekit's) is rebuilt when any of its files is newer, and with it
        // everything above it (the next step rebuilt livekit, flaxative-voice and the app: 108 s
        // of the screenshot step in run 587).
        let modified = std::fs::metadata(&lock)
            .and_then(|metadata| metadata.modified())
            .with_context(|| format!("read the time of {}", lock.display()))?;
        std::fs::copy(root.join("Cargo.lock"), &lock)
            .with_context(|| format!("seed {} from the workspace", lock.display()))?;
        result = cargo_test_with_retry(
            &format!("{name}/lib"),
            &|extra| {
                let mut cmd = cargo_command(root);
                cmd.args(["test", "--lib", "--manifest-path"])
                    .arg(dir.join("Cargo.toml"));
                if !features.is_empty() {
                    cmd.args(["--features", features]);
                }
                cmd.arg("--").args(extra).env(NESTED_ENV, "1");
                cmd
            },
            &mut retries,
        );
        std::fs::write(&lock, published).with_context(|| format!("restore {}", lock.display()))?;
        std::fs::File::options()
            .write(true)
            .open(&lock)
            .and_then(|file| file.set_modified(modified))
            .with_context(|| format!("restore the time of {}", lock.display()))?;
        if result.is_err() {
            break;
        }
    }
    eprint!("{}", retries.summary("vendored-tests"));
    result
}

/// The settings parity list is complete (and, with `FLUXER_FORK_PATH` set, up to date with
/// that fork checkout).
fn run_parity_check(root: &Path) -> Result<()> {
    parity_check::run(root, None, None)
}

/// `cargo xtask i18n ledger`, once the text ledger exists (i18n Task 4).
fn run_i18n_ledger(root: &Path) -> Result<()> {
    i18n::ci_ledger(root, &|| cargo_command(root))
}

fn run_deny(root: &Path) -> Result<()> {
    let probe = cargo_command(root).args(["deny", "--version"]).output();
    match probe {
        Ok(out) if out.status.success() => {}
        _ => bail!("cargo-deny is not installed; run `cargo install cargo-deny --locked`"),
    }
    cargo(root, ["deny", "check"])
}

/// Fail if any crate from [`CORE_BANNED_CRATES`] appears in `flaxative-core`'s normal dependency
/// tree. cargo-deny cannot scope a ban to one crate, so this is checked here.
fn check_core_isolation(root: &Path) -> Result<()> {
    let output = cargo_command(root)
        .args([
            "tree",
            "-p",
            "flaxative-core",
            "-e",
            "normal",
            "--prefix",
            "none",
        ])
        .output()
        .context("run `cargo tree -p flaxative-core`")?;
    ensure!(
        output.status.success(),
        "`cargo tree -p flaxative-core` failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let tree = String::from_utf8(output.stdout).context("`cargo tree` output is not UTF-8")?;
    let offenders = banned_crates_in_tree(&tree);
    ensure!(
        offenders.is_empty(),
        "flaxative-core must not depend on {} (Foundation spec §2)",
        offenders.join(", ")
    );
    Ok(())
}

/// Crate names from `cargo tree --prefix none` output (one `name vX.Y.Z …` per line) that are
/// in [`CORE_BANNED_CRATES`], deduplicated, in first-seen order.
fn banned_crates_in_tree(tree: &str) -> Vec<&'static str> {
    let mut found = Vec::new();
    for line in tree.lines() {
        let Some(name) = line.split_whitespace().next() else {
            continue;
        };
        if let Some(banned) = CORE_BANNED_CRATES.iter().find(|b| **b == name)
            && !found.contains(banned)
        {
            found.push(*banned);
        }
    }
    found
}

/// The `#[ignore]`d tests (the screenshot tests among them), as `cargo test --workspace
/// -- --ignored` runs them, through `test_runner`: retries, quarantine and the times as in the
/// test step. The binaries whose ignored tests draw on lavapipe (which takes every core) or
/// time something run last, one at a time (`test_runner::IGNORED_ALONE`); the others, whose
/// ignored tests skip themselves, as many at a time as in the test step.
///
/// [`LIVEKIT_ENV`] is not passed on: `--ignored` also selects the interop tests, which then
/// skip themselves; they get their own step, with a server, which also runs their quarantined
/// ones.
fn run_screenshot_tests(root: &Path) -> Result<()> {
    if env::var(SCREENSHOT_ENV).map(|v| v == "1").unwrap_or(false) {
        let cargo = || cargo_command(root);
        let quarantined = quarantine_list(root)?;
        test_runner::run(&test_runner::Setup {
            cargo: &cargo,
            test_env: &[(NESTED_ENV, "1")],
            test_env_remove: &[LIVEKIT_ENV],
            step: "screenshot-tests",
            harness_args: &["--ignored"],
            jobs: None,
            alone: &[test_runner::SERIAL, test_runner::IGNORED_ALONE],
            quarantine: &quarantined,
            run_quarantined: &|entry| {
                !LIVEKIT_SUITES
                    .iter()
                    .any(|(package, test)| entry.binary == format!("{package}/{test}"))
            },
        })
    } else {
        eprintln!("    skipped ({SCREENSHOT_ENV} is not 1)");
        Ok(())
    }
}

/// The LiveKit interop tests against a local server, when [`LIVEKIT_ENV`] is `1`.
///
/// The step starts a server of its own (free ports, its own key pair and directory) and stops
/// it by its pid when the tests are done, so two gates on one machine never share one
/// (#1272). A server given in [`livekit::URL_ENV`] is used instead, and nothing is started.
fn run_livekit_interop(root: &Path) -> Result<()> {
    if !env::var(LIVEKIT_ENV).map(|v| v == "1").unwrap_or(false) {
        eprintln!("    skipped ({LIVEKIT_ENV} is not 1)");
        return Ok(());
    }
    livekit_interop(root)
}

/// `cargo xtask livekit-server -- <command>`: `command` against a server of its own, or the
/// one given in [`livekit::URL_ENV`] (#1317). The server is stopped when the command ends,
/// whatever its outcome; a command that fails is an error naming it, without its environment
/// (that holds the run's secret).
fn run_with_livekit_server(root: &Path, command: &[String]) -> Result<()> {
    let (program, args) = command
        .split_first()
        .context("no command to run against the server")?;
    let target = livekit::Target::choose(env::var(livekit::URL_ENV).ok());
    let (_server, test_env) = match &target {
        livekit::Target::External(url) => {
            eprintln!(
                "    using the livekit-server at {url} ({})",
                livekit::URL_ENV
            );
            (None, Vec::new())
        }
        livekit::Target::Own(keys) => {
            let server = livekit::Server::start(root, keys)?;
            let ports = server.ports();
            eprintln!(
                "    started livekit-server (pid {}) on 127.0.0.1:{} (media {}/tcp, {}/udp)",
                server.pid(),
                ports.signal,
                ports.rtc_tcp,
                ports.rtc_udp
            );
            (Some(server), livekit::test_env(ports, keys))
        }
    };
    let mut cmd = Command::new(program);
    cmd.args(args);
    for (name, value) in &test_env {
        cmd.env(name, value);
    }
    let status = cmd
        .status()
        .with_context(|| format!("could not run {program}"))?;
    ensure!(
        status.success(),
        "{} ended with {status}",
        command.join(" ")
    );
    Ok(())
}

/// The LiveKit interop tests against a server of the step's own, or the one given in
/// [`livekit::URL_ENV`] (`cargo xtask livekit-interop`, and `ci` with [`LIVEKIT_ENV`]).
fn livekit_interop(root: &Path) -> Result<()> {
    let target = livekit::Target::choose(env::var(livekit::URL_ENV).ok());
    // Dropped (stopped by its pid, its directory removed) when the step returns.
    let (_server, test_env) = match &target {
        livekit::Target::External(url) => {
            eprintln!(
                "    using the livekit-server at {url} ({})",
                livekit::URL_ENV
            );
            (None, Vec::new())
        }
        livekit::Target::Own(keys) => {
            let server = livekit::Server::start(root, keys)?;
            let ports = server.ports();
            eprintln!(
                "    started livekit-server (pid {}) on 127.0.0.1:{} (media {}/tcp, {}/udp)",
                server.pid(),
                ports.signal,
                ports.rtc_tcp,
                ports.rtc_udp
            );
            (Some(server), livekit::test_env(ports, keys))
        }
    };
    // The room against the server, then the application's whole voice path against it
    // (`apps/flaxative/tests/voice_livekit.rs`). Quarantined tests are left out, then run on
    // their own against the same server once both suites are done.
    let quarantined = quarantine_list(root)?;
    let command = |package: &str, test: &str, args: &[String]| {
        let mut cmd = cargo_command(root);
        cmd.args(["test", "-p", package, "--test", test, "--", "--ignored"])
            // One room at a time: the tests measure audio and time in real time.
            .arg("--test-threads=1")
            .args(args)
            .env(NESTED_ENV, "1")
            .env(LIVEKIT_ENV, "1");
        for (name, value) in &test_env {
            cmd.env(name, value);
        }
        cmd
    };
    let mut retries = test_runner::Retries::default();
    let mut result = Ok(());
    for (package, test) in LIVEKIT_SUITES {
        let skips = quarantine::skip_args(&quarantined, &format!("{package}/{test}"));
        // The error names the command without its environment: that holds the run's secret.
        let run = cargo_test_with_retry(
            &format!("{package}/{test}"),
            &|extra| command(package, test, &livekit_suite_args(&skips, extra)),
            &mut retries,
        )
        .map_err(|_| anyhow::anyhow!("cargo test -p {package} --test {test} -- --ignored failed"));
        if run.is_err() && result.is_ok() {
            result = run;
        }
    }
    for entry in &quarantined {
        let Some((package, test)) = LIVEKIT_SUITES
            .iter()
            .find(|(package, test)| entry.binary == format!("{package}/{test}"))
        else {
            continue;
        };
        eprintln!(
            "==> quarantined test, run on its own (non-blocking): {}",
            entry.label()
        );
        let verdict = match run_captured(command(
            package,
            test,
            &[entry.test.clone(), "--exact".to_owned()],
        )) {
            Ok((status, output)) => quarantine::verdict_of(&output, status.success()),
            Err(error) => quarantine::Verdict::NotRun(format!("{error:#}")),
        };
        quarantine::record(entry, verdict);
    }
    eprint!("{}", retries.summary("livekit-interop"));
    result
}

/// The harness arguments of a run of a LiveKit suite: its quarantine skips, or on a retry
/// only what the retry asks for (`extra`: the failed tests' names and `--exact`). Exact names
/// need no skips, and both carry `--exact`, which libtest refuses twice ("Option 'exact'
/// given more than once"): every retry of the step failed so, whatever the test did.
fn livekit_suite_args(skips: &[String], extra: &[String]) -> Vec<String> {
    if extra.is_empty() {
        skips.to_vec()
    } else {
        extra.to_vec()
    }
}

fn cargo<I, S>(root: &Path, args: I) -> Result<()>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut cmd = cargo_command(root);
    cmd.args(args);
    run(cmd)
}

fn cargo_command(root: &Path) -> Command {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.current_dir(root)
        .env(NO_DESKTOP_NOTIFICATIONS_ENV, "1")
        .env(CAMERA_FORBID_ENV, "1")
        .env(OVERLAY_FORBID_ENV, "1")
        .env(GAMES_FORBID_ENV, "1")
        .env(KWIN_FORBID_ENV, "1")
        .env(TTS_FORBID_ENV, "1");
    for (name, value) in FFMPEG_ENV.get().into_iter().flatten() {
        cmd.env(name, value);
    }
    cmd
}

fn run(mut cmd: Command) -> Result<()> {
    let display = format!("{cmd:?}");
    let status = cmd.status().with_context(|| format!("spawn {display}"))?;
    ensure!(status.success(), "{display} exited with {status}");
    Ok(())
}

/// The workspace root of the checkout `cargo xtask` was invoked in.
///
/// `cargo run` sets `CARGO_MANIFEST_DIR` at runtime, so this follows the invoking worktree even
/// when several worktrees share one `CARGO_TARGET_DIR` and the uplifted `xtask` binary was last
/// built from another of them. The compile-time value is only a fallback for running the binary
/// directly.
fn workspace_root() -> PathBuf {
    let manifest_dir = env::var_os("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    manifest_dir
        .parent()
        .expect("xtask lives directly under the workspace root")
        .to_path_buf()
}

#[cfg(test)]
mod tests {
    #[test]
    fn fmt_checks_the_local_packages_only() {
        let metadata = serde_json::json!({ "packages": [
            { "source": null, "manifest_path": "/w/crates/b/Cargo.toml" },
            { "source": "registry+https://example.invalid/index", "manifest_path": "/r/x/Cargo.toml" },
            { "source": null, "manifest_path": "/w/crates/a/Cargo.toml" },
            { "source": null, "manifest_path": "/w/crates/a/Cargo.toml" },
        ]});
        assert_eq!(
            local_packages(&metadata),
            [
                PathBuf::from("/w/crates/a/Cargo.toml"),
                PathBuf::from("/w/crates/b/Cargo.toml")
            ]
        );
    }

    use super::*;

    /// #874: every cargo step `ci` runs has desktop notifications off.
    #[test]
    fn cargo_steps_turn_desktop_notifications_off() {
        let cmd = cargo_command(Path::new("."));
        assert!(
            cmd.get_envs()
                .any(|(name, value)| name == NO_DESKTOP_NOTIFICATIONS_ENV
                    && value == Some(OsStr::new("1"))),
            "{cmd:?}"
        );
    }

    /// Camera spec §5.2: every test `ci` runs has real cameras forbidden, so no test can open
    /// the camera of the machine it runs on.
    #[test]
    fn ci_sets_camera_forbid() {
        let cmd = cargo_command(Path::new("."));
        assert!(
            cmd.get_envs()
                .any(|(name, value)| name == CAMERA_FORBID_ENV && value == Some(OsStr::new("1"))),
            "{cmd:?}"
        );
        assert_eq!(CAMERA_FORBID_ENV, "FLUXER_CAMERA_FORBID");
    }

    /// Read aloud plan Task 13: every program `ci` runs has the speech runtime forbidden.
    #[test]
    fn ci_sets_tts_forbid() {
        let cmd = cargo_command(Path::new("."));
        assert!(
            cmd.get_envs()
                .any(|(name, value)| name == TTS_FORBID_ENV && value == Some(OsStr::new("1"))),
            "{cmd:?}"
        );
        assert_eq!(TTS_FORBID_ENV, "FLUXER_TTS_FORBID");
    }

    /// Overlay spec §5.2: every test `ci` runs has the overlay's back ends forbidden, so no
    /// test can open a window or a layer surface on the desktop it runs on.
    #[test]
    fn ci_sets_overlay_forbid() {
        let cmd = cargo_command(Path::new("."));
        assert!(
            cmd.get_envs()
                .any(|(name, value)| name == OVERLAY_FORBID_ENV && value == Some(OsStr::new("1"))),
            "{cmd:?}"
        );
        assert_eq!(OVERLAY_FORBID_ENV, "FLUXER_OVERLAY_FORBID");
    }

    /// Game activity spec §13, §14: every test `ci` runs has game detection forbidden, so no
    /// test can list the processes, registry or Steam folders of the machine it runs on.
    #[test]
    fn ci_sets_games_forbid() {
        let cmd = cargo_command(Path::new("."));
        assert!(
            cmd.get_envs()
                .any(|(name, value)| name == GAMES_FORBID_ENV && value == Some(OsStr::new("1"))),
            "{cmd:?}"
        );
        assert_eq!(GAMES_FORBID_ENV, "FLUXER_GAMES_FORBID");
    }

    /// No test `ci` runs connects to the desktop's compositor for KWin's window list.
    #[test]
    fn ci_sets_kwin_forbid() {
        let cmd = cargo_command(Path::new("."));
        assert!(
            cmd.get_envs()
                .any(|(name, value)| name == KWIN_FORBID_ENV && value == Some(OsStr::new("1"))),
            "{cmd:?}"
        );
        assert_eq!(KWIN_FORBID_ENV, "FLUXER_KWIN_FORBID");
    }

    #[test]
    fn a_livekit_retry_names_its_tests_exactly_once() {
        let quarantined = quarantine::parse(
            "[[test]]\nbinary = \"flaxative/voice_livekit\"\ntest = \"q\"\nissue = 1\n\
             since = \"2026-01-31\"\nreason = \"r\"\n",
        )
        .expect("a quarantine list");
        let skips = quarantine::skip_args(&quarantined, "flaxative/voice_livekit");
        assert_eq!(skips, ["--skip", "q", "--exact"]);
        // The first run leaves the quarantined test out.
        assert_eq!(livekit_suite_args(&skips, &[]), skips);
        // The retry runs the failed test alone; one `--exact`, or libtest runs nothing
        // ("Option 'exact' given more than once", task 9388).
        let retry = livekit_suite_args(&skips, &exact_names(vec!["a::b".to_owned()]));
        assert_eq!(retry, ["a::b", "--exact"]);
        assert_eq!(retry.iter().filter(|arg| *arg == "--exact").count(), 1);
        // With nothing quarantined, the same.
        assert_eq!(
            livekit_suite_args(&[], &exact_names(vec!["a::b".to_owned()])),
            ["a::b", "--exact"]
        );
    }

    #[test]
    fn banned_crates_are_found_by_exact_name() {
        let tree = "flaxative-core v0.1.0 (/w/crates/flaxative-core)\n\
                    serde v1.0.219\n\
                    reqwest v0.12.0\n\
                    winit-helper v0.1.0\n\
                    reqwest v0.12.0\n";
        assert_eq!(banned_crates_in_tree(tree), vec!["reqwest"]);
    }

    #[test]
    fn channel_flag_defaults_to_nightly() {
        let parse = |args: &[&str]| match Cli::try_parse_from(args).expect("valid").cmd {
            Cmd::Package { channel, .. } => channel,
            _ => panic!("not `package`"),
        };
        assert_eq!(
            parse(&["xtask", "package", "--target", "linux"]),
            package::Channel::Nightly
        );
        assert_eq!(
            parse(&[
                "xtask",
                "package",
                "--target",
                "linux",
                "--channel",
                "stable"
            ]),
            package::Channel::Stable
        );
        assert!(
            Cli::try_parse_from(["xtask", "package", "--target", "linux", "--channel", "beta"])
                .is_err()
        );
    }

    #[test]
    fn variant_flag_defaults_to_standard() {
        let parse = |args: &[&str]| match Cli::try_parse_from(args).expect("valid").cmd {
            Cmd::Package { variant, .. } => variant,
            _ => panic!("not `package`"),
        };
        assert_eq!(
            parse(&["xtask", "package", "--target", "linux"]),
            package::Variant::Standard
        );
        assert_eq!(
            parse(&[
                "xtask",
                "package",
                "--target",
                "windows",
                "--variant",
                "preview"
            ]),
            package::Variant::Preview
        );
        assert!(
            Cli::try_parse_from(["xtask", "package", "--target", "linux", "--variant", "beta"])
                .is_err()
        );
    }

    #[test]
    fn clean_tree_has_no_offenders() {
        let tree = "flaxative-core v0.1.0 (/w/crates/flaxative-core)\nserde v1.0.219\n";
        assert!(banned_crates_in_tree(tree).is_empty());
    }
}
