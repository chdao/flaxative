//! Tests for `cargo xtask gen-theme`: run the real binary against a small stand-in for the
//! fork's CSS and inspect the generated `tokens.rs`. The stand-in keeps the exact syntax of the
//! fork's files (`calc(N% * var(--saturation-factor))`, `var(--instance-…, fallback)`,
//! `color-mix(…)`, rem lengths), so the tests need no fork checkout.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const COLOR_SYSTEM_CSS: &str = "/* SPDX-License-Identifier: AGPL-3.0-or-later */

:root,
.theme-dark {
\t--background-primary: hsl(258, calc(10% * var(--saturation-factor)), 5%);
\t--background-secondary: hsl(258, calc(10% * var(--saturation-factor)), 10.59%);
\t--background-modifier-hover: hsla(258, calc(10% * var(--saturation-factor)), 100%, 0.05);
\t--panel-control-bg: color-mix(
in srgb,
var(--background-secondary) 90%,
hsl(258, calc(10% * var(--saturation-factor)), 2%) 10%
);
\t--brand-primary: var(--instance-brand-primary, hsl(242, calc(70% * var(--saturation-factor)), 55%));
\t--brand-primary-shade: var(--instance-brand-primary-shade, hsl(0, 0%, 0%));
\t--brand-primary-pressed: color-mix(in srgb, var(--brand-primary) 90%, var(--brand-primary-shade));
\t--status-idle: hsl(45, calc(93% * var(--saturation-factor)), 50%);
\t--status-warning: var(--status-idle);
\t--markup-mention-fill: color-mix(in srgb, var(--status-idle) 20%, transparent);
\t--interactive-active: color-mix(
in oklab,
hsl(0, calc(0% * var(--saturation-factor)), 100%) 100%,
hsl(245, calc(100% * var(--saturation-factor)), 80%) 40%
);
\t--button-outline-border: 1px solid hsla(0, 0%, 100%, 0.3);
\t--shadow-sm: 0 1px 2px rgba(0, 0, 0, 0.1);
\t--spoiler-overlay-color: rgba(0, 0, 0, 0.2);
\t--scrollbar-track-bg: transparent;
\t--theme-border-width: 0px;
}

.theme-light {
\t--background-primary: hsl(0, 0%, 100%);
\t--brand-primary: hsl(1, 2%, 3%);
}

.theme-coal {
\t--background-primary: hsl(258, calc(10% * var(--saturation-factor)), 1%);
}

.theme-dark_legacy {
\t--background-primary: hsl(220, calc(13% * var(--saturation-factor)), 5%);
}
";

const GLOBALS_CSS: &str = "html {
\tfont-size: 100%;
}

:root {
\t--saturation-factor: 1;
\t--focus-primary: #00b0f4;
\t--radius-sm: 0.25rem;
\t--radius-md: 0.375rem;
\t--radius-2xl: 1rem;
\t--radius-full: 624.9375rem;
\t--footer-box-radius: var(--radius-lg);
\t--guild-list-item-box-size: 3rem;
\t--spacing-0: 0px;
\t--spacing-1: 0.25rem;
\t--spacing-1-5: 0.375rem;
\t--spacing-4: 1rem;
\t--layout-guild-list-width: 4.5rem;
\t--layout-sidebar-width: 20rem;
\t--layout-header-height: 3.5rem;
\t--layout-user-area-height: var(--footer-box-height);
\t--layout-header-popout-width: calc(var(--layout-sidebar-width) - (var(--spacing-4) * 2));
\t--guild-icon-size: 2.75rem;
\t--layout-member-list-width: 16.5rem;
}

html.platform-native.platform-macos {
\t--layout-guild-list-width: 4.75rem;
}
";

const MESSAGE_LAYOUT_CSS: &str = ":root {
\t--message-avatar-size: 2.5rem;
\t--message-avatar-size-compact: 1rem;
\t--message-gutter: 0.75rem;
\t--message-line-height: 1.375rem;
\t--message-compact-indent: calc(3.5rem + 0.25rem);
}

[data-compact-markdown] * {
\ttext-indent: 0;
}
";

/// Writes the stand-in fork under `CARGO_TARGET_TMPDIR/<name>` and returns its root.
fn write_fork(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let generated = root.join("fluxer_app/src/features/theme/styles/generated");
    let app = root.join("fluxer_app/src/app");
    fs::create_dir_all(&generated).expect("create generated dir");
    fs::create_dir_all(&app).expect("create app dir");
    fs::write(generated.join("color-system.css"), COLOR_SYSTEM_CSS).expect("write colours");
    fs::write(generated.join("message-layout.css"), MESSAGE_LAYOUT_CSS).expect("write layout");
    fs::write(app.join("globals.css"), GLOBALS_CSS).expect("write globals");
    root
}

/// Runs `xtask gen-theme --fork <stand-in> --out <tmp>` and returns the generated source.
fn generate(name: &str) -> String {
    let fork = write_fork(name);
    let out = fork.join("tokens.rs");
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["gen-theme", "--fork"])
        .arg(&fork)
        .arg("--out")
        .arg(&out)
        .output()
        .expect("spawn xtask gen-theme");
    assert!(
        output.status.success(),
        "gen-theme failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    fs::read_to_string(&out).expect("read generated tokens.rs")
}

