//! "Create channel" and "Create category" (#663): the modals the guild menu, the channel
//! list's menu and a category's "+" open
//! (`fork:fluxer_app/src/features/channel/components/modals/{ChannelCreateModal.tsx,
//! ChannelCreateModal.module.css,CategoryCreateModal.tsx}`, `ui/radio_group/RadioGroup.module.css`,
//! `ui/components/form/FormInput.module.css`).
//!
//! ```text
//! | Create channel                                  x |   .root.small, 27.5 rem
//! | Channel type                                      |   .sectionLabel 14 px / 500
//! | (o) [#]  Text                                     |   radio, 32 px icon box, name
//! |          Send messages, images, GIFs and emoji    |   15 px / 600 over 13 px muted
//! | ( ) [)]  Voice …                                  |
//! | Channel name                                      |
//! | [ #  new-channel                               ]  |   the type's icon in the field
//! | URL (link channels)                               |
//! | [ https://example.com                          ]  |
//! | (lock) Private channel                       [o ] |   not for a link channel
//! | Only selected members and roles will be …         |
//! |                            [Cancel] [Create channel]   "Next" while private
//!
//! | Add members or roles                            x |
//! | [ (glass) Search members or roles              ]  |
//! | Only the members and roles you pick, plus admins… |
//! | Roles                                             |
//! | [x] (o) Moderators                                |   by position, @everyone left out
//! | Members                                           |
//! | [ ] (a) ada                                       |   at most 25
//! |                                  [Go back] [Skip]    "Create channel" once one is picked
//!
//! | Create category                                 x |
//! | Name                                              |
//! | [ New category                                 ]  |
//! |                           [Cancel] [Create category]
//! ```
//!
//! What the modal holds is the store's ([`flaxative_core::channel_create::create_modal`]): the
//! choices, the text, the errors under the fields and whether the request is out. Enter in
//! a field submits, as the original's form does. The "Private channel" switch and its "Add
//! members or roles" step are #776 (`ChannelCreateAccessStep.{tsx}`,
//! `ChannelCreateModal.module.css` `.private*`, `.access*`). The name field has the emoji
//! button and the `:name` suggestions of a channel name
//! ([`channel_name_field`](super::super::channel_name_field)).

use flaxative_core::admin::OverwriteTarget;
use flaxative_core::channel_create::{
    ACCESS_HINT, AccessRow, AccessStepModel, CreateModalModel, FieldModel, MEMBERS,
    NO_MATCHING_MEMBERS_OR_ROLES, PRIVATE_CHANNEL, PRIVATE_CHANNEL_HINT, ROLES,
    SEARCH_MEMBERS_OR_ROLES, TypeOption, create_modal,
};
use flaxative_core::chat::EmojiRef;
use flaxative_core::{App, ChannelCreateAction, user_avatar};
use flaxative_i18n::t;
use fluxer_proto::{ChannelType, Snowflake};
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{
    Column, button, checkbox, column, container, row, scrollable, space, stack, svg, text, toggler,
};
use iced::{Center, Fill, Length, Padding, Pixels, Rectangle, border};

use crate::Element;
use crate::screens::entity_settings::guild::roles::{DEFAULT_ROLE_COLOR, rgb};
use crate::screens::main::{channel_name_field, media};
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::text_input::{error_text, field, synced};
use crate::widgets::{avatar, button as buttons, modal};

