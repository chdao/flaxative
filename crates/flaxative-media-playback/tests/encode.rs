//! Voice messages (plan Task 3): PCM to an AAC-LC `.m4a`, checked by decoding it again with
//! FFmpeg (this crate's) and with symphonia (`flaxative_audio::clip::decode`). Generated tones
//! and noise only: never a recording.

use std::f64::consts::TAU;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use flaxative_media_playback::encode::{
    EncodeError, Encoded, VOICE_CONTENT_TYPE, VOICE_MUXER, encode_voice,
};
use rsmpeg::avformat::{AVFormatContextInput, AVIOContextContainer, AVIOContextCustom};
use rsmpeg::avutil::AVMem;
use rsmpeg::ffi;

const RATE: usize = 48_000;

/// `seconds` of a sine at `freq` Hz and `peak` (full scale = 1).
fn tone(freq: f64, peak: f64, seconds: f64) -> Vec<i16> {
    let n = (seconds * RATE as f64).round() as usize;
    (0..n)
        .map(|i| (peak * 32_767.0 * (TAU * freq * i as f64 / RATE as f64).sin()) as i16)
        .collect()
}

/// `n` samples of LCG noise at half scale.
fn noise(n: usize, seed: u32) -> Vec<i16> {
    let mut state = seed;
    (0..n)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (((state >> 16) as i32 - 32_768) / 2) as i16
        })
        .collect()
}

/// Something like speech: noise in bursts of 150 ms to 400 ms, with gaps, over a room's
/// noise floor at about −46 dBFS (a microphone never delivers digital silence; over true
/// silence the codec's spreading of a burst's edge into the next 100 ms is all a point sees,
/// and the square root of the waveform magnifies it).
fn speechlike(seconds: f64) -> Vec<i16> {
    let n = (seconds * RATE as f64) as usize;
    let noise = noise(n, 99);
    let floor = self::noise(n, 7);
    let mut state = 5u32;
    let mut out: Vec<i16> = floor.iter().map(|&s| s / 100).collect();
    let mut i = 0;
    while i < n {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let burst = 7_200 + (state >> 16) as usize % 12_000;
        let gap = 2_400 + (state >> 8) as usize % 9_600;
        let level = 0.2 + f64::from((state >> 4) % 80) / 100.0;
        for j in i..(i + burst).min(n) {
            out[j] = (f64::from(noise[j]) * level) as i16;
        }
        i += burst + gap;
    }
    out
}

/// A reader over `samples` that hands out at most `chunk` samples per call.
fn reader(samples: &[i16], chunk: usize) -> impl FnMut(&mut [i16]) -> io::Result<usize> + '_ {
    let mut at = 0;
    move |buf: &mut [i16]| {
        let n = buf.len().min(chunk).min(samples.len() - at);
        buf[..n].copy_from_slice(&samples[at..at + n]);
        at += n;
        Ok(n)
    }
}

fn encode(samples: &[i16]) -> (Vec<u8>, Encoded, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("voice-message-1764806400000.m4a");
    let encoded = encode_voice(&mut reader(samples, 700), &out).expect("encode");
    let bytes = std::fs::read(&out).unwrap();
    assert_eq!(encoded.bytes, bytes.len() as u64);
    (bytes, encoded, dir)
}

/// The top-level boxes of an MP4: (type, start, size).
fn top_boxes(data: &[u8]) -> Vec<([u8; 4], usize, usize)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos + 8 <= data.len() {
        let size = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
        let kind: [u8; 4] = data[pos + 4..pos + 8].try_into().unwrap();
        out.push((kind, pos, size));
        if size < 8 {
            break;
        }
        pos += size;
    }
    out
}

/// What FFmpeg says of the file's one stream.
#[derive(Debug)]
struct Probe {
    codec: ffi::AVCodecID,
    profile: i32,
    sample_rate: i32,
    channels: i32,
    /// In samples at the stream's rate.
    duration: i64,
}

