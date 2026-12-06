//! Settings → Chat (`fork:fluxer_app/src/features/user/components/modals/tabs/
//! ChatSettingsTab.tsx`, `chat_settings_tab/{DisplayTab,ChatSettingsTabInputTab}.tsx`; Text
//! chat spec §3.8, §9.10):
//!
//! - Display: "Media display" (two switches), "Link previews", "Reactions" and "Spoiler
//!   content" (a radio of three). These are the account's synced settings: a change is sent
//!   with `PATCH /users/@me/settings` and shows at once (`flaxative_core::chat::settings`).
//! - Input: "Turn text smileys into emoji", a local setting.
//!
//! The original's other chat settings ("Strip tracking parameters from URLs" and the rest of
//! its Links tab among them) are listed in its Advanced tab only: they are
//! [`advanced_chat`](super::advanced_chat).

use flaxative_core::App;
use flaxative_core::chat::settings::{ChatSettingChange, DisplaySettings, display};
use fluxer_proto::models::RenderSpoilers;
use iced::widget::{Column, column, container, radio, text, toggler};
use iced::{Border, Center, Fill, Padding, Pixels};

use super::{BODY_LINE_HEIGHT, BODY_SIZE, Message, section};
use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::{DARK, Theme, palette};

/// The Display section (`DISPLAY_2_DESCRIPTOR`).
pub const DISPLAY: &str = "Display";
/// The Input section (`INPUT_DESCRIPTOR`).
pub const INPUT: &str = "Input";
/// `MEDIA_DISPLAY_DESCRIPTOR` and its switches.
pub const MEDIA_DISPLAY: &str = "Media display";
pub const INLINE_EMBED_MEDIA: &str = "When posted as links in chat";
/// `WHEN_UPLOADED_DIRECTLY_TO_DESCRIPTOR` with the instance's product name (the default).
pub const INLINE_ATTACHMENT_MEDIA: &str = "When uploaded directly to Fluxer";
/// `LINK_PREVIEWS_DESCRIPTOR` and its switch.
pub const LINK_PREVIEWS: &str = "Link previews";
pub const RENDER_EMBEDS: &str = "Show embeds and preview website links";
/// `REACTIONS_DESCRIPTOR` and its switch.
pub const REACTIONS: &str = "Reactions";
pub const RENDER_REACTIONS: &str = "Show emoji reactions on messages";
/// `SPOILER_CONTENT_DESCRIPTOR`.
pub const SPOILER_CONTENT: &str = "Spoiler content";
/// `CONVERT_EMOTICONS_TO_EMOJI_DESCRIPTOR`.
pub const CONVERT_EMOTICONS: &str = "Turn text smileys into emoji";

/// The choices of "Spoiler content" (`spoilerOptions`): value, name, description. The
/// permission's label is `formatPermissionLabel(MANAGE_MESSAGES)`.
pub const SPOILER_OPTIONS: [(RenderSpoilers, &str, &str); 3] = [
    (
        RenderSpoilers::OnClick,
        "On click",
        "Show spoiler content when clicked",
    ),
    (
        RenderSpoilers::IfModerator,
        "In channels I moderate",
        "Always show spoiler content in channels where you have the \"Manage messages\" \
         permission",
    ),
    (
        RenderSpoilers::Always,
        "Always",
        "Always show spoiler content",
    ),
];

/// `.sectionContent` of a `SettingsTabSection`: its title (1rem, semibold) over its controls.
const SUBSECTION_TITLE_SIZE: f32 = 16.0;

/// What the Display section shows: the account's synced display settings, changes on their
/// way included.
#[must_use]
pub fn display_model(app: &App) -> DisplaySettings {
    display(app)
}

/// What the Input section shows: "Turn text smileys into emoji".
#[must_use]
pub fn input_model(app: &App) -> bool {
    app.chat.settings.convert_emoticons
}

/// A `SettingsTabSection`: its title, then its content.
fn subsection<'a>(title: &str, content: Element<'a, Message>) -> Element<'a, Message> {
    column![
        text(title.to_owned())
            .size(SUBSECTION_TITLE_SIZE)
            .font(FONT_SANS_SEMIBOLD),
        content
    ]
    .spacing(DARK.spacing.s3)
    .width(Fill)
    .into()
}

/// A form `Switch`: the label, the switch at the end.
fn switch<'a>(
    label: &str,
    value: bool,
    change: fn(bool) -> ChatSettingChange,
) -> Element<'a, Message> {
    iced::widget::row![
        text(label.to_owned())
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
            .width(Fill),
        toggler(value)
            .size(20)
            .on_toggle(move |value| Message::Chat(change(value))),
    ]
    .spacing(DARK.spacing.s3)
    .align_y(Center)
    .into()
}

/// A `SwitchGroup`: the switches on a bordered card, one line between each.
pub(crate) fn switch_group<'a, M: 'a>(items: Vec<Element<'a, M>>) -> Element<'a, M> {
    let mut group = Column::new().spacing(DARK.spacing.s2);
    for (index, item) in items.into_iter().enumerate() {
        if index > 0 {
            group = group.push(super::border());
        }
        group = group.push(item);
    }
    container(group)
        .padding(DARK.spacing.s3)
        .width(Fill)
        .style(|theme: &Theme| container::Style {
            border: Border {
                color: theme.colors().background_modifier_accent,
                width: 1.0,
                radius: 8.0.into(),
            },
            ..palette::container::secondary(theme)
        })
        .into()
}

/// Draws the Display section.
pub fn view_display<'a>(model: &DisplaySettings) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let media = switch_group(vec![
        switch(
            INLINE_EMBED_MEDIA,
            model.inline_embed_media,
            ChatSettingChange::InlineEmbedMedia,
        ),
        switch(
            INLINE_ATTACHMENT_MEDIA,
            model.inline_attachment_media,
            ChatSettingChange::InlineAttachmentMedia,
        ),
    ]);
    let mut spoilers = Column::new().spacing(spacing.s3);
    for (value, name, description) in SPOILER_OPTIONS {
        spoilers = spoilers.push(
            column![
                radio(name, value, Some(model.render_spoilers), |value| {
                    Message::Chat(ChatSettingChange::RenderSpoilers(value))
                })
                .size(18)
                .spacing(spacing.s2)
                .text_size(BODY_SIZE)
                .font(FONT_SANS_MEDIUM),
                container(
                    text(description)
                        .size(BODY_SIZE - 1.0)
                        .style(palette::text::secondary)
                )
                .padding(Padding {
                    left: 26.0,
                    ..Padding::ZERO
                }),
            ]
            .spacing(spacing.s1),
        );
    }
    let content = column![
        subsection(MEDIA_DISPLAY, media),
        subsection(
            LINK_PREVIEWS,
            switch(
                RENDER_EMBEDS,
                model.render_embeds,
                ChatSettingChange::RenderEmbeds
            )
        ),
        subsection(
            REACTIONS,
            switch(
                RENDER_REACTIONS,
                model.render_reactions,
                ChatSettingChange::RenderReactions
            )
        ),
        subsection(SPOILER_CONTENT, spoilers.into()),
    ]
    .spacing(spacing.s6);
    section(DISPLAY, None, Some(content.into()))
}

/// Draws the Input section.
pub fn view_input<'a>(convert_emoticons: bool) -> Element<'a, Message> {
    section(
        INPUT,
        None,
        Some(switch(
            CONVERT_EMOTICONS,
            convert_emoticons,
            ChatSettingChange::ConvertEmoticons,
        )),
    )
}
