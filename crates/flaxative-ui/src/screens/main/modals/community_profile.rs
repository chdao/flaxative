//! "Edit community profile" (member cosmetics plan Task 30; spec §5.8): the sheet the guild
//! menu's row opens (`UserAction::OpenCosmeticsPicker`, which also has the store fetch the
//! catalogue and the community banner lists). For now it has only the "Name banner" and
//! "Name font" sections (`cosmetics_picker`); #1414 part 2 can add the community avatar,
//! banner, bio and pronouns.
//!
//! ```text
//! | Edit community profile                                   x |
//! | Forked                                                     |
//! | [ sample row, this theme ]  [ sample row, the other theme ] |
//! | Name banner …                                              |
//! | Name font …                                                |
//! |                 [Remove] [Use in all communities] [Save]   |
//! ```
//!
//! The sheet is view state ([`State`]); it shows only while the account's server has member
//! cosmetics and the user is in the community. The X, a click beside it and Escape close it.
//!
//! On a server with personal name banners the "Your banner" card sits between the sample rows
//! and the banner tiles (`personal_banner`; personal name banners client plan Task 8): the
//! sheet's [`sync`] asks the store for the user's banner list and their choices in the
//! community each time it opens, and Escape (or the X) first cancels a confirm of the card.

use flaxative_core::{App, UserAction};
use fluxer_proto::Snowflake;
use iced::widget::{column, container, scrollable, text};
use iced::{Fill, Length, Pixels};

use crate::Element;
use crate::cosmetic_fonts::LoadedFonts;
use crate::screens::main::cosmetics_picker::{self, Context, REMOVE, SAVE, USE_IN_ALL_COMMUNITIES};
use crate::screens::main::media;
use crate::screens::main::personal_banner;
use crate::theme::palette;
use crate::widgets::modal;
use flaxative_core::selectors::cosmetics::personal_card;

/// The row's label and the sheet's title (`EDIT_COMMUNITY_PROFILE_DESCRIPTOR`).
pub const TITLE: &str = flaxative_core::menus::guild::EDIT_COMMUNITY_PROFILE;
/// `Modal.Root size="medium"`.
pub const WIDTH: f32 = 600.0;
/// The room the window leaves around the card.
const WINDOW_MARGIN: f32 = 48.0;
/// The most the sections take before they scroll: the card, its header and its footer fit a
/// 720 px window.
pub const CONTENT_MAX_HEIGHT: f32 = 500.0;
/// The community's name under the title.
const NAME_SIZE: f32 = 14.0;
const NAME_LINE: f32 = 20.0;
const GAP: f32 = 16.0;
/// Between the sections and the scroller, so that it never covers them.
const SCROLLBAR_ROOM: f32 = 14.0;
/// The status line's room above it in the footer: its 20 px line centred on the buttons'.
const STATUS_TOP: f32 = 6.0;

/// The sheet's view state: the community it is open for, the picker's draft, and the "Your
/// banner" card's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub guild: Option<Snowflake>,
    pub picker: cosmetics_picker::State,
    pub card: personal_banner::State,
}

/// What the user did on the sheet.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Picker(cosmetics_picker::Message),
    /// The "Your banner" card.
    Card(personal_banner::Message),
    /// The X, a click beside the card, Escape.
    Close,
}

/// Opens the sheet afresh when `actions` (what a menu told the store) has
/// `UserAction::OpenCosmeticsPicker`.
pub fn open_on(state: &mut State, actions: &[UserAction]) {
    if let Some(guild) = actions.iter().find_map(|action| match action {
        UserAction::OpenCosmeticsPicker(guild) => Some(*guild),
        _ => None,
    }) {
        *state = State {
            guild: Some(guild),
            ..State::default()
        };
    }
}

/// The community whose sheet shows: `None` while it is closed, without the capability, or
/// for a community the store no longer has.
#[must_use]
pub fn model(app: &App, state: &State) -> Option<Snowflake> {
    let guild = state.guild?;
    (cosmetics_picker::available(app) && app.guilds.by_id.contains_key(&guild)).then_some(guild)
}

/// Forgets the sheet once it no longer shows ([`model`]) though it was open: the capability
/// or the community went. Kept, it would come back by itself, with its old draft, once they
/// return (UI review finding 13).
///
/// While it shows, it keeps the "Your banner" card in step and says what the store has to be
/// told: the card's loads, once per opening (`personal_banner::sync`).
pub fn sync(state: &mut State, app: &App) -> Vec<UserAction> {
    if state.guild.is_some() && model(app, state).is_none() {
        *state = State::default();
    }
    match model(app, state) {
        Some(guild) => {
            let mut actions =
                personal_banner::sync(&mut state.card, &mut state.picker, app, Some(guild));
            actions.extend(cosmetics_picker::sync_flag(&mut state.picker, app, guild));
            actions
        }
        None => Vec::new(),
    }
}

