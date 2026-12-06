//! Windows stream audio (`flaxative_capture::wasapi`, Screen share 15).
//!
//! `server_core_without_audio_is_an_error_not_a_panic` runs everywhere, CI included: off
//! Windows, below build 20348 or without a working audio service, `start` is an error.
//!
//! The real tests need Windows 10/11 (build 20348+) with an output device and run only with
//! `FLUXER_CAPTURE_TESTS=1`; otherwise they pass without doing anything:
//!
//! ```text
//! set FLUXER_CAPTURE_TESTS=1
//! cargo test -p flaxative-capture --test wasapi_real -- --test-threads=1 --nocapture
//! ```
//!
//! They play probe tones from WAV files: one from this process (`PlaySoundW`), the others
//! from PowerShell processes started through WMI, so they are not descendants of this
//! process (a child would fall inside the excluded tree), and listen for each tone's
//! frequency in what the capturer delivers.

use flaxative_capture::wasapi::{self, WasapiAudioCapturer};
use flaxative_capture::{AudioRule, CaptureError, StreamAudioCapturer};

#[test]
fn server_core_without_audio_is_an_error_not_a_panic() {
    let mut capturer = WasapiAudioCapturer::new();
    let result = capturer.start(&AudioRule::default(), std::process::id(), Box::new(|_| {}));
    match wasapi::unsupported_reason() {
        Some(reason) => {
            assert!(!wasapi::supported());
            assert!(!reason.is_empty());
            assert_eq!(result, Err(CaptureError::Unsupported(reason)));
        }
        // A build with process loopback: a machine without audio (the Server Core runner)
        // fails to activate, one with audio starts. Neither panics.
        None => {
            if result.is_ok() {
                assert_eq!(
                    capturer.start(&AudioRule::default(), std::process::id(), Box::new(|_| {})),
                    Err(CaptureError::AlreadyStarted)
                );
            }
        }
    }
    capturer.stop();
    capturer.stop();
    // A rule change with nothing running is accepted for later.
    assert_eq!(capturer.set_rule(&AudioRule::default()), Ok(()));
}

#[cfg(windows)]
mod real {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use flaxative_capture::wasapi::WasapiAudioCapturer;
    use flaxative_capture::{
        AppMatch, AudioMode, AudioRule, StreamAudioCapturer, StreamAudioFrame,
    };

    const LOW_HZ: f64 = 440.0;
    const HIGH_HZ: f64 = 1_000.0;

    fn enabled() -> bool {
        std::env::var("FLUXER_CAPTURE_TESTS").as_deref() == Ok("1")
    }

