//! Built-in name banners behind member rows (preset banners plan Task 9; spec §5.4, §6.1 to
//! §6.3, §7.1): the catalogue is the server's list, the raster cache and its bounds, the row's
//! precedence (a ready flag, else a ready preset, else the picture banner), what a row draws
//! for a code without a recipe or a raster not painted yet, that nothing changes without the
//! capability, that a still preset layer is a picture layer, and the name's contrast over the
//! twenty on the drawn pixels. Motion (plan Task 11; spec §5.3, §6.4): it follows the banner
//! gates, starts from the still, draws the still on the software renderer, after a pipeline
//! failure and under `FLUXER_NO_FLAG_WAVE`, runs the clock only while something moves, and
//! leaves the flags' wave as it was. The wgpu tests say so and pass when the machine has no
//! wgpu adapter.

use flaxative_core::App;
use flaxative_ui::Local;
use flaxative_ui::screens::main::member_list::{self, ListKind, TextLines};
use flaxative_ui::screens::main::{self, media, status_popout};
use flaxative_ui::theme::Theme;
use flaxative_ui::theme::fonts::FONT_SANS_MEDIUM;
use flaxative_ui::widgets::nameplate;
use flaxative_ui::widgets::preset_banner::catalogue::{self, Base, Finish, Group, MotionKind};
use flaxative_ui::widgets::preset_banner::catalogue::{Overlay, Pattern, Recipe, Stop};
use flaxative_ui::widgets::preset_banner::raster::{
    self, Done, Key, MAX_CACHE_BYTES, MAX_IN_FLIGHT, MAX_TEXTURES, SLACK,
};
use flaxative_ui::widgets::preset_banner::{self, Cache, Lookup, Motion, PresetCode};
use iced::{Color, Size};

mod common;
use common::flags::row;
use common::presets::{self as presets, UNKNOWN, load_presets, presets_app, scene_app};
use common::{ADA, BOB, CHARLIE, GRACE, LINUS, MALLORY};

fn code(text: &str) -> PresetCode {
    PresetCode::new(text).expect("code")
}

/// The preset scene, its rasters painted as the shell's request pass paints them.
fn scene(capable: bool) -> (App, Local) {
    let app = scene_app(capable);
    let mut local = Local::default();
    load_presets(&app, &mut local);
    (app, local)
}

fn plain_texture() -> (u32, u32) {
    preset_banner::texture_for_row(Size::new(
        member_list::ROW_WIDTH,
        member_list::PLAIN_ROW_HEIGHT,
    ))
}

/// The catalogue is the server's list (Review Focus 4): the twenty codes of the vendored
/// `codes.json`, in its order; unique names; the three groups in order.
#[test]
fn the_catalogue_is_the_servers_list() {
    let server = presets::server_codes();
    let all = catalogue::all();
    let codes: Vec<&str> = all.iter().map(|recipe| recipe.code).collect();
    assert_eq!(codes, server);
    for code in &server {
        assert!(PresetCode::new(code).is_some(), "{code}");
        assert_eq!(
            catalogue::get(code).map(|recipe| recipe.code),
            Some(code.as_str())
        );
    }
    let mut names: Vec<&str> = all.iter().map(|recipe| recipe.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), server.len(), "the names are not unique");
    let groups: Vec<Group> = all.iter().map(|recipe| recipe.group).collect();
    let expected: Vec<Group> = std::iter::repeat_n(Group::Gradient, 7)
        .chain(std::iter::repeat_n(Group::Pattern, 7))
        .chain(std::iter::repeat_n(Group::Tone, 6))
        .collect();
    assert_eq!(groups, expected, "the three groups, in order");
    let grouped: Vec<(Group, Vec<&str>)> = catalogue::groups()
        .into_iter()
        .map(|(group, recipes)| (group, recipes.iter().map(|r| r.code).collect()))
        .collect();
    assert_eq!(grouped[0], (Group::Gradient, codes[..7].to_vec()));
    assert_eq!(grouped[1], (Group::Pattern, codes[7..14].to_vec()));
    assert_eq!(grouped[2], (Group::Tone, codes[14..].to_vec()));
}

/// The personal recipes are the server's personal list (personal presets spec 2026-12-09): the
/// codes of the vendored `personal_codes.json`, in its order, each found by `get`, none of
/// them shared.
#[test]
fn the_personal_recipes_are_the_servers_personal_list() {
    let server = presets::server_personal_codes();
    let codes: Vec<&str> = catalogue::personal()
        .iter()
        .map(|recipe| recipe.code)
        .collect();
    assert_eq!(codes, server);
    let shared = presets::server_codes();
    for code in &server {
        assert!(PresetCode::new(code).is_some(), "{code}");
        assert_eq!(
            catalogue::get(code).map(|recipe| (recipe.code, recipe.group)),
            Some((code.as_str(), Group::Personal))
        );
        assert!(!shared.contains(code), "{code} is shared too");
    }
}

