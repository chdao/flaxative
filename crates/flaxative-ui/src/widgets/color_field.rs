//! The colour field of the role editor: the original's `ColorPickerField`
//! (`fork:fluxer_app/src/features/ui/components/form/ColorPickerField.{tsx,module.css}`, as
//! `GT/guild_roles_tab/RoleEditor.tsx` uses it).
//!
//! ```text
//! Role color                                   (label, when given)
//! +--------------------------------------+----+
//! | #4641D9                              | ✎  |  44 px; the swatch opens the picker
//! +--------------------------------------+----+
//! Type a color (hex, rgb(), hsl(), or name) or use the picker.
//! That doesn't look like a valid color. …       (after an invalid entry)
//! ```
//!
//! The text is committed on Enter and when the field loses the pointer's attention (a press
//! elsewhere), as the original commits on Enter and blur: [`parse`] reads hex (`#rgb`,
//! `#rgba`, `#rrggbb`, `#rrggbbaa`), `rgb()`/`rgba()`, `hsl()`/`hsla()` and the CSS colour
//! names; an alpha channel is dropped. An entry that is not a colour keeps the value, puts
//! its hex back in the field and shows the error ([`commit`]). The value 0 is "no colour":
//! the swatch then shows `--text-chat`.
//!
//! The swatch opens the original's `ColorPickerPopover`
//! (`fork:…/features/app/components/floating/ColorPickerPopover.{tsx,module.css}`): a
//! saturation/brightness area, a hue slider and "Reset" (to 0), 8 px under the field. The
//! original has no preset swatches; neither has this one.

use flaxative_i18n::{msg, t};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, renderer};
use iced::widget::{
    button, column, container, pin, row, space, stack, svg, text, text_input as iced_input,
};
use iced::{
    Background, Border, Center, Color, Element as IcedElement, Event, Fill, Length, Pixels,
    Rectangle, Size, border, gradient, mouse,
};

use crate::Element;
use crate::screens::login::centred;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_MONO, FONT_SANS_MEDIUM};
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::theme::palette::mix;
use crate::widgets::stateful::Stateful;

/// `TYPE_A_COLOR_HEX_RGB_HSL_OR_NAME_DESCRIPTOR`, the default description.
pub const DESCRIPTION: &str = msg!("Type a color (hex, rgb(), hsl(), or name) or use the picker.");
/// The error under an invalid entry.
pub const INVALID: &str =
    msg!("That doesn't look like a valid color. Try hex, rgb(), hsl(), or a CSS color name.");
/// The input's placeholder.
pub const PLACEHOLDER: &str = msg!("#000000, rgb(...), red");
/// The picker's reset button.
pub const RESET: &str = msg!("Reset");
/// `ROLE_COLOR_DESCRIPTOR`, the role editor's label.
pub const ROLE_COLOR: &str = msg!("Role color");
/// `maxLength={64}`.
pub const MAX_LENGTH: usize = 64;

/// `.inputWrapper { height: 2.75rem }`.
pub const HEIGHT: f32 = 44.0;
/// `.swatchButton { width: 3rem }`.
pub const SWATCH_WIDTH: f32 = 48.0;
/// `<EyedropperIcon size={18}>`.
const SWATCH_ICON: f32 = 18.0;
/// `.inputWrapper { border-radius: 0.5rem }`.
const RADIUS: f32 = 8.0;
/// `.label`, `.input { font-size: 0.875rem; line-height: 1.25rem }`.
const TEXT_SIZE: f32 = 14.0;
const LINE_HEIGHT: f32 = 20.0;
/// `.description`, `.errorText { font-size: 0.75rem; line-height: 1rem }`.
const SMALL_SIZE: f32 = 12.0;
const SMALL_LINE_HEIGHT: f32 = 16.0;
/// `.fieldset { gap: 0.25rem }`.
const LABEL_GAP: f32 = 4.0;
/// `.inputContainer { gap: 0.375rem }`.
const INPUT_GAP: f32 = 6.0;

/// `.container { width: 16.25rem; padding: 1rem }` of the picker.
pub const PICKER_WIDTH: f32 = 260.0;
const PICKER_PADDING: f32 = 16.0;
/// `.pickerWrapper { gap: 0.75rem; padding: 0.25rem }`.
const PICKER_GAP: f32 = 12.0;
const PICKER_INNER_PADDING: f32 = 4.0;
/// `.colorArea { height: 10rem }`.
const AREA_HEIGHT: f32 = 160.0;
/// `.sliderTrack { height: 1rem; border-radius: 0.25rem }`.
const TRACK_HEIGHT: f32 = 16.0;
const TRACK_RADIUS: f32 = 4.0;
/// `.colorThumb { width: 1.125rem; border: 0.125rem solid white }`.
const THUMB: f32 = 18.0;
/// `.pickerContainerWithMargin { margin-bottom: 0.5rem }`, `.resetButton { margin-top: 0.5rem;
/// min-height: 1.5rem }`.
const RESET_GAP: f32 = 8.0;
const RESET_HEIGHT: f32 = 24.0;
/// The original's default picker colour: "Reset" is disabled on it (`hasCustomColor`).
const PICKER_DEFAULT: u32 = 0x46_41D9;

