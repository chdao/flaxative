//! The WebRTC warm-up thread of a [`LiveKitRoom::warmed_up`] room never outlives the room
//! (#1367).
//!
//! That thread loads the GPU drivers (libwebrtc's factory with VAAPI and NVENC, Vulkan for the
//! codec probe). A test binary, or the client quit right after its start, whose `main`
//! returned while the thread was still at it crashed in `exit`: the drivers' destructors ran
//! on the main thread under the thread still loading them (SIGSEGV in the VAAPI driver,
//! `pure virtual method called` from LLVM's static constructors). The room now waits for its
//! thread when it goes, and `main` can wait for any left. A room that goes during the warm-up
//! does not wait for the codec probe as well: the thread skips it.
//!
//! One test in its own binary: no other room's warm-up runs in this process.

use flaxative_voice::{LiveKitRoom, wait_for_webrtc_warm_up, webrtc_codecs_probed};

/// The threads of this process named like the warm-up thread (Linux cuts names to 15 bytes).
#[cfg(target_os = "linux")]
fn warm_up_threads() -> usize {
    std::fs::read_dir("/proc/self/task")
        .expect("the process's threads")
        .filter_map(Result::ok)
        .filter_map(|task| std::fs::read_to_string(task.path().join("comm")).ok())
        .filter(|name| name.trim_end() == "fluxer-webrtc-i")
        .count()
}

#[test]
fn a_dropped_room_leaves_no_warm_up_thread_behind() {
    let room = LiveKitRoom::warmed_up();
    // The thread names itself once it runs; making the WebRTC runtime alone takes far longer.
    #[cfg(target_os = "linux")]
    {
        let started = std::time::Instant::now();
        while warm_up_threads() == 0 {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(5),
                "the warm-up never ran"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    drop(room);
    // Right after the drop: the thread is joined and the room's runtime dropped, so nothing of
    // the warm-up is counted any more.
    assert!(
        wait_for_webrtc_warm_up(std::time::Duration::ZERO),
        "the warm-up outlived its room"
    );
    // The room went while the runtime was being made: the probe was skipped.
    assert!(
        !webrtc_codecs_probed(),
        "the codec probe ran for a room that was gone"
    );
    // A joined thread can still be listed for a moment (its tid is cleared before the kernel
    // removes the task).
    #[cfg(target_os = "linux")]
    {
        let joined = std::time::Instant::now();
        while warm_up_threads() > 0 {
            assert!(
                joined.elapsed() < std::time::Duration::from_secs(1),
                "the warm-up thread outlived its room"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}
