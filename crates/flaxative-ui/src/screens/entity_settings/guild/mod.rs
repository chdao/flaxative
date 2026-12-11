//! Community settings (Server administration spec §3.2, §8; `DesktopGuildSettingsView.tsx`,
//! `GuildSettingsConstants.ts`): the full-screen shell over the store's
//! [`GuildSettingsModel`], shown instead of the main screen while
//! `app.admin.guild_settings` is set.
//!
//! The sidebar is the store's: the tabs [`settings_tabs`](flaxative_core::admin::perms) allows,
//! in the original's order, the first group without a heading and "People" with the
//! Members link row (it closes the settings and opens the members page), and "Delete
//! community" as the danger row for the owner. Tabs this plan does not build are absent.
//! Every row and the close button go through the store, which flashes the bar instead of
//! leaving while the open tab has unsaved changes.
//!
//! The pages: [`overview`] (Server administration 23), [`moderation`], [`invites`] and
//! [`bans`] (Server administration 24), [`banners`] (Member cosmetics 31: the community's
//! name banners, only while the account's server has member cosmetics), and the Roles tab (Server administration 25): its
//! list of roles in the sidebar ([`roles`], "Back to settings" showing the tabs again with
//! "Back to roles" above them), its editor in the page ([`role_editor`]), the role menu
//! over the screen. Over the screen too: the Bans tab's row menu, "Ban details"
//! ([`ban_details`]), the store's confirms these tabs ask for (the generic
//! [`confirm`] modal, "Delete role" among them) and the alert of a revoke that failed.

pub mod banners;
pub mod bans;
pub mod invites;
pub mod moderation;
pub mod overview;
pub mod role_editor;
pub mod roles;
pub mod soundboard;
pub mod tag;

use flaxative_core::admin::bans::{COULDNT_REVOKE_BAN, TRY_AGAIN_IN_A_MOMENT};
use flaxative_core::admin::guild::{
    BarState, GuildPage, GuildSettingsModel, GuildTab, settings_model,
};
use flaxative_core::admin::invites::{COULDNT_REVOKE_INVITE, InviteScope, REVOKE_FAILED_TEXT};
use flaxative_core::admin::{AdminAction, FormAction, SettingsTabRef};
use flaxative_core::{App, Avatar, UserAction};
use flaxative_i18n::{msg, t};
use iced::widget::{column, space};

use super::bar::BarModel;
use super::shell::{self, NavGroup, NavItem, ShellModel};
use fluxer_proto::Snowflake;

use crate::Element;
use crate::screens::main::media;
use crate::screens::main::message_actions::{self, confirm};
use crate::screens::main::modals::ban_details;
use crate::screens::settings::nav::{self, RowLook};
use crate::theme::icons::IconName;

/// The bar's text (`UNSAVED_CHANGES_DESCRIPTOR`, `UnsavedChangesBannerContent.tsx`).
pub const UNSAVED_CHANGES: &str = msg!("You have unsaved changes.");
/// The bar's buttons (`RESET_DESCRIPTOR`, `SAVE_CHANGES_DESCRIPTOR`).
pub const RESET: &str = msg!("Reset");
pub const SAVE_CHANGES: &str = msg!("Save changes");

/// The screen's own state: what the Overview keeps between frames, the Bans tab's open
/// row menu.
#[derive(Clone, Debug, Default)]
pub struct State {
    pub overview: overview::State,
    /// The Roles tab's list: its menu, and whether the tabs show instead.
    pub roles: roles::State,
    pub bans: bans::State,
    /// The Banners tab's upload form, rename and delete confirm (member cosmetics).
    pub banners: banners::State,
    /// The Tag tab's draft and badge search (community tags, #1530).
    pub tag: tag::State,
    /// The Soundboard tab's search, dialogs and alerts (#1573).
    pub soundboard: soundboard::State,
    /// The community whose Moderation tab asked for its blocked banners' names since it
    /// opened ([`moderation::sync`]).
    pub blocked_names: Option<Snowflake>,
}

impl State {
    /// Forgets what belonged to settings that are closed, and a row menu of a ban that is
    /// gone.
    pub fn sync(&mut self, app: &App) -> Vec<UserAction> {
        match &app.admin.guild_settings {
            None => *self = Self::default(),
            // The role menu belongs to the Roles tab.
            Some(settings) if settings.tab != GuildTab::Roles => self.roles.menu = None,
            Some(_) => {}
        }
        bans::sync(&mut self.bans, app);
        banners::sync(&mut self.banners, app);
        tag::sync(&mut self.tag, app);
        let mut actions = soundboard::sync(&mut self.soundboard, app);
        actions.extend(moderation::sync(&mut self.blocked_names, app));
        actions
    }
}

