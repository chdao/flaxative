//! The channel and category Overview tab (Server administration spec §3.6;
//! `CT/ChannelOverviewTab.{tsx,module.css}`,
//! `CT/channel_overview_tab/{ChannelOverviewTopicEditor,SlowmodeControl,SettingsControlRow}.tsx`).
//!
//! ```text
//! Channel name / Category name                 general group (MANAGE_CHANNELS)
//! [ general                                 ]
//! URL                                           a link channel
//! [ https://example.com                     ]
//! ─────────────────────────────────────────────
//! Topic                               9/1,024   messaging group (text, announcement, voice)
//! [ Say hello                               ]
//! Slowmode
//! Wait between messages. Members with …
//! [=====o--------------------------]   Off
//! Announcement channel                  (o)    text and announcement channels
//! Lets other communities follow …
//! ─────────────────────────────────────────────
//! Message retention                             channels with messages, on a server with
//! Messages older than this are deleted …        message retention (#1589)
//! [ Use community setting (Off)          v ]
//! ─────────────────────────────────────────────
//! (the voice settings: voice::group)            a voice channel
//! ─────────────────────────────────────────────
//! Advanced                               >      (voice::advanced)
//! ```
//!
//! A forum or media channel's Overview (`ForumOverviewTab.tsx`) is its name with the post
//! guidelines (the `topic`, up to 4,096 characters) under it; where threads are active the
//! tags (`ForumTagSettings.tsx`: the list, "Add tag", a pencil per tag opening the
//! [`tag_editor`](super::tag_editor)) and "Require people to select tags when posting"; the
//! default reaction (the emoji button opens the picker's pick-one mode, "Remove"), sort
//! order and layout (a media channel: "Hide media download options" instead); the post
//! slowmode with the thread defaults (`ThreadDefaultsSection.tsx`); then "Age restriction"
//! (`AgeRestrictionSection.tsx`) and "Content warning" (`ContentWarningSection.tsx`).
//!
//! The groups are `.settingsGroup`: 0.75 rem between their rows, 1.5 rem above and below,
//! a `--background-modifier-accent` line above all but the first. What the fields show is
//! the store's ([`ChannelOverviewModel`]): a field is drawn when the store gives it, which
//! follows the channel's type and the user's permissions. Every change is a [`FieldEdit`]
//! for the store, except the announcement switch, which is its own action (turning it off
//! asks the follower count on save); nothing is sent before "Save changes" on the bar.
//! Enter in a single-line field saves, as the original's form does. The topic is a plain
//! multi-line field with its counter (spec §13, §17 Q11): the original's emoji, mention and
//! channel autocomplete are not built. The name field has the emoji button and the `:name`
//! suggestions of a channel name ([`channel_name_field`]).

use flaxative_core::App;
use flaxative_core::UserAction;
use flaxative_core::admin::channel::{
    ChannelOverviewModel, SLOWMODE_STOPS, URL_MAX_CHARS, topic_max_chars,
};
use flaxative_core::admin::forum_settings::{
    self as forum, AgeRestrictionModel, ContentWarningModel, ForumModel,
};
use flaxative_core::admin::retention::{self, RetentionModel};
use flaxative_core::admin::{AdminAction, ChannelAdminAction, FieldEdit, FormAction};
use flaxative_core::chat::EmojiRef;
use flaxative_core::format::{self, FormatLocale, ListKind};
use flaxative_i18n::{msg, t, tc, tf};
use fluxer_proto::models::{CONTENT_WARNING_TEXT_MAX, DefaultReaction, ForumTag};
use fluxer_proto::{ChannelType, ForumLayout, ForumSortOrder, Snowflake};
use iced::widget::{Column, button, column, container, row, space, svg, text, toggler};
use iced::{Center, Fill, Padding, Pixels, Rectangle, Shrink, border};

use crate::Element;
use crate::screens::main::channel_name_field::{self, Suggestion};
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::emoji::EmojiImages;
use crate::widgets::form::{self, Choice, radio_group};
use crate::widgets::text_input::{self, field, synced};
use crate::widgets::{popout, slider};

/// `URL_DESCRIPTOR`, and its placeholder (`EXAMPLE_URL`, `I18nDisplayConstants.ts`).
pub const URL: &str = msg!("URL");
pub const URL_PLACEHOLDER: &str = "https://example.com";
/// `ChannelOverviewTopicEditor.tsx`: the label and the empty field's text.
pub const TOPIC: &str = msg!(ctx: "channel-topic-field", "Topic");
/// [`TOPIC`]'s context, as the original's entry has it.
const TOPIC_CONTEXT: &str = "channel-topic-field";
pub const TOPIC_PLACEHOLDER: &str = msg!("Add a topic to this channel");
/// `SlowmodeControl.tsx`: the label, its description with the Bypass Slowmode permission's
/// name (`PermissionLabelDescriptors.ts`), and the value at 0.
pub const SLOWMODE: &str = msg!("Slowmode");
pub const SLOWMODE_DESCRIPTION: &str =
    msg!("Wait between messages. Members with \"Bypass slowmode\" can bypass this.");
