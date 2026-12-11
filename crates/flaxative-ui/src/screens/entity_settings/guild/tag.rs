//! Community settings → Tag (community tags, #1530): the community's tag, its own tab in the
//! first group, after Overview (`GuildTab::Tag`; `MANAGE_GUILD`, only on a server with
//! community tags).
//!
//! ```text
//! Tag            Members can wear this tag after their name, everywhere.
//!   Text         [CUBE      ]  4/4        (1 to 4 letters or digits)
//!   Badge        [🧊] [No badge]  [search…]  ⟨this community's emoji⟩ ⟨Unicode emoji⟩
//!   Invite       [none ▾]                 (the community's invites that never expire)
//!   Preview      Ada [🧊 CUBE]
//!                                        [Remove tag] [Save]
//! ```
//!
//! The text is checked as the server checks it (`fluxer_proto::models::check_tag_text`), with
//! its count; "Save" is off while it is refused, while nothing changed, while a save is out and
//! while the connection is not live. The badge picker draws the expression picker's emoji
//! (`selectors::emoji_picker`, searched by name) restricted to Unicode emoji and this
//! community's custom emoji, in a grid of its own inside the tab; without a search it offers
//! this community's emoji and the first [`UNICODE_SHOWN`] Unicode ones. The invite selector is
//! hidden, with a hint, while the community has no invite that never expires.
//!
//! The draft starts from the community's tag at the first edit and is dropped when another
//! community's settings open.

use flaxative_core::guild_tags::{EditorModel, GuildTagAction, InviteChoices, TagChip};
use flaxative_core::selectors::{PickerFilter, emoji_picker};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use fluxer_proto::models::{TAG_TEXT_MAX, TagBadge, TagTextError, check_tag_text};
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Column, Row, button, column, container, row, scrollable, space, text};
use iced::{Center, Fill, Padding, Pixels, Rectangle, border};

use crate::Element;
use crate::screens::main::media;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::{DARK, Theme, palette};
use crate::widgets::button as buttons;
use crate::widgets::emoji::{self, EmojiImages};
use crate::widgets::form::{self, Choice};
use crate::widgets::tag_chip::{self, ChipSize};
use crate::widgets::text_input;

pub const TITLE: &str = msg!("Tag");
pub const DESCRIPTION: &str = msg!(
    "Members can wear this community's tag after their name, in every community and in direct messages."
);
pub const TEXT_LABEL: &str = msg!("Tag text");
pub const TEXT_PLACEHOLDER: &str = "CUBE";
pub const TEXT_HINT: &str = msg!("1 to 4 letters or digits.");
pub const BADGE_LABEL: &str = msg!("Badge");
pub const NO_BADGE: &str = msg!("No badge");
/// The width of the "No badge" button.
const NO_BADGE_WIDTH: f32 = 96.0;
pub const BADGE_SEARCH: &str = msg!("Search emoji");
pub const THIS_COMMUNITY: &str = msg!("This community");
pub const UNICODE: &str = msg!("Emoji");
pub const INVITE_LABEL: &str = msg!("Invite");
pub const NO_INVITE: &str = msg!("No invite");
pub const INVITE_HINT: &str = msg!("The tag card shows \"Join\" with this invite.");
pub const NO_INVITES_HINT: &str =
    msg!("Create an invite that never expires (Invites) to offer \"Join\" on the tag card.");
pub const INVITES_LOADING: &str = msg!("Loading invites…");
pub const PREVIEW_LABEL: &str = msg!("Preview");
pub const SAVE: &str = msg!("Save");
pub const REMOVE: &str = msg!("Remove tag");
pub const NOT_LIVE: &str = msg!("You can change this once you're connected again.");
pub const EMPTY: &str = msg!("Enter 1 to 4 letters or digits.");
pub const TOO_LONG: &str = msg!("A tag has at most 4 characters.");
pub const INVISIBLE: &str = msg!("No invisible or formatting characters.");
pub const STACKED_MARKS: &str = msg!("Too many accents on one letter.");
pub const ENCLOSED_OR_STRUCK: &str = msg!("No keycaps, circled letters or struck-through letters.");
pub const NOT_LETTER_OR_DIGIT: &str =
    msg!("Only letters and digits (no spaces, punctuation or emoji).");