/// What the user did on the screen.
#[derive(Clone, Debug)]
pub enum Message {
    /// The close button, Escape, and the bar's buttons.
    Shell(shell::Message),
    /// A row of the sidebar.
    Tab(GuildTab),
    /// "Delete community".
    Delete,
    /// The Overview page.
    Overview(overview::Message),
    /// The Roles tab: its list, its menu and its editor.
    Roles(roles::Message),
    /// The Moderation page.
    Moderation(moderation::Message),
    /// The Invites page.
    Invites(invites::Message),
    /// The Bans page and its row menu.
    Bans(bans::Message),
    /// The Banners page (member cosmetics).
    Banners(banners::Message),
    /// The Tag page (community tags, #1530).
    Tag(tag::Message),
    /// The Soundboard page and its dialogs (#1573).
    Soundboard(soundboard::Message),
    /// "Ban details".
    BanDetails(ban_details::Message),
    /// The store's confirm over the screen.
    Confirm(confirm::Message),
    /// "Close" of the alert of a revoke that failed.
    DismissError,
}

impl From<shell::Message> for Message {
    fn from(message: shell::Message) -> Self {
        Self::Shell(message)
    }
}

/// The open community settings, as the store models them.
#[must_use]
pub fn model(app: &App) -> Option<GuildSettingsModel> {
    settings_model(app)
}