/// `.content { gap: var(--spacing-5) }`.
const CONTENT_GAP: f32 = 20.0;
/// `.section { gap: 0.5rem }`; `.sectionLabel { font-size: 0.875rem; font-weight: 500;
/// line-height: 1.25rem }`.
const SECTION_GAP: f32 = 8.0;
const SECTION_LABEL: f32 = 14.0;
const SECTION_LINE: f32 = 20.0;
/// `.typeGroup { gap: 0.375rem }`; `.radioGroupOption { gap: var(--spacing-2); padding:
/// var(--spacing-1) 0 }`, `--radio-indicator-size: 1.125rem`.
const TYPE_GAP: f32 = 6.0;
const OPTION_GAP: f32 = 8.0;
const OPTION_PADDING: f32 = 4.0;
const RADIO_SIZE: f32 = 18.0;
const RADIO_DOT: f32 = 8.0;
/// `.typeOption { gap: 0.75rem }`; `.typeIcon { 2rem; border-radius: 0.5rem }`,
/// `.typeGlyph { 1.25rem }`.
const TYPE_INNER_GAP: f32 = 12.0;
const TYPE_ICON: f32 = 32.0;
const TYPE_ICON_RADIUS: f32 = 8.0;
const TYPE_GLYPH: f32 = 20.0;
/// `.typeName { font-size: 0.9375rem; font-weight: 600; line-height: 1.25rem }`,
/// `.typeDesc { font-size: 0.8125rem; line-height: 1.125rem }`.
const TYPE_NAME: f32 = 15.0;
const TYPE_NAME_LINE: f32 = 20.0;
const TYPE_DESC: f32 = 13.0;
const TYPE_DESC_LINE: f32 = 18.0;
/// `.input.hasLeftIcon { padding-inline-start: 2.25rem }`; `.leftIcon { inset-inline-start:
/// 0.75rem }`, `.nameIcon { 1rem }`.
const LEFT_ICON_PADDING: f32 = 36.0;
const LEFT_ICON_INSET: f32 = 12.0;
const LEFT_ICON: f32 = 16.0;
/// The field's input: 40 px high, its label 20 px and the 6 px gap above it.
const INPUT_HEIGHT: f32 = 40.0;
const LABEL_BLOCK: f32 = 26.0;
/// `.privateLabel { gap: 0.375rem }`, the `LockSimpleIcon size={16}`; the `Switch`'s label
/// (15 px / 500) and description (13 px muted) with 4 px between.
const PRIVATE_GAP: f32 = 6.0;
const PRIVATE_ICON: f32 = 16.0;
/// `.accessStep { gap: 0.75rem }`, `.accessSearch { gap: 0.375rem }`, `.accessHint
/// { font-size: 0.8125rem; line-height: 1.125rem }`.
const ACCESS_GAP: f32 = 12.0;
const ACCESS_SEARCH_GAP: f32 = 6.0;
/// `.accessList { gap: 1rem; max-height: 20rem }`, `.accessSection { gap: 0.25rem }`,
/// `.accessHeading { margin-bottom: 0.25rem; font-size: 0.75rem; font-weight: 600;
/// line-height: 1rem }`.
const ACCESS_LIST_GAP: f32 = 16.0;
const ACCESS_LIST_MAX: f32 = 320.0;
const ACCESS_SECTION_GAP: f32 = 4.0;
const ACCESS_HEADING: f32 = 12.0;
const ACCESS_HEADING_LINE: f32 = 16.0;
/// `.accessRow { padding: 0.375rem 0.5rem; border-radius: 0.375rem }`, `.accessLabel
/// { gap: 0.5rem }`, `.roleDot { 0.75rem }`, the member's `Avatar size={24}`.
const ACCESS_ROW_PADDING: Padding = Padding {
    top: 6.0,
    right: 8.0,
    bottom: 6.0,
    left: 8.0,
};
const ACCESS_ROW_RADIUS: f32 = 6.0;
const ACCESS_LABEL_GAP: f32 = 8.0;
const ROLE_DOT: f32 = 12.0;
const MEMBER_AVATAR: f32 = 24.0;

/// What the user did in a create modal, or on a way to open one.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A category's "+" (`parent_id`), or a "Create channel" row.
    Open {
        guild_id: Snowflake,
        parent_id: Option<Snowflake>,
    },
    /// A "Channel type" choice.
    Type(ChannelType),
    Name(String),
    /// The name field's emoji button, at these bounds (window coordinates): the picker opens
    /// beside it ([`channel_name_field`]).
    NameEmoji(Rectangle),
    /// A suggestion for the `:name` typed in the name field.
    NameSuggestion(EmojiRef),
    Url(String),
    /// The "Private channel" switch.
    Private(bool),
    /// "Go back" of the access step.
    Back,
    /// The access step's search field.
    SearchAccess(String),
    /// A checkbox of the access step.
    ToggleAccess(OverwriteTarget, bool),
    /// Enter in the name field: the first suggestion while there are some, else as
    /// [`Message::Submit`].
    NameSubmit,
    /// The primary button, or Enter in another field.
    Submit,
    /// "Cancel", the X, a click beside the card, Escape.
    Close,
}