/// `numberToHex`: `#RRGGBB`, upper case.
#[must_use]
pub fn hex(value: u32) -> String {
    format!("#{:06X}", value & 0xFF_FFFF)
}

/// What committing the field's text does ([`commit`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    /// The new value, when the text is a colour other than the current one.
    pub changed: Option<u32>,
    /// What the field shows afterwards: the colour's hex, or the kept value's.
    pub text: String,
    /// The text was not a colour: the error shows.
    pub error: bool,
}

/// `commitFromText`: the field's `draft` committed over the value `current`.
#[must_use]
pub fn commit(draft: &str, current: u32) -> Commit {
    match parse(draft) {
        None => Commit {
            changed: None,
            text: hex(current),
            error: true,
        },
        Some(value) => Commit {
            changed: (value != current).then_some(value),
            text: hex(value),
            error: false,
        },
    }
}

/// `parseColor`: the colour `input` names, as `0xRRGGBB`, or `None` when it is not one.
///
/// Hex as the original reads it (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`); anything else as a
/// canvas `fillStyle` would take it: `rgb()`/`rgba()` with numbers or percentages, comma or
/// space separated; `hsl()`/`hsla()` with a hue in degrees (or `deg`, `rad`, `grad`, `turn`);
/// a CSS colour name. Alpha is dropped; channels are clamped and rounded.
#[must_use]
pub fn parse(input: &str) -> Option<u32> {
    let raw = input.trim();
    if let Some(digits) = raw.strip_prefix('#') {
        return parse_hex(digits);
    }
    let lower = raw.to_ascii_lowercase();
    if let Some(args) = function_args(&lower, &["rgba", "rgb"]) {
        return parse_rgb(args);
    }
    if let Some(args) = function_args(&lower, &["hsla", "hsl"]) {
        return parse_hsl(args);
    }
    named(&lower)
}

/// `#` then 3, 4, 6 or 8 hex digits (`expandShortHex`, then the alpha cut off).
fn parse_hex(digits: &str) -> Option<u32> {
    if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let expanded: String = match digits.len() {
        3 | 4 => digits.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => digits.to_owned(),
        _ => return None,
    };
    u32::from_str_radix(&expanded[..6], 16).ok()
}

/// The arguments of `name(args)` for the first of `names` that `input` calls.
fn function_args<'s>(input: &'s str, names: &[&str]) -> Option<&'s str> {
    names.iter().find_map(|name| {
        input
            .strip_prefix(name)
            .map(str::trim_start)
            .and_then(|rest| rest.strip_prefix('('))
            .and_then(|rest| rest.strip_suffix(')'))
    })
}

/// The colour channels of a CSS function: three values, then an optional alpha after a
/// comma or a slash.
fn components(args: &str) -> Option<[&str; 3]> {
    let (main, alpha) = match args.split_once('/') {
        Some((main, alpha)) => (main, Some(alpha.trim())),
        None => (args, None),
    };
    let parts: Vec<&str> = if main.contains(',') {
        main.split(',').map(str::trim).collect()
    } else {
        main.split_whitespace().collect()
    };
    let (channels, comma_alpha) = match parts.as_slice() {
        [a, b, c] => ([*a, *b, *c], None),
        [a, b, c, d] if alpha.is_none() => ([*a, *b, *c], Some(*d)),
        _ => return None,
    };
    if let Some(alpha) = alpha.or(comma_alpha) {
        alpha_value(alpha)?;
    }
    Some(channels)
}

fn alpha_value(alpha: &str) -> Option<f32> {
    match alpha.strip_suffix('%') {
        Some(percent) => percent.trim().parse::<f32>().ok().map(|p| p / 100.0),
        None => alpha.parse::<f32>().ok(),
    }
    .filter(|value| value.is_finite())
}

/// A number, or a percentage of `full`.
fn number_or_percent(value: &str, full: f32) -> Option<f32> {
    let parsed = match value.strip_suffix('%') {
        Some(percent) => percent.parse::<f32>().ok().map(|p| p * full / 100.0),
        None => value.parse::<f32>().ok(),
    }?;
    parsed.is_finite().then_some(parsed)
}

fn byte(value: f32) -> u32 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=255 first"
    )]
    let byte = value.round().clamp(0.0, 255.0) as u32;
    byte
}

fn rgb_value(r: f32, g: f32, b: f32) -> u32 {
    (byte(r) << 16) | (byte(g) << 8) | byte(b)
}

fn parse_rgb(args: &str) -> Option<u32> {
    let [r, g, b] = components(args)?;
    Some(rgb_value(
        number_or_percent(r, 255.0)?,
        number_or_percent(g, 255.0)?,
        number_or_percent(b, 255.0)?,
    ))
}

