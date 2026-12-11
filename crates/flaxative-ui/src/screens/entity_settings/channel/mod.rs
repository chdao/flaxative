//! Channel and category settings (Server administration spec §3.2, §3.6, §8;
//! `DLG/components/DesktopChannelSettingsView.tsx`, `ChannelSettingsConstants.ts`): the
//! full-screen shell over the store's [`ChannelSettingsModel`], shown instead of the main
//! screen while `app.admin.channel_settings` is set.
//!
//! The sidebar is the store's: the tabs [`channel_tabs`](flaxative_core::admin::perms) allows
//! (Overview, Permissions, Invites; a category has no Invites) in one group without a
//! heading, under the channel's name, and "Delete channel" / "Delete category" as the danger
//! row with MANAGE_CHANNELS. Every row and the close button go through the store, which
//! flashes the bar instead of leaving while the Overview has unsaved changes.
//!
//! The confirms the screen leads to are drawn over it, since the main screen (where the
//! generic confirm lives) is not drawn under it: the delete confirm of the open channel
//! (`ChannelDeleteModal.tsx`, `CategoryMenuData.tsx`) and "Stop being an announcement
//! channel?" (`ChannelOverviewTab.tsx`), both with the generic confirm's card and their
//! danger button.
//!
//! The pages: [`overview`] (Server administration 29) with its [`voice`] settings,
//! [`invites`] (Server administration 30) and [`permissions`] with its [`add_override`]
//! popout (Server administration 31), whose list of overrides takes the sidebar's place.
//! The Permissions tab keeps view state of its own ([`State`]); [`view`], [`update`] and
//! [`escape`] are [`view_with`], [`update_with`] and [`escape_with`] without it.

pub mod add_override;
pub mod invites;
pub mod overview;
pub mod permissions;
pub mod tag_editor;
pub mod voice;

use flaxative_core::admin::channel::{
    CONVERT, ChannelPage, ChannelSettingsModel, ChannelTab, STOP_BEING_ANNOUNCEMENT,
    announcement_off_text, delete_confirm, settings_model,
};
use flaxative_core::admin::guild::BarState;
use flaxative_core::admin::invites::{InviteScope, list_model};
use flaxative_core::admin::retention;
use flaxative_core::admin::{AdminAction, ChannelAdminAction, FormAction, SettingsTabRef};
use flaxative_core::chat::Confirm;
use flaxative_core::{App, Avatar, UserAction};
use flaxative_i18n::t;
use fluxer_proto::Snowflake;
use iced::widget::{column, space};

use super::bar::BarModel;
use super::shell::{self, NavGroup, NavItem, ShellModel};
use crate::Element;
use crate::screens::main::media;
use crate::screens::main::message_actions::confirm::{self, ConfirmModel, Kind};
use crate::screens::settings::nav::{self, RowLook};
use crate::theme::icons::IconName;

/// The bar's text and buttons, as the community settings'.
pub use super::guild::{RESET, SAVE_CHANGES, UNSAVED_CHANGES};

/// What the user did on the screen.
#[derive(Clone, Debug)]
pub enum Message {
    /// The close button, Escape, and the bar's buttons.
    Shell(shell::Message),
    /// A row of the sidebar.
    Tab(ChannelTab),
    /// "Delete channel" / "Delete category".
    Delete,
    /// The Overview page.
    Overview(overview::Message),
    /// The Invites page.
    Invites(invites::Message),
    /// The Permissions page, its list and what floats over it.
    Permissions(permissions::Message),
    /// The confirm drawn over the screen.
    Confirm(confirm::Message),
    /// The forum tag editor drawn over the screen.
    TagEditor(tag_editor::Message),
}

impl From<shell::Message> for Message {
    fn from(message: shell::Message) -> Self {
        Self::Shell(message)
    }
}

/// The screen's own state: the Permissions tab's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub permissions: permissions::State,
}

impl State {
    /// Nothing open.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            permissions: permissions::State::new(),
        }
    }
}

/// What [`view`] draws with: nothing open.
static NO_STATE: State = State::new();

/// The open channel settings, as the store models them.
#[must_use]
pub fn model(app: &App) -> Option<ChannelSettingsModel> {
    settings_model(app)
}

/// The icon of a tab's row (`ChannelSettingsConstants.ts`).
#[must_use]
pub fn tab_icon(tab: ChannelTab) -> IconName {
    match tab {
        ChannelTab::Overview => IconName::Gear,
        ChannelTab::Permissions => IconName::Shield,
        ChannelTab::Invites => IconName::Ticket,
    }
}

/// The bar as the shell draws it.
fn bar(state: &BarState) -> BarModel {
    BarModel {
        text: t(UNSAVED_CHANGES).to_owned(),
        reset_label: t(RESET).to_owned(),
        save_label: t(SAVE_CHANGES).to_owned(),
        saving: state.saving,
        error: state.error.clone(),
        flash: state.flash,
    }
}

