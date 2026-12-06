//! The manager against fake backends: bounds, background tests, verdicts kept per run and on
//! disk, the GPU order (#888).

use std::sync::atomic::{AtomicUsize, Ordering};

use flaxative_core::voice::GpuKind;

use super::*;
use crate::rtc::pre_encoded::UnitEncoder;
use crate::selftest::{Failure, Measurement};

const HD60: EncoderConfig = EncoderConfig {
    width: 1920,
    height: 1080,
    fps: 60,
    bitrate_bps: 6_000_000,
};
const QHD60: EncoderConfig = EncoderConfig {
    width: 2560,
    height: 1440,
    fps: 60,
    bitrate_bps: 6_000_000,
};
const SMALL: EncoderConfig = EncoderConfig {
    width: 1280,
    height: 720,
    fps: 30,
    bitrate_bps: 3_000_000,
};

/// Two GPUs (the display one integrated), one transform each.
struct Fake {
    discover_delay: Duration,
    /// How long each self-test takes.
    test_delay: Duration,
    /// Keys whose self-test fails.
    failing: Vec<&'static str>,
    tests: AtomicUsize,
}

impl Fake {
    fn new() -> Self {
        Self {
            discover_delay: Duration::ZERO,
            test_delay: Duration::ZERO,
            failing: Vec::new(),
            tests: AtomicUsize::new(0),
        }
    }
}

fn gpu(id: &str, kind: GpuKind, display: bool) -> LocalGpu {
    LocalGpu {
        gpu: EncoderGpu {
            id: id.to_owned(),
            name: format!("GPU {id}"),
            kind,
            display,
            encoder: Some("mft".to_owned()),
        },
        render_node: None,
        luid: None,
        outputs: Vec::new(),
    }
}

fn candidate(gpu: &str, transform: &str) -> Candidate {
    Candidate {
        step: EncoderStep {
            key: format!("{gpu}/{transform}"),
            label: format!("{transform} on GPU {gpu}"),
            factory: Arc::new(|_| Err::<Box<dyn UnitEncoder>, _>("never opened".to_owned())),
        },
        gpu: gpu.to_owned(),
        adapter: format!("{gpu}:0001"),
        driver: "1.2.3.4".to_owned(),
        transform: transform.to_owned(),
        spec: None,
    }
}

impl Backend for Fake {
    fn discover(&self) -> Inventory {
        std::thread::sleep(self.discover_delay);
        Inventory {
            gpus: vec![
                gpu("8086", GpuKind::Integrated, true),
                gpu("10de", GpuKind::Discrete, false),
            ],
            candidates: vec![candidate("10de", "NV"), candidate("8086", "QSV")],
            details: crate::hwenc::Details::default(),
        }
    }

    fn self_test(&self, candidate: &Candidate, config: EncoderConfig) -> Verdict {
        self.tests.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(self.test_delay);
        let failures = if self.failing.contains(&candidate.step.key.as_str()) {
            vec![Failure::Bitrate {
                phase: "half frame rate",
                produced: 2_700_000,
                target: config.bitrate_bps,
            }]
        } else {
            Vec::new()
        };
        Verdict {
            measurement: Measurement {
                config: Some(config),
                ..Measurement::default()
            },
            failures,
        }
    }
}

fn manager(fake: Fake) -> (Manager, Arc<Fake>) {
    let fake = Arc::new(fake);
    (Manager::new(fake.clone(), None), fake)
}

