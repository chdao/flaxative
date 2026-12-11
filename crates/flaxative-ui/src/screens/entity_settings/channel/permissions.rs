//! The channel Permissions tab (Server administration spec §3.7, §7, §8;
//! `CT/ChannelPermissionsTab.{tsx,module.css}`,
//! `CT/channel_permissions_tab/{ChannelPermissionsSidebar,OverwriteItem,PermissionEditorPanel,
//! SyncWithParentBanner,OverwriteContextMenu}.tsx`, `DLG/shared/PermissionComponents.tsx`).
//!
//! The override list takes the settings sidebar's place, as the Roles tab's list does
//! (`SettingsSidebar.setOverride(…, {defaultOn: true})`):
//!
//! ```text
//! [ <- Back to settings ]     | This channel is not synced with the parent category Lobby.  [Sync with category]
//! ACCESS OVERRIDES            |
//! [ +  Add override     ]     | Edit access for Moderators                  [trash Remove override]
//! (o) Moderators              | Configure overrides for this role
//! (a) ada                     | Use these buttons to quickly set all permissions.     [x|-|v]
//! (u) @everyone               | [ (glass) Search permissions…                         ]
//!                             | CHANNEL ACCESS
//!                             | View channels                                          [x|-|v]
//! ```
//!
//! Everything shown is the store's [`OverwritesModel`]: the overrides in its order (roles by
//! position, members, @everyone last), the selected one's groups of Deny / Neutral / Allow
//! buttons through [`permission_list`] with each disabled row's reason as its tooltip, the
//! set-all row, the sync banner while the channel is in a category. Every change goes to the
//! store's draft; the shell's bar saves it. Without MANAGE_CHANNELS and MANAGE_ROLES
//! (`can_edit`) everything is shown and nothing can be pressed but the list and the search.
//! A right press on an override opens its menu ([`overwrites::row_menu`]); "Add override"
//! opens the [`add_override`](super::add_override) popout under it. The open menu, the
//! popout's place and whether the tabs are shown instead of the list are this screen's own
//! state ([`State`]). A refused save or sync is the original's alert
//! (`ChannelPermissionsUpdateFailedModal.tsx`).
//!
//! Left out, as the role editor's (spec §13): the dense and two-column layout toggle
//! (`LayoutToggleButtons.tsx`); the mobile list.

use flaxative_core::admin::overwrites::{
    self, ACCESS_OVERRIDES, ADD_OVERRIDE, OverwriteEditorModel, OverwriteRow, OverwritesModel,
    REMOVE_OVERRIDE, SEARCH_PERMISSIONS, SET_ALL_HINT, SYNC_WITH_CATEGORY, SyncState, TRY_AGAIN,
    UPDATE_FAILED,
};
use flaxative_core::admin::perm_spec::PermissionScope;
use flaxative_core::admin::{AdminAction, OverwriteAction, OverwriteTarget, TriState};
use flaxative_core::menus::{MenuItemKind, MenuModel, MenuRow};
use flaxative_core::{App, Avatar, UserAction, user_avatar};
use flaxative_i18n::{Arg, Part, msg, t, t_rich};
use fluxer_proto::{Permissions, Snowflake};
use iced::widget::text::Wrapping;
use iced::widget::{Column, button, column, container, row, scrollable, space, svg, text};
use iced::{Center, Fill, Padding, Pixels, Point, Rectangle, border};

use super::add_override;
use crate::Element;
use crate::screens::entity_settings::guild::roles::{
    self, DEFAULT_ROLE_COLOR, rgb, row_style, sidebar_button,
};
use crate::screens::entity_settings::permission_list::{self, Control, Editor};
use crate::screens::main::media;
use crate::screens::main::message_actions::confirm;
use crate::screens::main::message_actions::row_input;
use crate::screens::settings::nav;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::context_menu::{self, Item, Menu};
use crate::widgets::popout::{self, Placement};
use crate::widgets::tri_state::{self, TriState as Buttons};

