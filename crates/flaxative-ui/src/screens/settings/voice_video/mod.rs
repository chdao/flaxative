//! Settings → Voice & video, the audio part
//! (`fork:fluxer_app/src/features/user/components/modals/tabs/UserVoiceTab.tsx:571-756`):
//! the sections of the original in its order ([`SECTIONS`]), each control bound to a voice
//! setting (`UserAction::SetVoiceSetting`) or a device action. The video section is its own
//! panel ([`screenshare`]): the camera group ([`camera`], Camera plan Task 15), then the
//! screen sharing group.
//!
//! - [`devices`]: "Input and output", the microphone and speakers dropdowns, and the
//!   stream output device under them (#933).
//! - "Volume": input and output, 0–200 %.
//! - [`processing`]: focused voice / direct input / custom, push-to-talk with its shortcut
//!   recorder and release delay, and the custom profile's controls.
//! - [`mic_test`]: the level meter and the start/stop button.
//! - [`entrance`]: "Entrance sound", the library of entrance sounds and their scopes.
//! - [`soundboard`]: "Soundboard" (only on an instance that has the soundboard, #1407) and
//!   "Voice channels".
//!
//! The overlay's settings are the third panel, [`overlay`] (Overlay plan Task 11): the
//! in-game voice overlay's switch, placement, contents, capture privacy and preview.

pub mod camera;
pub mod devices;
pub mod entrance;
pub mod mic_test;
pub mod overlay;
pub mod processing;
pub mod screenshare;
pub mod soundboard;

use flaxative_core::voice::{DeviceId, MAX_VOLUME_PERCENT, VoiceSettingChange};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use iced::widget::{Column, column, container, row, slider, text};
use iced::{Center, Fill, Padding, Pixels};

pub use self::devices::{
    DeviceOption, DevicePicker, DevicesModel, StreamDeviceOption, StreamDevicePicker,
};
pub use self::mic_test::MicTestModel;
pub use self::processing::{CustomModel, ProcessingModel, PttDetails, PttModel};
pub use self::soundboard::SoundboardModel;
use super::{BODY_LINE_HEIGHT, BODY_SIZE, border, section};
use crate::Element;
use crate::theme::DARK;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::palette;

/// "Volume" and its two sliders (`VoiceVideoTab.tsx`).
pub const VOLUME: &str = msg!("Volume");
pub const INPUT_VOLUME: &str = msg!("Input volume");
pub const OUTPUT_VOLUME: &str = msg!("Output volume");

/// The sections of the page, top to bottom, with the original's titles. "Soundboard" is
/// left out on an instance without the soundboard (#1407).
pub const SECTIONS: [&str; 7] = [
    devices::TITLE,
    VOLUME,
    processing::TITLE,
    mic_test::TITLE,
    entrance::TITLE,
    soundboard::TITLE,
    soundboard::CHANNELS_TITLE,
];

/// What the user did on the voice page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// A microphone was chosen.
    InputDevice(DeviceId),
    /// Speakers were chosen.
    OutputDevice(DeviceId),
    /// The stream output device was chosen; `None` is "Same as output device" (#933).
    StreamOutputDevice(Option<DeviceId>),
    /// A voice setting changed.
    Set(VoiceSettingChange),
    /// The mic test's play button.
    StartMicTest,
    /// The mic test's stop button.
    StopMicTest,
    /// A button of the push-to-talk notice (Desktop shell 37).
    SystemShortcuts(super::system_shortcuts::Message),
}

/// What the shell does about `message`: the store's action (or, for the push-to-talk
/// notice's Hyprland lines, the text to copy).
#[must_use]
pub fn update(message: Message) -> super::Outcome {
    let action = match message {
        Message::InputDevice(id) => UserAction::SetInputDevice(id),
        Message::OutputDevice(id) => UserAction::SetOutputDevice(id),
        Message::StreamOutputDevice(id) => UserAction::SetStreamOutputDevice(id),
        Message::Set(change) => UserAction::SetVoiceSetting(change),
        Message::StartMicTest => UserAction::StartMicTest,
        Message::StopMicTest => UserAction::StopMicTest,
        Message::SystemShortcuts(message) => return super::system_shortcuts::update(message),
    };
    super::Outcome::Action(action)
}

/// What the voice page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceVideoModel {
    pub devices: DevicesModel,
    /// 0–200 %.
    pub input_volume: u8,
    /// 0–200 %.
    pub output_volume: u8,
    pub processing: ProcessingModel,
    pub mic_test: MicTestModel,
    /// "Soundboard"; `None` on an instance without the soundboard (#1407).
    pub soundboard: Option<SoundboardModel>,
    /// "Show connection IDs".
    pub show_connection_id: bool,
}

