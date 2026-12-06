//! `cargo xtask gen-theme --fork <path>`: turn the Electron app's CSS variables into
//! `crates/flaxative-ui/src/theme/tokens.rs`, so the native client never hand-picks a colour or a
//! dimension (Foundation spec §5.3).
//!
//! Inputs, all under `<fork>/fluxer_app/src`:
//!
//! - `features/theme/styles/generated/color-system.css`: the `:root, .theme-dark` block. Every
//!   variable whose value resolves to a colour becomes a field of `Colors`. `hsl()`/`hsla()`
//!   with `calc(N% * var(--saturation-factor))` are evaluated with the factor from
//!   `globals.css` (1), `var(--x, fallback)` uses the fallback when `--x` is not defined (the
//!   `--instance-*` overrides never are), and `color-mix()` is computed. That is `DARK`. The
//!   `.theme-light`, `.theme-coal` and `.theme-dark_legacy` blocks after it are layered over
//!   it name by name (the theme class sits on the element `:root` is, so the root's `var()`s
//!   see the overrides) and give `LIGHT`, `COAL` and `DARK_LEGACY`, with the same fields.
//!   Each colour is also resolved without the factor (it is flagged when that fails) and at
//!   factor 0, for `Tokens::with_saturation`.
//! - `app/globals.css`: the top-level `:root` blocks, for `--radius-*`, `--spacing-*`,
//!   `--layout-*` and the guild rail sizes.
//! - `features/theme/styles/generated/message-layout.css`: the `:root` block, for the message
//!   avatar, gutter and line height.
//!
//! Lengths are converted to logical pixels (1rem = 16px, the web app's root font size).

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail, ensure};

const COLOR_SYSTEM_CSS: &str = "fluxer_app/src/features/theme/styles/generated/color-system.css";
const MESSAGE_LAYOUT_CSS: &str =
    "fluxer_app/src/features/theme/styles/generated/message-layout.css";
const GLOBALS_CSS: &str = "fluxer_app/src/app/globals.css";
/// Where the generated file lives, relative to the workspace root.
const DEFAULT_OUT: &str = "crates/flaxative-ui/src/theme/tokens.rs";

/// The web app's root font size: `html { font-size: 100% }`.
const PX_PER_REM: f64 = 16.0;
/// `var()` chains in the fork are at most a few links long; this only stops reference cycles.
const MAX_VAR_DEPTH: u8 = 16;

/// The fields of `Layout`, in order, with the CSS variable each one comes from.
const LAYOUT_FIELDS: [(&str, &str); 9] = [
    ("guild_list_width", "--layout-guild-list-width"),
    ("sidebar_width", "--layout-sidebar-width"),
    ("header_height", "--layout-header-height"),
    ("member_list_width", "--layout-member-list-width"),
    ("message_avatar", "--message-avatar-size"),
    ("message_gutter", "--message-gutter"),
    ("message_line_height", "--message-line-height"),
    ("guild_icon", "--guild-icon-size"),
    ("guild_item_box", "--guild-list-item-box-size"),
];

/// Generates the tokens from the fork checkout at `fork` and writes them to `out` (default:
/// `crates/flaxative-ui/src/theme/tokens.rs` under `workspace_root`).
pub fn run(workspace_root: &Path, fork: &Path, out: Option<&Path>) -> Result<()> {
    let colors_css = read(fork, COLOR_SYSTEM_CSS)?;
    let globals_css = read(fork, GLOBALS_CSS)?;
    let message_css = read(fork, MESSAGE_LAYOUT_CSS)?;
    let source = generate(&colors_css, &globals_css, &message_css)?;

    let out: PathBuf = match out {
        Some(path) => path.to_path_buf(),
        None => workspace_root.join(DEFAULT_OUT),
    };
    fs::write(&out, source).with_context(|| format!("write {}", out.display()))?;
    // The generator emits rustfmt-clean code; this is a safety net, so a missing rustfmt is fine.
    let _ = Command::new("rustfmt")
        .args(["--edition", "2024"])
        .arg(&out)
        .status();
    eprintln!("xtask gen-theme: wrote {}", out.display());
    Ok(())
}

fn read(fork: &Path, relative: &str) -> Result<String> {
    let path = fork.join(relative);
    fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))
}

/// The variable the accessibility saturation slider sets (`globals.css` defaults it to 1).
const SATURATION_FACTOR: &str = "--saturation-factor";

/// The themes after the dark one, in the order `GenerateColorSystem.ts` writes their blocks:
/// the Rust constant, the selector of the block of `color-system.css` that is layered over the
/// root, whether the `.theme-light` block of `globals.css` is layered over that, and the doc
/// comment of the constant.
const OVERRIDE_THEMES: [(&str, &str, bool, &str); 3] = [
    (
        "LIGHT",
        ".theme-light",
        true,
        "The light theme: `.theme-light`, then the `.theme-light` of `globals.css`, over the root.",
    ),
    (
        "COAL",
        ".theme-coal",
        false,
        "The coal theme: `.theme-coal` over `:root, .theme-dark`.",
    ),
    (
        "DARK_LEGACY",
        ".theme-dark_legacy",
        false,
        "The legacy dark theme: `.theme-dark_legacy` over `:root, .theme-dark`.",
    ),
];

/// One generated theme: its colours (one per field of `Colors`, in field order), whether each
/// one's source has the saturation factor, and each one at factor 0.
struct ThemeColors {
    ident: &'static str,
    doc: &'static str,
    colors: Vec<Resolved>,
    flags: Vec<bool>,
    desaturated: Vec<Resolved>,
}

/// Builds the source of `tokens.rs` from the three CSS documents.
fn generate(colors_css: &str, globals_css: &str, message_css: &str) -> Result<String> {
    let globals = declarations(globals_css, |selector| selector == ":root");
    let message = declarations(message_css, |selector| selector == ":root");
    let mut length_env: HashMap<&str, &str> = HashMap::new();
    for (name, value) in globals.iter().chain(&message) {
        length_env.insert(name, value);
    }
    let radii = prefixed_lengths(&globals, &length_env, "--radius-", 'r');
    let spacing = prefixed_lengths(&globals, &length_env, "--spacing-", 's');
    ensure!(
        !radii.is_empty(),
        "no `--radius-*` variables in globals.css"
    );
    ensure!(
        !spacing.is_empty(),
        "no `--spacing-*` variables in globals.css"
    );
    let mut layout = Vec::new();
    for (field, var) in LAYOUT_FIELDS {
        let value = length_env.get(var).ok_or_else(|| {
            anyhow!("`{var}` is not defined in globals.css or message-layout.css")
        })?;
        let px = resolve_length(value, &length_env, 0).ok_or_else(|| {
            anyhow!("`{var}: {value}` is not a length this generator understands")
        })?;
        layout.push((field, var, px));
    }

    let (colors, skipped, themes) = color_themes(colors_css, globals_css)?;
    Ok(render(
        &colors, &themes, &skipped, &radii, &spacing, &layout,
    ))
}

/// The dark theme's colour variables (with the names of the variables of its block that are
/// not colours) and every theme's colours, flags and colours at saturation 0.
type ColorThemes = (Vec<(String, Resolved)>, Vec<String>, Vec<ThemeColors>);

