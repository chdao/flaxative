//! The list of the soundboard popout: the search field with the notice under it, then the
//! favourites, the guild of the call, the other guilds and the default sounds, three sounds
//! per row (`fork:fluxer_app/src/features/voice/components/soundboard/{SoundboardPicker.tsx,SoundboardPicker.module.css}`).
//!
//! Each tile has the preview button (play glyph, "Preview {name}") and the star; the section
//! titles show the guild's icon (its acronym until it has loaded) or the favourites' star;
//! custom emoji and Twemoji are drawn through the image cache, the system's glyph until a
//! Twemoji has loaded. The original shows a tile's buttons only while the tile is hovered;
//! here they are always shown, as the original does on touch screens.

use std::time::Duration;

use flaxative_core::App;
use flaxative_core::selectors::{
    active_effects, can_manage_sound, can_upload_sound, soundboard_picker,
};
use flaxative_core::voice::{PickerSectionKind, SoundsStatus, favourite_key};
use flaxative_i18n::{msg, t};
use fluxer_proto::{Snowflake, SoundboardSound};
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{
    Column, Row, Space, button, column, container, mouse_area, row, rule, scrollable, stack, svg,
    text,
};
use iced::{Center, Color, Fill, FillPortion, Padding, Pixels, border};
use url::Url;

use super::{
    ADD_TO_FAVOURITES, COULD_NOT_LOAD_SOUNDS, DEFAULT_SOUNDS, DELETE_SOUND, EDIT_SOUND, EmojiImage,
    FAVOURITES, Message, NO_COMMUNITY_SOUNDS, NO_SOUNDS_FOUND, REMOVE_FROM_FAVOURITES,
    SEARCH_SOUNDS, SOUND_UNAVAILABLE, SOUNDBOARD_SOUNDS_OFF, State, TRY_AGAIN, UPLOAD_SOUND,
    block_notice, emoji_view, preview_label,
};
use crate::Element;
use crate::images::Images;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::widgets::emoji::EmojiRef;
use crate::widgets::text_input::input;
use crate::widgets::tooltip::tooltip_for;

/// `.grid { grid-template-columns: repeat(3, minmax(0, 1fr)) }`.
pub const COLUMNS: usize = 3;
/// `.container { width: 33rem; height: 28rem }`.
pub const WIDTH: f32 = 528.0;
pub const HEIGHT: f32 = 448.0;
/// `--spacing-2`, `--spacing-3`.
const GAP: f32 = 8.0;
const PADDING: f32 = 12.0;
/// `.soundButton { height: 2.25rem; font-size: 0.875rem }`.
const TILE_HEIGHT: f32 = 36.0;
const TILE_TEXT: f32 = 14.0;
/// `<SoundboardEmoji size={20}>`.
pub const EMOJI_SIZE: f32 = 20.0;
/// `.tileActionButton { width: 1.5rem }` with a 12 px star.
const ACTION_WIDTH: f32 = 24.0;
const ACTION_GLYPH: f32 = 12.0;
/// `.sectionTitle { font-size: 0.75rem; line-height: 1rem }`, 16 px icons.
const SECTION_TITLE: f32 = 12.0;
pub const SECTION_ICON: f32 = 16.0;
/// `.sectionAction { width: 1.5rem; height: 1.5rem }` with a 14 px plus.
const SECTION_ACTION: f32 = 24.0;
/// `.notice, .hint { font-size: 0.8125rem; line-height: 1.125rem }`.
const NOTICE_SIZE: f32 = 13.0;
/// `.sectionStatus { min-height: 2.25rem; font-size: 0.8125rem }`.
const STATUS_HEIGHT: f32 = 36.0;
/// `.soundTileDisabled { opacity: 0.5 }`.
const DISABLED_ALPHA: f32 = 0.5;
/// The sound menu: as wide as a context menu.
const MENU_WIDTH: f32 = 220.0;
/// The size a tile's animation is asked for: the emoji picker cell's
/// (`EMOJI_PICKER_CUSTOM_EMOJI_SIZE`), enough for a 20 px emoji at 2x, and a tenth of the
/// frames' bytes of the message rung (#619, #1525).
pub const ANIMATION_RUNG: u16 = crate::screens::main::expressions::emoji_grid::EMOJI_RUNG;
/// The most tile animations that play at once: the rows a [`HEIGHT`] high list shows, and
/// one more for a row cut at each edge. The rule already keeps to the tiles in view; this
/// bounds what a list that has not reported its viewport yet asks for (#1525).
pub const MAX_ANIMATED_TILES: usize = COLUMNS * 12;

