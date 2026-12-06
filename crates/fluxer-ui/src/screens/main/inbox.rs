//! The inbox popout (`messaging/components/popouts/InboxPopout.{tsx,module.css}`,
//! `SavedMessagesContent.tsx`, `RecentMentionsContent.tsx`, `InboxMessageHeader.module.css`):
//! a 2.875 rem column of tabs on the left ("Bookmarks", "Mentions"; the original's "Unread"
//! tab is not built, spec §1), and the tab's messages as cards under a header naming their
//! channel (click it to jump), with "Jump" on hover and, on a bookmark, an X that removes it.
//! A bookmark the user lost access to is a warning line. Empty and end states as the original.
//! An entry's message answers as in its channel (links, author, pictures, embeds, spoilers;
//! `main::update` takes [`Message::Row`], #849); as in the original
//! (`readonlyBehaviorOverrides`) it has no message menu.
//!
//! The popout is 600 × 900 (min 440 × 400), opened under the header's inbox button
//! (`position="bottom-end"`), shrunk to the window.

use fluxer_core::chat::InboxTab;
use fluxer_core::{App, UserAction};
use fluxer_proto::{Message as ProtoMessage, Snowflake};
use iced::widget::{Column, button, column, container, row, scrollable, space, svg, text};
use iced::{Border, Center, Fill, Length, Padding, Pixels};

use crate::Element;
use crate::screens::main::channel_name;
use crate::screens::main::search::results::{
    CardCtx, card, jump_button, message_preview, state_view,
};
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::emoji_text;
use crate::widgets::tooltip::tooltip_for;

/// `INBOX_POPOUT_DEFAULT_SIZE`.
pub const WIDTH: f32 = 600.0;
pub const HEIGHT: f32 = 900.0;
/// `INBOX_POPOUT_MIN_SIZE`.
pub const MIN_WIDTH: f32 = 440.0;
pub const MIN_HEIGHT: f32 = 400.0;
/// `.sidebar`: 2.875 rem; `.sidebarTab`: 1.875 rem.
const SIDEBAR: f32 = 46.0;
const TAB: f32 = 30.0;
/// `RECENT_MENTIONS_RETENTION_DAYS`.
const MENTION_RETENTION_DAYS: u32 = 7;
/// `.previewCard`: 0.5 rem corners.
const CARD_RADIUS: f32 = 8.0;
/// `.headerIconButton`: 1.75 rem with a 1 rem icon.
const HEADER_BUTTON: f32 = 28.0;

/// What the user did in the popout.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Close,
    Tab(InboxTab),
    Jump {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// The X of a bookmark: "Remove bookmark".
    RemoveBookmark {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// Something happened in an entry's message (a link, a mention, a picture): what
    /// happens in its row in the channel (`main::update` takes it, #849). The inbox has no
    /// message menu (`readonlyBehaviorOverrides`: `disableContextMenu`).
    Row {
        channel_id: Snowflake,
        message_id: Snowflake,
        event: crate::widgets::message_row::Message,
    },
}

/// A tab button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabModel {
    pub tab: InboxTab,
    pub label: &'static str,
    pub selected: bool,
}

/// One entry of the open tab.
#[derive(Clone, Debug, PartialEq)]
pub struct CardModel {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    /// `None`: a bookmark the user can no longer see.
    pub message: Option<ProtoMessage>,
    /// The channel's name, over the card.
    pub channel_label: String,
    /// The community's name under it (none in a DM).
    pub guild_label: Option<String>,
    /// The card has an X (bookmarks).
    pub removable: bool,
}

/// What the open tab shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Loading,
    Empty {
        heading: &'static str,
        text: String,
    },
    Cards {
        cards: Vec<CardModel>,
        /// The end state's heading and line.
        end: (&'static str, &'static str),
    },
}

/// The popout's model.
#[derive(Clone, Debug, PartialEq)]
pub struct InboxModel {
    pub tabs: [TabModel; 2],
    pub body: Body,
}

