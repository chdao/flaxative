//! Flag banners in the member list (#1528): a row draws its member's flag when they wear one
//! and the capability is live, none otherwise; the banner when the code has no art; the flag
//! waves only while the row is hovered and rested on with banners allowed to animate; the fade
//! leaves the name readable; the rasters stay within their bound however long the list.
//!
//! Every store here is on a local instance (`127.0.0.1:4567`), and no effect is carried out.
//! The wgpu tests say so and pass when the machine has no wgpu adapter.

use std::time::Duration;

use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::media::{self, Hovered};
use flaxative_ui::screens::main::member_list::ListKind;
use flaxative_ui::screens::main::{self, member_list};
use flaxative_ui::theme::Theme;
use flaxative_ui::widgets::flag_banner::{self, Lookup, Motion};
use flaxative_ui::widgets::nameplate;
use fluxer_proto::Snowflake;
use fluxer_proto::models::FlagCode;
use iced::{Color, Size};

mod common;
use common::cosmetics::DUNES;
use common::flags::{NO_ART, WEARING, flags_app, load_flags, row};
use common::{ADA, BOB, GUILD};

fn code(text: &str) -> FlagCode {
    FlagCode::new(text).expect("code")
}

/// The flag scene: every member of [`WEARING`] wearing their flag, ada also "Dunes", on a
/// server with flag banners when `capable`; the art loaded and the rasters made.
fn scene(capable: bool) -> (App, Local) {
    let app = flags_app(capable, 0, &WEARING, &[(ADA, DUNES)]);
    let mut local = Local::default();
    load_flags(&app, &mut local);
    (app, local)
}

#[test]
fn a_row_carries_the_flag_only_with_the_capability() {
    let (app, local) = scene(true);
    assert_eq!(
        row(&app, ADA).cosmetics.and_then(|c| c.flag),
        Some(code("CA"))
    );
    assert!(matches!(
        member_list::row_flag(&row(&app, ADA), ListKind::Community, &local.media),
        Some(Lookup::Ready(_))
    ));
    // Without the capability: exactly today's row, no flag drawn even though the payload
    // carries one.
    let (old, local) = scene(false);
    let ada = row(&old, ADA);
    assert!(ada.cosmetics.as_ref().is_none_or(|c| c.flag.is_none()));
    assert_eq!(
        member_list::row_flag(&ada, ListKind::Community, &local.media),
        None
    );
    assert!(local.media.flags.is_empty(), "no raster made");
}

/// A code without bundled art (one a later server could add): Bob's row falls back to his
/// banner.
#[test]
fn a_code_without_art_falls_back_to_the_banner() {
    let app = flags_app(true, 0, &[(BOB, NO_ART)], &[(BOB, DUNES)]);
    let mut local = Local::default();
    load_flags(&app, &mut local);
    let bob = row(&app, BOB);
    assert_eq!(
        member_list::row_flag(&bob, ListKind::Community, &local.media),
        Some(Lookup::NoArt)
    );
    assert!(
        bob.cosmetics.and_then(|c| c.banner).is_some(),
        "the fallback"
    );
    let (app, local) = scene(true);
    for user in [common::MALLORY, common::CHARLIE] {
        assert!(matches!(
            member_list::row_flag(&row(&app, user), ListKind::Community, &local.media),
            Some(Lookup::Ready(_))
        ));
    }
    // Before the art arrives: neither a flag nor a give-up.
    let app = flags_app(true, 0, &[(ADA, "JP")], &[]);
    let mut local = Local::default();
    let _jobs = main::media::prepare_flags(
        &main::model_with(&app, &local.member_list),
        &app,
        &mut local,
    );
    assert_eq!(
        member_list::row_flag(&row(&app, ADA), ListKind::Community, &local.media),
        Some(Lookup::Pending)
    );
}

