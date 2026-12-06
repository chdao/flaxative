//! The WAV that WinRT's `SynthesizeTextToStreamAsync` returns: a RIFF/WAVE file of 16-bit PCM
//! (read aloud spec §7.5). Decoded without trusting a single length field.

use super::Pcm;

/// Why a WAV could not be read.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WavError {
    #[error("not a RIFF/WAVE file")]
    NotWav,
    #[error("the WAV has no fmt or data chunk")]
    Missing,
    #[error("unsupported WAV format (format {format}, {bits} bits, {channels} channels)")]
    Unsupported {
        format: u16,
        bits: u16,
        channels: u16,
    },
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// PCM16 RIFF/WAVE, any rate, 1 or 2 channels. A data chunk that claims more than the file
/// holds is read to the end of the file (streamed WAVs leave the size unset).
pub fn decode_wav(bytes: &[u8]) -> Result<Pcm, WavError> {
    if bytes.get(0..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err(WavError::NotWav);
    }
    let mut at = 12;
    let mut format: Option<(u16, u16, u32, u16)> = None;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32_at(bytes, at + 4).ok_or(WavError::Missing)? as usize;
        let body = at + 8;
        if id == b"fmt " {
            let tag = u16_at(bytes, body).ok_or(WavError::Missing)?;
            let channels = u16_at(bytes, body + 2).ok_or(WavError::Missing)?;
            let rate = u32_at(bytes, body + 4).ok_or(WavError::Missing)?;
            let bits = u16_at(bytes, body + 14).ok_or(WavError::Missing)?;
            // WAVE_FORMAT_PCM, or WAVE_FORMAT_EXTENSIBLE carrying PCM.
            if !matches!(tag, 1 | 0xfffe) || bits != 16 || !matches!(channels, 1 | 2) || rate == 0 {
                return Err(WavError::Unsupported {
                    format: tag,
                    bits,
                    channels,
                });
            }
            format = Some((tag, channels, rate, bits));
        } else if id == b"data" {
            let (_, channels, rate, _) = format.ok_or(WavError::Missing)?;
            let end = body.saturating_add(size).min(bytes.len());
            let data = bytes.get(body..end).unwrap_or(&[]);
            let (pairs, _) = data.as_chunks::<2>();
            let mut samples: Vec<i16> = pairs.iter().map(|b| i16::from_le_bytes(*b)).collect();
            samples.truncate(samples.len() / usize::from(channels) * usize::from(channels));
            return Ok(Pcm {
                rate,
                channels,
                samples,
            });
        }
        // Chunks are padded to an even size.
        at = body.saturating_add(size).saturating_add(size & 1);
    }
    Err(WavError::Missing)
}
