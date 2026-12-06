//! eSpeak NG's own voice (read aloud spec §7.5, §8.1; Charles Q3): the voice for each of
//! Fluxer's locales, the speed as meSpeak sets it, and one chunk's synthesis.

use std::sync::atomic::{AtomicBool, Ordering};

use super::Pcm;
use crate::espeak::{Espeak, EspeakError, Flow};

/// The eSpeak NG voice of a Fluxer locale (spec §8.1's table, spike §4.3): case and `_`/`-`
/// do not matter; a region the table does not name falls back to its language; anything
/// unknown is `en-us`, as meSpeak's default key.
#[must_use]
pub fn espeak_voice_for(locale: &str) -> &'static str {
    let locale = locale.trim().replace('_', "-").to_ascii_lowercase();
    let exact = match locale.as_str() {
        "en-gb" => Some("en"),
        "es-419" => Some("es-419"),
        "pt-br" | "pt" => Some("pt-br"),
        "zh-cn" | "zh-tw" | "zh" | "cmn" => Some("cmn"),
        "no" | "nb" | "nb-no" | "no-no" => Some("nb"),
        _ => None,
    };
    if let Some(voice) = exact {
        return voice;
    }
    let language = locale.split('-').next().unwrap_or("");
    match language {
        "ar" => "ar",
        "bg" => "bg",
        "cs" => "cs",
        "da" => "da",
        "de" => "de",
        "el" => "el",
        "es" => "es",
        "fi" => "fi",
        "fr" => "fr",
        "he" => "he",
        "hi" => "hi",
        "hr" => "hr",
        "hu" => "hu",
        "id" => "id",
        "it" => "it",
        "ja" => "ja",
        "ko" => "ko",
        "lt" => "lt",
        "nl" => "nl",
        "pl" => "pl",
        "ro" => "ro",
        "ru" => "ru",
        "sv" => "sv",
        // Spike §4.3: eSpeak NG has a basic Thai voice; better than spelling Thai letters
        // with the English one.
        "th" => "th",
        "tr" => "tr",
        "uk" => "uk",
        "vi" => "vi",
        _ => "en-us",
    }
}

/// meSpeak's speed (`EspeakTtsFallback.ts:10-12, 66-70`): `round(175 × rate)` words per
/// minute, clamped to 80–450; a rate that is not a number is 1.0.
#[must_use]
pub fn espeak_wpm(rate: f64) -> u32 {
    let rate = if rate.is_finite() { rate } else { 1.0 };
    // Clamped into 80..=450 before the cast, so it always fits.
    (175.0 * rate).round().clamp(80.0, 450.0) as u32
}

/// One chunk (≤ 180 characters) in the eSpeak NG voice of `locale` at `rate`: mono samples at
/// [`Espeak::sample_rate`]. Setting `abort` stops it at the next block; what was made so far is
/// returned.
pub fn espeak_speak(
    espeak: &Espeak,
    locale: &str,
    rate: f64,
    text: &str,
    abort: &AtomicBool,
) -> Result<Pcm, EspeakError> {
    let mut samples = Vec::new();
    let mut out = |block: &[i16]| {
        samples.extend_from_slice(block);
        if abort.load(Ordering::Relaxed) {
            Flow::Abort
        } else {
            Flow::Continue
        }
    };
    espeak.synth(espeak_voice_for(locale), espeak_wpm(rate), text, &mut out)?;
    Ok(Pcm {
        rate: espeak.sample_rate(),
        channels: 1,
        samples,
    })
}