/// The model of the open popout; `None` while it is closed.
#[must_use]
pub fn model(app: &App) -> Option<InboxModel> {
    let inbox = &app.chat.inbox;
    let open = inbox.open?;
    let tab = |tab, label| TabModel {
        tab,
        label,
        selected: open == tab,
    };
    let tabs = [
        tab(InboxTab::Bookmarks, "Bookmarks"),
        tab(InboxTab::Mentions, "Mentions"),
    ];
    let labels = |channel_id: Snowflake| {
        let channel = app.channels.by_id.get(&channel_id);
        let name = channel.map_or_else(String::new, |channel| channel_name(app, channel));
        let guild = channel
            .and_then(|channel| channel.guild_id)
            .and_then(|guild| app.guilds.by_id.get(&guild))
            .map(|record| record.guild.name.clone());
        (name, guild)
    };
    let body = match open {
        InboxTab::Bookmarks if !inbox.bookmarks_loaded => Body::Loading,
        InboxTab::Mentions if !inbox.mentions_loaded => Body::Loading,
        InboxTab::Bookmarks if inbox.bookmarks.is_empty() => Body::Empty {
            heading: "No bookmarks",
            text: "Bookmark messages to save them for later.".to_owned(),
        },
        InboxTab::Mentions if inbox.mentions.is_empty() => Body::Empty {
            heading: "No mentions yet",
            text: format!("Mentions of you show up here for {MENTION_RETENTION_DAYS} days."),
        },
        InboxTab::Bookmarks => Body::Cards {
            cards: inbox
                .bookmarks
                .iter()
                .map(|entry| {
                    let (channel_label, guild_label) = labels(entry.channel_id);
                    CardModel {
                        channel_id: entry.channel_id,
                        message_id: entry.message_id,
                        message: entry.message.clone(),
                        channel_label,
                        guild_label,
                        removable: true,
                    }
                })
                .collect(),
            end: ("You've reached the end", "That's all of them."),
        },
        InboxTab::Mentions => Body::Cards {
            cards: inbox
                .mentions
                .iter()
                .map(|message| {
                    let (channel_label, guild_label) = labels(message.channel_id);
                    CardModel {
                        channel_id: message.channel_id,
                        message_id: message.id,
                        message: Some(message.clone()),
                        channel_label,
                        guild_label,
                        removable: false,
                    }
                })
                .collect(),
            end: (
                "You've reached the end",
                "You've seen all your recent mentions. More will appear here soon.",
            ),
        },
    };
    Some(InboxModel { tabs, body })
}

/// What `message` tells the store.
#[must_use]
pub fn update(message: Message, app: &App) -> Vec<UserAction> {
    match message {
        Message::Close => vec![UserAction::CloseInbox],
        Message::Tab(tab) => {
            if app.chat.inbox.open == Some(tab) {
                Vec::new()
            } else {
                vec![UserAction::OpenInbox(tab)]
            }
        }
        Message::Jump {
            channel_id,
            message_id,
        } => {
            let mut actions = vec![UserAction::CloseInbox];
            actions.extend(crate::screens::main::search::jump(
                app, channel_id, message_id,
            ));
            actions
        }
        Message::RemoveBookmark {
            channel_id,
            message_id,
        } => vec![UserAction::ToggleBookmark {
            channel_id,
            message_id,
        }],
        // The message view's (`main::update` takes it first).
        Message::Row { .. } => Vec::new(),
    }
}

/// The popout card, `size` (width, height) shrunk to what the window leaves.
pub fn view<'a>(model: &InboxModel, ctx: CardCtx<'_>, size: (f32, f32)) -> Element<'a, Message> {
    let mut tabs = Column::new().spacing(8.0).align_x(Center).width(Fill);
    for tab in &model.tabs {
        tabs = tabs.push(tab_button(*tab));
    }
    let sidebar = container(tabs)
        .width(SIDEBAR)
        .height(Fill)
        .padding([8.0, 0.0]);
    let divider =
        container(space().width(1.0).height(Fill)).style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            ..container::Style::default()
        });

    let body: Element<'a, Message> = match &model.body {
        Body::Loading => container(
            svg(icons::svg(IconName::CircleNotch))
                .width(32.0)
                .height(32.0)
                .style(palette::svg::icon_muted),
        )
        .center(Fill)
        .into(),
        Body::Empty { heading, text } => {
            container(state_view(IconName::Sparkle, 80.0, heading, text))
                .center(Fill)
                .into()
        }
        Body::Cards { cards, end } => {
            let mut list = Column::new().width(Fill);
            for entry in cards {
                list = list.push(entry_view(entry, ctx));
            }
            list = list.push(
                container(state_view(IconName::FlagCheckered, 48.0, end.0, end.1))
                    .center_x(Fill)
                    .padding([24.0, 0.0]),
            );
            scrollable(container(list).padding(Padding {
                top: 8.0,
                right: 12.0,
                bottom: 12.0,
                left: 12.0,
            }))
            .height(Fill)
            .style(palette::scrollable::default)
            .into()
        }
    };

    let (width, height) = size;
    container(row![sidebar, divider, body])
        .width(Length::Fixed(width.max(MIN_WIDTH)))
        .height(Length::Fixed(height.max(MIN_HEIGHT)))
        .clip(true)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_tertiary.into()),
                text_color: Some(colors.text_primary),
                border: Border {
                    color: colors.background_modifier_accent,
                    width: 1.0,
                    radius: 8.0.into(),
                },
                ..container::Style::default()
            }
        })
        .into()
}