/// The icon of a tab's row (`GuildSettingsConstants.ts`).
#[must_use]
pub fn tab_icon(tab: GuildTab) -> IconName {
    match tab {
        GuildTab::Overview => IconName::Gear,
        GuildTab::Roles => IconName::Shield,
        GuildTab::Moderation => IconName::Hammer,
        GuildTab::Members => IconName::User,
        GuildTab::Invites => IconName::Ticket,
        GuildTab::Bans => IconName::Prohibit,
        GuildTab::Banners => IconName::ImageSquare,
        GuildTab::Tag => IconName::Tag,
        GuildTab::Soundboard => IconName::MusicNotes,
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

/// The shell's model: the store's sidebar with each row's message.
fn shell_model<'a>(model: &GuildSettingsModel) -> ShellModel<'a, Message> {
    let (nav, danger) = nav_items(model);
    ShellModel {
        title: model.title.to_owned(),
        sidebar_title: model.sidebar_title.clone(),
        nav,
        danger,
        sidebar_override: None,
    }
}

/// The store's sidebar groups and danger row, each row with its message.
fn nav_items(model: &GuildSettingsModel) -> (Vec<NavGroup<Message>>, Option<NavItem<Message>>) {
    let nav = model
        .nav
        .iter()
        .map(|group| NavGroup {
            label: group.label.map(str::to_owned),
            items: group
                .tabs
                .iter()
                .map(|&tab| NavItem {
                    label: tab.label().to_owned(),
                    icon: Some(tab_icon(tab)),
                    selected: tab == model.tab,
                    external: tab == GuildTab::Members,
                    on_press: Message::Tab(tab),
                })
                .collect(),
        })
        .collect();
    let danger = model.danger.map(|label| NavItem {
        label: label.to_owned(),
        icon: Some(IconName::Trash),
        selected: false,
        external: false,
        on_press: Message::Delete,
    });
    (nav, danger)
}

/// The tabs as the shell draws them, for the Roles tab's sidebar once its list was left.
fn tabs<'a>(model: &GuildSettingsModel) -> Element<'a, Message> {
    let (groups, danger) = nav_items(model);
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

/// The community settings screen; over it the Overview's crop step and the store's refusal
/// of a picked image, the Bans tab's row menu, "Ban details", the store's confirm and the
/// alert of a failed revoke.
pub fn view<'a>(
    app: &'a App,
    model: &GuildSettingsModel,
    state: &'a State,
    media: &'a media::State,
) -> Element<'a, Message> {
    let mut shell = shell_model(model);
    let page: Element<'a, Message> = match &model.page {
        GuildPage::Overview(overview) => {
            overview::view(app, model.guild_id, overview, &state.overview, media)
                .map(Message::Overview)
        }
        GuildPage::Moderation(moderation) => moderation::view(
            app,
            moderation,
            moderation::blocked_banners(app, model.guild_id).as_ref(),
            media,
        )
        .map(Message::Moderation),
        GuildPage::Invites => {
            match flaxative_core::admin::invites::list_model(app, InviteScope::Guild) {
                Some(list) => invites::view(app, &list, media).map(Message::Invites),
                None => column![space()].into(),
            }
        }
        // Member cosmetics (Task 31): only while the server has them and the user may.
        GuildPage::Banners => match banners::model(app, model.guild_id) {
            Some(page) => banners::view(app, &page, &state.banners, media).map(Message::Banners),
            None => column![space()].into(),
        },
        // Community tags (#1530): only while the server has them and the user may.
        GuildPage::Tag => match flaxative_core::guild_tags::editor_model(app, model.guild_id) {
            Some(editor) => tag::view(app, &editor, &state.tag, media).map(Message::Tag),
            None => column![space()].into(),
        },
        // The community's sounds (#1573).
        GuildPage::Soundboard => match soundboard::model(app, model.guild_id, &state.soundboard) {
            Some(page) => {
                soundboard::view(app, &page, &state.soundboard, media).map(Message::Soundboard)
            }
            None => column![space()].into(),
        },
        GuildPage::Bans => match flaxative_core::admin::bans::model(app) {
            Some(list) => bans::view(app, &list, &state.bans, media).map(Message::Bans),
            None => column![space()].into(),
        },
        GuildPage::Roles => match flaxative_core::admin::roles::model(app) {
            Some(roles_model) => {
                shell.sidebar_override = Some(if state.roles.dismissed {
                    roles::dismissed_sidebar(
                        tabs(model),
                        Message::Roles(roles::Message::BackToRoles),
                    )
                } else {
                    roles::sidebar(&roles_model, &state.roles).map(Message::Roles)
                });
                match &roles_model.editor {
                    Some(editor) => role_editor::view(editor).map(Message::Roles),
                    None => column![space()].into(),
                }
            }
            None => column![space()].into(),
        },
    };
    let screen = shell::view(
        shell,
        page,
        model.bar.as_ref().map(bar),
        media::reduced_motion(app),
    );
    let screen = if model.tab == GuildTab::Overview {
        overview::over(screen, app, &state.overview, media, Message::Overview)
    } else {
        // Each layer a stack, open or not (#552).
        crate::widgets::covered::alone(screen)
    };
    let screen = match model.tab {
        GuildTab::Bans => bans::menu_over(screen, app, &state.bans, Message::Bans),
        GuildTab::Roles => roles::menu_over(screen, app, &state.roles, Message::Roles),
        _ => crate::widgets::covered::alone(screen),
    };
    // The Soundboard tab's dialog and alert (#1573); none on another tab.
    let screen = soundboard::over(screen, app, &state.soundboard, media, Message::Soundboard);
    let screen = ban_details::over(screen, app, media, Message::BanDetails);
    // Over "Transfer community ownership" the store's alert is that modal's to draw, on top
    // of it (`main::modals::transfer_ownership::over`).
    if let Some(shown) = confirm::model(app, &message_actions::State::default())
        .filter(|_| crate::screens::main::modals::transfer_ownership::model(app).is_none())
    {
        return confirm::over(screen, &shown, None, Message::Confirm);
    }
    match revoke_failure(app) {
        Some(alert) => confirm::over(screen, &alert, None, |_| Message::DismissError),
        None => crate::widgets::covered::alone(screen),
    }
}

/// The alert of a revoke that failed (`showGenericErrorModal` of `GuildBansTab.tsx` and
/// `useInviteRevoke`), on the tab it came from: the store keeps it as one line, "{title}.
/// {message}".
fn revoke_failure(app: &App) -> Option<confirm::ConfirmModel> {
    let tab = app.admin.guild_settings.as_ref()?.tab;
    let error = app.admin.error.as_deref()?;
    // The store keeps the line in the interface language.
    let (title, body) = match tab {
        GuildTab::Bans => (t(COULDNT_REVOKE_BAN), t(TRY_AGAIN_IN_A_MOMENT)),
        GuildTab::Invites => (t(COULDNT_REVOKE_INVITE), t(REVOKE_FAILED_TEXT)),
        _ => return None,
    };
    (error == format!("{title}. {body}")).then(|| confirm::ConfirmModel {
        kind: confirm::Kind::Error,
        message: None,
        title: title.to_owned(),
        body: body.to_owned(),
        primary: t(confirm::CLOSE).to_owned(),
        danger: false,
        shift_tip: false,
        preview: false,
        alert: true,
        waiting: false,
    })
}

