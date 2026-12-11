//! The tag card (community tags, #1530): what a click on a tag chip opens beside it. The
//! community's icon and name, its chip, and "Go to community" when the user is in it, "Join"
//! when the card carries an invite (the invite accept flow), nothing otherwise; a loading
//! state, "This community no longer has a tag." (404) and "Couldn't load this tag. Try again
//! in a moment.".
//!
//! The store fetches the card (`flaxative_core::guild_tags`), once per community per session; the
//! view state here is only which card is open and where.

use flaxative_core::guild_tags::{CardAction, CardModel, card_model};
use flaxative_core::{App, InviteAction, UserAction};
use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Column, container, image, row, text};
use iced::{Center, Fill, Padding, Rectangle, border};

use crate::Element;
use crate::screens::main::acronym;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::tokens::DARK;
use crate::theme::{Theme, palette};
use crate::widgets::button as buttons;
use crate::widgets::emoji::EmojiImages;
use crate::widgets::tag_chip::{self, ChipSize};

/// "Go to community".
pub const GO_TO: &str = msg!("Go to community");
/// "Join".
pub const JOIN: &str = msg!("Join");
/// The card of a community that has no tag (any more).
pub const NOT_FOUND: &str = msg!("This community no longer has a tag.");
/// The card that could not be loaded.
pub const FAILED: &str = msg!("Couldn't load this tag. Try again in a moment.");
/// While it loads.
pub const LOADING: &str = msg!("Loading…");

/// The card's width.
pub const WIDTH: f32 = 260.0;
/// The community's icon.
/// The most characters of the community's name the card draws (it is any community's name,
/// read from `GET /guild-tags`); a longer one is cut with an ellipsis.
pub const NAME_MAX_CHARS: usize = 100;
const ICON: f32 = 48.0;
const NAME_SIZE: f32 = 16.0;
const BODY_SIZE: f32 = 14.0;

/// The open card: its community and the chip that opened it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct State {
    pub guild_id: Snowflake,
    pub anchor: Rectangle,
}

/// What the user did on the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    GoTo(Snowflake),
    Join(String),
    /// A click beside it, Escape.
    Close,
}

/// A chip was clicked: the card of `guild_id` opens beside `anchor` and the store fetches it
/// unless it has it.
pub fn open(state: &mut Option<State>, guild_id: Snowflake, anchor: Rectangle) -> Vec<UserAction> {
    *state = Some(State { guild_id, anchor });
    vec![UserAction::GuildTags(
        flaxative_core::guild_tags::GuildTagAction::OpenCard { guild_id },
    )]
}

/// Applies `message` to the open card and says what the store is told.
pub fn update(state: &mut Option<State>, message: Message) -> Vec<UserAction> {
    *state = None;
    match message {
        Message::Close => Vec::new(),
        Message::GoTo(guild) => vec![UserAction::OpenGuild(guild)],
        Message::Join(code) => vec![UserAction::Invite(InviteAction::OpenModal(code))],
    }
}

/// The card of `model`; `images` draws its icon and badge when loaded.
pub fn view<'a>(model: &CardModel, images: Option<&EmojiImages<'_>>) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let notice = |line: &'static str| -> Element<'a, Message> {
        text(line)
            .size(BODY_SIZE)
            .line_height(LineHeight::Relative(1.3))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            })
            .into()
    };
    let body: Element<'a, Message> = match model {
        CardModel::Loading => notice(t(LOADING)),
        CardModel::NotFound => notice(t(NOT_FOUND)),
        CardModel::Failed => notice(t(FAILED)),
        CardModel::Ready(card) => {
            let picture = card
                .icon
                .as_ref()
                .and_then(|icon| images.and_then(|images| images.images.get(&icon.still)))
                .cloned();
            let icon: Element<'a, Message> = match picture {
                Some(handle) => container(image(handle).width(ICON).height(ICON))
                    .width(ICON)
                    .height(ICON)
                    .clip(true)
                    .style(|_: &Theme| container::Style {
                        border: border::rounded(ICON / 3.0),
                        ..container::Style::default()
                    })
                    .into(),
                None => container(
                    text(acronym(&card.name))
                        .size(ICON * 0.36)
                        .font(FONT_SANS_MEDIUM)
                        .style(palette::text::default),
                )
                .center(ICON)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().background_modifier_accent.into()),
                    border: border::rounded(ICON / 3.0),
                    ..container::Style::default()
                })
                .into(),
            };
            let art = tag_chip::art(&card.chip, ChipSize::Cozy, images);
            let chip = tag_chip::view::<Message>(
                &art,
                ChipSize::Cozy,
                |theme: &Theme| theme.colors().background_secondary,
                None::<fn(Snowflake, Rectangle) -> Message>,
            );
            let name = text(bounded_name(&card.name))
                .size(NAME_SIZE)
                .line_height(LineHeight::Relative(1.25))
                .font(FONT_SANS_SEMIBOLD)
                .wrapping(Wrapping::WordOrGlyph)
                .style(palette::text::default);
            let mut column = Column::new().spacing(spacing.s3).push(
                row![
                    icon,
                    Column::new().spacing(spacing.s1).push(name).push(chip)
                ]
                .spacing(spacing.s3)
                .align_y(Center),
            );
            if let Some(action) = &card.action {
                let (label, message) = match action {
                    CardAction::GoTo(guild) => (GO_TO, Message::GoTo(*guild)),
                    CardAction::Join(code) => (JOIN, Message::Join(code.clone())),
                };
                column = column.push(buttons::primary(t(label)).width(Fill).on_press(message));
            }
            column.into()
        }
    };
    container(
        container(body)
            .width(Fill)
            .padding(Padding::new(spacing.s4)),
    )
    .width(WIDTH)
    .clip(true)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_secondary.into()),
            text_color: Some(colors.text_primary),
            border: border::rounded(DARK.radii.lg)
                .width(1)
                .color(colors.background_modifier_accent),
            ..container::Style::default()
        }
    })
    .into()
}

/// `base` with the card of `state` beside the chip that opened it; a click elsewhere closes
/// it. Nothing while the store has no card for it (the capability went).
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    state: &State,
    images: Option<&EmojiImages<'_>>,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let Some(model) = card_model(app, state.guild_id) else {
        return crate::widgets::covered::alone(base);
    };
    let close = wrap(Message::Close);
    crate::widgets::popout::view_at(
        base,
        view(&model, images).map(wrap),
        state.anchor,
        crate::widgets::popout::Placement::RightStart,
        close,
    )
}

/// Whether a card is drawn for `state` (the modal layer is open).
#[must_use]
pub fn is_open(app: &App, state: Option<&State>) -> bool {
    state.is_some_and(|state| card_model(app, state.guild_id).is_some())
}

/// The pictures the open card shows: the community's icon.
#[must_use]
pub fn wanted(app: &App, state: Option<&State>) -> Vec<url::Url> {
    match state.and_then(|state| card_model(app, state.guild_id)) {
        Some(CardModel::Ready(card)) => card.icon.iter().map(|icon| icon.still.clone()).collect(),
        _ => Vec::new(),
    }
}

/// `name` as the card draws it: on one line (#1363: a paragraph break between scripts of
/// opposite directions breaks the renderer) and at most [`NAME_MAX_CHARS`] characters.
fn bounded_name(name: &str) -> String {
    let name = crate::widgets::emoji_text::one_line(name);
    match name.char_indices().nth(NAME_MAX_CHARS) {
        Some((end, _)) => format!("{}…", &name[..end]),
        None => name.into_owned(),
    }
}