/// Resolves the colours of the four themes from `color-system.css` and `globals.css`.
fn color_themes(colors_css: &str, globals_css: &str) -> Result<ColorThemes> {
    let globals = declarations(globals_css, |selector| selector == ":root");
    let globals_light = declarations(globals_css, |selector| selector == ".theme-light");
    let dark = declarations(colors_css, |selector| {
        selector.split(',').any(|item| item.trim() == ".theme-dark")
    });
    ensure!(
        !dark.is_empty(),
        "no `:root, .theme-dark` block in color-system.css"
    );

    // Colours may reference variables from `globals.css` (`--saturation-factor`); the theme
    // block wins where both define a name.
    let mut color_env: HashMap<&str, &str> = HashMap::new();
    for (name, value) in globals.iter().chain(&dark) {
        color_env.insert(name, value);
    }
    let mut colors = Vec::new();
    let mut skipped = Vec::new();
    for (name, _) in &dark {
        if colors.iter().any(|(n, _)| n == name) || skipped.contains(name) {
            continue; // Redefined later in the block; the last value is already in `color_env`.
        }
        match resolve_color(color_env[name.as_str()], &color_env, 0) {
            Some(color) => colors.push((name.clone(), color)),
            None => skipped.push(name.clone()),
        }
    }
    ensure!(!colors.is_empty(), "no colour variables in the dark theme");

    let names: Vec<&str> = colors.iter().map(|(name, _)| name.as_str()).collect();
    let mut themes = vec![theme_colors(
        "DARK",
        "",
        &names,
        &color_env,
        ":root, .theme-dark",
    )?];
    for (ident, selector, with_globals_light, doc) in OVERRIDE_THEMES {
        let found = Cell::new(false);
        let block = declarations(colors_css, |s| {
            found.set(found.get() || s == selector);
            s == selector
        });
        ensure!(found.get(), "no `{selector}` block in color-system.css");
        // A theme class sits on the same element as `:root`, so its block overrides the root
        // name by name and every `var()` of the root resolves against the overridden values.
        let mut env = color_env.clone();
        let extra: &[(String, String)] = if with_globals_light {
            &globals_light
        } else {
            &[]
        };
        for (name, value) in block.iter().chain(extra) {
            env.insert(name, value);
        }
        themes.push(theme_colors(ident, doc, &names, &env, selector)?);
    }

    Ok((colors, skipped, themes))
}

/// Resolves every colour of `names` in `env` (a theme's layered variables), with the
/// saturation factor as `env` has it, without it, and at 0.
fn theme_colors(
    ident: &'static str,
    doc: &'static str,
    names: &[&str],
    env: &HashMap<&str, &str>,
    selector: &str,
) -> Result<ThemeColors> {
    let mut without_factor = env.clone();
    without_factor.remove(SATURATION_FACTOR);
    let mut at_zero = env.clone();
    at_zero.insert(SATURATION_FACTOR, "0");
    let mut theme = ThemeColors {
        ident,
        doc,
        colors: Vec::with_capacity(names.len()),
        flags: Vec::with_capacity(names.len()),
        desaturated: Vec::with_capacity(names.len()),
    };
    for name in names {
        let value = env[name];
        let color = resolve_color(value, env, 0).ok_or_else(|| {
            anyhow!("`{name}` is a colour in the dark theme but not with `{selector}`: `{value}`")
        })?;
        // The factor applies exactly when the colour cannot be resolved without it: its source
        // (directly, through `var()` or as a `color-mix()` operand) has
        // `calc(N% * var(--saturation-factor))`.
        let flagged = resolve_color(value, &without_factor, 0).is_none();
        let desaturated = if flagged {
            resolve_color(value, &at_zero, 0)
                .ok_or_else(|| anyhow!("`{name}` cannot be resolved at saturation 0"))?
        } else {
            color.clone()
        };
        theme.colors.push(color);
        theme.flags.push(flagged);
        theme.desaturated.push(desaturated);
    }
    Ok(theme)
}

// ---------------------------------------------------------------------------
// CSS reading
// ---------------------------------------------------------------------------

/// Custom-property declarations (`--name: value`) of every top-level rule whose selector
/// satisfies `matches`, in source order. Values have their whitespace collapsed. Nested rules
/// (`@media { … }`) are skipped.
fn declarations(css: &str, matches: impl Fn(&str) -> bool) -> Vec<(String, String)> {
    let css = strip_comments(css);
    let mut found = Vec::new();
    let mut rest = css.as_str();
    while let Some(open) = rest.find('{') {
        let selector = collapse_whitespace(&rest[..open]);
        let body_start = open + 1;
        let mut depth = 1usize;
        let mut end = rest.len();
        for (offset, ch) in rest[body_start..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = body_start + offset;
                        break;
                    }
                }
                _ => {}
            }
        }
        let body = &rest[body_start..end];
        if matches(&selector) && !body.contains('{') {
            for declaration in split_top_level(body, ';') {
                let Some((name, value)) = declaration.split_once(':') else {
                    continue;
                };
                let name = name.trim();
                if name.starts_with("--") {
                    found.push((name.to_owned(), collapse_whitespace(value)));
                }
            }
        }
        rest = rest.get(end + 1..).unwrap_or("");
    }
    found
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = match rest[start..].find("*/") {
            Some(end) => &rest[start + end + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Splits on `separator` outside parentheses; pieces are trimmed and empty ones dropped.
fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if c == separator && depth == 0 => {
                pieces.push(&text[start..index]);
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    pieces.push(&text[start..]);
    pieces
        .into_iter()
        .map(str::trim)
        .filter(|piece| !piece.is_empty())
        .collect()
}

/// `name(arguments)` covering the whole of `value`, as `(name, arguments)`.
fn function(value: &str) -> Option<(&str, &str)> {
    let value = value.trim();
    let open = value.find('(')?;
    let name = &value[..open];
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphabetic() || c == '-') {
        return None;
    }
    let mut depth = 0usize;
    for (index, ch) in value.char_indices().skip(open) {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return (index == value.len() - 1).then(|| (name, &value[open + 1..index]));
                }
            }
            _ => {}
        }
    }
    None
}

/// `var(--name)` or `var(--name, fallback)`: the variable's value when it is defined, else the
/// fallback.
fn var_target<'a>(arguments: &'a str, env: &HashMap<&str, &'a str>) -> Option<&'a str> {
    let (name, fallback) = match arguments.split_once(',') {
        Some((name, fallback)) => (name.trim(), Some(fallback.trim())),
        None => (arguments.trim(), None),
    };
    env.get(name).copied().or(fallback)
}

// ---------------------------------------------------------------------------
// Colours
// ---------------------------------------------------------------------------

/// A resolved colour: non-premultiplied sRGB components in `0..=1`, plus how to describe it in
/// the generated doc comment.
#[derive(Debug, Clone, PartialEq)]
struct Resolved {
    rgba: [f64; 4],
    /// The colour in CSS notation, e.g. `hsl(258, 10%, 5%)`.
    css: String,
}

impl Resolved {
    fn from_rgba(rgba: [f64; 4]) -> Self {
        let byte = |v: f64| (v * 255.0).round();
        let css = if rgba[3] >= 1.0 {
            format!(
                "rgb({}, {}, {})",
                byte(rgba[0]),
                byte(rgba[1]),
                byte(rgba[2])
            )
        } else {
            format!(
                "rgba({}, {}, {}, {})",
                byte(rgba[0]),
                byte(rgba[1]),
                byte(rgba[2]),
                number(rgba[3], 3)
            )
        };
        Self { rgba, css }
    }
}

/// Resolves a CSS value to a colour, or `None` when it is not one (a shadow, a border
/// shorthand, a length, a duration, …).
fn resolve_color(value: &str, env: &HashMap<&str, &str>, depth: u8) -> Option<Resolved> {
    if depth > MAX_VAR_DEPTH {
        return None;
    }
    let value = value.trim();
    if value == "transparent" {
        return Some(Resolved {
            rgba: [0.0; 4],
            css: "transparent".to_owned(),
        });
    }
    if let Some(hex) = value.strip_prefix('#') {
        return parse_hex(hex).map(Resolved::from_rgba);
    }
    let (name, arguments) = function(value)?;
    match name {
        "hsl" | "hsla" => parse_hsl(arguments, env),
        "rgb" | "rgba" => parse_rgb(arguments, env),
        "var" => resolve_color(var_target(arguments, env)?, env, depth + 1),
        "color-mix" => color_mix(arguments, env, depth),
        _ => None,
    }
}

