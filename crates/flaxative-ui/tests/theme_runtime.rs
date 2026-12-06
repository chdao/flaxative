//! The theme is chosen at run time (Settings plan Task 8; spec §6.2, first three points, and
//! §6.3): `Theme` is built from a `ThemeId` and a saturation factor, the application's theme
//! is the one its state picks, the system colour scheme comes from a source handed in (a fake
//! here; never the desktop's), every widget catalog style draws from the theme it is given,
//! and the in-game overlay draws with the main window's theme.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use flaxative_core::overlay::{
    AvatarRef, DeafMark, MuteMark, OverlayCorner, OverlayFrame, OverlayRow, OverlaySize,
};
use flaxative_core::persist::PersistResult;
use flaxative_core::voice::SoundBytes;
use flaxative_core::{App, CoreConfig, CoreEvent, LocalSettings};
use flaxative_ui::UiMessage;
use flaxative_ui::app::{Services, TestDaemon, app_theme, system_schemes};
use flaxative_ui::files::{FileError, SoundFileReader};
use flaxative_ui::overlay::{Avatars, Renderer};
use flaxative_ui::shell::WindowSystem;
use flaxative_ui::theme::palette::{
    self, Theme, ThemeId, main_window_theme, set_main_window_theme,
};
use flaxative_ui::theme::tokens::{
    COAL, COAL_SATURATION, DARK, DARK_LEGACY, DARK_LEGACY_SATURATION, DARK_SATURATION, LIGHT,
    LIGHT_SATURATION, Saturation, Tokens,
};
use flaxative_video::FrameBus;
use fluxer_proto::Theme as Choice;
use iced::futures::StreamExt;
use iced::futures::future::BoxFuture;
use iced::theme::{Base, Mode};
use iced::widget;
use tokio::sync::{mpsc, watch};
use url::Url;
use uuid::Uuid;

/// The shell publishes its theme process-wide (the overlay reads it): the tests that boot a
/// shell take turns.
static SHELL: Mutex<()> = Mutex::new(());

fn one_shell() -> std::sync::MutexGuard<'static, ()> {
    SHELL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct NoFiles;

impl SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> BoxFuture<'static, Result<SoundBytes, FileError>> {
        Box::pin(async { Err(FileError::Unsupported) })
    }
}

const IDS: [(ThemeId, &Tokens, &Saturation); 4] = [
    (ThemeId::Dark, &DARK, &DARK_SATURATION),
    (ThemeId::DarkLegacy, &DARK_LEGACY, &DARK_LEGACY_SATURATION),
    (ThemeId::Coal, &COAL, &COAL_SATURATION),
    (ThemeId::Light, &LIGHT, &LIGHT_SATURATION),
];

/// A store with the local settings loaded and the theme chosen on this machine: "Sync theme
/// across devices" off, `local` as the local theme.
fn app_choosing(local: Choice) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.test").expect("instance URL"),
    ));
    let mut settings = LocalSettings::new(Uuid::nil(), "token".to_owned());
    settings.appearance.theme_sync = false;
    settings.appearance.local_theme = local;
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    app
}

#[test]
fn for_choice_picks_the_token_set() {
    for (id, tokens, _) in IDS {
        let choice = match id {
            ThemeId::Dark => Choice::Dark,
            ThemeId::DarkLegacy => Choice::DarkLegacy,
            ThemeId::Coal => Choice::Coal,
            ThemeId::Light => Choice::Light,
        };
        for system in [Mode::None, Mode::Light, Mode::Dark] {
            let theme = Theme::for_choice(choice, system, 1.0);
            assert_eq!(theme.id(), id, "{choice:?} under {system:?}");
            assert_eq!(
                theme.tokens(),
                tokens,
                "{choice:?}: its own generated tokens"
            );
        }
    }
    assert_eq!(Theme::DARK.tokens(), &DARK);
    assert_eq!(Theme::LIGHT.tokens(), &LIGHT);
    assert_eq!(Theme::COAL.tokens(), &COAL);
    assert_eq!(Theme::DARK_LEGACY.tokens(), &DARK_LEGACY);
    assert_eq!(Theme::new(ThemeId::Coal, 1.0), Theme::COAL);
}

