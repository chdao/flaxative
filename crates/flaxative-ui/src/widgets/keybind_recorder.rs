//! The shortcut recorder of Settings → Keybinds (Desktop shell plan, Task 36; spec §8.5),
//! as the original's `KeybindEditorPopout`
//! (`fork:fluxer_app/src/features/input/components/KeybindRecorder.tsx`): while it is on the
//! page it takes every key and mouse button of the window (nothing else sees them: the focus
//! is trapped), and ends with the combo pressed or with a cancel.
//!
//! - A key other than a modifier is committed at once, with the modifiers held.
//! - A modifier alone is committed when the last modifier is let go (`modifierOnly`); when
//!   one modifier was pressed on both sides, the combo is that modifier's both sides
//!   (`bothSides`, its left key as the code).
//! - The middle, back and forward mouse buttons (1, 3, 4 as the DOM numbers them) are
//!   committed with the modifiers held; the left and right buttons cancel, as Escape does.
//!
//! [`Capture`] is that state machine, fed with `iced` events; [`recorder`] is the widget
//! around the recording box that feeds it and publishes the outcome. The widget exists only
//! while the store records (`app.machine.shell.recording`), so each recording starts afresh.
//!
//! Keys are never logged (spec §12): the `Debug` of [`Capture`] names no key, and nothing
//! here traces.

use std::fmt;

use flaxative_core::shell::KeyCombo;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell};
use iced::keyboard::{self, Modifiers, key};
use iced::{Event, Length, Rectangle, Size, mouse};

use crate::Element;
use crate::keybinds::{dom_code, mouse_button_number};
use crate::theme::Theme;

/// How a recording ended.
#[derive(Clone, PartialEq, Eq)]
pub enum Captured {
    /// The combo pressed.
    Combo(KeyCombo),
    /// Escape, or the left or right mouse button.
    Cancel,
}

impl fmt::Debug for Captured {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Combo(_) => f.write_str("Combo(…)"),
            Self::Cancel => f.write_str("Cancel"),
        }
    }
}

/// A modifier, as its keys' DOM codes name it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Ctrl,
    Alt,
    Shift,
    Meta,
}

impl Kind {
    /// The modifier of a DOM code, if it is a modifier key.
    fn of(code: &str) -> Option<Self> {
        Some(match code {
            "ControlLeft" | "ControlRight" => Self::Ctrl,
            "AltLeft" | "AltRight" => Self::Alt,
            "ShiftLeft" | "ShiftRight" => Self::Shift,
            "MetaLeft" | "MetaRight" => Self::Meta,
            _ => return None,
        })
    }

    /// Its left and right keys.
    const fn codes(self) -> [&'static str; 2] {
        match self {
            Self::Ctrl => ["ControlLeft", "ControlRight"],
            Self::Alt => ["AltLeft", "AltRight"],
            Self::Shift => ["ShiftLeft", "ShiftRight"],
            Self::Meta => ["MetaLeft", "MetaRight"],
        }
    }

    fn set(self, combo: &mut KeyCombo) {
        match self {
            Self::Ctrl => combo.ctrl = true,
            Self::Alt => combo.alt = true,
            Self::Shift => combo.shift = true,
            Self::Meta => combo.meta = true,
        }
    }
}

/// The recorder's state machine: the modifier keys held and seen, the last modifier-only
/// combo, whether a key other than a modifier was pressed, whether it ended. Its `Debug`
/// names no key.
#[derive(Clone, Default)]
pub struct Capture {
    /// The modifier keys held, by DOM code.
    held: Vec<String>,
    /// The modifier keys pressed since the recording started.
    seen: Vec<String>,
    /// The combo of the modifiers alone, as the last modifier press made it.
    last_modifier: Option<KeyCombo>,
    /// The modifiers the window last reported.
    modifiers: Modifiers,
    /// A key other than a modifier was pressed: a modifier's release commits nothing.
    saw_key: bool,
    /// The recording ended; what comes after is taken and ignored.
    done: bool,
}

impl fmt::Debug for Capture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Capture")
            .field("held", &self.held.len())
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}

