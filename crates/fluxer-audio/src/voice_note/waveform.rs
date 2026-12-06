//! The attachment's `waveform`, as the original computes it.

/// At most this many points (`WAVEFORM_MAX_POINTS`, `VoiceMessageRecordingUtils.ts:19`).
pub const MAX_POINTS: usize = 256;

/// One point per this many seconds (`WAVEFORM_SAMPLE_INTERVAL_SECONDS`, :20).
const SAMPLE_INTERVAL_SECONDS: f64 = 0.1;

/// The waveform bytes of `samples` (mono, at `sample_rate`), as `buildWaveformBytes`
/// (`voice/utils/VoiceMessageRecordingUtils.ts:22-58`) over a channel whose samples are
/// `s / 32768` (an `AudioBuffer` of the same PCM):
///
/// ```text
/// points          = min(256, max(1, ceil(duration_s / 0.1)))
/// samplesPerPoint = max(1, floor(len / points))
/// rms[i]          = sqrt(mean(x²)) over [i·spp, min(len, i·spp + spp))   (0 when empty)
/// byte[i]         = max == 0 ? 0 : min(255, round(sqrt(clamp(rms[i]/max, 0, 1)) × 255))
/// ```
///
/// The sums are taken in `f64` in the same order as the original's JS numbers, so the
/// bytes are identical (the fixtures under `fixtures/voice_note/waveform` are the
/// original's output). The caller encodes them as base64 (standard alphabet, padded:
/// `btoa`). A rate of 0 is treated as one point.
pub fn waveform(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let mut builder = WaveformBuilder::new(samples.len() as u64, sample_rate);
    builder.push(samples);
    builder.finish()
}

/// [`waveform`] in one pass over blocks of the samples, without holding them (a voice
/// message of twenty minutes is 115 MB of PCM): `len` is the number of samples that will be
/// pushed. The bytes are those of [`waveform`] over the same samples.
#[derive(Debug, Clone)]
pub struct WaveformBuilder {
    per_point: u64,
    sums: Vec<f64>,
    counts: Vec<u64>,
    /// Samples pushed so far.
    at: u64,
}

impl WaveformBuilder {
    /// A builder for `len` samples at `sample_rate`.
    #[must_use]
    pub fn new(len: u64, sample_rate: u32) -> Self {
        let duration_s = if sample_rate == 0 {
            0.0
        } else {
            len as f64 / f64::from(sample_rate)
        };
        let wanted = (duration_s / SAMPLE_INTERVAL_SECONDS).ceil();
        let points = if wanted.is_finite() && wanted >= 1.0 {
            (wanted.min(MAX_POINTS as f64)) as usize
        } else {
            1
        };
        Self {
            per_point: (len / points as u64).max(1),
            sums: vec![0.0; points],
            counts: vec![0; points],
            at: 0,
        }
    }

    /// The next samples, in order.
    pub fn push(&mut self, samples: &[i16]) {
        for &s in samples {
            let point = self.at / self.per_point;
            self.at += 1;
            let Some(sum) = usize::try_from(point)
                .ok()
                .and_then(|point| self.sums.get_mut(point))
            else {
                // Past the last point's window: the original leaves the remainder out.
                continue;
            };
            // `Math.fround(s / 32768)`: exact in f32, promoted to a JS number.
            let x = f64::from(f32::from(s) / 32_768.0);
            *sum += x * x;
            self.counts[point as usize] += 1;
        }
    }

    /// The waveform bytes.
    #[must_use]
    pub fn finish(self) -> Vec<u8> {
        let magnitudes: Vec<f64> = self
            .sums
            .iter()
            .zip(&self.counts)
            .map(|(&sum, &count)| {
                if count > 0 {
                    (sum / count as f64).sqrt()
                } else {
                    0.0
                }
            })
            .collect();
        let max = magnitudes.iter().copied().fold(0.0f64, f64::max);
        if max <= 0.0 {
            return vec![0; magnitudes.len()];
        }
        magnitudes
            .iter()
            .map(|&m| {
                let normalised = (m / max).clamp(0.0, 1.0);
                // `Math.round` of a non-negative value: half up, which `round` also does there.
                (normalised.sqrt() * 255.0).round().min(255.0) as u8
            })
            .collect()
    }
}