#[test]
fn system_resolves_from_the_reported_scheme() {
    assert_eq!(
        ThemeId::resolve(Choice::System, Mode::Light),
        ThemeId::Light
    );
    assert_eq!(ThemeId::resolve(Choice::System, Mode::Dark), ThemeId::Dark);
    // No preference reported (or nothing read yet): the account's default, Dark.
    assert_eq!(ThemeId::resolve(Choice::System, Mode::None), ThemeId::Dark);
    assert_eq!(
        Theme::for_choice(Choice::System, Mode::Light, 1.0),
        Theme::LIGHT
    );
    // A fake source: what it reports, in order, is what the shell is told.
    let (tx, rx) = watch::channel(Some(Mode::None));
    let mut stream = Box::pin(system_schemes(rx));
    tx.send(Some(Mode::Light)).expect("the stream listens");
    let first = iced::futures::executor::block_on(stream.next());
    assert_eq!(first, Some(Mode::Light));
    // The reader losing its answer is no report: the next report is the next item.
    tx.send(None).expect("the stream listens");
    tx.send(Some(Mode::Dark)).expect("the stream listens");
    let second = iced::futures::executor::block_on(stream.next());
    assert_eq!(second, Some(Mode::Dark));
    drop(tx);
    assert_eq!(iced::futures::executor::block_on(stream.next()), None);
}

#[test]
fn mode_is_light_only_for_light() {
    for (id, _, _) in IDS {
        let expected = if id == ThemeId::Light {
            Mode::Light
        } else {
            Mode::Dark
        };
        assert_eq!(Theme::new(id, 1.0).mode(), expected, "{id:?}");
        assert_eq!(Theme::new(id, 0.3).mode(), expected, "{id:?} desaturated");
    }
}

#[test]
fn changing_the_choice_changes_the_next_frame() {
    // The theme function of the store: its choice, the reported scheme, its saturation.
    assert_eq!(
        app_theme(&app_choosing(Choice::Coal), Some(Mode::Light)),
        Theme::COAL
    );
    assert_eq!(
        app_theme(&app_choosing(Choice::System), Some(Mode::Light)),
        Theme::LIGHT
    );
    // A fresh store follows the account, whose default is Dark.
    let fresh = App::new(CoreConfig::new(
        Url::parse("https://fluxer.test").expect("instance URL"),
    ));
    assert_eq!(app_theme(&fresh, Some(Mode::Light)), Theme::DARK);

    let _shell = one_shell();
    // The shell: booted on Dark, a snapshot choosing Light, then System with the fake source
    // reporting a scheme.
    let (scheme_tx, scheme_rx) = watch::channel(Some(Mode::Dark));
    let (_snapshots_tx, snapshots) =
        watch::channel(flaxative_ui::testing::solo(app_choosing(Choice::Dark)));
    let (events, _received) = mpsc::channel(64);
    let mut services = Services::new(Arc::new(NoFiles), FrameBus::new());
    services.system_scheme = Some(scheme_rx);
    let mut daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::Wayland);
    assert_eq!(daemon.theme(), Theme::DARK);
    daemon.update(UiMessage::Snapshot(flaxative_ui::testing::solo(
        app_choosing(Choice::Light),
    )));
    assert_eq!(daemon.theme(), Theme::LIGHT, "the next frame is light");
    daemon.update(UiMessage::Snapshot(flaxative_ui::testing::solo(
        app_choosing(Choice::System),
    )));
    assert_eq!(
        daemon.theme(),
        Theme::DARK,
        "System under the reported dark scheme"
    );
    scheme_tx
        .send(Some(Mode::Light))
        .expect("the shell holds the source");
    daemon.update(UiMessage::SystemScheme(Mode::Light));
    assert_eq!(daemon.theme(), Theme::LIGHT, "the scheme changed: light");
    daemon.update(UiMessage::Snapshot(flaxative_ui::testing::solo(
        app_choosing(Choice::Coal),
    )));
    assert_eq!(
        daemon.theme(),
        Theme::COAL,
        "a fixed choice ignores the scheme"
    );
}

