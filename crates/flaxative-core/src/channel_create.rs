//! Creating channels and categories (#663), pulled forward from server administration:
//! the original's `ChannelCreateModal.tsx` and `CategoryCreateModal.tsx`
//! (`fluxer_app/src/features/channel/components/modals/`, with
//! `utils/ChannelCreateModalUtils.ts`).
//!
//! ```text
//! Open / OpenCategory --MANAGE_CHANNELS?--> the modal
//! Submit --empty name, link without a URL--> the field's error (the browser's)
//!        --else--> POST /guilds/{id}/channels --refused--> the server's message under
//!                                                          the name (`useFormSubmit`)
//!                                            --answer--> the modal closes; a text, voice,
//!                     announcement, forum or media channel opens once its CHANNEL_CREATE
//!                     is in (it may come before the answer or after it)
//! ```
//!
//! Who may: `MANAGE_CHANNELS` in the guild for the guild menu and the channel list's menu
//! (`Permission.can(MANAGE_CHANNELS, {guildId})`), in the category for its "+"
//! (`Permission.can(MANAGE_CHANNELS, channel)`, `ChannelItem.tsx`). The channel types are
//! the original's (`getChannelTypeOptions`): text, voice, announcement and link, then forum
//! and media in a guild with threads (`ThreadGuilds.isActive`). The request is
//! [`GuildChannelCreate`]: the name as typed (the server normalises it), a voice channel's
//! defaults, a link channel's URL. The channel is not put in the store from the answer:
//! the `CHANNEL_CREATE` the server sends does that, as everywhere else.
//!
//! The "Private channel" switch (#776; `ChannelCreateModal.tsx`, `ChannelCreateAccessStep.tsx`):
//! offered for every type but a link. With it on, the primary button says "Next" and opens
//! the "Add members or roles" step: the roles (but @everyone) by position and the members
//! (the cached ones and those the server finds, as the Permissions tab's add popout, at most
//! [`ACCESS_MEMBER_LIMIT`]), each with a checkbox. Its primary button says "Skip" while
//! nothing is picked, else "Create channel"; "Go back" returns to the details. The request
//! then carries `permission_overwrites` (`buildPrivateChannelOverwrites`): VIEW_CHANNEL
//! denied to @everyone, and allowed (with CONNECT for a voice channel) to each pick and to
//! the user creating it.

use std::collections::HashSet;

use flaxative_i18n::{msg, t};
use fluxer_proto::models::{GuildChannelCreate, PermissionOverwrite};
use fluxer_proto::{ChannelType, GatewayEvent, Permissions, Snowflake};
use url::Url;