/// The avatars the open tab and its modal show, for the image loader.
#[must_use]
pub fn avatars(app: &App) -> Vec<Avatar> {
    let mut avatars = ban_details::avatars(app);
    if let Some(list) = flaxative_core::admin::bans::model(app) {
        avatars.extend(bans::avatars(app, &list));
    }
    if let Some(list) = flaxative_core::admin::invites::list_model(app, InviteScope::Guild) {
        avatars.extend(crate::screens::entity_settings::invite_list::avatars(
            app, &list,
        ));
    }
    avatars
}

/// Applies `message` and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let admin = |action: AdminAction| vec![UserAction::Admin(action)];
    // What fails while another tab is open is not the refusal of the Overview's image.
    if matches!(message, Message::Tab(_)) {
        state.overview.forget_sent();
    }
    if matches!(
        message,
        Message::Tab(_)
            | Message::Delete
            | Message::Shell(shell::Message::Reset | shell::Message::Save)
    ) {
        state.roles.menu = None;
    }
    match message {
        Message::Shell(shell::Message::Close) => {
            escape(state, app).unwrap_or_else(|| admin(AdminAction::CloseSettings))
        }
        Message::Shell(shell::Message::Reset) => {
            state.overview.reset();
            admin(AdminAction::Form(FormAction::Reset))
        }
        Message::Shell(shell::Message::Save) => admin(AdminAction::Form(FormAction::Save)),
        Message::Tab(tab) => {
            // The Roles tab opens on its list again (`activateOverride`).
            if tab == GuildTab::Roles {
                state.roles.dismissed = false;
            }
            admin(AdminAction::SelectTab(SettingsTabRef::Guild(tab)))
        }
        Message::Delete => match app.admin.guild_settings.as_ref() {
            Some(settings) => admin(AdminAction::DeleteGuild {
                guild_id: settings.guild_id,
                confirmed: false,
            }),
            None => Vec::new(),
        },
        Message::Overview(message) => overview::update(&mut state.overview, message, app),
        Message::Roles(message) => roles::update(&mut state.roles, message, app),
        Message::Moderation(message) => moderation::update(message, app),
        Message::Invites(message) => invites::update(message),
        Message::Bans(message) => bans::update(&mut state.bans, message, app),
        Message::Banners(message) => banners::update(&mut state.banners, message, app),
        Message::Tag(message) => tag::update(&mut state.tag, message, app),
        Message::Soundboard(message) => soundboard::update(&mut state.soundboard, message, app),
        Message::BanDetails(message) => ban_details::update(message),
        Message::Confirm(message) => {
            confirm::update(&mut message_actions::State::default(), message, app)
        }
        Message::DismissError => admin(AdminAction::DismissError),
    }
}

/// What the Escape key closes first while the screen is open: the store's confirm, "Ban
/// details", the Bans tab's row menu, the alert of a failed revoke; on the Overview, the
/// crop step, then the refusal of a picked image (what `view` draws over it); `None` when
/// it is the screen's to close.
pub fn escape(state: &mut State, app: &App) -> Option<Vec<UserAction>> {
    if confirm::model(app, &message_actions::State::default()).is_some() {
        return Some(vec![UserAction::CloseConfirm]);
    }
    if flaxative_core::admin::bans::details_model(app).is_some() {
        return Some(vec![UserAction::Admin(AdminAction::CloseModal)]);
    }
    if state.roles.menu.take().is_some() {
        return Some(Vec::new());
    }
    if state.bans.menu.take().is_some() {
        return Some(Vec::new());
    }
    if revoke_failure(app).is_some() {
        return Some(vec![UserAction::Admin(AdminAction::DismissError)]);
    }
    // The Soundboard tab's alert, then its dialogs, innermost first (#1573).
    if let Some(actions) = soundboard::escape(&mut state.soundboard, app) {
        return Some(actions);
    }
    // The Banners tab's delete confirm, rename, then upload form.
    let banners = &mut state.banners;
    if banners.deleting.take().is_some()
        || banners.renaming.take().is_some()
        || banners.upload.take().is_some()
    {
        return Some(Vec::new());
    }
    let on_overview = app
        .admin
        .guild_settings
        .as_ref()
        .is_some_and(|settings| settings.tab == GuildTab::Overview);
    if !on_overview {
        return None;
    }
    overview::escape(&mut state.overview, app)
}