/// The list's scroll offset and visible height (`scrollable::Viewport`), kept in
/// [`State::viewport`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Viewport {
    pub y: f32,
    pub height: f32,
}

/// What the popout shows.
#[derive(Clone, Debug, PartialEq)]
pub struct PopoutModel {
    /// The sections that show, in order.
    pub sections: Vec<SectionModel>,
    /// Why no sound can be played right now (the warning under the search field).
    pub notice: Option<String>,
    /// "Soundboard sounds are turned off…", when there is no notice.
    pub hint: Option<&'static str>,
    /// No sound can be played: every tile is disabled.
    pub disabled: bool,
    /// Something was searched for and nothing matches.
    pub empty_search: bool,
    /// The user may upload sounds to the guild of the call.
    pub can_upload: bool,
    /// The menu of the sound that was right-clicked.
    pub menu: Option<MenuModel>,
}

/// One block of sounds.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionModel {
    pub title: String,
    pub kind: SectionKind,
    /// What is drawn before the title.
    pub icon: SectionIcon,
    /// The sounds that match the search, [`COLUMNS`] per row.
    pub rows: Vec<Vec<TileModel>>,
    /// What shows instead of sounds in the section of the call's guild.
    pub placeholder: Option<Placeholder>,
    /// The "+" of the call's guild, beside its title.
    pub upload_button: bool,
}

/// The icon of a section title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SectionIcon {
    /// The default sounds have none.
    None,
    /// The favourites' star.
    Favourites,
    /// The guild's icon at [`SECTION_ICON`] px, or (none, not loaded yet) its acronym.
    Guild { url: Option<Url>, acronym: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionKind {
    Favourites,
    Guild { guild_id: Snowflake, current: bool },
    Defaults,
}

/// The call's guild has no sounds to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placeholder {
    /// Its list is on the way.
    Loading,
    /// Its list could not be fetched: "Try again".
    Failed,
    /// It has none; "Upload a sound" if the user may.
    Empty { can_upload: bool },
}

/// A sound.
#[derive(Clone, Debug, PartialEq)]
pub struct TileModel {
    /// `None` for a default sound.
    pub guild_id: Option<Snowflake>,
    pub sound_id: Snowflake,
    pub name: String,
    /// The emoji shown before the name: Unicode, or a custom emoji.
    pub emoji: Option<EmojiRef>,
    /// Its image at [`EMOJI_SIZE`].
    pub emoji_url: Option<Url>,
    /// The animation that plays now (#1525): an animated custom emoji's, at
    /// [`ANIMATION_RUNG`], while the tile is in view and "Play animated emojis" is on (the
    /// emoji picker grid's rule) or the sound is shown as playing
    /// (`media::sound_playing_animates`); at most [`MAX_ANIMATED_TILES`].
    pub emoji_animated: Option<Url>,
    /// The sound's effect shows in the call (someone, this user too, just played it).
    pub playing: bool,
    /// The preview button is shown (the sound is available).
    pub preview: bool,
    pub favourite: bool,
    pub favourite_key: String,
    /// The server says it cannot be played.
    pub unavailable: bool,
    /// Clicking it does nothing: unavailable, or no sound can be played right now.
    pub disabled: bool,
}

/// The menu of one sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuModel {
    pub name: String,
    pub favourite: bool,
    pub favourite_key: String,
    /// "Edit sound" and "Delete sound" are offered.
    pub can_manage: bool,
}

/// The guild of the voice channel this client is in (or heading for).
#[must_use]
pub fn current_guild(app: &App) -> Option<Snowflake> {
    app.voice
        .connection
        .target()
        .and_then(|target| target.guild_id)
}

/// `matchesQuery`: the name or the emoji contains the (lower-cased, trimmed) query.
fn matches(sound: &SoundboardSound, query: &str) -> bool {
    query.is_empty()
        || sound.name.to_lowercase().contains(query)
        || sound
            .emoji_name
            .as_deref()
            .is_some_and(|emoji| emoji.to_lowercase().contains(query))
}

