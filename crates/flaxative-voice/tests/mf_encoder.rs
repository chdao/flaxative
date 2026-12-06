//! The Windows hardware encoders against the real GPUs of a Windows machine (#229, #888): the
//! same check as `flaxative --check-hardware-encoder`, from a test.
//!
//! Windows only, behind the `mf-encoder` feature. It needs a GPU whose driver registers a
//! hardware H.264 encoder transform, so it is `#[ignore]`d and does nothing unless
//! `FLUXER_HW_ENCODER_TESTS=1`:
//!
//! ```text
//! $env:FLUXER_HW_ENCODER_TESTS=1
//! cargo test -p flaxative-voice --features mf-encoder --test mf_encoder -- --ignored --nocapture
//! ```
//!
//! The MediaFoundation plumbing itself (COM, `MFStartup`, a synchronous transform, the types,
//! the rate settings) runs on every Windows CI run in `flaxative-mf`'s `tests/software_mft.rs`.
#![cfg(all(windows, feature = "mf-encoder"))]

const ENABLE_ENV: &str = "FLUXER_HW_ENCODER_TESTS";

fn enabled() -> bool {
    std::env::var_os(ENABLE_ENV).is_some_and(|v| v == "1")
}

/// Every hardware encoder of the machine at 1080p60 and 1440p60: the report, and at least one
/// pass where a hardware transform exists.
#[test]
#[ignore = "needs a GPU with a hardware H.264 encoder; set FLUXER_HW_ENCODER_TESTS=1"]
fn the_hardware_encoders_pass_their_self_test() {
    if !enabled() {
        return;
    }
    let report = flaxative_voice::hwenc::check_report("test");
    let text = report.render();
    println!("{text}");
    if report.candidates.is_empty() {
        println!("no hardware H.264 encoder transform on this machine");
        return;
    }
    assert!(
        text.contains(": PASS"),
        "no hardware encoder passed its self-test:\n{text}"
    );
}