/// Computes the voice page from the store.
#[must_use]
pub fn model(app: &App) -> VoiceVideoModel {
    let voice = &app.machine.voice;
    VoiceVideoModel {
        devices: devices::model(&app.voice, voice),
        input_volume: voice.settings.input_volume,
        output_volume: voice.settings.output_volume,
        processing: processing::model_for(app),
        mic_test: mic_test::model(voice),
        soundboard: app
            .session
            .soundboard
            .is_supported()
            .then(|| soundboard::model(&voice.settings)),
        show_connection_id: voice.settings.show_connection_id,
    }
}

/// Draws the voice page: its sections with a line between them, as the settings page puts
/// between its panels. The entrance sound section is computed with the screen's own state
/// ([`entrance::model`]); `images` holds the guild icons it shows.
pub fn view<'a>(
    model: &VoiceVideoModel,
    entrance: &entrance::EntranceSectionModel,
    images: Option<&crate::images::Images>,
) -> Element<'a, super::Message> {
    let voice = |content: Element<'a, Message>| content.map(super::Message::Voice);
    let sections: Vec<Element<'a, super::Message>> = [
        Some(voice(devices::view(&model.devices))),
        Some(voice(volume(model.input_volume, model.output_volume))),
        Some(voice(processing::view(&model.processing))),
        Some(voice(mic_test::view(&model.mic_test))),
        Some(entrance::view(entrance, images).map(super::Message::Entrance)),
        model
            .soundboard
            .as_ref()
            .map(|soundboard| voice(soundboard::view(soundboard))),
        Some(voice(soundboard::channels_view(model.show_connection_id))),
    ]
    .into_iter()
    .flatten()
    .collect();
    let last = sections.len().saturating_sub(1);
    let spacing = DARK.spacing;
    let mut page = Column::new();
    for (index, content) in sections.into_iter().enumerate() {
        if index > 0 {
            page = page.push(border());
        }
        // Each section is padded like a panel of the settings page; the page's own
        // padding is around the whole panel.
        let padding = Padding {
            top: if index > 0 { spacing.s6 } else { 0.0 },
            bottom: if index < last { spacing.s6 } else { 0.0 },
            ..Padding::ZERO
        };
        page = page.push(container(content).padding(padding));
    }
    page.width(Fill).into()
}

/// "Volume": input and output, 0–200 %, markers every 50.
fn volume<'a>(input: u8, output: u8) -> Element<'a, Message> {
    let content = column![
        percent_slider(t(INPUT_VOLUME), input, MAX_VOLUME_PERCENT, |value| {
            Message::Set(VoiceSettingChange::InputVolume(value))
        }),
        percent_slider(t(OUTPUT_VOLUME), output, MAX_VOLUME_PERCENT, |value| {
            Message::Set(VoiceSettingChange::OutputVolume(value))
        }),
    ]
    .spacing(DARK.spacing.s4);
    section(t(VOLUME), None, Some(content.into()))
}

/// A slider with its label above it and the value, in percent, on the right
/// (`.sliderLabelRow` and the original's `Slider` with `formatPercentage`).
pub(crate) fn percent_slider<'a>(
    label: &str,
    value: u8,
    max: u8,
    on_change: impl Fn(u8) -> Message + 'a,
) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    column![
        text(label.to_owned())
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM),
        row![
            slider(0..=max, value, on_change).width(Fill),
            text(format!("{value}%"))
                .size(BODY_SIZE)
                .width(48)
                .style(palette::text::secondary),
        ]
        .spacing(spacing.s3)
        .align_y(Center),
    ]
    .spacing(spacing.s2)
    .into()
}

/// A row with a label (and an optional description under it) on the left and a control on
/// the right, like the original's `CompactComboboxRow`.
pub(crate) fn control_row<'a, M: 'a>(
    label: &str,
    description: Option<&str>,
    control: Element<'a, M>,
) -> Element<'a, M> {
    let mut labels = column![
        text(label.to_owned())
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
    ]
    .spacing(DARK.spacing.s1)
    .width(Fill);
    if let Some(description) = description {
        labels = labels.push(
            text(description.to_owned())
                .size(BODY_SIZE - 1.0)
                .style(palette::text::secondary),
        );
    }
    row![labels, control]
        .spacing(DARK.spacing.s3)
        .align_y(Center)
        .into()
}

/// A switch of this page, with an optional description under its label.
pub(crate) fn switch<'a, M: 'a>(
    label: &str,
    description: Option<&str>,
    value: bool,
    on_toggle: impl Fn(bool) -> M + 'a,
) -> Element<'a, M> {
    let control = iced::widget::toggler(value).size(20).on_toggle(on_toggle);
    control_row(label, description, control.into())
}