/// The shell's model: the store's tabs in one group without a heading
/// (`hiddenCategory="channel_settings"`), the danger row.
fn shell_model<'a>(model: &ChannelSettingsModel) -> ShellModel<'a, Message> {
    let items = model
        .nav
        .iter()
        .map(|&tab| NavItem {
            label: tab.label().to_owned(),
            icon: Some(tab_icon(tab)),
            selected: tab == model.tab,
            external: false,
            on_press: Message::Tab(tab),
        })
        .collect();
    ShellModel {
        title: model.title.to_owned(),
        sidebar_title: model.sidebar_title.clone(),
        nav: vec![NavGroup { label: None, items }],
        danger: model.danger.map(|label| NavItem {
            label: label.to_owned(),
            icon: Some(IconName::Trash),
            selected: false,
            external: false,
            on_press: Message::Delete,
        }),
        sidebar_override: None,
    }
}

/// The tabs as the shell draws them, for the Permissions tab's sidebar once its list was
/// left.
fn tabs<'a>(model: &ChannelSettingsModel) -> Element<'a, Message> {
    let ShellModel {
        nav: groups,
        danger,
        ..
    } = shell_model(model);
    let row = |item: NavItem<Message>, danger: bool| {
        nav::row(
            &item.label,
            item.icon,
            RowLook {
                selected: item.selected,
                danger,
                external: item.external,
            },
            item.on_press,
        )
    };
    let mut list = column![];
    for group in groups {
        list = list.push(nav::group(
            group.label.as_deref(),
            group.items.into_iter().map(|item| row(item, false)),
        ));
    }
    list.push(danger.map(|item| row(item, true))).into()
}

/// [`view_with`] with nothing of the Permissions tab open.
pub fn view<'a>(
    app: &'a App,
    model: &ChannelSettingsModel,
    media: &'a media::State,
) -> Element<'a, Message> {
    view_with(app, model, &NO_STATE, media)
}

/// The channel settings screen, with the confirm of the open channel over it; `media`
/// has the Invites tab's avatars and the Permissions tab's.
pub fn view_with<'a>(
    app: &'a App,
    model: &ChannelSettingsModel,
    state: &'a State,
    media: &'a media::State,
) -> Element<'a, Message> {
    let mut sidebar_override = None;
    let page: Element<'a, Message> = match &model.page {
        ChannelPage::Overview(overview) => {
            let images = media::name_images(app, media);
            let suggestions = crate::screens::main::channel_name_field::open_field(app)
                .map(|field| {
                    crate::screens::main::channel_name_field::suggestions(
                        app,
                        field.place,
                        &field.text(),
                    )
                })
                .unwrap_or_default();
            overview::view(overview, images.as_ref(), &suggestions).map(Message::Overview)
        }
        ChannelPage::Invites => match list_model(app, InviteScope::Channel) {
            Some(list) => invites::view(app, &list, media).map(Message::Invites),
            None => column![space()].into(),
        },
        ChannelPage::Permissions => match flaxative_core::admin::overwrites::model(app) {
            Some(overwrites) => {
                sidebar_override = Some(if state.permissions.dismissed {
                    permissions::dismissed_sidebar(
                        tabs(model),
                        Message::Permissions(permissions::Message::BackToOverrides),
                    )
                } else {
                    permissions::sidebar(app, &overwrites, media).map(Message::Permissions)
                });
                permissions::view(&overwrites).map(Message::Permissions)
            }
            None => column![space()].into(),
        },
    };
    let mut shell = shell_model(model);
    shell.sidebar_override = sidebar_override;
    let screen = shell::view(
        shell,
        page,
        model.bar.as_ref().map(bar),
        media::reduced_motion(app),
    );
    let screen = if model.tab == ChannelTab::Permissions {
        permissions::over(screen, app, &state.permissions, media, Message::Permissions)
    } else {
        // `permissions::over`'s three layers, each a stack open or not (#552).
        crate::widgets::covered::alone(crate::widgets::covered::alone(
            crate::widgets::covered::alone(screen),
        ))
    };
    let screen = match confirm(app) {
        Some(shown) => confirm::over(screen, &shown, None, Message::Confirm),
        None => crate::widgets::covered::alone(screen),
    };
    // The tag editor of a forum's Overview (`ForumTagEditModal`), a stack open or not.
    match tag_editor::model(app) {
        Some(editor) => {
            let images = media::name_images(app, media);
            tag_editor::over(screen, &editor, images.as_ref(), Message::TagEditor)
        }
        None => crate::widgets::covered::alone(screen),
    }
}

/// The store's confirm when it is about the open channel: its delete confirm, "Stop being an
/// announcement channel?" with the follower count, or "Delete old messages?" (#1589).
#[must_use]
pub fn confirm(app: &App) -> Option<ConfirmModel> {
    let open = app.admin.channel_settings.as_ref()?.channel_id;
    let (title, body, primary) = match app.chat.confirm.as_ref()? {
        Confirm::DeleteChannel { channel_id } if *channel_id == open => {
            let texts = delete_confirm(app, open)?;
            (texts.title.to_owned(), texts.body, texts.button.to_owned())
        }
        Confirm::AnnouncementOff {
            channel_id,
            followers,
        } if *channel_id == open => (
            t(STOP_BEING_ANNOUNCEMENT).to_owned(),
            announcement_off_text(*followers),
            t(CONVERT).to_owned(),
        ),
        // "Delete old messages?" before a save of this Overview (#1589).
        Confirm::MessageRetention { seconds } => (
            t(retention::CONFIRM_TITLE).to_owned(),
            retention::confirm_body(*seconds),
            t(retention::CONFIRM_BUTTON).to_owned(),
        ),
        _ => return None,
    };
    Some(ConfirmModel {
        // The card reads none of the message confirms' kinds; these have no message.
        kind: Kind::Delete,
        message: None,
        title,
        body,
        primary,
        danger: true,
        shift_tip: false,
        preview: false,
        alert: false,
        // The store closes both confirms as it sends their request, so they never wait.
        waiting: false,
    })
}

