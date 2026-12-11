//! Personal notes (Text chat spec §18.2.7): the user's own channel (type 999, id = the user's
//! id), present exactly when the server sends it. The DM list has it as a fixed entry above
//! the DMs (`fork:fluxer_app/src/features/channel/components/direct_message/DirectMessageList.tsx:575-600`,
//! `ClickableItem`: a 32 px disc with `NotePencil` fill and "Personal notes"; not sorted, no
//! close X); its context menu has "Purge personal notes", which asks first
//! (`DirectMessageList.tsx:176-207`). The welcome at the top of the notes is
//! `PersonalNotesWelcomeSection.{tsx,module.css}` (the user's 80 px avatar on a faint disc,
//! "Personal notes", the 120 × 8 wavy divider, "Your private space for thoughts and
//! reminders").
//!
//! ```text
//! | (✎) Personal notes        |   the fixed entry; right click: Purge personal notes
//! | Direct messages        + |
//! ```
//!
//! The confirm and the menu are view state ([`State`]); "Purge" sends
//! `UserAction::PurgeNotes { confirmed: true }` (the store sends the purge and shows the
//! result toast).

use flaxative_core::App;
use flaxative_core::UserAction;
use flaxative_core::selectors::sidebar::personal_notes;
use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use iced::widget::svg::Handle;
use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, row, space, stack, svg, text};
use iced::{Center, Fill, Padding, Pixels, Point, border};

use super::super::media::{self, Animate};
use super::super::modals::centre_lines;
use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::context_menu::{self, Item, Menu};
use crate::widgets::{avatar, button as buttons, modal};

/// `PERSONAL_NOTES_DESCRIPTOR`: the entry, the header and the welcome's title.
pub const PERSONAL_NOTES: &str = msg!("Personal notes");
/// The welcome's line (`PersonalNotesWelcomeSection.tsx:65`).
pub const WELCOME_TEXT: &str = msg!("Your private space for thoughts and reminders");
/// `PURGE_PERSONAL_NOTES_DESCRIPTOR`: the menu item and the confirm's title.
pub const PURGE_PERSONAL_NOTES: &str = msg!("Purge personal notes");
/// `ARE_YOU_SURE_YOU_WANT_TO_DELETE_EVERY_DESCRIPTOR`.
pub const PURGE_DESCRIPTION: &str = msg!(
    "Are you sure you want to delete every message in your personal notes? This will permanently remove all messages and their attachments. This action cannot be undone."
);
/// `PURGE_DESCRIPTOR`: the confirm's danger button.
pub const PURGE: &str = msg!("Purge");
pub const CANCEL: &str = msg!("Cancel");

/// The icon of the entry: `NotePencilIcon weight="fill"` (the header and the type chips use
/// the bold one, `getIcon`).
pub const ENTRY_ICON: IconName = IconName::NotePencil;
/// `.clickableItem { height: 2.625rem }`.
pub const ENTRY_HEIGHT: f32 = 42.0;
/// The spacer above it (`<div style={{height: 'var(--spacing-2)'}}>`).
pub const ENTRY_TOP: f32 = 8.0;
/// `.clickableItemIcon { width: 2rem }`, the glyph `iconSize5` (1.25 rem).
const ENTRY_DISC: f32 = 32.0;
const ENTRY_GLYPH: f32 = 20.0;
/// `.clickableItem { padding-inline: 0.5rem }`, `.clickableItemContent { gap: 0.75rem }`,
/// 8 px from the sidebar's edges like the DM rows.
const ENTRY_PADDING: f32 = 8.0;
const ENTRY_GAP: f32 = 12.0;
const ENTRY_MARGIN: f32 = 8.0;
/// `.dmItemName`: 1 rem, 500.
const ENTRY_TEXT: f32 = 16.0;
const ENTRY_LINE: f32 = 20.0;

/// The divider: `<svg width="120" height="8" viewBox="0 0 120 8">` with this path, stroke
/// 1.5, in a 12 rem × 1.5 rem box, `--text-tertiary-muted`.
pub const DIVIDER_WIDTH: f32 = 120.0;
pub const DIVIDER_HEIGHT: f32 = 8.0;
pub const DIVIDER_PATH: &str =
    "M0,4 C10,0 15,8 25,4 C35,0 40,8 50,4 C60,0 65,8 75,4 C85,0 90,8 100,4 C110,0 115,8 120,4";
