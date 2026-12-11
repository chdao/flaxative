//! The voice settings of a voice channel's Overview (Server administration spec §3.6;
//! `CT/channel_overview_tab/{VoiceSettings,RtcRegionSelect,shared}.tsx`,
//! `CT/ChannelOverviewTab.{tsx,module.css}`, `ui/components/Slider.{tsx,module.css}`).
//!
//! ```text
//! Voice quality              (↺) 8      64            96      64 kbps     MANAGE_CHANNELS
//!                                [========o-----------------]
//! Participant limit          (↺) ∞    25    50    75    99   ∞ No limit
//!                                [o-------------------------]
//! Voice region                             [ Automatic      v ]           UPDATE_RTC_REGION
//! ─────────────────────────────────────────────
//! Advanced                                                  >             MANAGE_CHANNELS
//!   Connection limit           (↺) 5   25   50   75   100   5 connections
//!   Per member, across all devices.
//! ```
//!
//! [`group`] is the third `.settingsGroup` of the Overview: the bitrate and participant
//! limit sliders with MANAGE_CHANNELS, the region select with UPDATE_RTC_REGION (a user
//! with only that permission sees the region alone). [`advanced`] is the folded "Advanced"
//! section under it (`SettingsSection isAdvanced defaultExpanded={false}`) with the
//! connection limit. What they show is the store's ([`VoiceModel`], [`RegionModel`]); every
//! change is a [`FieldEdit`], sent on "Save changes".
//!
//! The sliders are the original's `Slider` with its markers above the track (the factory
//! default's in `--accent-success`) and the reset button on the left while the value is
//! not the default. The value the original shows in a tooltip while dragging is written on
//! the right, as the slowmode slider's (Server administration 8). The region select is the
//! searchable form select ([`form::select`]): it searches the regions' names and ids and
//! draws each one's flag (its emoji's Twemoji image) before the name (#777 item 4).

use flaxative_core::UserAction;
use flaxative_core::admin::channel::{
    AUTOMATIC as AUTOMATIC_REGION, BITRATE_DEFAULT, BITRATE_MIN, CONNECTION_LIMIT_DEFAULT,
    CONNECTION_LIMIT_MAX, CONNECTION_LIMIT_MIN, ChannelOverviewModel, RegionModel, USER_LIMIT_MAX,
    VoiceModel,
};
use flaxative_core::admin::{AdminAction, FieldEdit, FormAction};
use flaxative_i18n::{Direction, msg, t, tf};
use iced::widget::{
    Column, button, column, container, row, slider as iced_slider, space, svg, text,
};
use iced::{Center, Fill, Padding, Pixels, alignment};

use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::emoji::EmojiImages;
use crate::widgets::emoji_text;
use crate::widgets::form::{self, Choice};
use crate::widgets::slider;
use crate::widgets::stateful::Stateful;

/// `VOICE_QUALITY_DESCRIPTOR`, `PARTICIPANT_LIMIT_LABEL_DESCRIPTOR`,
/// `CONNECTION_LIMIT_LABEL_DESCRIPTOR` and its description (`VoiceSettings.tsx`).
pub const VOICE_QUALITY: &str = msg!("Voice quality");
pub const PARTICIPANT_LIMIT: &str = msg!("Participant limit");
pub const CONNECTION_LIMIT: &str = msg!("Connection limit");
pub const CONNECTION_LIMIT_DESCRIPTION: &str = msg!("Per member, across all devices.");
/// `VOICE_REGION_DESCRIPTOR` and `AUTOMATIC_DESCRIPTOR` (`RtcRegionSelect.tsx`).
pub const VOICE_REGION: &str = msg!("Voice region");
pub const AUTOMATIC: &str = AUTOMATIC_REGION;
/// The folded section's title (`ChannelOverviewTab.tsx`, `<Trans>Advanced</Trans>`).
pub const ADVANCED: &str = msg!("Advanced");
/// The reset button's label (`RESET_SLIDER_TO_DEFAULT_VALUE_DESCRIPTOR`, `Slider.tsx`).
pub const RESET_SLIDER: &str = msg!("Reset slider to default value");
/// The participant limit's value at 0 (`PARTICIPANT_LIMIT_VALUE_DESCRIPTOR`).
pub const NO_LIMIT: &str = msg!("∞ No limit");
/// The participant and connection limits' markers (`VoiceSettings.tsx`).
pub const USER_LIMIT_MARKERS: [u32; 5] = [0, 25, 50, 75, 99];
pub const CONNECTION_LIMIT_MARKERS: [u32; 6] = [1, 5, 25, 50, 75, 100];

