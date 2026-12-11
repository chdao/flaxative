//! The last two sections of the page: "Soundboard"
//! (`fork:fluxer_app/src/features/user/components/modals/tabs/components/
//! SoundboardSettingsSection.tsx`) and "Voice channels" (`UserVoiceTab.tsx:741-753`). The
//! "Entrance sound" section before them is [`super::entrance`].

use flaxative_core::voice::{MAX_SOUNDBOARD_VOLUME, VoiceSettingChange, VoiceSettings};
use flaxative_i18n::{msg, t};
use iced::widget::column;

use super::{Message, percent_slider, section, switch};
use crate::Element;
use crate::theme::DARK;

/// The sections' titles (`VOICE_SOUNDBOARD_DESCRIPTOR`).
pub const TITLE: &str = msg!("Soundboard");
pub const CHANNELS_TITLE: &str = msg!("Voice channels");
/// The sections' rows (`VoiceVideoTab.tsx`); the settings search finds them by these too
/// (#1252).
pub const PLAY_SOUNDS: &str = msg!("Play soundboard sounds");
pub const PLAY_SOUNDS_DESCRIPTION: &str =
    msg!("Hear sounds that people play from the soundboard in your voice channel.");
pub const VOLUME: &str = msg!("Soundboard volume");
pub const CONNECTION_IDS: &str = msg!("Show connection IDs");
pub const CONNECTION_IDS_DESCRIPTION: &str = msg!(
    "Show the ID of each voice connection next to people in calls and in voice channels. With it off, each device is named by its type instead."
);

/// What the soundboard section shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundboardModel {
    /// "Play soundboard sounds".
    pub enabled: bool,
    /// "Soundboard volume", 0–100 %.
    pub volume: u8,
}

/// Computes the soundboard section from the voice settings.
#[must_use]
pub fn model(settings: &VoiceSettings) -> SoundboardModel {
    SoundboardModel {
        enabled: settings.soundboard_sounds_enabled,
        volume: settings.soundboard_volume,
    }
}

/// Draws "Soundboard".
pub fn view<'a>(model: &SoundboardModel) -> Element<'a, Message> {
    let content = column![
        switch(
            t(PLAY_SOUNDS),
            Some(t(PLAY_SOUNDS_DESCRIPTION)),
            model.enabled,
            |enabled| Message::Set(VoiceSettingChange::SoundboardSoundsEnabled(enabled)),
        ),
        percent_slider(t(VOLUME), model.volume, MAX_SOUNDBOARD_VOLUME, |volume| {
            Message::Set(VoiceSettingChange::SoundboardVolume(volume))
        },),
    ]
    .spacing(DARK.spacing.s4);
    section(t(TITLE), None, Some(content.into()))
}

/// Draws "Voice channels".
pub fn channels_view<'a>(show_connection_id: bool) -> Element<'a, Message> {
    section(
        t(CHANNELS_TITLE),
        None,
        Some(switch(
            t(CONNECTION_IDS),
            Some(t(CONNECTION_IDS_DESCRIPTION)),
            show_connection_id,
            |show| Message::Set(VoiceSettingChange::ShowConnectionId(show)),
        )),
    )
}