/// A hue in degrees: a number, or with a `deg`, `rad`, `grad` or `turn` unit.
fn hue(value: &str) -> Option<f32> {
    let units: [(&str, f32); 4] = [
        ("deg", 1.0),
        ("grad", 0.9),
        ("rad", 180.0 / std::f32::consts::PI),
        ("turn", 360.0),
    ];
    let degrees = units
        .iter()
        .find_map(|(unit, scale)| {
            value
                .strip_suffix(unit)
                .map(|number| number.trim().parse::<f32>().ok().map(|n| n * scale))
        })
        .unwrap_or_else(|| value.parse::<f32>().ok())?;
    degrees.is_finite().then_some(degrees)
}

fn parse_hsl(args: &str) -> Option<u32> {
    let [h, s, l] = components(args)?;
    let h = hue(h)?;
    let s = (number_or_percent(s, 100.0)? / 100.0).clamp(0.0, 1.0);
    let l = (number_or_percent(l, 100.0)? / 100.0).clamp(0.0, 1.0);
    let [r, g, b] = hsl_to_rgb(h, s, l);
    Some(rgb_value(r * 255.0, g * 255.0, b * 255.0))
}

/// CSS `hsl()` to RGB in 0..=1 (CSS Color 4, "Converting HSL colors to sRGB").
fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    let h = h.rem_euclid(360.0);
    let f = |n: f32| {
        let k = (n + h / 30.0) % 12.0;
        let a = s * l.min(1.0 - l);
        l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    [f(0.0), f(8.0), f(4.0)]
}

/// A colour in HSB (`hsb` of `react-aria`'s `ColorArea`): hue in degrees, saturation and
/// brightness in 0..=1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsb {
    pub hue: f32,
    pub saturation: f32,
    pub brightness: f32,
}

impl Hsb {
    /// The HSB of `0xRRGGBB`, keeping `hue` when the colour has none (grey).
    #[must_use]
    pub fn of(value: u32, hue: f32) -> Self {
        let channel = |shift: u32| {
            #[expect(clippy::cast_precision_loss, reason = "a byte")]
            let channel = ((value >> shift) & 0xFF) as f32 / 255.0;
            channel
        };
        let (r, g, b) = (channel(16), channel(8), channel(0));
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let delta = max - min;
        let hue = if delta <= f32::EPSILON {
            hue
        } else if (max - r).abs() <= f32::EPSILON {
            60.0 * ((g - b) / delta).rem_euclid(6.0)
        } else if (max - g).abs() <= f32::EPSILON {
            60.0 * ((b - r) / delta + 2.0)
        } else {
            60.0 * ((r - g) / delta + 4.0)
        };
        Self {
            hue,
            saturation: if max <= f32::EPSILON {
                0.0
            } else {
                delta / max
            },
            brightness: max,
        }
    }

    /// The colour as `0xRRGGBB`.
    #[must_use]
    pub fn value(self) -> u32 {
        let [r, g, b] = hsb_to_rgb(self.hue, self.saturation, self.brightness);
        rgb_value(r * 255.0, g * 255.0, b * 255.0)
    }
}

fn hsb_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h = h.rem_euclid(360.0);
    let f = |n: f32| {
        let k = (n + h / 60.0) % 6.0;
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    [f(5.0), f(3.0), f(1.0)]
}

fn color_of(value: u32) -> Color {
    palette::server_color(value)
}

/// `bestIconColorFor`: white or black, whichever contrasts more with `value`.
fn icon_on(value: u32) -> Color {
    let linear = |shift: u32| {
        #[expect(clippy::cast_precision_loss, reason = "a byte")]
        let channel = ((value >> shift) & 0xFF) as f32 / 255.0;
        if channel <= 0.040_45 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0);
    let with_white = 1.05 / (luminance + 0.05);
    let with_black = (luminance + 0.05) / 0.05;
    if with_white >= with_black {
        Color::WHITE
    } else {
        Color::BLACK
    }
}

/// What the field keeps between frames.
#[derive(Clone, Debug)]
struct State {
    /// The value the field was last given (or committed).
    value: u32,
    /// The text in the field.
    draft: String,
    /// The last commit was not a colour.
    error: bool,
    /// The picker is open.
    open: bool,
    /// The picker's colour, so that its hue survives a grey.
    hsb: Hsb,
}

#[derive(Clone, Debug)]
enum Inner {
    Input(String),
    Commit,
    Toggle,
    Pick(Hsb),
    Reset,
    Dismiss,
}

