//! Files dragged over the window (`fork:fluxer_app/src/features/channel/components/UploadManager.tsx`,
//! `features/messaging/components/modals/UploadDropModal.{tsx,module.css}`; Text chat spec
//! §3.3, §8): while they hover, the whole window is dimmed under a card saying where they
//! will go ("Upload to #general"); Shift held makes the drop send them at once ("Upload
//! directly to #general"), except during slowmode. Escape hides the card; the drop still
//! attaches, as in the original.
//!
//! The window reports `FileHovered`, `FileDropped` (one per file) and `FilesHoveredLeft`
//! (iced's window events), and Shift through the keyboard's modifiers; [`State`] keeps
//! them. Dropped paths are collected until the shell takes them ([`State::take`]) and turns
//! them into the store's files (`files::LocalFiles::describe`), sent as
//! `CoreEvent::Files` with `FilePurpose::Attach` or `AttachAndSend`.
//!
//! Wayland sessions get no file drops from winit 0.30 (`flaxative-platform`'s README): there the
//! overlay never shows, and the "+" menu and paste remain.

use std::path::PathBuf;

use flaxative_core::App;
use flaxative_core::chat::FilePurpose;
use flaxative_core::selectors::composer as core_composer;
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::{ChannelType, Snowflake};
use iced::widget::text::LineHeight;
use iced::widget::{column, container, opaque, row, space, stack, svg, text};
use iced::{Center, Color, Fill, Pixels, Shadow, Vector, border};

use super::{ARGUMENT_MARK, argument_in};
use crate::Element;
use crate::screens::login::centred;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::palette;

/// `.overlay { background-color: rgba(0, 0, 0, 0.7) }`.
const BACKDROP: Color = palette::scrim(0.7);
/// `.dialog { width: 22rem; padding: 1.25rem; gap: 0.75rem; border-radius: 0.75rem }`.
const WIDTH: f32 = 352.0;
const PADDING: f32 = 20.0;
const GAP: f32 = 12.0;
const RADIUS: f32 = 12.0;
/// `.dialogIconCircle { 3rem; border-radius: 0.75rem }`, `.dialogIcon { 1.5rem }`.
const ICON_CIRCLE: f32 = 48.0;
const ICON: f32 = 24.0;
/// `.dialogTitle { font-size: 1.05rem }`; `.dialogDescription { 0.875rem; line-height: 1.4 }`.
const TITLE_SIZE: f32 = 16.8;
const DESCRIPTION_SIZE: f32 = 14.0;
const DESCRIPTION_LINE: f32 = 19.6;
/// `.dialogTextBlock { gap: 0.35rem }`.
const TEXT_GAP: f32 = 5.6;
/// `.statusBanner { gap: 0.5rem; min-height: 2.25rem; padding: 0.45rem 0.65rem;
/// border-radius: 0.5rem; font-size: 0.75rem }`.
const BANNER_GAP: f32 = 8.0;
const BANNER_HEIGHT: f32 = 36.0;
const BANNER_PADDING: [f32; 2] = [7.2, 10.4];
const BANNER_RADIUS: f32 = 8.0;
const BANNER_SIZE: f32 = 12.0;
/// `.statusIndicator { 1.25rem; border-radius: 0.35rem }`, `.statusIcon { 0.75rem }`.
const INDICATOR: f32 = 20.0;
const INDICATOR_RADIUS: f32 = 5.6;
const INDICATOR_ICON: f32 = 12.0;

/// Files dragged over the window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    hovering: bool,
    shift: bool,
    /// Escape hid the card for this drag.
    hidden: bool,
    dropped: Vec<PathBuf>,
}

impl State {
    /// Files entered the window (`FileHovered`, once per file).
    pub fn hover(&mut self) {
        self.hovering = true;
    }

    /// They left it without being dropped (`FilesHoveredLeft`).
    pub fn left(&mut self) {
        self.hovering = false;
        self.hidden = false;
    }

    /// Shift is held or not.
    pub fn modifiers(&mut self, shift: bool) {
        self.shift = shift;
    }

    /// Escape: hides the card while files are dragged; `true` if it was shown.
    pub fn escape(&mut self) -> bool {
        let shown = self.hovering && !self.hidden;
        if shown {
            self.hidden = true;
        }
        shown
    }

    /// A file was dropped. `true` for the first of a drop: the shell then asks to
    /// [`take`](Self::take) them once the window's events are handled.
    pub fn dropped(&mut self, path: PathBuf) -> bool {
        self.hovering = false;
        self.hidden = false;
        self.dropped.push(path);
        self.dropped.len() == 1
    }

    /// Whether files are dragged over the window now.
    #[must_use]
    pub fn hovering(&self) -> bool {
        self.hovering
    }

    /// The files dropped since the last call, and what they are for in `channel`: sent at
    /// once when Shift was held (not during slowmode). `None` when nothing was dropped, or
    /// the user may not send messages there.
    pub fn take(&mut self, app: &App, channel: Snowflake) -> Option<(FilePurpose, Vec<PathBuf>)> {
        let paths = std::mem::take(&mut self.dropped);
        if paths.is_empty() {
            return None;
        }
        let composer = core_composer::composer(app, channel);
        if !composer.can_send {
            return None;
        }
        let purpose = if self.shift && composer.slowmode.is_none() {
            FilePurpose::AttachAndSend {
                channel_id: channel,
            }
        } else {
            FilePurpose::Attach {
                channel_id: channel,
            }
        };
        Some((purpose, paths))
    }
}

/// What the card says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropView {
    pub title: String,
    pub description: String,
    /// "Direct upload active" or "Hold for instant upload".
    pub banner: String,
    /// Shift is held (and allowed): the banner's indicator is lit.
    pub direct: bool,
}