/// The scene's rows: ada, relay, grace and Linus draw their preset, charlie his flag, and
/// mallory's code without a recipe is `Unknown`: her row draws her picture banner ("Tide"),
/// and no job is made for it.
#[test]
fn an_unknown_code_is_unknown_and_draws_the_banner() {
    let (app, local) = scene(true);
    for (user, wearing) in [
        (ADA, "ocean"),
        (BOB, "starfield"),
        (GRACE, "gold"),
        (LINUS, "carbon"),
    ] {
        let member = row(&app, user);
        assert_eq!(
            member.cosmetics.as_ref().and_then(|c| c.preset),
            Some(code(wearing))
        );
        match member_list::row_preset(&member, ListKind::Community, &local.media) {
            Some(Lookup::Ready(banner)) => assert_eq!(banner.recipe.code, wearing),
            other => panic!("{wearing}: {other:?}"),
        }
    }
    let mallory = row(&app, MALLORY);
    assert_eq!(
        member_list::row_preset(&mallory, ListKind::Community, &local.media),
        Some(Lookup::Unknown)
    );
    assert!(
        mallory
            .cosmetics
            .as_ref()
            .and_then(|c| c.banner.as_ref())
            .is_some(),
        "the fallback"
    );
    let model = main::model_with(&app, &local.member_list);
    let wanted = media::presets_wanted(&model, &app, &local);
    assert!(
        wanted.iter().all(|key| key.0 != code(UNKNOWN)),
        "no job for it"
    );
    // charlie's flag draws; no preset is asked for him.
    let charlie = row(&app, CHARLIE);
    assert!(matches!(
        member_list::row_flag(&charlie, ListKind::Community, &local.media),
        Some(flaxative_ui::widgets::flag_banner::Lookup::Ready(_))
    ));
    assert_eq!(
        member_list::row_preset(&charlie, ListKind::Community, &local.media),
        None
    );
    // The cache knows no recipe for it either way.
    assert_eq!(
        Cache::default().lookup(&code(UNKNOWN), plain_texture()),
        Lookup::Unknown
    );
}

/// Before the raster is painted the row is `Pending` and keeps its picture banner (ada's
/// "Dunes"); the pass only hands out jobs.
#[test]
fn a_pending_raster_draws_the_banner() {
    let app = scene_app(true);
    let mut local = Local::default();
    common::flags::load_flags(&app, &mut local);
    let model = main::model_with(&app, &local.member_list);
    let jobs = media::prepare_presets(&model, &app, &mut local);
    assert!(!jobs.is_empty());
    assert!(
        local.media.presets.is_empty(),
        "nothing painted during the pass"
    );
    let ada = row(&app, ADA);
    assert_eq!(
        member_list::row_preset(&ada, ListKind::Community, &local.media),
        Some(Lookup::Pending)
    );
    assert!(
        ada.cosmetics
            .as_ref()
            .and_then(|c| c.banner.as_ref())
            .is_some()
    );
    for job in jobs {
        local.media.presets.finish(job.run());
    }
    assert!(matches!(
        member_list::row_preset(&ada, ListKind::Community, &local.media),
        Some(Lookup::Ready(_))
    ));
}

/// Without the capability, rows are today's (Review Focus 1): a payload carrying presets
/// gives no row a preset and asks for no raster; and the models of the existing member list
/// scenes (banners, flags) carry none and ask for none.
#[test]
fn rows_without_the_capability_are_unchanged() {
    let (app, local) = scene(false);
    let model = main::model_with(&app, &local.member_list);
    for member in model.members.as_ref().expect("the member list").members() {
        assert!(
            member.cosmetics.as_ref().is_none_or(|c| c.preset.is_none()),
            "{:?}",
            member.user_id
        );
        assert_eq!(
            member_list::row_preset(member, ListKind::Community, &local.media),
            None
        );
    }
    assert!(media::presets_wanted(&model, &app, &local).is_empty());
    assert!(local.media.presets.is_empty(), "no raster made");
    assert_eq!(local.media.presets.started(), 0);
    // ada's row is her banner row, as before.
    assert!(row(&app, ADA).cosmetics.and_then(|c| c.banner).is_some());

    // The flag scenes and the banner scenes, as they are.
    let flags = common::flags::flags_app(
        true,
        0,
        &common::flags::WEARING,
        &[(ADA, common::cosmetics::DUNES)],
    );
    let banners = common::cosmetics::cosmetics_app(&[(ADA, common::cosmetics::DUNES)]);
    for app in [flags, banners] {
        let mut local = Local::default();
        load_presets(&app, &mut local);
        let model = main::model_with(&app, &local.member_list);
        assert!(
            model
                .members
                .as_ref()
                .expect("the member list")
                .members()
                .all(|member| member.cosmetics.as_ref().is_none_or(|c| c.preset.is_none()))
        );
        assert!(media::presets_wanted(&model, &app, &local).is_empty());
        assert_eq!(local.media.presets.started(), 0);
    }
}

/// A payload with both (two clients of different ages): the ready flag draws, and no preset
/// raster is asked for that row.
#[test]
fn a_row_with_a_flag_and_a_preset_draws_the_flag() {
    let app = presets_app(true, &[(ADA, "ocean")], &[(ADA, "CA")], &[]);
    let mut local = Local::default();
    load_presets(&app, &mut local);
    let ada = row(&app, ADA);
    assert!(matches!(
        member_list::row_flag(&ada, ListKind::Community, &local.media),
        Some(flaxative_ui::widgets::flag_banner::Lookup::Ready(_))
    ));
    let model = main::model_with(&app, &local.member_list);
    assert!(media::presets_wanted(&model, &app, &local).is_empty());
    // A flag without art yields to the preset.
    let app = presets_app(true, &[(ADA, "ocean")], &[(ADA, "ZZ")], &[]);
    let mut local = Local::default();
    load_presets(&app, &mut local);
    assert!(matches!(
        member_list::row_preset(&row(&app, ADA), ListKind::Community, &local.media),
        Some(Lookup::Ready(_))
    ));
}