pub const OFF: &str = msg!("Off");
/// A forum or media channel's topic and slowmode (`ForumMessageDescriptors.ts`:
/// `GUIDELINES_DESCRIPTOR`, `GUIDELINES_PLACEHOLDER_DESCRIPTOR`, `POST_SLOWMODE_DESCRIPTOR`).
pub const GUIDELINES: &str = msg!("Post guidelines");
pub const GUIDELINES_PLACEHOLDER: &str = msg!("Let people know how to post in this forum");
pub const POST_SLOWMODE: &str = msg!("Slowmode for creating posts");
/// `ANNOUNCEMENT_CHANNEL_DESCRIPTOR` and `ANNOUNCEMENT_CHANNEL_SWITCH_DESCRIPTION_DESCRIPTOR`.
pub const ANNOUNCEMENT_CHANNEL: &str = msg!("Announcement channel");
pub const ANNOUNCEMENT_DESCRIPTION: &str =
    msg!("Lets other communities follow this channel and get copies of what you publish.");

/// `.settingsGroup { gap: var(--spacing-3); padding: var(--spacing-6) 0 }`.
const GROUP_GAP: f32 = 12.0;
const GROUP_PADDING: f32 = 24.0;
/// `.settingsControlLabel { font-size: 0.875rem; line-height: 1.25rem; font-weight: 500 }`.
const LABEL_SIZE: f32 = 14.0;
const LINE: f32 = 20.0;
/// `.settingsControlDescription { font-size: 0.8125rem; line-height: 1.25rem }`.
const DESCRIPTION_SIZE: f32 = 13.0;
/// `.settingsControlText { gap: 0.25rem }`; `.settingsControlRowStacked { gap: 0.75rem }`;
/// `.settingsControlRow { gap: 1rem; padding: 0.25rem 0 }`.
const TEXT_GAP: f32 = 4.0;
const STACKED_GAP: f32 = 12.0;
const ROW_GAP: f32 = 16.0;
const ROW_PADDING: f32 = 4.0;
/// The retention dropdown: wide enough for "Use community setting (3 months)".
const RETENTION_WIDTH: f32 = 288.0;

/// What the user did on the Overview.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The name field's text: custom emoji as `:name:` ([`channel_name_field`]).
    Name(String),
    /// The name field's emoji button, at these bounds (window coordinates): the shell opens
    /// the picker beside it ([`channel_name_field`]).
    NameEmoji(Rectangle),
    /// A suggestion for the `:name` typed in the name field.
    NameSuggestion(EmojiRef),
    Url(String),
    Topic(String),
    /// Seconds: the stop the slider landed on.
    Slowmode(u32),
    /// The announcement switch.
    Announcement(bool),
    /// Enter in the name field: the first suggestion while there are some, else as
    /// [`Message::Submit`].
    NameSubmit,
    /// Enter in another single-line field.
    Submit,
    /// The voice settings (Server administration 30).
    Voice(super::voice::Message),
    /// "Add tag": the tag editor for a new tag.
    AddTag,
    /// A tag's pencil.
    EditTag(Snowflake),
    /// "Require people to select tags when posting".
    RequireTag(bool),
    /// The default reaction's emoji button, at these bounds: the shell opens the picker
    /// beside it.
    ReactionEmoji(Rectangle),
    /// The default reaction's "Remove".
    RemoveReaction,
    SortOrder(ForumSortOrder),
    Layout(ForumLayout),
    /// A media channel's "Hide media download options".
    HideMediaDownload(bool),
    /// "Default hide after inactivity", in minutes.
    AutoArchive(u32),
    /// "Default thread slowmode": the stop the slider landed on.
    ThreadSlowmode(u32),
    /// The 18+ choice (`None`: the same as the category or the community).
    AgeRestriction(Option<bool>),
    /// "Show a content warning" / "Use different text in this channel".
    ContentWarning(bool),
    ContentWarningText(String),
    /// "Message retention" (#1589): `None` is the community's setting, `Some(0)` off.
    MessageRetention(Option<u32>),
}