/// How many Unicode emoji the picker offers without a search.
pub const UNICODE_SHOWN: usize = 48;
/// A badge cell and the emoji in it.
const CELL: f32 = 36.0;
const CELL_EMOJI: f32 = 24.0;
/// The picker grid's height.
const GRID_HEIGHT: f32 = 168.0;
const TEXT_WIDTH: f32 = 160.0;

/// The tab's view state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The edits, from the first one; `None`: the community's tag as it is.
    pub draft: Option<Draft>,
    /// The badge picker's search.
    pub query: String,
}

/// The tag being edited, for `guild_id`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub guild_id: Snowflake,
    pub text: String,
    pub badge: Option<TagBadge>,
    pub invite: Option<String>,
}

/// What the user did on the tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Text(String),
    Badge(Option<TagBadge>),
    Query(String),
    Invite(Option<String>),
    Save,
    Remove,
}

/// The draft as shown: the edits, else the community's tag (or an empty one).
#[must_use]
pub fn shown(state: &State, model: &EditorModel) -> Draft {
    match &state.draft {
        Some(draft) if draft.guild_id == model.guild_id => draft.clone(),
        _ => Draft {
            guild_id: model.guild_id,
            text: model
                .current
                .as_ref()
                .map(|tag| tag.text.clone())
                .unwrap_or_default(),
            badge: model.current.as_ref().and_then(|tag| tag.badge.clone()),
            invite: model
                .current
                .as_ref()
                .and_then(|tag| tag.invite_code.clone()),
        },
    }
}

/// Whether the draft differs from the community's tag.
#[must_use]
pub fn changed(draft: &Draft, model: &EditorModel) -> bool {
    match &model.current {
        Some(tag) => {
            tag.text != draft.text || tag.badge != draft.badge || tag.invite_code != draft.invite
        }
        None => true,
    }
}

/// The line under the text field: the refusal of the server's rule, as the client checks it.
#[must_use]
pub fn refusal(text: &str) -> Option<&'static str> {
    check_tag_text(text).err().map(|error| {
        t(match error {
            TagTextError::Empty => EMPTY,
            TagTextError::TooManyGraphemes | TagTextError::TooLong => TOO_LONG,
            TagTextError::NotLetterOrDigit => NOT_LETTER_OR_DIGIT,
            TagTextError::InvisibleOrFormat => INVISIBLE,
            TagTextError::GraphemeTooLong | TagTextError::TooManyMarks => STACKED_MARKS,
            TagTextError::EnclosingOrOverlayMark => ENCLOSED_OR_STRUCK,
        })
    })
}

/// The text field's count: "3/4".
#[must_use]
pub fn count(text: &str) -> String {
    format!(
        "{}/{TAG_TEXT_MAX}",
        fluxer_proto::models::clusters(text).len()
    )
}

/// Whether "Save" can be pressed.
#[must_use]
pub fn can_save(draft: &Draft, model: &EditorModel) -> bool {
    model.live && !model.saving && refusal(&draft.text).is_none() && changed(draft, model)
}

/// Applies `message`; says what the store is told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let Some(guild_id) = app.admin.guild_settings.as_ref().map(|open| open.guild_id) else {
        return Vec::new();
    };
    let Some(model) = flaxative_core::guild_tags::editor_model(app, guild_id) else {
        return Vec::new();
    };
    let mut draft = shown(state, &model);
    match message {
        Message::Text(text) => draft.text = text.chars().take(32).collect(),
        Message::Badge(badge) => draft.badge = badge,
        Message::Invite(invite) => draft.invite = invite,
        Message::Query(query) => {
            state.query = query;
            return Vec::new();
        }
        Message::Save => {
            if !can_save(&draft, &model) {
                return Vec::new();
            }
            return vec![UserAction::GuildTags(GuildTagAction::Save {
                guild_id,
                text: draft.text,
                badge: draft.badge,
                invite_code: draft.invite,
            })];
        }
        Message::Remove => {
            if !model.live || model.saving || model.current.is_none() {
                return Vec::new();
            }
            state.draft = None;
            return vec![UserAction::GuildTags(GuildTagAction::Remove { guild_id })];
        }
    }
    state.draft = Some(draft);
    Vec::new()
}

