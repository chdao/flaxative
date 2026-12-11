//! The prompt of a call that rings for the user: who calls, Reject and Accept
//! (`fork:fluxer_app/src/features/voice/components/{IncomingCallUI.tsx,IncomingCallUI.module.css,IncomingCallOverlayConstants.ts}`).
//!
//! ```text
//! +----------------------+
//! |        ----          |   drag pill
//! |  (phone) Incoming call|
//! |        ( ava )       |
//! |         Ada L.       |
//! |       Voice call     |
//! |    (X)        (O)    |
//! |   Reject     Accept  |
//! +----------------------+
//! ```
//!
//! The card sits where the original first puts it, in the middle of the window, over
//! whatever screen is open. Left out: dragging it elsewhere, and "Ignore" (silence the ring
//! without answering), which the store has no action for yet.
//!
//! With several accounts (multi-instance spec §8, plan Task 30) a call that rings on any
//! account shows ([`client_model`], from `flaxative_core::voice::ringing`), and the header names
//! the account it rings on: "Incoming call · elsewhere.example", its group label as the rail
//! shows it. With one account the card is today's.
//!
//! The `--ic-*` colours are the values `IncomingCallUI.module.css` writes out; they are not
//! theme tokens.

use std::f32::consts::PI;

use flaxative_core::media_urls::default_avatar_index;
use flaxative_core::{AccountKey, App, ClientSnapshot};
use flaxative_i18n::{msg, t, tc};
use fluxer_proto::{ChannelType, Snowflake};
use iced::gradient::Linear;
use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, svg, text};
use iced::{
    Background, Center, Color, Fill, Gradient, Padding, Pixels, Radians, Shadow, Top, Vector,
    border,
};

use super::Message;
use crate::Element;
use crate::screens::main::model::channel_name;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::widgets::avatar;

/// `INCOMING_CALL_DESCRIPTOR`: the card's header.
pub const INCOMING_CALL: &str = msg!("Incoming call");
/// `VOICE_CALL_DESCRIPTOR`: under the caller's name.
pub const VOICE_CALL: &str = msg!("Voice call");
/// `INCOMING_CALL_ACCEPT_ACTION_DESCRIPTOR`, `INCOMING_CALL_REJECT_ACTION_DESCRIPTOR`.
pub const ACCEPT: &str = msg!(ctx: "incoming-call-action", "Accept");
pub const REJECT: &str = msg!("Reject");

/// `INCOMING_CALL_OVERLAY_WIDTH` × `INCOMING_CALL_OVERLAY_HEIGHT`: the box the original
/// centres in the window; the card is at its top.
const OVERLAY_WIDTH: f32 = 320.0;
const OVERLAY_HEIGHT: f32 = 400.0;
/// `--ic-radius: 1.75rem`.
const RADIUS: f32 = 28.0;
/// `--ic-padding-top: 1.625rem`, `--ic-padding-x: 1.5rem`, `--ic-padding-bottom: 1.375rem`.
const PADDING: Padding = Padding {
    top: 26.0,
    right: 24.0,
    bottom: 22.0,
    left: 24.0,
};
/// `--ic-drag-handle-height: 1.125rem`, the pill `2.25rem` × `0.3125rem`, `0.25rem` above
/// the handle's bottom.
const HANDLE_HEIGHT: f32 = 18.0;
const PILL: (f32, f32) = (36.0, 5.0);
const PILL_BOTTOM: f32 = 4.0;
/// `.header`: `font-size: 0.8125rem`, icon `14`, `gap: 0.375rem`, `margin-bottom: 1.125rem`.
const HEADER_SIZE: f32 = 13.0;
const HEADER_ICON: f32 = 14.0;
const HEADER_GAP: f32 = 6.0;
const HEADER_BELOW: f32 = 18.0;
/// `--ic-avatar-size: 6rem` around a `size={80}` avatar; `margin-bottom: 1rem`.
const AVATAR_BOX: f32 = 96.0;
const AVATAR: f32 = 80.0;
const AVATAR_BELOW: f32 = 16.0;
/// `--ic-name-size: 1.375rem` at `line-height: 1.2`; `--ic-subtitle-size: 0.875rem`,
/// `margin-top: 0.25rem`; `.callerInfo { margin-bottom: 1.75rem }`.
const NAME_SIZE: f32 = 22.0;
const SUBTITLE_SIZE: f32 = 14.0;
const SUBTITLE_ABOVE: f32 = 4.0;
const INFO_BELOW: f32 = 28.0;
/// `--ic-circle-size: 4rem`, `--ic-circle-gap: 3.5rem`, the glyph `28`; `.actionGroup
/// { gap: 0.625rem }`, `--ic-action-label-size: 0.8125rem`; `.actions { margin-bottom:
/// 0.875rem }`.
const CIRCLE: f32 = 64.0;
const CIRCLE_GAP: f32 = 56.0;
const CIRCLE_ICON: f32 = 28.0;
const LABEL_GAP: f32 = 10.0;
const LABEL_SIZE: f32 = 13.0;
const ACTIONS_BELOW: f32 = 14.0;