/// What the store is told. The emoji button is the shell's (it opens the picker); a
/// suggestion, or Enter in the name field while there are some (the first), completes the
/// `:name` typed in the name field of `app`'s open settings.
#[must_use]
pub fn update(message: Message, app: &App) -> Vec<UserAction> {
    let field = channel_name_field::open_field(app);
    let action = match message {
        Message::Name(text) => edit(FieldEdit::Name(match &field {
            Some(field) => field.edited(&text),
            None => text,
        })),
        Message::NameEmoji(_) => return Vec::new(),
        Message::NameSuggestion(emoji) => {
            match field.and_then(|field| channel_name_field::completed(&field, &emoji)) {
                Some(name) => edit(FieldEdit::Name(name)),
                None => return Vec::new(),
            }
        }
        Message::NameSubmit => match channel_name_field::enter_completion(app) {
            Some(Some(name)) => edit(FieldEdit::Name(name)),
            Some(None) => return Vec::new(),
            None => AdminAction::Form(FormAction::Save),
        },
        Message::Url(url) => edit(FieldEdit::Url(url)),
        Message::Topic(topic) => edit(FieldEdit::Topic(topic)),
        Message::Slowmode(seconds) => edit(FieldEdit::Slowmode(seconds)),
        Message::Announcement(on) => AdminAction::Channel(ChannelAdminAction::SetAnnouncement {
            on,
            confirmed: false,
        }),
        Message::Submit => AdminAction::Form(FormAction::Save),
        Message::Voice(message) => return super::voice::update(message),
        Message::AddTag => AdminAction::Channel(ChannelAdminAction::OpenTagEditor { tag_id: None }),
        Message::EditTag(tag_id) => AdminAction::Channel(ChannelAdminAction::OpenTagEditor {
            tag_id: Some(tag_id),
        }),
        Message::RequireTag(on) => edit(FieldEdit::RequireTag(on)),
        Message::ReactionEmoji(_) => return Vec::new(),
        Message::RemoveReaction => edit(FieldEdit::DefaultReaction(None)),
        Message::SortOrder(order) => edit(FieldEdit::SortOrder(order)),
        Message::Layout(layout) => edit(FieldEdit::Layout(layout)),
        Message::HideMediaDownload(on) => edit(FieldEdit::HideMediaDownload(on)),
        Message::AutoArchive(minutes) => edit(FieldEdit::AutoArchive(minutes)),
        Message::ThreadSlowmode(seconds) => edit(FieldEdit::ThreadSlowmode(seconds)),
        Message::AgeRestriction(value) => edit(FieldEdit::AgeRestriction(value)),
        Message::ContentWarning(on) => edit(FieldEdit::ContentWarning(on)),
        Message::ContentWarningText(value) => edit(FieldEdit::ContentWarningText(capped(
            value,
            CONTENT_WARNING_TEXT_MAX,
        ))),
        Message::MessageRetention(seconds) => edit(FieldEdit::MessageRetention(seconds)),
    };
    vec![UserAction::Admin(action)]
}

fn edit(edit: FieldEdit) -> AdminAction {
    AdminAction::Form(FormAction::Edit(edit))
}

/// The slider's value (`formatSlowmodeDuration`): "Off" at 0, else the hours, minutes and
/// seconds in words, joined as `Intl.ListFormat` (`style: 'long', type: 'unit'`) does: in
/// `en-US` with ", " (written here, as before), else as a unit list of the interface
/// language ([`format::list`]).
#[must_use]
pub fn slowmode_text(seconds: u32) -> String {
    if seconds == 0 {
        return t(OFF).to_owned();
    }
    let hours = seconds / 3600;
    let minutes = seconds % 3600 / 60;
    let rest = seconds % 60;
    let mut parts: Vec<String> = Vec::new();
    if hours > 0 {
        parts.push(tf!(
            msg!("{hours, plural, one {# hour} other {# hours}}"),
            hours = hours
        ));
    }
    if minutes > 0 {
        parts.push(tf!(
            msg!("{minutes, plural, one {# minute} other {# minutes}}"),
            minutes = minutes
        ));
    }
    if rest > 0 {
        parts.push(tf!(
            msg!("{seconds, plural, one {# second} other {# seconds}}"),
            seconds = rest
        ));
    }
    let locale = FormatLocale::from_tag(flaxative_i18n::language());
    if locale.is_en_us() {
        parts.join(", ")
    } else {
        format::list(&parts, ListKind::Unit, &locale)
    }
}