/// The card while files hover over the window with `channel` open, if the user may send
/// files there.
#[must_use]
pub fn model(app: &App, channel: Snowflake, state: &State) -> Option<DropView> {
    if !state.hovering || state.hidden {
        return None;
    }
    let composer = core_composer::composer(app, channel);
    if !composer.can_send || !composer.can_attach {
        return None;
    }
    let slowmode = composer.slowmode.is_some();
    let direct = state.shift && !slowmode;
    let name = display_name(app, channel);
    let (title, description) = if direct {
        (
            tf!(msg!("Upload directly to {displayName}"), displayName = name),
            msg!("Files will be sent immediately without preview."),
        )
    } else if slowmode {
        (
            tf!(msg!("Upload to {displayName}"), displayName = name),
            msg!(
                "You can add comments before uploading. Direct upload is disabled during \
                 slowmode."
            ),
        )
    } else {
        (
            tf!(msg!("Upload to {displayName}"), displayName = name),
            msg!("You can add comments before uploading. Hold Shift to upload directly."),
        )
    };
    Some(DropView {
        title,
        description: t(description).to_owned(),
        banner: t(if direct {
            msg!("Direct upload active")
        } else {
            msg!("Hold for instant upload")
        })
        .to_owned(),
        direct,
    })
}

/// `#name` of a guild channel, the DM's name (`getDMDisplayName`), else "Unknown channel".
fn display_name(app: &App, channel: Snowflake) -> String {
    let Some(record) = app.channels.by_id.get(&channel) else {
        return t(UNKNOWN_CHANNEL).to_owned();
    };
    let placeholder = || core_composer::composer(app, channel).placeholder;
    match record.r#type {
        // The placeholders are "Message @name" and "Message name", in the interface language.
        ChannelType::Dm => {
            let around = tf!(msg!("Message @{userName}"), userName = ARGUMENT_MARK);
            argument_in(&placeholder(), &around)
                .map(str::to_owned)
                .unwrap_or_default()
        }
        ChannelType::GroupDm => {
            let around = tf!(msg!("Message {groupName}"), groupName = ARGUMENT_MARK);
            argument_in(&placeholder(), &around)
                .map(str::to_owned)
                .unwrap_or_default()
        }
        _ => match &record.name {
            Some(name) if !name.is_empty() => {
                format!("#{}", flaxative_core::channel_name::plain(name))
            }
            _ => t(UNKNOWN_CHANNEL).to_owned(),
        },
    }
}

/// `UNKNOWN_CHANNEL_DESCRIPTOR`.
const UNKNOWN_CHANNEL: &str = msg!("Unknown channel");

/// `base` dimmed under the card. The overlay takes no input: the drop is the window's.
pub fn over<'a, M: 'a>(base: Element<'a, M>, view: &DropView) -> Element<'a, M> {
    let icon = container(
        svg(icons::svg(IconName::File))
            .width(ICON)
            .height(ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    )
    .center_x(ICON_CIRCLE)
    .center_y(ICON_CIRCLE)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_secondary.into()),
        border: border::rounded(RADIUS)
            .width(1.0)
            .color(theme.colors().background_header_secondary),
        ..container::Style::default()
    });
    let title = centred(
        text(view.title.clone())
            .size(TITLE_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
    );
    let description = centred(
        text(view.description.clone())
            .size(DESCRIPTION_SIZE)
            .line_height(LineHeight::Absolute(Pixels(DESCRIPTION_LINE)))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    );
    let direct = view.direct;
    let indicator = container(
        svg(icons::svg(IconName::ArrowFatUp))
            .width(INDICATOR_ICON)
            .height(INDICATOR_ICON)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(if direct {
                    crate::theme::palette::upload_status_active(theme).1
                } else {
                    theme.colors().text_primary_muted
                }),
            }),
    )
    .center_x(INDICATOR)
    .center_y(INDICATOR)
    .style(move |theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(
                if direct {
                    crate::theme::palette::upload_status_active(theme).0
                } else {
                    colors.background_primary
                }
                .into(),
            ),
            border: border::rounded(INDICATOR_RADIUS)
                .width(1.0)
                .color(if direct {
                    crate::theme::palette::upload_status_active(theme).0
                } else {
                    colors.background_modifier_hover
                }),
            ..container::Style::default()
        }
    });
    let banner = container(
        row![
            indicator,
            text(view.banner.clone())
                .size(BANNER_SIZE)
                .style(move |theme: &Theme| {
                    text::Style {
                        color: Some(if direct {
                            theme.colors().text_primary
                        } else {
                            theme.colors().text_primary_muted
                        }),
                    }
                }),
        ]
        .spacing(BANNER_GAP)
        .align_y(Center),
    )
    .width(Fill)
    .height(BANNER_HEIGHT)
    .align_y(Center)
    .padding(BANNER_PADDING)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_secondary.into()),
        border: border::rounded(BANNER_RADIUS),
        ..container::Style::default()
    });
    let dialog = container(
        column![icon, column![title, description].spacing(TEXT_GAP), banner]
            .spacing(GAP)
            .align_x(Center),
    )
    .width(WIDTH)
    .padding(PADDING)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_primary.into()),
        border: border::rounded(RADIUS)
            .width(1.0)
            .color(theme.colors().background_header_secondary),
        shadow: Shadow {
            color: palette::shadow(0.2),
            offset: Vector::new(0.0, 12.0),
            blur_radius: 28.0,
        },
        ..container::Style::default()
    });
    let layer = container(dialog)
        .center(Fill)
        .style(|_: &Theme| container::Style {
            background: Some(BACKDROP.into()),
            ..container::Style::default()
        });
    stack![
        base,
        opaque(container(layer).width(Fill).height(Fill)),
        space()
    ]
    .into()
}