/// `--ic-surface-top`, `--ic-surface-bottom`, `--ic-surface-border`.
const SURFACE_TOP: Color = palette::incoming_call::SURFACE_TOP;
const SURFACE_BOTTOM: Color = palette::incoming_call::SURFACE_BOTTOM;
const SURFACE_BORDER: Color = palette::on_dark(0.08);
/// `--ic-text-primary`, `--ic-text-secondary`, `--ic-text-action`, `--ic-drag-pill-color`,
/// `--ic-avatar-bg`.
const TEXT_PRIMARY: Color = Color::WHITE;
const TEXT_SECONDARY: Color = palette::incoming_call::TEXT_SECONDARY;
const TEXT_ACTION: Color = palette::incoming_call::TEXT_ACTION;
const PILL_COLOR: Color = palette::incoming_call::PILL;
const AVATAR_BG: Color = palette::on_dark(0.04);
/// `--ic-accept-bg: #34c759`, `--ic-accept-bg-hover: #30d158`, `--ic-reject-bg: #ff3b30`,
/// `--ic-reject-bg-hover: #ff453a`.
const ACCEPT_BG: Color = palette::incoming_call::ACCEPT_BG;
const ACCEPT_BG_HOVER: Color = palette::incoming_call::ACCEPT_BG_HOVER;
const REJECT_BG: Color = palette::incoming_call::REJECT_BG;
const REJECT_BG_HOVER: Color = palette::incoming_call::REJECT_BG_HOVER;

/// The call that rings for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncomingModel {
    pub channel_id: Snowflake,
    /// The other person of a DM; a group DM's name.
    pub caller: String,
    /// The other person of a DM; `None` in a group DM.
    pub caller_id: Option<Snowflake>,
    /// The caller's avatar (`IncomingCallUI.tsx:197-203`, `size={80}`), or the default one
    /// the group DM's.
    pub avatar: flaxative_core::Avatar,
    /// The group label of the account the call rings on, when the client has several
    /// (multi-instance spec §8); `None` with one, and from [`model`], which sees one store.
    pub account: Option<String>,
}

/// The prompt to show, if a call rings for the user (`Calls::incoming`).
#[must_use]
pub fn model(app: &App) -> Option<IncomingModel> {
    let channel_id = app.voice.calls.incoming?;
    let me = app.session.user().map(|user| user.id);
    let channel = app.channels.by_id.get(&channel_id);
    let caller_id = channel
        .filter(|channel| channel.r#type == ChannelType::Dm)
        .and_then(|channel| {
            channel
                .recipients
                .iter()
                .map(|user| user.id)
                .find(|id| Some(*id) != me)
        });
    let caller = channel
        .map(|channel| channel_name(app, channel))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| t(INCOMING_CALL).to_owned());
    Some(IncomingModel {
        channel_id,
        caller,
        caller_id,
        avatar: match caller_id {
            Some(caller) => crate::screens::main::media::user_avatar(app, caller, None),
            None => flaxative_core::Avatar::Default(default_avatar_index(channel_id)),
        },
        account: None,
    })
}

