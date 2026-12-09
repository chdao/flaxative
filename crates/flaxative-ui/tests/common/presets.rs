//! Preset banners: a built-in banner's raster, drawn by the painter the client ships, as the
//! picture of the picture-banner layer (`nameplate::layer_on`), behind a member row of a name
//! and a status line, for the contact sheet (plan Task 5); and the `dailyuse` READY of
//! [`super::flags`] on a server that also advertises `preset_banners`, as the devserver's
//! `cosmetics_presets` scenario does, members of Forked wearing built-in banners, and their
//! rasters painted as the shell's request pass paints them (plan Task 9). Nothing here sends a
//! request.

use flaxative_core::App;
use flaxative_core::presence::CustomStatusView;
use flaxative_ui::Element;
use flaxative_ui::Local;
use flaxative_ui::screens::main;
use flaxative_ui::screens::main::member_list::{self, ROW_WIDTH, TEXT_LEFT, TextLines};
use flaxative_ui::screens::main::status_popout;
use flaxative_ui::theme::Theme;
use flaxative_ui::theme::fonts::FONT_SANS_MEDIUM;
use flaxative_ui::theme::palette;
use flaxative_ui::widgets::preset_banner::{Recipe, paint};
use flaxative_ui::widgets::{avatar, flag_banner, nameplate};
use iced::widget::image::Handle;
use iced::widget::{Stack, column, container, row, text};
use iced::{Color, Fill, Padding, Pixels, Size};
use serde_json::{Value, json};

use super::cosmetics::{DUNES, TIDE};
use super::{ADA, BOB, CHARLIE, GRACE, GUILD, LINUS, MALLORY};

/// The server's list of codes (the fork's, vendored: `fixtures/cosmetics/presets/codes.json`).
pub const CODES_JSON: &str = include_str!("../../../../fixtures/cosmetics/presets/codes.json");

/// The server's codes, in its order.
#[must_use]
pub fn server_codes() -> Vec<String> {
    serde_json::from_str(CODES_JSON).expect("codes.json")
}

/// The server's personal codes (the fork's, vendored:
/// `fixtures/cosmetics/presets/personal_codes.json`; personal presets spec 2026-12-09).
pub const PERSONAL_CODES_JSON: &str =
    include_str!("../../../../fixtures/cosmetics/presets/personal_codes.json");

/// The server's personal codes, in its order.
#[must_use]
pub fn server_personal_codes() -> Vec<String> {
    serde_json::from_str(PERSONAL_CODES_JSON).expect("personal_codes.json")
}

/// A well-formed code no build has a recipe for (a later server's addition), as the
/// `cosmetics_presets` scenario's mallory wears.
pub const UNKNOWN: &str = "zz_future";

/// Who wears which built-in banner in the preset scenes (the `cosmetics_presets` scenario's
/// Forked): ada `ocean`, relay (Bob, offline) `starfield`, grace `gold`, Linus `carbon`, and
/// mallory a code no client draws.
pub const WEARING: [(u64, &str); 5] = [
    (ADA, "ocean"),
    (BOB, "starfield"),
    (GRACE, "gold"),
    (LINUS, "carbon"),
    (MALLORY, UNKNOWN),
];
/// The flag worn beside them: charlie keeps Maryland's.
pub const FLAGS: [(u64, &str); 1] = [(CHARLIE, "US-MD")];
/// The pictures under them: ada's "Dunes" (her fallback, not drawn while her preset is),
/// mallory's "Tide" (drawn: her code has no recipe).
pub const BANNERS: [(u64, (u64, &str)); 2] = [(ADA, DUNES), (MALLORY, TIDE)];

/// The READY of [`super::flags::flags_ready`] (flag banners live, Forked's members wearing
/// `flags` and `banners`), `preset_banners` in its `gateway_features` when `capable`, and each of
/// `presets`' members of Forked wearing that built-in banner (in the payload whatever
/// `capable` says: a client without the capability must ignore it).
#[must_use]
pub fn presets_ready(
    capable: bool,
    presets: &[(u64, &str)],
    flags: &[(u64, &str)],
    banners: &[(u64, (u64, &str))],
) -> Value {
    let mut frame = super::flags::flags_ready(true, 0, flags, banners);
    let d = &mut frame["d"];
    if capable {
        d["gateway_features"]
            .as_array_mut()
            .expect("gateway_features")
            .push(json!("preset_banners"));
    }
    let guild = d["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"].as_str().and_then(|id| id.parse::<u64>().ok()) == Some(GUILD.0))
        .expect("Forked");
    for member in guild["members"].as_array_mut().expect("members") {
        let id = member["user"]["id"].as_str().unwrap_or_default().to_owned();
        if let Some((_, code)) = presets.iter().find(|(user, _)| user.to_string() == id) {
            if !member["cosmetics"].is_object() {
                member["cosmetics"] = json!({"nameplate": null, "name_font": null});
            }
            member["cosmetics"]["preset"] = json!(code);
        }
    }
    frame
}

