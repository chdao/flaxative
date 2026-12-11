//! The leave confirm, shared by "Leave group" and "Leave community"
//! (`fork:fluxer_app/src/features/guild/components/modals/LeaveConfirmModal.tsx`,
//! `feat/guild/hooks/{useLeaveGroup,useLeaveGuild}.tsx`): a small modal with the question,
//! "Leave silently" for a group, then Cancel and the red button.
//!
//! The store asks for it (`Confirm::LeaveGroup`, `Confirm::LeaveGuild`); the switch is this
//! view's ([`State`]). Neither modal has the original's "Delete my messages" switch: with
//! it the server asks for sudo verification (Daily use spec §13, §17 Q11).

use flaxative_core::chat::Confirm;
use flaxative_core::invites::{
    LEAVE_COMMUNITY_BODY, LEAVE_COMMUNITY_CANCEL, LEAVE_COMMUNITY_TITLE,
};
use flaxative_core::social::{ConfirmSwitch, confirm_accept, confirm_text};
use flaxative_core::{App, UserAction};
use flaxative_i18n::t;
use iced::widget::text::LineHeight;
use iced::widget::{column, row, text, toggler};
use iced::{Center, Fill, Pixels};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::palette;
use crate::widgets::{button, modal};

/// The view's half: "Leave silently" is on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub silent: bool,
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaveModel {
    pub title: String,
    pub body: String,
    /// The red button: the title again.
    pub confirm: String,
    pub cancel: String,
    /// "Leave silently" (a group only), and whether it is on.
    pub switch: Option<(ConfirmSwitch, bool)>,
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Silent(bool),
    /// Cancel, Escape, the backdrop.
    Cancel,
    Confirm,
}

/// The leave confirm the store asks for, if it asks for one.
#[must_use]
pub fn model(app: &App, state: &State) -> Option<LeaveModel> {
    let confirm = app.chat.confirm.as_ref()?;
    match confirm {
        Confirm::LeaveGroup { .. } => {
            let text = confirm_text(app, confirm)?;
            Some(LeaveModel {
                title: text.title,
                body: text.body,
                confirm: text.confirm,
                cancel: text.cancel,
                switch: text.switch.map(|switch| (switch, state.silent)),
            })
        }
        Confirm::LeaveGuild { .. } => Some(LeaveModel {
            title: t(LEAVE_COMMUNITY_TITLE).to_owned(),
            body: t(LEAVE_COMMUNITY_BODY).to_owned(),
            confirm: t(LEAVE_COMMUNITY_TITLE).to_owned(),
            cancel: t(LEAVE_COMMUNITY_CANCEL).to_owned(),
            switch: None,
        }),
        _ => None,
    }
}

/// Applies `message` and says what the store is told; the switch starts off at every
/// opening.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    match message {
        Message::Silent(on) => {
            state.silent = on;
            Vec::new()
        }
        Message::Cancel => {
            state.silent = false;
            vec![UserAction::CloseConfirm]
        }
        Message::Confirm => {
            let accept = model(app, state).and_then(|_| accept(app, state.silent));
            state.silent = false;
            accept.into_iter().collect()
        }
    }
}

/// What the red button sends: the leave re-sent confirmed, with the switch.
fn accept(app: &App, silent: bool) -> Option<UserAction> {
    match app.chat.confirm.as_ref()? {
        confirm @ Confirm::LeaveGroup { .. } => confirm_accept(confirm, silent),
        Confirm::LeaveGuild { guild_id } => Some(UserAction::LeaveGuild {
            guild_id: *guild_id,
            confirmed: true,
        }),
        _ => None,
    }
}

/// `base` with the modal of `model` over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &LeaveModel,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Cancel);
    modal::over(base, view(model).map(wrap), close)
}

/// The card.
pub fn view<'a>(model: &LeaveModel) -> Element<'a, Message> {
    let mut content = column![modal::description(model.body.clone())].spacing(16);
    if let Some((switch, on)) = &model.switch {
        content = content.push(
            row![
                column![
                    text(switch.label.clone())
                        .size(14)
                        .line_height(LineHeight::Absolute(Pixels(20.0)))
                        .font(FONT_SANS_MEDIUM),
                    text(switch.description.clone())
                        .size(12)
                        .line_height(LineHeight::Absolute(Pixels(16.0)))
                        .style(|theme: &Theme| text::Style {
                            color: Some(theme.colors().text_primary_muted),
                        }),
                ]
                .spacing(4)
                .width(Fill),
                toggler(*on).size(20).on_toggle(Message::Silent),
            ]
            .spacing(12)
            .align_y(Center),
        );
    }
    modal::card(
        &model.title,
        None,
        content.into(),
        vec![
            button::secondary(&model.cancel)
                .on_press(Message::Cancel)
                .into(),
            button::secondary(&model.confirm)
                .width(iced::Length::Shrink)
                .style(palette::button::danger)
                .on_press(Message::Confirm)
                .into(),
        ],
        modal::SMALL,
    )
}