#[test]
fn the_flag_waves_only_hovered_after_the_dwell_and_with_motion() {
    // As after a frame drawn by the wgpu renderer.
    flag_banner::wave::note_renderer(true);
    let (mut app, mut local) = scene(true);
    let ada = row(&app, ADA);
    assert_eq!(
        member_list::row_motion(&app, &local.media, &ada),
        Motion::Still
    );
    local.media.elapsed = Duration::from_secs(10);
    local.media.hover(Hovered::MemberRow(Snowflake(ADA)));
    // Within the dwell: still.
    local.media.elapsed += media::BANNER_DWELL / 2;
    assert_eq!(
        member_list::row_motion(&app, &local.media, &ada),
        Motion::Still
    );
    // After it: waving, its time following the animation clock.
    local.media.elapsed += media::BANNER_DWELL;
    let Motion::Waving { since: first } = member_list::row_motion(&app, &local.media, &ada) else {
        panic!("not waving");
    };
    local.media.elapsed += Duration::from_millis(500);
    let Motion::Waving { since: later } = member_list::row_motion(&app, &local.media, &ada) else {
        panic!("not waving");
    };
    assert!((later - first - 0.5).abs() < 1e-3, "{first} then {later}");
    assert!(media::flag_waving(&main::model(&app), &app, &local));
    // The window loses the focus: still.
    app.apply(CoreEvent::User(UserAction::WindowFocus(false)));
    assert_eq!(
        member_list::row_motion(&app, &local.media, &ada),
        Motion::Still
    );
    assert!(!media::flag_waving(&main::model(&app), &app, &local));
    app.apply(CoreEvent::User(UserAction::WindowFocus(true)));
    // Reduced motion (the system's, followed by default): still.
    media::set_system_reduced_motion(Some(true));
    assert_eq!(
        member_list::row_motion(&app, &local.media, &ada),
        Motion::Still
    );
    media::set_system_reduced_motion(None);
    // The hover ends: still, and the clock need not run.
    local.media.unhover(Hovered::MemberRow(Snowflake(ADA)));
    assert_eq!(
        member_list::row_motion(&app, &local.media, &ada),
        Motion::Still
    );
    assert!(!media::flag_waving(&main::model(&app), &app, &local));
}

/// The flag's layer alone, drawn by `offscreen`, in a 232 × 40 row whose text reaches
/// `text_width`.
fn layer_pixels(
    offscreen: &mut flaxative_ui::testing::Offscreen,
    flag: &flag_banner::Banner,
    text_width: f32,
    motion: Motion,
) -> image::RgbaImage {
    let theme = offscreen.theme();
    let row = Size::new(member_list::ROW_WIDTH, 40.0);
    let element = flag_banner::layer_on(
        flag,
        row,
        text_width,
        &theme,
        1.0,
        motion,
        theme.colors().background_secondary,
    );
    let element = iced::widget::container(element).style(move |theme: &Theme| {
        iced::widget::container::Style {
            background: Some(theme.colors().background_secondary.into()),
            ..Default::default()
        }
    });
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    offscreen.render(element, (member_list::ROW_WIDTH as u32, 40))
}

/// The banner of `code_text` for a plain row in `theme`.
fn raster_in(code_text: &str, theme: &Theme) -> flag_banner::Banner {
    let size = flag_banner::texture_for_row(Size::new(member_list::ROW_WIDTH, 40.0));
    let svg = flag_banner::art::art_for(&code(code_text)).expect("bundled art");
    let tones = flag_banner::Tones::of(theme);
    let flag = code(code_text);
    let look = flag_banner::raster::Look {
        focus: flag_banner::art::focus(&flag),
        tone: if flaxative_ui::theme::palette::is_light(theme) {
            tones.light
        } else {
            tones.dark
        },
        hash: flag_banner::raster::code_hash(&flag),
    };
    flag_banner::raster::rasterise(svg, size.0, size.1, look).expect("raster")
}

/// The banner of `code_text` for a plain row in Dark.
fn raster(code_text: &str) -> flag_banner::Banner {
    raster_in(code_text, &Theme::DARK)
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
}

