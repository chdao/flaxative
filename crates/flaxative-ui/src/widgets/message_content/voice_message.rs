//! The bars of a voice message's player (#635, voice messages spec §5.8; the original's
//! `channel/components/embeds/media/VoiceMessagePlayer.tsx:37-100`): the attachment's
//! `waveform` (base64 bytes, 0..=255 each) resampled to 32 bars, the played ones in the brand
//! colour, a press on a bar seeking there. Server data never panics the client: a waveform
//! that is not base64, is empty or is huge draws flat bars.

use base64::Engine as _;

/// `WAVEFORM_BAR_COUNT`.
pub const BAR_COUNT: usize = 32;
/// At most this many waveform bytes are decoded (the server's are at most 256).
const MAX_WAVEFORM_CHARS: usize = 4096;

/// The waveform's values, 0..=1 (`decodeWaveform`): `[]` for an empty or broken one.
#[must_use]
pub fn decode_waveform(b64: &str) -> Vec<f32> {
    if b64.is_empty() || b64.len() > MAX_WAVEFORM_CHARS {
        return Vec::new();
    }
    base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map(|bytes| bytes.iter().map(|&byte| f32::from(byte) / 255.0).collect())
        .unwrap_or_default()
}

/// `samples` as `bars` values (`resampleWaveform`, :67-87): copied when as many, padded with
/// 0 when fewer, else each bar the mean of its run up to `round((n + 1) × ratio)`.
#[must_use]
pub fn resample(samples: &[f32], bars: usize) -> Vec<f32> {
    if samples.len() == bars {
        return samples.to_vec();
    }
    if samples.len() < bars {
        let mut out = samples.to_vec();
        out.resize(bars, 0.0);
        return out;
    }
    #[allow(clippy::cast_precision_loss)]
    let ratio = samples.len() as f64 / bars as f64;
    let mut out = Vec::with_capacity(bars);
    let mut cursor = 0usize;
    while out.len() < bars {
        #[allow(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss
        )]
        let boundary = ((out.len() + 1) as f64 * ratio + 0.5).floor() as usize;
        let run = &samples
            [cursor.min(samples.len())..boundary.min(samples.len()).max(cursor.min(samples.len()))];
        #[allow(clippy::cast_precision_loss)]
        out.push(if run.is_empty() {
            0.0
        } else {
            run.iter().sum::<f32>() / run.len() as f32
        });
        cursor = boundary;
    }
    out
}

/// How many bars are played at `progress` (0..=1): `round(progress × bars)`, clamped.
#[must_use]
pub fn played_bars(progress: f32, bars: usize) -> usize {
    if bars == 0 || !progress.is_finite() {
        return 0;
    }
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    let played = (progress * bars as f32).round().max(0.0) as usize;
    played.min(bars)
}

/// A bar's height as a share of the bars' box: `(22 × clamp(v) + 2) / 24`.
#[must_use]
pub fn bar_height(value: f32) -> f32 {
    let value = if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    };
    (22.0 * value + 2.0) / 24.0
}

/// Where a press on bar `index` of `bars` seeks to, as a share of the length.
#[must_use]
pub fn seek_fraction(index: usize, bars: usize) -> f32 {
    #[allow(clippy::cast_precision_loss)]
    let fraction = index as f32 / bars.max(1) as f32;
    fraction.clamp(0.0, 1.0)
}
