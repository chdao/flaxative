//! The real Kokoro q8 model (read aloud spec §11.2), gated: CI does not download 92 MB. Run by a
//! person with the files Task 1 fetched:
//!
//!   FLUXER_KOKORO_MODEL=<model_quantized.onnx> FLUXER_KOKORO_VOICE=<af_heart.bin> \
//!     cargo test --release -p flaxative-speech --test kokoro_smoke -- --ignored --nocapture
//!
//! ONNX Runtime comes from `FLUXER_ORT_DYLIB` (`cargo xtask ci` sets it to the pinned library).

use std::path::PathBuf;
use std::time::Instant;

use flaxative_speech::espeak::Espeak;
use flaxative_speech::kokoro::session::{SAMPLE_RATE, Session, VoiceTable, init_runtime};
use flaxative_speech::kokoro::text::{Accent, phonemize, tokens};
use serde_json::Value;

const WAVEFORM: &str = include_str!("../../../fixtures/kokoro/waveform.json");
/// Charles's first-chunk rule (spec §14): at most about 70 characters.
const FIRST_CHUNK: &str = "Hello there! This is the natural voice of Flaxative, reading a message.";

/// A variable a person running these tests must set (once the model is given).
fn path(var: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(var).unwrap_or_else(|| panic!("{var} is not set")))
}

/// The model and voice files, or `None` (with a note) when they are not given: `cargo xtask ci`
/// runs every ignored test in its screenshot step, and ignored tests skip themselves there.
fn model_files() -> Option<(PathBuf, PathBuf)> {
    let model = std::env::var_os("FLUXER_KOKORO_MODEL");
    let voice = std::env::var_os("FLUXER_KOKORO_VOICE");
    match (model, voice) {
        (Some(model), Some(voice)) => Some((model.into(), voice.into())),
        _ => {
            eprintln!("FLUXER_KOKORO_MODEL or FLUXER_KOKORO_VOICE is not set: skipping");
            None
        }
    }
}

fn session() -> Option<(Session, VoiceTable)> {
    let (model, voice) = model_files()?;
    init_runtime(
        std::env::var_os("FLUXER_ORT_DYLIB")
            .map(PathBuf::from)
            .as_deref(),
    )
    .expect("ONNX Runtime loads");
    let session = Session::load(&model).expect("the model loads");
    let voice = VoiceTable::load(&voice).expect("the voice loads");
    Some((session, voice))
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

#[test]
#[ignore = "needs the Kokoro q8 model; FLUXER_KOKORO_MODEL=<path>"]
fn hello_there_sounds() {
    let fixture: Value = serde_json::from_str(WAVEFORM).unwrap();
    let ids: Vec<i64> = fixture["tokens"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_i64().unwrap())
        .collect();
    let expected = fixture["samples"].as_u64().unwrap() as f64;
    let Some((mut session, voice)) = session() else {
        return;
    };
    let wave = session
        .synth(&ids, voice.style(ids.len() - 2), 1.0)
        .unwrap();
    let length = wave.len() as f64;
    assert!(
        (length - expected).abs() <= expected * 0.1,
        "{length} samples, kokoro-js gives {expected}"
    );
    assert!(wave.iter().all(|s| s.is_finite()), "no NaN");
    assert!(rms(&wave) > 0.01, "RMS {}", rms(&wave));
}

#[test]
#[ignore = "needs the Kokoro q8 model; FLUXER_KOKORO_MODEL=<path>"]
fn uses_two_threads() {
    let Some((session, _)) = session() else {
        return;
    };
    assert_eq!(session.intra_threads(), 2);
}

fn timed(session: &mut Session, voice: &VoiceTable, text: &str) -> (f64, f64) {
    let dir = path("FLUXER_ESPEAK_NG_DIR");
    let espeak = Espeak::init(&dir).unwrap();
    let chunks = phonemize(espeak, text, Accent::Us).unwrap();
    let ids = tokens(&chunks[0]);
    let _ = session
        .synth(&ids, voice.style(ids.len() - 2), 1.0)
        .unwrap();
    let start = Instant::now();
    let wave = session
        .synth(&ids, voice.style(ids.len() - 2), 1.0)
        .unwrap();
    let took = start.elapsed().as_secs_f64();
    (took, wave.len() as f64 / f64::from(SAMPLE_RATE))
}

#[test]
#[ignore = "needs the Kokoro q8 model; FLUXER_KOKORO_MODEL=<path>"]
fn prints_rtf() {
    let Some((mut session, voice)) = session() else {
        return;
    };
    let (took, audio) = timed(
        &mut session,
        &voice,
        "This sentence takes about four seconds to say out loud, more or less.",
    );
    println!(
        "first audio {took:.3} s for {audio:.2} s of speech, RTF {:.3}",
        took / audio
    );
}

/// Charles's go condition (spec §7.1, §14): the first chunk of a message, at most ~70
/// characters, reaches first audio in ≤ 1.5 s at 2 threads (release build). Prints and checks.
#[test]
#[ignore = "needs the Kokoro q8 model; FLUXER_KOKORO_MODEL=<path>"]
fn prints_first_chunk_time() {
    let Some((mut session, voice)) = session() else {
        return;
    };
    let (took, audio) = timed(&mut session, &voice, FIRST_CHUNK);
    println!(
        "first chunk ({} chars): first audio {took:.3} s for {audio:.2} s, RTF {:.3}",
        FIRST_CHUNK.chars().count(),
        took / audio
    );
    if !cfg!(debug_assertions) {
        assert!(took <= 1.5, "first audio {took:.3} s");
    }
}