/// `BACK_TO_SETTINGS_DESCRIPTOR`: above the list, back to the tabs.
pub const BACK_TO_SETTINGS: &str = roles::BACK_TO_SETTINGS;
/// `BACK_TO_OVERRIDES_DESCRIPTOR` (`DesktopChannelSettingsView.tsx`): above the tabs while
/// the Permissions tab is open, back to the list.
pub const BACK_TO_OVERRIDES: &str = msg!("Back to overrides");
/// The sync banner's sentence (`SyncWithParentBanner.tsx`): the category's name (`{0}`) in
/// bold inside its tag.
pub const SYNCED_SENTENCE: &str =
    msg!("This channel is synced with the parent category <0>{0}</0>.");
pub const NOT_SYNCED_SENTENCE: &str =
    msg!("This channel is not synced with the parent category <0>{0}</0>.");
/// The banner's words before the category's name in English, as drawn: the first piece of
/// [`SYNCED_SENTENCE`] and [`NOT_SYNCED_SENTENCE`] (not text of their own).
pub const SYNCED: &str = "This channel is synced with the parent category";
pub const NOT_SYNCED: &str = "This channel is not synced with the parent category";

/// `.leftTitle { font-size: 0.75rem; margin-bottom: 0.25rem }`, padded `6px 8px`.
const TITLE_SIZE: f32 = 12.0;
const TITLE_PADDING_Y: f32 = 6.0;
const TITLE_MARGIN: f32 = 4.0;
/// The blocks of the sidebar are inset `8px` (`padding: '0 8px 8px 8px'`,
/// `.sidebarButtonWrapper { padding: 0 0.5rem 0.5rem }`).
const BLOCK_INSET: f32 = 8.0;
/// `Button`: `height: 2.25rem`; `Button small`: `height: 2.125rem`.
const BUTTON_HEIGHT: f32 = 36.0;
const SMALL_HEIGHT: f32 = 34.0;
const BUTTON_LABEL_SIZE: f32 = 13.0;
/// `.overwriteItem { gap: 0.5rem; border-radius: 0.25rem; padding: 0.375rem 0.5rem }`,
/// `.overwriteIcon`, `.roleDot { 0.75rem }`, `.overwriteName { font-size: 0.875rem;
/// line-height: 1.2 }`.
const ROW_GAP: f32 = 8.0;
const ROW_PADDING: Padding = Padding {
    top: 6.0,
    right: 8.0,
    bottom: 6.0,
    left: 8.0,
};
const ROW_HEIGHT: f32 = 32.0;
const DOT: f32 = 12.0;
const NAME_SIZE: f32 = 14.0;
/// `.container { gap: 1rem }`; `.syncBanner { gap: 0.5rem; border-radius: 0.375rem;
/// padding: 0.5rem 0.75rem; margin-top: 0.75rem; font-size: 0.8125rem }`.
const CONTAINER_GAP: f32 = 16.0;
const BANNER_GAP: f32 = 8.0;
const BANNER_RADIUS: f32 = 6.0;
const BANNER_PADDING: Padding = Padding {
    top: 8.0,
    right: 12.0,
    bottom: 8.0,
    left: 12.0,
};
const BANNER_MARGIN_TOP: f32 = 12.0;
const BANNER_SIZE: f32 = 13.0;
/// `.rightScroller { gap: 1rem; padding-top: 1.25rem; padding-bottom: 1.5rem }`.
const EDITOR_GAP: f32 = 16.0;
const EDITOR_PADDING_TOP: f32 = 20.0;
const EDITOR_PADDING_BOTTOM: f32 = 24.0;
/// `.sectionTitle { font-size: 1.125rem; margin-bottom: 0.5rem }`, `.subtleText`,
/// `.permHelp { font-size: 0.8125rem }`, `.sectionRow { gap: 0.75rem }`.
const SECTION_TITLE_SIZE: f32 = 18.0;
const SECTION_TITLE_MARGIN: f32 = 8.0;
const SUBTLE_SIZE: f32 = 13.0;
const SECTION_ROW_GAP: f32 = 12.0;
/// `.permSearchRow { margin: 0.75rem 0 }`, `.permCategories { gap: 1.25rem }`.
const SEARCH_MARGIN: f32 = 12.0;
const CATEGORIES_GAP: f32 = 20.0;
/// "Remove override"'s `TrashIcon` (`size={remFromPx(18)}`), the sidebar buttons' icons.
const TRASH_ICON: f32 = 18.0;
/// `PlusIcon size={18} weight="bold"`.
const PLUS_ICON: f32 = 18.0;
const ICON_GAP: f32 = 6.0;