const DIVIDER_BOX: (f32, f32) = (192.0, 24.0);
/// `.welcomeSection { padding: 2rem; margin-bottom: 2rem }`.
const WELCOME_PADDING: f32 = 32.0;
/// `.avatarContainer { margin-bottom: 2rem }`, the disc behind it reaches 1 rem further.
const AVATAR: f32 = 80.0;
const AVATAR_HALO: f32 = 16.0;
const AVATAR_GAP: f32 = 32.0;
/// `.title { font-size: 1.875rem; line-height: 2.25rem; margin-bottom: 0.75rem }`.
const TITLE_SIZE: f32 = 30.0;
const TITLE_LINE: f32 = 36.0;
const TITLE_GAP: f32 = 12.0;
/// `.dividerContainer { margin-bottom: 1.5rem }`.
const DIVIDER_GAP: f32 = 24.0;
/// `.description { font-size: 1.125rem; line-height: 1.75rem; max-width: 28rem; margin-bottom: 1rem }`.
const TEXT_SIZE: f32 = 18.0;
const TEXT_LINE: f32 = 28.0;
const TEXT_MAX: f32 = 448.0;
const TEXT_GAP: f32 = 16.0;
/// `.avatarBackground { opacity: 0.1 }` of `--background-secondary-alt`.
const HALO_ALPHA: f32 = 0.1;

/// How high the welcome is (an estimate for the message list before it is laid out).
pub const WELCOME_HEIGHT: f32 = WELCOME_PADDING
    + AVATAR
    + AVATAR_GAP
    + TITLE_LINE
    + TITLE_GAP
    + DIVIDER_BOX.1
    + DIVIDER_GAP
    + TEXT_LINE
    + TEXT_GAP
    + WELCOME_PADDING
    + WELCOME_PADDING;

/// The DM list's notes entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotesEntry {
    pub channel_id: Snowflake,
    /// The notes are open.
    pub selected: bool,
    pub icon: IconName,
}

/// The entry, when the server sent the user's notes channel.
#[must_use]
pub fn entry(app: &App) -> Option<NotesEntry> {
    let channel = personal_notes(app)?;
    Some(NotesEntry {
        channel_id: channel.id,
        selected: app.ui.selected_channel == Some(channel.id),
        icon: ENTRY_ICON,
    })
}

/// The entry's context menu (at a point of the window) and the purge confirm.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub menu: Option<Point>,
    pub confirm: bool,
}

/// What the user did with the notes entry, its menu or the confirm.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The entry was right-clicked here.
    OpenMenu(Point),
    /// A click beside the menu.
    CloseMenu,
    /// "Purge personal notes" in the menu: the confirm.
    AskPurge,
    /// "Purge" in the confirm.
    Purge,
    /// "Cancel", the X, a click beside the confirm, Escape.
    Cancel,
}

/// Applies `message` and says what the store has to hear.
pub fn update(state: &mut State, message: Message) -> Vec<UserAction> {
    match message {
        Message::OpenMenu(at) => {
            state.menu = Some(at);
            Vec::new()
        }
        Message::CloseMenu => {
            state.menu = None;
            Vec::new()
        }
        Message::AskPurge => {
            state.menu = None;
            state.confirm = true;
            Vec::new()
        }
        Message::Purge => {
            state.confirm = false;
            vec![UserAction::PurgeNotes { confirmed: true }]
        }
        Message::Cancel => {
            state.confirm = false;
            Vec::new()
        }
    }
}

/// The entry: the disc with the glyph, "Personal notes"; selected, it is tinted and its disc
/// is `--brand-primary`.
pub fn entry_view<'a>(entry: &NotesEntry) -> Element<'a, super::super::Message> {
    let selected = entry.selected;
    let disc = container(
        svg(icons::svg(entry.icon))
            .width(ENTRY_GLYPH)
            .height(ENTRY_GLYPH)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(if selected {
                    theme.colors().brand_primary_fill
                } else {
                    theme.colors().text_primary
                }),
            }),
    )
    .center(ENTRY_DISC)
    .style(move |theme: &Theme| container::Style {
        background: Some(
            if selected {
                theme.colors().brand_primary
            } else {
                theme.colors().guild_list_foreground
            }
            .into(),
        ),
        border: border::rounded(ENTRY_DISC / 2.0),
        ..container::Style::default()
    });
    let label = text(t(PERSONAL_NOTES))
        .size(ENTRY_TEXT)
        .line_height(Pixels(ENTRY_LINE))
        .font(FONT_SANS_MEDIUM)
        .wrapping(Wrapping::None);
    let core =
        button(container(row![disc, label].spacing(ENTRY_GAP).align_y(Center)).center_y(Fill))
            .width(Fill)
            .height(ENTRY_HEIGHT)
            .padding(Padding {
                left: ENTRY_PADDING,
                right: ENTRY_PADDING,
                ..Padding::ZERO
            })
            .on_press(super::super::Message::SelectChannel(entry.channel_id))
            .style(move |theme: &Theme, status| {
                let colors = theme.colors();
                let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: if selected {
                        Some(colors.background_modifier_selected.into())
                    } else if hovered {
                        Some(colors.background_modifier_hover.into())
                    } else {
                        None
                    },
                    text_color: if selected || hovered {
                        colors.text_primary
                    } else {
                        colors.text_primary_muted
                    },
                    border: border::rounded(theme.tokens().radii.md),
                    ..button::Style::default()
                }
            });
    let core = crate::screens::main::screenshare::on_right_press(core, |at| {
        super::super::Message::Dms(super::Message::Notes(Message::OpenMenu(at)))
    });
    column![
        space().height(ENTRY_TOP),
        container(core).padding(Padding {
            left: ENTRY_MARGIN,
            right: ENTRY_MARGIN,
            ..Padding::ZERO
        })
    ]
    .into()
}