/// The name keeps the banners' 4.5:1 over the banner wherever it lies: JP, CA, US, DE, FR,
/// NO (and MX, Quebec, Maryland), a short name and one reaching into the flag, in Dark and
/// Light (a white field is the hard case in Dark, a black band in Light). Measured on the drawn pixels (the
/// software renderer) under the name's line.
#[test]
fn the_name_stays_readable_over_the_flag() {
    for theme in [Theme::DARK, Theme::LIGHT] {
        let mut offscreen = flaxative_ui::testing::Offscreen::tiny_skia().with_theme(theme);
        let text = theme.colors().text_chat;
        for flag in [
            "JP", "CA", "US", "DE", "FR", "NO", "MX", "GB", "BR", "ES", "IT", "SE", "KR", "CY",
            "NP", "CA-QC", "US-MD",
        ] {
            let handle = raster_in(flag, &theme);
            for text_width in [120.0, 200.0, member_list::ROW_WIDTH - 8.0] {
                let image = layer_pixels(&mut offscreen, &handle, text_width, Motion::Still);
                let mut worst = f32::INFINITY;
                #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                for x in member_list::TEXT_LEFT as u32..text_width as u32 {
                    for y in 10..30 {
                        let pixel = image.get_pixel(x, y).0;
                        let under = Color::from_rgb8(pixel[0], pixel[1], pixel[2]);
                        worst = worst.min(contrast::ratio(text, under));
                    }
                }
                assert!(
                    worst >= nameplate::MIN_CONTRAST,
                    "{flag} in {:?}, text to {text_width}: {worst:.2}:1",
                    theme.id()
                );
            }
            // And the flag shows at the row's right end: not the list's surface there.
            let image = layer_pixels(&mut offscreen, &handle, 60.0, Motion::Still);
            let surface = theme.colors().background_secondary.into_rgba8();
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let right = image.get_pixel(member_list::ROW_WIDTH as u32 - 20, 20).0;
            assert_ne!(&right[..3], &surface[..3], "{flag}: no flag drawn");
        }
    }
}

/// The software renderer has no primitives: a waving flag is drawn as the still, whatever
/// the clock, and the animation clock does not run for it (review finding 5).
#[test]
fn the_software_renderer_draws_the_still_and_runs_no_clock() {
    let mut offscreen = flaxative_ui::testing::Offscreen::tiny_skia();
    let handle = raster("CA");
    let still = layer_pixels(&mut offscreen, &handle, 60.0, Motion::Still);
    for since in [0.3, 1.7] {
        let waving = layer_pixels(&mut offscreen, &handle, 60.0, Motion::Waving { since });
        assert_eq!(still.as_raw(), waving.as_raw(), "{since}");
    }
    assert!(
        !flag_banner::wave::available(),
        "the software renderer drew last"
    );
    // A hovered, rested row on this renderer: no clock.
    let (app, mut local) = scene(true);
    local.media.elapsed = Duration::from_secs(10);
    local.media.hover(Hovered::MemberRow(Snowflake(ADA)));
    local.media.elapsed += media::BANNER_DWELL * 2;
    assert!(!media::flag_waving(&main::model(&app), &app, &local));
}

/// The wave's GPU objects failed (or `FLUXER_NO_FLAG_WAVE`): the still, and no clock
/// (review finding 13).
#[test]
fn a_broken_wave_draws_the_still_and_runs_no_clock() {
    flag_banner::wave::note_renderer(true);
    flag_banner::wave::set_broken(true);
    let (app, mut local) = scene(true);
    local.media.elapsed = Duration::from_secs(10);
    local.media.hover(Hovered::MemberRow(Snowflake(ADA)));
    local.media.elapsed += media::BANNER_DWELL * 2;
    assert!(!flag_banner::wave::available());
    assert!(!media::flag_waving(&main::model(&app), &app, &local));
    flag_banner::wave::set_broken(false);
    assert!(media::flag_waving(&main::model(&app), &app, &local));
}

/// A test that needs a GPU says so loudly when there is none.
fn gpu_or_skip(test: &str) -> Option<flaxative_ui::testing::Offscreen> {
    let offscreen = flaxative_ui::testing::Offscreen::try_wgpu();
    if offscreen.is_none() {
        eprintln!("\n*** SKIPPED {test}: no wgpu adapter; the GPU wave was NOT tested ***\n");
    }
    offscreen
}

/// One upload per flag, none per frame: sixty frames of a waving flag upload its texture once
/// (`FlagPipeline` counts them).
#[test]
fn one_upload_per_flag_and_none_per_frame() {
    let Some(mut offscreen) = gpu_or_skip("one_upload_per_flag_and_none_per_frame") else {
        return;
    };
    let handle = raster("JP");
    let before = flag_banner::wave::uploads();
    for frame in 0..60u8 {
        let since = f32::from(frame) / 60.0;
        layer_pixels(&mut offscreen, &handle, 60.0, Motion::Waving { since });
    }
    assert_eq!(flag_banner::wave::uploads() - before, 1);
    // Another flag: one more.
    let other = raster("FR");
    for frame in 0..10u8 {
        layer_pixels(
            &mut offscreen,
            &other,
            60.0,
            Motion::Waving {
                since: f32::from(frame),
            },
        );
    }
    assert_eq!(flag_banner::wave::uploads() - before, 2);
    assert!(!flag_banner::wave::broken());
}

