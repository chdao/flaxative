//! Settings → Voice & video, the video section: the screen sharing group of the original's
//! `fork:fluxer_app/src/features/user/components/modals/tabs/UserVideoTab.tsx:307-428`
//! (state from `UserVideoTabState.ts`, dimensions from `UserVideoTab.module.css`), then the
//! "Advanced video settings" row that opens Advanced → Media. The camera group above it is
//! [`super::camera`] (Camera plan, Task 15).
//!
//! - "Screen share quality": 480p and 720p, and the premium resolutions where the instance
//!   has premium or the user the entitlement; disabled without the entitlement.
//! - The premium card, where the instance has premium and the user lacks the entitlement.
//! - "Frame rate": 15 and 30 FPS, 60 with the entitlement.
//! - The notes: premium frame rates, the instance's 720p30 limit, the preset that decides
//!   the quality, a saved quality the account cannot send.
//! - "Bitrate", with the entitlement only: "Automatic", then steps up to the instance's
//!   ceiling.
//!
//! Picking a quality is the stream settings menu's pick
//! ([`stream_settings_model`]): it switches to the custom mode.

use flaxative_core::voice::stream::{
    FRAME_RATES, FREE_MAX_FRAME_RATE, QualityPick, effective_frame_rate, entitlement,
    resolution_label, stream_settings_model,
};
use flaxative_core::voice::{ScreenshareResolution, StreamingMode, VoiceSettingChange};
use flaxative_core::{App, SettingsTab, UserAction};
use iced::widget::{Column, button, column, container, row, svg, text};
use iced::{Border, Center, Fill, Padding};

use super::camera::{self, CameraModel};
use super::control_row;
use crate::Element;
use crate::screens::settings::{BODY_SIZE, Choice, dropdown, section};
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};

/// The section's heading, as the settings skeleton names it.
pub const TITLE: &str = "Video";
/// `SCREEN_SHARE_QUALITY_DESCRIPTOR`.
pub const QUALITY_LABEL: &str = "Screen share quality";
/// The frame rate row.
pub const FRAME_RATE_LABEL: &str = "Frame rate";
/// `SCREEN_SHARE_BITRATE_DESCRIPTOR`.
pub const BITRATE_LABEL: &str = "Bitrate";
/// `SCREEN_SHARE_BITRATE_DESCRIPTION_DESCRIPTOR`.
pub const BITRATE_DESCRIPTION: &str = "With Automatic, the bitrate follows your resolution and \
     frame rate. Higher values keep fast motion sharper and use more upload bandwidth.";
/// The bitrate the client chooses (`AUTOMATIC_DESCRIPTOR`).
pub const AUTOMATIC: &str = "Automatic";
/// `ADVANCED_VIDEO_SETTINGS_DESCRIPTOR`.
pub const ADVANCED_LABEL: &str = "Advanced video settings";
/// `OPEN_ADVANCED_MEDIA_SETTINGS_DESCRIPTOR`.
pub const OPEN_ADVANCED: &str = "Open advanced media settings";
/// The premium product (`DEFAULT_PREMIUM_PRODUCT_NAME`; the instance's branding cannot
/// rename it yet).
pub const PREMIUM_PRODUCT: &str = "Plutonium";
/// The premium card's text (`UserVideoTab.tsx:325-330`).
pub const PREMIUM_DESCRIPTION: &str = "Share your screen in high definition (1080p), quad HD \
     (1440p), or native source resolution, at up to 60 FPS.";
/// `SELF_HOSTED_VIDEO_QUALITY_LIMIT_DESCRIPTOR`.
pub const INSTANCE_LIMIT_NOTE: &str =
    "This instance currently allows screen sharing up to 720p at 30 FPS.";

/// The bitrates offered below the ceiling, in bits per second
/// (`SCREEN_SHARE_BITRATE_STEPS_BPS`).
pub const BITRATE_STEPS: [u32; 11] = [
    2_000_000, 4_000_000, 6_000_000, 8_000_000, 10_000_000, 15_000_000, 20_000_000, 25_000_000,
    30_000_000, 40_000_000, 50_000_000,
];