/// The colour field showing `value` (`0xRRGGBB`, 0 = no colour); a committed colour, a
/// colour picked or "Reset" sends `on_change` with it. Build on it with [`ColorField::label`],
/// [`ColorField::description`] and [`ColorField::disabled`].
pub fn view<'a, M: 'a>(value: u32, on_change: impl Fn(u32) -> M + 'a) -> ColorField<'a, M> {
    ColorField {
        value,
        on_change: Box::new(on_change),
        label: None,
        description: t(DESCRIPTION).to_owned(),
        disabled: false,
        reset: None,
    }
}

/// A colour field; see [`view`].
pub struct ColorField<'a, M> {
    value: u32,
    on_change: Box<dyn Fn(u32) -> M + 'a>,
    label: Option<String>,
    description: String,
    disabled: bool,
    /// What "Reset" goes back to and sends, instead of 0 through `on_change`.
    reset: Option<(u32, Box<dyn Fn() -> M + 'a>)>,
}

/// What "Reset" does: the value it shows, the message it sends.
type ResetTo<'r, M> = Option<&'r (u32, Box<dyn Fn() -> M + 'r>)>;

impl<'a, M: 'a> ColorField<'a, M> {
    /// The label above the field (`.label`).
    #[must_use]
    pub fn label(mut self, label: &str) -> Self {
        self.label = Some(label.to_owned());
        self
    }

    /// The line under the field, instead of [`DESCRIPTION`].
    #[must_use]
    pub fn description(mut self, description: &str) -> Self {
        description.clone_into(&mut self.description);
        self
    }

    /// A disabled field (a locked role): half opacity, nothing can be typed or picked.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// "Reset" goes back to `value` and sends `message`, rather than sending 0 through
    /// `on_change`: a field whose default is a colour and whose reset is "no value" (the
    /// profile's accent colour, `AccentColorPicker.tsx`: `onReset={() => onChange(null)}`),
    /// so that a picked black stays a colour.
    #[must_use]
    pub fn reset_to(mut self, value: u32, message: M) -> Self
    where
        M: Clone,
    {
        self.reset = Some((value, Box::new(move || message.clone())));
        self
    }
}

impl<'a, M: 'a> From<ColorField<'a, M>> for Element<'a, M> {
    fn from(field: ColorField<'a, M>) -> Self {
        let ColorField {
            value,
            on_change,
            label,
            description,
            disabled,
            reset,
        } = field;
        Stateful::owned(
            move || State {
                value,
                draft: hex(value),
                error: false,
                open: false,
                hsb: Hsb::of(value, 0.0),
            },
            move |state: &State| field_view(state, label.as_deref(), &description, disabled),
            move |state: &mut State, message: Inner| {
                update(state, message, &on_change, reset.as_ref())
            },
        )
        .sync(move |state: &mut State| {
            // `useEffect` on the value while the picker is closed: the field shows it.
            if state.value != value {
                state.value = value;
                state.hsb = Hsb::of(value, state.hsb.hue);
                if !state.open {
                    state.draft = hex(value);
                    state.error = false;
                }
            }
        })
        .overlay(move |state: &State, _anchor| {
            (state.open && !disabled)
                .then(|| picker(state.value, state.hsb, Inner::Pick, Inner::Reset))
        })
        .on_press_outside(Inner::Commit)
        .dismiss(Inner::Dismiss)
        .into()
    }
}

fn update<M>(
    state: &mut State,
    message: Inner,
    on_change: &dyn Fn(u32) -> M,
    reset: ResetTo<'_, M>,
) -> Option<M> {
    match message {
        Inner::Input(text) => {
            state.draft = text.chars().take(MAX_LENGTH).collect();
            state.error = false;
            None
        }
        Inner::Commit => {
            let commit = commit(&state.draft, state.value);
            if commit.text == state.draft && !commit.error && commit.changed.is_none() {
                return None;
            }
            state.draft = commit.text;
            state.error = commit.error;
            let value = commit.changed?;
            state.value = value;
            state.hsb = Hsb::of(value, state.hsb.hue);
            Some(on_change(value))
        }
        Inner::Toggle => {
            // The press on the swatch blurs the field first: its text is committed.
            let committed = update(state, Inner::Commit, on_change, reset);
            state.open = !state.open;
            committed
        }
        Inner::Pick(hsb) => {
            state.hsb = hsb;
            let value = hsb.value();
            state.draft = hex(value);
            state.error = false;
            if value == state.value {
                return None;
            }
            state.value = value;
            Some(on_change(value))
        }
        Inner::Reset => {
            state.open = false;
            state.error = false;
            let Some((value, message)) = reset else {
                state.draft = hex(0);
                state.value = 0;
                return Some(on_change(0));
            };
            state.draft = hex(*value);
            state.value = *value;
            state.hsb = Hsb::of(*value, state.hsb.hue);
            Some(message())
        }
        Inner::Dismiss => {
            state.open = false;
            None
        }
    }
}

fn field_view<'x>(
    state: &State,
    label: Option<&str>,
    description: &str,
    disabled: bool,
) -> Element<'x, Inner> {
    let error = state.error;
    let mut input = iced_input(t(PLACEHOLDER), &state.draft)
        .font(FONT_MONO)
        .size(TEXT_SIZE)
        .line_height(Pixels(LINE_HEIGHT))
        // `.input { padding: 0.625rem 1rem }` inside the 1 px border.
        .padding([11.0, 16.0])
        .width(Fill)
        .style(move |theme: &Theme, status| input_style(theme, status, error));
    if !disabled {
        input = input.on_input(Inner::Input).on_submit(Inner::Commit);
    }
    let value = state.value;
    let icon_color = if value == 0 {
        // `var(--text-chat)` in the dark theme: black.
        Color::BLACK
    } else {
        icon_on(value)
    };
    let mut swatch = button(
        container(
            svg(icons::svg(IconName::Eyedropper))
                .width(SWATCH_ICON)
                .height(SWATCH_ICON)
                .style(move |_theme: &Theme, _status| svg::Style {
                    color: Some(icon_color),
                }),
        )
        .center(Fill),
    )
    .width(SWATCH_WIDTH)
    .height(Fill)
    .padding(0)
    .style(move |theme: &Theme, status| {
        let fill = if value == 0 {
            theme.colors().text_chat
        } else {
            color_of(value)
        };
        let fill = if matches!(status, button::Status::Disabled) {
            Color { a: 0.5, ..fill }
        } else {
            fill
        };
        button::Style {
            background: Some(fill.into()),
            border: border::rounded(border::Radius {
                top_left: 0.0,
                bottom_left: 0.0,
                top_right: RADIUS - 1.0,
                bottom_right: RADIUS - 1.0,
            }),
            ..button::Style::default()
        }
    });
    if !disabled {
        swatch = swatch.on_press(Inner::Toggle);
    }
    let divider = container(space())
        .width(1)
        .height(Fill)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            ..container::Style::default()
        });
    let wrapper = container(row![input, divider, swatch].height(Fill).align_y(Center))
        .height(HEIGHT)
        .width(Fill)
        .padding(1)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                // `FormSurface.module.css` `.surface`: `--form-surface-background`.
                background: Some(palette::form_surface(theme).into()),
                border: border::rounded(RADIUS)
                    .width(1)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        });
    let mut below = column![
        wrapper,
        text(description.to_owned())
            .size(SMALL_SIZE)
            .line_height(Pixels(SMALL_LINE_HEIGHT))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    ]
    .spacing(INPUT_GAP);
    if error {
        below = below.push(
            text(t(INVALID))
                .size(SMALL_SIZE)
                .line_height(Pixels(SMALL_LINE_HEIGHT))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().status_danger),
                }),
        );
    }
    let mut field = column![].spacing(LABEL_GAP).width(Fill);
    if let Some(label) = label {
        field = field.push(
            text(label.to_owned())
                .size(TEXT_SIZE)
                .line_height(Pixels(LINE_HEIGHT))
                .font(FONT_SANS_MEDIUM),
        );
    }
    field.push(below).into()
}