/// The popout for `app`, searched for `state.query`.
#[must_use]
pub fn model(app: &App, state: &State) -> PopoutModel {
    let picker = soundboard_picker(app);
    let query = state.query.trim().to_lowercase();
    let disabled = picker.blocked.is_some();
    let can_upload = current_guild(app).is_some_and(|guild| can_upload_sound(app, guild));

    let effects = active_effects(app);
    let grid_plays = crate::screens::main::media::animate_emoji(app);
    let playing_plays = crate::screens::main::media::sound_playing_animates(app);
    let tile = |sound: &SoundboardSound, favourite: bool| {
        let emoji = sound_emoji(app, sound);
        let playing = effects.iter().any(|effect| {
            effect.sound_id == sound.sound_id && effect.source_guild_id == sound.guild_id
        });
        TileModel {
            guild_id: sound.guild_id,
            sound_id: sound.sound_id,
            name: sound.name.clone(),
            emoji_url: emoji
                .as_ref()
                .and_then(|emoji| super::edit::emoji_url(app, emoji, EMOJI_SIZE)),
            emoji_animated: emoji
                .as_ref()
                .filter(|_| grid_plays || (playing && playing_plays))
                .and_then(|emoji| super::animation_url(emoji, app, ANIMATION_RUNG)),
            playing,
            emoji,
            preview: sound.available,
            favourite,
            favourite_key: favourite_key(sound.guild_id, sound.sound_id),
            unavailable: !sound.available,
            disabled: disabled || !sound.available,
        }
    };

    let mut sections: Vec<SectionModel> = picker
        .sections
        .iter()
        .filter_map(|section| {
            let tiles: Vec<TileModel> = section
                .sounds
                .iter()
                .filter(|entry| matches(&entry.sound, &query))
                .map(|entry| tile(&entry.sound, entry.favourite))
                .collect();
            let (title, kind, icon, status) = match &section.kind {
                PickerSectionKind::Favourites => (
                    t(FAVOURITES).to_owned(),
                    SectionKind::Favourites,
                    SectionIcon::Favourites,
                    None,
                ),
                PickerSectionKind::Guild {
                    guild_id,
                    name,
                    current,
                    status,
                    ..
                } => (
                    name.clone(),
                    SectionKind::Guild {
                        guild_id: *guild_id,
                        current: *current,
                    },
                    guild_icon(app, *guild_id, name),
                    Some(*status),
                ),
                PickerSectionKind::Defaults => (
                    t(DEFAULT_SOUNDS).to_owned(),
                    SectionKind::Defaults,
                    SectionIcon::None,
                    None,
                ),
            };
            let current = matches!(kind, SectionKind::Guild { current: true, .. });
            // Only the call's guild shows without sounds.
            if tiles.is_empty() && !current {
                return None;
            }
            let placeholder = (tiles.is_empty() && current)
                .then(|| match status.flatten() {
                    None | Some(SoundsStatus::Loading) => Some(Placeholder::Loading),
                    Some(SoundsStatus::Failed) => Some(Placeholder::Failed),
                    Some(SoundsStatus::Loaded) if query.is_empty() => {
                        Some(Placeholder::Empty { can_upload })
                    }
                    Some(SoundsStatus::Loaded) => None,
                })
                .flatten();
            Some(SectionModel {
                title,
                kind,
                icon,
                upload_button: current && can_upload && !tiles.is_empty(),
                rows: tiles.chunks(COLUMNS).map(<[TileModel]>::to_vec).collect(),
                placeholder,
            })
        })
        .collect();

    keep_animations_in_view(
        &mut sections,
        state.viewport.unwrap_or(Viewport {
            y: 0.0,
            height: HEIGHT,
        }),
    );

    let notice = picker
        .blocked
        .map(|block| block_notice(block, picker.cooldown));
    let hint = (notice.is_none() && !app.machine.voice.settings.soundboard_sounds_enabled)
        .then_some(t(SOUNDBOARD_SOUNDS_OFF));
    let empty_search = !query.is_empty() && sections.iter().all(|section| section.rows.is_empty());
    let menu = state.menu.as_ref().and_then(|menu| {
        let sound = app.voice.soundboard.sound(menu.guild_id, menu.sound_id)?;
        Some(MenuModel {
            name: sound.name.clone(),
            favourite: app
                .voice
                .soundboard
                .is_favourite(menu.guild_id, menu.sound_id),
            favourite_key: favourite_key(menu.guild_id, menu.sound_id),
            can_manage: menu
                .guild_id
                .is_some_and(|guild_id| can_manage_sound(app, guild_id, menu.sound_id)),
        })
    });

    PopoutModel {
        sections,
        notice,
        hint,
        disabled,
        empty_search,
        can_upload,
        menu,
    }
}