/// Two members wearing one preset on rows of one height share one raster, painted once.
#[test]
fn two_members_with_one_preset_share_one_raster() {
    let app = presets_app(true, &[(ADA, "ocean"), (GRACE, "ocean")], &[], &[]);
    let mut local = Local::default();
    load_presets(&app, &mut local);
    let model = main::model_with(&app, &local.member_list);
    assert_eq!(
        media::presets_wanted(&model, &app, &local),
        vec![(code("ocean"), plain_texture().0, plain_texture().1)]
    );
    assert_eq!(local.media.presets.len(), 1);
    assert_eq!(local.media.presets.started(), 1);
    let (a, g) = (row(&app, ADA), row(&app, GRACE));
    assert_eq!(
        member_list::row_preset(&a, ListKind::Community, &local.media),
        member_list::row_preset(&g, ListKind::Community, &local.media),
    );
}

/// At most three paintings are on their way; a pass while they are hands out no more of the
/// same.
#[test]
fn at_most_three_jobs_run() {
    let mut cache = Cache::default();
    let keys: Vec<Key> = catalogue::all()
        .iter()
        .map(|recipe| (code(recipe.code), 64, 16))
        .collect();
    let jobs = cache.prepare(&keys);
    assert_eq!(jobs.len(), MAX_IN_FLIGHT);
    assert_eq!(cache.in_flight(), MAX_IN_FLIGHT);
    assert!(cache.prepare(&keys).is_empty(), "none while three run");
    let first = jobs.into_iter().next().expect("a job");
    cache.finish(first.run());
    assert_eq!(cache.prepare(&keys).len(), 1, "one more as one ends");
    assert_eq!(cache.in_flight(), MAX_IN_FLIGHT);
}

/// The cache holds the rasters wanted and its slack, never more (48 rasters, 10.7 MB at the
/// largest texture), and scrolling back to what it kept paints nothing.
#[test]
fn the_cache_stays_inside_its_bound() {
    assert_eq!(MAX_TEXTURES + SLACK, 48);
    assert_eq!(MAX_CACHE_BYTES, 48 * 464 * 120 * 4);
    const { assert!(MAX_CACHE_BYTES <= 10_700_000) };
    let mut cache = Cache::default();
    let all = catalogue::all();
    // Small textures (a pass paints them quickly); every key distinct.
    let round = |r: u32| -> Vec<Key> {
        (0..MAX_TEXTURES as u32)
            .map(|i| {
                let recipe = &all[(i as usize) % all.len()];
                (code(recipe.code), 24 + r * 40 + i, 8)
            })
            .collect()
    };
    for r in 0..3 {
        cache.prepare_now(&round(r));
        assert!(cache.len() <= MAX_TEXTURES + SLACK, "{}", cache.len());
        assert!(cache.bytes() <= MAX_CACHE_BYTES);
    }
    assert_eq!(cache.len(), MAX_TEXTURES + SLACK);
    // The last round is wanted and kept; back to it costs nothing.
    let started = cache.started();
    cache.prepare_now(&round(2));
    assert_eq!(cache.started(), started);
    // More wanted than the cap: only the first MAX_TEXTURES are.
    let many: Vec<Key> = (0..(MAX_TEXTURES as u32 + 20))
        .map(|i| (code("pearl"), 500 + i, 4))
        .collect();
    cache.prepare_now(&many);
    assert!(cache.len() <= MAX_TEXTURES + SLACK);
    assert_eq!(
        cache.lookup(&code("pearl"), (500 + MAX_TEXTURES as u32 + 5, 4)),
        Lookup::Pending,
        "past the cap: the picture banner"
    );
    // At the largest texture, the bytes stay within the bound.
    let mut big = Cache::default();
    for recipe in all.iter().take(4) {
        big.prepare_now(&[(code(recipe.code), 464, 120)]);
    }
    assert_eq!(big.bytes(), 4 * 464 * 120 * 4);
}

/// A recipe of a later build whose overlay is a number that is not one (a division by zero):
/// it paints nothing, its code is not tried again, and the row draws its picture banner.
#[test]
fn a_panicking_recipe_draws_the_banner() {
    static BROKEN: Recipe = Recipe {
        code: "ocean",
        name: "Broken",
        group: Group::Pattern,
        base: Base::Linear {
            angle: 0.0,
            stops: &[
                Stop {
                    at: 0.0,
                    color: 0x10_20_30,
                },
                Stop {
                    at: 1.0,
                    color: 0x20_30_40,
                },
            ],
        },
        overlays: &[Overlay {
            pattern: Pattern::Grid {
                pitch: 0.2,
                major_every: 4,
            },
            ink: 0xff_ff_ff,
            // What a division by zero in a later recipe makes.
            alpha: f32::NAN,
        }],
        finish: Finish {
            satin: 0.0,
            corner: 0.0,
        },
        motion: MotionKind::None,
    };
    let (width, height) = plain_texture();
    assert!(raster::rasterise(&BROKEN, width, height).is_none());
    let mut cache = Cache::default();
    let key = (code("ocean"), width, height);
    assert!(!cache.insert_recipe(key, &BROKEN));
    assert_eq!(cache.lookup(&key.0, (width, height)), Lookup::Unknown);
    for _ in 0..5 {
        assert!(cache.prepare(&[key]).is_empty(), "not tried again");
    }
    // A job whose thread died answers likewise.
    let mut cache = Cache::default();
    let [job] = <[_; 1]>::try_from(cache.prepare(&[key])).expect("one job");
    cache.finish(Done {
        key: job.key,
        banner: None,
    });
    assert_eq!(cache.lookup(&key.0, (width, height)), Lookup::Unknown);
    // A size past the byte cap paints nothing.
    assert!(raster::rasterise(catalogue::get("ocean").expect("ocean"), 1024, 1024).is_none());
}