/// The call that rings for the user on any account of the client `snapshot` (multi-instance
/// spec §8): `flaxative_core::voice::ringing` picks it (the front account's, else the first in
/// rail order that rings), and the prompt is that account's, named by its group label when
/// the client has several accounts ([`super::super::account_label`]). With the account's key,
/// to whom its answer goes. `None` while no listed account rings.
#[must_use]
pub fn client_model(snapshot: &ClientSnapshot) -> Option<(AccountKey, IncomingModel)> {
    let ringing = flaxative_core::voice::ringing(&snapshot.view())?;
    let (_, app) = snapshot
        .accounts
        .iter()
        .find(|(key, _)| *key == ringing.account)?;
    let mut incoming = model(app)?;
    incoming.account = super::super::account_label(snapshot, ringing.account);
    Some((ringing.account, incoming))
}

/// `content` with the prompt over it, in the middle, when a call rings.
pub fn over<'a, M: 'a>(
    content: Element<'a, M>,
    incoming: Option<&IncomingModel>,
    media: &crate::screens::main::media::State,
    map: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    match incoming {
        // A stack all the same, so a ring leaves the screen's widget state alone (#552).
        None => crate::widgets::covered::alone(content),
        Some(incoming) => iced::widget::stack![
            content,
            container(
                container(view(incoming, media).map(map))
                    .width(OVERLAY_WIDTH)
                    .height(OVERLAY_HEIGHT)
                    .align_y(Top),
            )
            .center(Fill),
        ]
        .into(),
    }
}

/// The header's words: "Incoming call", followed with several accounts by the account the
/// call rings on ("Incoming call · elsewhere.example", as a notification's title carries its
/// group label, spec §7), cut with an ellipsis where the card's content ends.
#[must_use]
pub fn header_text(account: Option<&str>) -> String {
    match account {
        None => t(INCOMING_CALL).to_owned(),
        Some(label) => {
            let room = OVERLAY_WIDTH - PADDING.left - PADDING.right - HEADER_ICON - HEADER_GAP;
            crate::screens::main::status_popout::ellipsize(
                &format!("{} · {label}", t(INCOMING_CALL)),
                room,
                HEADER_SIZE,
            )
        }
    }
}

/// The card.
pub fn view<'a>(
    incoming: &IncomingModel,
    media: &crate::screens::main::media::State,
) -> Element<'a, Message> {
    let header = row![
        svg(icons::svg(IconName::PhoneIncoming))
            .width(HEADER_ICON)
            .height(HEADER_ICON)
            .style(|_theme: &Theme, _| svg::Style {
                color: Some(TEXT_SECONDARY),
            }),
        text(header_text(incoming.account.as_deref()))
            .size(HEADER_SIZE)
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .color(TEXT_SECONDARY),
    ]
    .spacing(HEADER_GAP)
    .align_y(Center);

    let avatar = container(avatar::view_on::<Message>(
        media.avatar(&incoming.avatar, crate::screens::main::media::Animate::No),
        AVATAR,
        None,
        SURFACE_TOP,
    ))
    .center(AVATAR_BOX)
    .style(|_theme: &Theme| container::Style {
        background: Some(AVATAR_BG.into()),
        border: border::rounded(AVATAR_BOX / 2.0),
        shadow: Shadow {
            color: palette::shadow(0.45),
            offset: Vector::new(0.0, 12.0),
            blur_radius: 28.0,
        },
        ..container::Style::default()
    });

    let name = text(incoming.caller.clone())
        .size(NAME_SIZE)
        .line_height(1.2)
        .font(FONT_SANS_SEMIBOLD)
        .wrapping(Wrapping::None)
        .color(TEXT_PRIMARY);
    // `white-space: nowrap; overflow: hidden`: a long name is cut at the card's edge.
    let name = container(name).width(Fill).center_x(Fill).clip(true);
    let subtitle = text(t(VOICE_CALL))
        .size(SUBTITLE_SIZE)
        .line_height(Pixels(SUBTITLE_SIZE * 1.4))
        .color(TEXT_SECONDARY);
    let info = column![name, Space::new().height(SUBTITLE_ABOVE), subtitle].align_x(Center);

    let actions = row![
        action(Action::Reject, Message::Decline(incoming.channel_id)),
        action(Action::Accept, Message::Accept(incoming.channel_id)),
    ]
    .spacing(CIRCLE_GAP);

    let stack = column![
        header,
        Space::new().height(HEADER_BELOW),
        avatar,
        Space::new().height(AVATAR_BELOW),
        info,
        Space::new().height(INFO_BELOW),
        actions,
        Space::new().height(ACTIONS_BELOW),
    ]
    .align_x(Center)
    .width(Fill);

    let pill = container(Space::new().width(PILL.0).height(PILL.1)).style(|_theme: &Theme| {
        container::Style {
            background: Some(PILL_COLOR.into()),
            border: border::rounded(PILL.1 / 2.0),
            ..container::Style::default()
        }
    });
    let handle = container(pill)
        .width(Fill)
        .height(HANDLE_HEIGHT)
        .align_x(Center)
        .align_y(iced::Bottom)
        .padding(Padding {
            bottom: PILL_BOTTOM,
            ..Padding::ZERO
        });

    // The handle lies over the top of the padding; the stack starts below it.
    let content = iced::widget::stack![container(stack).padding(PADDING).width(Fill), handle,];
    container(content).width(OVERLAY_WIDTH).style(card).into()
}

