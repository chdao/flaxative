//! The generated token sets (`theme::tokens`, written by `cargo xtask gen-theme`): the four
//! themes and what the saturation factor does to them (settings spec §6.1).

use flaxative_ui::theme::tokens::{
    COAL, COAL_SATURATION, COLOR_COUNT, COLOR_NAMES, Colors, DARK, DARK_LEGACY,
    DARK_LEGACY_SATURATION, DARK_SATURATION, LIGHT, LIGHT_SATURATION, Saturation,
};
use flaxative_ui::theme::{Tokens, tokens};

static THEMES: [(&str, Tokens, Saturation); 4] = [
    ("DARK", DARK, DARK_SATURATION),
    ("LIGHT", LIGHT, LIGHT_SATURATION),
    ("COAL", COAL, COAL_SATURATION),
    ("DARK_LEGACY", DARK_LEGACY, DARK_LEGACY_SATURATION),
];

#[test]
fn the_four_themes_differ_in_colour_only() {
    for &(name, theme, _) in &THEMES {
        assert_eq!(theme.radii, DARK.radii, "{name}");
        assert_eq!(theme.spacing, DARK.spacing, "{name}");
        assert_eq!(theme.layout, DARK.layout, "{name}");
    }
    // The surfaces are what the themes are about: each has its own background.
    let backgrounds: Vec<_> = THEMES
        .iter()
        .map(|(_, theme, _)| theme.colors.background_primary)
        .collect();
    for (index, a) in backgrounds.iter().enumerate() {
        for b in &backgrounds[index + 1..] {
            assert_ne!(a, b);
        }
    }
    // Light is light.
    let light = LIGHT.colors.background_primary;
    assert!(light.r > 0.9 && light.g > 0.9 && light.b > 0.9, "{light:?}");
}

#[test]
fn colours_round_trip_through_arrays() {
    for &(name, theme, _) in &THEMES {
        assert_eq!(
            Colors::from_array(theme.colors.to_array()),
            theme.colors,
            "{name}"
        );
    }
    assert_eq!(COLOR_NAMES.len(), COLOR_COUNT);
    assert_eq!(COLOR_NAMES[0], "--background-primary");
}

#[test]
fn with_saturation_one_is_identity() {
    for &(name, theme, saturation) in &THEMES {
        assert_eq!(theme.with_saturation(&saturation, 1.0), theme, "{name}");
        // Above the range and not a number: clamped to 1, as the original clamps the slider.
        assert_eq!(theme.with_saturation(&saturation, 3.0), theme, "{name}");
        assert_eq!(
            theme.with_saturation(&saturation, f32::NAN),
            theme,
            "{name}"
        );
    }
}

#[test]
fn with_saturation_zero_is_grey() {
    for &(name, theme, saturation) in &THEMES {
        let grey = theme.with_saturation(&saturation, 0.0);
        assert_eq!(grey, theme.with_saturation(&saturation, -1.0), "{name}");
        assert_eq!(grey.colors, saturation.desaturated, "{name}");
        let flags = saturation.flags.to_array();
        let before = theme.colors.to_array();
        let after = grey.colors.to_array();
        let mut flagged = 0;
        for index in 0..COLOR_COUNT {
            let (color, original) = (after[index], before[index]);
            let token = COLOR_NAMES[index];
            assert_eq!(
                color.a, original.a,
                "{name} {token}: alpha is not saturation"
            );
            if flags[index] {
                flagged += 1;
                let spread = color.r.max(color.g).max(color.b) - color.r.min(color.g).min(color.b);
                assert!(spread < 2e-3, "{name} {token} at saturation 0: {color:?}");
            } else {
                assert_eq!(color, original, "{name} {token} is not flagged");
            }
        }
        // Most colours of every theme are greys and tints of the theme hue.
        assert!(flagged * 2 > COLOR_COUNT, "{name}: {flagged} flagged");
    }
}

#[test]
fn half_saturation_lies_between() {
    let half = DARK.with_saturation(&DARK_SATURATION, 0.5).colors;
    let one = DARK.colors;
    let zero = DARK_SATURATION.desaturated;
    let mid = |a: f32, b: f32| (a + b) / 2.0;
    let close = |a: f32, b: f32| (a - b).abs() < 1e-6;
    // `--text-link` is `hsl(...)` with the factor; its sRGB is linear in the saturation.
    let (h, o, z) = (half.text_link, one.text_link, zero.text_link);
    assert!(close(h.r, mid(o.r, z.r)) && close(h.g, mid(o.g, z.g)) && close(h.b, mid(o.b, z.b)));
    const { assert!(DARK_SATURATION.flags.text_link) };
}

#[test]
fn theme_module_exports_the_four_sets() {
    assert_eq!(flaxative_ui::theme::LIGHT, tokens::LIGHT);
    assert_eq!(flaxative_ui::theme::COAL, tokens::COAL);
    assert_eq!(flaxative_ui::theme::DARK_LEGACY, tokens::DARK_LEGACY);
    assert_eq!(flaxative_ui::theme::DARK, tokens::DARK);
}
