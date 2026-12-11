//! "Duplicate channel" (Server administration 29;
//! `fork:fluxer_app/src/features/channel/components/modals/ChannelDuplicateModal.{tsx,module.css}`):
//! the modal the channel menu's "Duplicate channel" opens (with Shift, the store copies the
//! channel without it).
//!
//! ```text
//! | Duplicate channel                               x |   .root.small, 27.5 rem
//! | Channel name                                      |
//! | [ general                                      ]  |   prefilled with the source's
//! | The new channel will reuse the permissions from   |   12 px --text-secondary,
//! | #general.                                         |   the name in --text-primary 600
//! |                            [Cancel] [Create channel]
//! ```
//!
//! What the modal shows is the store's ([`DuplicateModel`]): the source, the helper, the
//! refusal under the field and whether the request is out. The name as typed is this view's
//! ([`State`]) until "Create channel" (or Enter) sends it with the request.

use flaxative_core::admin::channel::{
    DUPLICATE_CHANNEL, DuplicateModel, NAME_MAX_CHARS, duplicate_model,
};
use flaxative_core::admin::{AdminAction, ChannelAdminAction};
use flaxative_core::channel_create::{CANCEL, CHANNEL_NAME, CREATE_CHANNEL};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::Snowflake;
use iced::widget::text::{LineHeight, Rich};
use iced::widget::{column, container, rich_text, span};
use iced::{Length, Padding};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::widgets::text_input::{field, input};
use crate::widgets::{button as buttons, modal};

/// `DUPLICATE_CHANNEL_DESCRIPTOR`.
pub const TITLE: &str = DUPLICATE_CHANNEL;
/// `EXAMPLE_CHANNEL_NAME` (`I18nDisplayConstants.ts`): the name field's placeholder.
pub const NAME_PLACEHOLDER: &str = "new-channel";
/// `THIS_CHANNEL_DESCRIPTOR`: the helper's name for a channel without one.
const THIS_CHANNEL: &str = msg!("this channel");
/// The helpers the store writes (`admin::channel`, a voice channel's first), the source's name in
/// `<0>`.
const HELPERS: [&str; 2] = [
    msg!(
        "The new voice channel will reuse the permissions, user limit, and bitrate from <0>{channelLabel}</0>."
    ),
    msg!("The new channel will reuse the permissions from <0>{channelLabel}</0>."),
];

/// `.content { gap: var(--spacing-5); padding-bottom: var(--spacing-4) }`.
const CONTENT_GAP: f32 = 20.0;
const CONTENT_BOTTOM: f32 = 16.0;
/// `.helperText { font-size: 0.75rem; line-height: 1.4; margin: 0.375rem 0 0 }`.
const HELPER_SIZE: f32 = 12.0;
const HELPER_GAP: f32 = 6.0;

/// The name as typed in the open modal.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// The source and its name as typed; nothing typed yet shows the store's.
    edited: Option<(Snowflake, String)>,
}

impl State {
    /// The name the field shows.
    #[must_use]
    pub fn name<'a>(&'a self, model: &'a DuplicateModel) -> &'a str {
        match &self.edited {
            Some((channel_id, name)) if *channel_id == model.channel_id => name,
            _ => &model.name,
        }
    }

    /// Forgets the name typed once the modal is closed.
    pub fn sync(&mut self, app: &App) {
        if duplicate_model(app).is_none() {
            self.edited = None;
        }
    }
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Name(String),
    /// "Create channel", or Enter in the field.
    Submit,
    /// "Cancel", the X, a click beside the card, Escape.
    Close,
}

/// The modal the store has open.
#[must_use]
pub fn model(app: &App) -> Option<DuplicateModel> {
    duplicate_model(app)
}

/// Applies `message` and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let Some(model) = model(app) else {
        return Vec::new();
    };
    match message {
        Message::Name(name) => {
            let name = name.chars().take(NAME_MAX_CHARS).collect();
            state.edited = Some((model.channel_id, name));
            Vec::new()
        }
        Message::Submit => vec![UserAction::Admin(AdminAction::Channel(
            ChannelAdminAction::Duplicate {
                channel_id: model.channel_id,
                name: state.name(&model).to_owned(),
            },
        ))],
        Message::Close => vec![UserAction::Admin(AdminAction::CloseModal)],
    }
}

/// `base` with the modal over it; its messages go through `wrap`.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &DuplicateModel,
    state: &State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    modal::over(base, card(model, state).map(wrap), close)
}

/// The card: `Modal.Root size="small"`, the title with the X, the name with its helper,
/// Cancel and "Create channel".
pub fn card<'a>(model: &DuplicateModel, state: &State) -> Element<'a, Message> {
    let name = field(
        t(CHANNEL_NAME),
        input(NAME_PLACEHOLDER, state.name(model))
            .on_input(Message::Name)
            .on_submit(Message::Submit),
        model.error.clone(),
    );
    let content = container(
        column![name, helper(&model.helper)]
            .spacing(HELPER_GAP)
            .width(Length::Fill),
    )
    .padding(Padding {
        bottom: CONTENT_BOTTOM,
        ..Padding::ZERO
    });
    let content = column![content].spacing(CONTENT_GAP);
    let submit = buttons::primary(t(CREATE_CHANNEL))
        .width(Length::Shrink)
        .on_press_maybe((!model.submitting).then_some(Message::Submit));
    modal::card(
        t(TITLE),
        Some(Message::Close),
        content.into(),
        vec![
            buttons::secondary(t(CANCEL))
                .on_press(Message::Close)
                .into(),
            submit.into(),
        ],
        modal::SMALL,
    )
}

/// The helper split around the source's name (`#name`, or "this channel"): the text
/// before it, the name, the text after it.
#[must_use]
pub fn helper_parts(helper: &str) -> (&str, &str, &str) {
    // The words around the name, as the interface language writes them.
    for message in HELPERS {
        let around = tf!(message, channelLabel = super::ARGUMENT_MARK);
        let Some((before, after)) = around.split_once(super::ARGUMENT_MARK) else {
            continue;
        };
        if helper.len() >= before.len() + after.len()
            && helper.starts_with(before)
            && helper.ends_with(after)
        {
            let end = helper.len() - after.len();
            return (
                &helper[..before.len()],
                &helper[before.len()..end],
                &helper[end..],
            );
        }
    }
    let this_channel = t(THIS_CHANNEL);
    let start = helper
        .rfind(" #")
        .map(|start| start + 1)
        .or_else(|| helper.rfind(this_channel));
    match start {
        Some(start) => {
            let end = (helper.len() - usize::from(helper.ends_with('.'))).max(start);
            (&helper[..start], &helper[start..end], &helper[end..])
        }
        None => (helper, "", ""),
    }
}

/// The helper under the field, the source's name in `<strong>` (`--text-primary`, 600).
fn helper<'a>(helper: &str) -> Element<'a, Message> {
    let (before, strong, after) = helper_parts(helper);
    let text: Rich<'a, (), Message, Theme> = rich_text![
        span(before.to_owned()),
        span(strong.to_owned())
            .font(FONT_SANS_SEMIBOLD)
            .color(crate::theme::view_color(|colors| colors.text_primary)),
        span(after.to_owned()),
    ]
    .size(HELPER_SIZE)
    .line_height(LineHeight::Relative(1.4))
    .style(|theme: &Theme| iced::widget::text::Style {
        color: Some(theme.colors().text_secondary),
    });
    text.into()
}