/// The Overview page: the general and messaging groups, the voice group
/// ([`voice::group`](super::voice::group)) and, under the groups, the folded "Advanced"
/// section ([`voice::advanced`](super::voice::advanced)).
pub fn view<'a>(
    model: &ChannelOverviewModel,
    images: Option<&crate::widgets::emoji::EmojiImages<'_>>,
    suggestions: &[Suggestion],
) -> Element<'a, Message> {
    let voice = super::voice::group(model, images).map(|group| group.map(Message::Voice));
    let advanced = super::voice::advanced(model).map(|section| section.map(Message::Voice));
    // A forum or media channel (`ForumOverviewTab`): the guidelines under the name, the
    // post slowmode in the next group.
    let forum = matches!(
        model.kind,
        ChannelType::GuildForum | ChannelType::GuildMedia
    );
    let topic_field = |topic: &str| -> Element<'a, Message> {
        let (label, placeholder) = if forum {
            (t(GUIDELINES), t(GUIDELINES_PLACEHOLDER))
        } else {
            (tc(TOPIC_CONTEXT, TOPIC), t(TOPIC_PLACEHOLDER))
        };
        text_input::multiline(topic, topic_max_chars(model.kind), Message::Topic)
            .label(label)
            .placeholder(placeholder)
            .into()
    };
    let mut groups: Vec<Element<'a, Message>> = Vec::new();
    if let Some(name) = &model.name {
        let name_field = channel_name_field::with_button(
            field(
                name.label,
                synced(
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
                }),
                None,
            ),
            Message::NameEmoji,
        );
        let mut general =
            Column::new()
                .spacing(GROUP_GAP)
                .push(name_field)
                .push(channel_name_field::below(
                    &name.value,
                    suggestions,
                    images,
                    Message::NameSuggestion,
                ));
        if let Some(url) = &model.url {
            general = general.push(field(
                t(URL),
                synced(URL_PLACEHOLDER, url)
                    .on_input(|value: String| Message::Url(capped(value, URL_MAX_CHARS)))
                    .on_submit(Message::Submit),
                None,
            ));
        }
        if forum && let Some(topic) = &model.topic {
            general = general.push(topic_field(topic));
        }
        groups.push(general.into());
    }
    let mut messaging = Column::new().spacing(GROUP_GAP);
    let mut any = false;
    if !forum && let Some(topic) = &model.topic {
        any = true;
        messaging = messaging.push(topic_field(topic));
    }
    if let Some(forum_fields) = &model.forum {
        groups.push(tags_group(forum_fields, images));
        groups.push(defaults_group(forum_fields, images));
    }
    if let Some(seconds) = model.slowmode {
        any = true;
        messaging = messaging.push(slowmode(
            if forum { POST_SLOWMODE } else { SLOWMODE },
            seconds,
            Message::Slowmode,
        ));
    }
    if let Some(forum_fields) = &model.forum {
        any = true;
        messaging = messaging.push(thread_defaults(forum_fields));
    }
    if let Some(on) = model.announcement {
        any = true;
        messaging = messaging.push(switch(
            t(ANNOUNCEMENT_CHANNEL),
            t(ANNOUNCEMENT_DESCRIPTION),
            on,
            Message::Announcement,
        ));
    }
    if any {
        groups.push(messaging.into());
    }
    if let Some(retention_model) = &model.message_retention {
        groups.push(retention_group(retention_model));
    }
    if let Some(voice) = voice {
        groups.push(voice);
    }
    if let Some(age) = &model.age_restriction {
        groups.push(age_restriction(age));
    }
    if let Some(warning) = &model.content_warning {
        groups.push(content_warning(warning));
    }
    let page = groups
        .into_iter()
        .enumerate()
        .fold(Column::new().width(Fill), |page, (index, group)| {
            page.push(settings_group(group, index == 0))
        })
        .push(advanced);
    container(page)
        .padding(Padding {
            top: 24.0,
            bottom: 48.0,
            ..Padding::ZERO
        })
        .into()
}

/// What the field takes: `maxLength` cuts what is typed or pasted past it.
fn capped(value: String, max: usize) -> String {
    if value.chars().count() > max {
        value.chars().take(max).collect()
    } else {
        value
    }
}

/// `.settingsGroup`, with its `border-top` line unless it is the first.
fn settings_group<'a>(content: Element<'a, Message>, first: bool) -> Element<'a, Message> {
    let body = container(content).width(Fill).padding(Padding {
        top: if first { 0.0 } else { GROUP_PADDING },
        bottom: GROUP_PADDING,
        ..Padding::ZERO
    });
    if first {
        return body.into();
    }
    let line = container(space().width(Fill).height(1))
        .width(Fill)
        .height(1)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            ..container::Style::default()
        });
    column![line, body].into()
}

/// "Message retention" (#1589): the label and its help line over the dropdown, whose first
/// choice is the community's setting.
fn retention_group<'a>(model: &RetentionModel) -> Element<'a, Message> {
    let choices: Vec<Choice<Option<u32>>> = model
        .choices
        .iter()
        .map(|choice| Choice::new(choice.value, choice.label.clone()))
        .collect();
    stacked(
        control_text(
            t(retention::MESSAGE_RETENTION),
            t(retention::RETENTION_HELP),
        ),
        container(form::dropdown(
            &choices,
            &model.value,
            RETENTION_WIDTH,
            Message::MessageRetention,
        ))
        .width(RETENTION_WIDTH)
        .into(),
    )
}