/// On the GPU the flag moves: two clock values, two different pictures; the hoist (the area's
/// faded left) barely, the fly (its right) the most. Skipped without a wgpu adapter.
#[test]
fn the_gpu_draws_the_wind() {
    let Some(mut offscreen) = gpu_or_skip("the_gpu_draws_the_wind") else {
        return;
    };
    let handle = raster("US");
    let still = layer_pixels(&mut offscreen, &handle, 60.0, Motion::Still);
    let start = layer_pixels(&mut offscreen, &handle, 60.0, Motion::Waving { since: 0.0 });
    let a = layer_pixels(&mut offscreen, &handle, 60.0, Motion::Waving { since: 1.0 });
    let b = layer_pixels(&mut offscreen, &handle, 60.0, Motion::Waving { since: 1.6 });
    // At its start the wave is the still (the ramp), within the GPU's rounding.
    let differ = |p: &image::RgbaImage, q: &image::RgbaImage, x0: u32, x1: u32| {
        let mut count = 0;
        for x in x0..x1 {
            for y in 0..40 {
                let (s, t) = (p.get_pixel(x, y).0, q.get_pixel(x, y).0);
                if (0..3).any(|i| s[i].abs_diff(t[i]) > 24) {
                    count += 1;
                }
            }
        }
        count
    };
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let width = member_list::ROW_WIDTH as u32;
    assert!(
        differ(&still, &start, 0, width) < 40,
        "the wave starts from the still"
    );
    let fly = differ(&a, &b, width - 40, width);
    assert!(fly > 100, "the fly moves: {fly} pixels changed");
}

/// Forked grown by `count` members wearing flags, each the next code of the list (every code
/// has bundled art).
fn big_list_app(count: u64) -> App {
    use common::flags::flags_ready;
    use flaxative_ui::widgets::flag_banner::art::COUNTRIES;
    const BASE: u64 = 1_557_000_000_000_000_000;
    let mut frame = flags_ready(true, 0, &[], &[]);
    let guild = frame["d"]["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"].as_str().and_then(|id| id.parse::<u64>().ok()) == Some(GUILD.0))
        .expect("Forked");
    let mut members = Vec::new();
    for n in 1..=count {
        let user = serde_json::json!({
            "id": (BASE + n).to_string(), "username": format!("member{n:05}"),
            "discriminator": "0000", "global_name": format!("Member {n:05}"),
            "avatar": null, "avatar_color": null, "bot": false, "system": false, "flags": 0,
        });
        #[expect(clippy::cast_possible_truncation, reason = "a few thousand")]
        let flag = COUNTRIES[n as usize % COUNTRIES.len()]
            .code
            .as_str()
            .to_owned();
        members.push(serde_json::json!({
            "user": user, "roles": [], "joined_at": "2026-10-02T18:04:11.000Z",
            "mute": false, "deaf": false,
            "cosmetics": {"nameplate": null, "name_font": null, "flag": flag},
        }));
    }
    guild["members"]
        .as_array_mut()
        .expect("members")
        .extend(members);
    guild["member_count"] = serde_json::json!(count + 8);
    common::personal::app_from(&frame)
}

/// The member rows within `viewport` (not the screen above and below it).
fn on_screen(app: &App, viewport: member_list::MemberViewport) -> Vec<main::MemberModel> {
    let mut list = member_list::State::default();
    list.scrolled(viewport);
    let model = main::model_with(app, &list);
    let Some(main::Members::Community(list)) = model.members else {
        panic!("the community's member list");
    };
    let (first, last) = list.metrics(false).visible(viewport);
    list.members()
        .filter(|(row, _)| (first..=last).contains(row))
        .map(|(_, member)| member.clone())
        .collect()
}