/// The tab's own state: the open menu, the popout's place, whether the tabs show instead
/// of the list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The override whose menu is open, and where the pointer opened it (window
    /// coordinates).
    pub menu: Option<(OverwriteTarget, Point)>,
    /// "Back to settings" was pressed: the tabs show, with "Back to overrides" above them
    /// (`SettingsSidebar.dismissOverride`).
    pub dismissed: bool,
    /// Where "Add override" (with its wrapper) is, in window coordinates, while its popout
    /// is open: the popout goes under it, as wide.
    pub add_anchor: Option<Rectangle>,
    /// The popout just opened: the shell focuses its search field once.
    pub focus: bool,
}

impl State {
    /// Nothing open, the list shown.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            menu: None,
            dismissed: false,
            add_anchor: None,
            focus: false,
        }
    }

    /// Whether the popout's search field is to be focused ([`add_override::SEARCH_ID`]);
    /// true once after it opened.
    pub fn take_focus(&mut self) -> bool {
        std::mem::take(&mut self.focus)
    }
}

/// What the user did on the tab.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// "Back to settings".
    BackToSettings,
    /// "Back to overrides".
    BackToOverrides,
    /// A row of the list.
    Select(OverwriteTarget),
    /// "Add override", with its place in the window.
    OpenAdd(Rectangle),
    /// The popout.
    Add(add_override::Message),
    /// One permission's buttons.
    Set(Permissions, TriState),
    /// The set-all row's buttons.
    SetAll(TriState),
    /// "Remove override".
    Remove,
    /// "Sync with category".
    Sync,
    /// The permission search.
    Search(String),
    /// A right press on a row, at `Point` in the window.
    OpenMenu(OverwriteTarget, Point),
    /// A click outside the menu.
    CloseMenu,
    /// The menu's hover over its rows (it has no submenu): nothing.
    Submenu,
    /// A row of the menu, by its index among the drawn rows (separators included).
    MenuPick(usize),
    /// The alert of a refused save closes.
    DismissError,
}

fn overwrite(action: OverwriteAction) -> Vec<UserAction> {
    vec![UserAction::Admin(AdminAction::Overwrite(action))]
}

/// The core's state as the buttons' and back.
fn buttons(state: TriState) -> Buttons {
    match state {
        TriState::Deny => Buttons::Deny,
        TriState::Neutral => Buttons::Neutral,
        TriState::Allow => Buttons::Allow,
    }
}

fn core_state(state: Buttons) -> TriState {
    match state {
        Buttons::Deny => TriState::Deny,
        Buttons::Neutral => TriState::Neutral,
        Buttons::Allow => TriState::Allow,
    }
}

/// The guild of the open channel settings.
fn guild_of(app: &App) -> Option<Snowflake> {
    let open = app.admin.channel_settings.as_ref()?.channel_id;
    app.channels.by_id.get(&open)?.guild_id
}