/// `.settingsControlRow { gap: 1rem; padding: 0.25rem 0; min-height: 3rem }`;
/// `.settingsControlText { flex: 1 1 11rem; gap: 0.25rem }`, `.settingsSliderControl
/// { flex: 1 1 18rem; min-width: 14rem }`.
const ROW_GAP: f32 = 16.0;
const ROW_PADDING: f32 = 4.0;
const TEXT_GAP: f32 = 4.0;
const TEXT_PORTION: u16 = 11;
const CONTROL_PORTION: u16 = 18;
/// `.settingsGroup { gap: var(--spacing-3) }`.
const GROUP_GAP: f32 = 12.0;
/// `.settingsControlLabel` and `.settingsControlDescription`.
const LABEL_SIZE: f32 = 14.0;
const DESCRIPTION_SIZE: f32 = 13.0;
const LINE: f32 = 20.0;
/// `.slider { --slider-control-height: 1.625rem; --slider-thumb-size: 1rem;
/// --slider-mark-space: 1.5rem }`.
const CONTROL_HEIGHT: f32 = 26.0;
const MARK_SPACE: f32 = slider::MARK_SPACE;
/// `.sliderRow { gap: 0.5rem }`.
const SLIDER_GAP: f32 = 8.0;
/// The value written on the right of the track, as [`crate::widgets::slider::stops`].
const VALUE_WIDTH: f32 = crate::widgets::slider::VALUE_WIDTH;
const VALUE_SIZE: f32 = 14.0;
/// `SettingsSection`'s title (`isAdvanced`): 1.125 rem semibold, its caret.
const SECTION_TITLE_SIZE: f32 = 18.0;
const CARET: f32 = 16.0;
/// `CompactComboboxRow controlWidth="wide"`: 18 rem.
const SELECT_WIDTH: f32 = 288.0;

/// What the user did in the voice settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// Whole kbps.
    Bitrate(u32),
    UserLimit(u16),
    ConnectionLimit(u16),
    /// `None` is "Automatic".
    Region(Option<String>),
}

/// What the store is told: the draft's field, the bitrate in bit/s.
#[must_use]
pub fn update(message: Message) -> Vec<UserAction> {
    let edit = match message {
        Message::Bitrate(kbps) => FieldEdit::Bitrate(kbps.saturating_mul(1000)),
        Message::UserLimit(limit) => FieldEdit::UserLimit(limit),
        Message::ConnectionLimit(limit) => FieldEdit::ConnectionLimit(limit),
        Message::Region(region) => FieldEdit::Region(region),
    };
    vec![UserAction::Admin(AdminAction::Form(FormAction::Edit(edit)))]
}

/// `KBPS_DESCRIPTOR`: "{kilobits} kbps".
#[must_use]
pub fn kbps_text(kbps: u32) -> String {
    tf!(msg!("{kilobits} kbps"), kilobits = kbps)
}

/// `PARTICIPANT_LIMIT_VALUE_DESCRIPTOR`: "∞ No limit" ([`NO_LIMIT`]) at 0, else the
/// participants.
#[must_use]
pub fn participant_limit_text(limit: u16) -> String {
    tf!(
        msg!("{count, plural, =0 {∞ No limit} one {# participant} other {# participants}}"),
        count = limit
    )
}

/// `CONNECTION_LIMIT_VALUE_DESCRIPTOR`.
#[must_use]
pub fn connection_limit_text(limit: u16) -> String {
    tf!(
        msg!("{count, plural, one {# connection} other {# connections}}"),
        count = limit
    )
}

/// `getBitrateKbpsMarkers`: 8, 64, 128 and 256 where they are under the maximum, then the
/// maximum.
#[must_use]
pub fn bitrate_markers(max_kbps: u32) -> Vec<u32> {
    let mut markers: Vec<u32> = [BITRATE_MIN / 1000, BITRATE_DEFAULT / 1000, 128, 256]
        .into_iter()
        .filter(|marker| *marker < max_kbps)
        .collect();
    markers.push(max_kbps);
    markers
}

/// The region select's entries: "Automatic" (`None`), then the regions by name, as the
/// store orders them; each region with its flag (its emoji's image from `images`, once
/// loaded) and found by its id as well as its name (`RtcRegionSelect.filterOption`).
#[must_use]
pub fn region_choices(
    model: &RegionModel,
    images: Option<&EmojiImages<'_>>,
) -> Vec<Choice<Option<String>>> {
    model
        .options
        .iter()
        .map(|option| {
            let choice = Choice::new(option.id.clone(), option.name.clone());
            let Some(id) = &option.id else {
                return choice;
            };
            let flag = option.emoji.as_deref().and_then(|emoji| {
                emoji_text::pieces(emoji, images)
                    .into_iter()
                    .find_map(|piece| match piece {
                        emoji_text::Piece::Emoji { image, .. } => image,
                        emoji_text::Piece::Text(_) | emoji_text::Piece::Custom { .. } => None,
                    })
            });
            choice.keywords(id.clone()).icon(flag)
        })
        .collect()
}