/// A tall window whose rows near the viewport wear more than 48 different flags: every row
/// on screen has its flag (the nearest are asked for first), and the rasters stay within the
/// cap and its slack (review finding 3).
#[test]
fn rows_on_screen_keep_their_flags_past_the_cap() {
    let app = big_list_app(400);
    let mut local = Local::default();
    let viewport = member_list::MemberViewport {
        offset_y: 4_000.0,
        height: 1_200.0,
    };
    local.member_list.scrolled(viewport);
    let model = main::model_with(&app, &local.member_list);
    let keys = media::flags_wanted(&model, &app, &local);
    assert!(
        keys.len() > flag_banner::raster::MAX_TEXTURES,
        "{} keys",
        keys.len()
    );
    media::prepare_flags_now(&model, &app, &mut local);
    for row in on_screen(&app, viewport) {
        assert!(
            matches!(
                member_list::row_flag(&row, ListKind::Community, &local.media),
                Some(Lookup::Ready(_))
            ),
            "{} has no flag on screen",
            row.name
        );
    }
    assert!(
        local.media.flags.len() <= flag_banner::raster::MAX_TEXTURES + flag_banner::raster::SLACK
    );
    assert!(local.media.flags.bytes() <= flag_banner::raster::MAX_CACHE_BYTES);
}

/// A jump across a 5,000-member list queues a bounded amount of work, never rasterising on
/// the pass itself; scrolling back to where it was costs nothing (review finding 4).
#[test]
fn a_jump_queues_bounded_work_and_scrolling_back_is_free() {
    let app = big_list_app(5_000);
    let model = main::model(&app);
    let mut local = Local::default();
    let top = member_list::MemberViewport {
        offset_y: 0.0,
        height: 800.0,
    };
    let far = member_list::MemberViewport {
        offset_y: 150_000.0,
        height: 800.0,
    };
    for viewport in [top, far] {
        local.member_list.scrolled(viewport);
        let before = local.media.flags.len();
        let jobs = media::prepare_flags(&model, &app, &mut local);
        assert!(
            jobs.len() <= flag_banner::raster::MAX_IN_FLIGHT,
            "{}",
            jobs.len()
        );
        assert_eq!(local.media.flags.len(), before.min(local.media.flags.len()));
        for job in jobs {
            local.media.flags.finish(job.run());
        }
        media::prepare_flags_now(&model, &app, &mut local);
    }
    // Back at the top: every raster there is still held.
    let started = local.media.flags.started();
    local.member_list.scrolled(top);
    assert!(media::prepare_flags(&model, &app, &mut local).is_empty());
    assert_eq!(local.media.flags.started(), started);
}

/// Not a check: writes two frames each of France's and Quebec's flag waving behind a sample
/// row, enlarged 3x side by side, drawn by the offscreen GPU renderer, to
/// `$FLAG_WAVE_PREVIEW` (a PNG path), for a person to judge the wind. Run with `--ignored`.
#[test]
#[ignore = "writes a preview picture; needs a wgpu adapter and FLAG_WAVE_PREVIEW"]
fn wave_preview() {
    let Ok(out) = std::env::var("FLAG_WAVE_PREVIEW") else {
        eprintln!("skipped: FLAG_WAVE_PREVIEW is not set");
        return;
    };
    let Some(mut offscreen) = flaxative_ui::testing::Offscreen::try_wgpu() else {
        eprintln!("skipped: no wgpu adapter");
        return;
    };
    let (width, height) = (
        member_list::ROW_WIDTH as u32,
        member_list::PLAIN_ROW_HEIGHT as u32,
    );
    let frames: Vec<image::RgbaImage> = ["FR", "CA-QC"]
        .iter()
        .flat_map(|flag| [(*flag, 1.0_f32), (*flag, 1.9)])
        .map(|(flag, since)| {
            let handle = raster(flag);
            let theme = offscreen.theme();
            let row = member_list::sample_row::<flaxative_ui::UiMessage>(
                flaxative_ui::widgets::avatar::Source::Placeholder,
                "Charlie",
                flaxative_ui::theme::fonts::FONT_SANS_MEDIUM,
                None,
                Some(&(handle, Motion::Waving { since })),
                theme,
                theme.colors().background_secondary,
            );
            let image = offscreen.render(row, (width, height));
            image::imageops::resize(
                &image,
                width * 3,
                height * 3,
                image::imageops::FilterType::Nearest,
            )
        })
        .collect();
    let gap = 12;
    let mut sheet = image::RgbaImage::from_pixel(
        width * 3 * 2 + gap,
        height * 3 * 2 + gap,
        image::Rgba([0, 0, 0, 255]),
    );
    for (i, frame) in frames.iter().enumerate() {
        let (column, line) = ((i % 2) as u32, (i / 2) as u32);
        image::imageops::overlay(
            &mut sheet,
            frame,
            i64::from(column * (width * 3 + gap)),
            i64::from(line * (height * 3 + gap)),
        );
    }
    sheet.save(&out).expect("write the preview");
}