/// Logged in on a live connection with [`presets_ready`].
#[must_use]
pub fn presets_app(
    capable: bool,
    presets: &[(u64, &str)],
    flags: &[(u64, &str)],
    banners: &[(u64, (u64, &str))],
) -> App {
    let app = super::personal::app_from(&presets_ready(capable, presets, flags, banners));
    assert!(app.flag_banners_live());
    assert_eq!(app.preset_banners_live(), capable);
    app
}

/// The preset scenes' store: [`WEARING`], [`FLAGS`] and [`BANNERS`] on a server with preset
/// banners when `capable`.
#[must_use]
pub fn scene_app(capable: bool) -> App {
    presets_app(capable, &WEARING, &FLAGS, &BANNERS)
}

/// Makes the rasters the screen draws as the shell's request pass does: the flags' (for the
/// view's theme and its opposite, [`super::flags::load_flags`]), then the presets'
/// (`media::prepare_presets`, every job run here; one art for both themes).
pub fn load_presets(app: &App, local: &mut Local) {
    super::flags::load_flags(app, local);
    let model = main::model_with(app, &local.member_list);
    main::media::prepare_presets_now(&model, app, local);
}

/// A member row of a name and one line under it: the two lines, and the row's padding
/// (`--member-list-item-padding-block: 0.25rem`).
pub const ROW_HEIGHT: f32 = 20.0 + status_popout::LINE_HEIGHT + 8.0;
/// The avatar beside the text.
const AVATAR: f32 = 32.0;
/// The row's padding on its sides (`--member-list-item-padding-inline: 0.5rem`).
const PADDING_X: f32 = 8.0;

/// `recipe` painted at the texture size of a row of `row`'s size (twice it), as the shell's
/// cache will make it.
#[must_use]
pub fn raster(recipe: &Recipe, row: Size) -> Handle {
    let (width, height) = flag_banner::texture_for_row(row);
    let pixels = paint::render(recipe, width, height)
        .unwrap_or_else(|| panic!("{} drew nothing at {width} x {height}", recipe.code));
    Handle::from_rgba(width, height, pixels)
}

/// A member row of `name` with `status` under it, as the list draws it in `theme`, over
/// `recipe`'s banner through the picture-banner layer, on `around`.
pub fn preset_row<'a, M: 'a>(
    recipe: &Recipe,
    name: &str,
    status: &str,
    theme: Theme,
    around: Color,
) -> Element<'a, M> {
    let size = Size::new(ROW_WIDTH, ROW_HEIGHT);
    let backdrop = theme.colors().background_secondary;
    let custom = CustomStatusView {
        text: Some(status.to_owned()),
        emoji: None,
        expires_at: None,
    };
    let lines = TextLines {
        name,
        name_font: FONT_SANS_MEDIUM,
        custom: Some(&custom),
        game: None,
        chip: None,
    };
    let text_width = member_list::text_extent(&lines);
    let name_text = text(name.to_owned())
        .size(16.0)
        .line_height(Pixels(20.0))
        .font(FONT_SANS_MEDIUM)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_chat),
        });
    let line = status_popout::line_view(&custom, None, |theme: &Theme| {
        theme
            .colors()
            .text_primary_muted
            .scale_alpha(status_popout::LINE_ALPHA)
    });
    let content = container(
        row![
            avatar::view_faded(avatar::Source::Default(0), AVATAR, None, backdrop, 1.0),
            column![name_text, line].width(Fill),
        ]
        .spacing(TEXT_LEFT - PADDING_X - AVATAR)
        .align_y(iced::Center),
    )
    .width(Fill)
    .padding(Padding::from([4.0, PADDING_X]));
    let picture = raster(recipe, size);
    let under = nameplate::layer_on(Some(&picture), size, text_width, &theme, 1.0, around);
    let surface = container(Stack::new().push(content).push_under(under))
        .width(ROW_WIDTH)
        .height(ROW_HEIGHT)
        .style(palette::container::secondary);
    iced::widget::themer(Some(theme), surface).into()
}