/// `SlowmodeControl` in a stacked `SettingsControlRow`: the label and description over the
/// slider of the 14 stops, its value in words on the right.
fn slowmode<'a>(
    label: &'static str,
    seconds: u32,
    on_change: fn(u32) -> Message,
) -> Element<'a, Message> {
    column![
        control_text(t(label), t(SLOWMODE_DESCRIPTION)),
        slider::stops(seconds, &SLOWMODE_STOPS, slowmode_text, on_change),
    ]
    .spacing(STACKED_GAP)
    .padding(Padding::from([ROW_PADDING, 0.0]))
    .width(Fill)
    .into()
}

/// `.settingsControlText`: the label over its description.
fn control_text<'a>(label: &str, description: &str) -> Element<'a, Message> {
    column![
        text(label.to_owned())
            .size(LABEL_SIZE)
            .line_height(Pixels(LINE))
            .font(FONT_SANS_MEDIUM)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
        text(description.to_owned())
            .size(DESCRIPTION_SIZE)
            .line_height(Pixels(LINE))
            .style(palette::text::muted),
    ]
    .spacing(TEXT_GAP)
    .width(Fill)
    .into()
}

/// The form `Switch`: its label and description on the left, the switch on the right.
fn switch<'a>(
    label: &str,
    description: &str,
    value: bool,
    on_toggle: fn(bool) -> Message,
) -> Element<'a, Message> {
    row![
        control_text(label, description),
        toggler(value).size(20).on_toggle(on_toggle),
    ]
    .spacing(ROW_GAP)
    .align_y(Center)
    .into()
}

/// `.tagListItem`: `min-height: 2.5rem`, `padding: 0.25rem 0.25rem 0.25rem 0.75rem`,
/// `gap: 0.5rem`, a 1 px `--background-modifier-accent` border, `border-radius: 0.5rem`.
const TAG_ROW_HEIGHT: f32 = 40.0;
const TAG_ROW_GAP: f32 = 8.0;
/// `.tagList { gap: 0.375rem }`.
const TAG_LIST_GAP: f32 = 6.0;
/// `.tagListEmoji { width: 1.25rem }`.
const TAG_EMOJI: f32 = 20.0;
/// `.iconButton { width: 2rem; border-radius: 0.375rem }`, its 16 px pencil.
const ICON_BUTTON: f32 = 32.0;
const ICON: f32 = 16.0;
/// The lock of a moderated tag (`LockSimpleIcon size={14}`).
const LOCK: f32 = 14.0;
/// `.emojiPickerButton { width: 2.5rem }`, its emoji 1.5 rem, the smiley 20 px.
pub const EMOJI_BUTTON: f32 = 40.0;
pub const EMOJI_BUTTON_EMOJI: f32 = 24.0;
const SMILEY: f32 = 20.0;
/// `.settingsRow { gap: 0.5rem }`.
const SETTINGS_ROW_GAP: f32 = 8.0;
/// `.hint { font-size: 0.75rem }` (`Forum.module.css`).
const HINT_SIZE: f32 = 12.0;
/// `SafetySettings.module.css`: `.heading { font-size: 1rem; line-height: 1.5rem }`,
/// `.label`, `.hint` and `.quote` 0.875 rem on 1.25 rem; `.header { gap: 0.25rem }`,
/// `.inherited { gap: 0.5rem }`, the quote's 3 px rule and 0.75 rem inset.
const HEADING_SIZE: f32 = 16.0;
const HEADING_LINE: f32 = 24.0;
const SAFETY_TEXT: f32 = 14.0;
const QUOTE_RULE: f32 = 3.0;
const QUOTE_INSET: f32 = 12.0;

/// The tags and "Require people to select tags when posting" (`ForumTagSettings` and its
/// switch).
fn tags_group<'a>(model: &ForumModel, images: Option<&EmojiImages<'_>>) -> Element<'a, Message> {
    let list: Element<'a, Message> = if model.tags.is_empty() {
        text(t(forum::NO_TAGS))
            .size(HINT_SIZE)
            .style(palette::text::muted)
            .into()
    } else {
        model
            .tags
            .iter()
            .fold(Column::new().spacing(TAG_LIST_GAP), |list, tag| {
                list.push(tag_row(tag, images))
            })
            .into()
    };
    let add = small_button(
        t(forum::ADD_TAG),
        Some(IconName::Plus),
        model.can_add_tag.then_some(Message::AddTag),
    );
    let tags = column![control_text(t(forum::TAGS), &forum::tags_hint()), list, add,]
        .spacing(STACKED_GAP)
        .padding(Padding::from([ROW_PADDING, 0.0]))
        .width(Fill);
    column![
        tags,
        switch_only(
            t(forum::REQUIRE_TAG),
            model.require_tag,
            Message::RequireTag
        ),
    ]
    .spacing(GROUP_GAP)
    .into()
}

