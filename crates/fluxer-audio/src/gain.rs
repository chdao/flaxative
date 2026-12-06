//! Volume percentages to linear gains, as the original computes them
//! (`fluxer_app/src/features/voice/utils/VoiceVolumeUtils.ts`).

/// Highest volume a slider can be set to, in percent.
pub const MAX_PERCENT: f32 = 200.0;

/// Gain at [`MAX_PERCENT`] on the per-user curve.
const MAX_GAIN: f32 = 4.0;

/// Exponent of the quiet half of the per-user curve: 0 % sits 1.2 decades below unity.
const QUIET_RANGE_EXPONENT: f32 = 1.2;

/// Clamp a volume to 0–200 %; a non-finite value is 100 % (`clampVoiceVolumePercent`).
fn clamp_percent(percent: f32) -> f32 {
    if percent.is_finite() {
        percent.clamp(0.0, MAX_PERCENT)
    } else {
        100.0
    }
}

/// Playback gain for a per-user (or per-connection, or output) volume of `percent`
/// (`boostedVoiceVolumePercentToTrackVolume`).
///
/// - up to 100 %: `10^(((p - 100) / 100) * 1.2)`, so 50 % is `10^-0.6` and the curve
///   approaches `10^-1.2` towards zero;
/// - above 100 %: `4^((p - 100) / 100)`, so 150 % is 2 and 200 % is 4;
/// - exactly 0 % is silence.
///
/// The user, connection and output volumes each go through this curve and are multiplied.
pub fn user_volume_gain(percent: f32) -> f32 {
    let clamped = clamp_percent(percent);
    if clamped == 0.0 {
        0.0
    } else if clamped <= 100.0 {
        10f32.powf((clamped - 100.0) / 100.0 * QUIET_RANGE_EXPONENT)
    } else {
        MAX_GAIN.powf((clamped - 100.0) / (MAX_PERCENT - 100.0))
    }
}

/// Linear gain for the microphone's input volume: 0–200 % is 0.0–2.0
/// (`inputVoiceVolumePercentToGain`).
pub fn percent(p: f32) -> f32 {
    clamp_percent(p) / 100.0
}