/// `controlWidth="small"` of `CompactComboboxRow`.
const DROPDOWN_WIDTH: f32 = 160.0;
/// `.premiumIcon` (`remFromPx(18)`) and `.frameRateIcon` (`remFromPx(14)`).
const PREMIUM_ICON: f32 = 18.0;
const NOTE_ICON: f32 = 14.0;
/// `.frameRateNote { font-size: 0.8125rem }`.
const NOTE_SIZE: f32 = 13.0;

/// What the user did in the video section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// A resolution of "Screen share quality".
    Resolution(ScreenshareResolution),
    /// A frame rate, in frames per second.
    FrameRate(u32),
    /// A bitrate in bits per second; `None` is "Automatic".
    Bitrate(Option<u32>),
    /// "Open advanced media settings".
    OpenAdvancedMedia,
    /// "Get Plutonium" of the premium card.
    GetPremium,
    /// The camera group above the screen sharing group, or its camera test.
    Camera(camera::Message),
}

/// A note under the frame rate row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    /// Drawn with the atom: the note is about premium.
    pub premium: bool,
}

impl PartialEq<&str> for Note {
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

/// What the video section shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenShareModel {
    /// "Screen share quality", smallest first.
    pub resolutions: Vec<Choice<ScreenshareResolution>>,
    /// The resolution shares use.
    pub resolution: ScreenshareResolution,
    /// "Frame rate".
    pub frame_rates: Vec<Choice<u32>>,
    /// The frame rate shares use.
    pub frame_rate: u32,
    /// "Bitrate": `None` without the entitlement.
    pub bitrates: Option<Vec<Choice<Option<u32>>>>,
    /// The chosen bitrate; `None` is "Automatic".
    pub bitrate: Option<u32>,
    /// The premium card shows.
    pub premium_card: bool,
    /// The notes under the frame rate, in the original's order.
    pub notes: Vec<Note>,
    /// The camera group above the screen sharing group.
    pub camera: CameraModel,
}

/// "{n} FPS" (`FPS_DESCRIPTOR`).
#[must_use]
pub fn frame_rate_label(frame_rate: u32) -> String {
    format!("{frame_rate} FPS")
}

/// "{n} Mbps" with at most one decimal (`SCREEN_SHARE_BITRATE_MBPS_DESCRIPTOR`).
#[must_use]
pub fn bitrate_label(bps: u32) -> String {
    let tenths = (u64::from(bps) + 50_000) / 100_000;
    if tenths % 10 == 0 {
        format!("{} Mbps", tenths / 10)
    } else {
        format!("{}.{} Mbps", tenths / 10, tenths % 10)
    }
}

/// The name of a mode's preset in the "Set by the … preset" note.
const fn preset_label(mode: StreamingMode) -> Option<&'static str> {
    match mode {
        StreamingMode::Gaming => Some("Gaming"),
        StreamingMode::Screenshare => Some("Screen share"),
        StreamingMode::Custom => None,
    }
}

/// The resolution as the dropdown offers it: the retired 240p is 480p
/// (`offeredScreenShareResolution`).
const fn offered(resolution: ScreenshareResolution) -> ScreenshareResolution {
    match resolution {
        ScreenshareResolution::Low240p => ScreenshareResolution::Low480p,
        other => other,
    }
}