/// A tag in the list: its emoji, its name, the lock of a moderated tag and the pencil.
fn tag_row<'a>(tag: &ForumTag, images: Option<&EmojiImages<'_>>) -> Element<'a, Message> {
    let emoji = container(
        emoji_of(
            fluxer_proto::models::DefaultReaction {
                emoji_id: tag.emoji_id,
                emoji_name: tag.emoji_name.clone(),
            },
            TAG_EMOJI,
            images,
        )
        .unwrap_or_else(|| space().into()),
    )
    .center(TAG_EMOJI);
    let name = text(tag.name.clone())
        .size(LABEL_SIZE)
        .line_height(Pixels(LINE))
        .font(FONT_SANS_MEDIUM)
        .wrapping(text::Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        });
    let lock = tag.moderated.then(|| {
        crate::widgets::tooltip::tooltip_for(
            svg(icons::svg(IconName::LockSimple))
                .width(LOCK)
                .height(LOCK)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
            t(forum::TAG_MODERATED),
            iced::widget::tooltip::Position::Top,
        )
    });
    let pencil = crate::widgets::tooltip::tooltip_for(
        icon_button(IconName::PencilSimple, Message::EditTag(tag.id)),
        t(forum::EDIT_TAG),
        iced::widget::tooltip::Position::Top,
    );
    container(
        row![emoji, container(name).width(Fill).clip(true)]
            .push(lock)
            .push(pencil)
            .spacing(TAG_ROW_GAP)
            .align_y(Center),
    )
    .height(TAG_ROW_HEIGHT)
    .align_y(Center)
    .padding(Padding {
        top: 4.0,
        right: 4.0,
        bottom: 4.0,
        left: 12.0,
    })
    .width(Fill)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(palette::form_surface(theme).into()),
            border: border::rounded(8)
                .width(1)
                .color(colors.background_modifier_accent),
            ..container::Style::default()
        }
    })
    .into()
}

/// The default reaction, the sort order and the layout (or a media channel's download
/// switch).
fn defaults_group<'a>(
    model: &ForumModel,
    images: Option<&EmojiImages<'_>>,
) -> Element<'a, Message> {
    let mut reaction_row = row![emoji_picker_button(
        model.default_reaction.as_ref(),
        images,
        Message::ReactionEmoji,
    )]
    .spacing(SETTINGS_ROW_GAP)
    .align_y(Center);
    if model.default_reaction.is_some() {
        reaction_row = reaction_row.push(small_button(
            t(forum::REMOVE),
            None,
            Some(Message::RemoveReaction),
        ));
    }
    let reaction = stacked(
        control_text(t(forum::DEFAULT_REACTION), t(forum::DEFAULT_REACTION_HINT)),
        reaction_row.into(),
    );
    let sort = stacked(
        label_only(t(forum::DEFAULT_SORT_ORDER)),
        radio_group(
            &[
                (
                    ForumSortOrder::LatestActivity,
                    t(forum::SORT_RECENT_ACTIVITY),
                    None,
                ),
                (
                    ForumSortOrder::CreationTime,
                    t(forum::SORT_CREATION_DATE),
                    None,
                ),
            ],
            Some(model.sort_order),
            Message::SortOrder,
        ),
    );
    let mut group = column![reaction, sort].spacing(GROUP_GAP);
    if let Some(layout) = model.layout {
        group = group.push(stacked(
            label_only(t(forum::DEFAULT_LAYOUT)),
            radio_group(
                &[
                    (ForumLayout::List, t(forum::LAYOUT_LIST), None),
                    (ForumLayout::Grid, t(forum::LAYOUT_GALLERY), None),
                ],
                Some(layout),
                Message::Layout,
            ),
        ));
    }
    if let Some(hide) = model.hide_media_download {
        group = group.push(switch(
            t(forum::HIDE_MEDIA_DOWNLOAD),
            t(forum::HIDE_MEDIA_DOWNLOAD_HINT),
            hide,
            Message::HideMediaDownload,
        ));
    }
    group.into()
}

/// `ThreadDefaultsSection`: "Default hide after inactivity" and "Default thread slowmode".
fn thread_defaults<'a>(model: &ForumModel) -> Element<'a, Message> {
    let choices: Vec<(u32, &str, Option<&str>)> = forum::AUTO_ARCHIVE_CHOICES
        .iter()
        .map(|(minutes, label)| (*minutes, t(label), None))
        .collect();
    column![
        stacked(
            control_text(
                t(forum::DEFAULT_HIDE_AFTER_INACTIVITY),
                t(forum::HIDE_AFTER_INACTIVITY_HINT),
            ),
            radio_group(&choices, Some(model.auto_archive), Message::AutoArchive),
        ),
        slowmode(
            forum::DEFAULT_THREAD_SLOWMODE,
            model.thread_slowmode,
            Message::ThreadSlowmode,
        ),
    ]
    .spacing(GROUP_GAP)
    .into()
}