/// `layer` drawn alone on the list's surface by the software renderer: either a preset's or a
/// picture banner's, of a row of `size`, its text reaching `text_width`.
fn draw(
    offscreen: &mut flaxative_ui::testing::Offscreen,
    layer: flaxative_ui::Element<'static, flaxative_ui::UiMessage>,
    size: Size,
) -> image::RgbaImage {
    let element =
        iced::widget::container(layer).style(move |theme: &Theme| iced::widget::container::Style {
            background: Some(theme.colors().background_secondary.into()),
            ..Default::default()
        });
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    offscreen.render(element, (size.width as u32, size.height as u32))
}

fn raster_for(recipe: &'static Recipe, size: Size) -> preset_banner::Banner {
    let (width, height) = preset_banner::texture_for_row(size);
    raster::rasterise(recipe, width, height).expect("raster")
}

/// No `Debug` of a raster names its code (the privacy rule of `PresetCode`): a banner, a lookup
/// and a job are made for a member's row.
#[test]
fn a_rasters_debug_names_no_code() {
    let recipe = catalogue::get("synthwave").expect("synthwave");
    let banner = raster_for(recipe, Size::new(member_list::ROW_WIDTH, 40.0));
    let lookup = Lookup::Ready(banner.clone());
    let mut cache = Cache::default();
    let jobs = cache.prepare(&[(code("synthwave"), 64, 16)]);
    for text in [
        format!("{banner:?}"),
        format!("{lookup:?}"),
        format!("{jobs:?}"),
    ] {
        assert!(!text.contains("synthwave"), "{text}");
        assert!(!text.contains("Synthwave"), "{text}");
    }
}

/// A still preset layer is the picture banner's layer of the same pixels (Review Focus 3):
/// no pixel differs by more than 1 of 255, in Dark and Light, a plain row and a tall one, at
/// full and offline opacity.
#[test]
fn a_still_preset_layer_equals_a_picture_layer() {
    for theme in [Theme::DARK, Theme::LIGHT] {
        let mut offscreen = flaxative_ui::testing::Offscreen::tiny_skia().with_theme(theme);
        for (code_text, height, text_width, opacity) in [
            ("ocean", member_list::PLAIN_ROW_HEIGHT, 120.0, 1.0),
            ("starfield", 62.0, 180.0, 1.0),
            ("gold", member_list::PLAIN_ROW_HEIGHT, 90.0, 0.3),
        ] {
            let size = Size::new(member_list::ROW_WIDTH, height);
            let banner = raster_for(catalogue::get(code_text).expect("recipe"), size);
            let preset = draw(
                &mut offscreen,
                preset_banner::layer(&banner, size, text_width, &theme, opacity, Motion::Still),
                size,
            );
            let picture = draw(
                &mut offscreen,
                nameplate::layer(Some(&banner.handle), size, text_width, &theme, opacity),
                size,
            );
            let most = preset
                .pixels()
                .zip(picture.pixels())
                .flat_map(|(a, b)| a.0.iter().zip(b.0).map(|(x, y)| x.abs_diff(y)))
                .max()
                .unwrap_or(0);
            assert!(most <= 1, "{code_text} in {:?}: {most}", theme.id());
            // And the art shows at the row's right end.
            let surface = theme.colors().background_secondary.into_rgba8();
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let right = preset
                .get_pixel(member_list::ROW_WIDTH as u32 - 20, (height / 2.0) as u32)
                .0;
            assert_ne!(&right[..3], &surface[..3], "{code_text}: nothing drawn");
        }
    }
}

mod contrast {
    use iced::Color;

    fn linear(channel: f32) -> f32 {
        if channel <= 0.040_45 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    }

