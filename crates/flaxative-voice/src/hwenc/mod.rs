//! Windows hardware encoding: when it is used, what is known about it, and the diagnostic
//! (#888).
//!
//! **When.** MediaFoundation's hardware H.264 encoders are compiled into Windows builds but
//! used only when the user picks "Prefer hardware" in the screen share's encoder controls
//! (labelled experimental on Windows), and only an encoder whose self-test passed. "Automatic"
//! stays on software until [`WINDOWS_HARDWARE_BY_DEFAULT`] is flipped — a one-line change,
//! once real machines have run `--check-hardware-encoder` ([`allowed`]).
//!
//! **Nothing at start-up.** No adapter, transform or GPU query happens until the first share
//! that may use hardware ([`manager`]: discovery and self-tests in the background, a share
//! waits at most [`PUBLISH_WAIT`]); [`configure`] only records where verdicts are kept.
//!
//! **The diagnostic.** [`check_report`] (`flaxative --check-hardware-encoder`) finds the
//! adapters and transforms and self-tests each hardware encoder at 1080p60 and 1440p60 at the
//! shares' bitrate, with a bound on each test and on the whole; [`summary`] is the short
//! form for `--debug-info` (no test, the saved verdicts).

pub mod cache;
pub mod isolate;
pub mod report;

#[cfg(any(test, all(windows, feature = "mf-encoder")))]
pub(crate) mod manager;
#[cfg(all(windows, feature = "mf-encoder"))]
mod windows;

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use flaxative_core::voice::EncoderBackend;

/// Whether "Automatic" uses the Windows hardware encoder. `false` until the owner has seen
/// `--check-hardware-encoder` pass on real machines (#888); then this line is the switch.
pub const WINDOWS_HARDWARE_BY_DEFAULT: bool = false;

/// How long a share's publish waits for the hardware encoders before going to software.
pub const PUBLISH_WAIT: Duration = Duration::from_millis(250);

/// The bound of the whole diagnostic.
pub const CHECK_BUDGET: Duration = Duration::from_secs(150);

/// Whether a share with the "Encoder path" `backend` may use the Windows hardware encoder.
#[must_use]
pub const fn allowed(backend: EncoderBackend) -> bool {
    allowed_with(backend, WINDOWS_HARDWARE_BY_DEFAULT)
}

/// [`allowed`] for a given default (tested both ways).
#[must_use]
pub const fn allowed_with(backend: EncoderBackend, by_default: bool) -> bool {
    match backend {
        EncoderBackend::PreferHardware => true,
        EncoderBackend::Auto => by_default,
        EncoderBackend::PreferSoftware => false,
    }
}

/// What discovery found, for the diagnostic.
#[cfg_attr(not(all(windows, feature = "mf-encoder")), allow(dead_code))]
#[derive(Clone, Debug, Default)]
pub(crate) struct Details {
    pub windows: Option<String>,
    pub adapters: Vec<report::AdapterLine>,
    pub transforms: Vec<report::TransformLine>,
}

/// Where the self-test verdicts are kept, and the client version that keys them.
static STORE: OnceLock<cache::Store> = OnceLock::new();

/// Records where verdicts are kept (`<cache dir>/hardware-encoders.txt`) and the client's
/// version. Cheap: reads nothing. Without it, verdicts last for the run only.
pub fn configure(cache_file: PathBuf, client_version: &str) {
    let _ = STORE.set(cache::Store {
        path: cache_file,
        client: client_version.to_owned(),
    });
}

#[cfg_attr(not(all(windows, feature = "mf-encoder")), allow(dead_code))]
pub(crate) fn store() -> Option<cache::Store> {
    STORE.get().cloned()
}

/// The process's hardware encoders (made on first use; nothing runs until a share asks).
#[cfg(all(windows, feature = "mf-encoder"))]
pub(crate) fn manager() -> &'static manager::Manager {
    static MANAGER: OnceLock<manager::Manager> = OnceLock::new();
    MANAGER.get_or_init(|| {
        manager::Manager::new(std::sync::Arc::new(windows::WindowsBackend), store())
    })
}

