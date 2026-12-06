//! The system voice (read aloud plan Task 9): eSpeak NG's voices for Fluxer's locales, the
//! speed, synthesis with the pinned data (`FLUXER_ESPEAK_NG_DIR`), and the WAV decoder of
//! WinRT's output.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use flaxative_speech::espeak::{Espeak, Flow};
use flaxative_speech::system::{WavError, decode_wav, espeak_speak, espeak_voice_for, espeak_wpm};

/// The voices spike §4.3 found broken: none.
const EXPECTED_SILENT: &[&str] = &[];

fn espeak() -> &'static Espeak {
    let dir = std::env::var_os("FLUXER_ESPEAK_NG_DIR").expect(
        "FLUXER_ESPEAK_NG_DIR: run under `cargo xtask ci` or `eval \"$(cargo xtask espeak-ng env)\"`",
    );
    Espeak::init(&PathBuf::from(dir)).expect("eSpeak NG initialises")
}

fn rms(samples: &[i16]) -> f64 {
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / samples.len().max(1) as f64).sqrt() / 32768.0
}

/// Fluxer's 34 locales and a short native word each (spike §4.3's table).
const LOCALES: [(&str, &str, &str); 34] = [
    ("ar", "ar", "مرحبا"),
    ("bg", "bg", "Здравей"),
    ("cs", "cs", "Ahoj"),
    ("da", "da", "Hej"),
    ("de", "de", "Hallo"),
    ("el", "el", "Γεια σου"),
    ("en-GB", "en", "Hello"),
    ("en-US", "en-us", "Hello"),
    ("es-419", "es-419", "Hola"),
    ("es-ES", "es", "Hola"),
    ("fi", "fi", "Hei"),
    ("fr", "fr", "Bonjour"),
    ("he", "he", "שלום"),
    ("hi", "hi", "नमस्ते"),
    ("hr", "hr", "Bok"),
    ("hu", "hu", "Szia"),
    ("id", "id", "Halo"),
    ("it", "it", "Ciao"),
    ("ja", "ja", "こんにちは"),
    ("ko", "ko", "안녕하세요"),
    ("lt", "lt", "Labas"),
    ("nl", "nl", "Hallo"),
    ("no", "nb", "Hei"),
    ("pl", "pl", "Cześć"),
    ("pt-BR", "pt-br", "Olá"),
    ("ro", "ro", "Bună"),
    ("ru", "ru", "Привет"),
    ("sv-SE", "sv", "Hej"),
    ("th", "th", "สวัสดี"),
    ("tr", "tr", "Merhaba"),
    ("uk", "uk", "Привіт"),
    ("vi", "vi", "Xin chào"),
    ("zh-CN", "cmn", "你好"),
    ("zh-TW", "cmn", "你好"),
];

#[test]
fn every_fluxer_locale_maps() {
    for (locale, voice, _) in LOCALES {
        assert_eq!(espeak_voice_for(locale), voice, "{locale}");
    }
    assert_eq!(espeak_voice_for("EN_gb"), "en");
    assert_eq!(espeak_voice_for("en"), "en-us");
    assert_eq!(espeak_voice_for("en-AU"), "en-us");
    assert_eq!(espeak_voice_for("fr-CA"), "fr");
    assert_eq!(espeak_voice_for("xx"), "en-us");
    assert_eq!(espeak_voice_for(""), "en-us");
}

#[test]
fn wpm_formula() {
    assert_eq!(espeak_wpm(0.1), 80);
    assert_eq!(espeak_wpm(1.0), 175);
    assert_eq!(espeak_wpm(1.5), 263);
    assert_eq!(espeak_wpm(2.0), 350);
    assert_eq!(espeak_wpm(3.0), 450);
    assert_eq!(espeak_wpm(f64::NAN), 175);
}

#[test]
fn bonjour_in_french() {
    let espeak = espeak();
    let pcm = espeak_speak(espeak, "fr", 1.0, "bonjour", &AtomicBool::new(false)).unwrap();
    assert_eq!(pcm.rate, espeak.sample_rate());
    assert_eq!(pcm.channels, 1);
    assert!(pcm.seconds() >= 0.2, "{} s", pcm.seconds());
    assert!(rms(&pcm.samples) > 0.01);
}

#[test]
fn every_packaged_voice_speaks() {
    let espeak = espeak();
    for (locale, voice, word) in LOCALES {
        let pcm = espeak_speak(espeak, locale, 1.0, word, &AtomicBool::new(false)).unwrap();
        if EXPECTED_SILENT.contains(&voice) {
            continue;
        }
        assert!(
            pcm.seconds() > 0.1 && rms(&pcm.samples) > 0.01,
            "{locale} ({voice}) is silent"
        );
    }
}

#[test]
fn abort_stops_synthesis() {
    let espeak = espeak();
    let text = "This is a long sentence that keeps going for a good while, so that synthesis \
                takes many blocks and the abort has something to cut short.";
    let full = espeak_speak(espeak, "en-US", 1.0, text, &AtomicBool::new(false)).unwrap();
    let mut blocks = 0;
    let mut kept = 0;
    let mut out = |block: &[i16]| {
        blocks += 1;
        kept += block.len();
        if blocks == 1 {
            Flow::Abort
        } else {
            Flow::Continue
        }
    };
    espeak.synth("en-us", 175, text, &mut out).unwrap();
    assert_eq!(blocks, 1);
    assert!(kept < full.samples.len());

    let abort = AtomicBool::new(true);
    let short = espeak_speak(espeak, "en-US", 1.0, text, &abort).unwrap();
    assert!(short.samples.len() < full.samples.len());
    abort.store(false, Ordering::Relaxed);
}

fn wav(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
    let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"LIST");
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(b"abc\0");
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&data);
    out
}

#[test]
fn decode_wav_cases() {
    let mono = decode_wav(&wav(22_050, 1, &[1, -2, 3])).unwrap();
    assert_eq!(
        (mono.rate, mono.channels, mono.samples.clone()),
        (22_050, 1, vec![1, -2, 3])
    );
    let stereo = decode_wav(&wav(16_000, 2, &[1, 2, 3, 4])).unwrap();
    assert_eq!(
        (stereo.rate, stereo.channels, stereo.samples.len()),
        (16_000, 2, 4)
    );
    // A data chunk claiming more than the file holds is read to the end.
    let mut streamed = wav(16_000, 1, &[5, 6]);
    let at = streamed.len() - 8;
    streamed[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(decode_wav(&streamed).unwrap().samples, vec![5, 6]);
    let full = wav(22_050, 1, &[1, 2]);
    assert_eq!(decode_wav(&full[..20]).unwrap_err(), WavError::Missing);
    assert_eq!(decode_wav(b"RIFX").unwrap_err(), WavError::NotWav);
    assert_eq!(decode_wav(&[]).unwrap_err(), WavError::NotWav);
    for cut in 0..full.len() {
        let _ = decode_wav(&full[..cut]);
    }
}

#[cfg(windows)]
#[test]
fn winrt_speaks_english() {
    // Windows Server Core (the CI runner) has no WinRT speech synthesizer: `has_voice` is
    // false there (0x80040154, class not registered), and read aloud uses eSpeak NG instead.
    if !flaxative_speech::system::winrt::has_voice("en-US") {
        eprintln!("no WinRT English voice on this Windows: skipping");
        return;
    }
    let pcm = flaxative_speech::system::winrt::speak("en-US", 1.0, "hello").unwrap();
    assert!(!pcm.samples.is_empty());
}