fn parse_hex(hex: &str) -> Option<[f64; 4]> {
    if !hex.is_ascii() {
        return None;
    }
    let digits: Vec<u32> = hex.chars().map(|c| c.to_digit(16)).collect::<Option<_>>()?;
    let channels: Vec<f64> = match digits.len() {
        3 | 4 => digits.iter().map(|d| f64::from(d * 17) / 255.0).collect(),
        6 | 8 => digits
            .chunks(2)
            .map(|pair| f64::from(pair[0] * 16 + pair[1]) / 255.0)
            .collect(),
        _ => return None,
    };
    let alpha = channels.get(3).copied().unwrap_or(1.0);
    Some([channels[0], channels[1], channels[2], alpha])
}

/// `hsl(H, S, L)` / `hsla(H, S, L, A)` in the comma syntax the fork's generator emits.
fn parse_hsl(arguments: &str, env: &HashMap<&str, &str>) -> Option<Resolved> {
    let parts = split_top_level(arguments, ',');
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }
    let hue = scalar(parts[0].trim_end_matches("deg"), env)?;
    let saturation = percentage(parts[1], env)?.clamp(0.0, 100.0);
    let lightness = percentage(parts[2], env)?.clamp(0.0, 100.0);
    let alpha = match parts.get(3) {
        Some(alpha) => alpha_value(alpha, env)?,
        None => 1.0,
    };
    let [r, g, b] = hsl_to_rgb(hue, saturation / 100.0, lightness / 100.0);
    let css = if parts.len() == 4 {
        format!(
            "hsla({}, {}%, {}%, {})",
            number(hue, 2),
            number(saturation, 2),
            number(lightness, 2),
            number(alpha, 3)
        )
    } else {
        format!(
            "hsl({}, {}%, {}%)",
            number(hue, 2),
            number(saturation, 2),
            number(lightness, 2)
        )
    };
    Some(Resolved {
        rgba: [r, g, b, alpha],
        css,
    })
}

fn parse_rgb(arguments: &str, env: &HashMap<&str, &str>) -> Option<Resolved> {
    let parts = split_top_level(arguments, ',');
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }
    let channel = |part: &str| Some((scalar(part, env)? / 255.0).clamp(0.0, 1.0));
    let alpha = match parts.get(3) {
        Some(alpha) => alpha_value(alpha, env)?,
        None => 1.0,
    };
    Some(Resolved::from_rgba([
        channel(parts[0])?,
        channel(parts[1])?,
        channel(parts[2])?,
        alpha,
    ]))
}

/// CSS Color 4 §7.1, hue in degrees, saturation and lightness in `0..=1`.
fn hsl_to_rgb(hue: f64, saturation: f64, lightness: f64) -> [f64; 3] {
    let hue = hue.rem_euclid(360.0);
    let a = saturation * lightness.min(1.0 - lightness);
    let f = |n: f64| {
        let k = (n + hue / 30.0) % 12.0;
        lightness - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    [f(0.0), f(8.0), f(4.0)]
}

/// A unitless number: a literal, `var(--x)` holding one, or a `calc()` product of them.
fn scalar(value: &str, env: &HashMap<&str, &str>) -> Option<f64> {
    product(value, env, 0).and_then(|(number, is_percent)| (!is_percent).then_some(number))
}

/// A percentage, as its number (`10%` → 10): a literal or a `calc()` product with exactly one
/// percentage factor, e.g. `calc(10% * var(--saturation-factor))`.
fn percentage(value: &str, env: &HashMap<&str, &str>) -> Option<f64> {
    product(value, env, 0).and_then(|(number, is_percent)| is_percent.then_some(number))
}

/// An alpha value: a number in `0..=1` or a percentage.
fn alpha_value(value: &str, env: &HashMap<&str, &str>) -> Option<f64> {
    let (number, is_percent) = product(value, env, 0)?;
    let alpha = if is_percent { number / 100.0 } else { number };
    Some(alpha.clamp(0.0, 1.0))
}

/// Evaluates a number, a percentage, a `var()` of either, or a `calc()` multiplying them.
/// Returns the value and whether it is a percentage. Sums and divisions are not needed for
/// colours and are rejected.
fn product(value: &str, env: &HashMap<&str, &str>, depth: u8) -> Option<(f64, bool)> {
    if depth > MAX_VAR_DEPTH {
        return None;
    }
    let value = value.trim();
    if let Some((name, arguments)) = function(value) {
        return match name {
            "var" => product(var_target(arguments, env)?, env, depth + 1),
            "calc" => {
                let mut total = 1.0;
                let mut percents = 0;
                for factor in split_top_level(arguments, '*') {
                    let (number, is_percent) = product(factor, env, depth + 1)?;
                    total *= number;
                    percents += usize::from(is_percent);
                }
                (percents <= 1).then_some((total, percents == 1))
            }
            _ => None,
        };
    }
    match value.strip_suffix('%') {
        Some(number) => Some((number.trim().parse().ok()?, true)),
        None => Some((value.parse().ok()?, false)),
    }
}

/// A conversion between gamma-encoded sRGB and an interpolation colour space.
type SpaceFn = fn([f64; 3]) -> [f64; 3];

/// `color-mix(in <space>, <color> [<p>%], <color> [<p>%])` per CSS Color 5 §2, for the `srgb`
/// and `oklab` interpolation spaces the fork uses.
fn color_mix(arguments: &str, env: &HashMap<&str, &str>, depth: u8) -> Option<Resolved> {
    let parts = split_top_level(arguments, ',');
    let [space, first, second] = parts.as_slice() else {
        return None;
    };
    let space = space.strip_prefix("in ")?.trim();
    let (first, p1) = mix_item(first, env, depth)?;
    let (second, p2) = mix_item(second, env, depth)?;
    let (p1, p2) = match (p1, p2) {
        (None, None) => (50.0, 50.0),
        (Some(p1), None) => (p1, 100.0 - p1),
        (None, Some(p2)) => (100.0 - p2, p2),
        (Some(p1), Some(p2)) => (p1, p2),
    };
    let sum = p1 + p2;
    if !(0.0..=100.0).contains(&p1) || !(0.0..=100.0).contains(&p2) || sum <= 0.0 {
        return None;
    }
    // Percentages that do not add up to 100% are normalised; a sum below 100% also scales the
    // result's alpha.
    let alpha_scale = (sum / 100.0).min(1.0);
    let weight = p2 / sum;

    let (to_space, from_space): (SpaceFn, SpaceFn) = match space {
        "srgb" => (|rgb| rgb, |rgb| rgb),
        "oklab" => (srgb_to_oklab, oklab_to_srgb),
        _ => return None,
    };
    let (a, b) = (first.rgba, second.rgba);
    let (ca, cb) = (to_space([a[0], a[1], a[2]]), to_space([b[0], b[1], b[2]]));
    // Interpolate premultiplied components, then un-premultiply.
    let alpha = a[3] * (1.0 - weight) + b[3] * weight;
    let mut mixed = [0.0; 3];
    for (index, slot) in mixed.iter_mut().enumerate() {
        let premultiplied = ca[index] * a[3] * (1.0 - weight) + cb[index] * b[3] * weight;
        *slot = if alpha > 0.0 {
            premultiplied / alpha
        } else {
            0.0
        };
    }
    let rgb = from_space(mixed).map(|channel| channel.clamp(0.0, 1.0));
    Some(Resolved::from_rgba([
        rgb[0],
        rgb[1],
        rgb[2],
        alpha * alpha_scale,
    ]))
}

/// One `color-mix()` operand: a colour with an optional percentage before or after it.
fn mix_item(item: &str, env: &HashMap<&str, &str>, depth: u8) -> Option<(Resolved, Option<f64>)> {
    let tokens = split_top_level(item, ' ');
    let (color, percent) = match tokens.as_slice() {
        [color] => (*color, None),
        [color, percent] if percent.ends_with('%') => (*color, Some(*percent)),
        [percent, color] if percent.ends_with('%') => (*color, Some(*percent)),
        _ => return None,
    };
    let percent = match percent {
        Some(percent) => Some(percentage(percent, env)?),
        None => None,
    };
    Some((resolve_color(color, env, depth + 1)?, percent))
}

fn srgb_to_linear(channel: f64) -> f64 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(channel: f64) -> f64 {
    if channel <= 0.003_130_8 {
        channel * 12.92
    } else {
        1.055 * channel.powf(1.0 / 2.4) - 0.055
    }
}

/// Björn Ottosson's Oklab, from gamma-encoded sRGB.
fn srgb_to_oklab(rgb: [f64; 3]) -> [f64; 3] {
    let [r, g, b] = rgb.map(srgb_to_linear);
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s,
    ]
}