fn probe(bytes: Vec<u8>) -> Probe {
    let data = Arc::new(Mutex::new((bytes, 0usize)));
    let seek_data = data.clone();
    let io = AVIOContextCustom::alloc_context(
        AVMem::new(64 * 1024),
        false,
        Vec::new(),
        Some(Box::new(move |_, buf: &mut [u8]| {
            let mut d = data.lock().unwrap_or_else(PoisonError::into_inner);
            let (bytes, pos) = &mut *d;
            let n = buf.len().min(bytes.len() - *pos);
            if n == 0 {
                return ffi::AVERROR_EOF;
            }
            buf[..n].copy_from_slice(&bytes[*pos..*pos + n]);
            *pos += n;
            n as i32
        })),
        None,
        Some(Box::new(move |_, offset: i64, whence: i32| {
            let mut d = seek_data.lock().unwrap_or_else(PoisonError::into_inner);
            let (bytes, pos) = &mut *d;
            let whence = whence & !(ffi::AVSEEK_FORCE as i32);
            let target = match whence as u32 {
                ffi::AVSEEK_SIZE => return bytes.len() as i64,
                0 => offset,
                1 => *pos as i64 + offset,
                2 => bytes.len() as i64 + offset,
                _ => return -1,
            };
            if target < 0 || target as usize > bytes.len() {
                return -1;
            }
            *pos = target as usize;
            target
        })),
    );
    let input = AVFormatContextInput::from_io_context(AVIOContextContainer::Custom(io))
        .expect("FFmpeg opens the file");
    let streams = input.streams();
    assert_eq!(streams.len(), 1);
    let stream = &streams[0];
    let par = stream.codecpar();
    let tb = stream.time_base;
    let duration =
        stream.duration * i64::from(par.sample_rate) * i64::from(tb.num) / i64::from(tb.den);
    Probe {
        codec: par.codec_id,
        profile: par.profile,
        sample_rate: par.sample_rate,
        channels: par.ch_layout.nb_channels,
        duration,
    }
}

/// The left channel of symphonia's decode (48 kHz stereo, both channels the same).
fn decode_left(bytes: &[u8]) -> Vec<i16> {
    let clip = flaxative_audio::clip::decode(bytes, Some(VOICE_CONTENT_TYPE)).expect("symphonia");
    clip.samples().iter().step_by(2).copied().collect()
}

fn rms(samples: &[i16]) -> f64 {
    let sum: f64 = samples
        .iter()
        .map(|&s| {
            let x = f64::from(s) / 32_768.0;
            x * x
        })
        .sum();
    (sum / samples.len().max(1) as f64).sqrt()
}

fn db(x: f64) -> f64 {
    20.0 * x.max(1e-9).log10()
}

/// The frequency of a tone from its rising zero crossings.
fn frequency(samples: &[i16]) -> f64 {
    let crossings = samples.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
    crossings as f64 / (samples.len() as f64 / RATE as f64)
}

#[test]
fn three_seconds_of_tone_round_trip() {
    // −6 dBFS.
    let input = tone(1000.0, 0.5, 3.0);
    let (bytes, encoded, _dir) = encode(&input);
    assert_eq!(encoded.duration_ms, 3000);

    let probe = probe(bytes.clone());
    assert_eq!(probe.codec, ffi::AV_CODEC_ID_AAC);
    assert_eq!(probe.profile, ffi::AV_PROFILE_AAC_LOW as i32, "AAC-LC");
    assert_eq!(probe.sample_rate, 48_000);
    assert_eq!(probe.channels, 1);
    assert!(
        (probe.duration - 144_000).abs() <= 1024,
        "duration {} samples",
        probe.duration
    );

    let decoded = decode_left(&bytes);
    assert!(
        (decoded.len() as i64 - 144_000).abs() <= 2048,
        "symphonia: {} samples",
        decoded.len()
    );
    // Away from the encoder's start-up and the end.
    let middle = &decoded[4_800..decoded.len() - 4_800];
    let f = frequency(middle);
    assert!((f - 1000.0).abs() < 50.0, "{f} Hz");
    let (a, b) = (db(rms(&input[4_800..139_200])), db(rms(middle)));
    assert!((a - b).abs() < 1.0, "input {a} dB, decoded {b} dB");
}

