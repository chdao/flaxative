//! Voice messages, the pure parts (plan Task 1): the waveform against the original's output,
//! the live amplitude, the mono mix-down and the spool.

use std::path::{Path, PathBuf};

use flaxative_audio::Frame;
use flaxative_audio::voice_note::meter::modal_amplitude;
use flaxative_audio::voice_note::spool::{SpoolReader, SpoolWriter};
use flaxative_audio::voice_note::{
    MAX_POINTS, WaveformBuilder, duration_seconds, to_mono, waveform,
};
use proptest::prelude::*;

// ---------------------------------------------------------------------------------------
// The fixtures: `tools/voice-note/waveform-fixtures.mjs` (the original's code under node).
// ---------------------------------------------------------------------------------------

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/voice_note/waveform")
}

/// The raw text of `"key": <value>` in a flat fixture (our own format: numbers, strings and
/// one nested object without nesting of its own).
fn field<'a>(json: &'a str, key: &str) -> &'a str {
    let needle = format!("\"{key}\":");
    let at = json
        .find(&needle)
        .unwrap_or_else(|| panic!("no {key} in fixture"));
    let rest = json[at + needle.len()..].trim_start();
    let end = rest.find([',', '\n', '}']).unwrap_or(rest.len());
    rest[..end].trim()
}

fn number(json: &str, key: &str) -> f64 {
    field(json, key).parse().expect("a number")
}

fn string(json: &str, key: &str) -> String {
    field(json, key).trim_matches('"').to_owned()
}

/// The same generators as the fixture script (plan Decision 6): integer-only.
fn generate(input: &str) -> Vec<i16> {
    let kind = string(input, "kind");
    let n = number(input, "len") as usize;
    let mut out = vec![0i16; n];
    match kind.as_str() {
        "silence" => {}
        "square" => {
            let half = number(input, "period") as usize / 2;
            let amp = number(input, "amp") as i16;
            for (i, s) in out.iter_mut().enumerate() {
                *s = if (i / half).is_multiple_of(2) {
                    amp
                } else {
                    -amp
                };
            }
        }
        "ramp" => {
            let amp = number(input, "amp") as i64;
            for (i, s) in out.iter_mut().enumerate() {
                let m = (amp * i as i64 / n as i64) as i16;
                *s = if i % 2 == 0 { m } else { -m };
            }
        }
        "lcg" => {
            let mut state = number(input, "seed") as u32;
            for (i, s) in out.iter_mut().enumerate() {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (state >> 16) as i32 - 32_768;
                let k = ((i / 4800) % 10) as i32 + 1;
                *s = ((noise * k) / 10) as i16;
            }
        }
        other => panic!("unknown generator {other}"),
    }
    out
}

/// Standard base64, padded (`btoa`).
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[test]
fn waveform_matches_the_original() {
    let mut files: Vec<_> = std::fs::read_dir(fixture_dir())
        .expect("fixtures/voice_note/waveform")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    assert!(files.len() >= 9, "the fixture script writes nine cases");
    for path in files {
        let json = std::fs::read_to_string(&path).expect("fixture");
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let input_at = json.find("\"input\":").expect("input");
        let input_end = json[input_at..].find('}').expect("input end") + input_at;
        let input = &json[input_at..=input_end];
        let samples = generate(input);
        let rate = number(&json, "sample_rate") as u32;
        let start_s = number(&json, "start_s");
        let end_s = number(&json, "end_s");
        let start = ((start_s * f64::from(rate)).floor() as usize).min(samples.len());
        let end = ((end_s * f64::from(rate)).ceil() as usize)
            .min(samples.len())
            .max(start);
        let slice = &samples[start..end];
        let bytes = waveform(slice, rate);
        assert_eq!(
            bytes.len(),
            number(&json, "points") as usize,
            "{name}: points"
        );
        assert_eq!(
            base64(&bytes),
            string(&json, "waveform"),
            "{name}: waveform"
        );
        // In blocks, as the runtime streams a spool into the encoder (review finding 4).
        for block in [1, 7, 4800, 65_536] {
            let mut builder = WaveformBuilder::new(slice.len() as u64, rate);
            for part in slice.chunks(block) {
                builder.push(part);
            }
            assert_eq!(builder.finish(), bytes, "{name}: in blocks of {block}");
        }
        assert_eq!(
            duration_seconds(slice.len() as u64, rate),
            number(&json, "duration") as u32,
            "{name}: duration"
        );
    }
}

#[test]
fn silence_and_square_are_flat() {
    assert!(
        waveform(&vec![0; 48_000 * 3], 48_000)
            .iter()
            .all(|&b| b == 0)
    );
    let square: Vec<i16> = (0..96_000)
        .map(|i| if (i / 24) % 2 == 0 { 16_384 } else { -16_384 })
        .collect();
    assert!(waveform(&square, 48_000).iter().all(|&b| b == 255));
}

