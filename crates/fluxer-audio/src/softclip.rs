//! The soft clipper at the end of the capture chain and on the playback sum
//! (`createVoiceSoftClipNode` in the original's `VoiceSharedAudioContext.ts`).

/// Level up to which a sample passes unchanged.
const KNEE: f32 = 0.8;

/// Soft-clip one sample: linear up to ±0.8, then a `tanh` shoulder that approaches but never
/// exceeds ±1.0. Not-a-number becomes silence.
pub fn soft_clip_sample(x: f32) -> f32 {
    if x.is_nan() {
        return 0.0;
    }
    let magnitude = x.abs();
    if magnitude <= KNEE {
        return x;
    }
    let over = (magnitude - KNEE) / (1.0 - KNEE);
    // `min` guards the last bit of rounding: the result is at most exactly 1.0.
    let shaped = (KNEE + (1.0 - KNEE) * over.tanh()).min(1.0);
    shaped.copysign(x)
}

/// Soft-clip a buffer in place so that no sample exceeds ±1.0. See [`soft_clip_sample`].
pub fn soft_clip(samples: &mut [f32]) {
    for sample in samples {
        *sample = soft_clip_sample(*sample);
    }
}
