//! The original's component modules set colours under `:global(.theme-light)` (#1209). Each
//! test checks one rule: the light theme draws the original's light colour, and Dark, Dark
//! (legacy) and Coal draw what they drew before (the dark themes' rule).

use flaxative_ui::theme::palette::{self, Theme, mix};
use flaxative_ui::widgets::message_content::reactions::{self, Surface};
use iced::widget::{button, checkbox, radio, slider};
use iced::{Background, Color, Gradient};

/// The three themes the light rules must leave as they were.
const OTHERS: [Theme; 3] = [Theme::DARK, Theme::DARK_LEGACY, Theme::COAL];

/// The stops and angle of a linear gradient background.
fn linear(background: Background) -> Option<(f32, Vec<(f32, Color)>)> {
    match background {
        Background::Gradient(Gradient::Linear(linear)) => Some((
            linear.angle.0,
            linear
                .stops
                .iter()
                .flatten()
                .map(|stop| (stop.offset, stop.color))
                .collect(),
        )),
        Background::Color(_) => None,
    }
}

/// `Button.module.css:38-42`: the whole disabled button is at half opacity, so in Light the
/// text is half way to the page (`--background-primary`), opaque, not faded over the faded
/// fill (pale on pale).
#[test]
fn a_disabled_button_fades_its_text_towards_the_page_in_light() {
    let light = &Theme::LIGHT;
    let colors = light.colors();
    let style = palette::button::primary(light, button::Status::Disabled);
    assert_eq!(
        style.text_color,
        mix(colors.brand_primary_fill, colors.background_primary, 50.0)
    );
    assert!((style.text_color.a - 1.0).abs() < f32::EPSILON);
    let secondary = palette::button::secondary(light, button::Status::Disabled);
    assert_eq!(
        secondary.text_color,
        mix(colors.button_ghost_text, colors.background_primary, 50.0)
    );
    for theme in &OTHERS {
        let style = palette::button::primary(theme, button::Status::Disabled);
        assert_eq!(
            style.text_color,
            theme.colors().brand_primary_fill.scale_alpha(0.5)
        );
    }
}

/// `Button.module.css:141-143,153-157`: a secondary button's text is `--button-ghost-text` in
/// Light, hovered too.
#[test]
fn a_secondary_buttons_text_is_the_ghost_text_in_light() {
    let light = &Theme::LIGHT;
    for status in [button::Status::Active, button::Status::Hovered] {
        assert_eq!(
            palette::button::secondary(light, status).text_color,
            light.colors().button_ghost_text
        );
    }
    for theme in &OTHERS {
        let colors = theme.colors();
        assert_eq!(
            palette::button::secondary(theme, button::Status::Active).text_color,
            colors.button_secondary_text
        );
        assert_eq!(
            palette::button::secondary(theme, button::Status::Hovered).text_color,
            colors.button_secondary_active_text
        );
    }
}