impl Message {
    /// What the store is told; the name field's emoji button and suggestions need the
    /// screen ([`super::super::update`]) and tell it nothing here.
    #[must_use]
    pub fn action(self) -> Option<ChannelCreateAction> {
        Some(match self {
            Self::Open {
                guild_id,
                parent_id,
            } => ChannelCreateAction::Open {
                guild_id,
                parent_id,
            },
            Self::Type(kind) => ChannelCreateAction::SetType(kind),
            Self::Name(name) => ChannelCreateAction::SetName(name),
            Self::Url(url) => ChannelCreateAction::SetUrl(url),
            Self::Private(on) => ChannelCreateAction::SetPrivate(on),
            Self::Back => ChannelCreateAction::Back,
            Self::SearchAccess(query) => ChannelCreateAction::SearchAccess(query),
            Self::ToggleAccess(target, on) => ChannelCreateAction::ToggleAccess(target, on),
            Self::Submit | Self::NameSubmit => ChannelCreateAction::Submit,
            Self::Close => ChannelCreateAction::Close,
            Self::NameEmoji(_) | Self::NameSuggestion(_) => return None,
        })
    }
}

/// What the name field's emoji button, a suggestion and Enter do with the modal of `app`
/// open: the button opens the picker (`Some` anchor and the channel whose emoji it shows),
/// a suggestion (or Enter in the name field while there are some, the first) completes the
/// `:name` typed;
/// anything else is the store's.
#[must_use]
pub fn route(app: &App, message: Message) -> Routed {
    let field = channel_name_field::open_field(app);
    match message {
        Message::NameEmoji(anchor) => Routed::Picker {
            anchor,
            channel_id: match field.map(|field| field.place) {
                Some(flaxative_core::chat::autocomplete::Place::Channel(id)) => Some(id),
                _ => None,
            },
        },
        Message::Name(text) => Routed::Store(ChannelCreateAction::SetName(match &field {
            Some(field) => field.edited(&text),
            None => text,
        })),
        Message::NameSuggestion(emoji) => {
            match field.and_then(|field| channel_name_field::completed(&field, &emoji)) {
                Some(name) => Routed::Store(ChannelCreateAction::SetName(name)),
                None => Routed::Nothing,
            }
        }
        Message::NameSubmit => match channel_name_field::enter_completion(app) {
            Some(Some(name)) => Routed::Store(ChannelCreateAction::SetName(name)),
            Some(None) => Routed::Nothing,
            None => Routed::Store(ChannelCreateAction::Submit),
        },
        other => other.action().map_or(Routed::Nothing, Routed::Store),
    }
}

/// What [`route`] makes of a message.
#[derive(Clone, Debug, PartialEq)]
pub enum Routed {
    Store(ChannelCreateAction),
    /// Open the emoji picker beside `anchor` for the name, with the emoji usable in
    /// `channel_id`.
    Picker {
        anchor: Rectangle,
        channel_id: Option<Snowflake>,
    },
    Nothing,
}

/// The modal the store has open.
#[must_use]
pub fn model(app: &App) -> Option<CreateModalModel> {
    create_modal(app)
}

/// `base` with the modal over it; its messages go through `wrap`. Members' avatars of the
/// access step come from `media`.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &'a App,
    media: &'a media::State,
    model: &CreateModalModel,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    modal::over(base, card(app, media, model).map(wrap), close)
}

/// The card: `Modal.Root size="small"`, the title with the X, the form (or the access
/// step), Cancel (or "Go back") and the primary button.
pub fn card<'a>(
    app: &'a App,
    media: &'a media::State,
    model: &CreateModalModel,
) -> Element<'a, Message> {
    let submit = buttons::primary(model.submit)
        .width(Length::Shrink)
        .on_press_maybe((!model.submitting).then_some(Message::Submit));
    let (content, secondary) = match &model.access {
        Some(access) => (
            access_step(app, media, access),
            buttons::secondary(model.cancel).on_press(Message::Back),
        ),
        None => (
            details(app, media, model),
            buttons::secondary(model.cancel).on_press(Message::Close),
        ),
    };
    modal::card(
        model.title,
        Some(Message::Close),
        content,
        vec![secondary.into(), submit.into()],
        modal::SMALL,
    )
}