/// `.sidebarTab`: the tab's icon on `--background-modifier-selected` while selected.
fn tab_button<'a>(tab: TabModel) -> Element<'a, Message> {
    let icon = match tab.tab {
        InboxTab::Bookmarks => IconName::BookmarkSimple,
        InboxTab::Mentions => IconName::At,
    };
    let selected = tab.selected;
    let button = button(
        container(svg(icons::svg(icon)).width(16.0).height(16.0).style(
            move |theme: &Theme, status| svg::Style {
                color: Some(if selected || status == svg::Status::Hovered {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_primary_muted
                }),
            },
        ))
        .center(Fill),
    )
    .width(TAB)
    .height(TAB)
    .padding(0)
    .on_press(Message::Tab(tab.tab))
    .style(move |theme: &Theme, status| {
        let colors = theme.colors();
        let background = if selected {
            Some(colors.background_modifier_selected.into())
        } else if status == button::Status::Hovered {
            Some(colors.background_modifier_hover.into())
        } else {
            None
        };
        button::Style {
            background,
            border: Border {
                radius: 6.0.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    });
    tooltip_for(button, tab.label, iced::widget::tooltip::Position::Right).into()
}

/// One entry: the channel header with its X, then the message card (`.messageCard`).
fn entry_view<'a>(entry: &CardModel, ctx: CardCtx<'_>) -> Element<'a, Message> {
    let jump = Message::Jump {
        channel_id: entry.channel_id,
        message_id: entry.message_id,
    };
    let Some(message) = &entry.message else {
        return lost_bookmark(entry);
    };
    let names = ctx.names();
    let mut source = column![
        emoji_text::name(&entry.channel_label, names.as_ref())
            .size(14.0)
            .line_height(18.0)
            .font(FONT_SANS_SEMIBOLD)
    ]
    .spacing(2.0);
    if let Some(guild) = &entry.guild_label {
        source = source.push(
            emoji_text::name(guild, names.as_ref())
                .size(12.0)
                .line_height(16.0)
                .style(palette::text::muted),
        );
    }
    let source = button(source)
        .padding(0)
        .on_press(jump.clone())
        .style(|theme: &Theme, _| button::Style {
            text_color: theme.colors().text_primary,
            ..button::Style::default()
        });
    let remove = entry.removable.then(|| {
        tooltip_for(
            header_button(Message::RemoveBookmark {
                channel_id: entry.channel_id,
                message_id: entry.message_id,
            }),
            "Remove bookmark",
            iced::widget::tooltip::Position::Top,
        )
    });
    // `.header`: 0.625 rem above and below, the actions at the end.
    let header = container(
        row![container(source).width(Fill).clip(true)]
            .push(remove)
            .spacing(12.0)
            .align_y(Center),
    )
    .padding([10.0, 0.0]);
    let (channel_id, message_id) = (message.channel_id, message.id);
    let preview = message_preview(message, ctx, move |event| Message::Row {
        channel_id,
        message_id,
        event,
    });
    container(column![
        header,
        card(preview, jump_button(jump), false, CARD_RADIUS)
    ])
    .padding(Padding {
        bottom: 8.0,
        ..Padding::ZERO
    })
    .into()
}

/// `.headerIconButton` with an X.
fn header_button<'a>(on_press: Message) -> iced::widget::Button<'a, Message, Theme> {
    button(
        container(svg(icons::svg(IconName::X)).width(16.0).height(16.0).style(
            |theme: &Theme, status| svg::Style {
                color: Some(if status == svg::Status::Hovered {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_primary_muted
                }),
            },
        ))
        .center(Fill),
    )
    .width(HEADER_BUTTON)
    .height(HEADER_BUTTON)
    .padding(0)
    .on_press(on_press)
    .style(|theme: &Theme, status| {
        let colors = theme.colors();
        button::Style {
            background: Some(
                if status == button::Status::Hovered {
                    colors.background_modifier_hover
                } else {
                    colors.background_secondary
                }
                .into(),
            ),
            border: Border {
                radius: 6.0.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    })
}

/// `SavedMessageMissingCard`: the warning and "Remove".
fn lost_bookmark<'a>(entry: &CardModel) -> Element<'a, Message> {
    let warning = |theme: &Theme| text::Style {
        color: Some(theme.colors().text_warning),
    };
    container(
        row![
            svg(icons::svg(IconName::WarningCircle))
                .width(20.0)
                .height(20.0)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_warning),
                }),
            text("You lost access to this saved message. Remove?")
                .size(14.0)
                .line_height(Pixels(20.0))
                .width(Fill)
                .style(warning),
            crate::widgets::button::secondary("Remove").on_press(Message::RemoveBookmark {
                channel_id: entry.channel_id,
                message_id: entry.message_id,
            }),
        ]
        .spacing(10.0)
        .align_y(Center),
    )
    .padding(12.0)
    .style(|theme: &Theme| container::Style {
        border: Border {
            color: theme.colors().background_header_secondary,
            width: 1.0,
            radius: CARD_RADIUS.into(),
        },
        ..container::Style::default()
    })
    .into()
}