#[test]
fn point_count_rule() {
    let points = |samples: usize| waveform(&vec![100; samples], 48_000).len();
    assert_eq!(points(2_400), 1, "0.05 s");
    assert_eq!(points(97_920), 21, "2.04 s");
    assert_eq!(points(1_228_800), 256, "25.6 s");
    assert_eq!(points(48_000 * 1200), 256, "1200 s");
    assert_eq!(points(0), 1, "empty");
    assert_eq!(MAX_POINTS, 256);
}

#[test]
fn duration_rounds_and_is_at_least_one() {
    assert_eq!(duration_seconds(0, 48_000), 1);
    assert_eq!(duration_seconds(19_200, 48_000), 1, "0.4 s");
    assert_eq!(duration_seconds(120_000, 48_000), 3, "2.5 s");
    assert_eq!(duration_seconds(144_000, 48_000), 3);
}

#[test]
fn modal_amplitude_caps() {
    assert_eq!(modal_amplitude(&[0; 1024]), 0.0);
    assert_eq!(modal_amplitude(&[]), 0.0);
    // A square of ±a has an RMS of a.
    let square = |rms: f64| -> Vec<i16> {
        let a = (rms * 32_768.0).round() as i16;
        (0..1024).map(|i| if i % 2 == 0 { a } else { -a }).collect()
    };
    assert!((modal_amplitude(&square(0.2)) - 0.5).abs() < 1e-3);
    assert_eq!(modal_amplitude(&square(0.5)), 1.0);
}

#[test]
fn to_mono_averages_stereo() {
    let stereo = Frame {
        samples: vec![100, 300, -32_768, -32_768, 32_767, -32_768],
        channels: 2,
    };
    assert_eq!(to_mono(&stereo), vec![200, -32_768, 0]);
    let mono = Frame::mono(vec![1, 2, 3]);
    assert_eq!(to_mono(&mono), vec![1, 2, 3]);
}

#[test]
fn spool_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("spool");
    let mut writer = SpoolWriter::create(&path).unwrap();
    let all: Vec<i16> = (0..1440).map(|i| (i * 7 - 5000) as i16).collect();
    for frame in all.chunks(480) {
        writer.write(frame).unwrap();
    }
    assert_eq!(writer.samples(), 1440);
    assert_eq!(writer.finish().unwrap(), 1440);
    let mut reader = SpoolReader::open(&path).unwrap();
    assert_eq!(reader.len(), 1440);
    assert_eq!(reader.read_range(0..1440).unwrap(), all);
    assert_eq!(reader.read_range(100..200).unwrap(), all[100..200]);
    assert_eq!(reader.read_range(1400..2000).unwrap(), all[1400..]);
    assert!(reader.read_range(2000..3000).unwrap().is_empty());
    let mut seen = Vec::new();
    reader
        .blocks(10..1010, 256, &mut |block| {
            assert!(block.len() <= 256);
            seen.extend_from_slice(block);
            Ok(())
        })
        .unwrap();
    assert_eq!(seen, all[10..1010]);

    let short = dir.path().join("short");
    let mut writer = SpoolWriter::create(&short).unwrap();
    writer.write(&[16_384, -32_768]).unwrap();
    writer.finish().unwrap();
    let peaks = SpoolReader::open(&short).unwrap().peaks(600).unwrap();
    assert_eq!(peaks.len(), 600);
    assert_eq!(peaks[0], 0.5);
    assert_eq!(peaks[1], 1.0);
    assert!(peaks[2..].iter().all(|&p| p == 0.0));
}

#[test]
fn spool_torn_last_sample_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("torn");
    std::fs::write(&path, vec![1u8; 2001]).unwrap();
    let mut reader = SpoolReader::open(&path).unwrap();
    assert_eq!(reader.len(), 1000);
    assert_eq!(reader.read_range(0..u64::MAX).unwrap().len(), 1000);
}

#[cfg(unix)]
#[test]
fn spool_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private");
    SpoolWriter::create(&path).unwrap().finish().unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert!(SpoolWriter::create(&path).is_err(), "create_new");
}

#[test]
fn spool_debug_hides_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secret-name");
    let mut writer = SpoolWriter::create(&path).unwrap();
    writer.write(&[1, 2, 3]).unwrap();
    let debug = format!("{writer:?}");
    assert_eq!(debug, "SpoolWriter(3 samples)");
    writer.finish().unwrap();
    let reader = SpoolReader::open(&path).unwrap();
    let debug = format!("{reader:?}");
    assert_eq!(debug, "SpoolReader(3 samples)");
    assert!(!debug.contains("secret"));
}

proptest! {
    #[test]
    fn waveform_never_panics_and_holds_its_rules(
        samples in proptest::collection::vec(any::<i16>(), 0..20_000),
        rate in 8_000u32..=96_000,
    ) {
        let bytes = waveform(&samples, rate);
        let duration = samples.len() as f64 / f64::from(rate);
        let expected = ((duration / 0.1).ceil() as usize).clamp(1, 256);
        prop_assert_eq!(bytes.len(), expected);
    }
}