/// Applies `message` and says what the store has to be told. What cannot be pressed sends
/// nothing: without `can_edit`, a disabled row, a row the search hides.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let Some(model) = overwrites::model(app) else {
        state.menu = None;
        state.add_anchor = None;
        return Vec::new();
    };
    let editor = model.editor.as_ref();
    match message {
        Message::BackToSettings => {
            state.dismissed = true;
            state.menu = None;
            Vec::new()
        }
        Message::BackToOverrides => {
            state.dismissed = false;
            Vec::new()
        }
        Message::Select(target) => overwrite(OverwriteAction::Select(target)),
        Message::OpenAdd(bounds) if model.can_edit => {
            state.add_anchor = Some(bounds);
            state.focus = true;
            state.menu = None;
            overwrite(OverwriteAction::SearchTargets(String::new()))
        }
        Message::OpenAdd(_) => Vec::new(),
        Message::Add(add_override::Message::Search(query)) if model.adding.is_some() => {
            overwrite(OverwriteAction::SearchTargets(query))
        }
        Message::Add(add_override::Message::Search(_)) => Vec::new(),
        Message::Add(add_override::Message::Pick(target)) => {
            state.add_anchor = None;
            overwrite(OverwriteAction::Add(target))
        }
        Message::Add(add_override::Message::Close) => {
            state.add_anchor = None;
            vec![UserAction::Admin(AdminAction::CloseModal)]
        }
        Message::Set(permission, value) => {
            let settable = model.can_edit
                && editor.is_some_and(|editor| {
                    editor
                        .groups
                        .iter()
                        .flat_map(|group| &group.rows)
                        .any(|row| row.permission == permission && row.disabled.is_none())
                });
            if settable {
                overwrite(OverwriteAction::Set {
                    permission,
                    state: value,
                })
            } else {
                Vec::new()
            }
        }
        Message::SetAll(value) => match editor {
            Some(editor) if model.can_edit && editor.set_all_enabled => {
                overwrite(OverwriteAction::SetAll(value))
            }
            _ => Vec::new(),
        },
        Message::Remove => match editor {
            Some(editor) if model.can_edit && editor.can_remove => {
                overwrite(OverwriteAction::Remove(editor.target))
            }
            _ => Vec::new(),
        },
        Message::Sync if model.can_edit && model.sync == Some(SyncState::NotSynced) => {
            overwrite(OverwriteAction::SyncWithCategory)
        }
        Message::Sync => Vec::new(),
        Message::Search(query) => match editor {
            Some(_) => overwrite(OverwriteAction::Search(query)),
            None => Vec::new(),
        },
        Message::OpenMenu(target, position) => {
            if !overwrites::row_menu(app, target).is_empty() {
                state.menu = Some((target, position));
            }
            Vec::new()
        }
        Message::CloseMenu => {
            state.menu = None;
            Vec::new()
        }
        Message::Submenu => Vec::new(),
        Message::MenuPick(index) => {
            let Some((target, _)) = state.menu.take() else {
                return Vec::new();
            };
            match overwrites::row_menu(app, target).flatten().get(index) {
                Some(MenuRow::Item(item)) => match &item.kind {
                    MenuItemKind::Action(action) => vec![action.clone()],
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            }
        }
        Message::DismissError => vec![UserAction::Admin(AdminAction::DismissError)],
    }
}

/// What Escape closes first while the tab is open: the row menu, the popout, the alert of
/// a refused save; `None` when it is the screen's to close.
pub fn escape(state: &mut State, app: &App) -> Option<Vec<UserAction>> {
    if state.menu.take().is_some() {
        return Some(Vec::new());
    }
    let model = overwrites::model(app)?;
    if model.adding.is_some() {
        state.add_anchor = None;
        return Some(vec![UserAction::Admin(AdminAction::CloseModal)]);
    }
    if update_failed(app) {
        return Some(vec![UserAction::Admin(AdminAction::DismissError)]);
    }
    None
}

/// The sidebar while the tab is open: "Back to settings", "ACCESS OVERRIDES", "Add
/// override" and the overrides (`ChannelPermissionsSidebar.tsx`).
pub fn sidebar<'a>(
    app: &'a App,
    model: &OverwritesModel,
    media: &'a media::State,
) -> Element<'a, Message> {
    let inset = |content: Element<'a, Message>| {
        container(content).padding(Padding {
            top: 0.0,
            right: BLOCK_INSET,
            bottom: BLOCK_INSET,
            left: BLOCK_INSET,
        })
    };
    let back = inset(sidebar_button(
        t(BACK_TO_SETTINGS),
        Some(IconName::ArrowLeftFill),
        None,
        BUTTON_HEIGHT,
        Some(Message::BackToSettings),
    ));
    let title = container(
        text(t(ACCESS_OVERRIDES).to_uppercase())
            .size(TITLE_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .padding(Padding {
        top: TITLE_PADDING_Y,
        right: BLOCK_INSET,
        bottom: TITLE_PADDING_Y + TITLE_MARGIN,
        left: BLOCK_INSET,
    });
    // The popout's reference is the button's wrapper, its padding included. The trigger
    // takes the press (a button would keep it), so the button has none of its own and
    // keeps its enabled look.
    let add: Element<'a, Message> = if model.can_edit {
        popout::trigger(inset(add_button(true)), Message::OpenAdd)
    } else {
        inset(add_button(false)).into()
    };
    let guild_id = guild_of(app).unwrap_or_default();
    let rows = Column::with_children(
        model
            .list
            .iter()
            .map(|row| overwrite_row(app, guild_id, row, media)),
    )
    .width(Fill);
    scrollable(container(column![back, title, add, inset(rows.into())]).padding(nav::LIST_PADDING))
        .height(Fill)
        .into()
}

