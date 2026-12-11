//! The channel Invites tab (Server administration spec §3.6; `CT/ChannelInvitesTab.{tsx,
//! module.css}`, `feat/invite/components/DisableInvitesButton.tsx`).
//!
//! ```text
//! Invites
//! Manage invite links for this channel.
//! [Create invite] [Pause invites]          (the pause button with MANAGE_GUILD)
//! (the list: invite_list, without the channel column)
//! ```
//!
//! The list is [`invite_list`](super::super::invite_list)'s, shared with the community
//! tab, and so are the heading and the pause button ([`guild::invites`]). "Create invite"
//! opens the invite modal Daily use built
//! ([`InviteAction::Create`](flaxative_core::InviteAction::Create)); it is disabled while the
//! list loads or without the right to invite (`canInviteToChannel`), and is the empty
//! slate's action too.

use flaxative_core::admin::bans::ListState;
use flaxative_core::admin::invites::InviteListModel;
use flaxative_core::{App, InviteAction, UserAction};
use flaxative_i18n::t;
use fluxer_proto::Snowflake;
use iced::widget::{column, row};
use iced::{Fill, Length};

pub use flaxative_core::admin::invites::{CHANNEL_INVITES_SUBTITLE, CREATE_INVITE};

use super::super::guild::invites as guild_invites;
use super::super::invite_list;
use crate::Element;
use crate::screens::main::media;
use crate::theme::icons::IconName;
use crate::widgets::button as buttons;

/// `.container { gap: 1rem }`; `.buttonGroup { gap: 0.5rem }`.
const GAP: f32 = 16.0;
const BUTTONS_GAP: f32 = 8.0;
/// `Button small`: 2 rem high.
const SMALL_BUTTON: f32 = 32.0;

/// What the user did on the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// The list and the pause button, as on the community tab.
    Invites(guild_invites::Message),
    /// "Create invite".
    Create,
}

/// What the store is told; `channel_id` is the open channel.
#[must_use]
pub fn update(message: Message, channel_id: Snowflake) -> Vec<UserAction> {
    match message {
        Message::Invites(message) => guild_invites::update(message),
        Message::Create => vec![UserAction::Invite(InviteAction::Create { channel_id })],
    }
}

/// The page.
pub fn view<'a>(
    app: &'a App,
    model: &InviteListModel,
    media: &'a media::State,
) -> Element<'a, Message> {
    let loading = matches!(model.state, ListState::Loading);
    let create = buttons::primary(t(CREATE_INVITE))
        .height(SMALL_BUTTON)
        .padding([6, 12])
        .width(Length::Shrink)
        .on_press_maybe((model.can_create && !loading).then_some(Message::Create));
    let mut controls = row![create].spacing(BUTTONS_GAP);
    if model.can_pause {
        controls = controls.push(guild_invites::pause(app, model).map(Message::Invites));
    }
    let list: Element<'a, Message> = match (&model.state, &model.empty_text) {
        // `StatusSlate` with "Create invite" as its action while the user may invite.
        (ListState::Rows(_), Some(notice)) => invite_list::slate(
            IconName::UserPlus,
            notice,
            model
                .can_create
                .then_some((t(CREATE_INVITE), Message::Create)),
        ),
        _ => invite_list::view(app, model, media)
            .map(|message| Message::Invites(guild_invites::Message::List(message))),
    };
    column![
        guild_invites::heading(model.title, model.subtitle),
        controls,
        list
    ]
    .spacing(GAP)
    .width(Fill)
    .into()
}