/// The test sizes of the diagnostic: 1080p60 and 1440p60 at the bitrate a share of that size
/// gets under the default ceiling.
#[must_use]
pub fn check_sizes() -> Vec<report::TestSize> {
    use flaxative_core::voice::ScreenshareResolution;
    use flaxative_core::voice::stream::{
        BitrateBudget, DEFAULT_BITRATE_CEILING, screen_share_bitrate,
    };
    [
        (1920u32, 1080u32, ScreenshareResolution::High),
        (2560, 1440, ScreenshareResolution::Ultra),
    ]
    .into_iter()
    .map(|(width, height, rung)| report::TestSize {
        width,
        height,
        fps: 60,
        bitrate_bps: screen_share_bitrate(
            u64::from(width) * u64::from(height),
            rung,
            60,
            BitrateBudget {
                ceiling: DEFAULT_BITRATE_CEILING,
                chosen: None,
            },
        ),
    })
    .collect()
}

/// The full diagnostic (`--check-hardware-encoder`): finds, tests, reports. Bounded by
/// [`CHECK_BUDGET`] plus one test's bound. `client` names this build.
#[must_use]
pub fn check_report(client: &str) -> report::Report {
    #[cfg(all(windows, feature = "mf-encoder"))]
    {
        windows::check(client, true)
    }
    #[cfg(not(all(windows, feature = "mf-encoder")))]
    {
        report::Report {
            client: client.to_owned(),
            automatic: "WebRTC's encoders".to_owned(),
            prefer_hardware: "WebRTC's hardware encoders (VAAPI, NVENC) where it has them"
                .to_owned(),
            notes: vec![
                "the MediaFoundation hardware encoder exists in Windows builds only".to_owned(),
            ],
            ..report::Report::default()
        }
    }
}

/// Windows: a fatal exception, or an exit during an encoder step, prints the exception and the
/// encoder step in progress to stderr (`flaxative_mf::diag`). For `--check-hardware-encoder` and
/// the self-test child.
pub fn install_crash_reporter() {
    flaxative_mf::diag::install_crash_reporter();
}

/// The self-test child (#888): when `args` (the process's arguments after the program name)
/// start with [`isolate::CHILD_FLAG`], runs the self-test they name, prints its verdict and
/// returns the process's exit code; `None` for any other arguments. Called first thing by
/// the application.
#[must_use]
pub fn child_main(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) != Some(isolate::CHILD_FLAG) {
        return None;
    }
    let Some((spec, config)) = isolate::parse_child_args(args) else {
        eprintln!("flaxative: unusable {} arguments", isolate::CHILD_FLAG);
        return Some(2);
    };
    #[cfg(all(windows, feature = "mf-encoder"))]
    {
        Some(windows::child(spec, config))
    }
    #[cfg(not(all(windows, feature = "mf-encoder")))]
    {
        let _ = (spec, config);
        eprintln!("flaxative: this build has no hardware encoder to test");
        Some(2)
    }
}

/// The short form for `--debug-info`: adapters, transforms and saved verdicts, no test.
#[must_use]
pub fn summary(client: &str) -> String {
    #[cfg(all(windows, feature = "mf-encoder"))]
    {
        windows::check(client, false).render()
    }
    #[cfg(not(all(windows, feature = "mf-encoder")))]
    {
        let _ = client;
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #888: compiled in, used only on request until the default is flipped.
    #[test]
    fn automatic_stays_on_software_until_the_default_is_flipped() {
        assert!(!allowed(EncoderBackend::Auto));
        assert!(allowed(EncoderBackend::PreferHardware));
        assert!(!allowed(EncoderBackend::PreferSoftware));
        // The flip: Automatic follows, "Prefer software" never.
        assert!(allowed_with(EncoderBackend::Auto, true));
        assert!(!allowed_with(EncoderBackend::PreferSoftware, true));
    }

    #[test]
    fn the_check_sizes_are_1080p60_and_1440p60_at_the_share_bitrate() {
        let sizes = check_sizes();
        assert_eq!(
            sizes
                .iter()
                .map(|s| (s.width, s.height, s.fps, s.bitrate_bps))
                .collect::<Vec<_>>(),
            [(1920, 1080, 60, 6_000_000), (2560, 1440, 60, 6_000_000)]
        );
    }

    #[cfg(not(all(windows, feature = "mf-encoder")))]
    #[test]
    fn elsewhere_the_check_says_it_is_windows_only() {
        let text = check_report("x").render();
        assert!(text.contains("Windows builds only"), "{text}");
        assert!(summary("x").is_empty());
    }
}