/// Not a check: writes a column of sample rows wearing FR, NO, MX, CA, JP, US, DE, GB, BR, ES,
/// IT, SE, CA-QC and US-MD (Dark, then Light), still, enlarged 3x, to `$FLAG_ROWS_PREVIEW`; with
/// `$FLAG_ROWS_REFERENCES` (a `;`-separated list of `CODE=path.png`), each of those rows gets
/// the reference picture beside it, at the same height. Run with `--ignored`.
#[test]
#[ignore = "writes a preview picture; needs FLAG_ROWS_PREVIEW"]
fn rows_preview() {
    let Ok(out) = std::env::var("FLAG_ROWS_PREVIEW") else {
        eprintln!("skipped: FLAG_ROWS_PREVIEW is not set");
        return;
    };
    let references: Vec<(String, image::RgbaImage)> = std::env::var("FLAG_ROWS_REFERENCES")
        .unwrap_or_default()
        .split(';')
        .filter_map(|pair| {
            let (code, path) = pair.split_once('=')?;
            Some((code.to_owned(), image::open(path).ok()?.into_rgba8()))
        })
        .collect();
    let names = [
        ("FR", "Amélie"),
        ("NO", "Sigrid"),
        ("MX", "Mateo"),
        ("CA", "ada"),
        ("JP", "Grace H."),
        ("US", "relay"),
        ("DE", "Linus"),
        ("GB", "Harriet"),
        ("BR", "Thiago"),
        ("ES", "Lucía"),
        ("IT", "Giulia"),
        ("SE", "Astrid"),
        ("CA-QC", "Zoé"),
        ("US-MD", "Nadia"),
    ];
    let (width, height) = (
        member_list::ROW_WIDTH as u32,
        member_list::PLAIN_ROW_HEIGHT as u32,
    );
    let scale = 3;
    let gap = 6;
    let mut rows: Vec<image::RgbaImage> = Vec::new();
    for theme in [Theme::DARK, Theme::LIGHT] {
        let mut offscreen = flaxative_ui::testing::Offscreen::tiny_skia().with_theme(theme);
        for (flag, name) in names {
            let banner = raster_in(flag, &theme);
            let row = member_list::sample_row::<flaxative_ui::UiMessage>(
                flaxative_ui::widgets::avatar::Source::Placeholder,
                name,
                flaxative_ui::theme::fonts::FONT_SANS_MEDIUM,
                None,
                Some(&(banner, Motion::Still)),
                theme,
                theme.colors().background_secondary,
            );
            let image = offscreen.render(row, (width, height));
            let ours = image::imageops::resize(
                &image,
                width * scale,
                height * scale,
                image::imageops::FilterType::Nearest,
            );
            let reference = references
                .iter()
                .find(|(code, _)| code == flag && !flaxative_ui::theme::palette::is_light(&theme))
                .map(|(_, picture)| {
                    let h = height * scale;
                    let w = picture.width() * h / picture.height().max(1);
                    image::imageops::resize(picture, w, h, image::imageops::FilterType::Triangle)
                });
            let total = ours.width() + reference.as_ref().map_or(0, |r| r.width() + gap);
            let mut line =
                image::RgbaImage::from_pixel(total, ours.height(), image::Rgba([0, 0, 0, 255]));
            image::imageops::overlay(&mut line, &ours, 0, 0);
            if let Some(reference) = reference {
                image::imageops::overlay(&mut line, &reference, i64::from(ours.width() + gap), 0);
            }
            rows.push(line);
        }
    }
    let sheet_width = rows.iter().map(image::RgbaImage::width).max().unwrap_or(1);
    let sheet_height: u32 = rows.iter().map(|row| row.height() + gap).sum();
    let mut sheet =
        image::RgbaImage::from_pixel(sheet_width, sheet_height, image::Rgba([0, 0, 0, 255]));
    let mut y = 0i64;
    for row in &rows {
        image::imageops::overlay(&mut sheet, row, 0, y);
        y += i64::from(row.height() + gap);
    }
    sheet.save(&out).expect("write the preview");
}