use crate::admin::OverwriteTarget;
use crate::admin::overwrites::{self, AddOverride};
use crate::app::App;
use crate::channels::Channels;
use crate::effect::{ApiRequest, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, ChannelCreateAction, CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::ids::EffectId;
use crate::selectors::sidebar::ChannelIcon;
use crate::session::Session;

/// `maxLength={100}` of both name fields.
pub const NAME_MAX_CHARS: usize = 100;
/// `maxLength={1024}` of the URL field.
pub const URL_MAX_CHARS: usize = 1024;

/// `CREATE_CHANNEL_DESCRIPTOR`: the channel modal's title and button.
pub const CREATE_CHANNEL: &str = msg!("Create channel");
/// `CREATE_CATEGORY_DESCRIPTOR`: the category modal's title and button.
pub const CREATE_CATEGORY: &str = msg!("Create category");
/// `CHANNEL_TYPE_DESCRIPTOR`.
pub const CHANNEL_TYPE: &str = msg!("Channel type");
/// `CHANNEL_NAME_DESCRIPTOR`.
pub const CHANNEL_NAME: &str = msg!("Channel name");
/// `EXAMPLE_CHANNEL_NAME`, the channel name's placeholder.
pub const CHANNEL_NAME_PLACEHOLDER: &str = "new-channel";
/// The category modal's `NAME_DESCRIPTOR` and `NEW_CATEGORY_DESCRIPTOR`.
pub const CATEGORY_NAME: &str = msg!("Name");
pub const CATEGORY_NAME_PLACEHOLDER: &str = msg!("New category");
/// `URL_DESCRIPTOR` and `EXAMPLE_URL`.
pub const URL_LABEL: &str = "URL";
pub const URL_PLACEHOLDER: &str = "https://example.com";
/// `CANCEL_DESCRIPTOR`.
pub const CANCEL: &str = msg!("Cancel");
/// What Chromium says of an empty `required` field and of a `type="url"` field that does
/// not hold a URL: the original's form is checked by the browser before it is sent.
pub const FILL_OUT_THIS_FIELD: &str = msg!("Please fill out this field.");
pub const ENTER_A_URL: &str = msg!("Please enter a URL.");
/// The private switch (`PRIVATE_CHANNEL_DESCRIPTOR`, `PRIVATE_CHANNEL_HINT_DESCRIPTOR`).
pub const PRIVATE_CHANNEL: &str = msg!("Private channel");
pub const PRIVATE_CHANNEL_HINT: &str =
    msg!("Only selected members and roles will be able to view this channel.");
/// The access step (`ADD_MEMBERS_OR_ROLES_DESCRIPTOR`, `SKIP_DESCRIPTOR`, `NEXT_DESCRIPTOR`,
/// `GO_BACK_DESCRIPTOR`, `ChannelCreateAccessStep.tsx`).
pub const ADD_MEMBERS_OR_ROLES: &str = msg!("Add members or roles");
pub const SKIP: &str = msg!("Skip");
pub const NEXT: &str = msg!("Next");
pub const GO_BACK: &str = msg!("Go back");
pub const SEARCH_MEMBERS_OR_ROLES: &str = msg!("Search members or roles");
pub const ACCESS_HINT: &str =
    msg!("Only the members and roles you pick, plus admins, can view this channel.");
pub const NO_MATCHING_MEMBERS_OR_ROLES: &str = msg!("No matching members or roles");
pub const ROLES: &str = msg!("Roles");
pub const MEMBERS: &str = msg!("Members");
/// `MEMBER_LIMIT` of the access step.
pub const ACCESS_MEMBER_LIMIT: usize = 25;
/// `AN_UNEXPECTED_ERROR_OCCURRED_PLEASE_TRY_AGAIN_DESCRIPTOR` (`lib/forms`): a refusal
/// without the API's error body.
pub const UNEXPECTED_ERROR: &str = msg!("An unexpected error occurred. Try again.");

/// The create modals' state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChannelCreate {
    /// The modal, when open.
    pub modal: Option<CreateForm>,
    /// The `POST /guilds/{id}/channels` out.
    creating: Option<EffectId>,
    /// The channel created and its guild, to open once its `CHANNEL_CREATE` is in.
    open_on_arrival: Option<(Snowflake, Snowflake)>,
    /// The channels (and their guilds) to open once this event is reduced
    /// ([`ChannelCreate::take_follow_ups`]).
    follow_ups: Vec<(Snowflake, Snowflake)>,
}

/// What the open modal holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateForm {
    pub guild_id: Snowflake,
    pub kind: CreateKind,
    /// The "Channel type" chosen ([`ChannelType::GuildCategory`] for a category).
    pub channel_type: ChannelType,
    /// The name as it is saved: custom emoji as their tokens (the field shows them as
    /// `:name:`, [`crate::channel_name`]).
    pub name: String,
    /// The custom emoji the name field knows by name: those picked or completed in it.
    pub name_emoji: crate::channel_name::EmojiNames,
    /// A link channel's URL.
    pub url: String,
    /// Under the name: the browser's check, or the server's refusal.
    pub name_error: Option<String>,
    /// Under the URL: the browser's check.
    pub url_error: Option<String>,
    /// The "Private channel" switch.
    pub private: bool,
    /// The details, or (private) "Add members or roles".
    pub step: CreateStep,
    /// The roles and members picked in the access step, in the order picked.
    pub access: Vec<OverwriteTarget>,
    /// The access step's search.
    pub search: AddOverride,
}

/// The channel modal's steps (`Step`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CreateStep {
    #[default]
    Details,
    Access,
}

impl CreateForm {
    /// The switch is on and the type may be private (`privateSelected`).
    #[must_use]
    pub fn private_selected(&self) -> bool {
        self.private
            && matches!(self.kind, CreateKind::Channel { .. })
            && self.channel_type != ChannelType::GuildLink
    }
}

