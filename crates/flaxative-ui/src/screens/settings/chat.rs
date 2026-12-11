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
use flaxative_i18n::{msg, t, tc, tf};
use fluxer_proto::models::RenderSpoilers;
use iced::widget::{Column, column, container, radio, text, toggler};
use iced::{Border, Center, Fill, Padding, Pixels};

use super::{BODY_LINE_HEIGHT, BODY_SIZE, Message, section};
use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::{DARK, Theme, palette};

/// The Display section (`DISPLAY_2_DESCRIPTOR`).
pub const DISPLAY: &str = msg!(ctx: "chat-settings-section", "Display");
/// The context of the sections' titles (the original's `msgctxt`).
pub(crate) const SECTION_CONTEXT: &str = "chat-settings-section";
/// The Input section (`INPUT_DESCRIPTOR`).
pub const INPUT: &str = msg!(ctx: "chat-settings-section", "Input");
/// `MEDIA_DISPLAY_DESCRIPTOR` and its switches.
pub const MEDIA_DISPLAY: &str = msg!("Media display");
pub const INLINE_EMBED_MEDIA: &str = msg!("When posted as links in chat");
/// `WHEN_UPLOADED_DIRECTLY_TO_DESCRIPTOR` with the instance's product name (the default).
pub const INLINE_ATTACHMENT_MEDIA: &str = msg!("When uploaded directly to Fluxer");
/// `LINK_PREVIEWS_DESCRIPTOR` and its switch.
pub const LINK_PREVIEWS: &str = msg!("Link previews");
pub const RENDER_EMBEDS: &str = msg!("Show embeds and preview website links");
/// `REACTIONS_DESCRIPTOR` and its switch.
pub const REACTIONS: &str = msg!("Reactions");
pub const RENDER_REACTIONS: &str = msg!("Show emoji reactions on messages");
/// `SPOILER_CONTENT_DESCRIPTOR`.
pub const SPOILER_CONTENT: &str = msg!("Spoiler content");
/// `CONVERT_EMOTICONS_TO_EMOJI_DESCRIPTOR`.
pub const CONVERT_EMOTICONS: &str = msg!("Turn text smileys into emoji");

/// The choices of "Spoiler content" (`spoilerOptions`): value, name, description. The
/// permission's label is `formatPermissionLabel(MANAGE_MESSAGES)`.
pub const SPOILER_OPTIONS: [(RenderSpoilers, &str, &str); 3] = [
    (
        RenderSpoilers::OnClick,
        msg!("On click"),
        msg!("Show spoiler content when clicked"),
    ),
    (
        RenderSpoilers::IfModerator,
        msg!("In channels I moderate"),
        msg!(
            "Always show spoiler content in channels where you have the \"Manage messages\" permission"
        ),
    ),
    (
        RenderSpoilers::Always,
        msg!("Always"),
        msg!("Always show spoiler content"),
    ),
];

/// `WHEN_UPLOADED_DIRECTLY_TO_DESCRIPTOR`: [`INLINE_ATTACHMENT_MEDIA`] as the original writes
/// it, the product name an argument.
pub(crate) const UPLOADED_DIRECTLY_TO: &str = msg!("When uploaded directly to {productName}");
/// The product name of [`UPLOADED_DIRECTLY_TO`] (the default instance's).
pub(crate) const PRODUCT_NAME: &str = "Fluxer";
/// The description of "In channels I moderate" as the original writes it, the permission's
/// label an argument ([`SPOILER_OPTIONS`] has it written out).
const IF_MODERATOR_DESCRIPTION: &str = msg!(
    "Always show spoiler content in channels where you have the \"{manageMessagesPermissionLabel}\" permission"
);
/// `formatPermissionLabel(MANAGE_MESSAGES)`.
const MANAGE_MESSAGES: &str = msg!("Manage messages");

/// The description of a choice of "Spoiler content", in the interface language.
pub(crate) fn spoiler_description(value: RenderSpoilers, description: &'static str) -> String {
    match value {
        RenderSpoilers::IfModerator => tf!(
            IF_MODERATOR_DESCRIPTION,
            manageMessagesPermissionLabel = t(MANAGE_MESSAGES)
        ),
        _ => t(description).to_owned(),
    }
}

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
            t(INLINE_EMBED_MEDIA),
            model.inline_embed_media,
            ChatSettingChange::InlineEmbedMedia,
        ),
        switch(
            &tf!(UPLOADED_DIRECTLY_TO, productName = PRODUCT_NAME),
            model.inline_attachment_media,
            ChatSettingChange::InlineAttachmentMedia,
        ),
    ]);
    let mut spoilers = Column::new().spacing(spacing.s3);
    for (value, name, description) in SPOILER_OPTIONS {
        spoilers = spoilers.push(
            column![
                radio(t(name), value, Some(model.render_spoilers), |value| {
                    Message::Chat(ChatSettingChange::RenderSpoilers(value))
                })
                .size(18)
                .spacing(spacing.s2)
                .text_size(BODY_SIZE)
                .font(FONT_SANS_MEDIUM),
                container(
                    text(spoiler_description(value, description))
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
        subsection(t(MEDIA_DISPLAY), media),
        subsection(
            t(LINK_PREVIEWS),
            switch(
                t(RENDER_EMBEDS),
                model.render_embeds,
                ChatSettingChange::RenderEmbeds
            )
        ),
        subsection(
            t(REACTIONS),
            switch(
                t(RENDER_REACTIONS),
                model.render_reactions,
                ChatSettingChange::RenderReactions
            )
        ),
        subsection(t(SPOILER_CONTENT), spoilers.into()),
    ]
    .spacing(spacing.s6);
    section(tc(SECTION_CONTEXT, DISPLAY), None, Some(content.into()))
}

/// Draws the Input section.
pub fn view_input<'a>(convert_emoticons: bool) -> Element<'a, Message> {
    section(
        tc(SECTION_CONTEXT, INPUT),
        None,
        Some(switch(
            t(CONVERT_EMOTICONS),
            convert_emoticons,
            ChatSettingChange::ConvertEmoticons,
        )),
    )
}