    fn luminance(color: Color) -> f32 {
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    pub fn ratio(a: Color, b: Color) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// `top` at `alpha` over `under`, straight.
    pub fn over(top: Color, alpha: f32, under: Color) -> Color {
        let mix = |t: f32, u: f32| t * alpha + u * (1.0 - alpha);
        Color::from_rgb(
            mix(top.r, under.r),
            mix(top.g, under.g),
            mix(top.b, under.b),
        )
    }
}

/// The worst status-line contrast each preset gives (spec §5.4: not held to 4.5:1, as for
/// picture banners, but recorded so that it cannot get worse unnoticed), measured as drawn by
/// the software renderer, 2026-12-08: (code, Dark, Light). The name is above 4.5:1 over all
/// twenty in both themes; the status line, not held to it, stays above the worst picture
/// banners give it (2.91:1 in Dark, 2.00:1 in Light, `tests/member_list_banners.rs`).
const STATUS_MEASURED: &[(&str, f32, f32)] = &[
    ("borealis", 7.03, 2.23),
    ("sunset", 6.45, 2.30),
    ("ocean", 6.09, 2.23),
    ("ember", 7.86, 2.13),
    ("forest", 7.16, 2.25),
    ("dusk", 6.57, 2.40),
    ("grape", 7.17, 2.21),
    ("carbon", 7.36, 2.20),
    ("blueprint", 6.52, 2.33),
    ("halftone", 6.46, 2.19),
    ("awning", 6.38, 2.36),
    ("starfield", 4.13, 2.11),
    ("topo", 6.41, 2.27),
    ("synthwave", 6.15, 2.15),
    ("graphite", 7.36, 2.29),
    ("crimson", 7.68, 2.17),
    ("cobalt", 7.38, 2.22),
    ("emerald", 6.98, 2.28),
    ("gold", 5.16, 2.54),
    ("pearl", 3.78, 3.18),
];

/// The name keeps 4.5:1 over every preset (Review Focus 3), on the drawn pixels, at the start,
/// the middle and the end of its extent, in Dark and Light, for the twenty: a row of a name and
/// a status line, as the contact sheet's. The status line's worst is checked against
/// [`STATUS_MEASURED`].
#[test]
fn every_preset_keeps_the_name_at_4_5_to_1() {
    const MARGIN: f32 = 0.03;
    // The bundled fonts, loaded as a window loads them, before anything is measured.
    let mut offscreen = flaxative_ui::testing::Offscreen::tiny_skia();
    let custom = flaxative_core::presence::CustomStatusView {
        text: Some("out for lunch, back at two".to_owned()),
        emoji: None,
        expires_at: None,
    };
    let lines = TextLines {
        name: "Charlie",
        name_font: FONT_SANS_MEDIUM,
        custom: Some(&custom),
        game: None,
        chip: None,
    };
    let extent = member_list::text_extent(&lines);
    let name_extent = member_list::text_extent(&TextLines {
        custom: None,
        ..lines
    });
    let size = Size::new(member_list::ROW_WIDTH, presets::ROW_HEIGHT);
    // The name's line and the status line, top to bottom, inside the row's 4 px padding.
    let name_band = 4..24u32;
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let status_band = 24..(24.0 + status_popout::LINE_HEIGHT) as u32;
    let mut failures = Vec::new();
    let mut table = Vec::new();
    for recipe in catalogue::all() {
        let banner = raster_for(recipe, size);
        let mut status_worst = [f32::INFINITY; 2];
        for (index, theme) in [Theme::DARK, Theme::LIGHT].into_iter().enumerate() {
            offscreen.set_theme(theme);
            let image = draw(
                &mut offscreen,
                preset_banner::layer(&banner, size, extent, &theme, 1.0, Motion::Still),
                size,
            );
            let colors = theme.colors();
            let name = colors.text_chat;
            let status = colors.text_primary_muted;
            let start = member_list::TEXT_LEFT;
            for (line, reach, band) in [
                ("name", name_extent, name_band.clone()),
                ("status", extent, status_band.clone()),
            ] {
                for x in [start, (start + reach) / 2.0, reach - 1.0] {
                    for y in band.clone() {
                        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                        let pixel = image.get_pixel(x as u32, y).0;
                        let under = Color::from_rgb8(pixel[0], pixel[1], pixel[2]);
                        if line == "name" {
                            let ratio = contrast::ratio(name, under);
                            if ratio < nameplate::MIN_CONTRAST {
                                failures.push(format!(
                                    "{} in {:?} at ({x}, {y}): {ratio:.2}:1",
                                    recipe.code,
                                    theme.id()
                                ));
                            }
                        } else {
                            let alpha = status.a * status_popout::LINE_ALPHA;
                            let ratio =
                                contrast::ratio(contrast::over(status, alpha, under), under);
                            status_worst[index] = status_worst[index].min(ratio);
                        }
                    }
                }
            }
        }
        eprintln!(
            "(\"{}\", {:.2}, {:.2}),",
            recipe.code, status_worst[0], status_worst[1]
        );
        table.push((recipe.code, status_worst));
    }
    assert!(failures.is_empty(), "{failures:#?}");
    let mut missing = Vec::new();
    for (code_text, worst) in table {
        match STATUS_MEASURED.iter().find(|m| m.0 == code_text) {
            Some(&(_, dark, light)) => {
                assert!(
                    worst[0] >= dark - MARGIN,
                    "{code_text} Dark status: {:.2}:1, measured {dark:.2}:1",
                    worst[0]
                );
                assert!(
                    worst[1] >= light - MARGIN,
                    "{code_text} Light status: {:.2}:1, measured {light:.2}:1",
                    worst[1]
                );
            }
            None => missing.push(code_text),
        }
    }
    assert!(missing.is_empty(), "not measured: {missing:?}");
}

// Motion (plan Task 11; spec §5.3, §6.4; Review Focus 3 and 5).

/// The preset layer alone of `banner` in a plain row, its text reaching 60 px, drawn by
/// `offscreen` at `motion`.
fn moving_pixels(
    offscreen: &mut flaxative_ui::testing::Offscreen,
    banner: &preset_banner::Banner,
    motion: Motion,
) -> image::RgbaImage {
    let theme = offscreen.theme();
    let size = Size::new(member_list::ROW_WIDTH, member_list::PLAIN_ROW_HEIGHT);
    draw(
        offscreen,
        preset_banner::layer(banner, size, 60.0, &theme, 1.0, motion),
        size,
    )
}

fn plain_raster(code_text: &str) -> preset_banner::Banner {
    raster_for(
        catalogue::get(code_text).expect("recipe"),
        Size::new(member_list::ROW_WIDTH, member_list::PLAIN_ROW_HEIGHT),
    )
}

/// The most two pictures differ by in a channel.
fn most_difference(a: &image::RgbaImage, b: &image::RgbaImage) -> u8 {
    a.pixels()
        .zip(b.pixels())
        .flat_map(|(p, q)| p.0.iter().zip(q.0).map(|(x, y)| x.abs_diff(y)))
        .max()
        .unwrap_or(0)
}

/// A test that needs a GPU says so loudly when there is none.
fn gpu_or_skip(test: &str) -> Option<flaxative_ui::testing::Offscreen> {
    let offscreen = flaxative_ui::testing::Offscreen::try_wgpu();
    if offscreen.is_none() {
        eprintln!("\n*** SKIPPED {test}: no wgpu adapter; the GPU motion was NOT tested ***\n");
    }
    offscreen
}

/// On the GPU, a preset moving at ramp 0 is the still within 1 of 255 (Review Focus 5: no jump
/// when the hover starts), and later in the loop it moves. Skipped without a wgpu adapter.
#[test]
fn ramp_zero_is_the_still_on_the_gpu() {
    let Some(mut offscreen) = gpu_or_skip("ramp_zero_is_the_still_on_the_gpu") else {
        return;
    };
    for code_text in ["sunset", "ocean", "starfield"] {
        let banner = plain_raster(code_text);
        let still = moving_pixels(&mut offscreen, &banner, Motion::Still);
        let start = moving_pixels(&mut offscreen, &banner, Motion::Moving { since: 0.0 });
        let most = most_difference(&still, &start);
        assert!(most <= 1, "{code_text}: ramp 0 differs by {most}");
        assert!(preset_banner::motion::available(), "drawn on the GPU");
        let later = moving_pixels(&mut offscreen, &banner, Motion::Moving { since: 2.7 });
        assert!(
            most_difference(&still, &later) > 2,
            "{code_text}: it moves on the GPU"
        );
    }
    assert!(!preset_banner::motion::broken());
}

/// One upload per preset, none per frame. Skipped without a wgpu adapter.
#[test]
fn one_upload_per_preset_and_none_per_frame() {
    let Some(mut offscreen) = gpu_or_skip("one_upload_per_preset_and_none_per_frame") else {
        return;
    };
    let banner = plain_raster("gold");
    let before = preset_banner::motion::uploads();
    for frame in 0..30u8 {
        let since = f32::from(frame) / 10.0;
        moving_pixels(&mut offscreen, &banner, Motion::Moving { since });
    }
    assert_eq!(preset_banner::motion::uploads() - before, 1);
}

/// The presets' GPU objects failed: every preset is drawn still, no row moves and the clock
/// does not run for one (Review Focus 5); mended, it moves again.
#[test]
fn a_broken_pipeline_draws_the_still() {
    use flaxative_ui::widgets::flag_banner::wave;
    wave::note_renderer(true);
    preset_banner::motion::set_broken(true);
    assert!(!preset_banner::motion::available());
    let (app, mut local) = scene(true);
    let ada = row(&app, ADA);
    local.media.elapsed = std::time::Duration::from_secs(10);
    local
        .media
        .hover(media::Hovered::MemberRow(fluxer_proto::Snowflake(ADA)));
    local.media.elapsed += media::BANNER_DWELL * 2;
    let banner = plain_raster("ocean");
    assert_eq!(
        member_list::row_preset_motion(&app, &local.media, &ada, &banner),
        Motion::Still
    );
    assert!(!media::preset_moving(&main::model(&app), &app, &local));
    // On a GPU, a moving layer draws the still's pixels.
    if let Some(mut offscreen) = gpu_or_skip("a_broken_pipeline_draws_the_still") {
        preset_banner::motion::set_broken(true);
        let still = moving_pixels(&mut offscreen, &banner, Motion::Still);
        let moving = moving_pixels(&mut offscreen, &banner, Motion::Moving { since: 2.0 });
        assert_eq!(still.as_raw(), moving.as_raw());
    }
    wave::note_renderer(true);
    preset_banner::motion::set_broken(false);
    assert!(matches!(
        member_list::row_preset_motion(&app, &local.media, &ada, &banner),
        Motion::Moving { .. }
    ));
    assert!(media::preset_moving(&main::model(&app), &app, &local));
}

/// The software renderer has no primitives: a moving preset is drawn as the still whatever
/// the clock, and the clock does not run for it (Review Focus 5).
#[test]
fn the_software_renderer_draws_the_still() {
    let mut offscreen = flaxative_ui::testing::Offscreen::tiny_skia();
    for code_text in ["sunset", "ocean", "starfield", "crimson"] {
        let banner = plain_raster(code_text);
        let still = moving_pixels(&mut offscreen, &banner, Motion::Still);
        for since in [0.3, 1.7, 4.2] {
            let moving = moving_pixels(&mut offscreen, &banner, Motion::Moving { since });
            assert_eq!(still.as_raw(), moving.as_raw(), "{code_text} {since}");
        }
    }
    assert!(
        !preset_banner::motion::available(),
        "the software renderer drew last"
    );
    let (app, mut local) = scene(true);
    local.media.elapsed = std::time::Duration::from_secs(10);
    local
        .media
        .hover(media::Hovered::MemberRow(fluxer_proto::Snowflake(ADA)));
    local.media.elapsed += media::BANNER_DWELL * 2;
    assert!(!media::preset_moving(&main::model(&app), &app, &local));
    assert_eq!(
        member_list::row_preset_motion(&app, &local.media, &row(&app, ADA), &plain_raster("ocean")),
        Motion::Still
    );
}

/// A preset moves under the picture banners' gates (`media::member_banner_animates`): not
/// without a hover, not before the dwell, not under reduced motion, not while the window is
/// not focused; a recipe that does not move never does; `FLUXER_NO_FLAG_WAVE=1` keeps every
/// preset still ([`the_wave_switch_keeps_presets_still`]).
#[test]
fn motion_follows_the_banner_gates() {
    use flaxative_core::{CoreEvent, UserAction};
    use std::time::Duration;
    // As after a frame drawn by the wgpu renderer.
    flaxative_ui::widgets::flag_banner::wave::note_renderer(true);
    let (mut app, mut local) = scene(true);
    let ada = row(&app, ADA);
    let ocean = plain_raster("ocean");
    let motion =
        |app: &App, local: &Local| member_list::row_preset_motion(app, &local.media, &ada, &ocean);
    // No hover.
    assert_eq!(motion(&app, &local), Motion::Still);
    local.media.elapsed = Duration::from_secs(10);
    local
        .media
        .hover(media::Hovered::MemberRow(fluxer_proto::Snowflake(ADA)));
    // Within the dwell.
    local.media.elapsed += media::BANNER_DWELL / 2;
    assert_eq!(motion(&app, &local), Motion::Still);
    // After it: moving, its time following the animation clock.
    local.media.elapsed += media::BANNER_DWELL;
    let Motion::Moving { since: first } = motion(&app, &local) else {
        panic!("not moving");
    };
    local.media.elapsed += Duration::from_millis(500);
    let Motion::Moving { since: later } = motion(&app, &local) else {
        panic!("not moving");
    };
    assert!((later - first - 0.5).abs() < 1e-3, "{first} then {later}");
    // A recipe that does not move, on the same hovered row: still.
    let crimson = plain_raster("crimson");
    assert_eq!(crimson.recipe.motion, MotionKind::None);
    assert_eq!(
        member_list::row_preset_motion(&app, &local.media, &ada, &crimson),
        Motion::Still
    );
    // The window loses the focus.
    app.apply(CoreEvent::User(UserAction::WindowFocus(false)));
    assert_eq!(motion(&app, &local), Motion::Still);
    app.apply(CoreEvent::User(UserAction::WindowFocus(true)));
    // Reduced motion (the system's, followed by default).
    media::set_system_reduced_motion(Some(true));
    assert_eq!(motion(&app, &local), Motion::Still);
    media::set_system_reduced_motion(None);
    assert!(matches!(motion(&app, &local), Motion::Moving { .. }));
    // The hover ends.
    local
        .media
        .unhover(media::Hovered::MemberRow(fluxer_proto::Snowflake(ADA)));
    assert_eq!(motion(&app, &local), Motion::Still);
}

/// `FLUXER_NO_FLAG_WAVE=1` keeps every preset still and the clock stopped. The switch is read
/// once per process, so the test runs itself again in a child with it set.
#[test]
fn the_wave_switch_keeps_presets_still() {
    use flaxative_ui::widgets::flag_banner::wave;
    if std::env::var_os(wave::NO_WAVE_ENV).is_some_and(|value| value == "1") {
        wave::note_renderer(true);
        assert!(!wave::available());
        assert!(!preset_banner::motion::available());
        let (app, mut local) = scene(true);
        local.media.elapsed = std::time::Duration::from_secs(10);
        local
            .media
            .hover(media::Hovered::MemberRow(fluxer_proto::Snowflake(ADA)));
        local.media.elapsed += media::BANNER_DWELL * 2;
        assert_eq!(
            member_list::row_preset_motion(
                &app,
                &local.media,
                &row(&app, ADA),
                &plain_raster("ocean")
            ),
            Motion::Still
        );
        assert!(!media::preset_moving(&main::model(&app), &app, &local));
        return;
    }
    let status = std::process::Command::new(std::env::current_exe().expect("this test binary"))
        .args([
            "--exact",
            "the_wave_switch_keeps_presets_still",
            "--test-threads=1",
            "--quiet",
        ])
        .env(wave::NO_WAVE_ENV, "1")
        .status()
        .expect("the child runs");
    assert!(status.success(), "the child failed: {status}");
}

/// The animation clock runs for presets only while one moves on screen: a hovered, rested row
/// wearing a recipe that moves; not before, not for a recipe that does not move, not without
/// the capability.
#[test]
fn the_clock_runs_only_while_something_moves() {
    use std::time::Duration;
    flaxative_ui::widgets::flag_banner::wave::note_renderer(true);
    let hover = |local: &mut Local, user: u64| {
        local.media.elapsed = Duration::from_secs(10);
        local
            .media
            .hover(media::Hovered::MemberRow(fluxer_proto::Snowflake(user)));
    };
    let (app, mut local) = scene(true);
    let moving = |app: &App, local: &Local| media::preset_moving(&main::model(app), app, local);
    assert!(!moving(&app, &local), "nothing hovered");
    hover(&mut local, ADA);
    assert!(!moving(&app, &local), "within the dwell");
    local.media.elapsed += media::BANNER_DWELL * 2;
    assert!(moving(&app, &local), "ocean moves on the rested row");
    // The flags' clock is not the presets': no flag waves here.
    assert!(!media::flag_waving(&main::model(&app), &app, &local));
    // Mallory's code has no recipe: her picture banner, no motion.
    hover(&mut local, MALLORY);
    local.media.elapsed += media::BANNER_DWELL * 2;
    assert!(!moving(&app, &local));

    // A recipe that does not move.
    let app = presets_app(true, &[(ADA, "crimson")], &[], &[]);
    let mut local = Local::default();
    load_presets(&app, &mut local);
    hover(&mut local, ADA);
    local.media.elapsed += media::BANNER_DWELL * 2;
    assert!(!moving(&app, &local));

    // Without the capability no row carries a preset.
    let (app, mut local) = scene(false);
    hover(&mut local, ADA);
    local.media.elapsed += media::BANNER_DWELL * 2;
    assert!(!moving(&app, &local));
}

/// The shell wakes when the rest on a row wearing a moving preset ends (`media::banner_dwell_due`,
/// which its dwell subscription follows), as it does for a flag or an animated picture banner:
/// a row with no flag and no picture banner still asks for the wake. Not for a recipe that does
/// not move, not without the capability, not while motion cannot be drawn.
#[test]
fn a_moving_preset_wakes_the_shell_when_the_rest_ends() {
    use std::time::Duration;
    flaxative_ui::widgets::flag_banner::wave::note_renderer(true);
    preset_banner::motion::set_broken(false);
    let hovered_at = Duration::from_secs(10);
    let rested = |capable: bool, code_text: &str| {
        let app = presets_app(capable, &[(ADA, code_text)], &[], &[]);
        let mut local = Local::default();
        load_presets(&app, &mut local);
        local.media.elapsed = hovered_at;
        local
            .media
            .hover(media::Hovered::MemberRow(fluxer_proto::Snowflake(ADA)));
        local.media.elapsed += media::BANNER_DWELL / 2;
        (app, local)
    };
    let due = |app: &App, local: &Local| media::banner_dwell_due(&main::model(app), app, local);

    let (app, mut local) = rested(true, "ocean");
    assert_eq!(due(&app, &local), Some(hovered_at + media::BANNER_DWELL));
    // Once the rest has ended nothing waits.
    local.media.elapsed += media::BANNER_DWELL;
    assert_eq!(due(&app, &local), None);

    // A recipe that does not move.
    let (app, local) = rested(true, "crimson");
    assert_eq!(due(&app, &local), None);

    // Without the capability no row carries a preset.
    let (app, local) = rested(false, "ocean");
    assert_eq!(due(&app, &local), None);

    // Motion cannot be drawn: the still, nothing to wake for.
    let (app, local) = rested(true, "ocean");
    preset_banner::motion::set_broken(true);
    assert_eq!(due(&app, &local), None);
    preset_banner::motion::set_broken(false);
}

/// FNV-1a, 64 bits: a hash whose value does not depend on the toolchain.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &byte| {
        (h ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Flags wave as before this work: the wave's shader and uniforms are byte for byte what they
/// were (hashes taken before plan Task 11).
#[test]
fn flag_waves_are_untouched() {
    use flaxative_ui::widgets::flag_banner::compose::Geometry;
    use flaxative_ui::widgets::flag_banner::wave;
    assert_eq!(
        fnv(wave::shader_source().as_bytes()),
        WAVE_SHADER_HASH,
        "the flag shader changed"
    );
    let geometry = Geometry {
        edge: 0.64,
        slant: 0.1,
        soft: 0.05,
        stripe: [0.05, 1.0],
    };
    let mut bytes = Vec::new();
    for (since, opacity) in [(0.0, 1.0), (0.3, 0.5), (1.7, 1.0), (5.2, 0.8)] {
        bytes.extend(wave::uniform_bytes(wave::uniform(since, opacity, geometry)));
    }
    assert_eq!(fnv(&bytes), WAVE_UNIFORM_HASH, "the flag uniform changed");
}

const WAVE_SHADER_HASH: u64 = 16_454_980_221_757_794_715;
const WAVE_UNIFORM_HASH: u64 = 10_495_807_909_362_762_297;

/// A row whose flag raster is still on its way draws its preset meanwhile (as `member_row`
/// does), so the pass asks for the preset's raster; once the flag is ready it no longer does.
#[test]
fn a_pending_flag_asks_for_the_preset() {
    let app = presets_app(true, &[(ADA, "ocean")], &[(ADA, "CA")], &[]);
    let mut local = Local::default();
    let ada = row(&app, ADA);
    assert!(matches!(
        member_list::row_flag(&ada, ListKind::Community, &local.media),
        Some(flaxative_ui::widgets::flag_banner::Lookup::Pending)
    ));
    let model = main::model_with(&app, &local.member_list);
    let wanted = media::presets_wanted(&model, &app, &local);
    assert!(
        wanted.iter().any(|(wanted, _, _)| *wanted == code("ocean")),
        "{wanted:?}"
    );
    // The flag painted: it draws, and the preset is no longer asked for.
    common::flags::load_flags(&app, &mut local);
    assert!(matches!(
        member_list::row_flag(&ada, ListKind::Community, &local.media),
        Some(flaxative_ui::widgets::flag_banner::Lookup::Ready(_))
    ));
    let model = main::model_with(&app, &local.member_list);
    assert!(media::presets_wanted(&model, &app, &local).is_empty());
}

/// A personal banner a member wears (personal presets spec 2026-12-09) draws on their row for
/// everyone, owner or not: the row's preset is its recipe, painted at the row's size.
#[test]
fn a_worn_personal_banner_draws_for_everyone() {
    let app = presets_app(true, &[(GRACE, "spacecity")], &[], &[]);
    // The viewer owns no personal banner.
    assert!(flaxative_core::selectors::cosmetics::own_personal_presets(&app).is_empty());
    let mut local = Local::default();
    load_presets(&app, &mut local);
    let grace = row(&app, GRACE);
    match member_list::row_preset(&grace, ListKind::Community, &local.media) {
        Some(Lookup::Ready(banner)) => {
            assert_eq!(banner.recipe.code, "spacecity");
            assert_eq!(banner.recipe.group, Group::Personal);
        }
        other => panic!("{other:?}"),
    }
    let model = main::model_with(&app, &local.member_list);
    assert!(
        media::presets_wanted(&model, &app, &local)
            .iter()
            .any(|key| key.0 == code("spacecity"))
    );
}
