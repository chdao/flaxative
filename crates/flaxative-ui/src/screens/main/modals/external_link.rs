//! The external-link warning (Text chat spec §18.2.3;
//! `fork:fluxer_app/src/features/messaging/components/modals/ExternalLinkWarningModal.{tsx,module.css}`),
//! shown while the store holds `app.chat.link_warning`: every external link (Markdown links,
//! embeds, a profile's links, link channels) goes through `UserAction::OpenExternal`, which
//! opens a trusted host at once and asks here about the others.
//!
//! ```text
//! | External link warning                    x |
//! |                    (!)                     |   48 px disc, the 24 px warning
//! |        You are about to leave Fluxer       |
//! |   External links can be dangerous. Be careful.
//! | Destination URL:                           |
//! | +----------------------------------------+ |
//! | | https://example.org/handbook           | |   monospace, wraps anywhere
//! | +----------------------------------------+ |
//! | [ ] Always trust **example.org** and skip this warning next time
//! |                        [Cancel] [Visit site]
//! ```
//!
//! "Cancel", the X, a click beside the card and Escape send `CancelExternal`; "Visit site"
//! sends `ConfirmExternal` with the checkbox, which is view state ([`State`]) and starts
//! unticked for every warning.

use flaxative_core::selectors::profile::PRODUCT_NAME;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{Arg, msg, t, t_rich, tf};
use iced::widget::text::{Rich, Span, Wrapping};
use iced::widget::{checkbox, column, container, row, svg, text};
use iced::{Center, Color, Fill, Padding, Pixels, border};

use crate::Element;
use crate::theme::fonts::{FONT_MONO, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::{button, modal};

/// `EXTERNAL_LINK_WARNING_DESCRIPTOR`: the card's title.
pub const TITLE: &str = msg!("External link warning");
/// "External links can be dangerous. Be careful."
pub const CAUTION: &str = msg!("External links can be dangerous. Be careful.");
/// "Destination URL:"
pub const DESTINATION: &str = msg!("Destination URL:");
/// The buttons.
pub const CANCEL: &str = msg!("Cancel");
pub const VISIT_SITE: &str = msg!("Visit site");

/// `.iconCircle { width: 3rem }`, the warning 24 px.
const ICON_DISC: f32 = 48.0;
const ICON_SIZE: f32 = 24.0;
/// `.warningIcon { color: #eab308 }`.
const WARNING_YELLOW: Color = palette::YELLOW_500;
/// `.content { gap: 1.5rem }`, `.iconContainer { gap: 0.75rem }`, `.urlSection { gap: 0.5rem }`.
const GAP: f32 = 24.0;
const ICON_GAP: f32 = 12.0;
const URL_GAP: f32 = 8.0;
/// `.title { font-size: 1rem; font-weight: 600 }`.
const LEAVING_SIZE: f32 = 16.0;
/// `.description`, `.urlLabel`, `.urlText`, `.checkboxLabel { font-size: 0.875rem }`.
const SMALL_SIZE: f32 = 14.0;
const SMALL_LINE: f32 = 20.0;
/// `.urlBox { border-radius: 0.5rem; padding: 0.75rem 1rem }`.
const URL_RADIUS: f32 = 8.0;
const URL_PADDING: Padding = Padding {
    top: 12.0,
    right: 16.0,
    bottom: 12.0,
    left: 16.0,
};

/// What the warning says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WarningModel {
    /// "You are about to leave Fluxer".
    pub leaving: String,
    /// The link as given.
    pub url: String,
    /// Its host, bold in the checkbox's label.
    pub host: String,
    /// "Always trust ", the host, " and skip this warning next time".
    pub trust_label: [String; 3],
    /// The "Always trust" box.
    pub trust: bool,
}

/// The "Always trust" box of the warning that is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub trust: bool,
}

/// What the user did in the warning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// The "Always trust" box was ticked or unticked.
    Trust(bool),
    /// "Cancel", the X, a click beside the card, Escape.
    Cancel,
    /// "Visit site".
    Visit,
}

/// `LEAVING_PRODUCT_DESCRIPTOR`.
#[must_use]
pub fn leaving() -> String {
    tf!(
        msg!("You are about to leave {productName}"),
        productName = PRODUCT_NAME
    )
}