/// Settings plan Task 11: the theme function asks `flaxative-core` (`theme_choice`,
/// `effective_theme`), except while nothing has reported a scheme at all.
#[test]
fn an_unknown_scheme_is_dark_and_a_reported_one_follows_core() {
    use flaxative_core::selectors::settings_pages;
    use flaxative_core::settings::SystemScheme;
    let system = app_choosing(Choice::System);
    // Nothing reported (Linux today, no reader): the account's default, Dark.
    assert_eq!(app_theme(&system, None), Theme::DARK);
    // Reported: as core says, "no preference" being Light as in the original.
    for (mode, scheme) in [
        (Mode::Dark, SystemScheme::Dark),
        (Mode::Light, SystemScheme::Light),
        (Mode::None, SystemScheme::NoPreference),
    ] {
        let core = settings_pages::effective_theme(&system, scheme);
        assert_eq!(
            app_theme(&system, Some(mode)).id(),
            ThemeId::resolve(core, Mode::None),
            "{mode:?}"
        );
    }
    assert_eq!(app_theme(&system, Some(Mode::None)), Theme::LIGHT);
    // A fixed choice ignores the scheme, reported or not.
    let coal = app_choosing(Choice::Coal);
    for system in [None, Some(Mode::None), Some(Mode::Light), Some(Mode::Dark)] {
        assert_eq!(app_theme(&coal, system), Theme::COAL);
    }

    // A shell without a reader on Linux starts on Dark; a first report of "no preference"
    // makes it Light.
    let _shell = one_shell();
    let (_snapshots_tx, snapshots) =
        watch::channel(flaxative_ui::testing::solo(app_choosing(Choice::System)));
    let (events, _received) = mpsc::channel(64);
    let services = Services::new(Arc::new(NoFiles), FrameBus::new());
    let mut daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::Wayland);
    if cfg!(target_os = "linux") {
        assert_eq!(daemon.theme(), Theme::DARK);
    }
    daemon.update(UiMessage::SystemScheme(Mode::None));
    assert_eq!(daemon.theme(), Theme::LIGHT);
}

#[test]
fn a_shell_booted_with_a_source_starts_on_its_scheme() {
    let _shell = one_shell();
    let (_scheme_tx, scheme_rx) = watch::channel(Some(Mode::Light));
    let (_snapshots_tx, snapshots) =
        watch::channel(flaxative_ui::testing::solo(app_choosing(Choice::System)));
    let (events, _received) = mpsc::channel(64);
    let mut services = Services::new(Arc::new(NoFiles), FrameBus::new());
    services.system_scheme = Some(scheme_rx);
    let daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::X11);
    assert_eq!(daemon.theme(), Theme::LIGHT);
}

#[test]
fn saturation_changes_only_flagged_colours() {
    for (id, tokens, saturation) in IDS {
        let flags = saturation.flags.to_array();
        let full = tokens.colors.to_array();
        let half = Theme::new(id, 0.5).colors().to_array();
        let mut changed = 0;
        for (index, (at_one, at_half)) in full.iter().zip(half.iter()).enumerate() {
            if flags[index] {
                if at_one != at_half {
                    changed += 1;
                }
            } else {
                assert_eq!(at_one, at_half, "{id:?}: colour {index} has no factor");
            }
        }
        assert!(changed > 0, "{id:?}: some colours follow the factor");
        assert_eq!(
            Theme::new(id, 0.5).tokens(),
            &tokens.with_saturation(saturation, 0.5),
            "{id:?}: the generated tokens of the same theme, adjusted once"
        );
        assert_eq!(
            Theme::new(id, 0.5).tokens().radii,
            tokens.radii,
            "lengths do not change"
        );
    }
}