/// `.input`: transparent inside the wrapper; `.inputError` in
/// `color-mix(--status-danger 70%, --text-primary)`; half opacity when disabled.
fn input_style(theme: &Theme, status: iced_input::Status, error: bool) -> iced_input::Style {
    let colors = theme.colors();
    let value = if error {
        mix(colors.status_danger, colors.text_primary, 30.0)
    } else {
        colors.text_primary
    };
    let disabled = matches!(status, iced_input::Status::Disabled);
    let fade = |color: Color| {
        if disabled {
            Color {
                a: color.a * 0.5,
                ..color
            }
        } else {
            color
        }
    };
    iced_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        icon: colors.text_tertiary,
        placeholder: fade(colors.text_primary_muted),
        value: fade(value),
        selection: colors.text_selection,
    }
}

/// The picker popover (`ColorPickerPopover`) for `value`, drawn from `hsb`: the
/// saturation/brightness area, the hue slider and "Reset". Moving either sends `on_pick`;
/// "Reset" sends `reset` (disabled on the original's default colour).
pub fn picker<'a, I: Clone + 'a>(
    value: u32,
    hsb: Hsb,
    on_pick: impl Fn(Hsb) -> I + 'a,
    reset: I,
) -> Element<'a, I> {
    let on_pick = std::rc::Rc::new(on_pick);
    let area_width = PICKER_WIDTH - 2.0 * (PICKER_PADDING + PICKER_INNER_PADDING) - 2.0;
    let hue_color = color_of(
        Hsb {
            hue: hsb.hue,
            saturation: 1.0,
            brightness: 1.0,
        }
        .value(),
    );
    let layer = |style: fn(&Theme) -> container::Style| {
        container(space()).width(Fill).height(Fill).style(style)
    };
    let thumb_fill = color_of(value);
    let area_thumb = pin(thumb(thumb_fill))
        .x(hsb.saturation * area_width - THUMB / 2.0)
        .y((1.0 - hsb.brightness) * AREA_HEIGHT - THUMB / 2.0);
    let area = stack![
        container(space())
            .width(Fill)
            .height(Fill)
            .style(move |_theme: &Theme| container::Style {
                background: Some(hue_color.into()),
                border: border::rounded(TRACK_RADIUS),
                ..container::Style::default()
            }),
        layer(|_theme| container::Style {
            background: Some(
                gradient::Linear::new(std::f32::consts::FRAC_PI_2)
                    .add_stop(0.0, Color::WHITE)
                    .add_stop(1.0, Color::TRANSPARENT)
                    .into(),
            ),
            border: border::rounded(TRACK_RADIUS),
            ..container::Style::default()
        }),
        layer(|_theme| container::Style {
            background: Some(
                gradient::Linear::new(std::f32::consts::PI)
                    .add_stop(0.0, Color::TRANSPARENT)
                    .add_stop(1.0, Color::BLACK)
                    .into(),
            ),
            border: border::rounded(TRACK_RADIUS),
            ..container::Style::default()
        }),
        area_thumb,
    ]
    .width(area_width)
    .height(AREA_HEIGHT);
    let area = {
        let on_pick = on_pick.clone();
        Pad::new(area, move |x, y| {
            on_pick(Hsb {
                hue: hsb.hue,
                saturation: x,
                brightness: 1.0 - y,
            })
        })
    };
    let hue_stops = [
        (0.0, 0xFF_0000),
        (1.0 / 6.0, 0xFF_FF00),
        (2.0 / 6.0, 0x00_FF00),
        (3.0 / 6.0, 0x00_FFFF),
        (4.0 / 6.0, 0x00_00FF),
        (5.0 / 6.0, 0xFF_00FF),
        (1.0, 0xFF_0000),
    ];
    let track = container(space())
        .width(Fill)
        .height(Fill)
        .style(move |_theme: &Theme| {
            let gradient = hue_stops.iter().fold(
                gradient::Linear::new(std::f32::consts::FRAC_PI_2),
                |gradient, (offset, value)| gradient.add_stop(*offset, color_of(*value)),
            );
            container::Style {
                background: Some(gradient.into()),
                border: border::rounded(TRACK_RADIUS),
                ..container::Style::default()
            }
        });
    let hue_thumb = pin(thumb(hue_color))
        .x(hsb.hue.rem_euclid(360.0) / 360.0 * area_width - THUMB / 2.0)
        .y((TRACK_HEIGHT - THUMB) / 2.0);
    let hue_slider = Pad::new(
        stack![track, hue_thumb]
            .width(area_width)
            .height(TRACK_HEIGHT),
        move |x, _y| {
            on_pick(Hsb {
                hue: x * 360.0,
                ..hsb
            })
        },
    );
    let mut reset_button = button(centred(text(t(RESET)).size(TEXT_SIZE).line_height(1.5)))
        .width(Fill)
        .height(RESET_HEIGHT)
        .padding(0)
        .style(|theme: &Theme, status| button::Style {
            background: None,
            text_color: if matches!(status, button::Status::Disabled) {
                Color {
                    a: 0.6,
                    ..theme.colors().text_primary
                }
            } else {
                theme.colors().text_primary
            },
            ..button::Style::default()
        });
    let custom = value != PICKER_DEFAULT;
    if custom {
        reset_button = reset_button.on_press(reset);
    }
    let pickers = container(
        column![IcedElement::from(area), IcedElement::from(hue_slider)].spacing(PICKER_GAP),
    )
    .padding(PICKER_INNER_PADDING);
    container(
        column![pickers, reset_button].spacing(RESET_GAP + if custom { RESET_GAP } else { 0.0 }),
    )
    .width(PICKER_WIDTH)
    .padding(PICKER_PADDING)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_primary.into()),
            border: border::rounded(RADIUS)
                .width(1)
                .color(colors.background_header_secondary),
            ..container::Style::default()
        }
    })
    .into()
}