/// The details step: the type, the name (with its suggestions and preview), a link's URL,
/// the private switch.
fn details<'a>(
    app: &'a App,
    media: &'a media::State,
    model: &CreateModalModel,
) -> Element<'a, Message> {
    let mut content = Column::new().spacing(CONTENT_GAP);
    if !model.types.is_empty() {
        let options = model
            .types
            .iter()
            .fold(Column::new().spacing(TYPE_GAP), |options, option| {
                options.push(type_row(option))
            });
        content = content.push(
            column![
                text(model.type_label)
                    .size(SECTION_LABEL)
                    .line_height(LineHeight::Absolute(Pixels(SECTION_LINE)))
                    .font(FONT_SANS_MEDIUM),
                options,
            ]
            .spacing(SECTION_GAP),
        );
    }
    let suggestions = channel_name_field::open_field(app)
        .map(|field| channel_name_field::suggestions(app, field.place, &field.text()))
        .unwrap_or_default();
    let images = media::name_images(app, media);
    let below = channel_name_field::below(
        &model.name.value,
        &suggestions,
        images.as_ref(),
        Message::NameSuggestion,
    );
    content = content.push(
        Column::new()
            .spacing(SECTION_GAP)
            .push(name_field(&model.name, model.name_icon))
            .push(below),
    );
    if let Some(url) = &model.url {
        content = content.push(field(
            url.label,
            synced(url.placeholder, &url.value)
                .on_input(Message::Url)
                .on_submit(Message::Submit),
            url.error.clone(),
        ));
    }
    if let Some(on) = model.private {
        content = content.push(private_switch(on));
    }
    content.into()
}

/// The form `Switch` with the lock before "Private channel" (`.privateLabel`,
/// `.privateIcon`: `--text-primary-muted`) and the hint under it.
fn private_switch<'a>(on: bool) -> Element<'a, Message> {
    let label = row![
        svg(icons::svg(IconName::LockSimple))
            .width(PRIVATE_ICON)
            .height(PRIVATE_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
        text(t(PRIVATE_CHANNEL))
            .size(15)
            .line_height(LineHeight::Absolute(Pixels(20.0)))
            .font(FONT_SANS_MEDIUM),
    ]
    .spacing(PRIVATE_GAP)
    .align_y(Center);
    let words = column![
        label,
        text(t(PRIVATE_CHANNEL_HINT))
            .size(13)
            .line_height(LineHeight::Absolute(Pixels(18.0)))
            .style(palette::text::muted),
    ]
    .spacing(4)
    .width(Fill);
    row![words, toggler(on).size(20).on_toggle(Message::Private)]
        .spacing(12)
        .align_y(Center)
        .into()
}

/// "Add members or roles": the search with its hint, then the roles and the members with
/// their checkboxes, or "No matching members or roles".
fn access_step<'a>(
    app: &'a App,
    media: &'a media::State,
    access: &AccessStepModel,
) -> Element<'a, Message> {
    let search = with_left_icon(
        synced(t(SEARCH_MEMBERS_OR_ROLES), &access.query).on_input(Message::SearchAccess),
        IconName::MagnifyingGlass,
        0.0,
    );
    let search = column![
        search,
        text(t(ACCESS_HINT))
            .size(13)
            .line_height(LineHeight::Absolute(Pixels(18.0)))
            .style(palette::text::muted),
    ]
    .spacing(ACCESS_SEARCH_GAP);
    let mut list = Column::new().spacing(ACCESS_LIST_GAP).width(Fill);
    if !access.roles.is_empty() {
        list = list.push(access_section(
            t(ROLES),
            access.roles.iter().map(|role| access_row(app, media, role)),
        ));
    }
    if !access.members.is_empty() {
        list = list.push(access_section(
            t(MEMBERS),
            access
                .members
                .iter()
                .map(|member| access_row(app, media, member)),
        ));
    }
    let list: Element<'a, Message> = if access.roles.is_empty() && access.members.is_empty() {
        container(
            text(t(NO_MATCHING_MEMBERS_OR_ROLES))
                .size(14)
                .style(palette::text::muted),
        )
        .center_x(Fill)
        .padding([16.0, 0.0])
        .into()
    } else {
        container(scrollable(list).height(Length::Shrink).direction(
            scrollable::Direction::Vertical(
                scrollable::Scrollbar::new().width(4).scroller_width(4),
            ),
        ))
        .max_height(ACCESS_LIST_MAX)
        .into()
    };
    column![search, list]
        .push(access.error.clone().map(error_text))
        .spacing(ACCESS_GAP)
        .into()
}