/// Drops a draft of another community's settings.
pub fn sync(state: &mut State, app: &App) {
    let open = app.admin.guild_settings.as_ref().map(|open| open.guild_id);
    if state
        .draft
        .as_ref()
        .is_some_and(|draft| Some(draft.guild_id) != open)
    {
        *state = State::default();
    }
}

/// The badges the picker offers for `query`: this community's custom emoji (by name), then
/// Unicode emoji (the picker's, searched; the first [`UNICODE_SHOWN`] without a search).
#[must_use]
pub fn offered(app: &App, model: &EditorModel, query: &str) -> (Vec<TagBadge>, Vec<TagBadge>) {
    let needle = query.trim().to_lowercase();
    let custom = model
        .custom_emoji
        .iter()
        .filter(|emoji| needle.is_empty() || emoji.name.to_lowercase().contains(&needle))
        .map(|emoji| TagBadge::Custom {
            id: emoji.id,
            name: Some(emoji.name.clone()),
            animated: false,
        })
        .collect();
    let picker = emoji_picker(app, query, &PickerFilter { channel_id: None });
    let mut unicode: Vec<TagBadge> = Vec::new();
    for cell in picker.sections.iter().flat_map(|section| &section.items) {
        if let flaxative_core::chat::EmojiRef::Unicode(text) = &cell.emoji {
            let badge = TagBadge::Unicode(text.clone());
            if !unicode.contains(&badge) {
                unicode.push(badge);
            }
        }
        if unicode.len() >= UNICODE_SHOWN {
            break;
        }
    }
    (custom, unicode)
}

/// The pictures the tab shows: the offered badges' and the draft's.
#[must_use]
pub fn wanted(app: &App, state: &State) -> Vec<url::Url> {
    let Some(guild_id) = app.admin.guild_settings.as_ref().map(|open| open.guild_id) else {
        return Vec::new();
    };
    let Some(model) = flaxative_core::guild_tags::editor_model(app, guild_id).filter(|_| {
        app.admin
            .guild_settings
            .as_ref()
            .is_some_and(|open| open.tab == flaxative_core::admin::guild::GuildTab::Tag)
    }) else {
        return Vec::new();
    };
    let Some(endpoints) = crate::screens::main::status_popout::endpoints(app) else {
        return Vec::new();
    };
    let (custom, unicode) = offered(app, &model, &state.query);
    custom
        .iter()
        .chain(&unicode)
        .chain(shown(state, &model).badge.as_ref())
        .filter_map(|badge| emoji::url(&tag_chip::badge_emoji(badge), endpoints, CELL_EMOJI, false))
        .collect()
}