/// `.colorThumb`: an 18 px circle in `fill`, a 2 px white ring, a faint dark outline.
fn thumb<'a, I: 'a>(fill: Color) -> Element<'a, I> {
    container(
        container(space())
            .width(Fill)
            .height(Fill)
            .style(move |_theme: &Theme| container::Style {
                background: Some(fill.into()),
                border: border::rounded(THUMB).width(2).color(Color::WHITE),
                ..container::Style::default()
            }),
    )
    .width(THUMB)
    .height(THUMB)
    .padding(0)
    .style(|_theme: &Theme| container::Style {
        border: border::rounded(THUMB).width(1).color(palette::shadow(0.3)),
        ..container::Style::default()
    })
    .into()
}

/// A surface the pointer drags over (the colour area, the hue track): a press inside and
/// every move until the release send `on_pick` with the pointer's position in 0..=1 of the
/// surface's width and height.
struct Pad<'a, I> {
    content: Element<'a, I>,
    on_pick: Box<dyn Fn(f32, f32) -> I + 'a>,
}

impl<'a, I> Pad<'a, I> {
    fn new(content: impl Into<Element<'a, I>>, on_pick: impl Fn(f32, f32) -> I + 'a) -> Self {
        Self {
            content: content.into(),
            on_pick: Box::new(on_pick),
        }
    }