/// `base` with the entry's context menu or the purge confirm over it, while one is open.
pub fn overlay<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    state: &State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let base = match state.menu {
        Some(anchor) => context_menu::view(
            base,
            Menu {
                items: vec![Item::Action {
                    label: t(PURGE_PERSONAL_NOTES).to_owned(),
                    on_press: wrap(Message::AskPurge),
                    danger: true,
                    hint: None,
                    disabled: false,
                    icon: None,
                }],
                anchor,
                open_submenu: None,
                on_submenu: Box::new({
                    let wrap = wrap.clone();
                    move |_| wrap(Message::CloseMenu)
                }),
                on_close: wrap(Message::CloseMenu),
            },
        ),
        // Each layer a stack, open or not (#552).
        None => crate::widgets::covered::alone(base),
    };
    if !state.confirm {
        return crate::widgets::covered::alone(base);
    }
    let cancel = wrap(Message::Cancel);
    let card = modal::card(
        t(PURGE_PERSONAL_NOTES),
        Some(cancel.clone()),
        modal::description(t(PURGE_DESCRIPTION).to_owned()),
        vec![
            buttons::secondary(t(CANCEL))
                .on_press(cancel.clone())
                .into(),
            buttons::secondary(t(PURGE))
                .style(palette::button::danger)
                .on_press(wrap(Message::Purge))
                .into(),
        ],
        modal::SMALL,
    );
    modal::over(base, card, cancel)
}

/// The divider's SVG document.
#[must_use]
pub fn divider_svg() -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}"><path d="{DIVIDER_PATH}" stroke="currentColor" stroke-width="1.5" fill="none"/></svg>"#,
        w = DIVIDER_WIDTH,
        h = DIVIDER_HEIGHT,
    )
}

/// `PersonalNotesWelcomeSection`: `avatar` is the user's.
pub fn welcome<'a, M: 'a>(avatar: avatar::Source) -> Element<'a, M> {
    let halo = AVATAR + 2.0 * AVATAR_HALO;
    let picture = stack![
        container(space())
            .width(halo)
            .height(halo)
            .style(move |theme: &Theme| container::Style {
                background: Some(
                    theme
                        .colors()
                        .background_secondary_alt
                        .scale_alpha(HALO_ALPHA)
                        .into()
                ),
                border: border::rounded(halo / 2.0),
                ..container::Style::default()
            }),
        container(avatar::view(avatar, AVATAR, None)).center(halo),
    ];
    let divider = container(
        svg(Handle::from_memory(divider_svg().into_bytes()))
            .width(DIVIDER_WIDTH)
            .height(DIVIDER_HEIGHT)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_tertiary_muted),
            }),
    )
    .center_x(DIVIDER_BOX.0)
    .center_y(DIVIDER_BOX.1);
    // Centred in a left-to-right language; in a right-to-left one the column centres them
    // (`centre_lines`, i18n plan Task 9).
    let title = centre_lines(
        text(t(PERSONAL_NOTES))
            .size(TITLE_SIZE)
            .line_height(Pixels(TITLE_LINE))
            .font(FONT_SANS_SEMIBOLD),
    );
    // In a right-to-left language the line keeps its own width, so the column centres it.
    let welcome = centre_lines(
        text(t(WELCOME_TEXT))
            .size(TEXT_SIZE)
            .line_height(Pixels(TEXT_LINE)),
    );
    let welcome = match flaxative_i18n::direction() {
        flaxative_i18n::Direction::Ltr => welcome.width(Fill),
        flaxative_i18n::Direction::Rtl => welcome,
    };
    let line = container(welcome.style(|theme: &Theme| text::Style {
        color: Some(theme.colors().text_primary_muted),
    }))
    .max_width(TEXT_MAX);
    container(
        column![
            container(picture).padding(Padding {
                top: 0.0,
                bottom: AVATAR_GAP - AVATAR_HALO,
                ..Padding::ZERO
            }),
            title,
            space().height(TITLE_GAP),
            divider,
            space().height(DIVIDER_GAP),
            line,
            space().height(TEXT_GAP),
        ]
        .align_x(Center)
        .width(Fill),
    )
    .padding(Padding {
        top: WELCOME_PADDING - AVATAR_HALO,
        right: WELCOME_PADDING,
        bottom: WELCOME_PADDING * 2.0,
        left: WELCOME_PADDING,
    })
    .width(Fill)
    .into()
}

/// The user's avatar for the welcome (`StatusAwareAvatar`, presence off).
pub fn own_avatar(app: &App, media: &media::State) -> avatar::Source {
    match app.session.user() {
        Some(me) => media.avatar(&media::user_avatar(app, me.id, None), Animate::No),
        None => avatar::Source::Default(0),
    }
}