/// The tab of `model`.
pub fn view<'a>(
    app: &App,
    model: &EditorModel,
    state: &State,
    media: &media::State,
) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let draft = shown(state, model);
    let images = crate::screens::main::status_popout::images(
        media,
        crate::screens::main::status_popout::endpoints(app),
    );

    // The text, its count and its refusal.
    let refused = refusal(&draft.text);
    let field = text_input::field(
        t(TEXT_LABEL),
        text_input::input(TEXT_PLACEHOLDER, &draft.text)
            .on_input(Message::Text)
            .width(TEXT_WIDTH),
        refused
            .filter(|_| !draft.text.is_empty() || state.draft.is_some())
            .map(str::to_owned),
    );
    let too_long = draft_too_long(&draft.text);
    let counter = text(count(&draft.text))
        .size(form::BODY_SIZE)
        .line_height(Pixels(form::BODY_LINE_HEIGHT))
        .style(move |theme: &Theme| text::Style {
            color: Some(if too_long {
                theme.colors().status_danger
            } else {
                theme.colors().text_primary_muted
            }),
        });
    let text_block = column![
        row![
            field,
            container(counter).padding(Padding {
                top: 30.0,
                ..Padding::ZERO
            })
        ]
        .spacing(spacing.s3),
        form::body_text(t(TEXT_HINT)),
    ]
    .spacing(spacing.s1);

    // The badge: the chosen one, "No badge", the search and the grid.
    let badge_block = badge_picker(app, model, state, &draft, images.as_ref());

    // The invite.
    let invite_block: Element<'a, Message> = match &model.invites {
        InviteChoices::Loading => form::body_text(t(INVITES_LOADING)),
        InviteChoices::Failed(why) => form::body_text(why),
        InviteChoices::Loaded(codes) if codes.is_empty() => form::body_text(t(NO_INVITES_HINT)),
        InviteChoices::Loaded(codes) => {
            let mut choices = vec![Choice::new(None, t(NO_INVITE))];
            choices.extend(
                codes
                    .iter()
                    .map(|code| Choice::new(Some(code.clone()), code.clone())),
            );
            if let Some(current) = &draft.invite
                && !codes.contains(current)
            {
                choices.push(Choice::new(Some(current.clone()), current.clone()));
            }
            column![
                form::dropdown(&choices, &draft.invite, 240.0, Message::Invite),
                form::body_text(t(INVITE_HINT)),
            ]
            .spacing(spacing.s1)
            .into()
        }
    };

    // The preview: the user's name and the chip as rows draw it.
    let preview: Element<'a, Message> = if refusal(&draft.text).is_none() {
        let chip = TagChip {
            guild_id: model.guild_id,
            text: flaxative_core::guild_tags::bounded_text(&draft.text).unwrap_or_default(),
            badge: draft.badge.clone(),
            tooltip: model.guild_name.clone(),
        };
        let me = app
            .session
            .user()
            .map(|me| flaxative_core::selectors::members::display_name(app, me.id, None))
            .unwrap_or_default();
        let art = tag_chip::art(&chip, ChipSize::Cozy, images.as_ref());
        row![
            text(me)
                .size(16.0)
                .line_height(Pixels(20.0))
                .font(FONT_SANS_MEDIUM)
                .wrapping(Wrapping::None)
                .style(palette::text::default),
            tag_chip::view(
                &art,
                ChipSize::Cozy,
                |theme: &Theme| theme.colors().background_tertiary,
                None::<fn(Snowflake, Rectangle) -> Message>,
            ),
        ]
        .spacing(tag_chip::NAME_GAP)
        .align_y(Center)
        .into()
    } else {
        form::body_text(t(EMPTY))
    };
    let preview = container(preview)
        .padding(Padding::new(spacing.s3))
        .width(Fill)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_tertiary.into()),
            border: border::rounded(DARK.radii.md),
            ..container::Style::default()
        });

    // The buttons.
    let mut save = buttons::primary(t(SAVE));
    if can_save(&draft, model) {
        save = save.on_press(Message::Save);
    }
    let mut remove = buttons::secondary(t(REMOVE));
    if model.live && !model.saving && model.current.is_some() {
        remove = remove.on_press(Message::Remove);
    }
    let actions = row![space().width(Fill)]
        .push(model.current.is_some().then_some(remove))
        .push(save)
        .spacing(spacing.s2)
        .align_y(Center);
    let notice = (!model.live).then(|| form::body_text(t(NOT_LIVE)));
    let error = model.error.clone().map(|why| {
        text(why)
            .size(form::BODY_SIZE)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().status_danger),
            })
    });

    let content = Column::new()
        .spacing(spacing.s6)
        .push(text_block)
        .push(form::section(t(BADGE_LABEL), None, Some(badge_block)))
        .push(form::section(t(INVITE_LABEL), None, Some(invite_block)))
        .push(form::section(t(PREVIEW_LABEL), None, Some(preview.into())))
        .push(notice)
        .push(error)
        .push(actions);
    form::section(t(TITLE), Some(t(DESCRIPTION)), Some(content.into()))
}

