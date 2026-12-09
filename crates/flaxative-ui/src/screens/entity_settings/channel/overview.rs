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
//! (the voice settings: voice::group)            a voice channel
//! ─────────────────────────────────────────────
//! Advanced                               >      (voice::advanced)
//! ```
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
    ChannelOverviewModel, NAME_MAX_CHARS, SLOWMODE_STOPS, TOPIC_MAX_CHARS, URL_MAX_CHARS,
};
use flaxative_core::admin::{AdminAction, ChannelAdminAction, FieldEdit, FormAction};
use flaxative_core::chat::EmojiRef;
use iced::widget::{Column, column, container, row, space, text, toggler};
use iced::{Center, Fill, Padding, Pixels, Rectangle};

use crate::Element;
use crate::screens::main::channel_name_field::{self, Suggestion};
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::{Theme, palette};
use crate::widgets::slider;
use crate::widgets::text_input::{self, field, synced};

/// `URL_DESCRIPTOR`, and its placeholder (`EXAMPLE_URL`, `I18nDisplayConstants.ts`).
pub const URL: &str = "URL";
pub const URL_PLACEHOLDER: &str = "https://example.com";
/// `ChannelOverviewTopicEditor.tsx`: the label and the empty field's text.
pub const TOPIC: &str = "Topic";
pub const TOPIC_PLACEHOLDER: &str = "Add a topic to this channel";
/// `SlowmodeControl.tsx`: the label, its description with the Bypass Slowmode permission's
/// name (`PermissionLabelDescriptors.ts`), and the value at 0.
pub const SLOWMODE: &str = "Slowmode";
pub const SLOWMODE_DESCRIPTION: &str =
    "Wait between messages. Members with \"Bypass slowmode\" can bypass this.";
pub const OFF: &str = "Off";
/// `ANNOUNCEMENT_CHANNEL_DESCRIPTOR` and `ANNOUNCEMENT_CHANNEL_SWITCH_DESCRIPTION_DESCRIPTOR`.
pub const ANNOUNCEMENT_CHANNEL: &str = "Announcement channel";
pub const ANNOUNCEMENT_DESCRIPTION: &str =
    "Lets other communities follow this channel and get copies of what you publish.";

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

/// What the user did on the Overview.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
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
}

/// What the store is told. The emoji button is the shell's (it opens the picker); a
/// suggestion, or Enter in the name field while there are some (the first), completes the
/// `:name` typed in the name field of `app`'s open settings.
#[must_use]
pub fn update(message: Message, app: &App) -> Vec<UserAction> {
    let field = channel_name_field::open_field(app);
    let action = match message {
        Message::Name(name) => edit(FieldEdit::Name(name)),
        Message::NameEmoji(_) => return Vec::new(),
        Message::NameSuggestion(emoji) => {
            match field.and_then(|(name, _)| channel_name_field::completed(&name, &emoji)) {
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
    };
    vec![UserAction::Admin(action)]
}

fn edit(edit: FieldEdit) -> AdminAction {
    AdminAction::Form(FormAction::Edit(edit))
}

/// The slider's value (`formatSlowmodeDuration`): "Off" at 0, else the hours, minutes and
/// seconds in words, joined as `Intl.ListFormat` (`style: 'long', type: 'unit'`) does in
/// English.
#[must_use]
pub fn slowmode_text(seconds: u32) -> String {
    if seconds == 0 {
        return OFF.to_owned();
    }
    let unit = |value: u32, name: &str| {
        if value == 1 {
            format!("1 {name}")
        } else {
            format!("{value} {name}s")
        }
    };
    let parts: Vec<String> = [
        (seconds / 3600, "hour"),
        (seconds % 3600 / 60, "minute"),
        (seconds % 60, "second"),
    ]
    .into_iter()
    .filter(|(value, _)| *value > 0)
    .map(|(value, name)| unit(value, name))
    .collect();
    parts.join(", ")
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
    let mut groups: Vec<Element<'a, Message>> = Vec::new();
    if let Some(name) = &model.name {
        let name_field = channel_name_field::with_button(
            field(
                name.label,
                synced(name.placeholder, &name.value)
                    .on_input({
                        let current = name.value.clone();
                        move |value: String| Message::Name(name_edit(&current, value))
                    })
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
                URL,
                synced(URL_PLACEHOLDER, url)
                    .on_input(|value: String| Message::Url(capped(value, URL_MAX_CHARS)))
                    .on_submit(Message::Submit),
                None,
            ));
        }
        groups.push(general.into());
    }
    let mut messaging = Column::new().spacing(GROUP_GAP);
    let mut any = false;
    if let Some(topic) = &model.topic {
        any = true;
        messaging = messaging.push(
            text_input::multiline(topic, TOPIC_MAX_CHARS, Message::Topic)
                .label(TOPIC)
                .placeholder(TOPIC_PLACEHOLDER),
        );
    }
    if let Some(seconds) = model.slowmode {
        any = true;
        messaging = messaging.push(slowmode(seconds));
    }
    if let Some(on) = model.announcement {
        any = true;
        messaging = messaging.push(switch(
            ANNOUNCEMENT_CHANNEL,
            ANNOUNCEMENT_DESCRIPTION,
            on,
            Message::Announcement,
        ));
    }
    if any {
        groups.push(messaging.into());
    }
    if let Some(voice) = voice {
        groups.push(voice);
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

/// What the name field takes: `maxLength` cuts what is typed or pasted past it, never inside
/// a custom emoji token. An edit whose cut would lose one of the emoji already in the name
/// (a letter typed into a full name before a trailing emoji) is refused, keeping `current`.
fn name_edit(current: &str, value: String) -> String {
    use flaxative_core::channel_name::{custom_emoji, truncate};
    if value.chars().count() <= NAME_MAX_CHARS {
        return value;
    }
    let cut = truncate(&value, NAME_MAX_CHARS);
    if custom_emoji(&cut).len() < custom_emoji(current).len() {
        current.to_owned()
    } else {
        cut
    }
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

/// `SlowmodeControl` in a stacked `SettingsControlRow`: the label and description over the
/// slider of the 14 stops, its value in words on the right.
fn slowmode<'a>(seconds: u32) -> Element<'a, Message> {
    column![
        control_text(SLOWMODE, SLOWMODE_DESCRIPTION),
        slider::stops(seconds, &SLOWMODE_STOPS, slowmode_text, Message::Slowmode),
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

#[cfg(test)]
mod name_edit_tests {
    use super::{NAME_MAX_CHARS, name_edit};

    fn full() -> String {
        let token = "<:wave:9>";
        format!(
            "{}{token}",
            "a".repeat(NAME_MAX_CHARS - token.chars().count())
        )
    }

    #[test]
    fn a_short_edit_is_taken() {
        assert_eq!(name_edit("ab", "abc".to_owned()), "abc");
    }

    #[test]
    fn a_letter_past_a_full_name_is_dropped_and_the_emoji_kept() {
        let current = full();
        let typed = format!("{current}x");
        assert_eq!(name_edit(&current, typed), current);
    }

    #[test]
    fn a_letter_before_a_trailing_emoji_in_a_full_name_is_refused() {
        let current = full();
        let typed = format!("x{current}");
        assert_eq!(name_edit(&current, typed), current);
    }

    #[test]
    fn a_long_paste_is_cut_never_inside_a_token() {
        let pasted = format!("{}<:wave:9>", "b".repeat(95));
        let taken = name_edit("", pasted);
        assert_eq!(taken, "b".repeat(95));
    }
}