/// The voice `.settingsGroup` of the Overview, when the store gives it any field.
pub fn group<'a>(
    model: &ChannelOverviewModel,
    images: Option<&EmojiImages<'_>>,
) -> Option<Element<'a, Message>> {
    if model.voice.is_none() && model.region.is_none() {
        return None;
    }
    let mut group = Column::new().spacing(GROUP_GAP).width(Fill);
    if let Some(voice) = &model.voice {
        group = group.push(bitrate(voice)).push(user_limit(voice));
    }
    if let Some(region) = &model.region {
        group = group.push(region_row(region, images));
    }
    Some(group.into())
}

/// The folded "Advanced" section with the connection limit, when the store gives the
/// voice sliders. It opens and closes by itself; it starts folded each time it is shown.
pub fn advanced<'a>(model: &ChannelOverviewModel) -> Option<Element<'a, Message>> {
    let limit = model.voice.as_ref()?.connection_limit;
    Some(
        Stateful::owned(
            || false,
            move |open: &bool| advanced_section(*open, limit),
            |open: &mut bool, event: Advanced| match event {
                Advanced::Toggle => {
                    *open = !*open;
                    None
                }
                Advanced::Edit(message) => Some(message),
            },
        )
        .into(),
    )
}

/// What happens inside the "Advanced" section.
#[derive(Clone, Debug)]
enum Advanced {
    Toggle,
    Edit(Message),
}

fn advanced_section<'a>(open: bool, limit: u16) -> Element<'a, Advanced> {
    let header = button(
        row![
            text(t(ADVANCED))
                .size(SECTION_TITLE_SIZE)
                .line_height(1.3)
                .font(FONT_SANS_SEMIBOLD)
                .width(Fill)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary),
                }),
            svg(icons::svg(if open {
                IconName::CaretDown
            } else {
                IconName::CaretRight
            }))
            .width(CARET)
            .height(CARET)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_tertiary),
            }),
        ]
        .align_y(Center),
    )
    .padding(0)
    .width(Fill)
    .style(|_: &Theme, _| button::Style::default())
    .on_press(Advanced::Toggle);
    let mut section = column![header].spacing(GROUP_GAP).width(Fill);
    if open {
        section = section.push(
            control_row(
                t(CONNECTION_LIMIT),
                Some(t(CONNECTION_LIMIT_DESCRIPTION)),
                marked_slider(Slider {
                    value: u32::from(limit),
                    min: u32::from(CONNECTION_LIMIT_MIN),
                    max: u32::from(CONNECTION_LIMIT_MAX),
                    markers: CONNECTION_LIMIT_MARKERS.to_vec(),
                    factory_default: u32::from(CONNECTION_LIMIT_DEFAULT),
                    marker_text: |value| {
                        (value != u32::from(CONNECTION_LIMIT_MIN)).then(|| value.to_string())
                    },
                    value_text: connection_limit_text(limit),
                    on_change: |value| Message::ConnectionLimit(clamp_u16(value)),
                }),
            )
            .map(Advanced::Edit),
        );
    }
    section.into()
}

fn clamp_u16(value: u32) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

/// `VoiceBitrateSlider`: 8 kbps to the guild's maximum, its factory default 64 (or the
/// maximum, if lower).
fn bitrate<'a>(voice: &VoiceModel) -> Element<'a, Message> {
    let max = (voice.max_bitrate / 1000).max(BITRATE_MIN / 1000);
    let kbps = (voice.bitrate / 1000).clamp(BITRATE_MIN / 1000, max);
    control_row(
        t(VOICE_QUALITY),
        None,
        marked_slider(Slider {
            value: kbps,
            min: BITRATE_MIN / 1000,
            max,
            markers: bitrate_markers(max),
            factory_default: (BITRATE_DEFAULT / 1000).min(max),
            marker_text: |value| Some(value.to_string()),
            value_text: kbps_text(kbps),
            on_change: Message::Bitrate,
        }),
    )
}

/// The participant limit: 0 ("∞") to 99, its factory default 0.
fn user_limit<'a>(voice: &VoiceModel) -> Element<'a, Message> {
    control_row(
        t(PARTICIPANT_LIMIT),
        None,
        marked_slider(Slider {
            value: u32::from(voice.user_limit),
            min: 0,
            max: u32::from(USER_LIMIT_MAX),
            markers: USER_LIMIT_MARKERS.to_vec(),
            factory_default: 0,
            marker_text: |value| {
                Some(if value == 0 {
                    "∞".to_owned()
                } else {
                    value.to_string()
                })
            },
            value_text: participant_limit_text(voice.user_limit),
            on_change: |value| Message::UserLimit(clamp_u16(value)),
        }),
    )
}

