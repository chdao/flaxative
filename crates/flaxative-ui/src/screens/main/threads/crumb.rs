//! The full view's header of a thread (`ChannelHeader.tsx:845-875`,
//! `fork:fluxer_app/src/features/threads/components/ThreadParentCrumb.{tsx,module.css}`,
//! `ThreadHeaderButtons.tsx`): `ThreadParentCrumb` (the parent's icon and name, 600, in
//! `--text-secondary`, a button back to the parent, at most 40 % of the bar) and a bold
//! `CaretRight` of 0.875 rem with 0.25 rem on each side, then the thread's icon and name. A
//! right click on the title opens the thread menu. Its buttons: the notification bell
//! (`Bell`, `BellSlash` while muted; only for a member) with "Mute thread"/"Unmute thread"
//! and the levels, "Threads" (`Chats`, the parent's thread browser, for text and
//! announcement parents in a guild with threads) and "Thread members" (`Users`, the members
//! popout).

use flaxative_core::App;
use flaxative_core::chat::thread_admin::ThreadHeaderModel;
use flaxative_core::chat::threads::is_thread;
use flaxative_core::selectors::{ChannelIcon, thread_header};
use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use iced::widget::tooltip::Position;
use iced::widget::{button, container, row, svg};
use iced::{Center, Fill, Point, Rectangle};

use crate::Element;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::emoji::EmojiImages;
use crate::widgets::emoji_text;
use crate::widgets::popout;
use crate::widgets::tooltip::tooltip_for;

/// `THREADS_DESCRIPTOR`.
pub const THREADS: &str = msg!("Threads");
/// `NOTIFICATION_SETTINGS_DESCRIPTOR`, the bell's label.
pub const NOTIFICATION_SETTINGS: &str = msg!("Notification settings");
/// `THREAD_MEMBERS_DESCRIPTOR`.
pub const THREAD_MEMBERS: &str = msg!("Thread members");

/// The channel name: body size, semibold, as the header's.
const NAME_SIZE: f32 = 16.0;
const NAME_LINE: f32 = 20.0;
/// `.crumb { gap: 0.375rem }`.
const CRUMB_GAP: f32 = 6.0;
/// `.separator { width: 0.875rem; margin: 0 0.25rem }`.
const CARET: f32 = 14.0;
const CARET_MARGIN: f32 = 4.0;
/// `.crumb { max-width: 40% }`, of a bar about 600 px wide.
const CRUMB_MAX_WIDTH: f32 = 240.0;
/// The channel type glyph and the toolbar glyphs.
const ICON_SIZE: f32 = 20.0;
const TOOL_BUTTON: f32 = 32.0;

/// The glyph of a channel icon of the store. The custom channel icons of the original
/// (`TextChannelIcon` and its locked and mature variants) are Text chat 43's: until it lands
/// the nearest Phosphor glyph stands in.
#[must_use]
pub const fn icon_of(icon: ChannelIcon) -> IconName {
    match icon {
        ChannelIcon::Text | ChannelIcon::TextMature => IconName::Hash,
        ChannelIcon::TextLocked
        | ChannelIcon::AnnouncementLocked
        | ChannelIcon::VoiceLocked
        | ChannelIcon::LinkLocked
        | ChannelIcon::ForumLocked => IconName::Lock,
        ChannelIcon::Announcement | ChannelIcon::AnnouncementMature => IconName::Megaphone,
        ChannelIcon::Voice | ChannelIcon::VoiceMature | ChannelIcon::VoiceEncrypted => {
            IconName::SpeakerHigh
        }
        ChannelIcon::VoiceNoConnect => IconName::SpeakerSlash,
        ChannelIcon::Link | ChannelIcon::LinkMature => IconName::Link,
        ChannelIcon::Forum | ChannelIcon::Thread => IconName::Chats,
        ChannelIcon::Media => IconName::ImageSquare,
        ChannelIcon::Notes => IconName::NotePencilBold,
        ChannelIcon::Category => IconName::CaretDown,
    }
}

/// What the header of the selected thread shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrumbModel {
    pub thread_id: Snowflake,
    pub header: ThreadHeaderModel,
    /// The thread browser is open.
    pub browser_open: bool,
    /// The members popout is open.
    pub members_open: bool,
}

/// The header of the selected channel when it is a thread the store knows.
#[must_use]
pub fn model(app: &App) -> Option<CrumbModel> {
    let selected = app.ui.selected_channel?;
    let channel = app.channels.by_id.get(&selected)?;
    if !is_thread(channel.r#type) {
        return None;
    }
    let header = thread_header(app, selected)?;
    Some(CrumbModel {
        thread_id: selected,
        browser_open: app.chat.thread_admin.browser.is_some(),
        members_open: app.chat.threads.members_open == Some(selected),
        header,
    })
}