    /// A 16-bit 48 kHz stereo WAV of a sine at `hz`, half scale.
    fn write_tone(dir: &Path, hz: f64, seconds: f64) -> PathBuf {
        let path = dir.join(format!("tone-{hz}.wav"));
        let frames = (48_000.0 * seconds) as u32;
        let data_len = frames * 4;
        let mut wav = Vec::with_capacity(44 + data_len as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for n in 0..frames {
            let s =
                (16_384.0 * (std::f64::consts::TAU * hz * f64::from(n) / 48_000.0).sin()) as i16;
            wav.extend_from_slice(&s.to_le_bytes());
            wav.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(&path, wav).unwrap();
        path
    }

    /// A PowerShell process playing `wav` once, started through WMI (parent: WmiPrvSE, not
    /// us). Returns its pid; killed on drop.
    struct Player(u32);

    impl Player {
        fn start(wav: &Path) -> Player {
            let inner = format!(
                "powershell -NoProfile -WindowStyle Hidden -Command \
                 (New-Object Media.SoundPlayer '{}').PlaySync()",
                wav.display()
            );
            let script = format!(
                "(Invoke-CimMethod -ClassName Win32_Process -MethodName Create \
                 -Arguments @{{CommandLine=\"{inner}\"}}).ProcessId"
            );
            let out = Command::new("powershell")
                .args(["-NoProfile", "-Command", &script])
                .output()
                .unwrap();
            let pid: u32 = String::from_utf8_lossy(&out.stdout)
                .trim()
                .parse()
                .unwrap_or_else(|_| {
                    panic!("no pid from WMI: {}", String::from_utf8_lossy(&out.stderr))
                });
            Player(pid)
        }
    }

    impl Drop for Player {
        fn drop(&mut self) {
            let _ = Command::new("taskkill")
                .args(["/PID", &self.0.to_string(), "/T", "/F"])
                .output();
        }
    }

    /// This process plays `wav` in a loop until dropped.
    struct OwnPlayback;

    impl OwnPlayback {
        fn start(wav: &Path) -> OwnPlayback {
            use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_LOOP};
            use windows::core::HSTRING;
            let path = HSTRING::from(wav.as_os_str());
            // SAFETY: plain Win32 call; the file name is copied before it returns.
            let ok = unsafe { PlaySoundW(&path, None, SND_FILENAME | SND_ASYNC | SND_LOOP) };
            assert!(ok.as_bool(), "PlaySoundW failed");
            OwnPlayback
        }
    }

    impl Drop for OwnPlayback {
        fn drop(&mut self) {
            use windows::Win32::Media::Audio::{PlaySoundW, SND_FLAGS};
            use windows::core::PCWSTR;
            // SAFETY: a null sound stops the current one.
            unsafe {
                let _ = PlaySoundW(PCWSTR::null(), None, SND_FLAGS(0));
            }
        }
    }

    /// Captures `seconds` of stream audio under `rule`, excluding this process's tree, and
    /// returns the left channel as f64.
    fn capture(rule: &AudioRule, seconds: f64) -> Vec<f64> {
        let frames: Arc<Mutex<Vec<StreamAudioFrame>>> = Arc::default();
        let mut capturer = WasapiAudioCapturer::new();
        let sink_frames = frames.clone();
        capturer
            .start(
                rule,
                std::process::id(),
                Box::new(move |f| sink_frames.lock().unwrap().push(f)),
            )
            .unwrap();
        std::thread::sleep(Duration::from_secs_f64(seconds));
        capturer.stop();
        let frames = frames.lock().unwrap();
        assert!(!frames.is_empty(), "no stream audio frames at all");
        for f in frames.iter() {
            assert_eq!(f.samples.len(), 960);
        }
        frames
            .iter()
            .flat_map(|f| f.samples.chunks(2).map(|lr| f64::from(lr[0])))
            .collect()
    }

    /// Goertzel power of `hz` in `samples`, normalised by length.
    fn power(samples: &[f64], hz: f64) -> f64 {
        let k = std::f64::consts::TAU * hz / 48_000.0;
        let coeff = 2.0 * k.cos();
        let (mut s1, mut s2) = (0.0, 0.0);
        for &x in samples {
            let s0 = x + coeff * s1 - s2;
            s2 = s1;
            s1 = s0;
        }
        (s1 * s1 + s2 * s2 - coeff * s1 * s2) / (samples.len() as f64).powi(2)
    }

    #[test]
    fn system_mode_hears_other_process_not_self() {
        if !enabled() {
            return;
        }
        let dir = tempfile_dir();
        let _other = Player::start(&write_tone(&dir, LOW_HZ, 6.0));
        let _own = OwnPlayback::start(&write_tone(&dir, HIGH_HZ, 6.0));
        std::thread::sleep(Duration::from_millis(1_500));
        let samples = capture(&AudioRule::default(), 2.0);
        let (other, own) = (power(&samples, LOW_HZ), power(&samples, HIGH_HZ));
        eprintln!("other process {other:.1}, own playback {own:.1}");
        assert!(other > 1_000.0, "the other process's tone is missing");
        assert!(own * 100.0 < other, "own playback leaked into stream audio");
    }

    #[test]
    fn application_mode_hears_only_target() {
        if !enabled() {
            return;
        }
        let dir = tempfile_dir();
        let target = Player::start(&write_tone(&dir, LOW_HZ, 6.0));
        let _bystander = Player::start(&write_tone(&dir, HIGH_HZ, 6.0));
        std::thread::sleep(Duration::from_millis(1_500));
        let rule = AudioRule {
            mode: AudioMode::Applications(vec![AppMatch::Pid(target.0)]),
            ..AudioRule::default()
        };
        let samples = capture(&rule, 2.0);
        let (wanted, other) = (power(&samples, LOW_HZ), power(&samples, HIGH_HZ));
        eprintln!("target {wanted:.1}, bystander {other:.1}");
        assert!(wanted > 1_000.0, "the target's tone is missing");
        assert!(
            other * 100.0 < wanted,
            "another application leaked into stream audio"
        );
    }

    fn tempfile_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fluxer-wasapi-real-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