/// Every colour in `style`'s `Debug` text (`Color { r: …, g: …, b: …, a: … }`).
fn colours_of(style: &impl std::fmt::Debug) -> Vec<[f32; 4]> {
    let text = format!("{style:?}");
    let mut found = Vec::new();
    for (at, _) in text.match_indices("Color { r: ") {
        let rest = &text[at + "Color { ".len()..];
        let end = rest.find('}').expect("a closed Color");
        let mut channels = [0.0f32; 4];
        for (slot, part) in channels.iter_mut().zip(rest[..end].split(',')) {
            let value = part.split(':').nth(1).expect("a channel value").trim();
            *slot = value.parse().expect("a float");
        }
        found.push(channels);
    }
    found
}

#[test]
fn every_catalog_style_reads_the_given_theme() {
    use iced::widget::{
        button, checkbox, pick_list, radio, scrollable, slider, svg, text_editor, text_input,
        toggler,
    };
    use palette as p;

    let key = |c: iced::Color| [c.r, c.g, c.b, c.a];
    let light: BTreeSet<[u32; 4]> = LIGHT
        .colors
        .to_array()
        .into_iter()
        .map(|c| key(c).map(f32::to_bits))
        .collect();
    // The colours of Dark that Light does not have: a style drawn with Light must not show
    // one of them.
    let dark_only: BTreeSet<[u32; 4]> = DARK
        .colors
        .to_array()
        .into_iter()
        .map(|c| key(c).map(f32::to_bits))
        .filter(|c| !light.contains(c))
        .collect();
    assert!(dark_only.len() > 50, "the two themes differ");

    let theme = Theme::LIGHT;
    let mut styles: Vec<(String, Vec<[f32; 4]>)> = Vec::new();
    let mut add = |name: &str, colours: Vec<[f32; 4]>| styles.push((name.to_owned(), colours));

    add("text::default", colours_of(&p::text::default(&theme)));
    add("text::secondary", colours_of(&p::text::secondary(&theme)));
    add("text::muted", colours_of(&p::text::muted(&theme)));
    add("text::link", colours_of(&p::text::link(&theme)));
    add("text::danger", colours_of(&p::text::danger(&theme)));
    add(
        "container::transparent",
        colours_of(&p::container::transparent(&theme)),
    );
    add(
        "container::primary",
        colours_of(&p::container::primary(&theme)),
    );
    add(
        "container::secondary",
        colours_of(&p::container::secondary(&theme)),
    );
    add(
        "container::secondary_alt",
        colours_of(&p::container::secondary_alt(&theme)),
    );
    add(
        "container::tertiary",
        colours_of(&p::container::tertiary(&theme)),
    );
    add(
        "container::header",
        colours_of(&p::container::header(&theme)),
    );
    for status in [
        button::Status::Active,
        button::Status::Hovered,
        button::Status::Pressed,
        button::Status::Disabled,
    ] {
        add(
            "button::primary",
            colours_of(&p::button::primary(&theme, status)),
        );
        add(
            "button::secondary",
            colours_of(&p::button::secondary(&theme, status)),
        );
        add(
            "button::danger",
            colours_of(&p::button::danger(&theme, status)),
        );
        add(
            "button::ghost",
            colours_of(&p::button::ghost(&theme, status)),
        );
    }
    for status in [
        text_input::Status::Active,
        text_input::Status::Hovered,
        text_input::Status::Focused { is_hovered: false },
        text_input::Status::Disabled,
    ] {
        add(
            "text_input::default",
            colours_of(&p::text_input::default(&theme, status)),
        );
    }
    for status in [
        text_editor::Status::Active,
        text_editor::Status::Hovered,
        text_editor::Status::Focused { is_hovered: true },
        text_editor::Status::Disabled,
    ] {
        add(
            "text_editor::default",
            colours_of(&p::text_editor::default(&theme, status)),
        );
    }
    for status in [
        scrollable::Status::Active {
            is_horizontal_scrollbar_disabled: false,
            is_vertical_scrollbar_disabled: false,
        },
        scrollable::Status::Hovered {
            is_horizontal_scrollbar_hovered: true,
            is_vertical_scrollbar_hovered: true,
            is_horizontal_scrollbar_disabled: false,
            is_vertical_scrollbar_disabled: false,
        },
    ] {
        add(
            "scrollable::default",
            colours_of(&p::scrollable::default(&theme, status)),
        );
    }
    for status in [svg::Status::Idle, svg::Status::Hovered] {
        add("svg::icon", colours_of(&p::svg::icon(&theme, status)));
        add(
            "svg::icon_muted",
            colours_of(&p::svg::icon_muted(&theme, status)),
        );
    }
    add("rule::default", colours_of(&p::rule::default(&theme)));
    add(
        "progress_bar::default",
        colours_of(&p::progress_bar::default(&theme)),
    );
    for is_checked in [false, true] {
        for status in [
            checkbox::Status::Active { is_checked },
            checkbox::Status::Hovered { is_checked },
            checkbox::Status::Disabled { is_checked },
        ] {
            add(
                "checkbox::default",
                colours_of(&p::checkbox::default(&theme, status)),
            );
        }
        for status in [
            toggler::Status::Active {
                is_toggled: is_checked,
            },
            toggler::Status::Disabled {
                is_toggled: is_checked,
            },
        ] {
            add(
                "toggler::default",
                colours_of(&p::toggler::default(&theme, status)),
            );
            add(
                "toggler::form",
                colours_of(&p::toggler::form(&theme, status)),
            );
        }
        for status in [
            radio::Status::Active {
                is_selected: is_checked,
            },
            radio::Status::Hovered {
                is_selected: is_checked,
            },
        ] {
            add(
                "radio::default",
                colours_of(&p::radio::default(&theme, status)),
            );
        }
    }
    for status in [
        slider::Status::Active,
        slider::Status::Hovered,
        slider::Status::Dragged,
    ] {
        add(
            "slider::default",
            colours_of(&p::slider::default(&theme, status)),
        );
    }
    for status in [
        pick_list::Status::Active,
        pick_list::Status::Hovered,
        pick_list::Status::Opened { is_hovered: false },
    ] {
        add(
            "pick_list::default",
            colours_of(&p::pick_list::default(&theme, status)),
        );
    }
    add("menu::default", colours_of(&p::menu::default(&theme)));
    // The base style iced paints the window with.
    add("Base::base", colours_of(&theme.base()));
    add("Base::palette", colours_of(&theme.palette()));

    let offending: Vec<String> = styles
        .iter()
        .filter(|(_, colours)| {
            colours
                .iter()
                .any(|c| dark_only.contains(&c.map(f32::to_bits)))
        })
        .map(|(name, _)| name.clone())
        .collect();
    assert!(
        offending.is_empty(),
        "styles drawn with Light that show a colour of Dark: {offending:?}"
    );
    assert!(
        styles.iter().filter(|(_, c)| !c.is_empty()).count() > 40,
        "the styles were read"
    );
    // The default classes of the catalogs are the same functions.
    let _: widget::text::Style = <Theme as widget::text::Catalog>::style(
        &theme,
        &<Theme as widget::text::Catalog>::default(),
    );
}