/// "Add override": a small secondary `Button` filling the sidebar, its `PlusIcon` before
/// the label; drawn disabled without `can_edit`.
fn add_button<'a>(enabled: bool) -> Element<'a, Message> {
    let content = row![
        svg(icons::svg(IconName::Plus))
            .width(PLUS_ICON)
            .height(PLUS_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary),
            }),
        text(t(ADD_OVERRIDE))
            .size(BUTTON_LABEL_SIZE)
            .line_height(Pixels(18.0))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None),
    ]
    .spacing(ICON_GAP)
    .align_y(Center);
    button(container(content).center_x(Fill).center_y(Fill))
        .width(Fill)
        .height(SMALL_HEIGHT)
        .padding([0.0, 10.0])
        .style(move |theme: &Theme, status| {
            palette::button::secondary(
                theme,
                match status {
                    button::Status::Disabled if enabled => button::Status::Active,
                    status => status,
                },
            )
        })
        .into()
}

/// The tabs' column once the list was left: "Back to overrides" above `tabs`, scrolling as
/// the shell's own tabs do.
pub fn dismissed_sidebar<'a, M: Clone + 'a>(tabs: Element<'a, M>, on_back: M) -> Element<'a, M> {
    let content = column![
        container(sidebar_button(
            t(BACK_TO_OVERRIDES),
            None,
            Some(IconName::ArrowRightFill),
            BUTTON_HEIGHT,
            Some(on_back),
        ))
        .padding(Padding {
            top: 0.0,
            right: BLOCK_INSET,
            bottom: BLOCK_INSET,
            left: BLOCK_INSET,
        }),
        tabs,
    ];
    scrollable(container(content).padding(nav::LIST_PADDING))
        .height(Fill)
        .into()
}

/// `OverwriteItem`: a role's colour dot, a member's avatar, else the users glyph; the name;
/// `.overwriteItemSelected` on the selected one. A right press opens its menu.
fn overwrite_row<'a>(
    app: &'a App,
    guild_id: Snowflake,
    row: &OverwriteRow,
    media: &'a media::State,
) -> Element<'a, Message> {
    let selected = row.selected;
    let icon: Element<'a, Message> = match row.target {
        OverwriteTarget::Role(_) if !row.everyone => {
            let color = match row.color {
                Some(color) if color != 0 => color,
                _ => DEFAULT_ROLE_COLOR,
            };
            container(space().width(DOT).height(DOT))
                .style(move |_: &Theme| container::Style {
                    background: Some(rgb(color).into()),
                    border: border::rounded(DOT / 2.0),
                    ..container::Style::default()
                })
                .into()
        }
        OverwriteTarget::Member(user_id) => add_override::picture(app, guild_id, user_id, media),
        OverwriteTarget::Role(_) => users_glyph(selected),
    };
    let content = row![
        icon,
        text(row.name.clone())
            .size(NAME_SIZE)
            .line_height(1.2)
            .wrapping(Wrapping::None)
            .width(Fill),
    ]
    .spacing(ROW_GAP)
    .align_y(Center);
    let target = row.target;
    let item = button(container(content).center_y(Fill))
        .width(Fill)
        .height(ROW_HEIGHT)
        .padding(ROW_PADDING)
        .on_press(Message::Select(target))
        .style(move |theme: &Theme, status| row_style(theme, status, selected));
    row_input(
        item.into(),
        move |position| Message::OpenMenu(target, position),
        None,
    )
}

/// `UsersIcon` (`.overwriteIcon`): @everyone, or a member the client does not know.
fn users_glyph<'a>(selected: bool) -> Element<'a, Message> {
    svg(icons::svg(IconName::Users))
        .width(DOT)
        .height(DOT)
        .style(move |theme: &Theme, _| svg::Style {
            color: Some(if selected {
                theme.colors().brand_primary_fill
            } else {
                theme.colors().text_primary
            }),
        })
        .into()
}