fn card(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Gradient(Gradient::Linear(
            Linear::new(Radians(PI))
                .add_stop(0.0, SURFACE_TOP)
                .add_stop(1.0, SURFACE_BOTTOM),
        ))),
        text_color: Some(TEXT_PRIMARY),
        border: border::rounded(RADIUS).width(1.0).color(SURFACE_BORDER),
        shadow: Shadow {
            color: palette::shadow(0.55),
            offset: Vector::new(0.0, 24.0),
            blur_radius: 60.0,
        },
        ..container::Style::default()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Reject,
    Accept,
}

/// A round button with its label under it.
fn action<'a>(kind: Action, message: Message) -> Element<'a, Message> {
    let (label, rotation) = match kind {
        Action::Accept => (tc("incoming-call-action", ACCEPT), 0.0),
        // `.circleButtonIconRotated { transform: rotate(135deg) }`.
        Action::Reject => (t(REJECT), PI * 0.75),
    };
    let glyph = svg(icons::svg(IconName::Phone))
        .width(CIRCLE_ICON)
        .height(CIRCLE_ICON)
        .rotation(iced::Rotation::Floating(Radians(rotation)))
        .style(|_theme: &Theme, _| svg::Style {
            color: Some(TEXT_PRIMARY),
        });
    let circle = button(container(glyph).center(Fill))
        .width(CIRCLE)
        .height(CIRCLE)
        .padding(0)
        .on_press(message)
        .style(move |_theme: &Theme, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let (background, glow) = match (kind, hovered) {
                (Action::Accept, false) => (ACCEPT_BG, ACCEPT_BG),
                (Action::Accept, true) => (ACCEPT_BG_HOVER, ACCEPT_BG),
                (Action::Reject, false) => (REJECT_BG, REJECT_BG),
                (Action::Reject, true) => (REJECT_BG_HOVER, REJECT_BG),
            };
            button::Style {
                background: Some(background.into()),
                border: border::rounded(CIRCLE / 2.0),
                // `--ic-accept-shadow` / `--ic-reject-shadow`: `0 0.375rem 1rem` at 45 %.
                shadow: Shadow {
                    color: Color { a: 0.45, ..glow },
                    offset: Vector::new(0.0, 6.0),
                    blur_radius: 16.0,
                },
                ..button::Style::default()
            }
        });
    column![
        circle,
        text(label)
            .size(LABEL_SIZE)
            .font(FONT_SANS_MEDIUM)
            .color(TEXT_ACTION),
    ]
    .spacing(LABEL_GAP)
    .align_x(Center)
    .into()
}