/// `Slider.module.css:180-195`: in Light the fill is a gradient from
/// `--brand-primary-foreground` to 72 % of it with 28 % `#111`, left to right (bottom to top
/// on a vertical slider); the other themes draw the first stop of theirs.
#[test]
fn the_slider_fill_darkens_towards_its_end_in_light() {
    let light = &Theme::LIGHT;
    let foreground = light.colors().brand_primary_foreground;
    let end = mix(foreground, Color::from_rgb8(0x11, 0x11, 0x11), 28.0);
    let style = palette::slider::default(light, slider::Status::Active);
    let (angle, stops) = linear(style.rail.backgrounds.0).expect("a gradient fill");
    assert!((angle - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    assert_eq!(stops, vec![(0.0, foreground), (1.0, end)]);
    let vertical = palette::slider::vertical(light, slider::Status::Active);
    let (angle, stops) = linear(vertical.rail.backgrounds.0).expect("a gradient fill");
    assert!(angle.abs() < 1e-6);
    assert_eq!(stops, vec![(0.0, foreground), (1.0, end)]);
    for theme in &OTHERS {
        let fill = Background::Color(theme.colors().brand_primary_foreground);
        assert_eq!(
            palette::slider::default(theme, slider::Status::Active)
                .rail
                .backgrounds
                .0,
            fill
        );
        assert_eq!(
            palette::slider::vertical(theme, slider::Status::Active)
                .rail
                .backgrounds
                .0,
            fill
        );
    }
}

/// `GuildHeader.module.css:141-145`: the community's name over its banner is white; the
/// light theme draws it so (it was `--text-primary`, dark on the picture).
#[test]
fn the_community_name_over_its_banner_is_white_in_light() {
    let light = &Theme::LIGHT;
    assert_eq!(palette::guild_name(light, true), Color::WHITE);
    assert_eq!(
        palette::guild_name(light, false),
        light.colors().text_primary
    );
    for theme in &OTHERS {
        for on_banner in [false, true] {
            assert_eq!(
                palette::guild_name(theme, on_banner),
                theme.colors().text_primary
            );
        }
    }
}

/// `globals.css:332,352`: `--form-surface-background` is `--background-primary` in Light.
#[test]
fn the_form_surface_is_the_primary_background_in_light() {
    let light = &Theme::LIGHT;
    assert_eq!(
        palette::form_surface(light),
        light.colors().background_primary
    );
    assert_eq!(
        palette::container::form_surface(light).background,
        Some(light.colors().background_primary.into())
    );
    for theme in &OTHERS {
        assert_eq!(
            palette::form_surface(theme),
            theme.colors().background_tertiary
        );
        assert_eq!(
            palette::container::form_surface(theme),
            palette::container::tertiary(theme)
        );
    }
}

/// `SettingsModalLayout.module.css:226-228`: the settings page is on `--background-primary`.
#[test]
fn the_settings_page_is_on_the_primary_background_in_light() {
    let light = &Theme::LIGHT;
    assert_eq!(
        palette::container::settings_content(light).background,
        Some(light.colors().background_primary.into())
    );
    for theme in &OTHERS {
        assert_eq!(
            palette::container::settings_content(theme),
            palette::container::secondary(theme)
        );
    }
}

/// `globals.css:249,351`: `--guilds-layout-item-bg` is 72 % `--guild-list-foreground` over
/// `--background-primary` in Light.
#[test]
fn the_rail_items_are_lighter_in_light() {
    let light = &Theme::LIGHT;
    let colors = light.colors();
    assert_eq!(
        palette::guild_item(light),
        mix(
            colors.background_primary,
            colors.guild_list_foreground,
            72.0
        )
    );
    for theme in &OTHERS {
        assert_eq!(
            palette::guild_item(theme),
            theme.colors().guild_list_foreground
        );
    }
}

/// `--brand-primary-light` → `--brand-primary-foreground` in Light (upload progress, members
/// page progress, thread chip count, badge caption, add-friend icon, forum unread label,
/// selected tab, media bars and rate, drop lines); `TimelineList.module.css:32-34` →
/// `--brand-primary`.
#[test]
fn the_brand_accent_is_the_strong_brand_in_light() {
    let light = &Theme::LIGHT;
    assert_eq!(
        palette::brand_accent(light),
        light.colors().brand_primary_foreground
    );
    assert_eq!(palette::timeline_dot(light), light.colors().brand_primary);
    assert_ne!(
        palette::brand_accent(light),
        light.colors().brand_primary_light
    );
    for theme in &OTHERS {
        assert_eq!(
            palette::brand_accent(theme),
            theme.colors().brand_primary_light
        );
        assert_eq!(
            palette::timeline_dot(theme),
            theme.colors().brand_primary_light
        );
    }
}

/// `UploadDropModal.module.css:118-125`.
#[test]
fn the_upload_status_indicator_is_the_brand_in_light() {
    let light = &Theme::LIGHT;
    assert_eq!(
        palette::upload_status_active(light),
        (
            light.colors().brand_primary,
            light.colors().brand_primary_fill
        )
    );
    for theme in &OTHERS {
        let colors = theme.colors();
        assert_eq!(
            palette::upload_status_active(theme),
            (colors.brand_primary_light, colors.brand_primary_light_fill)
        );
    }
}

/// `ContextMenu.module.css:41-43` and the popouts': `rgb(0 0 0 / 0.14)` in Light, 0.24 else.
#[test]
fn popout_shadows_are_lighter_in_light() {
    assert!((palette::popout_shadow(&Theme::LIGHT).color.a - 0.14).abs() < 1e-6);
    for theme in &OTHERS {
        let shadow = palette::popout_shadow(theme);
        assert!((shadow.color.a - 0.24).abs() < 1e-6);
        assert_eq!(shadow.offset, iced::Vector::new(0.0, 8.0));
        assert!((shadow.blur_radius - 16.0).abs() < f32::EPSILON);
    }
}

/// `ThreadWelcomeSection.module.css:26-28`.
#[test]
fn the_welcome_icon_disc_is_lighter_in_light() {
    let light = &Theme::LIGHT;
    let colors = light.colors();
    assert_eq!(
        palette::welcome_icon(light),
        mix(
            colors.background_primary,
            colors.guild_list_foreground,
            55.0
        )
    );
    for theme in &OTHERS {
        assert_eq!(
            palette::welcome_icon(theme),
            theme.colors().guild_list_foreground
        );
    }
}

/// `KeybindHint.module.css:43-46`: dark keys under `--text-on-dark` in Light.
#[test]
fn keybind_hints_are_dark_keys_in_light() {
    let light = &Theme::LIGHT;
    assert_eq!(
        palette::keybind_hint(light),
        (
            Color::from_rgb(0.18, 0.18, 0.18),
            light.colors().text_on_dark
        )
    );
    for theme in &OTHERS {
        let colors = theme.colors();
        assert_eq!(
            palette::keybind_hint(theme),
            (colors.background_secondary, colors.text_secondary)
        );
    }
}

/// `EmbedCard.module.css:180-187`: the skeleton is `rgb(209 213 219)` in Light.
#[test]
fn the_embed_skeleton_is_pale_in_light() {
    assert_eq!(
        palette::embed_skeleton(&Theme::LIGHT),
        Color::from_rgb8(209, 213, 219)
    );
    for theme in &OTHERS {
        assert_eq!(palette::embed_skeleton(theme), palette::GRAY_600);
    }
}

/// `ChannelItem.module.css:392-429`: categories, their caret and "+" in `--text-primary`, a
/// channel's icon at rest in `--text-tertiary`.
#[test]
fn the_channel_list_follows_the_light_block_in_light() {
    let light = &Theme::LIGHT;
    let colors = light.colors();
    assert_eq!(palette::channel_item::category(light), colors.text_primary);
    assert_eq!(
        palette::channel_item::create_button(light, false),
        colors.text_primary
    );
    assert_eq!(
        palette::channel_item::icon_at_rest(light),
        colors.text_tertiary
    );
    for theme in &OTHERS {
        let colors = theme.colors();
        assert_eq!(
            palette::channel_item::category(theme),
            colors.text_tertiary_muted
        );
        assert_eq!(
            palette::channel_item::create_button(theme, false),
            colors.text_tertiary_muted
        );
        assert_eq!(
            palette::channel_item::create_button(theme, true),
            colors.text_primary
        );
        assert_eq!(
            palette::channel_item::icon_at_rest(theme),
            colors.text_tertiary_muted
        );
    }
}

/// `Checkbox.module.css:37-39` and `RadioGroup.module.css:16-21`: darker rings in Light.
#[test]
fn checkboxes_and_radios_have_the_darker_rings_in_light() {
    let light = &Theme::LIGHT;
    let colors = light.colors();
    let ring = mix(colors.text_secondary, Color::BLACK, 30.0);
    let chosen = mix(colors.brand_primary_foreground, colors.text_primary, 15.0);
    let unchecked = checkbox::Status::Active { is_checked: false };
    assert_eq!(
        palette::checkbox::default(light, unchecked).border.color,
        ring
    );
    let idle = |is_selected| radio::Status::Active { is_selected };
    assert_eq!(
        palette::radio::default(light, idle(false)).border_color,
        ring
    );
    assert_eq!(
        palette::radio::default(light, idle(true)).border_color,
        chosen
    );
    assert_eq!(palette::radio_ring(light, false, Color::WHITE), ring);
    assert_eq!(palette::radio_ring(light, true, Color::WHITE), chosen);
    for theme in &OTHERS {
        let colors = theme.colors();
        assert_eq!(
            palette::checkbox::default(theme, unchecked).border.color,
            colors.text_tertiary_secondary
        );
        assert_eq!(
            palette::radio::default(theme, idle(false)).border_color,
            colors.text_tertiary_secondary
        );
        assert_eq!(
            palette::radio::default(theme, idle(true)).border_color,
            colors.brand_primary
        );
        assert_eq!(palette::radio_ring(theme, true, Color::WHITE), Color::WHITE);
    }
}

/// `MessageReactions.module.css:95-118` and `Forum.module.css:766-770`.
#[test]
fn reaction_pills_are_brand_tinted_in_light() {
    let light = &Theme::LIGHT;
    let colors = light.colors();
    let (pale, secondary) = (colors.brand_primary_light, colors.background_secondary);
    let rest = reactions::pill_style_in(light, false, false, Surface::Message);
    assert_eq!(rest.background, mix(secondary, pale, 6.0));
    assert_eq!(rest.border, mix(secondary, pale, 10.0));
    assert_eq!(rest.text, colors.text_tertiary);
    let hovered = reactions::pill_style_in(light, false, true, Surface::Message);
    assert_eq!(hovered.background, mix(secondary, pale, 8.0));
    assert_eq!(hovered.border, mix(secondary, colors.brand_primary, 12.0));
    let mine = reactions::pill_style_in(light, true, true, Surface::Message);
    assert_eq!(mine.border, colors.brand_primary_foreground);
    assert_eq!(mine.background, colors.brand_tint_hover);
    let card = reactions::pill_style_in(light, false, false, Surface::Card);
    assert_eq!(card.background, mix(colors.background_primary, pale, 6.0));
    assert_eq!(card.text, colors.text_primary);
    for theme in &OTHERS {
        for (me, hovered, surface) in [
            (false, false, Surface::Message),
            (false, true, Surface::Message),
            (true, false, Surface::Message),
            (true, true, Surface::Message),
            (false, false, Surface::Card),
        ] {
            assert_eq!(
                reactions::pill_style_in(theme, me, hovered, surface),
                reactions::pill_style_on(theme.colors(), me, hovered, surface)
            );
        }
    }
}

/// `ActionToolbar.module.css:9-10,29-31`: the toolbar's shadow is 0.1 in Light, 0.18 else.
#[test]
fn the_action_toolbar_shadow_is_lighter_in_light() {
    assert!((palette::action_toolbar_shadow(&Theme::LIGHT).color.a - 0.1).abs() < 1e-6);
    for theme in &OTHERS {
        let shadow = palette::action_toolbar_shadow(theme);
        assert!((shadow.color.a - 0.18).abs() < 1e-6);
        assert_eq!(shadow.offset, iced::Vector::new(0.0, 6.0));
        assert!((shadow.blur_radius - 14.0).abs() < f32::EPSILON);
    }
}

/// `AssetSourceModal.module.css:63-70`: the image source picker's icon, its disc and the
/// hovered card's border are `--brand-primary` in Light, `--brand-primary-light` elsewhere.
#[test]
fn the_image_source_picker_uses_the_strong_brand_in_light() {
    let light = &Theme::LIGHT;
    assert_eq!(
        palette::asset_source_accent(light),
        light.colors().brand_primary
    );
    for theme in &OTHERS {
        assert_eq!(
            palette::asset_source_accent(theme),
            theme.colors().brand_primary_light
        );
    }
}

/// `VoiceMessagePlayer.module.css:90-92` (the fork): a voice message's played bars are
/// `--brand-primary-foreground` in Light; the dark themes keep what they drew.
#[test]
fn played_voice_bars_use_the_brand_foreground_in_light() {
    let light = &Theme::LIGHT;
    assert_eq!(
        palette::voice_bar_played(light),
        light.colors().brand_primary_foreground
    );
    for theme in &OTHERS {
        assert_eq!(
            palette::voice_bar_played(theme),
            theme.colors().brand_primary
        );
    }
}
