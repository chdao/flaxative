//! The community Invites tab (Server administration spec §3.5; `GT/GuildInvitesTab.tsx`,
//! `GuildInvitesTab.module.css`, `feat/invite/components/DisableInvitesButton.tsx`).
//!
//! ```text
//! Invites
//! View all invites for this community. To create a new invite, go to a channel …
//! [Pause invites]                     (MANAGE_GUILD; "Enable invites" and the notice when paused)
//! (the list: invite_list)
//! ```
//!
//! The list is [`invite_list`](super::super::invite_list)'s, shared with the channel tab.
//! "Pause invites" and "Enable invites" ask the store, which asks first
//! ([`Confirm::PauseInvites`](flaxative_core::chat::Confirm)) and then sends the guild's whole
//! `features` with `INVITES_DISABLED` added or removed.

use flaxative_core::admin::invites::InviteListModel;
use flaxative_core::admin::{AdminAction, InviteListAction};
use flaxative_core::selectors::profile::PRODUCT_NAME;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::Snowflake;
use fluxer_proto::models::guild_features;
use iced::widget::text::LineHeight;
use iced::widget::{column, row, text};
use iced::{Center, Fill, Length, Pixels};

use super::super::invite_list;
use crate::Element;
use crate::screens::main::media;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::{Theme, palette};
use crate::widgets::button as buttons;

/// `DisableInvitesButton.tsx`.
pub const PAUSE_INVITES: &str = msg!("Pause invites");
pub const ENABLE_INVITES: &str = msg!("Enable invites");
pub const INVITES_PAUSED: &str = msg!("Invites are paused for this community.");

/// `.container { gap: 1rem }`; `.title { margin-bottom: 0.5rem; font-size: 1.25rem;
/// line-height: 1.75rem }`; `.subtitle { font-size: 0.875rem; line-height: 1.25rem }`.
const GAP: f32 = 16.0;
const TITLE_GAP: f32 = 8.0;
const TITLE_SIZE: f32 = 20.0;
const TITLE_LINE: f32 = 28.0;
const SUBTITLE_SIZE: f32 = 14.0;
const SUBTITLE_LINE: f32 = 20.0;
/// `Button small`: 2 rem high.
const SMALL_BUTTON: f32 = 32.0;

/// What the user did on the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// The list.
    List(invite_list::Message),
    /// "Pause invites" (`true`) or "Enable invites" (`false`).
    SetPaused { guild_id: Snowflake, paused: bool },
}

/// What the store is told.
#[must_use]
pub fn update(message: Message) -> Vec<UserAction> {
    match message {
        Message::List(message) => invite_list::update(message),
        Message::SetPaused { guild_id, paused } => vec![UserAction::Admin(AdminAction::Invites(
            InviteListAction::SetPaused {
                guild_id,
                paused,
                confirmed: false,
            },
        ))],
    }
}

/// A tab's heading and the line under it (`.header`), shared with the Bans tab.
pub(crate) fn heading<'a, M: 'a>(title: &str, subtitle: &str) -> Element<'a, M> {
    column![
        text(title.to_owned())
            .size(TITLE_SIZE)
            .line_height(LineHeight::Absolute(Pixels(TITLE_LINE)))
            .font(FONT_SANS_SEMIBOLD)
            .style(palette::text::default),
        text(subtitle.to_owned())
            .size(SUBTITLE_SIZE)
            .line_height(LineHeight::Absolute(Pixels(SUBTITLE_LINE)))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    ]
    .spacing(TITLE_GAP)
    .width(Fill)
    .into()
}

/// The page.
pub fn view<'a>(
    app: &'a App,
    model: &InviteListModel,
    media: &'a media::State,
) -> Element<'a, Message> {
    let mut page = column![heading(model.title, model.subtitle)]
        .spacing(GAP)
        .width(Fill);
    if model.can_pause {
        page = page.push(pause(app, model));
    }
    page.push(invite_list::view(app, model, media).map(Message::List))
        .into()
}

/// `DisableInvitesButton`: the button and, while paused, why; also on the channel tab
/// (Server administration 30).
pub(crate) fn pause<'a>(app: &App, model: &InviteListModel) -> Element<'a, Message> {
    let paused = model.paused;
    let label = t(if paused {
        ENABLE_INVITES
    } else {
        PAUSE_INVITES
    });
    let button = buttons::secondary(label)
        .height(SMALL_BUTTON)
        .padding([6, 12])
        .width(Length::Shrink)
        .on_press(Message::SetPaused {
            guild_id: model.guild_id,
            paused: !paused,
        });
    let button = if paused {
        button.style(palette::button::danger)
    } else {
        button
    };
    let mut line = row![button].spacing(8).align_y(Center);
    if paused {
        let raid = app.guilds.by_id.get(&model.guild_id).is_some_and(|record| {
            record
                .guild
                .features
                .iter()
                .any(|feature| feature == guild_features::RAID_DETECTED)
        });
        let notice = if raid {
            tf!(
                msg!(
                    "Invites are paused because {productName} detected a potential raid. New users can't join right now."
                ),
                productName = PRODUCT_NAME
            )
        } else {
            t(INVITES_PAUSED).to_owned()
        };
        line = line.push(
            text(notice)
                .size(SUBTITLE_SIZE)
                .line_height(LineHeight::Absolute(Pixels(SUBTITLE_LINE)))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        );
    }
    line.into()
}