/// What the confirm's buttons tell the store.
fn on_confirm(message: confirm::Message, app: &App, open: Snowflake) -> Vec<UserAction> {
    match message {
        confirm::Message::Preview => Vec::new(),
        confirm::Message::Cancel => vec![UserAction::CloseConfirm],
        confirm::Message::Confirm => match app.chat.confirm.as_ref() {
            Some(Confirm::DeleteChannel { channel_id }) if *channel_id == open => {
                vec![UserAction::Admin(AdminAction::Channel(
                    ChannelAdminAction::Delete {
                        channel_id: open,
                        confirmed: true,
                    },
                ))]
            }
            Some(Confirm::AnnouncementOff { channel_id, .. }) if *channel_id == open => {
                vec![UserAction::Admin(AdminAction::Channel(
                    ChannelAdminAction::SetAnnouncement {
                        on: false,
                        confirmed: true,
                    },
                ))]
            }
            Some(Confirm::MessageRetention { .. }) => {
                vec![UserAction::Admin(AdminAction::ConfirmRetention)]
            }
            _ => Vec::new(),
        },
    }
}

/// [`update_with`] for a screen without state of its own (the Permissions tab's view
/// state is dropped).
#[must_use]
pub fn update(message: Message, app: &App) -> Vec<UserAction> {
    update_with(&mut State::default(), message, app)
}

/// Applies `message` and says what the store has to be told.
pub fn update_with(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    // Leaving the tab, or the bar's buttons, close the row menu and forget the popout.
    if matches!(
        message,
        Message::Tab(_)
            | Message::Delete
            | Message::Shell(shell::Message::Reset | shell::Message::Save)
    ) {
        state.permissions.menu = None;
        state.permissions.add_anchor = None;
    }
    // The Permissions tab opens on its list again (`activateOverride`).
    if matches!(message, Message::Tab(ChannelTab::Permissions)) {
        state.permissions.dismissed = false;
    }
    let admin = |action: AdminAction| vec![UserAction::Admin(action)];
    let Some(open) = app
        .admin
        .channel_settings
        .as_ref()
        .map(|settings| settings.channel_id)
    else {
        return Vec::new();
    };
    match message {
        // Escape reaches the shell too: what floats over the Permissions tab closes first.
        Message::Shell(shell::Message::Close) => permissions::escape(&mut state.permissions, app)
            .unwrap_or_else(|| admin(AdminAction::CloseSettings)),
        Message::Shell(shell::Message::Reset) => admin(AdminAction::Form(FormAction::Reset)),
        Message::Shell(shell::Message::Save) => admin(AdminAction::Form(FormAction::Save)),
        Message::Tab(tab) => admin(AdminAction::SelectTab(SettingsTabRef::Channel(tab))),
        Message::Delete => admin(AdminAction::Channel(ChannelAdminAction::Delete {
            channel_id: open,
            confirmed: false,
        })),
        Message::Overview(message) => overview::update(message, app),
        Message::Invites(message) => invites::update(message, open),
        Message::Permissions(message) => permissions::update(&mut state.permissions, message, app),
        Message::Confirm(message) => on_confirm(message, app, open),
        Message::TagEditor(message) => tag_editor::update(message),
    }
}

/// The avatars the open Invites or Permissions tab shows, for the image loader.
#[must_use]
pub fn avatars(app: &App) -> Vec<Avatar> {
    let mut avatars = list_model(app, InviteScope::Channel)
        .map(|list| super::invite_list::avatars(app, &list))
        .unwrap_or_default();
    avatars.extend(permissions::avatars(app));
    avatars
}

/// [`escape_with`] for a screen without state of its own.
#[must_use]
pub fn escape(app: &App) -> Vec<UserAction> {
    escape_with(&mut State::default(), app)
}

/// What the Escape key does while the screen is open: the confirm over it closes first,
/// then what floats over the Permissions tab (its row menu, its popout, the alert of a
/// refused save), then the screen (the store flashes the bar instead while it is dirty).
pub fn escape_with(state: &mut State, app: &App) -> Vec<UserAction> {
    if confirm(app).is_some() {
        return vec![UserAction::CloseConfirm];
    }
    if tag_editor::model(app).is_some() {
        return vec![UserAction::Admin(AdminAction::CloseModal)];
    }
    if let Some(actions) = permissions::escape(&mut state.permissions, app) {
        return actions;
    }
    vec![UserAction::Admin(AdminAction::CloseSettings)]
}