fn overlay_frame() -> OverlayFrame {
    OverlayFrame {
        rows: vec![OverlayRow {
            user_id: "1".to_owned(),
            name: "Ada".to_owned(),
            avatar: AvatarRef::Default(0),
            speaking: false,
            mute: MuteMark::Unmuted,
            deaf: DeafMark::Hearing,
            live: false,
            camera: false,
            is_self: false,
        }],
        more: 0,
        notes: Vec::new(),
        banner: None,
        corner: OverlayCorner::TopLeft,
        size: OverlaySize::Medium,
        opacity: 100,
        opaque: true,
    }
}

/// The pixel at the bitmap's top-left corner: the clear colour of an opaque frame.
fn corner(renderer: &mut Renderer) -> [u8; 4] {
    let bitmap = renderer.render(&overlay_frame(), &Avatars::new(), 1.0, true);
    let pixel = &bitmap.pixels[..4];
    [pixel[0], pixel[1], pixel[2], pixel[3]]
}

fn rgba8(color: iced::Color) -> [u8; 4] {
    color.into_rgba8()
}

#[test]
fn overlay_uses_the_main_windows_theme() {
    // The shell publishes the theme it draws with; the overlay's renderer, on its own
    // thread, draws with what was published last.
    let _shell = one_shell();
    let (_snapshots_tx, snapshots) =
        watch::channel(flaxative_ui::testing::solo(app_choosing(Choice::Light)));
    let (events, _received) = mpsc::channel(64);
    let services = Services::new(Arc::new(NoFiles), FrameBus::new());
    let mut daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::X11);
    assert_eq!(main_window_theme(), Theme::LIGHT, "published at boot");

    // A renderer of the overlay's own thread.
    let light = std::thread::spawn(|| corner(&mut Renderer::new()))
        .join()
        .expect("the overlay thread");
    let expected = rgba8(LIGHT.colors.background_tertiary);
    let close = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1);
    assert!(close(light, expected), "{light:?} is Light's {expected:?}");

    daemon.update(UiMessage::Snapshot(flaxative_ui::testing::solo(
        app_choosing(Choice::Coal),
    )));
    assert_eq!(main_window_theme(), Theme::COAL, "published on change");
    let mut renderer = Renderer::new();
    let coal = corner(&mut renderer);
    let expected = rgba8(COAL.colors.background_tertiary);
    assert!(close(coal, expected), "{coal:?} is Coal's {expected:?}");

    set_main_window_theme(Theme::DARK);
    let dark = corner(&mut renderer);
    assert!(close(dark, rgba8(DARK.colors.background_tertiary)));
}