/// What the user did in the thread's header.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The crumb: back to the parent.
    Parent(Snowflake),
    /// The bell, at these bounds (window coordinates).
    Notifications(Rectangle),
    /// "Threads", at these bounds.
    Browser(Rectangle),
    /// "Thread members", at these bounds.
    Members(Rectangle),
    /// A right click on the title, at this position.
    Menu(Point),
}

/// The left part of the header: crumb, caret, the thread's icon and name.
pub fn title<'a>(model: &CrumbModel, names: Option<&EmojiImages<'_>>) -> Element<'a, Message> {
    let header = &model.header;
    let mut title = row![].align_y(Center);
    if let Some((parent, name, icon)) = &header.parent {
        let crumb = button(
            row![
                svg(icons::svg(icon_of(*icon)))
                    .width(ICON_SIZE)
                    .height(ICON_SIZE)
                    .style(palette::svg::icon_muted),
                container(
                    emoji_text::channel_name(name, names)
                        .size(NAME_SIZE)
                        .line_height(NAME_LINE)
                        .font(FONT_SANS_SEMIBOLD),
                )
                .clip(true),
            ]
            .spacing(CRUMB_GAP)
            .align_y(Center),
        )
        .padding(0)
        .on_press(Message::Parent(*parent))
        .style(|theme: &Theme, status| button::Style {
            text_color: if matches!(status, button::Status::Hovered | button::Status::Pressed) {
                theme.colors().text_primary
            } else {
                theme.colors().text_secondary
            },
            ..button::Style::default()
        });
        // `max-width: 40%` of the bar, about this much of the screenshot window's.
        title = title
            .push(container(crumb).max_width(CRUMB_MAX_WIDTH).clip(true))
            .push(
                container(
                    svg(icons::svg(IconName::CaretRight))
                        .width(CARET)
                        .height(CARET)
                        .style(|theme: &Theme, _| svg::Style {
                            color: Some(theme.colors().text_tertiary),
                        }),
                )
                .padding([0.0, CARET_MARGIN]),
            );
    }
    let name = row![
        svg(icons::svg(IconName::Chats))
            .width(ICON_SIZE)
            .height(ICON_SIZE)
            .style(palette::svg::icon_muted),
        container(
            emoji_text::channel_name(&header.name, names)
                .size(NAME_SIZE)
                .line_height(NAME_LINE)
                .font(FONT_SANS_SEMIBOLD),
        )
        .clip(true),
    ]
    .spacing(8)
    .align_y(Center);
    title = title.push(container(name).clip(true));
    crate::screens::main::message_actions::row_input(
        container(title).width(Fill).clip(true).into(),
        Message::Menu,
        None,
    )
}

/// The thread's buttons, in the original's order.
pub fn buttons<'a>(model: &CrumbModel) -> Vec<Element<'a, Message>> {
    let header = &model.header;
    let mut buttons = Vec::new();
    if header.joined {
        let icon = if header.muted {
            IconName::BellSlash
        } else {
            IconName::Bell
        };
        buttons.push(tool_button(
            icon,
            header.muted,
            Message::Notifications,
            t(NOTIFICATION_SETTINGS),
        ));
    }
    if header.browser {
        buttons.push(tool_button(
            IconName::Chats,
            model.browser_open,
            Message::Browser,
            t(THREADS),
        ));
    }
    if header.members {
        buttons.push(tool_button(
            IconName::Users,
            model.members_open,
            Message::Members,
            t(THREAD_MEMBERS),
        ));
    }
    buttons
}

/// A header button (`ChannelHeaderIcon`) that reports where it is when clicked.
pub(crate) fn tool_button<'a, M: Clone + 'a>(
    icon: IconName,
    on: bool,
    message: impl Fn(Rectangle) -> M + 'a,
    label: &str,
) -> Element<'a, M> {
    let glyph = container(
        svg(icons::svg(icon))
            .width(ICON_SIZE)
            .height(ICON_SIZE)
            .style(move |theme: &Theme, status| svg::Style {
                color: Some(if on || status == svg::Status::Hovered {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_primary_muted
                }),
            }),
    )
    .width(TOOL_BUTTON)
    .height(TOOL_BUTTON)
    .center(TOOL_BUTTON);
    let trigger = popout::trigger(glyph, message);
    tooltip_for(trigger, label, Position::Bottom).into()
}