    fn pick(&self, bounds: Rectangle, at: iced::Point) -> I {
        let unit = |value: f32, start: f32, length: f32| {
            if length <= 0.0 {
                0.0
            } else {
                ((value - start) / length).clamp(0.0, 1.0)
            }
        };
        (self.on_pick)(
            unit(at.x, bounds.x, bounds.width),
            unit(at.y, bounds.y, bounds.height),
        )
    }
}

#[derive(Default)]
struct Dragging(bool);

impl<I> Widget<I, Theme, iced::Renderer> for Pad<'_, I> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Dragging>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Dragging::default())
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
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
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
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, I>,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let dragging = tree.state.downcast_mut::<Dragging>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(at) = cursor.position_over(bounds) {
                    dragging.0 = true;
                    shell.publish(self.pick(bounds, at));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if dragging.0 => {
                shell.publish(self.pick(bounds, *position));
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if dragging.0 => {
                dragging.0 = false;
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Crosshair
        } else {
            mouse::Interaction::None
        }
    }
}

impl<'a, I: 'a> From<Pad<'a, I>> for Element<'a, I> {
    fn from(pad: Pad<'a, I>) -> Self {
        Element::new(pad)
    }
}

/// The CSS colour names (CSS Color 4 §6.1), lower case, as `0xRRGGBB`; `transparent` is
/// black with no alpha, so 0.
fn named(name: &str) -> Option<u32> {
    NAMED
        .binary_search_by(|(candidate, _)| candidate.cmp(&name))
        .ok()
        .map(|index| NAMED[index].1)
}

/// Sorted by name for [`named`].
const NAMED: &[(&str, u32)] = &[
    ("aliceblue", 0xF0F8FF),
    ("antiquewhite", 0xFAEBD7),
    ("aqua", 0x00FFFF),
    ("aquamarine", 0x7FFFD4),
    ("azure", 0xF0FFFF),
    ("beige", 0xF5F5DC),
    ("bisque", 0xFFE4C4),
    ("black", 0x000000),
    ("blanchedalmond", 0xFFEBCD),
    ("blue", 0x0000FF),
    ("blueviolet", 0x8A2BE2),
    ("brown", 0xA52A2A),
    ("burlywood", 0xDEB887),
    ("cadetblue", 0x5F9EA0),
    ("chartreuse", 0x7FFF00),
    ("chocolate", 0xD2691E),
    ("coral", 0xFF7F50),
    ("cornflowerblue", 0x6495ED),
    ("cornsilk", 0xFFF8DC),
    ("crimson", 0xDC143C),
    ("cyan", 0x00FFFF),
    ("darkblue", 0x00008B),
    ("darkcyan", 0x008B8B),
    ("darkgoldenrod", 0xB8860B),
    ("darkgray", 0xA9A9A9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xA9A9A9),
    ("darkkhaki", 0xBDB76B),
    ("darkmagenta", 0x8B008B),
    ("darkolivegreen", 0x556B2F),
    ("darkorange", 0xFF8C00),
    ("darkorchid", 0x9932CC),
    ("darkred", 0x8B0000),
    ("darksalmon", 0xE9967A),
    ("darkseagreen", 0x8FBC8F),
    ("darkslateblue", 0x483D8B),
    ("darkslategray", 0x2F4F4F),
    ("darkslategrey", 0x2F4F4F),
    ("darkturquoise", 0x00CED1),
    ("darkviolet", 0x9400D3),
    ("deeppink", 0xFF1493),
    ("deepskyblue", 0x00BFFF),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1E90FF),
    ("firebrick", 0xB22222),
    ("floralwhite", 0xFFFAF0),
    ("forestgreen", 0x228B22),
    ("fuchsia", 0xFF00FF),
    ("gainsboro", 0xDCDCDC),
    ("ghostwhite", 0xF8F8FF),
    ("gold", 0xFFD700),
    ("goldenrod", 0xDAA520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xADFF2F),
    ("grey", 0x808080),
    ("honeydew", 0xF0FFF0),
    ("hotpink", 0xFF69B4),
    ("indianred", 0xCD5C5C),
    ("indigo", 0x4B0082),
    ("ivory", 0xFFFFF0),
    ("khaki", 0xF0E68C),
    ("lavender", 0xE6E6FA),
    ("lavenderblush", 0xFFF0F5),
    ("lawngreen", 0x7CFC00),
    ("lemonchiffon", 0xFFFACD),
    ("lightblue", 0xADD8E6),
    ("lightcoral", 0xF08080),
    ("lightcyan", 0xE0FFFF),
    ("lightgoldenrodyellow", 0xFAFAD2),
    ("lightgray", 0xD3D3D3),
    ("lightgreen", 0x90EE90),
    ("lightgrey", 0xD3D3D3),
    ("lightpink", 0xFFB6C1),
    ("lightsalmon", 0xFFA07A),
    ("lightseagreen", 0x20B2AA),
    ("lightskyblue", 0x87CEFA),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xB0C4DE),
    ("lightyellow", 0xFFFFE0),
    ("lime", 0x00FF00),
    ("limegreen", 0x32CD32),
    ("linen", 0xFAF0E6),
    ("magenta", 0xFF00FF),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66CDAA),
    ("mediumblue", 0x0000CD),
    ("mediumorchid", 0xBA55D3),
    ("mediumpurple", 0x9370DB),
    ("mediumseagreen", 0x3CB371),
    ("mediumslateblue", 0x7B68EE),
    ("mediumspringgreen", 0x00FA9A),
    ("mediumturquoise", 0x48D1CC),
    ("mediumvioletred", 0xC71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xF5FFFA),
    ("mistyrose", 0xFFE4E1),
    ("moccasin", 0xFFE4B5),
    ("navajowhite", 0xFFDEAD),
    ("navy", 0x000080),
    ("oldlace", 0xFDF5E6),
    ("olive", 0x808000),
    ("olivedrab", 0x6B8E23),
    ("orange", 0xFFA500),
    ("orangered", 0xFF4500),
    ("orchid", 0xDA70D6),
    ("palegoldenrod", 0xEEE8AA),
    ("palegreen", 0x98FB98),
    ("paleturquoise", 0xAFEEEE),
    ("palevioletred", 0xDB7093),
    ("papayawhip", 0xFFEFD5),
    ("peachpuff", 0xFFDAB9),
    ("peru", 0xCD853F),
    ("pink", 0xFFC0CB),
    ("plum", 0xDDA0DD),
    ("powderblue", 0xB0E0E6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xFF0000),
    ("rosybrown", 0xBC8F8F),
    ("royalblue", 0x4169E1),
    ("saddlebrown", 0x8B4513),
    ("salmon", 0xFA8072),
    ("sandybrown", 0xF4A460),
    ("seagreen", 0x2E8B57),
    ("seashell", 0xFFF5EE),
    ("sienna", 0xA0522D),
    ("silver", 0xC0C0C0),
    ("skyblue", 0x87CEEB),
    ("slateblue", 0x6A5ACD),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xFFFAFA),
    ("springgreen", 0x00FF7F),
    ("steelblue", 0x4682B4),
    ("tan", 0xD2B48C),
    ("teal", 0x008080),
    ("thistle", 0xD8BFD8),
    ("tomato", 0xFF6347),
    ("transparent", 0x000000),
    ("turquoise", 0x40E0D0),
    ("violet", 0xEE82EE),
    ("wheat", 0xF5DEB3),
    ("white", 0xFFFFFF),
    ("whitesmoke", 0xF5F5F5),
    ("yellow", 0xFFFF00),
    ("yellowgreen", 0x9ACD32),
];

