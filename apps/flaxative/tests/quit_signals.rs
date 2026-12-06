//! #1558: a quit signal that comes while nothing awaits `QuitSignals::next` is kept for the
//! next call, so a second Ctrl-C early in the shutdown is never lost. Its own test binary: the
//! signal is sent to this process.

#![cfg(unix)]

use std::time::Duration;

use flaxative::runtime::{QuitSignal, QuitSignals};

#[tokio::test]
async fn a_signal_nobody_awaits_yet_is_kept_for_the_next_call() {
    let mut signals = QuitSignals::new();
    let status = std::process::Command::new("kill")
        .args(["-HUP", &std::process::id().to_string()])
        .status()
        .expect("kill");
    assert!(status.success());
    // Delivered meanwhile, with nothing awaiting it.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let signal = tokio::time::timeout(Duration::from_secs(5), signals.next())
        .await
        .expect("the signal was kept");
    assert_eq!(signal, QuitSignal::HangUp);
    // Nothing more.
    assert!(
        tokio::time::timeout(Duration::from_millis(200), signals.next())
            .await
            .is_err()
    );
}
