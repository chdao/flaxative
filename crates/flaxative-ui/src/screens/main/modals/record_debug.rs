//! The developer-mode "Debug …" dialog (#1243; `RecordDebugModal.tsx` over
//! `DebugModal.tsx` and `DebugModal.module.css`): a large modal titled "User debug",
//! "Community member debug", "Channel debug" or "Community debug" whose body is the record
//! as indented JSON in a JSON-highlighted code block that scrolls. The original draws its
//! tab bar only with two tabs or more; a record dialog has one, so none is drawn.
//!
//! ```text
//! +------------------------------------------------------------+
//! | User debug                                              x  |
//! | +--------------------------------------------------------+ |
//! | | {                                                      | |
//! | |   "id": "1533492756723935786",                         | |
//! | |   "username": "charlie", …                             | |
//! | +--------------------------------------------------------+ |
//! +------------------------------------------------------------+
//! ```
//!
//! The store keeps which record is open ([`flaxative_core::record_debug`]); the X, the backdrop
//! and Escape send `UserAction::CloseRecordDebug`.

use flaxative_core::record_debug::RecordDebug;
use flaxative_core::{App, UserAction};
use iced::widget::{container, scrollable};
use iced::{Fill, Padding};

use crate::Element;
use crate::widgets::modal;
use crate::widgets::rich_text::code_block;

/// `.root.large { width: 50rem }`.
pub const WIDTH: f32 = 800.0;
/// The scroll area's height at most, so the card fits a laptop window (the original's
/// modal takes what the window leaves; `.codeSurface { min-height: 18rem }` is not kept).
const CODE_MAX_HEIGHT: f32 = 480.0;
/// `.scrollArea { padding: 1.25rem 1.5rem 1.5rem }`, under the standard header.
const SCROLL_PADDING: Padding = Padding {
    top: 4.0,
    right: 8.0,
    bottom: 8.0,
    left: 8.0,
};

/// What the user did in the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// The X, the backdrop or Escape.
    Close,
}

/// What the dialog shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub title: &'static str,
    /// The one tab's label (not drawn; see the module doc).
    pub label: &'static str,
    /// The record as indented JSON, or "No data available".
    pub json: String,
}

/// The open dialog, if any.
#[must_use]
pub fn model(app: &App) -> Option<Model> {
    let record: RecordDebug = app.record_debug?;
    Some(Model {
        title: record.title(),
        label: record.label(),
        json: record.json(app),
    })
}

/// What the store has to hear of `message`.
#[must_use]
pub fn update(message: Message) -> UserAction {
    match message {
        Message::Close => UserAction::CloseRecordDebug,
    }
}

/// `base` with the dialog over it; `close` is what its X, the backdrop and Escape send.
/// The code block scrolls once it is taller than [`CODE_MAX_HEIGHT`].
pub fn over<'a, M: Clone + 'a>(base: Element<'a, M>, model: &Model, close: M) -> Element<'a, M> {
    let body = container(scrollable(code_block(Some("json"), &model.json, false)).width(Fill))
        .padding(SCROLL_PADDING)
        .width(Fill)
        .max_height(CODE_MAX_HEIGHT);
    let card = modal::card(
        model.title,
        Some(close.clone()),
        body.into(),
        Vec::new(),
        WIDTH,
    );
    modal::over(base, card, close)
}