/// Which modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateKind {
    /// A channel, under `parent_id` (a category) or at the top.
    Channel {
        parent_id: Option<Snowflake>,
    },
    Category,
}

/// What the reducer reads of the rest of the store.
pub(crate) struct CreateCtx<'a> {
    pub session: &'a Session,
    pub guilds: &'a Guilds,
    pub channels: &'a Channels,
    /// The guilds with threads (`ThreadGuilds`): they offer forum and media channels.
    pub thread_guilds: &'a std::collections::HashSet<Snowflake>,
}

impl ChannelCreate {
    /// Sees every event of a logged-in store.
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        ctx: &CreateCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(UserAction::ChannelCreate(action)) => {
                self.on_action(action, ctx, effects);
            }
            CoreEvent::Api(ApiResult::GuildChannelCreated(channel)) => {
                if self.creating.take().is_none() {
                    return;
                }
                self.modal = None;
                let (Some(guild_id), true) = (channel.guild_id, opens(channel.r#type)) else {
                    return;
                };
                if ctx.channels.by_id.contains_key(&channel.id) {
                    self.open(guild_id, channel.id);
                } else {
                    self.open_on_arrival = Some((guild_id, channel.id));
                }
            }
            CoreEvent::Gateway(GatewayEvent::ChannelCreate(channel)) => {
                if let Some((guild_id, id)) = self.open_on_arrival
                    && id == channel.id
                {
                    self.open_on_arrival = None;
                    self.open(guild_id, id);
                }
            }
            CoreEvent::EffectFailed { id, error } if self.creating == Some(*id) => {
                self.creating = None;
                if let Some(form) = self.modal.as_mut() {
                    form.name_error = Some(refusal_message(error));
                }
            }
            CoreEvent::EffectFailed { id, .. } => {
                if let Some(form) = self.modal.as_mut() {
                    form.search.on_failed(*id);
                }
            }
            CoreEvent::Timer(id) => {
                if let Some(form) = self.modal.as_mut() {
                    form.search.on_timer(*id, form.guild_id, effects);
                }
            }
            CoreEvent::Api(ApiResult::MembersFound {
                guild_id,
                seq,
                response,
            }) => {
                if let Some(form) = self.modal.as_mut()
                    && form.guild_id == *guild_id
                {
                    form.search.on_found(*seq, response);
                }
            }
            _ => {}
        }
    }

    /// `selectChannel(guildId, channel.id)`, once this event is through.
    fn open(&mut self, guild_id: Snowflake, channel_id: Snowflake) {
        self.follow_ups.push((guild_id, channel_id));
    }

    fn on_action(
        &mut self,
        action: &ChannelCreateAction,
        ctx: &CreateCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let me = ctx.session.user().map(|user| user.id);
        match action {
            ChannelCreateAction::Open {
                guild_id,
                parent_id,
            } => {
                let allowed = match parent_id {
                    Some(category) => {
                        can_create_in_category_with(ctx.guilds, ctx.channels, me, *category)
                            && ctx
                                .channels
                                .by_id
                                .get(category)
                                .is_some_and(|c| c.guild_id == Some(*guild_id))
                    }
                    None => can_create_with(ctx.guilds, me, *guild_id),
                };
                if allowed {
                    self.modal = Some(CreateForm::new(
                        *guild_id,
                        CreateKind::Channel {
                            parent_id: *parent_id,
                        },
                    ));
                }
            }
            ChannelCreateAction::OpenCategory { guild_id } => {
                if can_create_with(ctx.guilds, me, *guild_id) {
                    self.modal = Some(CreateForm::new(*guild_id, CreateKind::Category));
                }
            }
            ChannelCreateAction::Close => self.modal = None,
            ChannelCreateAction::SetType(kind) => {
                if let Some(form) = self.modal.as_mut()
                    && matches!(form.kind, CreateKind::Channel { .. })
                    && channel_types(ctx.thread_guilds.contains(&form.guild_id)).contains(kind)
                {
                    form.channel_type = *kind;
                }
            }
            ChannelCreateAction::SetName(name) => {
                if let Some(form) = self.modal.as_mut() {
                    form.name = crate::channel_name::truncate(name, NAME_MAX_CHARS);
                    form.name_emoji.learn(&form.name);
                    form.name_error = None;
                }
            }
            ChannelCreateAction::SetUrl(url) => {
                if let Some(form) = self.modal.as_mut() {
                    form.url = url.chars().take(URL_MAX_CHARS).collect();
                    form.url_error = None;
                }
            }
            ChannelCreateAction::SetPrivate(on) => {
                if let Some(form) = self.modal.as_mut()
                    && matches!(form.kind, CreateKind::Channel { .. })
                {
                    form.private = *on;
                }
            }
            ChannelCreateAction::Back => {
                if let Some(form) = self.modal.as_mut() {
                    form.step = CreateStep::Details;
                }
            }
            ChannelCreateAction::SearchAccess(query) => {
                if let Some(form) = self.modal.as_mut()
                    && form.step == CreateStep::Access
                    && let Some(record) = ctx.guilds.by_id.get(&form.guild_id)
                {
                    overwrites::search_targets(&mut form.search, query, record, effects);
                }
            }
            ChannelCreateAction::ToggleAccess(target, on) => {
                if let Some(form) = self.modal.as_mut()
                    && form.step == CreateStep::Access
                {
                    form.access.retain(|picked| picked != target);
                    if *on {
                        form.access.push(*target);
                    }
                }
            }
            ChannelCreateAction::Submit => self.submit(me, effects),
        }
    }

    /// The browser's checks (`required`, `type="url"`), then the request.
    fn submit(&mut self, me: Option<Snowflake>, effects: &mut Effects<'_>) {
        if self.creating.is_some() {
            return;
        }
        let Some(form) = self.modal.as_mut() else {
            return;
        };
        let link = form.channel_type == ChannelType::GuildLink;
        form.name_error = form
            .name
            .is_empty()
            .then(|| t(FILL_OUT_THIS_FIELD).to_owned());
        form.url_error = if !link {
            None
        } else if form.url.is_empty() {
            Some(t(FILL_OUT_THIS_FIELD).to_owned())
        } else if Url::parse(&form.url).is_err() {
            Some(t(ENTER_A_URL).to_owned())
        } else {
            None
        };
        if form.name_error.is_some() || form.url_error.is_some() {
            return;
        }
        let private = form.private_selected();
        if private && form.step == CreateStep::Details {
            form.step = CreateStep::Access;
            return;
        }
        let mut request = match form.kind {
            CreateKind::Category => GuildChannelCreate::category(form.name.clone()),
            CreateKind::Channel { parent_id } => GuildChannelCreate::channel(
                form.channel_type,
                form.name.clone(),
                link.then(|| form.url.clone()),
                parent_id,
            ),
        };
        if private {
            let mut picked = form.access.clone();
            if let Some(me) = me
                && !picked.contains(&OverwriteTarget::Member(me))
            {
                picked.push(OverwriteTarget::Member(me));
            }
            request.permission_overwrites =
                private_overwrites(form.guild_id, form.channel_type, &picked);
        }
        self.creating = Some(effects.api(ApiRequest::CreateGuildChannel {
            guild_id: form.guild_id,
            request,
        }));
    }

    /// The selections a created channel leads to, once this event is through: its guild,
    /// then the channel.
    pub(crate) fn take_follow_ups(&mut self) -> Vec<CoreEvent> {
        self.follow_ups
            .drain(..)
            .flat_map(|(guild_id, channel_id)| {
                [
                    CoreEvent::User(UserAction::SelectGuild(Some(guild_id))),
                    CoreEvent::User(UserAction::SelectChannel(channel_id)),
                ]
            })
            .collect()
    }

    /// Forgets everything, when the account logs out.
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Whether the request is out.
    #[must_use]
    pub fn submitting(&self) -> bool {
        self.creating.is_some()
    }
}