/// The warning the store asks for, if any.
#[must_use]
pub fn model(app: &App, state: &State) -> Option<WarningModel> {
    let warning = app.chat.link_warning.as_ref()?;
    Some(WarningModel {
        leaving: leaving(),
        url: warning.url.clone(),
        host: warning.host.clone(),
        trust_label: super::around_tag(t_rich(
            msg!("Always trust <0>{hostname}</0> and skip this warning next time"),
            &[("hostname", Arg::Text(&warning.host))],
        )),
        trust: state.trust,
    })
}

/// Applies `message` and says what the store has to hear. The box starts unticked again
/// for the next warning.
pub fn update(state: &mut State, message: Message) -> Vec<UserAction> {
    match message {
        Message::Trust(trust) => {
            state.trust = trust;
            Vec::new()
        }
        Message::Cancel => {
            state.trust = false;
            vec![UserAction::CancelExternal]
        }
        Message::Visit => {
            let trust_host = std::mem::take(&mut state.trust);
            vec![UserAction::ConfirmExternal { trust_host }]
        }
    }
}

/// `base` with the warning over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &WarningModel,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let cancel = wrap(Message::Cancel);
    let card = modal::card(
        t(TITLE),
        Some(cancel.clone()),
        view(model).map(wrap.clone()),
        vec![
            button::secondary(t(CANCEL)).on_press(cancel.clone()).into(),
            button::primary(t(VISIT_SITE))
                .width(iced::Shrink)
                .on_press(wrap(Message::Visit))
                .into(),
        ],
        modal::SMALL,
    );
    modal::over(base, card, cancel)
}

/// The card's content.
fn view<'a>(model: &WarningModel) -> Element<'a, Message> {
    let disc = container(
        svg(icons::svg(IconName::Warning))
            .width(ICON_SIZE)
            .height(ICON_SIZE)
            .style(|_: &Theme, _| svg::Style {
                color: Some(WARNING_YELLOW),
            }),
    )
    .center(ICON_DISC)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_modifier_accent.into()),
        border: border::rounded(ICON_DISC / 2.0),
        ..container::Style::default()
    });
    let heading = column![
        super::centre_lines(
            text(model.leaving.clone())
                .size(LEAVING_SIZE)
                .font(FONT_SANS_SEMIBOLD)
                .style(palette::text::default)
        ),
        super::centre_lines(
            text(t(CAUTION))
                .size(SMALL_SIZE)
                .style(palette::text::secondary)
        ),
    ]
    .spacing(4)
    .align_x(Center)
    .width(Fill);
    let destination = column![
        text(t(DESTINATION))
            .size(SMALL_SIZE)
            .font(FONT_SANS_MEDIUM)
            .style(palette::text::secondary),
        container(
            text(model.url.clone())
                .size(SMALL_SIZE)
                .line_height(Pixels(SMALL_LINE))
                .font(FONT_MONO)
                .wrapping(Wrapping::Glyph)
                .style(palette::text::default),
        )
        .width(Fill)
        .padding(URL_PADDING)
        .clip(true)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_tertiary.into()),
                border: border::rounded(URL_RADIUS)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        }),
    ]
    .spacing(URL_GAP);
    let [before, host, after] = model.trust_label.clone();
    let spans: Vec<Span<'a, (), iced::Font>> = vec![
        Span::new(before),
        Span::new(host).font(FONT_SANS_SEMIBOLD),
        Span::new(after),
    ];
    let label = Rich::with_spans(spans)
        .size(SMALL_SIZE)
        .line_height(Pixels(SMALL_LINE))
        .width(Fill);
    let trust = row![
        checkbox(model.trust)
            .on_toggle(Message::Trust)
            .size(16)
            .style(palette::checkbox::default),
        label,
    ]
    .spacing(8)
    .align_y(Center);
    column![
        column![disc, heading].spacing(ICON_GAP).align_x(Center),
        destination,
        trust,
    ]
    .spacing(GAP)
    .padding(Padding {
        bottom: GAP,
        ..Padding::ZERO
    })
    .width(Fill)
    .into()
}