/// Waits (bounded) until `done` holds.
fn eventually(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn labels(plan: &Plan) -> Vec<&str> {
    plan.steps.iter().map(|step| step.label.as_str()).collect()
}

/// Both verdicts at `config`'s class are known.
fn known(manager: &Manager, config: EncoderConfig) -> bool {
    let plan = manager.plan(config, None, Duration::from_millis(1));
    plan.steps.len() + plan.skipped.len() == 2
}

/// The first share goes to software at once while discovery and the self-tests run in the
/// background; the next share gets the encoders that passed, display GPU first.
#[test]
fn a_share_never_waits_and_the_next_one_gets_the_tested_encoders() {
    let (manager, fake) = manager(Fake {
        discover_delay: Duration::from_millis(300),
        ..Fake::new()
    });
    let started = Instant::now();
    let plan = manager.plan(HD60, None, Duration::from_millis(20));
    assert!(started.elapsed() < Duration::from_millis(250), "bounded");
    assert!(plan.steps.is_empty());
    assert!(plan.reason.unwrap().contains("not found yet"));
    eventually("both tested", || known(&manager, HD60));
    let plan = manager.plan(HD60, None, Duration::from_millis(20));
    // The integrated GPU drives the display: its encoder first (#857's rule).
    assert_eq!(labels(&plan), ["QSV on GPU 8086", "NV on GPU 10de"]);
    // Tested once per encoder and class.
    assert_eq!(fake.tests.load(Ordering::SeqCst), 2);
    // "Encoding GPU" picked: that one alone.
    let plan = manager.plan(HD60, Some("10de"), Duration::from_millis(20));
    assert_eq!(labels(&plan), ["NV on GPU 10de"]);
}

/// A share asking while an encoder's self-test runs does not queue that test again (#1542):
/// the encoder is tested once per class however many shares ask meanwhile.
#[test]
fn a_test_in_progress_is_not_started_again() {
    let (manager, fake) = manager(Fake {
        test_delay: Duration::from_millis(200),
        ..Fake::new()
    });
    manager.prepare(HD60);
    eventually("the first test started", || {
        fake.tests.load(Ordering::SeqCst) == 1
    });
    // Both asks fall inside the first test (200 ms): neither may queue it again.
    assert!(!known(&manager, HD60));
    manager.prepare(HD60);
    eventually("both tested", || known(&manager, HD60));
    assert_eq!(fake.tests.load(Ordering::SeqCst), 2);
}

#[test]
fn an_encoder_that_failed_its_test_is_skipped_with_its_reason() {
    let (manager, _fake) = manager(Fake {
        failing: vec!["8086/QSV"],
        ..Fake::new()
    });
    eventually("both tested", || known(&manager, HD60));
    let plan = manager.plan(HD60, None, Duration::from_millis(20));
    assert_eq!(labels(&plan), ["NV on GPU 10de"]);
    assert_eq!(plan.skipped.len(), 1);
    assert_eq!(plan.skipped[0].from, "QSV on GPU 8086");
    assert!(
        plan.skipped[0].reason.starts_with("self-test failed: FAIL"),
        "{:?}",
        plan.skipped
    );
    assert_eq!(plan.skipped[0].to.as_deref(), Some("NV on GPU 10de"));
}

#[test]
fn untested_sizes_are_tested_in_the_background_and_larger_passes_cover_smaller() {
    let (manager, fake) = manager(Fake::new());
    eventually("1440p tested", || known(&manager, QHD60));
    let verify = |config| {
        let mut verifier = manager.verifier();
        let step = candidate("10de", "NV").step;
        verifier(&step, config)
    };
    // 1080p60 and 720p30 are lower classes than 1440p60: covered, nothing tested.
    assert_eq!(verify(HD60), Ok(()));
    assert_eq!(verify(SMALL), Ok(()));
    assert_eq!(fake.tests.load(Ordering::SeqCst), 2);
    // A larger one is not: refused mid-share, tested in the background.
    let huge = EncoderConfig {
        width: 3840,
        height: 2160,
        ..QHD60
    };
    assert!(
        verify(huge)
            .unwrap_err()
            .contains("not self-tested at this size")
    );
    eventually("4K tested", || fake.tests.load(Ordering::SeqCst) == 4);
}

#[test]
fn an_encoder_given_up_mid_share_is_not_used_again() {
    let (manager, _fake) = manager(Fake::new());
    eventually("both tested", || known(&manager, HD60));
    manager.mark_broken("8086/QSV", "stream rejected: stall");
    let plan = manager.plan(HD60, None, Duration::from_millis(20));
    assert_eq!(labels(&plan), ["NV on GPU 10de"]);
    assert!(
        plan.skipped[0]
            .reason
            .contains("given up earlier in this run")
    );
    manager.mark_broken("10de/NV", "encoder error");
    assert!(!manager.any_passed());
    assert!(
        manager
            .plan(HD60, None, Duration::from_millis(20))
            .steps
            .is_empty()
    );
}

/// A discovery stuck in a driver counts as "no hardware encoder" once its timeout is past:
/// shares are never held by it.
#[test]
fn a_stuck_discovery_is_given_up() {
    let fake = Arc::new(Fake {
        discover_delay: Duration::from_secs(60),
        ..Fake::new()
    });
    let manager = Manager::with_timeout(fake, None, Duration::from_millis(100));
    manager.prepare(HD60);
    let started = Instant::now();
    assert!(manager.inventory(Duration::from_secs(5)).is_none());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    assert!(manager.gpus().is_empty());
    assert!(
        manager
            .plan(HD60, None, Duration::from_secs(5))
            .steps
            .is_empty()
    );
}

#[test]
fn verdicts_on_disk_spare_the_next_run_its_tests() {
    let dir = std::env::temp_dir().join(format!("fluxer-hwenc-manager-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = Store {
        path: dir.join("hardware-encoders.txt"),
        client: "test".to_owned(),
    };
    let first = Arc::new(Fake {
        failing: vec!["10de/NV"],
        ..Fake::new()
    });
    let manager = Manager::new(first.clone(), Some(store.clone()));
    eventually("tested", || known(&manager, HD60));
    eventually("saved", || store.load().entries().count() == 2);
    assert_eq!(first.tests.load(Ordering::SeqCst), 2);
    // The next run: the same verdicts, no test.
    let second = Arc::new(Fake::new());
    let manager = Manager::new(second.clone(), Some(store.clone()));
    eventually("known from disk", || known(&manager, HD60));
    let plan = manager.plan(HD60, None, Duration::from_millis(1));
    assert_eq!(labels(&plan), ["QSV on GPU 8086"]);
    assert_eq!(plan.skipped[0].from, "NV on GPU 10de");
    assert_eq!(second.tests.load(Ordering::SeqCst), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_listener_hears_of_a_pass() {
    let (manager, _fake) = manager(Fake::new());
    let heard = Arc::new(AtomicUsize::new(0));
    let count = heard.clone();
    manager.set_listener(Some(Arc::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
    })));
    manager.prepare(HD60);
    eventually("heard", || heard.load(Ordering::SeqCst) == 2);
}