impl CreateForm {
    fn new(guild_id: Snowflake, kind: CreateKind) -> Self {
        Self {
            guild_id,
            kind,
            channel_type: match kind {
                CreateKind::Channel { .. } => ChannelType::GuildText,
                CreateKind::Category => ChannelType::GuildCategory,
            },
            name: String::new(),
            name_emoji: crate::channel_name::EmojiNames::default(),
            url: String::new(),
            name_error: None,
            url_error: None,
            private: false,
            step: CreateStep::Details,
            access: Vec::new(),
            search: AddOverride::default(),
        }
    }
}

/// `buildPrivateChannelOverwrites`: VIEW_CHANNEL denied to @everyone, then allowed to each
/// of `picked` (with CONNECT in a voice channel).
#[must_use]
pub fn private_overwrites(
    guild_id: Snowflake,
    kind: ChannelType,
    picked: &[OverwriteTarget],
) -> Vec<PermissionOverwrite> {
    let access = if kind == ChannelType::GuildVoice {
        Permissions::VIEW_CHANNEL | Permissions::CONNECT
    } else {
        Permissions::VIEW_CHANNEL
    };
    std::iter::once(PermissionOverwrite {
        id: guild_id,
        kind: 0,
        allow: Permissions::empty(),
        deny: Permissions::VIEW_CHANNEL,
    })
    .chain(picked.iter().map(|target| PermissionOverwrite {
        id: target.id(),
        kind: match target {
            OverwriteTarget::Role(_) => 0,
            OverwriteTarget::Member(_) => 1,
        },
        allow: access,
        deny: Permissions::empty(),
    }))
    .collect()
}

