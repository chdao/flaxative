//! The player's keys (`useMediaKeyboard.ts`): Space, K or the media key play and pause, J and
//! L seek ten seconds back and forward, ← and → five, ↑ and ↓ change the volume by 0.1
//! (`VOLUME_STEP`), M mutes, F toggles fullscreen, 0–9 seek to 0–90 %, Home and End to the
//! start and the end.
//!
//! Letters and digits are read from what the key types, so they follow the keyboard layout
//! as the original's `event.key` does; the other keys from the physical key.

use flaxative_core::UserAction;
use flaxative_core::chat::video::{VideoPlayerModel, VideoState, VideoTarget};
use iced::keyboard::key::Code;

/// `SEEK_STEP`, in milliseconds.
pub const SEEK_STEP_MS: i64 = 10_000;
/// `ARROW_SEEK_STEP`, in milliseconds.
pub const ARROW_SEEK_STEP_MS: i64 = 5_000;
/// `VOLUME_STEP`.
pub const VOLUME_STEP: f32 = 0.1;

/// What a key does to the player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shortcut {
    TogglePlay,
    /// Seek by this many milliseconds.
    SeekBy(i64),
    /// Change the volume by this much.
    Volume(f32),
    ToggleMute,
    ToggleFullscreen,
    /// Seek to this share of the duration, 0 to 100.
    SeekPercent(u8),
}

/// The shortcut of a key: `code` is the physical key, `text` what it types (without
/// Ctrl, Alt or the logo key held).
#[must_use]
pub fn shortcut(code: Code, text: Option<&str>) -> Option<Shortcut> {
    match code {
        Code::Space | Code::MediaPlayPause => return Some(Shortcut::TogglePlay),
        Code::ArrowLeft => return Some(Shortcut::SeekBy(-ARROW_SEEK_STEP_MS)),
        Code::ArrowRight => return Some(Shortcut::SeekBy(ARROW_SEEK_STEP_MS)),
        Code::ArrowUp => return Some(Shortcut::Volume(VOLUME_STEP)),
        Code::ArrowDown => return Some(Shortcut::Volume(-VOLUME_STEP)),
        Code::Home => return Some(Shortcut::SeekPercent(0)),
        Code::End => return Some(Shortcut::SeekPercent(100)),
        _ => {}
    }
    let mut chars = text?.chars();
    let key = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    Some(match key.to_ascii_lowercase() {
        ' ' | 'k' => Shortcut::TogglePlay,
        'j' => Shortcut::SeekBy(-SEEK_STEP_MS),
        'l' => Shortcut::SeekBy(SEEK_STEP_MS),
        'm' => Shortcut::ToggleMute,
        'f' => Shortcut::ToggleFullscreen,
        digit @ '0'..='9' => {
            let tenth = u8::try_from(digit.to_digit(10)?).ok()?;
            Shortcut::SeekPercent(tenth * 10)
        }
        _ => return None,
    })
}

/// What the store is told for `shortcut` on the player `model` of `target`.
#[must_use]
pub fn action(shortcut: Shortcut, model: &VideoPlayerModel, target: VideoTarget) -> UserAction {
    let id = model.id;
    match shortcut {
        Shortcut::TogglePlay => match model.state {
            VideoState::Loading | VideoState::Playing | VideoState::Buffering => {
                UserAction::PauseVideo(id)
            }
            VideoState::Paused | VideoState::Ended | VideoState::Failed(_) => {
                UserAction::PlayVideo(target)
            }
        },
        Shortcut::SeekBy(delta) => UserAction::SeekVideoBy { id, delta },
        Shortcut::Volume(step) => {
            // Rounded to the step, as the slider's values are.
            let volume = ((model.volume + step) * 100.0).round() / 100.0;
            UserAction::SetMediaVolume(volume.clamp(0.0, 1.0))
        }
        Shortcut::ToggleMute => UserAction::ToggleMediaMute,
        Shortcut::ToggleFullscreen => UserAction::ToggleVideoFullscreen(id),
        Shortcut::SeekPercent(percent) => UserAction::SeekVideoPercent { id, percent },
    }
}