/// Computes the video section from the store.
#[must_use]
pub fn model(app: &App) -> ScreenShareModel {
    let video = &app.machine.voice.settings.video;
    let menu = stream_settings_model(app);
    let quality = menu.entitlement;
    let entitled = quality.higher_quality;
    let premium = quality.premium_exists;
    let resolution = offered(menu.resolution);
    let frame_rate = menu.frame_rate;

    // `buildResolutionOptions`: the menu's list, the premium entries disabled.
    let resolutions = menu
        .resolutions
        .iter()
        .map(|option| {
            Choice::new(option.value, option.label.clone()).disabled(option.premium && !entitled)
        })
        .collect();
    // `buildFrameRateOptions`: 60 only with the entitlement (or while it is the one used).
    let frame_rates = FRAME_RATES
        .into_iter()
        .filter(|value| *value == frame_rate || *value <= FREE_MAX_FRAME_RATE || entitled)
        .map(|value| Choice::new(value, frame_rate_label(value)))
        .collect();
    // `buildBitrateOptions`: the steps under the ceiling, the ceiling, the chosen one.
    let ceiling = quality.bitrate_ceiling;
    let bitrate = video.screen_share_bitrate.map(|chosen| chosen.min(ceiling));
    let bitrates = entitled.then(|| {
        let mut steps: Vec<u32> = BITRATE_STEPS
            .into_iter()
            .filter(|step| *step < ceiling)
            .chain([ceiling])
            .chain(bitrate)
            .collect();
        steps.sort_unstable();
        steps.dedup();
        std::iter::once(Choice::new(None, AUTOMATIC))
            .chain(
                steps
                    .into_iter()
                    .map(|bps| Choice::new(Some(bps), bitrate_label(bps))),
            )
            .collect()
    });

    let mut notes = Vec::new();
    if !entitled && premium {
        notes.push(Note {
            text: format!("Frame rates above 30 FPS require {PREMIUM_PRODUCT}"),
            premium: true,
        });
    }
    if !entitled && !premium {
        notes.push(Note {
            text: INSTANCE_LIMIT_NOTE.to_owned(),
            premium: false,
        });
    }
    if let Some(preset) = preset_label(video.streaming_mode) {
        notes.push(Note {
            text: format!("Set by the {preset} preset. Picking a value here switches to Custom."),
            premium: false,
        });
    }
    if menu.tier_limited {
        let saved_resolution = resolution_label(offered(video.screenshare_resolution));
        let saved_frame_rate = effective_frame_rate(video.frame_rate);
        notes.push(Note {
            text: format!(
                "Your saved {saved_resolution} at {saved_frame_rate} FPS needs \
                 {PREMIUM_PRODUCT}, so shares use {} at {frame_rate} FPS.",
                resolution_label(resolution)
            ),
            premium: true,
        });
    }

    ScreenShareModel {
        resolutions,
        resolution,
        frame_rates,
        frame_rate,
        bitrates,
        bitrate,
        premium_card: !entitled && premium,
        notes,
        camera: camera::model(app),
    }
}

/// The store's actions for `message`: none when the pick is not allowed or changes
/// nothing.
#[must_use]
pub fn update(message: Message, app: &App) -> Vec<UserAction> {
    let pick = |pick: Option<&QualityPick>| match pick {
        Some(QualityPick::Write(changes)) => changes
            .iter()
            .cloned()
            .map(UserAction::SetVoiceSetting)
            .collect(),
        Some(QualityPick::Premium | QualityPick::None) | None => Vec::new(),
    };
    match message {
        Message::Resolution(value) => {
            let menu = stream_settings_model(app);
            pick(
                menu.resolutions
                    .iter()
                    .find(|option| option.value == value)
                    .map(|option| &option.pick),
            )
        }
        Message::FrameRate(value) => {
            let page = model(app);
            if !page.frame_rates.iter().any(|choice| choice.value == value) {
                return Vec::new();
            }
            let menu = stream_settings_model(app);
            pick(
                menu.frame_rates
                    .iter()
                    .find(|option| option.value == value)
                    .map(|option| &option.pick),
            )
        }
        Message::Bitrate(bitrate) => {
            if !entitlement(app).higher_quality
                || app.machine.voice.settings.video.screen_share_bitrate == bitrate
            {
                return Vec::new();
            }
            vec![UserAction::SetVoiceSetting(
                VoiceSettingChange::ScreenShareBitrate(bitrate),
            )]
        }
        Message::OpenAdvancedMedia => {
            vec![UserAction::OpenSettings(Some(
                SettingsTab::AdvancedSettings,
            ))]
        }
        Message::GetPremium => vec![UserAction::OpenSettings(Some(SettingsTab::Plutonium))],
        Message::Camera(message) => camera::update(message, app),
    }
}