/// The generated lines for one colour: its doc comment (the resolved CSS value) and the
/// `field: c(r, g, b, a),` initialiser in `DARK`.
fn colour(generated: &str, field: &str) -> (String, [f32; 4]) {
    let decl = format!("    pub {field}: Color,");
    let lines: Vec<&str> = generated.lines().collect();
    let at = lines
        .iter()
        .position(|l| *l == decl)
        .unwrap_or_else(|| panic!("no field `{field}` in:\n{generated}"));
    let doc = lines[at - 1].trim().to_owned();
    let init = format!("        {field}: c(");
    let line = lines
        .iter()
        .find(|l| l.starts_with(&init))
        .unwrap_or_else(|| panic!("no initialiser for `{field}` in:\n{generated}"));
    let args = line[init.len()..].trim_end_matches("),");
    let parts: Vec<f32> = args
        .split(", ")
        .map(|p| {
            p.parse()
                .unwrap_or_else(|e| panic!("bad component {p:?}: {e}"))
        })
        .collect();
    (doc, [parts[0], parts[1], parts[2], parts[3]])
}

fn assert_rgba(actual: [f32; 4], expected: [f32; 4]) {
    for (a, e) in actual.iter().zip(expected) {
        assert!((a - e).abs() < 0.0015, "{actual:?} is not {expected:?}");
    }
}

#[test]
fn gen_theme_resolves_background_primary_to_hsl_258_10_5() {
    let generated = generate("background-primary");
    let (doc, rgba) = colour(&generated, "background_primary");
    assert_eq!(doc, "/// `--background-primary`: `hsl(258, 10%, 5%)`");
    // hsl(258, 10%, 5%): chroma 0.01 around lightness 0.05.
    assert_rgba(rgba, [0.0480, 0.0450, 0.0550, 1.0]);
}

#[test]
fn brand_primary_uses_fallback_hsl_242_70_55() {
    let generated = generate("brand-primary");
    let (doc, rgba) = colour(&generated, "brand_primary");
    assert_eq!(doc, "/// `--brand-primary`: `hsl(242, 70%, 55%)`");
    assert_rgba(rgba, [0.2560, 0.2350, 0.8650, 1.0]);
}

#[test]
fn var_references_and_alpha_are_resolved() {
    let generated = generate("vars");
    let (doc, rgba) = colour(&generated, "status_warning");
    assert_eq!(doc, "/// `--status-warning`: `hsl(45, 93%, 50%)`");
    assert_rgba(rgba, colour(&generated, "status_idle").1);

    let (doc, rgba) = colour(&generated, "background_modifier_hover");
    assert_eq!(
        doc,
        "/// `--background-modifier-hover`: `hsla(258, 10%, 100%, 0.05)`"
    );
    assert_rgba(rgba, [1.0, 1.0, 1.0, 0.05]);

    assert_rgba(
        colour(&generated, "spoiler_overlay_color").1,
        [0.0, 0.0, 0.0, 0.2],
    );
    assert_rgba(
        colour(&generated, "scrollbar_track_bg").1,
        [0.0, 0.0, 0.0, 0.0],
    );
}

#[test]
fn color_mix_is_evaluated() {
    let generated = generate("color-mix");
    // 90% brand over 10% black, in sRGB (second percentage implied).
    assert_rgba(
        colour(&generated, "brand_primary_pressed").1,
        [0.2304, 0.2115, 0.7785, 1.0],
    );
    // Mixing with `transparent` keeps the colour and scales the alpha.
    let idle = colour(&generated, "status_idle").1;
    assert_rgba(
        colour(&generated, "markup_mention_fill").1,
        [idle[0], idle[1], idle[2], 0.2],
    );
    // Multi-line value, explicit percentages.
    let secondary = colour(&generated, "background_secondary").1;
    let panel = colour(&generated, "panel_control_bg").1;
    assert!(panel[0] < secondary[0] && panel[0] > secondary[0] * 0.85);
    // oklab, percentages summing to 140% are normalised: white tinted towards violet.
    let active = colour(&generated, "interactive_active").1;
    assert!(active[2] > 0.99, "{active:?}");
    assert!(active[0] > 0.85 && active[0] < 0.97, "{active:?}");
    assert!(active[1] > 0.85 && active[1] < 0.97, "{active:?}");
    assert!((active[3] - 1.0).abs() < 1e-6);
}

#[test]
fn only_the_dark_block_and_only_colours_become_colour_tokens() {
    let generated = generate("dark-only");
    // `.theme-light` redefines these; the dark values must win.
    assert_rgba(
        colour(&generated, "background_primary").1,
        [0.0480, 0.0450, 0.0550, 1.0],
    );
    for not_a_colour in ["button_outline_border", "shadow_sm", "theme_border_width"] {
        assert!(
            !generated.contains(&format!("pub {not_a_colour}:")),
            "`{not_a_colour}` is not a colour and must not be a token"
        );
    }
}

#[test]
fn radii_spacing_and_layout_are_converted_to_pixels() {
    let generated = generate("lengths");
    for line in [
        "        sm: 4.0,",
        "        md: 6.0,",
        "        r2xl: 16.0,",
        "        full: 9999.0,",
        "        s0: 0.0,",
        "        s1: 4.0,",
        "        s1_5: 6.0,",
        "        s4: 16.0,",
        "        guild_list_width: 72.0,",
        "        sidebar_width: 320.0,",
        "        header_height: 56.0,",
        "        member_list_width: 264.0,",
        "        message_avatar: 40.0,",
        "        message_gutter: 12.0,",
        "        message_line_height: 22.0,",
        "        guild_icon: 44.0,",
        "        guild_item_box: 48.0,",
    ] {
        assert!(
            generated.lines().any(|l| l == line),
            "missing `{line}` in:\n{generated}"
        );
    }
    // The macOS override (4.75rem) lives outside `:root` and must be ignored.
    assert!(!generated.contains("76.0"));
}

#[test]
fn gen_theme_fails_clearly_without_the_fork_files() {
    let missing = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-such-fork");
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["gen-theme", "--fork"])
        .arg(&missing)
        .output()
        .expect("spawn xtask gen-theme");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("color-system.css"), "stderr: {stderr}");
}