/// The page: the sync banner while the channel is in a category, then the selected
/// override's editor.
pub fn view<'a>(model: &OverwritesModel) -> Element<'a, Message> {
    let mut page = Column::new().spacing(CONTAINER_GAP).width(Fill);
    if let (Some(sync), Some(category)) = (model.sync, model.category.as_deref()) {
        page = page.push(banner(sync, category, model.can_edit));
    }
    if let Some(editor) = &model.editor {
        page = page.push(editor_view(editor, model.can_edit));
    }
    page.into()
}

/// `SyncWithParentBanner` (desktop): the sentence with the category's name in bold, green
/// when synced, amber when not, with "Sync with category" (`Button small` primary) then.
fn banner<'a>(sync: SyncState, category: &str, can_edit: bool) -> Element<'a, Message> {
    let synced = sync == SyncState::Synced;
    let color = move |theme: &Theme| text::Style {
        color: Some(if synced {
            theme.colors().status_online
        } else {
            theme.colors().status_idle
        }),
    };
    let (before, name, after) = banner_pieces(synced, category);
    let words = row![]
        .push((!before.is_empty()).then(|| text(before).size(BANNER_SIZE).style(color)))
        .push(
            row![
                text(name)
                    .size(BANNER_SIZE)
                    .font(FONT_SANS_SEMIBOLD)
                    .wrapping(Wrapping::None)
                    .style(color),
            ]
            .push((!after.is_empty()).then(|| text(after).size(BANNER_SIZE).style(color))),
        )
    // The words before the name end in a space (`{' '}`).
    .spacing(4)
    .width(Fill)
    .align_y(Center);
    let sync_button = (!synced).then(|| {
        button(
            container(
                text(t(SYNC_WITH_CATEGORY))
                    .size(BUTTON_LABEL_SIZE)
                    .line_height(Pixels(18.0))
                    .font(FONT_SANS_SEMIBOLD)
                    .wrapping(Wrapping::None),
            )
            .center_y(Fill),
        )
        .height(SMALL_HEIGHT)
        .padding([0, 10])
        .on_press_maybe(can_edit.then_some(Message::Sync))
        .style(palette::button::primary)
    });
    container(
        container(
            row![words]
                .push(sync_button)
                .spacing(BANNER_GAP)
                .align_y(Center),
        )
        .padding(BANNER_PADDING)
        .width(Fill)
        .style(|theme: &Theme| container::Style {
            border: border::rounded(BANNER_RADIUS)
                .width(1)
                .color(theme.colors().background_modifier_accent),
            ..container::Style::default()
        }),
    )
    .padding(Padding {
        top: BANNER_MARGIN_TOP,
        ..Padding::ZERO
    })
    .into()
}

/// The banner's sentence in three pieces: the words before the category's name (the space
/// before the name is the row's spacing, as `{' '}` was), the name inside the tag, and what
/// follows it (the full stop in English).
fn banner_pieces(synced: bool, category: &str) -> (String, String, String) {
    fn flat(parts: &[Part], out: &mut String) {
        for part in parts {
            match part {
                Part::Text(text) => out.push_str(text),
                Part::Tag(_, inner) => flat(inner, out),
            }
        }
    }
    let source = if synced {
        SYNCED_SENTENCE
    } else {
        NOT_SYNCED_SENTENCE
    };
    let (mut before, mut name, mut after) = (String::new(), String::new(), String::new());
    let mut seen_tag = false;
    for part in t_rich(source, &[("0", Arg::Text(category))]) {
        match part {
            Part::Tag(_, inner) if !seen_tag => {
                seen_tag = true;
                flat(&inner, &mut name);
            }
            Part::Text(text) if !seen_tag => before.push_str(&text),
            part => flat(std::slice::from_ref(&part), &mut after),
        }
    }
    (before.trim_end().to_owned(), name, after)
}