fn draft_too_long(text: &str) -> bool {
    fluxer_proto::models::clusters(text).len() > TAG_TEXT_MAX
}

/// "No badge", the chosen badge, the search and the grid of [`offered`] badges.
fn badge_picker<'a>(
    app: &App,
    model: &EditorModel,
    state: &State,
    draft: &Draft,
    images: Option<&EmojiImages<'_>>,
) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let (custom, unicode) = offered(app, model, &state.query);
    let cell = |badge: &TagBadge| -> Element<'a, Message> {
        let selected = draft.badge.as_ref() == Some(badge);
        let picture: Element<'a, Message> = match images {
            Some(images) => emoji::view(&tag_chip::badge_emoji(badge), CELL_EMOJI, images, false),
            None => match badge {
                TagBadge::Unicode(glyph) => text(glyph.clone()).size(CELL_EMOJI * 0.85).into(),
                TagBadge::Custom { .. } => space().width(CELL_EMOJI).height(CELL_EMOJI).into(),
            },
        };
        button(container(picture).center(CELL))
            .padding(0)
            .width(CELL)
            .height(CELL)
            .on_press(Message::Badge(Some(badge.clone())))
            .style(move |theme: &Theme, status| {
                let colors = theme.colors();
                let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: (selected || hovered).then(|| {
                        if selected {
                            colors.background_modifier_selected.into()
                        } else {
                            colors.background_modifier_hover.into()
                        }
                    }),
                    border: border::rounded(DARK.radii.sm),
                    ..button::Style::default()
                }
            })
            .into()
    };
    let grid = |badges: &[TagBadge]| -> Element<'a, Message> {
        let mut rows = Column::new().spacing(2);
        for chunk in badges.chunks(10) {
            rows = rows.push(
                chunk
                    .iter()
                    .fold(Row::new().spacing(2), |row, badge| row.push(cell(badge))),
            );
        }
        rows.into()
    };
    let heading = |label: &str| {
        text(label.to_owned())
            .size(12.0)
            .line_height(LineHeight::Absolute(Pixels(16.0)))
            .font(FONT_SANS_MEDIUM)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            })
    };
    let mut lists = Column::new().spacing(spacing.s2);
    if !custom.is_empty() {
        lists = lists.push(heading(t(THIS_COMMUNITY))).push(grid(&custom));
    }
    lists = lists.push(heading(t(UNICODE))).push(grid(&unicode));
    // Wide enough for its label on one line (the shared minimum wraps it).
    let mut none = buttons::secondary(t(NO_BADGE)).width(NO_BADGE_WIDTH);
    if draft.badge.is_some() {
        none = none.on_press(Message::Badge(None));
    }
    let chosen: Element<'a, Message> = match &draft.badge {
        Some(badge) => match images {
            Some(images) => emoji::view(&tag_chip::badge_emoji(badge), CELL_EMOJI, images, false),
            None => space().width(CELL_EMOJI).height(CELL_EMOJI).into(),
        },
        None => space().width(CELL_EMOJI).height(CELL_EMOJI).into(),
    };
    column![
        row![
            container(chosen).center(CELL),
            none,
            text_input::input(t(BADGE_SEARCH), &state.query)
                .on_input(Message::Query)
                .width(220),
        ]
        .spacing(spacing.s3)
        .align_y(Center),
        container(scrollable(lists).height(GRID_HEIGHT))
            .padding(Padding::new(spacing.s2))
            .width(Fill)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_secondary.into()),
                border: border::rounded(DARK.radii.md),
                ..container::Style::default()
            }),
    ]
    .spacing(spacing.s3)
    .into()
}