/// Where each row of tiles of `sections` starts in the list, as [`view`] lays them out: the
/// list's padding, then per section its title, the gap, its rows a gap apart (or its
/// placeholder), and the gap between sections.
#[must_use]
pub fn row_tops(sections: &[SectionModel]) -> Vec<Vec<f32>> {
    let mut y = PADDING;
    sections
        .iter()
        .map(|section| {
            y += SECTION_ACTION + GAP;
            let tops = if section.placeholder.is_some() {
                y += STATUS_HEIGHT;
                Vec::new()
            } else {
                let tops: Vec<f32> = (0..section.rows.len())
                    .map(|row| {
                        #[expect(clippy::cast_precision_loss, reason = "a few hundred rows")]
                        let row = row as f32;
                        y + row * (TILE_HEIGHT + GAP)
                    })
                    .collect();
                if let Some(last) = tops.last() {
                    y = last + TILE_HEIGHT;
                }
                tops
            };
            y += PADDING;
            tops
        })
        .collect()
}

/// Leaves the animation of the tiles in `viewport` only, and of the first
/// [`MAX_ANIMATED_TILES`] of those: a soundboard of hundreds of animated emoji decodes
/// what a screen of it shows (#1525).
fn keep_animations_in_view(sections: &mut [SectionModel], viewport: Viewport) {
    let tops = row_tops(sections);
    let bottom = viewport.y + viewport.height;
    let mut playing = 0;
    for (section, tops) in sections.iter_mut().zip(tops) {
        for (row, top) in section.rows.iter_mut().zip(tops) {
            let visible = top + TILE_HEIGHT > viewport.y && top < bottom;
            for tile in row {
                if tile.emoji_animated.is_none() {
                    continue;
                }
                if visible && playing < MAX_ANIMATED_TILES {
                    playing += 1;
                } else {
                    tile.emoji_animated = None;
                }
            }
        }
    }
}

/// The emoji of a sound: its custom emoji (with the name and animation of the guild emoji,
/// when this client knows it), or its Unicode one.
pub(crate) fn sound_emoji(app: &App, sound: &SoundboardSound) -> Option<EmojiRef> {
    use flaxative_core::voice::SoundEmoji;
    let emoji = match (sound.emoji_id, &sound.emoji_name) {
        (Some(id), _) => SoundEmoji::Custom(id),
        (None, Some(name)) if !name.is_empty() => SoundEmoji::Unicode(name.clone()),
        (None, _) => return None,
    };
    Some(super::edit::display(app, &emoji))
}

/// The icon of a guild's section: its icon's URL at [`SECTION_ICON`] px, and its acronym.
fn guild_icon(app: &App, guild_id: Snowflake, name: &str) -> SectionIcon {
    let url = app.guilds.by_id.get(&guild_id).and_then(|record| {
        let endpoints = super::endpoints(app)?;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        flaxative_core::media_urls::guild_icon_url(endpoints, &record.guild, SECTION_ICON as u16)
    });
    SectionIcon::Guild {
        url,
        acronym: crate::screens::main::model::acronym(name),
    }
}