impl Capture {
    /// One event of the window: whether the recorder takes it (every key and mouse button;
    /// nothing else) and how the recording ended, when this event ended it.
    pub fn feed(&mut self, event: &Event) -> (bool, Option<Captured>) {
        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                self.modifiers = *modifiers;
                (false, None)
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                repeat,
                ..
            }) => {
                if self.done || *repeat {
                    return (true, None);
                }
                (true, self.key_pressed(key, *physical_key, *modifiers))
            }
            Event::Keyboard(keyboard::Event::KeyReleased { physical_key, .. }) => {
                if self.done {
                    return (true, None);
                }
                (true, self.key_released(*physical_key))
            }
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                if self.done {
                    return (true, None);
                }
                let outcome = match button {
                    mouse::Button::Left | mouse::Button::Right => Some(Captured::Cancel),
                    button => mouse_button_number(*button).map(|number| {
                        let mut combo = KeyCombo {
                            mouse_button: Some(number),
                            global: true,
                            ..self.held_modifiers()
                        };
                        combo.ctrl |= self.modifiers.control();
                        combo.alt |= self.modifiers.alt();
                        combo.shift |= self.modifiers.shift();
                        combo.meta |= self.modifiers.logo();
                        Captured::Combo(combo)
                    }),
                };
                (true, self.end(outcome))
            }
            Event::Mouse(mouse::Event::ButtonReleased(_)) => (true, None),
            _ => (false, None),
        }
    }

    /// Ends the recording with `outcome`, if there is one.
    fn end(&mut self, outcome: Option<Captured>) -> Option<Captured> {
        if outcome.is_some() {
            self.done = true;
        }
        outcome
    }

    /// The modifiers of the modifier keys held, as a combo with nothing else.
    fn held_modifiers(&self) -> KeyCombo {
        let mut combo = KeyCombo::default();
        for code in &self.held {
            if let Some(kind) = Kind::of(code) {
                kind.set(&mut combo);
            }
        }
        combo
    }

    fn key_pressed(
        &mut self,
        key: &keyboard::Key,
        physical: key::Physical,
        modifiers: Modifiers,
    ) -> Option<Captured> {
        if matches!(key, keyboard::Key::Named(key::Named::Escape)) {
            return self.end(Some(Captured::Cancel));
        }
        let code = match physical {
            key::Physical::Code(code) => Some(dom_code(code)),
            key::Physical::Unidentified(_) => None,
        };
        let name = key_name(key);
        // The window's flags, and the modifier keys it has seen held.
        let mut combo = KeyCombo {
            ctrl: modifiers.control(),
            alt: modifiers.alt(),
            shift: modifiers.shift(),
            meta: modifiers.logo(),
            global: true,
            ..KeyCombo::default()
        };
        let held = self.held_modifiers();
        combo.ctrl |= held.ctrl;
        combo.alt |= held.alt;
        combo.shift |= held.shift;
        combo.meta |= held.meta;
        if let Some(kind) = code.as_deref().and_then(Kind::of) {
            let code = code.unwrap_or_default();
            kind.set(&mut combo);
            if !self.held.contains(&code) {
                self.held.push(code.clone());
            }
            if !self.seen.contains(&code) {
                self.seen.push(code.clone());
            }
            self.last_modifier = Some(KeyCombo {
                key: name,
                code: Some(code),
                modifier_only: true,
                ..combo
            });
            return None;
        }
        if name.is_empty() && code.is_none() {
            return None;
        }
        self.saw_key = true;
        self.end(Some(Captured::Combo(KeyCombo {
            key: name,
            code,
            ..combo
        })))
    }

    fn key_released(&mut self, physical: key::Physical) -> Option<Captured> {
        let key::Physical::Code(code) = physical else {
            return None;
        };
        let code = dom_code(code);
        if Kind::of(&code).is_none() || self.saw_key {
            return None;
        }
        self.held.retain(|held| *held != code);
        if !self.held.is_empty() {
            return None;
        }
        let mut combo = self.last_modifier.take()?;
        let kinds = [
            (combo.ctrl, Kind::Ctrl),
            (combo.alt, Kind::Alt),
            (combo.shift, Kind::Shift),
            (combo.meta, Kind::Meta),
        ];
        let mut set = kinds.iter().filter(|(on, _)| *on).map(|(_, kind)| *kind);
        if let (Some(kind), None) = (set.next(), set.next()) {
            let [left, right] = kind.codes();
            if self.seen.iter().any(|seen| seen == left)
                && self.seen.iter().any(|seen| seen == right)
            {
                combo.code = Some(left.to_owned());
                combo.both_sides = true;
            }
        }
        self.end(Some(Captured::Combo(combo)))
    }
}

/// The key as the DOM's `KeyboardEvent.key` names it, without the modifiers applied (`m`,
/// `Enter`, `ArrowUp`, `F8`, ` ` for the space bar, `Meta` for the logo key); empty for a key
/// without a name.
#[must_use]
pub fn key_name(key: &keyboard::Key) -> String {
    match key {
        keyboard::Key::Character(text) => text.to_string(),
        keyboard::Key::Named(key::Named::Space) => " ".to_owned(),
        keyboard::Key::Named(key::Named::Super | key::Named::Meta) => "Meta".to_owned(),
        keyboard::Key::Named(named) => format!("{named:?}"),
        keyboard::Key::Unidentified => String::new(),
    }
}

/// The recorder around `content` (the recording box): it takes every key and mouse button
/// of the window and sends `on_combo` with the combo pressed, or `on_cancel`.
pub fn recorder<'a, M: Clone + 'a>(
    content: impl Into<Element<'a, M>>,
    on_combo: impl Fn(KeyCombo) -> M + 'a,
    on_cancel: M,
) -> Element<'a, M> {
    Element::new(Recorder {
        content: content.into(),
        on_combo: Box::new(on_combo),
        on_cancel,
    })
}

/// [`recorder`]'s widget.
struct Recorder<'a, M> {
    content: Element<'a, M>,
    on_combo: Box<dyn Fn(KeyCombo) -> M + 'a>,
    on_cancel: M,
}

impl<M: Clone> Widget<M, Theme, iced::Renderer> for Recorder<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Capture>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Capture::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let Some(child) = tree.children.first_mut() else {
            return layout::Node::new(Size::ZERO);
        };
        let node = self.content.as_widget_mut().layout(child, renderer, limits);
        layout::Node::with_children(node.size(), vec![node])
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _viewport: &Rectangle,
    ) {
        let capture = tree.state.downcast_mut::<Capture>();
        let (taken, outcome) = capture.feed(event);
        if taken {
            shell.capture_event();
        }
        match outcome {
            Some(Captured::Combo(combo)) => {
                shell.publish((self.on_combo)(combo));
                shell.request_redraw();
            }
            Some(Captured::Cancel) => {
                shell.publish(self.on_cancel.clone());
                shell.request_redraw();
            }
            None => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        mouse::Interaction::default()
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if let (Some(child), Some(child_layout)) = (tree.children.first(), layout.children().next())
        {
            self.content.as_widget().draw(
                child,
                renderer,
                theme,
                style,
                child_layout,
                cursor,
                viewport,
            );
        }
    }
}
