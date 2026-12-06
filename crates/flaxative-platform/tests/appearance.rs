//! `appearance::AppearanceReader` (#1201, #1227) with the sources that read no desktop: the
//! fake (`--devserver`, tests) and the probe loop Windows' reduced-motion setting runs in,
//! here with a test's function. The portal reader is `appearance_bus.rs`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use flaxative_platform::appearance::fake::FakeAppearance;
use flaxative_platform::appearance::{AppearanceReader, Source};
use iced::theme::Mode;

#[test]
fn the_fake_reports_what_it_is_told() {
    let fake = FakeAppearance::default();
    let reader = AppearanceReader::start(Source::Fake(fake.clone()));
    assert!(reader.has_read());
    let scheme = reader.scheme().expect("the fake reports a scheme");
    let mut motion = reader.reduced_motion().expect("and reduced motion");
    assert_eq!(*scheme.borrow(), None);
    assert_eq!(*motion.borrow(), None);
    fake.set_scheme(Some(Mode::Light));
    fake.set_reduced_motion(Some(true));
    assert!(scheme.has_changed().expect("open"));
    assert_eq!(*scheme.borrow(), Some(Mode::Light));
    assert_eq!(*motion.borrow_and_update(), Some(true));
    // The same value again is no change.
    fake.set_reduced_motion(Some(true));
    assert!(!motion.has_changed().expect("open"));
    fake.set_reduced_motion(None);
    assert_eq!(*motion.borrow(), None);
    reader.stop();
}

#[test]
fn the_probe_reads_at_start_and_again_until_stopped() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    // Unknown, then off, then on from the third read on.
    let probe = move || match counted.fetch_add(1, Ordering::SeqCst) {
        0 => None,
        1 => Some(false),
        _ => Some(true),
    };
    let reader = AppearanceReader::start(Source::Probe {
        reduced_motion: Arc::new(probe),
        every: Duration::from_millis(20),
    });
    assert!(reader.scheme().is_none(), "the probe reports no scheme");
    let motion = reader.reduced_motion().expect("reduced motion");
    let deadline = Instant::now() + Duration::from_secs(10);
    while *motion.borrow() != Some(true) {
        assert!(Instant::now() < deadline, "the probe is read again");
        std::thread::sleep(Duration::from_millis(5));
    }
    reader.stop();
    let after = calls.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(calls.load(Ordering::SeqCst), after, "stopped");
}

#[test]
fn nothing_has_no_channels() {
    let reader = AppearanceReader::start(Source::Nothing);
    assert!(reader.scheme().is_none());
    assert!(reader.reduced_motion().is_none());
}