/// `GUILD_TEXT_BASED_CHANNEL_TYPES` and `THREAD_ONLY_CHANNEL_TYPES`: the channels
/// `createChannel` opens once created.
fn opens(kind: ChannelType) -> bool {
    matches!(
        kind,
        ChannelType::GuildText
            | ChannelType::GuildVoice
            | ChannelType::GuildAnnouncement
            | ChannelType::GuildForum
            | ChannelType::GuildMedia
    )
}

/// What a refusal shows under the name (`FormUtils.handleError`): the API's message (for
/// a validation refusal, its fields' messages, which `fluxer-api` joins), else the generic
/// error.
fn refusal_message(error: &CoreError) -> String {
    match error {
        CoreError::Http {
            code: Some(_),
            message,
            ..
        } if !message.trim().is_empty() => message.clone(),
        _ => t(UNEXPECTED_ERROR).to_owned(),
    }
}

/// The "Channel type" choices (`getChannelTypeOptions`), forum and media last when the guild
/// has threads.
#[must_use]
pub fn channel_types(threads: bool) -> Vec<ChannelType> {
    let mut kinds = vec![
        ChannelType::GuildText,
        ChannelType::GuildVoice,
        ChannelType::GuildAnnouncement,
        ChannelType::GuildLink,
    ];
    if threads {
        kinds.extend([ChannelType::GuildForum, ChannelType::GuildMedia]);
    }
    kinds
}

/// Whether "Create channel" and "Create category" are offered for `guild_id`: a guild the
/// user is in, with `MANAGE_CHANNELS` there.
#[must_use]
pub fn can_create(app: &App, guild_id: Snowflake) -> bool {
    can_create_with(&app.guilds, app.session.user().map(|u| u.id), guild_id)
}

/// Whether a category's "+" is offered: `MANAGE_CHANNELS` in the category itself.
#[must_use]
pub fn can_create_in_category(app: &App, category_id: Snowflake) -> bool {
    can_create_in_category_with(
        &app.guilds,
        &app.channels,
        app.session.user().map(|u| u.id),
        category_id,
    )
}

fn can_create_with(guilds: &Guilds, me: Option<Snowflake>, guild_id: Snowflake) -> bool {
    me.is_some_and(|me| {
        guilds.by_id.contains_key(&guild_id)
            && guilds
                .guild_permissions(me, guild_id)
                .contains(Permissions::MANAGE_CHANNELS)
    })
}

fn can_create_in_category_with(
    guilds: &Guilds,
    channels: &Channels,
    me: Option<Snowflake>,
    category_id: Snowflake,
) -> bool {
    let (Some(me), Some(category)) = (me, channels.by_id.get(&category_id)) else {
        return false;
    };
    category.r#type == ChannelType::GuildCategory
        && category
            .guild_id
            .is_some_and(|guild| guilds.by_id.contains_key(&guild))
        && guilds
            .permissions_in(me, category)
            .contains(Permissions::MANAGE_CHANNELS)
}

