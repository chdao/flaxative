//! "Ban details" (`feat/moderation/components/modals/BanDetailsModal.{tsx,module.css}`,
//! Server administration 24), opened from a banned user's "View details" on the Bans tab:
//! the user, the reason, when, until when for a temporary ban, and by whom; "Close" and
//! "Revoke ban", which asks first (the store closes this modal as the confirm opens).
//!
//! ```text
//! Ban details                                   [x]
//! (av) spamfarm
//!      spamfarm#1337
//! REASON      Posting scam links
//! BANNED ON   Nov 10, 2026
//! BANNED BY   (av) Charlie
//!                               [Close] [Revoke ban]
//! ```

use flaxative_core::admin::bans::{
    self, BAN_DETAILS, BANNED_BY, BANNED_ON, BanDetailsModel, CLOSE, EXPIRES, NO_REASON_PROVIDED,
    REASON, REVOKE_BAN, UNKNOWN,
};
use flaxative_core::admin::{AdminAction, BanListAction};
use flaxative_core::{App, Avatar, UserAction, user_avatar};
use flaxative_i18n::t;
use fluxer_proto::Snowflake;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Column, column, container, row, text};
use iced::{Center, Fill, Length, Padding};

use crate::Element;
use crate::screens::main::media;
use crate::theme::fonts::{FONT_SANS_ITALIC, FONT_SANS_SEMIBOLD};
use crate::theme::{Theme, palette};
use crate::widgets::{avatar, button as buttons, modal};

/// `.avatar { 3rem }`; `.userSection { gap: 0.75rem; padding: 0.5rem 0 0.25rem }`;
/// `.userInfo { gap: 0.25rem }`.
const AVATAR: f32 = 48.0;
const USER_GAP: f32 = 12.0;
const INFO_GAP: f32 = 4.0;
/// `.username { font-size: 1rem }`, `.tag { font-size: 0.8125rem }`.
const NAME_SIZE: f32 = 16.0;
const TAG_SIZE: f32 = 13.0;
/// `.details { gap: 0.75rem }`, `.detailRow { gap: 0.25rem }`; `.detailLabel { font-size:
/// 0.6875rem }`, `.detailValue { font-size: 0.9375rem }`.
const DETAILS_GAP: f32 = 12.0;
const ROW_GAP: f32 = 4.0;
const LABEL_SIZE: f32 = 11.0;
const VALUE_SIZE: f32 = 15.0;
/// The moderator's 20 px avatar, `.moderator { gap: 0.5rem }`.
const MODERATOR_AVATAR: f32 = 20.0;
const MODERATOR_GAP: f32 = 8.0;
/// `Modal.ContentLayout`'s gap.
const CONTENT_GAP: f32 = 16.0;

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// "Close", the X, Escape, the backdrop.
    Close,
    /// "Revoke ban".
    Revoke(Snowflake),
}

/// What the store is told.
#[must_use]
pub fn update(message: Message) -> Vec<UserAction> {
    vec![UserAction::Admin(match message {
        Message::Close => AdminAction::CloseModal,
        Message::Revoke(user_id) => AdminAction::Bans(BanListAction::Revoke {
            user_id,
            confirmed: false,
        }),
    })]
}

/// The avatars the modal shows, for the image loader.
#[must_use]
pub fn avatars(app: &App) -> Vec<Avatar> {
    let (Some(model), Some(endpoints)) = (bans::details_model(app), app.session.endpoints.as_ref())
    else {
        return Vec::new();
    };
    std::iter::once(&model.user)
        .chain(model.moderator.as_ref())
        .map(|user| user_avatar(endpoints, user, AVATAR as u16))
        .collect()
}

/// `base` with the modal over it while the store has one open.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &'a App,
    media: &'a media::State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let Some(model) = bans::details_model(app) else {
        return crate::widgets::covered::alone(base);
    };
    let card = view(app, &model, media).map(wrap.clone());
    modal::over(base, card, wrap(Message::Close))
}

/// The card.
pub fn view<'a>(
    app: &'a App,
    model: &BanDetailsModel,
    media: &'a media::State,
) -> Element<'a, Message> {
    let picture = |user: &fluxer_proto::models::UserPartial, size: f32| -> Element<'a, Message> {
        match app.session.endpoints.as_ref() {
            Some(endpoints) => avatar::view(
                avatar::source(
                    &media.images,
                    &user_avatar(endpoints, user, size as u16),
                    false,
                    media.elapsed,
                ),
                size,
                None,
            ),
            None => avatar::view(avatar::Source::Placeholder, size, None),
        }
    };
    let user = container(
        row![
            picture(&model.user, AVATAR),
            column![
                text(model.name.clone())
                    .size(NAME_SIZE)
                    .font(FONT_SANS_SEMIBOLD)
                    .wrapping(Wrapping::None)
                    .style(palette::text::default),
                text(model.tag.clone()).size(TAG_SIZE).style(tertiary),
            ]
            .spacing(INFO_GAP),
        ]
        .spacing(USER_GAP)
        .align_y(Center),
    )
    .padding(Padding {
        top: 8.0,
        bottom: 4.0,
        ..Padding::ZERO
    });

    let value = |content: String| -> Element<'a, Message> {
        text(content)
            .size(VALUE_SIZE)
            .line_height(LineHeight::Relative(1.4))
            .style(palette::text::default)
            .into()
    };
    let quiet = |content: &str| -> Element<'a, Message> {
        text(content.to_owned())
            .size(VALUE_SIZE)
            .line_height(LineHeight::Relative(1.4))
            .font(FONT_SANS_ITALIC)
            .style(tertiary)
            .into()
    };
    let mut details = Column::new().spacing(DETAILS_GAP).push(detail(
        t(REASON),
        model
            .reason
            .clone()
            .map_or_else(|| quiet(t(NO_REASON_PROVIDED)), value),
    ));
    details = details.push(detail(t(BANNED_ON), value(model.banned_on.clone())));
    if let Some(expires) = &model.expires {
        details = details.push(detail(t(EXPIRES), value(expires.clone())));
    }
    let moderator = match (&model.moderator, &model.banned_by) {
        (Some(moderator), Some(name)) => {
            row![picture(moderator, MODERATOR_AVATAR), value(name.clone())]
                .spacing(MODERATOR_GAP)
                .align_y(Center)
                .into()
        }
        _ => quiet(t(UNKNOWN)),
    };
    details = details.push(detail(t(BANNED_BY), moderator));

    let mut footer: Vec<Element<'a, Message>> = vec![
        buttons::secondary(t(CLOSE))
            .width(Length::Shrink)
            .on_press(Message::Close)
            .into(),
    ];
    if model.can_revoke {
        footer.push(
            buttons::secondary(t(REVOKE_BAN))
                .style(palette::button::danger)
                .width(Length::Shrink)
                .on_press(Message::Revoke(model.user.id))
                .into(),
        );
    }
    modal::card(
        t(BAN_DETAILS),
        Some(Message::Close),
        column![user, details]
            .spacing(CONTENT_GAP)
            .width(Fill)
            .into(),
        footer,
        modal::SMALL,
    )
}

/// `.detailRow`: the label over its value.
fn detail<'a>(label: &str, value: Element<'a, Message>) -> Element<'a, Message> {
    column![
        text(label.to_uppercase())
            .size(LABEL_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .style(tertiary),
        value,
    ]
    .spacing(ROW_GAP)
    .into()
}

fn tertiary(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_tertiary),
    }
}