/// Escape (or the X, or a click beside the card) with a confirm of the card open: the
/// confirm is cancelled, the sheet stays. `false` when there was none. While the card's
/// upload or replace is on its way nothing is cancelled and the sheet stays: the request is
/// not taken back, so its form waits for the answer.
pub fn escape(state: &mut State) -> bool {
    state.card.escape()
}

/// Applies `message` and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    match message {
        Message::Close => {
            if !escape(state) {
                *state = State::default();
            }
            Vec::new()
        }
        Message::Card(message) => match model(app, state) {
            Some(guild) => personal_banner::update(
                &mut state.card,
                &mut state.picker,
                message,
                app,
                Some(guild),
            ),
            None => Vec::new(),
        },
        Message::Picker(message) => match model(app, state) {
            Some(guild) => cosmetics_picker::update(&mut state.picker, message, app, Some(guild)),
            None => Vec::new(),
        },
    }
}

/// `screen` with the sheet over it, while it shows; its card's buttons take keys while
/// `keys` (no layer over the sheet, #1567).
pub fn over<'a, M: Clone + 'a>(
    screen: Element<'a, M>,
    app: &App,
    state: &State,
    media: &media::State,
    fonts: &LoadedFonts,
    keys: bool,
    map: fn(Message) -> M,
) -> Element<'a, M> {
    match card_keyed(app, state, media, fonts, keys) {
        Some(card) => modal::over(
            screen,
            container(card.map(map)).padding(WINDOW_MARGIN / 2.0).into(),
            map(Message::Close),
        ),
        None => crate::widgets::covered::alone(screen),
    }
}

/// The sheet's card: the community's name, the picker, and the buttons; `None` while the
/// sheet does not show ([`model`]). Nothing is over it: "Your banner"'s buttons take keys.
pub fn card<'a>(
    app: &App,
    state: &State,
    media: &media::State,
    fonts: &LoadedFonts,
) -> Option<Element<'a, Message>> {
    card_keyed(app, state, media, fonts, true)
}

/// [`card`], "Your banner"'s buttons taking keys only while `keys`.
pub fn card_keyed<'a>(
    app: &App,
    state: &State,
    media: &media::State,
    fonts: &LoadedFonts,
    keys: bool,
) -> Option<Element<'a, Message>> {
    let guild = model(app, state)?;
    let cx = Context {
        app,
        guild: Some(guild),
        state: &state.picker,
        media,
        fonts: Some(fonts),
    };
    let name = app
        .guilds
        .by_id
        .get(&guild)
        .map(|record| record.guild.name.clone())
        .unwrap_or_default();
    let card = personal_card(app, Some(guild)).map(|card| {
        personal_banner::view(
            app,
            &card,
            &state.card,
            &state.picker,
            media,
            Some(guild),
            keys,
        )
        .map(Message::Card)
    });
    let content = column![
        text(name)
            .size(NAME_SIZE)
            .line_height(Pixels(NAME_LINE))
            .style(palette::text::muted),
        cosmetics_picker::body_with_card(cx, card, Message::Picker),
    ]
    .spacing(GAP)
    .width(Fill);
    let content: Element<'a, Message> = container(
        scrollable(container(content).padding(iced::Padding {
            right: SCROLLBAR_ROOM,
            ..iced::Padding::ZERO
        }))
        .height(Length::Shrink),
    )
    .max_height(CONTENT_MAX_HEIGHT)
    .into();
    // The last result first, beside the buttons, where it is seen (UI review finding 10).
    let status: Element<'a, cosmetics_picker::Message> =
        container(cosmetics_picker::status_line(app, &state.picker))
            .width(Fill)
            .padding(iced::Padding {
                top: STATUS_TOP,
                ..iced::Padding::ZERO
            })
            .into();
    let footer = vec![
        status,
        cosmetics_picker::action(
            app,
            REMOVE,
            false,
            cosmetics_picker::can_remove(&state.picker, app, guild),
            cosmetics_picker::Message::Remove,
        ),
        cosmetics_picker::action(
            app,
            USE_IN_ALL_COMMUNITIES,
            false,
            cosmetics_picker::can_use_everywhere(&state.picker, app, Some(guild)),
            cosmetics_picker::Message::Everywhere,
        ),
        cosmetics_picker::action(
            app,
            SAVE,
            true,
            cosmetics_picker::can_save(&state.picker, app, Some(guild)),
            cosmetics_picker::Message::Save,
        ),
    ];
    Some(modal::card(
        TITLE,
        Some(Message::Close),
        content,
        footer
            .into_iter()
            .map(|button| button.map(Message::Picker))
            .collect(),
        WIDTH,
    ))
}