/// `.accessSection`: its heading and rows.
fn access_section<'a>(
    heading: &'static str,
    rows: impl Iterator<Item = Element<'a, Message>>,
) -> Element<'a, Message> {
    let heading = container(
        text(heading)
            .size(ACCESS_HEADING)
            .line_height(LineHeight::Absolute(Pixels(ACCESS_HEADING_LINE)))
            .font(FONT_SANS_SEMIBOLD)
            .style(palette::text::muted),
    )
    .padding(Padding {
        bottom: 4.0,
        ..Padding::ZERO
    });
    Column::with_children(std::iter::once(heading.into()).chain(rows))
        .spacing(ACCESS_SECTION_GAP)
        .width(Fill)
        .into()
}

/// `.accessRow`: the checkbox, then a role's dot or a member's avatar, and the name.
fn access_row<'a>(
    app: &'a App,
    media: &'a media::State,
    row_model: &AccessRow,
) -> Element<'a, Message> {
    let icon: Element<'a, Message> = match row_model.target {
        OverwriteTarget::Role(_) => {
            let color = if row_model.color == 0 {
                DEFAULT_ROLE_COLOR
            } else {
                row_model.color
            };
            container(space().width(ROLE_DOT).height(ROLE_DOT))
                .style(move |_: &Theme| container::Style {
                    background: Some(rgb(color).into()),
                    border: border::rounded(ROLE_DOT / 2.0),
                    ..container::Style::default()
                })
                .into()
        }
        OverwriteTarget::Member(user_id) => member_avatar(app, media, user_id),
    };
    let label = text(row_model.name.clone())
        .size(15)
        .line_height(LineHeight::Absolute(Pixels(20.0)))
        .wrapping(Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        });
    let checked = row_model.checked;
    let target = row_model.target;
    button(
        row![
            checkbox(checked).style(palette::checkbox::default),
            row![icon, label].spacing(ACCESS_LABEL_GAP).align_y(Center),
        ]
        .spacing(ACCESS_LABEL_GAP)
        .align_y(Center),
    )
    .width(Fill)
    .padding(ACCESS_ROW_PADDING)
    .on_press(Message::ToggleAccess(target, !checked))
    .style(|theme: &Theme, status| {
        let colors = theme.colors();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: hovered.then(|| colors.background_modifier_hover.into()),
            text_color: colors.text_primary,
            border: border::rounded(ACCESS_ROW_RADIUS),
            ..button::Style::default()
        }
    })
    .into()
}

/// A member's 24 px avatar, or the users icon for one the client does not know.
fn member_avatar<'a>(
    app: &'a App,
    media: &'a media::State,
    user_id: Snowflake,
) -> Element<'a, Message> {
    let user = app.users.get(user_id).or_else(|| {
        app.channel_create
            .modal
            .as_ref()
            .and_then(|form| app.guilds.by_id.get(&form.guild_id))
            .and_then(|record| record.members.get(&user_id))
            .and_then(|member| member.user.full())
    });
    match (user, app.session.endpoints.as_ref()) {
        (Some(user), Some(endpoints)) => {
            let picture = user_avatar(endpoints, user, MEMBER_AVATAR as u16);
            avatar::view(
                avatar::source(&media.images, &picture, false, media.elapsed),
                MEMBER_AVATAR,
                None,
            )
        }
        _ => svg(icons::svg(IconName::Users))
            .width(MEMBER_AVATAR)
            .height(MEMBER_AVATAR)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary),
            })
            .into(),
    }
}