#[cfg(test)]
mod tests {
    use super::{Hsb, NAMED, hsl_to_rgb};

    /// "Reset" sends 0 through `on_change`, or, with [`super::ColorField::reset_to`], shows
    /// its value and sends its message (Profile plan, Task 9: the accent colour's default).
    #[test]
    fn reset_goes_to_zero_or_to_the_given_default() {
        use super::{Inner, State, hex, update};
        let state = || State {
            value: 0x0000_1122,
            draft: hex(0x0000_1122),
            error: false,
            open: true,
            hsb: Hsb::of(0x0000_1122, 0.0),
        };
        let on_change = |value: u32| Some(value);
        let mut plain = state();
        assert_eq!(
            update(&mut plain, Inner::Reset, &on_change, None),
            Some(Some(0))
        );
        assert_eq!((plain.value, plain.open), (0, false));
        let reset: (u32, Box<dyn Fn() -> Option<u32>>) = (0x0046_41D9, Box::new(|| None));
        let mut with_default = state();
        assert_eq!(
            update(&mut with_default, Inner::Reset, &on_change, Some(&reset)),
            Some(None)
        );
        assert_eq!(with_default.value, 0x0046_41D9);
        assert_eq!(with_default.draft, hex(0x0046_41D9));
    }

    #[test]
    fn names_are_sorted_for_the_search() {
        assert!(NAMED.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert_eq!(NAMED.len(), 149);
    }

    #[test]
    fn hsb_round_trips() {
        for value in [0xFF_0000, 0x46_41D9, 0x12_3456, 0xFF_FFFF, 0, 0x80_8080] {
            assert_eq!(Hsb::of(value, 0.0).value(), value, "{value:06X}");
        }
        // A grey keeps the hue it is given.
        assert!((Hsb::of(0x80_8080, 200.0).hue - 200.0).abs() < f32::EPSILON);
    }

    #[test]
    fn hsl_primaries() {
        let [r, g, b] = hsl_to_rgb(120.0, 1.0, 0.5);
        assert!((r, g, b) == (0.0, 1.0, 0.0), "{r} {g} {b}");
    }
}