fn oklab_to_srgb(lab: [f64; 3]) -> [f64; 3] {
    let [l, a, b] = lab;
    let l_ = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m_ = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s_ = (l - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    [
        4.076_741_662_1 * l_ - 3.307_711_591_3 * m_ + 0.230_969_929_2 * s_,
        -1.268_438_004_6 * l_ + 2.609_757_401_1 * m_ - 0.341_319_396_5 * s_,
        -0.004_196_086_3 * l_ - 0.703_418_614_7 * m_ + 1.707_614_701 * s_,
    ]
    .map(linear_to_srgb)
}

// ---------------------------------------------------------------------------
// Lengths
// ---------------------------------------------------------------------------

/// A length in logical pixels: `Nrem`, `Npx`, `0`, or a `var()` of one. `calc()` and other
/// expressions are not lengths this generator needs and yield `None`.
fn resolve_length(value: &str, env: &HashMap<&str, &str>, depth: u8) -> Option<f64> {
    if depth > MAX_VAR_DEPTH {
        return None;
    }
    let value = value.trim();
    if let Some((name, arguments)) = function(value) {
        return match name {
            "var" => resolve_length(var_target(arguments, env)?, env, depth + 1),
            _ => None,
        };
    }
    if let Some(rem) = value.strip_suffix("rem") {
        return Some(rem.parse::<f64>().ok()? * PX_PER_REM);
    }
    if let Some(px) = value.strip_suffix("px") {
        return px.parse().ok();
    }
    (value == "0").then_some(0.0)
}

/// Every `<prefix>*` variable that resolves to a length, as `(field, variable, px)`. Field
/// names that would start with a digit get `digit_prefix` (`--spacing-1-5` → `s1_5`).
fn prefixed_lengths(
    declarations: &[(String, String)],
    env: &HashMap<&str, &str>,
    prefix: &str,
    digit_prefix: char,
) -> Vec<(String, String, f64)> {
    let mut found: Vec<(String, String, f64)> = Vec::new();
    for (name, _) in declarations {
        let Some(suffix) = name.strip_prefix(prefix) else {
            continue;
        };
        if found.iter().any(|(_, var, _)| var == name) {
            continue;
        }
        let Some(px) = resolve_length(env[name.as_str()], env, 0) else {
            continue;
        };
        let mut field = suffix.replace('-', "_");
        if field.starts_with(|c: char| c.is_ascii_digit()) {
            field.insert(0, digit_prefix);
        }
        found.push((field, name.clone(), px));
    }
    found
}

// ---------------------------------------------------------------------------
// Output
// ---------------------------------------------------------------------------

/// `value` with at most `decimals` decimals and no trailing zeros (`10.50` → `10.5`, `5.00` →
/// `5`).
fn number(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        &text
    };
    if text == "-0" {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}

/// `value` as an `f32` literal: at most `decimals` decimals, always with a decimal point.
fn float(value: f64, decimals: usize) -> String {
    let text = number(value, decimals);
    if text.contains('.') {
        text
    } else {
        format!("{text}.0")
    }
}

/// The Rust field name for a CSS custom property: `--background-primary` → `background_primary`.
fn field_name(variable: &str) -> String {
    variable.trim_start_matches('-').replace('-', "_")
}

fn render(
    colors: &[(String, Resolved)],
    themes: &[ThemeColors],
    skipped: &[String],
    radii: &[(String, String, f64)],
    spacing: &[(String, String, f64)],
    layout: &[(&str, &str, f64)],
) -> String {
    // `write!` to a `String` cannot fail.
    let mut out = String::new();
    out.push_str(
        "// @generated by `cargo xtask gen-theme --fork <path>` from the Electron app's CSS.\n\
         // Do not edit by hand: change the generator (xtask/src/gen_theme.rs) or the fork and \
         regenerate.\n\
         \n\
         //! Design tokens of the Fluxer themes: colours, radii, spacing and layout sizes.\n\
         //!\n\
         //! Sources, under the fork's `fluxer_app/src`:\n\
         //! `features/theme/styles/generated/color-system.css` (the `:root, .theme-dark` block,\n\
         //! and the `.theme-light`, `.theme-coal` and `.theme-dark_legacy` blocks layered over it),\n\
         //! `app/globals.css` (its `:root` blocks, and its `.theme-light` block for [`LIGHT`]) and\n\
         //! `features/theme/styles/generated/message-layout.css`.\n\
         //! Colours are resolved with `--saturation-factor: 1` and without instance branding\n\
         //! overrides; [`Tokens::with_saturation`] applies another factor. Lengths are logical\n\
         //! pixels (1rem = 16px) and the same in every theme.\n",
    );
    if !skipped.is_empty() {
        out.push_str(
            "//!\n//! Variables of the theme block that are not colours and have no token here:\n",
        );
        for name in skipped {
            let _ = writeln!(out, "//! `{name}`");
        }
    }
    out.push_str(
        "\n\
         // A generated component can have the digits of a constant (0.4342 is not `LOG10_E`).\n\
         #![allow(clippy::approx_constant)]\n\
         \n\
         use iced::Color;\n\
         \n\
         /// All design tokens of one theme.\n\
         #[derive(Debug, Clone, Copy, PartialEq)]\n\
         pub struct Tokens {\n\
         \x20   /// Colours.\n\
         \x20   pub colors: Colors,\n\
         \x20   /// Corner radii, in logical pixels.\n\
         \x20   pub radii: Radii,\n\
         \x20   /// The spacing scale, in logical pixels.\n\
         \x20   pub spacing: Spacing,\n\
         \x20   /// Sizes of the main layout, in logical pixels.\n\
         \x20   pub layout: Layout,\n\
         }\n\
         \n\
         /// Colours of a theme, one per colour variable of the web app's theme block.\n\
         #[derive(Debug, Clone, Copy, PartialEq)]\n\
         pub struct Colors {\n",
    );
    for (name, color) in colors {
        let _ = writeln!(out, "    /// `{name}`: `{}`", color.css);
        let _ = writeln!(out, "    pub {}: Color,", field_name(name));
    }
    out.push_str(
        "}\n\
         \n\
         /// Corner radii (`--radius-*`), in logical pixels.\n\
         #[derive(Debug, Clone, Copy, PartialEq)]\n\
         pub struct Radii {\n",
    );
    for (field, name, _) in radii {
        let _ = writeln!(out, "    /// `{name}`");
        let _ = writeln!(out, "    pub {field}: f32,");
    }
    out.push_str(
        "}\n\
         \n\
         /// The spacing scale (`--spacing-*`), in logical pixels.\n\
         #[derive(Debug, Clone, Copy, PartialEq)]\n\
         pub struct Spacing {\n",
    );
    for (field, name, _) in spacing {
        let _ = writeln!(out, "    /// `{name}`");
        let _ = writeln!(out, "    pub {field}: f32,");
    }
    out.push_str(
        "}\n\
         \n\
         /// Sizes of the main layout, in logical pixels.\n\
         #[derive(Debug, Clone, Copy, PartialEq)]\n\
         pub struct Layout {\n",
    );
    for (field, name, _) in layout {
        let _ = writeln!(out, "    /// `{name}`");
        let _ = writeln!(out, "    pub {field}: f32,");
    }
    out.push_str(
        "}\n\
         \n\
         /// Shorthand for the colour initialisers below: sRGB components and alpha in `0..=1`.\n\
         const fn c(r: f32, g: f32, b: f32, a: f32) -> Color {\n\
         \x20   Color::from_rgba(r, g, b, a)\n\
         }\n\
         \n\
         /// The dark theme (`:root, .theme-dark`), the web app's default.\n\
         pub const DARK: Tokens = Tokens {\n\
         \x20   colors: Colors {\n",
    );
    for (name, color) in colors {
        let [r, g, b, a] = color.rgba.map(|channel| float(channel, 4));
        let _ = writeln!(out, "        {}: c({r}, {g}, {b}, {a}),", field_name(name));
    }
    out.push_str("    },\n    radii: Radii {\n");
    for (field, _, px) in radii {
        let _ = writeln!(out, "        {field}: {},", float(*px, 3));
    }
    out.push_str("    },\n    spacing: Spacing {\n");
    for (field, _, px) in spacing {
        let _ = writeln!(out, "        {field}: {},", float(*px, 3));
    }
    out.push_str("    },\n    layout: Layout {\n");
    for (field, _, px) in layout {
        let _ = writeln!(out, "        {field}: {},", float(*px, 3));
    }
    out.push_str("    },\n};\n");

    let fields: Vec<String> = colors.iter().map(|(name, _)| field_name(name)).collect();
    for theme in themes.iter().filter(|theme| theme.ident != "DARK") {
        let _ = write!(
            out,
            "\n/// {}\npub const {}: Tokens = Tokens {{\n    colors: Colors {{\n",
            theme.doc, theme.ident
        );
        render_color_values(&mut out, &fields, &theme.colors, 8);
        out.push_str(
            "    },\n\
             \x20   radii: DARK.radii,\n\
             \x20   spacing: DARK.spacing,\n\
             \x20   layout: DARK.layout,\n\
             };\n",
        );
    }

    let count = colors.len();
    let _ = write!(
        out,
        "\n\
         /// The number of colours of a theme.\n\
         pub const COLOR_COUNT: usize = {count};\n\
         \n\
         /// The CSS variable of every field of [`Colors`], in field order.\n\
         pub const COLOR_NAMES: [&str; COLOR_COUNT] = [\n"
    );
    for (name, _) in colors {
        let _ = writeln!(out, "    \"{name}\",");
    }
    out.push_str(
        "];\n\
         \n\
         /// One flag per colour of a theme: whether the saturation factor changes it.\n\
         #[derive(Debug, Clone, Copy, PartialEq, Eq)]\n\
         pub struct ColorFlags {\n",
    );
    for ((name, _), field) in colors.iter().zip(&fields) {
        let _ = writeln!(out, "    /// `{name}`\n    pub {field}: bool,");
    }
    out.push_str(
        "}\n\
         \n\
         /// How the accessibility saturation factor (`--saturation-factor`) changes one theme.\n\
         #[derive(Debug, Clone, Copy, PartialEq)]\n\
         pub struct Saturation {\n\
         \x20   /// Whether each colour's source has `calc(N% * var(--saturation-factor))`, directly,\n\
         \x20   /// through `var()` or as a `color-mix()` operand.\n\
         \x20   pub flags: ColorFlags,\n\
         \x20   /// Every colour at factor 0; the colour itself where its flag is off.\n\
         \x20   pub desaturated: Colors,\n\
         }\n",
    );
    for theme in themes {
        let _ = write!(
            out,
            "\n\
             /// How the saturation factor changes [`{ident}`].\n\
             pub const {ident}_SATURATION: Saturation = Saturation {{\n\
             \x20   flags: ColorFlags {{\n",
            ident = theme.ident
        );
        for (field, flag) in fields.iter().zip(&theme.flags) {
            let _ = writeln!(out, "        {field}: {flag},");
        }
        out.push_str("    },\n    desaturated: Colors {\n");
        render_color_values(&mut out, &fields, &theme.desaturated, 8);
        out.push_str("    },\n};\n");
    }

    out.push_str(
        "\n\
         impl Colors {\n\
         \x20   /// Every colour, in field order (the order of [`COLOR_NAMES`]).\n\
         \x20   pub const fn to_array(&self) -> [Color; COLOR_COUNT] {\n\
         \x20       [\n",
    );
    for field in &fields {
        let _ = writeln!(out, "            self.{field},");
    }
    out.push_str(
        "        ]\n\
         \x20   }\n\
         \n\
         \x20   /// The colours of [`Colors::to_array`] back in their fields.\n\
         \x20   pub const fn from_array(colors: [Color; COLOR_COUNT]) -> Self {\n\
         \x20       Self {\n",
    );
    for (index, field) in fields.iter().enumerate() {
        let _ = writeln!(out, "            {field}: colors[{index}],");
    }
    out.push_str(
        "        }\n\
         \x20   }\n\
         }\n\
         \n\
         impl ColorFlags {\n\
         \x20   /// Every flag, in field order (the order of [`COLOR_NAMES`]).\n\
         \x20   pub const fn to_array(&self) -> [bool; COLOR_COUNT] {\n\
         \x20       [\n",
    );
    for field in &fields {
        let _ = writeln!(out, "            self.{field},");
    }
    out.push_str(
        "        ]\n\
         \x20   }\n\
         }\n\
         \n\
         impl Tokens {\n\
         \x20   /// These tokens at saturation factor `factor`, clamped to `0..=1` as the original\n\
         \x20   /// clamps it. `self` is a generated theme (at factor 1) and `saturation` its\n\
         \x20   /// `*_SATURATION`. Each flagged colour moves from its value at 1 to its value at 0 in\n\
         \x20   /// proportion: an `hsl()` colour's sRGB components are linear in its saturation, so\n\
         \x20   /// this is the same as recomputing it with the saturation multiplied by `factor`, and\n\
         \x20   /// the same holds for `color-mix(in srgb, …)` of such colours; a\n\
         \x20   /// `color-mix(in oklab, …)` colour is interpolated in sRGB too (within 2/255).\n\
         \x20   /// Colours that are not flagged are returned unchanged.\n\
         \x20   #[must_use]\n\
         \x20   pub fn with_saturation(self, saturation: &Saturation, factor: f32) -> Self {\n\
         \x20       let factor = if factor.is_nan() {\n\
         \x20           1.0\n\
         \x20       } else {\n\
         \x20           factor.clamp(0.0, 1.0)\n\
         \x20       };\n\
         \x20       let flags = saturation.flags.to_array();\n\
         \x20       let zero = saturation.desaturated.to_array();\n\
         \x20       let mut colors = self.colors.to_array();\n\
         \x20       for (index, color) in colors.iter_mut().enumerate() {\n\
         \x20           if flags[index] {\n\
         \x20               let at = |one: f32, zero: f32| one * factor + zero * (1.0 - factor);\n\
         \x20               *color = Color {\n\
         \x20                   r: at(color.r, zero[index].r),\n\
         \x20                   g: at(color.g, zero[index].g),\n\
         \x20                   b: at(color.b, zero[index].b),\n\
         \x20                   a: color.a,\n\
         \x20               };\n\
         \x20           }\n\
         \x20       }\n\
         \x20       Self {\n\
         \x20           colors: Colors::from_array(colors),\n\
         \x20           ..self\n\
         \x20       }\n\
         \x20   }\n\
         }\n",
    );
    out
}

/// `field: c(r, g, b, a),` per colour, indented by `indent` spaces.
fn render_color_values(out: &mut String, fields: &[String], colors: &[Resolved], indent: usize) {
    for (field, color) in fields.iter().zip(colors) {
        let [r, g, b, a] = color.rgba.map(|channel| float(channel, 4));
        let _ = writeln!(out, "{:indent$}{field}: c({r}, {g}, {b}, {a}),", "");
    }
}

/// Rejects a `--fork` path that is obviously not a fork checkout, with a pointer to the fix.
pub fn check_fork(fork: &Path) -> Result<()> {
    let colors = fork.join(COLOR_SYSTEM_CSS);
    if !colors.is_file() {
        bail!(
            "{} not found; pass the root of the fluxer fork checkout with --fork",
            colors.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &[(&'a str, &'a str)]) -> HashMap<&'a str, &'a str> {
        pairs.iter().copied().collect()
    }

    fn close(actual: [f64; 4], expected: [f64; 4]) -> bool {
        actual
            .iter()
            .zip(expected)
            .all(|(a, e)| (a - e).abs() < 1e-3)
    }

    #[test]
    fn declarations_keep_only_matching_top_level_rules() {
        let css = "/* c */ a { --x: 1; }\n:root {\n\t--y: color-mix(\nin srgb,\n red 10%,\n blue\n);\n\
                   \tcolor: red;\n\t--z: 2px;\n}\n@media (x) { :root { --w: 3; } }\n:root { --v: 4 }";
        let found = declarations(css, |selector| selector == ":root");
        assert_eq!(
            found,
            vec![
                (
                    "--y".to_owned(),
                    "color-mix( in srgb, red 10%, blue )".to_owned()
                ),
                ("--z".to_owned(), "2px".to_owned()),
                ("--v".to_owned(), "4".to_owned()),
            ]
        );
    }

    #[test]
    fn saturation_factor_is_read_from_the_environment() {
        let half = env(&[("--saturation-factor", "0.5")]);
        let color = resolve_color(
            "hsl(0, calc(80% * var(--saturation-factor)), 50%)",
            &half,
            0,
        )
        .expect("colour");
        assert_eq!(color.css, "hsl(0, 40%, 50%)");
        // The factor may come first, and an undefined factor makes the value unresolvable.
        assert!(
            resolve_color(
                "hsl(0, calc(var(--saturation-factor) * 80%), 50%)",
                &half,
                0
            )
            .is_some()
        );
        assert!(
            resolve_color(
                "hsl(0, calc(80% * var(--saturation-factor)), 50%)",
                &env(&[]),
                0
            )
            .is_none()
        );
    }

    #[test]
    fn hex_rgb_and_transparent_are_colours() {
        let none = env(&[]);
        let hex = resolve_color("#00b0f4", &none, 0).expect("hex");
        assert!(close(hex.rgba, [0.0, 0.690, 0.957, 1.0]));
        assert_eq!(hex.css, "rgb(0, 176, 244)");
        let rgba = resolve_color("rgba(121, 122, 124, 0.4)", &none, 0).expect("rgba");
        assert!(close(rgba.rgba, [0.4745, 0.4784, 0.4863, 0.4]));
        assert_eq!(rgba.css, "rgba(121, 122, 124, 0.4)");
        assert_eq!(
            resolve_color("transparent", &none, 0)
                .expect("keyword")
                .rgba,
            [0.0; 4]
        );
    }

    #[test]
    fn non_colours_are_rejected() {
        let none = env(&[]);
        for value in [
            "1px solid hsla(0, 0%, 100%, 0.3)",
            "0 1px 2px rgba(0, 0, 0, 0.1)",
            "100ms ease",
            "0px",
            "var(--missing)",
            "hsl(1, 2%)",
            "color-mix(in lch, red, blue)",
        ] {
            assert!(resolve_color(value, &none, 0).is_none(), "{value}");
        }
    }

    #[test]
    fn var_cycles_do_not_hang() {
        let cyclic = env(&[("--a", "var(--b)"), ("--b", "var(--a)")]);
        assert!(resolve_color("var(--a)", &cyclic, 0).is_none());
        assert!(resolve_length("var(--a)", &cyclic, 0).is_none());
    }

    #[test]
    fn color_mix_follows_css_color_5() {
        let none = env(&[]);
        let mix = |value: &str| resolve_color(value, &none, 0).expect(value).rgba;
        let (white, black) = ("hsl(0, 0%, 100%)", "hsl(0, 0%, 0%)");
        // No percentages: 50/50.
        assert!(close(
            mix(&format!("color-mix(in srgb, {white}, {black})")),
            [0.5, 0.5, 0.5, 1.0]
        ));
        // One percentage: the other is its complement, whichever side it is on.
        assert!(close(
            mix(&format!("color-mix(in srgb, {white} 25%, {black})")),
            [0.25, 0.25, 0.25, 1.0]
        ));
        assert!(close(
            mix(&format!("color-mix(in srgb, {white}, {black} 25%)")),
            [0.75, 0.75, 0.75, 1.0]
        ));
        // Sum above 100%: normalised.
        assert!(close(
            mix(&format!("color-mix(in srgb, {white} 100%, {black} 100%)")),
            [0.5, 0.5, 0.5, 1.0]
        ));
        // Sum below 100%: normalised, and the alpha is scaled by the sum.
        assert!(close(
            mix(&format!("color-mix(in srgb, {white} 20%, {black} 20%)")),
            [0.5, 0.5, 0.5, 0.4]
        ));
        // Premultiplied interpolation: a transparent operand does not darken the colour.
        assert!(close(
            mix(&format!("color-mix(in srgb, {white} 10%, transparent)")),
            [1.0, 1.0, 1.0, 0.1]
        ));
        // Oklab mid-grey between black and white is darker than the sRGB one.
        let grey = mix(&format!("color-mix(in oklab, {white}, {black})"));
        assert!(close(grey, [0.3886, 0.3886, 0.3886, 1.0]), "{grey:?}");
    }

    #[test]
    fn oklab_round_trips() {
        for rgb in [
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
            [0.2, 0.5, 0.9],
            [0.9, 0.1, 0.3],
        ] {
            let back = oklab_to_srgb(srgb_to_oklab(rgb));
            for (a, b) in rgb.iter().zip(back) {
                assert!((a - b).abs() < 1e-6, "{rgb:?} -> {back:?}");
            }
        }
    }

    #[test]
    fn lengths_are_pixels() {
        let vars = env(&[("--spacing-2", "0.5rem"), ("--alias", "var(--spacing-2)")]);
        assert_eq!(resolve_length("4.5rem", &vars, 0), Some(72.0));
        assert_eq!(resolve_length("32px", &vars, 0), Some(32.0));
        assert_eq!(resolve_length("0", &vars, 0), Some(0.0));
        assert_eq!(resolve_length("var(--alias)", &vars, 0), Some(8.0));
        assert_eq!(resolve_length("calc(1rem + 2px)", &vars, 0), None);
        assert_eq!(resolve_length("1.5em", &vars, 0), None);
    }

    #[test]
    fn numbers_are_printed_without_noise() {
        assert_eq!(number(10.0, 2), "10");
        assert_eq!(number(10.59, 2), "10.59");
        assert_eq!(number(0.050, 3), "0.05");
        assert_eq!(number(-0.0001, 2), "0");
        assert_eq!(float(72.0, 3), "72.0");
        assert_eq!(float(0.04801, 4), "0.048");
        assert_eq!(float(9999.0, 3), "9999.0");
    }

    /// The four blocks of a `color-system.css`: the root and the light, coal and legacy dark
    /// overrides.
    fn color_system(root: &str, light: &str, coal: &str, legacy: &str) -> String {
        format!(
            ":root,\n.theme-dark {{\n{root}\n}}\n\n.theme-light {{\n{light}\n}}\n\n\
             .theme-coal {{\n{coal}\n}}\n\n.theme-dark_legacy {{\n{legacy}\n}}\n"
        )
    }

    const GLOBALS: &str = ":root { --saturation-factor: 1; }";

    /// The colour `name` of the theme `ident`, and whether its saturation flag is on.
    fn token<'a>(themes: &'a ColorThemes, ident: &str, name: &str) -> (&'a Resolved, bool) {
        let index = themes
            .0
            .iter()
            .position(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("no colour {name}"));
        let theme = themes
            .2
            .iter()
            .find(|theme| theme.ident == ident)
            .unwrap_or_else(|| panic!("no theme {ident}"));
        (&theme.colors[index], theme.flags[index])
    }

    fn rgba(themes: &ColorThemes, ident: &str, name: &str) -> [f64; 4] {
        token(themes, ident, name).0.rgba
    }

    const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
    const BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];

    #[test]
    fn override_block_layers_over_the_root() {
        let css = color_system(
            "--a: #000000; --b: var(--a); --c: color-mix(in srgb, var(--a) 50%, #ffffff);",
            "--a: #ffffff;",
            "",
            "",
        );
        let themes = color_themes(&css, GLOBALS).expect("themes");
        // The overridden name, and the root names that refer to it, follow the block.
        assert_eq!(rgba(&themes, "LIGHT", "--a"), WHITE);
        assert_eq!(rgba(&themes, "LIGHT", "--b"), WHITE);
        assert!(close(rgba(&themes, "LIGHT", "--c"), WHITE));
        assert_eq!(rgba(&themes, "DARK", "--a"), BLACK);
        assert_eq!(rgba(&themes, "DARK", "--b"), BLACK);
        assert!(close(rgba(&themes, "DARK", "--c"), [0.5, 0.5, 0.5, 1.0]));
        // The other blocks do not see the light one.
        assert_eq!(rgba(&themes, "COAL", "--b"), BLACK);
        assert_eq!(rgba(&themes, "DARK_LEGACY", "--b"), BLACK);
    }

    #[test]
    fn a_token_absent_from_the_block_keeps_the_root_value() {
        let css = color_system(
            "--a: #102030; --b: #405060;",
            "",
            "--a: #ffffff;",
            "--unrelated: #ffffff;",
        );
        let themes = color_themes(&css, GLOBALS).expect("themes");
        let root_b = rgba(&themes, "DARK", "--b");
        assert_eq!(rgba(&themes, "COAL", "--a"), WHITE);
        assert_eq!(rgba(&themes, "COAL", "--b"), root_b);
        for ident in ["LIGHT", "DARK_LEGACY"] {
            assert_eq!(rgba(&themes, ident, "--a"), rgba(&themes, "DARK", "--a"));
            assert_eq!(rgba(&themes, ident, "--b"), root_b);
        }
        // A name only the block has is not a field.
        assert!(themes.0.iter().all(|(name, _)| name != "--unrelated"));
    }

    #[test]
    fn scales_are_overridden_whole() {
        let stop = |hue: u32, saturation: u32, lightness: u32| {
            format!("hsl({hue}, calc({saturation}% * var(--saturation-factor)), {lightness}%)")
        };
        let scale = |hue, saturation| {
            format!(
                "--surface-1: {}; --surface-2: {}; --surface-3: {};",
                stop(hue, saturation, 5),
                stop(hue, saturation, 10),
                stop(hue, saturation, 15)
            )
        };
        // Coal redefines a stop after its scale, as `.theme-coal` does with
        // `--background-secondary`: the last value wins.
        let coal = format!("{} --surface-2: var(--surface-1);", scale(258, 20));
        let css = color_system(&scale(258, 10), "", &coal, &scale(220, 13));
        let themes = color_themes(&css, GLOBALS).expect("themes");
        let none = env(&[("--saturation-factor", "1")]);
        for (index, lightness) in [(1, 5), (2, 10), (3, 15)] {
            let name = format!("--surface-{index}");
            let legacy = resolve_color(&stop(220, 13, lightness), &none, 0).expect("stop");
            assert_eq!(rgba(&themes, "DARK_LEGACY", &name), legacy.rgba, "{name}");
            assert_ne!(
                rgba(&themes, "DARK_LEGACY", &name),
                rgba(&themes, "DARK", &name)
            );
        }
        assert_eq!(
            rgba(&themes, "COAL", "--surface-2"),
            rgba(&themes, "COAL", "--surface-1")
        );
        assert_ne!(
            rgba(&themes, "COAL", "--surface-3"),
            rgba(&themes, "DARK", "--surface-3")
        );
    }

    #[test]
    fn globals_light_block_is_applied() {
        let css = color_system("--a: #000000; --x: #ff0000;", "--a: #ffffff;", "", "");
        let globals = ":root { --saturation-factor: 1; }\n\
                       .theme-light { --x: var(--a); }\n\
                       .theme-light input { --x: #00ff00; }\n\
                       @media (x) { .theme-light { --x: #0000ff; } }";
        let themes = color_themes(&css, globals).expect("themes");
        // Over the light block, resolved against it; the other themes keep the root's value.
        assert_eq!(rgba(&themes, "LIGHT", "--x"), WHITE);
        for ident in ["DARK", "COAL", "DARK_LEGACY"] {
            assert_eq!(rgba(&themes, ident, "--x"), [1.0, 0.0, 0.0, 1.0], "{ident}");
        }
    }

    #[test]
    fn saturation_flag_only_where_the_source_has_the_factor() {
        let css = color_system(
            "--direct: hsl(0, calc(80% * var(--saturation-factor)), 50%);\n\
             --plain: hsl(0, 80%, 50%);\n\
             --hex: #ff0000;\n\
             --via: var(--direct);\n\
             --mixed: color-mix(in srgb, var(--direct) 50%, transparent);\n\
             --mixed-plain: color-mix(in srgb, var(--plain) 50%, transparent);",
            "--plain: hsl(0, calc(80% * var(--saturation-factor)), 50%);",
            "--direct: #00ff00;",
            "",
        );
        let themes = color_themes(&css, GLOBALS).expect("themes");
        let flag = |ident: &str, name: &str| token(&themes, ident, name).1;
        for name in ["--direct", "--via", "--mixed"] {
            assert!(flag("DARK", name), "{name}");
        }
        for name in ["--plain", "--hex", "--mixed-plain"] {
            assert!(!flag("DARK", name), "{name}");
        }
        // Flags are per theme: Light gives `--plain` the factor, Coal takes it from `--direct`.
        assert!(flag("LIGHT", "--plain") && flag("LIGHT", "--mixed-plain"));
        assert!(!flag("COAL", "--direct") && !flag("COAL", "--via") && !flag("COAL", "--mixed"));
        // At factor 0 a flagged colour is its grey; an unflagged one is itself.
        let dark = &themes.2[0];
        let index = |name: &str| themes.0.iter().position(|(n, _)| n == name).expect(name);
        assert!(close(
            dark.desaturated[index("--direct")].rgba,
            [0.5, 0.5, 0.5, 1.0]
        ));
        assert!(close(
            dark.desaturated[index("--mixed")].rgba,
            [0.5, 0.5, 0.5, 0.5]
        ));
        assert_eq!(
            dark.desaturated[index("--hex")],
            dark.colors[index("--hex")]
        );
    }

    #[test]
    fn interpolating_oklab_mixes_in_srgb_stays_close() {
        // The two `color-mix(in oklab, …)` colours of the root, as the original writes them;
        // `Tokens::with_saturation` interpolates every flagged colour in sRGB.
        for value in [
            "color-mix(in oklab, hsl(228, calc(10% * var(--saturation-factor)), 35%) 100%, \
             hsl(245, calc(100% * var(--saturation-factor)), 80%) 40%)",
            "color-mix(in oklab, hsl(0, calc(0% * var(--saturation-factor)), 100%) 100%, \
             hsl(245, calc(100% * var(--saturation-factor)), 80%) 40%)",
        ] {
            let at = |factor: &str| {
                resolve_color(value, &env(&[("--saturation-factor", factor)]), 0)
                    .expect(value)
                    .rgba
            };
            let (one, zero) = (at("1"), at("0"));
            for step in 1..20 {
                let factor = f64::from(step) / 20.0;
                let exact = at(&factor.to_string());
                for channel in 0..3 {
                    let lerp = one[channel] * factor + zero[channel] * (1.0 - factor);
                    // Within two steps of an 8-bit channel (measured: at most 1.6).
                    assert!(
                        (lerp - exact[channel]).abs() < 2.0 / 255.0,
                        "{value} at {factor}: {} {lerp}",
                        exact[channel]
                    );
                }
            }
        }
    }

    #[test]
    fn a_root_colour_that_a_block_breaks_is_an_error() {
        let css = color_system("--a: #000000;", "", "--a: 1px solid red;", "");
        let error = color_themes(&css, GLOBALS)
            .err()
            .expect("not a colour in coal");
        assert!(error.to_string().contains(".theme-coal"), "{error}");
    }

    /// FNV-1a of `tokens.rs` from `use iced::Color;` to the end of `DARK`, as committed before
    /// Light, Coal and Dark (legacy) were added (cd9eb1318). An upstream sync that changes the
    /// dark theme on purpose records the new value here.
    const DARK_SOURCE_FNV1A: u64 = 0x6b9e_a1eb_cd78_37f1;

    const COMMITTED_TOKENS: &str = include_str!("../../crates/flaxative-ui/src/theme/tokens.rs");

    fn fnv1a(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    /// The source from `use iced::Color;` to the end of the `DARK` constant.
    fn dark_source(tokens: &str) -> &str {
        let start = tokens.find("use iced::Color;").expect("use line");
        let dark = tokens.find("pub const DARK: Tokens").expect("DARK");
        let end = dark + tokens[dark..].find("\n};\n").expect("end of DARK") + 4;
        &tokens[start..end]
    }

    /// The fork checkout named by `FLUXER_FORK_PATH`, when it is set and the original's
    /// generators have run in it. CI has none; whoever regenerates the tokens sets it.
    fn fork() -> Option<PathBuf> {
        let fork = PathBuf::from(std::env::var_os("FLUXER_FORK_PATH")?);
        if check_fork(&fork).is_err() {
            eprintln!("FLUXER_FORK_PATH has no generated color-system.css; not compared");
            return None;
        }
        Some(fork)
    }

    #[test]
    fn dark_is_byte_for_byte_what_it_was() {
        assert_eq!(
            fnv1a(dark_source(COMMITTED_TOKENS).as_bytes()),
            DARK_SOURCE_FNV1A,
            "the committed DARK (or the types before it) changed"
        );
        let Some(fork) = fork() else {
            eprintln!("FLUXER_FORK_PATH is not set; the regenerated file is not compared");
            return;
        };
        let generated = generate(
            &read(&fork, COLOR_SYSTEM_CSS).expect("color-system.css"),
            &read(&fork, GLOBALS_CSS).expect("globals.css"),
            &read(&fork, MESSAGE_LAYOUT_CSS).expect("message-layout.css"),
        )
        .expect("generate");
        assert_eq!(dark_source(&generated), dark_source(COMMITTED_TOKENS));
        // The whole file is the generator's output: nothing in it was edited by hand.
        assert!(
            generated == COMMITTED_TOKENS,
            "tokens.rs differs from what gen-theme generates from the fork; regenerate it"
        );
    }

    /// The `"--name": "value"` entries of the table `table` of `ThemeVariableManifest.ts`.
    fn manifest_table(manifest: &str, table: &str) -> HashMap<String, String> {
        let start = manifest
            .find(&format!("export const {table}"))
            .unwrap_or_else(|| panic!("no {table}"));
        let body = &manifest[start..];
        let body = &body[..body.find("\n};").expect("end of table")];
        body.lines()
            .filter_map(|line| {
                let line = line.trim().strip_suffix(',')?;
                let (name, value) = line.split_once("\": \"")?;
                let name = name.strip_prefix('"')?;
                let value = value.strip_suffix('"')?;
                Some((name.to_owned(), value.to_owned()))
            })
            .collect()
    }

    #[test]
    fn dark_and_light_agree_with_the_committed_manifest() {
        let Some(fork) = fork() else {
            eprintln!("FLUXER_FORK_PATH is not set; the manifest is not compared");
            return;
        };
        let manifest = read(
            &fork,
            "fluxer_app/src/features/theme/variables/ThemeVariableManifest.ts",
        )
        .expect("manifest");
        let themes = color_themes(
            &read(&fork, COLOR_SYSTEM_CSS).expect("color-system.css"),
            &read(&fork, GLOBALS_CSS).expect("globals.css"),
        )
        .expect("themes");
        for (ident, table) in [
            ("DARK", "THEME_DARK_DEFAULT_VARIABLE_VALUES"),
            ("LIGHT", "THEME_LIGHT_DEFAULT_VARIABLE_VALUES"),
        ] {
            let values = manifest_table(&manifest, table);
            let env: HashMap<&str, &str> = values
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect();
            let mut compared = 0;
            for (name, _) in &themes.0 {
                let Some(expected) = values
                    .get(name)
                    .and_then(|value| resolve_color(value, &env, 0))
                else {
                    continue;
                };
                let actual = rgba(&themes, ident, name);
                assert!(
                    close(actual, expected.rgba),
                    "{ident} {name}: {actual:?}, manifest {:?} ({})",
                    expected.rgba,
                    values[name]
                );
                compared += 1;
            }
            eprintln!("{ident}: {compared} colours agree with {table}");
            assert!(
                compared * 10 >= themes.0.len() * 9,
                "{ident}: only {compared}"
            );
        }
    }

    #[test]
    fn missing_layout_variable_is_an_error() {
        let colors = ":root, .theme-dark { --a: hsl(0, 0%, 0%); }";
        let globals = ":root { --radius-sm: 1px; --spacing-1: 1px; }";
        let error = generate(colors, globals, ":root {}").expect_err("no layout variables");
        assert!(
            error.to_string().contains("--layout-guild-list-width"),
            "{error}"
        );
    }
}