/// `entry` with `icon` at its start (`leftIcon`, `--text-tertiary`), `top` below the
/// field's top (a label above it).
fn with_left_icon<'a>(
    entry: crate::widgets::text_input::Synced<'a, Message>,
    icon: IconName,
    top: f32,
) -> Element<'a, Message> {
    let entry = entry.padding(Padding {
        top: 10.0,
        right: 16.0,
        bottom: 10.0,
        left: LEFT_ICON_PADDING,
    });
    let glyph = container(
        svg(icons::svg(icon))
            .width(LEFT_ICON)
            .height(LEFT_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .padding(Padding {
        top: top + (INPUT_HEIGHT - LEFT_ICON) / 2.0,
        left: LEFT_ICON_INSET,
        ..Padding::ZERO
    });
    stack![entry, glyph].into()
}

/// The name field; the channel modal's has the chosen type's icon at its start
/// (`leftIcon`, `--text-tertiary`).
fn name_field<'a>(
    name: &FieldModel,
    icon: Option<flaxative_core::selectors::sidebar::ChannelIcon>,
) -> Element<'a, Message> {
    let mut entry = synced(
        name.placeholder,
        &flaxative_core::channel_name::plain(&name.value),
    )
    .on_input(Message::Name)
    .on_submit(Message::NameSubmit)
    .padding(Padding {
        top: 10.0,
        right: channel_name_field::INPUT_RIGHT,
        bottom: 10.0,
        left: 16.0,
    });
    let Some(icon) = icon else {
        return channel_name_field::with_button(
            field(name.label, entry, name.error.clone()),
            Message::NameEmoji,
        );
    };
    entry = entry.padding(Padding {
        top: 10.0,
        right: channel_name_field::INPUT_RIGHT,
        bottom: 10.0,
        left: LEFT_ICON_PADDING,
    });
    let glyph = container(
        svg(icons::svg(icons::for_channel(icon)))
            .width(LEFT_ICON)
            .height(LEFT_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .padding(Padding {
        top: LABEL_BLOCK + (INPUT_HEIGHT - LEFT_ICON) / 2.0,
        left: LEFT_ICON_INSET,
        ..Padding::ZERO
    });
    channel_name_field::with_button(
        stack![field(name.label, entry, name.error.clone()), glyph].into(),
        Message::NameEmoji,
    )
}

/// A "Channel type" option (`RadioGroup` with `optionAlign="center"` and the modal's
/// `renderContent`): the radio, the type's icon in its box (`--text-primary` when chosen,
/// else `--text-primary-muted`), the name over its line.
fn type_row<'a>(option: &TypeOption) -> Element<'a, Message> {
    let chosen = option.selected;
    let indicator = container(container(space()).width(RADIO_DOT).height(RADIO_DOT).style(
        move |theme: &Theme| container::Style {
            background: chosen.then(|| theme.colors().brand_primary_fill.into()),
            border: border::rounded(RADIO_DOT / 2.0),
            ..container::Style::default()
        },
    ))
    .center(RADIO_SIZE)
    .style(move |theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: chosen.then(|| colors.brand_primary.into()),
            // The light theme's rings (`RadioGroup.module.css:16-21`).
            border: border::rounded(RADIO_SIZE / 2.0).width(2).color(
                crate::theme::palette::radio_ring(
                    theme,
                    chosen,
                    if chosen {
                        colors.brand_primary
                    } else {
                        colors.interactive_muted
                    },
                ),
            ),
            ..container::Style::default()
        }
    });
    let glyph = container(
        svg(icons::svg(icons::for_channel(option.icon)))
            .width(TYPE_GLYPH)
            .height(TYPE_GLYPH)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(if chosen {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_primary_muted
                }),
            }),
    )
    .center(TYPE_ICON)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_modifier_hover.into()),
        border: border::rounded(TYPE_ICON_RADIUS),
        ..container::Style::default()
    });
    let words = column![
        text(option.name)
            .size(TYPE_NAME)
            .line_height(LineHeight::Absolute(Pixels(TYPE_NAME_LINE)))
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
        text(option.description)
            .size(TYPE_DESC)
            .line_height(LineHeight::Absolute(Pixels(TYPE_DESC_LINE)))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    ]
    .width(Fill);
    button(
        row![
            indicator,
            row![glyph, words].spacing(TYPE_INNER_GAP).align_y(Center),
        ]
        .spacing(OPTION_GAP)
        .align_y(Center),
    )
    .width(Fill)
    .padding(Padding::from([OPTION_PADDING, 0.0]))
    .on_press(Message::Type(option.kind))
    .style(|_: &Theme, _| button::Style::default())
    .into()
}