/// `AgeRestrictionSection`: the heading, "Who can open this channel" and the three
/// choices with their descriptions.
fn age_restriction<'a>(model: &AgeRestrictionModel) -> Element<'a, Message> {
    let choices: Vec<(Option<bool>, &str, Option<&str>)> = model
        .choices
        .iter()
        .map(|choice| {
            (
                choice.value,
                choice.label.as_str(),
                Some(choice.description.as_str()),
            )
        })
        .collect();
    column![
        column![
            heading(t(forum::AGE_RESTRICTION)),
            safety_text(model.label, true),
        ]
        .spacing(TEXT_GAP),
        radio_group(&choices, Some(model.value), Message::AgeRestriction),
    ]
    .spacing(GROUP_GAP)
    .width(Fill)
    .into()
}

/// `ContentWarningSection`: the heading and its explainer, the inherited warning (its
/// source, the text as a quote, how to remove it), the switch and, while on, the text.
fn content_warning<'a>(model: &ContentWarningModel) -> Element<'a, Message> {
    let mut section = column![
        column![
            heading(t(forum::CONTENT_WARNING)),
            safety_text(t(forum::CONTENT_WARNING_EXPLAINER), false),
        ]
        .spacing(TEXT_GAP)
    ]
    .spacing(GROUP_GAP)
    .width(Fill);
    if let Some(inherited) = &model.inherited {
        let quote = row![
            container(space().width(QUOTE_RULE).height(Fill))
                .height(Fill)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().background_modifier_accent.into()),
                    ..container::Style::default()
                }),
            container(safety_text(&inherited.text, true)).padding(Padding {
                left: QUOTE_INSET,
                ..Padding::ZERO
            }),
        ]
        .height(Shrink);
        section = section.push(
            column![
                safety_text(&inherited.source, true),
                quote,
                safety_text(&inherited.remove, false),
            ]
            .spacing(SETTINGS_ROW_GAP),
        );
    }
    section = section.push(switch_only(
        model.switch_label,
        model.on,
        Message::ContentWarning,
    ));
    if let Some(value) = &model.text {
        section = section.push(
            text_input::multiline(value, CONTENT_WARNING_TEXT_MAX, Message::ContentWarningText)
                .label(t(forum::WARNING_TEXT))
                .placeholder(t(forum::DEFAULT_WARNING_TEXT)),
        );
    }
    section.into()
}

/// `.heading`: 16 px semibold.
fn heading<'a>(label: &str) -> Element<'a, Message> {
    text(label.to_owned())
        .size(HEADING_SIZE)
        .line_height(Pixels(HEADING_LINE))
        .font(FONT_SANS_SEMIBOLD)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        })
        .into()
}

/// `.label` (`--text-primary`, 500) or `.hint` (`--text-primary-muted`).
fn safety_text<'a>(value: &str, primary: bool) -> Element<'a, Message> {
    let line = text(value.to_owned())
        .size(SAFETY_TEXT)
        .line_height(Pixels(LINE));
    if primary {
        line.font(FONT_SANS_MEDIUM)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            })
            .into()
    } else {
        line.style(palette::text::muted).into()
    }
}

/// A stacked `SettingsControlRow`: its text over its control.
fn stacked<'a>(label: Element<'a, Message>, control: Element<'a, Message>) -> Element<'a, Message> {
    column![label, control]
        .spacing(STACKED_GAP)
        .padding(Padding::from([ROW_PADDING, 0.0]))
        .width(Fill)
        .into()
}

/// `.settingsControlLabel` alone.
fn label_only<'a>(label: &str) -> Element<'a, Message> {
    text(label.to_owned())
        .size(LABEL_SIZE)
        .line_height(Pixels(LINE))
        .font(FONT_SANS_MEDIUM)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        })
        .into()
}

/// The form `Switch` without a description.
fn switch_only<'a>(
    label: &str,
    value: bool,
    on_toggle: fn(bool) -> Message,
) -> Element<'a, Message> {
    row![
        container(label_only(label)).width(Fill),
        toggler(value).size(20).on_toggle(on_toggle),
    ]
    .spacing(ROW_GAP)
    .align_y(Center)
    .into()
}

/// The emoji `reaction` drawn at `size`, from the images when there are some.
pub fn emoji_of<'a, M: 'a>(
    reaction: DefaultReaction,
    size: f32,
    images: Option<&EmojiImages<'_>>,
) -> Option<Element<'a, M>> {
    let emoji = crate::widgets::message_content::reactions::to_widget_emoji(
        &crate::widgets::message_content::reactions::from_reaction(&reaction.as_reaction_emoji()?),
    );
    Some(match images {
        Some(images) => crate::widgets::emoji::view(&emoji, size, images, false),
        None => match emoji {
            crate::widgets::emoji::EmojiRef::Unicode(glyph) => text(glyph).size(size * 0.8).into(),
            crate::widgets::emoji::EmojiRef::Custom { .. } => {
                space().width(size).height(size).into()
            }
        },
    })
}