/// One "Channel type" choice: the icon, the name and the line under it
/// (`ChannelCreateModalUtils.ts`, `ForumChannelTypeOptions.ts`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeOption {
    pub kind: ChannelType,
    pub icon: ChannelIcon,
    pub name: &'static str,
    pub description: &'static str,
    pub selected: bool,
}

/// A text field of the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldModel {
    pub label: &'static str,
    pub value: String,
    pub placeholder: &'static str,
    pub error: Option<String>,
}

/// The open modal, as the UI draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateModalModel {
    pub kind: CreateKind,
    /// "Create channel" / "Create category".
    pub title: &'static str,
    /// "Channel type" and its choices; empty for a category.
    pub type_label: &'static str,
    pub types: Vec<TypeOption>,
    /// "Channel name" (with the chosen type's icon before it) or the category's "Name".
    pub name: FieldModel,
    pub name_icon: Option<ChannelIcon>,
    /// "URL", for a link channel.
    pub url: Option<FieldModel>,
    /// The "Private channel" switch: offered for a channel of any type but a link.
    pub private: Option<bool>,
    /// The "Add members or roles" step, when it shows (instead of the fields above).
    pub access: Option<AccessStepModel>,
    /// "Cancel", or "Go back" in the access step.
    pub cancel: &'static str,
    /// "Create channel" / "Create category" / "Next" / "Skip".
    pub submit: &'static str,
    /// The request is out: the button shows it and does nothing.
    pub submitting: bool,
}

/// "Add members or roles" (`ChannelCreateAccessStep.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessStepModel {
    pub query: String,
    /// The roles but @everyone, by position, filtered by the query.
    pub roles: Vec<AccessRow>,
    /// The cached members and those the server found, filtered, at most
    /// [`ACCESS_MEMBER_LIMIT`].
    pub members: Vec<AccessRow>,
    /// A server search is on its way.
    pub searching: bool,
    /// The server's refusal of the create request.
    pub error: Option<String>,
}

/// A role or member of the access step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessRow {
    pub target: OverwriteTarget,
    pub name: String,
    /// A role's `0xRRGGBB`, 0 for none (and for a member).
    pub color: u32,
    pub checked: bool,
}

fn access_model(app: &App, form: &CreateForm) -> AccessStepModel {
    let query = form.search.query.trim();
    let checked = |target: OverwriteTarget| form.access.contains(&target);
    let (roles, members) = match app.guilds.by_id.get(&form.guild_id) {
        Some(record) => {
            let everyone: HashSet<Snowflake> = std::iter::once(form.guild_id).collect();
            let roles = overwrites::popout_roles(record, &everyone, query)
                .into_iter()
                .map(|role| AccessRow {
                    target: OverwriteTarget::Role(role.id),
                    name: role.name.clone(),
                    color: role.color,
                    checked: checked(OverwriteTarget::Role(role.id)),
                })
                .collect();
            let members = overwrites::popout_members(
                app,
                record,
                &HashSet::new(),
                &form.search,
                query,
                ACCESS_MEMBER_LIMIT,
            )
            .into_iter()
            .map(|member| AccessRow {
                target: OverwriteTarget::Member(member.user_id),
                name: member.label,
                color: 0,
                checked: checked(OverwriteTarget::Member(member.user_id)),
            })
            .collect();
            (roles, members)
        }
        None => (Vec::new(), Vec::new()),
    };
    AccessStepModel {
        query: form.search.query.clone(),
        roles,
        members,
        searching: form.search.searching,
        error: form.name_error.clone(),
    }
}