/// The original's switch and slider (`FormSwitch.module.css:63,83,97,116`,
/// `Slider.module.css:147-226`) in every theme, Dark included (#1207).
#[test]
fn every_themes_switch_and_slider_tracks_are_the_originals() {
    use iced::widget::{slider, toggler};
    let off = toggler::Status::Active { is_toggled: false };
    let on = toggler::Status::Active { is_toggled: true };
    for theme in [Theme::DARK, Theme::LIGHT, Theme::COAL, Theme::DARK_LEGACY] {
        let id = theme.id();
        let colors = theme.colors();
        let switch = palette::toggler::default(&theme, off);
        assert_eq!(switch.background, palette::GRAY_500.into(), "{id:?}");
        assert_eq!(switch.foreground, iced::Color::WHITE.into(), "{id:?}");
        let switch = palette::toggler::default(&theme, on);
        assert_eq!(switch.background, colors.brand_primary.into(), "{id:?}");
        assert_eq!(
            switch.foreground,
            colors.brand_primary_fill.into(),
            "{id:?}"
        );
        let track = palette::mix(colors.background_tertiary, colors.interactive_muted, 82.0);
        let style = palette::slider::default(&theme, slider::Status::Active);
        assert_eq!(style.rail.backgrounds.1, track.into(), "{id:?}");
        // The fill is the first stop of the gradient; Light draws its own gradient
        // (`Slider.module.css:180-187`, #1209, `tests/light_rules.rs`).
        assert_eq!(
            style.rail.backgrounds.0,
            palette::slider::fill_background(&theme, colors.brand_primary_foreground),
            "{id:?}"
        );
        if theme.id() != ThemeId::Light {
            assert_eq!(
                style.rail.backgrounds.0,
                colors.brand_primary_foreground.into(),
                "{id:?}"
            );
        }
        let ring = palette::mix(colors.background_primary, colors.brand_primary, 20.0);
        assert_eq!(style.handle.border_color, ring, "{id:?}");
        let bar = palette::progress_bar::default(&theme);
        assert_eq!(bar.background, track.into(), "{id:?}");
        assert_eq!(bar.bar, colors.brand_primary_foreground.into(), "{id:?}");
    }
    // In Light the off track stands apart from the surfaces it sits on.
    let light = Theme::LIGHT;
    let contrast = |a: iced::Color, b: iced::Color| a.relative_contrast(b);
    assert!(contrast(palette::GRAY_500, light.colors().background_primary) > 3.0);
}