/// `PermissionEditorPanel`: the title and subtitle with "Remove override", the set-all row,
/// the search, the groups.
fn editor_view<'a>(editor: &OverwriteEditorModel, can_edit: bool) -> Element<'a, Message> {
    let heading = column![
        container(
            text(editor.title.clone())
                .size(SECTION_TITLE_SIZE)
                .font(FONT_SANS_SEMIBOLD)
                .wrapping(Wrapping::None),
        )
        .padding(Padding {
            bottom: SECTION_TITLE_MARGIN,
            ..Padding::ZERO
        })
        .clip(true),
        text(editor.subtitle)
            .size(SUBTLE_SIZE)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    ]
    .width(Fill);
    let remove = editor.can_remove.then(|| remove_button(can_edit));
    let header = row![heading]
        .push(remove)
        .spacing(SECTION_ROW_GAP)
        .align_y(Center);

    let set_all_disabled = (!(can_edit && editor.set_all_enabled)).then_some("");
    let set_all = row![
        text(t(SET_ALL_HINT))
            .size(SUBTLE_SIZE)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            })
            .width(Fill),
        tri_state::view_any(editor.set_all.map(buttons), set_all_disabled, |state| {
            Message::SetAll(core_state(state))
        }),
    ]
    .spacing(SECTION_ROW_GAP)
    .align_y(Center);

    let search = container(permission_list::search(
        t(SEARCH_PERMISSIONS),
        &editor.search,
        Message::Search,
    ))
    .padding(Padding {
        top: SEARCH_MARGIN,
        bottom: SEARCH_MARGIN,
        ..Padding::ZERO
    });

    container(
        column![header, set_all, search, groups(editor, can_edit)]
            .spacing(EDITOR_GAP)
            .width(Fill),
    )
    .padding(Padding {
        top: EDITOR_PADDING_TOP,
        bottom: EDITOR_PADDING_BOTTOM,
        ..Padding::ZERO
    })
    .into()
}

/// `.permCategories`: the store's groups (`PermissionOverwriteCategory`), or "No
/// permissions found" when the search matched nothing.
fn groups<'a>(editor: &OverwriteEditorModel, can_edit: bool) -> Element<'a, Message> {
    if editor.groups.is_empty() {
        return if editor.search.is_empty() {
            space().height(0).into()
        } else {
            permission_list::empty()
        };
    }
    let groups = editor.groups.iter().enumerate().map(|(index, group)| {
        let rows = group
            .rows
            .iter()
            .map(|row| {
                let permission = row.permission;
                // Without `can_edit` every row is disabled (`disabled={!canManageChannels ||
                // !canManageRoles}`), with the store's reason where it gives one.
                let disabled = match row.disabled {
                    Some(reason) => Some(reason.text(PermissionScope::Channel)),
                    None if !can_edit => Some(""),
                    None => None,
                };
                permission_list::row(
                    row.title,
                    row.description,
                    Control::TriState(buttons(row.state)),
                    disabled,
                    move |control| match control {
                        Control::TriState(state) => Message::Set(permission, core_state(state)),
                        Control::Switch(_) => Message::Submenu,
                    },
                )
            })
            .collect();
        permission_list::group(Editor::Overwrite, group.title, index == 0, rows)
    });
    Column::with_children(groups)
        .spacing(CATEGORIES_GAP)
        .width(Fill)
        .into()
}

/// "Remove override": `Button small` secondary with its `TrashIcon`; disabled without
/// `can_edit`.
fn remove_button<'a>(enabled: bool) -> Element<'a, Message> {
    let content = row![
        svg(icons::svg(IconName::Trash))
            .width(TRASH_ICON)
            .height(TRASH_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary),
            }),
        text(t(REMOVE_OVERRIDE))
            .size(BUTTON_LABEL_SIZE)
            .line_height(Pixels(18.0))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None),
    ]
    .spacing(ICON_GAP)
    .align_y(Center);
    button(container(content).center_y(Fill))
        .height(SMALL_HEIGHT)
        .padding([0, 10])
        .on_press_maybe(enabled.then_some(Message::Remove))
        .style(palette::button::secondary)
        .into()
}

/// The menu rows' icons (`ContextMenuIcons.tsx`).
fn menu_icon(id: &str) -> Option<IconName> {
    match id {
        // `CopyIdIcon`: `SnowflakeIcon` regular.
        "copy-user-id" | "copy-role-id" => Some(IconName::Snowflake),
        // `DeleteIcon`: `TrashIcon` fill.
        "delete-role-override" | "delete-user-override" => Some(IconName::Trash),
        _ => None,
    }
}

