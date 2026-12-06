//! WinRT's `Windows.Media.SpeechSynthesis.SpeechSynthesizer`, the Windows system voice (read
//! aloud spec §7.5). Runs on the speech runtime's `fluxer-tts` thread, which joins the
//! multithreaded apartment; every WinRT object is released when its Rust value drops, on every
//! path. Agents cannot run this: it compiles everywhere Windows is built, and Charles checks
//! it by hand (`docs/acceptance/read-aloud.md`).

use windows::Media::SpeechSynthesis::{SpeechSynthesizer, VoiceInformation};
use windows::Storage::Streams::DataReader;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::HSTRING;

use super::{Pcm, decode_wav};

/// What went wrong: an `HRESULT`, never the text.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WinRtError {
    #[error("WinRT speech failed ({0})")]
    Api(String),
    #[error("WinRT speech returned audio that is not 16-bit PCM")]
    Audio,
}

fn api(error: windows::core::Error) -> WinRtError {
    WinRtError::Api(format!("{:#010x}", error.code().0))
}

/// Joins the multithreaded apartment (idempotent; a thread already in another apartment
/// keeps it, which WinRT's speech also accepts).
fn enter_apartment() {
    // SAFETY: no reserved pointer; the result only says whether this thread was already set up.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

/// The language part of a BCP-47 tag, lower case (`fr-CA` → `fr`).
fn primary(tag: &str) -> String {
    tag.split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn voices() -> Result<Vec<(String, VoiceInformation)>, WinRtError> {
    let all = SpeechSynthesizer::AllVoices().map_err(api)?;
    let count = all.Size().map_err(api)?;
    let mut out = Vec::new();
    for index in 0..count {
        let voice = all.GetAt(index).map_err(api)?;
        let language = voice.Language().map_err(api)?.to_string();
        out.push((language, voice));
    }
    Ok(out)
}

/// The voice for `locale`, as `selectPreferredVoice` picks one: the exact language tag, else
/// the same language, else none (the default voice).
fn pick(locale: &str) -> Result<Option<VoiceInformation>, WinRtError> {
    let wanted = locale.replace('_', "-");
    let all = voices()?;
    if let Some((_, voice)) = all
        .iter()
        .find(|(language, _)| language.eq_ignore_ascii_case(&wanted))
    {
        return Ok(Some(voice.clone()));
    }
    let language = primary(&wanted);
    Ok(all
        .into_iter()
        .find(|(tag, _)| primary(tag) == language)
        .map(|(_, voice)| voice))
}

/// Whether an installed voice speaks the language of `locale` (else eSpeak NG speaks it).
#[must_use]
pub fn has_voice(locale: &str) -> bool {
    enter_apartment();
    let language = primary(locale);
    voices().is_ok_and(|all| all.iter().any(|(tag, _)| primary(tag) == language))
}

/// One chunk of `text` in the voice for `locale` at `rate` (clamped to 0.5–2.0;
/// `SpeakingRate` allows 0.5–6.0): the synthesizer's WAV, decoded.
pub fn speak(locale: &str, rate: f64, text: &str) -> Result<Pcm, WinRtError> {
    enter_apartment();
    let synthesizer = SpeechSynthesizer::new().map_err(api)?;
    if let Some(voice) = pick(locale)? {
        synthesizer.SetVoice(&voice).map_err(api)?;
    }
    let rate = if rate.is_finite() {
        rate.clamp(0.5, 2.0)
    } else {
        1.0
    };
    synthesizer
        .Options()
        .map_err(api)?
        .SetSpeakingRate(rate)
        .map_err(api)?;
    let stream = synthesizer
        .SynthesizeTextToStreamAsync(&HSTRING::from(text))
        .map_err(api)?
        .join()
        .map_err(api)?;
    let size = u32::try_from(stream.Size().map_err(api)?)
        .map_err(|_| WinRtError::Api("stream too large".to_owned()))?;
    let input = stream.GetInputStreamAt(0).map_err(api)?;
    let reader = DataReader::CreateDataReader(&input).map_err(api)?;
    let loaded = reader.LoadAsync(size).map_err(api)?.join().map_err(api)?;
    let mut bytes = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut bytes).map_err(api)?;
    decode_wav(&bytes).map_err(|_| WinRtError::Audio)
}
