//! Theme tokens, fonts and icons: the generated values match the Electron app's CSS, the
//! bundled fonts carry the family names the UI asks for, and every icon is a parseable SVG.

use flaxative_ui::theme::fonts::{self, FONT_MONO, FONT_SANS};
use flaxative_ui::theme::icons::{self, IconName};
use flaxative_ui::theme::palette::Theme;
use flaxative_ui::theme::tokens::DARK;
use iced::advanced::svg::Data;
use iced::theme::Base;
use iced::{Color, font};

/// CSS `hsl()` to sRGB, per CSS Color 4.
fn hsl(h: f32, s: f32, l: f32) -> Color {
    let (s, l) = (s / 100.0, l / 100.0);
    let a = s * l.min(1.0 - l);
    let f = |n: f32| {
        let k = (n + h / 30.0) % 12.0;
        l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    Color::from_rgb(f(0.0), f(8.0), f(4.0))
}

fn assert_close(actual: Color, expected: Color) {
    let close = |a: f32, b: f32| (a - b).abs() < 0.0015;
    assert!(
        close(actual.r, expected.r)
            && close(actual.g, expected.g)
            && close(actual.b, expected.b)
            && close(actual.a, expected.a),
        "{actual:?} is not {expected:?}"
    );
}

#[test]
fn gen_theme_resolves_background_primary_to_hsl_258_10_5() {
    assert_close(DARK.colors.background_primary, hsl(258.0, 10.0, 5.0));
}

#[test]
fn brand_primary_uses_fallback_hsl_242_70_55() {
    assert_close(DARK.colors.brand_primary, hsl(242.0, 70.0, 55.0));
}

#[test]
fn derived_colours_are_resolved() {
    // `--status-warning: var(--status-idle)`.
    assert_eq!(DARK.colors.status_warning, DARK.colors.status_idle);
    assert_close(DARK.colors.status_danger, hsl(1.0, 77.0, 55.0));
    // `hsla(258, 10%, 100%, 0.05)`.
    assert_close(
        DARK.colors.background_modifier_hover,
        Color::from_rgba(1.0, 1.0, 1.0, 0.05),
    );
    // `color-mix(in srgb, var(--text-link) 20%, transparent)`.
    assert_close(
        DARK.colors.markup_mention_fill,
        Color {
            a: 0.2,
            ..DARK.colors.text_link
        },
    );
}

#[test]
fn layout_constants_match_spec() {
    let layout = DARK.layout;
    assert_eq!(layout.guild_list_width, 72.0);
    assert_eq!(layout.sidebar_width, 320.0);
    assert_eq!(layout.header_height, 56.0);
    assert_eq!(layout.member_list_width, 264.0);
    assert_eq!(layout.message_avatar, 40.0);
    assert_eq!(layout.message_gutter, 12.0);
    assert_eq!(layout.message_line_height, 22.0);
    assert_eq!(layout.guild_icon, 44.0);
    assert_eq!(layout.guild_item_box, 48.0);
}

#[test]
fn radii_and_spacing_are_in_pixels() {
    assert_eq!(DARK.radii.sm, 4.0);
    assert_eq!(DARK.radii.md, 6.0);
    assert_eq!(DARK.radii.lg, 8.0);
    assert_eq!(DARK.radii.xl, 12.0);
    assert_eq!(DARK.radii.r2xl, 16.0);
    assert_eq!(DARK.spacing.s0, 0.0);
    assert_eq!(DARK.spacing.s1, 4.0);
    assert_eq!(DARK.spacing.s1_5, 6.0);
    assert_eq!(DARK.spacing.s4, 16.0);
    assert_eq!(DARK.spacing.s24, 96.0);
}

/// `name` as it is stored in a font's `name` table for the Windows platform (UTF-16BE).
fn utf16be(name: &str) -> Vec<u8> {
    name.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn fonts_load_and_include_fluxer_sans() {
    let fonts = fonts::load();
    assert!(!fonts.is_empty());
    for font in &fonts {
        // iced (cosmic-text / fontdb) loads plain sfnt containers, not WOFF2.
        assert!(
            font.starts_with(&[0x00, 0x01, 0x00, 0x00]) || font.starts_with(b"OTTO"),
            "bundled font is not a TrueType/OpenType file"
        );
    }
    let sans = utf16be("Fluxer Sans");
    let mono = utf16be("Fluxer Mono");
    let plex = utf16be("IBM Plex Sans");
    assert!(fonts.iter().any(|f| contains(f, &sans)));
    assert!(fonts.iter().any(|f| contains(f, &mono)));
    // The OFL reserves the name "Plex"; the bundled files are the fork's renamed versions.
    assert!(fonts.iter().all(|f| !contains(f, &plex)));

    assert_eq!(FONT_SANS.family, font::Family::Name("Fluxer Sans"));
    assert_eq!(FONT_MONO.family, font::Family::Name("Fluxer Mono"));
    assert_eq!(FONT_SANS.weight, font::Weight::Normal);
}

#[test]
fn every_icon_is_a_static_svg() {
    assert!(!IconName::ALL.is_empty());
    for name in IconName::ALL {
        let handle = icons::svg(*name);
        let Data::Bytes(bytes) = handle.data() else {
            panic!("{name:?} is not embedded in the binary");
        };
        let text = std::str::from_utf8(bytes).expect("icon is UTF-8");
        assert!(text.starts_with("<svg "), "{name:?}: {text}");
        assert!(text.contains("viewBox=\"0 0 256 256\""), "{name:?}");
        assert!(text.contains("<path "), "{name:?}");
        assert!(text.trim_end().ends_with("</svg>"), "{name:?}");
    }
    // Handles are cached: asking twice gives the same id, so the renderer rasterises once.
    assert_eq!(
        icons::svg(IconName::Hash).id(),
        icons::svg(IconName::Hash).id()
    );
    assert_ne!(
        icons::svg(IconName::Hash).id(),
        icons::svg(IconName::Gear).id()
    );
}

#[test]
fn theme_is_built_from_the_dark_tokens() {
    let theme = Theme::DARK;
    assert_eq!(theme.tokens(), &DARK);
    assert_eq!(theme.mode(), iced::theme::Mode::Dark);
    assert_eq!(theme.name(), "Fluxer Dark");

    let base = theme.base();
    assert_eq!(base.background_color, DARK.colors.background_primary);
    assert_eq!(base.text_color, DARK.colors.text_primary);

    let palette = theme.palette().expect("palette for iced's devtools");
    assert_eq!(palette.primary, DARK.colors.brand_primary);
    assert_eq!(palette.danger, DARK.colors.status_danger);

    // Whatever mode the OS prefers, the client has one theme.
    assert_eq!(
        <Theme as Base>::default(iced::theme::Mode::Light),
        Theme::DARK
    );
}

#[test]
fn widget_styles_use_tokens() {
    use iced::widget::{button, container, text_input};
    use iced::{Background, widget::text};

    let theme = Theme::DARK;
    let colors = &DARK.colors;

    let class = <Theme as button::Catalog>::default();
    let active = button::Catalog::style(&theme, &class, button::Status::Active);
    assert_eq!(
        active.background,
        Some(Background::Color(colors.brand_primary))
    );
    assert_eq!(active.text_color, colors.brand_primary_fill);
    assert_eq!(active.border.radius, DARK.radii.lg.into());
    let hovered = button::Catalog::style(&theme, &class, button::Status::Hovered);
    assert_eq!(
        hovered.background,
        Some(Background::Color(colors.brand_secondary))
    );

    let class = <Theme as text_input::Catalog>::default();
    let input = text_input::Catalog::style(&theme, &class, text_input::Status::Active);
    assert_eq!(
        input.background,
        Background::Color(colors.background_textarea)
    );
    assert_eq!(input.value, colors.text_primary);
    assert_eq!(input.selection, colors.text_selection);
    let focused = text_input::Catalog::style(
        &theme,
        &class,
        text_input::Status::Focused { is_hovered: false },
    );
    assert_eq!(focused.border.color, colors.border_color_focus);

    // Text and containers inherit by default.
    let class = <Theme as text::Catalog>::default();
    assert_eq!(text::Catalog::style(&theme, &class).color, None);
    let class = <Theme as container::Catalog>::default();
    assert_eq!(container::Catalog::style(&theme, &class).background, None);
}
