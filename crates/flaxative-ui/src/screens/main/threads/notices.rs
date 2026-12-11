//! The notices of a thread's composer
//! (`fork:fluxer_app/src/features/threads/components/ThreadComposerArea.{tsx,module.css}`):
//! a locked thread shows "This thread is locked. Only moderators can send messages." in
//! place of the composer (`BarrierBase` with `LockSimple`) unless the user may send anyway;
//! a closed one "This thread is closed. Sending a message will open it again." (`Archive`)
//! over it; a thread the user is not in (not a forum post) "Join this thread to follow it in
//! your channel list and get notifications." with "Join thread". The notices are on
//! `--background-secondary-alt`, 0.5 rem rounded, 0.625 × 0.75 rem padding, 0 1 rem 0.5 rem
//! margin, with a 1.25 rem `--text-tertiary` icon.

use flaxative_core::App;
use flaxative_core::chat::thread_admin::ThreadNotice;
use flaxative_core::selectors::thread_composer_notice;
use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use iced::widget::{container, row, svg, text};
use iced::{Center, Fill, Padding, Pixels, border};

use crate::Element;
use crate::theme::Theme;
use crate::theme::icons::{self, IconName};
use crate::widgets::button as buttons;

/// `JOIN_THREAD_DESCRIPTOR`.
pub const JOIN_THREAD: &str = msg!("Join thread");

/// `.notice { margin: 0 1rem 0.5rem }`.
const MARGIN: Padding = Padding {
    top: 0.0,
    right: 16.0,
    bottom: 8.0,
    left: 16.0,
};
/// `.notice { padding: 0.625rem 0.75rem; gap: 0.75rem; border-radius: 0.5rem }`.
const PADDING: Padding = Padding {
    top: 10.0,
    right: 12.0,
    bottom: 10.0,
    left: 12.0,
};
const GAP: f32 = 12.0;
const RADIUS: f32 = 8.0;
/// `.noticeIcon { width: 1.25rem }`.
const ICON: f32 = 20.0;
/// `font-size: 0.875rem; line-height: 1.25rem`.
const TEXT_SIZE: f32 = 14.0;
const TEXT_LINE: f32 = 20.0;
/// The barrier: the composer's box (`--textarea-min-height` 44 px, rounded 8 px, on
/// `--background-textarea`) with the composer's 16 px side margins and 24 px under it.
const BARRIER_HEIGHT: f32 = 44.0;
const BARRIER_MARGIN: Padding = Padding {
    top: 0.0,
    right: 16.0,
    bottom: 24.0,
    left: 16.0,
};

/// What the user did in a notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// "Join thread".
    Join(Snowflake),
}

/// The notice of `channel`'s composer, when it is a thread with one.
#[must_use]
pub fn model(app: &App, channel: Snowflake) -> Option<ThreadNotice> {
    thread_composer_notice(app, channel)
}

/// The notice over the composer; for [`ThreadNotice::Locked`], the barrier drawn in its
/// place.
pub fn view<'a>(notice: ThreadNotice, thread: Snowflake) -> Element<'a, Message> {
    match notice {
        ThreadNotice::Locked => barrier(),
        ThreadNotice::Closed => boxed(IconName::Archive, notice.text(), None),
        ThreadNotice::Join => boxed(
            IconName::Chats,
            notice.text(),
            Some(
                buttons::primary(t(JOIN_THREAD))
                    .width(iced::Shrink)
                    .on_press(Message::Join(thread))
                    .into(),
            ),
        ),
    }
}

fn label<'a, M: 'a>(content: &str, color: fn(&Theme) -> iced::Color) -> Element<'a, M> {
    text(content.to_owned())
        .size(TEXT_SIZE)
        .line_height(Pixels(TEXT_LINE))
        .width(Fill)
        .style(move |theme: &Theme| text::Style {
            color: Some(color(theme)),
        })
        .into()
}

fn icon<'a, M: 'a>(name: IconName, color: fn(&Theme) -> iced::Color) -> Element<'a, M> {
    svg(icons::svg(name))
        .width(ICON)
        .height(ICON)
        .style(move |theme: &Theme, _| svg::Style {
            color: Some(color(theme)),
        })
        .into()
}

fn boxed<'a>(
    glyph: IconName,
    content: &str,
    action: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let notice = container(
        row![
            icon(glyph, |theme| theme.colors().text_tertiary),
            label(content, |theme| theme.colors().text_secondary),
        ]
        .push(action)
        .spacing(GAP)
        .align_y(Center),
    )
    .width(Fill)
    .padding(PADDING)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_secondary_alt.into()),
        border: border::rounded(RADIUS),
        ..container::Style::default()
    });
    container(notice).width(Fill).padding(MARGIN).into()
}

/// `BarrierBase`: the composer's box with the icon in the upload button's column and the
/// message in `--text-tertiary`.
fn barrier<'a>() -> Element<'a, Message> {
    let content = container(
        row![
            container(icon(IconName::LockSimple, |theme| {
                theme.colors().text_primary_muted
            }))
            .width(BARRIER_HEIGHT)
            .center_x(BARRIER_HEIGHT),
            label(ThreadNotice::Locked.text(), |theme| {
                theme.colors().text_tertiary
            }),
        ]
        .align_y(Center),
    )
    .width(Fill)
    .height(BARRIER_HEIGHT)
    .center_y(BARRIER_HEIGHT)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_textarea.into()),
        border: border::rounded(RADIUS),
        ..container::Style::default()
    });
    container(content)
        .width(Fill)
        .padding(BARRIER_MARGIN)
        .into()
}