/// The popout card, [`WIDTH`] × [`HEIGHT`], with the sound menu over it when one is open.
/// `elapsed` is the window's animation clock, for the tiles' animations.
pub fn view<'a>(
    model: &PopoutModel,
    state: &State,
    images: &Images,
    elapsed: Duration,
) -> Element<'a, Message> {
    let mut header = Column::new()
        .spacing(GAP)
        .push(input(t(SEARCH_SOUNDS), &state.query).on_input(Message::Search));
    if let Some(notice) = &model.notice {
        header = header.push(
            text(notice.clone())
                .size(NOTICE_SIZE)
                .line_height(Pixels(18.0))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().status_warning),
                }),
        );
    } else if let Some(hint) = model.hint {
        header = header.push(
            row![
                glyph(IconName::SpeakerSlash, 14.0, |theme| theme
                    .colors()
                    .text_tertiary),
                text(hint)
                    .size(NOTICE_SIZE)
                    .line_height(Pixels(18.0))
                    .style(tertiary),
            ]
            .spacing(4)
            .align_y(Center),
        );
    }

    let mut sections = Column::new().spacing(PADDING).padding(PADDING);
    for section in &model.sections {
        sections = sections.push(section_view(section, images, elapsed));
    }
    if model.empty_search {
        sections = sections.push(
            container(text(t(NO_SOUNDS_FOUND)).size(TILE_TEXT).style(tertiary))
                .center_x(Fill)
                .padding([16.0, 0.0]),
        );
    }

    let card = container(column![
        container(header).padding(PADDING),
        rule::horizontal(1).style(|theme: &Theme| rule::Style {
            color: theme.colors().background_modifier_hover,
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        }),
        scrollable(sections).height(Fill).on_scroll(|viewport| {
            Message::Scrolled(Viewport {
                y: viewport.absolute_offset().y,
                height: viewport.bounds().height,
            })
        }),
    ])
    .width(WIDTH)
    .height(HEIGHT)
    .clip(true)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_tertiary.into()),
            text_color: Some(colors.text_primary),
            border: border::rounded(8.0)
                .width(1.0)
                .color(colors.background_modifier_accent),
            ..container::Style::default()
        }
    });

    match &model.menu {
        Some(menu) => stack![
            card,
            // A click beside the menu closes it.
            mouse_area(Space::new().width(WIDTH).height(HEIGHT)).on_press(Message::CloseMenu),
            container(menu_view(menu))
                .width(WIDTH)
                .height(HEIGHT)
                .center_x(WIDTH)
                .padding(Padding {
                    top: 64.0,
                    ..Padding::ZERO
                }),
        ]
        .into(),
        None => card.into(),
    }
}

fn section_view<'a>(
    section: &SectionModel,
    images: &Images,
    elapsed: Duration,
) -> Element<'a, Message> {
    let mut title = Row::new()
        .spacing(GAP)
        .align_y(Center)
        .height(SECTION_ACTION);
    match &section.icon {
        SectionIcon::None => {}
        SectionIcon::Favourites => {
            title = title.push(glyph(IconName::StarFill, SECTION_ICON, |theme| {
                theme.colors().text_primary_muted
            }));
        }
        SectionIcon::Guild { url, acronym } => {
            title = title.push(section_guild_icon(url.as_ref(), acronym, images));
        }
    }
    title = title.push(
        text(section.title.to_uppercase())
            .size(SECTION_TITLE)
            .line_height(Pixels(16.0))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .width(Fill)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    );
    if section.upload_button {
        title = title.push(tooltip_for(
            button(
                container(glyph(IconName::Plus, 14.0, |theme| {
                    theme.colors().text_primary_muted
                }))
                .center(Fill),
            )
            .width(SECTION_ACTION)
            .height(SECTION_ACTION)
            .padding(0)
            .on_press(Message::OpenUpload)
            .style(crate::theme::palette::button::ghost),
            t(UPLOAD_SOUND),
            Position::Top,
        ));
    }

    let body: Element<'a, Message> = match section.placeholder {
        Some(placeholder) => placeholder_view(placeholder),
        None => section
            .rows
            .iter()
            .fold(Column::new().spacing(GAP), |grid, tiles| {
                let mut line = Row::new().spacing(GAP);
                for tile in tiles {
                    line = line
                        .push(container(tile_view(tile, images, elapsed)).width(FillPortion(1)));
                }
                // A short last row keeps the columns of the rows above.
                for _ in tiles.len()..COLUMNS {
                    line = line.push(Space::new().width(FillPortion(1)));
                }
                grid.push(line)
            })
            .into(),
    };
    column![title, body].spacing(GAP).into()
}