/// The menu's rows for `model`, each picking its index.
fn menu_items<'a, M: 'a>(model: &MenuModel, wrap: &impl Fn(Message) -> M) -> Vec<Item<'a, M>> {
    model
        .flatten()
        .into_iter()
        .enumerate()
        .map(|(index, row)| match row {
            MenuRow::Separator => Item::Separator,
            MenuRow::Item(item) => Item::Action {
                label: item.label.clone(),
                on_press: wrap(Message::MenuPick(index)),
                danger: item.danger,
                hint: item.hint.clone(),
                disabled: matches!(item.kind, MenuItemKind::Disabled),
                icon: menu_icon(item.id.as_str()),
            },
        })
        .collect()
}

/// Whether the store holds the refusal of a save or a sync of this tab.
fn update_failed(app: &App) -> bool {
    overwrites::model(app).is_some() && app.admin.error.as_deref() == Some(t(UPDATE_FAILED))
}

/// `base` with what floats over the tab: the add popout under "Add override", the open row
/// menu, the alert of a refused save (`ChannelPermissionsUpdateFailedModal.tsx`:
/// `GenericErrorModal` with "Close").
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &'a App,
    state: &State,
    media: &'a media::State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    use crate::widgets::covered::alone;
    // Three layers (the add popout, the row menu, the alert), each a stack whether it is
    // open or not (#552).
    let Some(model) = overwrites::model(app) else {
        return alone(alone(alone(base)));
    };
    let mut screen = base;
    if let (Some(adding), Some(anchor), false) =
        (model.adding.as_ref(), state.add_anchor, state.dismissed)
    {
        let guild_id = guild_of(app).unwrap_or_default();
        let wrap_add = wrap.clone();
        let popout = add_override::view(app, guild_id, adding, media, anchor.width)
            .map(move |message| wrap_add(Message::Add(message)));
        screen = popout::view_at(
            screen,
            popout,
            Rectangle {
                height: anchor.height,
                ..anchor
            },
            Placement::BottomStart,
            wrap(Message::Add(add_override::Message::Close)),
        );
    } else {
        screen = alone(screen);
    }
    let menu = state
        .menu
        .map(|(target, position)| (overwrites::row_menu(app, target), position))
        .filter(|(menu, _)| !menu.is_empty());
    match menu {
        Some((menu, position)) => {
            let hover = wrap(Message::Submenu);
            screen = context_menu::view(
                screen,
                Menu {
                    items: menu_items(&menu, &wrap),
                    anchor: position,
                    open_submenu: None,
                    on_submenu: Box::new(move |_| hover.clone()),
                    on_close: wrap(Message::CloseMenu),
                },
            );
        }
        None => screen = alone(screen),
    }
    if update_failed(app) {
        let alert = confirm::ConfirmModel {
            kind: confirm::Kind::Error,
            message: None,
            title: t(UPDATE_FAILED).to_owned(),
            body: t(TRY_AGAIN).to_owned(),
            primary: t(confirm::CLOSE).to_owned(),
            danger: false,
            shift_tip: false,
            preview: false,
            alert: true,
            waiting: false,
        };
        let dismiss = wrap(Message::DismissError);
        screen = confirm::over(screen, &alert, None, move |_| dismiss.clone());
    } else {
        screen = alone(screen);
    }
    screen
}

/// The avatars the list and the popout show, for the image loader.
#[must_use]
pub fn avatars(app: &App) -> Vec<Avatar> {
    let (Some(model), Some(endpoints), Some(guild_id)) = (
        overwrites::model(app),
        app.session.endpoints.as_ref(),
        guild_of(app),
    ) else {
        return Vec::new();
    };
    let members = model
        .list
        .iter()
        .filter_map(|row| match row.target {
            OverwriteTarget::Member(id) => Some(id),
            OverwriteTarget::Role(_) => None,
        })
        .chain(
            model
                .adding
                .iter()
                .flat_map(|adding| adding.members.iter().map(|member| member.user_id)),
        );
    members
        .filter_map(|user_id| {
            app.users.get(user_id).or_else(|| {
                app.guilds
                    .by_id
                    .get(&guild_id)
                    .and_then(|record| record.members.get(&user_id))
                    .and_then(|member| member.user.full())
            })
        })
        .map(|user| user_avatar(endpoints, user, DOT as u16))
        .collect()
}