/// The modal the store has open, if any.
#[must_use]
pub fn create_modal(app: &App) -> Option<CreateModalModel> {
    let form = app.channel_create.modal.as_ref()?;
    let submitting = app.channel_create.submitting();
    Some(match form.kind {
        CreateKind::Category => CreateModalModel {
            kind: form.kind,
            title: t(CREATE_CATEGORY),
            type_label: t(CHANNEL_TYPE),
            types: Vec::new(),
            name: FieldModel {
                label: t(CATEGORY_NAME),
                value: form.name.clone(),
                placeholder: t(CATEGORY_NAME_PLACEHOLDER),
                error: form.name_error.clone(),
            },
            name_icon: None,
            url: None,
            private: None,
            access: None,
            cancel: t(CANCEL),
            submit: t(CREATE_CATEGORY),
            submitting,
        },
        CreateKind::Channel { .. } => {
            let threads = app.chat.threads.enabled.contains(&form.guild_id);
            let private = form.private_selected();
            let access = form.step == CreateStep::Access;
            CreateModalModel {
                kind: form.kind,
                title: if access {
                    t(ADD_MEMBERS_OR_ROLES)
                } else {
                    t(CREATE_CHANNEL)
                },
                type_label: t(CHANNEL_TYPE),
                types: channel_types(threads)
                    .into_iter()
                    .map(|kind| {
                        let (name, description) = type_text(kind);
                        TypeOption {
                            kind,
                            icon: type_icon(kind),
                            name,
                            description,
                            selected: kind == form.channel_type,
                        }
                    })
                    .collect(),
                name: FieldModel {
                    label: t(CHANNEL_NAME),
                    value: form.name.clone(),
                    placeholder: CHANNEL_NAME_PLACEHOLDER,
                    error: form.name_error.clone(),
                },
                name_icon: Some(name_icon(form.channel_type, private)),
                url: (form.channel_type == ChannelType::GuildLink).then(|| FieldModel {
                    label: URL_LABEL,
                    value: form.url.clone(),
                    placeholder: URL_PLACEHOLDER,
                    error: form.url_error.clone(),
                }),
                private: (form.channel_type != ChannelType::GuildLink).then_some(form.private),
                access: access.then(|| access_model(app, form)),
                cancel: if access { t(GO_BACK) } else { t(CANCEL) },
                submit: match (access, private) {
                    (true, _) if form.access.is_empty() => t(SKIP),
                    (false, true) => t(NEXT),
                    _ => t(CREATE_CHANNEL),
                },
                submitting,
            }
        }
    })
}

/// A type choice's name and line (`TEXT_TYPE_DESCRIPTOR`, …, `FORUM_DESCRIPTOR`,
/// `MEDIA_DESCRIPTOR` with their `…_DESC_DESCRIPTOR`s).
fn type_text(kind: ChannelType) -> (&'static str, &'static str) {
    match kind {
        ChannelType::GuildVoice => (
            t(msg!("Voice")),
            t(msg!("Hang out with voice, video and screen share")),
        ),
        ChannelType::GuildAnnouncement => (
            t(msg!("Announcement")),
            t(msg!("Post updates other communities can follow")),
        ),
        ChannelType::GuildLink => (t(msg!("Link")), t(msg!("Shortcut to an external website"))),
        ChannelType::GuildForum => (
            t(msg!("Forum")),
            t(msg!("Posts organized by topic and tags")),
        ),
        ChannelType::GuildMedia => (
            t(msg!("Media")),
            t(msg!("Posts built around images and videos")),
        ),
        _ => (
            t(msg!("Text")),
            t(msg!("Send messages, images, GIFs and emoji")),
        ),
    }
}

/// The name field's icon: `ChannelUtils.getIcon` with @everyone's VIEW_CHANNEL denied while
/// the channel is private (the locked text, voice, announcement and forum icons).
fn name_icon(kind: ChannelType, private: bool) -> ChannelIcon {
    match (type_icon(kind), private) {
        (ChannelIcon::Text, true) => ChannelIcon::TextLocked,
        (ChannelIcon::Voice, true) => ChannelIcon::VoiceLocked,
        (ChannelIcon::Announcement, true) => ChannelIcon::AnnouncementLocked,
        (ChannelIcon::Forum, true) => ChannelIcon::ForumLocked,
        (icon, _) => icon,
    }
}

/// `ChannelUtils.getIcon({type})`.
fn type_icon(kind: ChannelType) -> ChannelIcon {
    match kind {
        ChannelType::GuildVoice => ChannelIcon::Voice,
        ChannelType::GuildAnnouncement => ChannelIcon::Announcement,
        ChannelType::GuildLink => ChannelIcon::Link,
        ChannelType::GuildForum => ChannelIcon::Forum,
        ChannelType::GuildMedia => ChannelIcon::Media,
        ChannelType::GuildCategory => ChannelIcon::Category,
        _ => ChannelIcon::Text,
    }
}