/// `RtcRegionSelect` in a `CompactComboboxRow`: the label on the left, the searchable
/// select on the right.
fn region_row<'a>(region: &RegionModel, images: Option<&EmojiImages<'_>>) -> Element<'a, Message> {
    let choices = region_choices(region, images);
    row![
        text(t(VOICE_REGION))
            .size(LABEL_SIZE)
            .line_height(Pixels(LINE))
            .font(FONT_SANS_MEDIUM)
            .width(Fill)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
        container(form::select(&choices, Some(&region.value), Message::Region)).width(SELECT_WIDTH),
    ]
    .spacing(ROW_GAP)
    .align_y(Center)
    .padding([ROW_PADDING, 0.0])
    .into()
}

/// `SettingsControlRow`: the label (and description) on the left, the control on the
/// right.
fn control_row<'a>(
    label: &str,
    description: Option<&str>,
    control: Element<'a, Message>,
) -> Element<'a, Message> {
    let words = column![
        text(label.to_owned())
            .size(LABEL_SIZE)
            .line_height(Pixels(LINE))
            .font(FONT_SANS_MEDIUM)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            })
    ]
    .push(description.map(|description| {
        text(description.to_owned())
            .size(DESCRIPTION_SIZE)
            .line_height(Pixels(LINE))
            .style(palette::text::muted)
    }))
    .spacing(TEXT_GAP)
    .width(iced::Length::FillPortion(TEXT_PORTION));
    row![
        words,
        container(control)
            .width(iced::Length::FillPortion(CONTROL_PORTION))
            .padding(Padding {
                top: 2.0,
                ..Padding::ZERO
            }),
    ]
    .spacing(ROW_GAP)
    .padding([ROW_PADDING, 0.0])
    .width(Fill)
    .into()
}

/// A slider of whole values with its markers.
struct Slider<F, G>
where
    F: Fn(u32) -> Option<String> + 'static,
    G: Fn(u32) -> Message + 'static,
{
    value: u32,
    min: u32,
    max: u32,
    markers: Vec<u32>,
    factory_default: u32,
    marker_text: F,
    value_text: String,
    on_change: G,
}

/// `Slider` with `markers`, `showResetButton` (inline): the reset slot, the markers over
/// the track, the value on the right.
fn marked_slider<'a, F, G>(slider: Slider<F, G>) -> Element<'a, Message>
where
    F: Fn(u32) -> Option<String> + 'static,
    G: Fn(u32) -> Message + 'static,
{
    let Slider {
        value,
        min,
        max,
        markers,
        factory_default,
        marker_text,
        value_text,
        on_change,
    } = slider;
    let max = max.max(min);
    let value = value.clamp(min, max);
    let reset: Element<'a, Message> = if value == factory_default {
        space()
            .width(slider::RESET_SLOT)
            .height(slider::RESET_SLOT)
            .into()
    } else {
        slider::reset_button(on_change(factory_default), t(RESET_SLIDER))
    };
    let marks: Vec<(u32, String)> = markers
        .iter()
        .filter_map(|marker| marker_text(*marker).map(|label| (*marker, label)))
        .collect();
    let marks = slider::marks(marks, min, max, factory_default, false);
    let track = iced_slider(min..=max, value, on_change)
        .step(1u32)
        .width(Fill)
        .height(CONTROL_HEIGHT);
    row![
        container(reset).padding(Padding {
            top: MARK_SPACE + (CONTROL_HEIGHT - slider::RESET_SLOT) / 2.0,
            ..Padding::ZERO
        }),
        column![marks, track].width(Fill),
        container(right_aligned(
            text(value_text)
                .size(VALUE_SIZE)
                .line_height(Pixels(CONTROL_HEIGHT))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                })
        ))
        .padding(Padding {
            top: MARK_SPACE,
            ..Padding::ZERO
        }),
    ]
    .spacing(SLIDER_GAP)
    .width(Fill)
    .into()
}

/// The slider's value at the right of its [`VALUE_WIDTH`] box: the text's own alignment in a
/// left-to-right language, exactly as before; in a right-to-left one the text keeps iced's
/// default alignment and its container is aligned instead, since `align_x(Right)` on a
/// one-line right-to-left text draws nothing in iced 0.14 (i18n plan Task 9, as
/// [`fonts::align_start`](crate::theme::fonts::align_start)).
fn right_aligned<'a>(value: iced::widget::Text<'a, Theme>) -> Element<'a, Message> {
    match flaxative_i18n::direction() {
        Direction::Ltr => value
            .width(VALUE_WIDTH)
            .align_x(alignment::Horizontal::Right)
            .into(),
        Direction::Rtl => container(value)
            .width(VALUE_WIDTH)
            .align_x(alignment::Horizontal::Right)
            .into(),
    }
}