/// Draws the section.
pub fn view<'a>(model: &ScreenShareModel) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    // `.controlGroup { gap: 0.375rem }`
    let mut group = Column::new().spacing(6.0).push(control_row(
        QUALITY_LABEL,
        None,
        dropdown(
            &model.resolutions,
            &model.resolution,
            DROPDOWN_WIDTH,
            Message::Resolution,
        ),
    ));
    if model.premium_card {
        group = group.push(premium_card());
    }
    group = group.push(control_row(
        FRAME_RATE_LABEL,
        None,
        dropdown(
            &model.frame_rates,
            &model.frame_rate,
            DROPDOWN_WIDTH,
            Message::FrameRate,
        ),
    ));
    for note in &model.notes {
        group = group.push(note_view(note));
    }
    if let Some(bitrates) = &model.bitrates {
        group = group.push(control_row(
            BITRATE_LABEL,
            Some(BITRATE_DESCRIPTION),
            dropdown(bitrates, &model.bitrate, DROPDOWN_WIDTH, Message::Bitrate),
        ));
    }
    let content = column![
        // The camera group first (`UserVideoTab.tsx` order).
        camera::view(&model.camera).map(Message::Camera),
        // `.controlGroup { padding-bottom: 0.75rem; border-bottom }`
        container(group).padding(Padding {
            bottom: spacing.s3,
            ..Padding::ZERO
        }),
        crate::screens::settings::border(),
        advanced_row(),
    ]
    // `.content { gap: 0.75rem }`
    .spacing(spacing.s3);
    section(TITLE, None, Some(content.into()))
}

/// `.premiumCard`: the atom and "Unlock HD screen share with Plutonium", the description,
/// "Get Plutonium".
fn premium_card<'a>() -> Element<'a, Message> {
    let header = row![
        svg(icons::svg(IconName::Atom))
            .width(PREMIUM_ICON)
            .height(PREMIUM_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().plutonium_icon),
            }),
        text(format!("Unlock HD screen share with {PREMIUM_PRODUCT}"))
            .size(BODY_SIZE)
            .font(FONT_SANS_MEDIUM),
    ]
    .spacing(8.0)
    .align_y(Center);
    let get = button(text(format!("Get {PREMIUM_PRODUCT}")).size(BODY_SIZE))
        .on_press(Message::GetPremium)
        .style(palette::button::secondary);
    container(
        column![
            header,
            text(PREMIUM_DESCRIPTION)
                .size(BODY_SIZE)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
            get,
        ]
        .spacing(DARK.spacing.s2),
    )
    .padding(14.0)
    .width(Fill)
    .style(|theme: &Theme| container::Style {
        border: Border {
            color: theme.colors().background_modifier_accent,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..palette::container::secondary(theme)
    })
    .into()
}

/// `.frameRateNote`: 13 px in `--text-primary-muted`, the premium ones after the atom in
/// `--text-tertiary`.
fn note_view<'a>(note: &Note) -> Element<'a, Message> {
    let mut line = iced::widget::Row::new().spacing(4.0).align_y(Center);
    if note.premium {
        line = line.push(
            svg(icons::svg(IconName::Atom))
                .width(NOTE_ICON)
                .height(NOTE_ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
        );
    }
    line.push(
        text(note.text.clone())
            .size(NOTE_SIZE)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    )
    .into()
}

/// `.actionRow`: "Advanced video settings" and the gear button that opens Advanced → Media.
fn advanced_row<'a>() -> Element<'a, Message> {
    let open = button(
        row![
            svg(icons::svg(IconName::Gear))
                .width(16.0)
                .height(16.0)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().button_secondary_text),
                }),
            text(OPEN_ADVANCED).size(BODY_SIZE),
        ]
        .spacing(8.0)
        .align_y(Center),
    )
    .on_press(Message::OpenAdvancedMedia)
    .style(palette::button::secondary);
    // `.actionRow { min-height: 2.75rem }`
    container(
        row![
            text(ADVANCED_LABEL)
                .size(BODY_SIZE)
                .font(FONT_SANS_MEDIUM)
                .width(Fill),
            open,
        ]
        .spacing(DARK.spacing.s4)
        .align_y(Center),
    )
    .height(44.0)
    .center_y(44.0)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitrates_read_in_megabits() {
        assert_eq!(bitrate_label(2_000_000), "2 Mbps");
        assert_eq!(bitrate_label(9_000_000), "9 Mbps");
        assert_eq!(bitrate_label(12_500_000), "12.5 Mbps");
        assert_eq!(bitrate_label(1_234_567), "1.2 Mbps");
    }
}