/// What a view fixes when it is built (rich-text spans, SVG documents, avatar surrounds)
/// reads the theme the offscreen renderer was given, on this thread only.
#[test]
fn the_view_theme_follows_the_renderer_on_its_thread() {
    use flaxative_ui::testing::Offscreen;
    use flaxative_ui::theme::{view_color, view_theme};
    let mut renderer = Offscreen::tiny_skia();
    assert_eq!(view_theme().id(), ThemeId::Dark);
    renderer.set_theme(Theme::LIGHT);
    assert_eq!(view_theme().id(), ThemeId::Light);
    assert_eq!(
        view_color(|colors| colors.background_secondary),
        LIGHT.colors.background_secondary
    );
    let other = std::thread::spawn(|| view_theme().id())
        .join()
        .expect("thread");
    assert_eq!(other, ThemeId::Dark);
    // A new renderer starts on Dark again.
    let _fresh = Offscreen::tiny_skia();
    assert_eq!(view_theme().id(), ThemeId::Dark);
}

/// #1201, #1227: a reader's source with no answer (no portal, no key) is the same as no
/// source: no scheme reported, no reduced-motion answer, so "Sync with system" keeps its
/// sentence; once the source answers, the shell reads it on focus and the switch is enabled.
#[test]
fn a_source_without_an_answer_reports_nothing_until_it_answers() {
    use flaxative_ui::message::WindowEvent;
    use flaxative_ui::screens::main::media;
    use flaxative_ui::screens::settings::accessibility;
    let _shell = one_shell();
    let (_scheme_tx, scheme_rx) = watch::channel(None);
    let (motion_tx, motion_rx) = watch::channel(None);
    let app = app_choosing(Choice::System);
    let (_snapshots_tx, snapshots) = watch::channel(flaxative_ui::testing::solo(app.clone()));
    let (events, _received) = mpsc::channel(64);
    let mut services = Services::new(Arc::new(NoFiles), FrameBus::new());
    services.system_scheme = Some(scheme_rx);
    services.reduced_motion = Some(motion_rx);
    let mut daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::Wayland);
    assert_eq!(daemon.theme(), Theme::DARK, "no scheme reported: Dark");
    assert_eq!(media::system_reduced_motion(), None);
    assert!(!accessibility::motion_model(&app).sync_available);

    motion_tx
        .send(Some(true))
        .expect("the shell holds the source");
    daemon.update(UiMessage::Window(WindowEvent::Focused));
    assert_eq!(media::system_reduced_motion(), Some(true));
    assert!(accessibility::motion_model(&app).sync_available);
    motion_tx.send(None).expect("the shell holds the source");
    daemon.update(UiMessage::Window(WindowEvent::Focused));
    assert_eq!(media::system_reduced_motion(), None);
    assert!(!accessibility::motion_model(&app).sync_available);
}