fn placeholder_view<'a>(placeholder: Placeholder) -> Element<'a, Message> {
    let status = |content: Row<'a, Message, Theme>| {
        container(content.spacing(GAP).align_y(Center))
            .height(STATUS_HEIGHT)
            .center_y(STATUS_HEIGHT)
    };
    let link = |label: &'static str, message: Message| {
        button(text(label).size(NOTICE_SIZE))
            .padding(0)
            .on_press(message)
            .style(|theme: &Theme, _| button::Style {
                text_color: theme.colors().text_link,
                background: None,
                ..button::Style::default()
            })
    };
    match placeholder {
        Placeholder::Loading => status(row![
            text(t(msg!("Loading...")))
                .size(NOTICE_SIZE)
                .style(tertiary)
        ]),
        Placeholder::Failed => status(row![
            glyph(IconName::WarningCircle, 16.0, |theme| theme
                .colors()
                .text_tertiary),
            text(t(COULD_NOT_LOAD_SOUNDS))
                .size(NOTICE_SIZE)
                .style(tertiary),
            link(t(TRY_AGAIN), Message::Retry),
        ]),
        Placeholder::Empty { can_upload } => status(
            row![
                text(t(NO_COMMUNITY_SOUNDS))
                    .size(NOTICE_SIZE)
                    .style(tertiary)
            ]
            .push(can_upload.then(|| link(t(UPLOAD_SOUND), Message::OpenUpload))),
        ),
    }
    .into()
}

/// `<GuildIcon size={16}>`: the icon once loaded, else the acronym in a 16 px circle.
fn section_guild_icon<'a>(
    url: Option<&Url>,
    acronym: &str,
    images: &Images,
) -> Element<'a, Message> {
    if let Some(handle) = url.and_then(|url| images.get(url)) {
        return container(
            iced::widget::image(handle.clone())
                .width(SECTION_ICON)
                .height(SECTION_ICON)
                .content_fit(iced::ContentFit::Cover),
        )
        .width(SECTION_ICON)
        .height(SECTION_ICON)
        .clip(true)
        .style(|_: &Theme| container::Style {
            border: border::rounded(SECTION_ICON / 2.0),
            ..container::Style::default()
        })
        .into();
    }
    let initials: String = acronym.chars().take(2).collect();
    container(
        text(initials)
            .size(7.0)
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None),
    )
    .width(SECTION_ICON)
    .height(SECTION_ICON)
    .center(SECTION_ICON)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_modifier_accent.into()),
            text_color: Some(colors.text_primary),
            border: border::rounded(SECTION_ICON / 2.0),
            ..container::Style::default()
        }
    })
    .into()
}

/// A tile's small button (preview, star): a 12 px glyph in a 24 px box.
fn tile_action<'a>(
    icon: IconName,
    color: impl Fn(&Theme, svg::Status) -> Color + 'a,
    message: Message,
    label: String,
) -> Element<'a, Message> {
    tooltip_for(
        button(
            container(
                svg(icons::svg(icon))
                    .width(ACTION_GLYPH)
                    .height(ACTION_GLYPH)
                    .style(move |theme: &Theme, status| svg::Style {
                        color: Some(color(theme, status)),
                    }),
            )
            .center(Fill),
        )
        .width(ACTION_WIDTH)
        .height(TILE_HEIGHT - 8.0)
        .padding(0)
        .on_press(message)
        .style(|theme: &Theme, status| button::Style {
            background: matches!(status, button::Status::Hovered | button::Status::Pressed)
                .then(|| theme.colors().background_modifier_accent.into()),
            border: border::rounded(theme.tokens().radii.sm),
            ..button::Style::default()
        }),
        &label,
        Position::Top,
    )
    .into()
}