#[test]
fn moov_before_mdat() {
    let (bytes, _, _dir) = encode(&tone(440.0, 0.25, 1.0));
    let kinds: Vec<[u8; 4]> = top_boxes(&bytes).iter().map(|b| b.0).collect();
    assert_eq!(&kinds[0], b"ftyp");
    let moov = kinds.iter().position(|k| k == b"moov").expect("moov");
    let mdat = kinds.iter().position(|k| k == b"mdat").expect("mdat");
    assert!(moov < mdat, "{kinds:?}");
    // Still plays after the move: the chunk offsets were shifted.
    assert!(decode_left(&bytes).len() > 40_000);
}

#[test]
fn brand_follows_the_muxer() {
    assert_eq!(VOICE_MUXER, c"mp4");
    let (bytes, _, _dir) = encode(&tone(440.0, 0.25, 1.0));
    let (kind, start, _) = top_boxes(&bytes)[0];
    assert_eq!(&kind, b"ftyp");
    assert_eq!(&bytes[start + 8..start + 12], b"isom", "major brand");
}

#[test]
fn half_a_second_encodes() {
    let (bytes, encoded, _dir) = encode(&tone(440.0, 0.25, 0.5));
    assert_eq!(encoded.duration_ms, 500);
    let probe = probe(bytes);
    assert!((probe.duration - 24_000).abs() <= 1024, "{probe:?}");
}

#[test]
fn empty_input_is_empty_error() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("empty.m4a");
    let result = encode_voice(&mut reader(&[], 100), &out);
    assert!(matches!(result, Err(EncodeError::Empty)), "{result:?}");
    assert!(!out.exists(), "nothing is written");
}

#[test]
fn twenty_minutes_of_noise_under_15_mb() {
    let samples = noise(20 * 60 * RATE, 1238);
    let started = Instant::now();
    let (_, encoded, _dir) = encode(&samples);
    let took = started.elapsed();
    // Spec §14 asks for the time; a debug build is several times slower than release.
    println!(
        "20 minutes of noise: {} bytes in {:.1} s",
        encoded.bytes,
        took.as_secs_f64()
    );
    assert!(encoded.bytes < 15_000_000, "{} bytes", encoded.bytes);
    assert_eq!(encoded.duration_ms, 20 * 60 * 1000);
}

#[test]
fn waveform_from_pcm_matches_waveform_from_decoded() {
    use flaxative_audio::voice_note::waveform;
    let input = speechlike(4.2);
    let (bytes, _, _dir) = encode(&input);
    let decoded = decode_left(&bytes);
    let from_pcm = waveform(&input, 48_000);
    // The decoded file may still hold the encoder's priming (1024 samples) and its padding:
    // the spec (§5.5) counts that as part of the difference. Compare at the best alignment.
    let best = [0usize, 1024, 2048]
        .into_iter()
        .filter(|&offset| offset + input.len() <= decoded.len())
        .map(|offset| {
            let from_file = waveform(&decoded[offset..offset + input.len()], 48_000);
            assert_eq!(from_file.len(), from_pcm.len());
            from_pcm
                .iter()
                .zip(&from_file)
                .map(|(&a, &b)| a.abs_diff(b))
                .max()
                .unwrap_or(0)
        })
        .min()
        .expect("the decoded file is at least as long as the input");
    assert!(best <= 8, "the waveforms differ by {best} at most");
    assert_eq!(from_pcm.len(), 42);
}

#[cfg(unix)]
#[test]
fn file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("private.m4a");
    encode_voice(&mut reader(&tone(440.0, 0.25, 0.6), 4096), &out).unwrap();
    let mode = std::fs::metadata(&out).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

#[test]
fn errors_name_no_path() {
    let dir = tempfile::tempdir().unwrap();
    // A directory that does not exist: the write fails.
    let out = dir.path().join("secret-folder-name").join("voice.m4a");
    let error = encode_voice(&mut reader(&tone(440.0, 0.25, 0.6), 4096), &out).unwrap_err();
    for text in [format!("{error}"), format!("{error:?}")] {
        assert!(!text.contains("secret"), "{text}");
        assert!(!text.contains(&*dir.path().to_string_lossy()), "{text}");
    }
    assert!(matches!(error, EncodeError::Io(io::ErrorKind::NotFound)));
    let read_error = encode_voice(
        &mut |_: &mut [i16]| Err(io::Error::other("secret-folder-name")),
        &dir.path().join("x.m4a"),
    )
    .unwrap_err();
    assert!(!format!("{read_error:?}").contains("secret"));
}