/// `.emojiPickerButton`: the emoji picked, or the smiley; pressed, it says where it is so
/// the picker opens beside it.
pub fn emoji_picker_button<'a, M: 'a>(
    emoji: Option<&DefaultReaction>,
    images: Option<&EmojiImages<'_>>,
    on_press: impl Fn(Rectangle) -> M + 'a,
) -> Element<'a, M> {
    let inner: Element<'a, M> =
        match emoji.and_then(|emoji| emoji_of(emoji.clone(), EMOJI_BUTTON_EMOJI, images)) {
            Some(emoji) => emoji,
            None => svg(icons::svg(IconName::Smiley))
                .width(SMILEY)
                .height(SMILEY)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_tertiary),
                })
                .into(),
        };
    let face = container(inner)
        .center(EMOJI_BUTTON)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_tertiary.into()),
                border: border::rounded(8)
                    .width(1)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        });
    crate::widgets::tooltip::tooltip_for(
        popout::trigger(face, on_press),
        t(forum::PICK_EMOJI),
        iced::widget::tooltip::Position::Top,
    )
    .into()
}

/// `.iconButton`: a 32 px square, its 16 px icon in `--text-tertiary` (`--text-primary`
/// on a hover background when hovered).
fn icon_button<'a>(icon: IconName, on_press: Message) -> Element<'a, Message> {
    button(
        container(
            svg(icons::svg(icon))
                .width(ICON)
                .height(ICON)
                .style(|theme: &Theme, status| svg::Style {
                    color: Some(if matches!(status, svg::Status::Hovered) {
                        theme.colors().text_primary
                    } else {
                        theme.colors().text_tertiary
                    }),
                }),
        )
        .center(ICON_BUTTON),
    )
    .padding(0)
    .on_press(on_press)
    .style(|theme: &Theme, status| button::Style {
        background: matches!(status, button::Status::Hovered | button::Status::Pressed)
            .then(|| theme.colors().background_modifier_hover.into()),
        border: border::rounded(6),
        ..button::Style::default()
    })
    .into()
}

/// A `small` secondary `Button` (34 px, 6 × 10 px padding), with its icon on the left.
pub fn small_button<'a, M: Clone + 'a>(
    label: &str,
    icon: Option<IconName>,
    on_press: Option<M>,
) -> Element<'a, M> {
    let label = text(label.to_owned())
        .size(13)
        .line_height(Pixels(18.0))
        .font(FONT_SANS_SEMIBOLD);
    let content: Element<'a, M> = match icon {
        Some(icon) => row![
            svg(icons::svg(icon))
                .width(ICON)
                .height(ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_primary),
                }),
            label,
        ]
        .spacing(6)
        .align_y(Center)
        .into(),
        None => label.into(),
    };
    button(container(content).center_y(Fill))
        .height(34)
        .padding(Padding::from([6.0, 10.0]))
        .style(palette::button::secondary)
        .on_press_maybe(on_press)
        .into()
}

/// The emoji images a forum's Overview and its tag editor draw: the tags' (in the list),
/// the default reaction's and the editor's emoji (in their buttons).
#[must_use]
pub fn wanted(app: &App) -> Vec<url::Url> {
    let flaxative_core::Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return Vec::new();
    };
    let Some(settings) = app.admin.channel_settings.as_ref() else {
        return Vec::new();
    };
    let Some(channel) = app.channels.by_id.get(&settings.channel_id) else {
        return Vec::new();
    };
    let url = |emoji: DefaultReaction, size: f32| {
        let reaction = emoji.as_reaction_emoji()?;
        crate::widgets::emoji::url(
            &crate::widgets::message_content::reactions::to_widget_emoji(
                &crate::widgets::message_content::reactions::from_reaction(&reaction),
            ),
            endpoints,
            size,
            false,
        )
    };
    let mut urls: Vec<url::Url> = channel
        .available_tags
        .iter()
        .filter_map(|tag| {
            url(
                DefaultReaction {
                    emoji_id: tag.emoji_id,
                    emoji_name: tag.emoji_name.clone(),
                },
                TAG_EMOJI,
            )
        })
        .collect();
    let buttons = settings.overview.draft.default_reaction.iter().chain(
        settings
            .tag_editor
            .iter()
            .filter_map(|editor| editor.emoji.as_ref()),
    );
    urls.extend(buttons.filter_map(|emoji| url(emoji.clone(), EMOJI_BUTTON_EMOJI)));
    urls.sort();
    urls.dedup();
    urls
}