/// A sound: the emoji and the name (plays it), the preview button and the star, a
/// right-click for the menu.
fn tile_view<'a>(tile: &TileModel, images: &Images, elapsed: Duration) -> Element<'a, Message> {
    let enabled = !tile.disabled;
    let label = Row::new()
        .spacing(GAP)
        .align_y(Center)
        .push(tile.emoji.clone().map(|emoji| {
            emoji_view(
                &EmojiImage {
                    emoji,
                    url: tile.emoji_url.clone(),
                    animated: tile.emoji_animated.clone(),
                },
                EMOJI_SIZE,
                images,
                elapsed,
            )
        }))
        .push(
            text(tile.name.clone())
                .size(TILE_TEXT)
                .font(FONT_SANS_MEDIUM)
                .wrapping(Wrapping::None),
        );
    let play = button(container(label).center_y(Fill).clip(true))
        .width(Fill)
        .height(TILE_HEIGHT)
        .padding([0.0, GAP])
        .on_press_maybe(enabled.then_some(Message::Play {
            sound_id: tile.sound_id,
            source_guild_id: tile.guild_id,
        }))
        .style(move |theme: &Theme, _| button::Style {
            background: None,
            text_color: dim(theme.colors().text_primary, enabled),
            ..button::Style::default()
        });

    let favourite = tile.favourite;
    let star = tile_action(
        if favourite {
            IconName::StarFill
        } else {
            IconName::StarBold
        },
        move |theme, status| {
            let colors = theme.colors();
            if favourite {
                colors.status_warning
            } else if status == svg::Status::Hovered {
                colors.text_primary
            } else {
                colors.text_tertiary
            }
        },
        Message::ToggleFavourite(tile.favourite_key.clone()),
        t(if favourite {
            REMOVE_FROM_FAVOURITES
        } else {
            ADD_TO_FAVOURITES
        })
        .to_owned(),
    );
    let preview = tile.preview.then(|| {
        tile_action(
            IconName::Play,
            |theme, status| {
                let colors = theme.colors();
                if status == svg::Status::Hovered {
                    colors.text_primary
                } else {
                    colors.text_tertiary
                }
            },
            Message::Preview {
                guild_id: tile.guild_id,
                sound_id: tile.sound_id,
            },
            preview_label(&tile.name),
        )
    });

    let body = container(
        row![play]
            .push(preview)
            .push(star)
            .align_y(Center)
            .padding(Padding {
                right: 4.0,
                ..Padding::ZERO
            }),
    )
    .height(TILE_HEIGHT)
    .style(move |theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(dim(colors.background_modifier_hover, enabled).into()),
            border: border::rounded(theme.tokens().radii.md),
            ..container::Style::default()
        }
    });
    let body = mouse_area(body).on_right_press(Message::OpenMenu {
        guild_id: tile.guild_id,
        sound_id: tile.sound_id,
    });
    if tile.unavailable {
        tooltip_for(body, t(SOUND_UNAVAILABLE), Position::Top).into()
    } else {
        body.into()
    }
}

/// The menu of a sound: star or unstar, and, when permitted, edit and delete.
fn menu_view<'a>(menu: &MenuModel) -> Element<'a, Message> {
    let item = |label: String, message: Message, danger: bool| {
        button(text(label).size(TILE_TEXT).font(FONT_SANS_MEDIUM))
            .width(Fill)
            .padding([8.0, 8.0])
            .on_press(message)
            .style(move |theme: &Theme, status| {
                let colors = theme.colors();
                let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: hovered.then(|| {
                        if danger {
                            colors.status_danger.into()
                        } else {
                            colors.background_modifier_hover.into()
                        }
                    }),
                    text_color: match (danger, hovered) {
                        (true, false) => colors.status_danger,
                        (true, true) => Color::WHITE,
                        (false, _) => colors.text_primary,
                    },
                    border: border::rounded(theme.tokens().radii.sm),
                    ..button::Style::default()
                }
            })
    };
    let mut items = Column::new().spacing(2).push(
        text(menu.name.clone())
            .size(SECTION_TITLE)
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(tertiary),
    );
    items = items.push(item(
        t(if menu.favourite {
            REMOVE_FROM_FAVOURITES
        } else {
            ADD_TO_FAVOURITES
        })
        .to_owned(),
        Message::ToggleFavourite(menu.favourite_key.clone()),
        false,
    ));
    if menu.can_manage {
        items = items.push(item(t(EDIT_SOUND).to_owned(), Message::OpenEdit, false));
        items = items.push(item(t(DELETE_SOUND).to_owned(), Message::Delete, true));
    }
    container(items)
        .width(MENU_WIDTH)
        .padding(6)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_secondary.into()),
                text_color: Some(colors.text_primary),
                border: border::rounded(theme.tokens().radii.md)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        })
        .into()
}

fn glyph<'a>(
    icon: IconName,
    size: f32,
    color: impl Fn(&Theme) -> Color + 'a,
) -> Element<'a, Message> {
    svg(icons::svg(icon))
        .width(size)
        .height(size)
        .style(move |theme: &Theme, _| svg::Style {
            color: Some(color(theme)),
        })
        .into()
}

fn tertiary(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_tertiary),
    }
}

/// A disabled tile is drawn at half opacity.
fn dim(color: Color, enabled: bool) -> Color {
    if enabled {
        color
    } else {
        Color {
            a: color.a * DISABLED_ALPHA,
            ..color
        }
    }
}
