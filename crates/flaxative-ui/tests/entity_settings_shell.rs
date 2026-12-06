//! The full-screen entity settings shell (`screens::entity_settings`), without a window:
//! the sidebar's headings, rows and danger row (`DLG/shared/DesktopEntitySettingsView.tsx`),
//! the sidebar override, the header's close button, and the unsaved-changes bar that takes
//! the header's place (`DLG/components/SettingsModalHeader.tsx`,
//! `DLG/shared/UnsavedChangesBannerContent.tsx`) with its flash
//! (`feat/user/hooks/useUnsavedChangesFlash.ts`).

use std::time::{Duration, Instant};

use flaxative_ui::Element;
use flaxative_ui::screens::entity_settings::bar::{BarModel, FLASH_DURATION, FlashState};
use flaxative_ui::screens::entity_settings::shell::{self, NavGroup, NavItem, ShellModel};
use flaxative_ui::theme::Theme;
use flaxative_ui::theme::icons::IconName;
use iced::keyboard::{self, Modifiers, key};
use iced::widget::text;
use iced::{Event, Point, Rectangle, mouse, window};

mod headless;
use headless::{Harness, pixel};

/// What the test screen emits: its own rows' messages, and the shell's.
#[derive(Clone, Debug, PartialEq)]
enum Msg {
    Tab(&'static str),
    Members,
    Delete,
    Shell(shell::Message),
}

impl From<shell::Message> for Msg {
    fn from(message: shell::Message) -> Self {
        Self::Shell(message)
    }
}

fn row(label: &str, icon: IconName, tab: &'static str, selected: bool) -> NavItem<Msg> {
    NavItem {
        label: label.to_owned(),
        icon: Some(icon),
        selected,
        external: false,
        on_press: Msg::Tab(tab),
    }
}

/// The community settings of an owner: the unnamed first group, "People" with the
/// Members link row, and "Delete community".
fn model<'a>() -> ShellModel<'a, Msg> {
    ShellModel {
        title: "Overview".to_owned(),
        sidebar_title: "Forked".to_owned(),
        nav: vec![
            NavGroup {
                label: None,
                items: vec![
                    row("Overview", IconName::Gear, "overview", true),
                    row("Roles", IconName::Shield, "roles", false),
                    row("Moderation", IconName::Hammer, "moderation", false),
                ],
            },
            NavGroup {
                label: Some("People".to_owned()),
                items: vec![
                    NavItem {
                        label: "Members".to_owned(),
                        icon: Some(IconName::User),
                        selected: false,
                        external: true,
                        on_press: Msg::Members,
                    },
                    row("Invites", IconName::Ticket, "invites", false),
                    row("Bans", IconName::Prohibit, "bans", false),
                ],
            },
        ],
        danger: Some(NavItem {
            label: "Delete community".to_owned(),
            icon: Some(IconName::Trash),
            selected: false,
            external: false,
            on_press: Msg::Delete,
        }),
        sidebar_override: None,
    }
}

fn page<'a>() -> Element<'a, Msg> {
    text("The page").into()
}

fn bar() -> BarModel {
    BarModel {
        text: "You have unsaved changes.".to_owned(),
        reset_label: "Reset".to_owned(),
        save_label: "Save changes".to_owned(),
        saving: false,
        error: None,
        flash: 0,
    }
}

fn bounds_of(placed: &[(String, Rectangle)], label: &str) -> Rectangle {
    placed
        .iter()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("no text {label:?} in {placed:?}"))
}

#[test]
fn nav_groups_headings_and_danger_row() {
    let mut harness = Harness::new();
    let mut frame = harness.frame(shell::view(model(), page(), None, true));
    let texts = harness.texts(&mut frame);
    let sidebar: Vec<&str> = texts.iter().map(String::as_str).collect();
    // The entity's name, then the unnamed group's rows (no heading), the "People" heading
    // in capitals and its rows, the danger row last.
    let expected = [
        "Forked",
        "Overview",
        "Roles",
        "Moderation",
        "PEOPLE",
        "Members",
        "Invites",
        "Bans",
        "Delete community",
    ];
    assert_eq!(&sidebar[..expected.len()], expected, "{texts:?}");
    // The header: the open tab's name; the page under it.
    assert!(texts.iter().any(|text| text == "The page"), "{texts:?}");

    let placed = harness.placed(&mut frame);
    let roles = bounds_of(&placed, "Roles");
    assert_eq!(
        harness.click(&mut frame, roles.center(), mouse::Button::Left),
        [Msg::Tab("roles")]
    );
    let members = bounds_of(&placed, "Members");
    assert_eq!(
        harness.click(&mut frame, members.center(), mouse::Button::Left),
        [Msg::Members]
    );
    let delete = bounds_of(&placed, "Delete community");
    assert_eq!(
        harness.click(&mut frame, delete.center(), mouse::Button::Left),
        [Msg::Delete]
    );
    // The danger row is under the last group.
    assert!(delete.y > bounds_of(&placed, "Bans").y);
}

#[test]
fn sidebar_override_replaces_rows() {
    let mut harness = Harness::new();
    let mut model = model();
    model.sidebar_override = Some(text("Role list").into());
    let mut frame = harness.frame(shell::view(model, page(), None, true));
    let texts = harness.texts(&mut frame);
    assert!(texts.iter().any(|text| text == "Role list"), "{texts:?}");
    assert!(texts.iter().any(|text| text == "Forked"), "{texts:?}");
    for gone in ["Roles", "PEOPLE", "Members", "Delete community"] {
        assert!(
            !texts.iter().any(|text| text == gone),
            "{gone} in {texts:?}"
        );
    }
}

#[test]
fn bar_absent_when_none() {
    let mut harness = Harness::new();
    let mut frame = harness.frame(shell::view(model(), page(), None, true));
    let texts = harness.texts(&mut frame);
    assert!(
        !texts.iter().any(|text| text == "You have unsaved changes."),
        "{texts:?}"
    );
    assert!(
        !texts.iter().any(|text| text == "Save changes"),
        "{texts:?}"
    );
    // The title is the open tab's: once in the sidebar, once in the header.
    assert_eq!(
        texts.iter().filter(|text| *text == "Overview").count(),
        2,
        "{texts:?}"
    );

    // With the bar, it takes the header's place: no title, no close button.
    let mut frame = harness.frame(shell::view(model(), page(), Some(bar()), true));
    let texts = harness.texts(&mut frame);
    assert!(
        texts.iter().any(|text| text == "You have unsaved changes."),
        "{texts:?}"
    );
    assert_eq!(
        texts.iter().filter(|text| *text == "Overview").count(),
        1,
        "{texts:?}"
    );
}

#[test]
fn close_button_emits_close() {
    let mut harness = Harness::new();
    let mut frame = harness.frame(shell::view(model(), page(), None, true));
    // The close button: 32 px, 16 px from the window's right edge, centred in the 60 px
    // header.
    let at = Point::new(headless::SIZE.width - 16.0 - 16.0, 30.0);
    assert_eq!(
        harness.click(&mut frame, at, mouse::Button::Left),
        [Msg::Shell(shell::Message::Close)]
    );
}

#[test]
fn bar_buttons_emit_reset_and_save() {
    let mut harness = Harness::new();
    let mut frame = harness.frame(shell::view(model(), page(), Some(bar()), true));
    let placed = harness.placed(&mut frame);
    let reset = bounds_of(&placed, "Reset");
    assert_eq!(
        harness.click(&mut frame, reset.center(), mouse::Button::Left),
        [Msg::Shell(shell::Message::Reset)]
    );
    let save = bounds_of(&placed, "Save changes");
    assert_eq!(
        harness.click(&mut frame, save.center(), mouse::Button::Left),
        [Msg::Shell(shell::Message::Save)]
    );
    // Save is right of Reset, both on the header's line.
    assert!(save.x > reset.x);
    assert!(reset.y < 60.0 && save.y < 60.0);
}

#[test]
fn saving_disables_buttons() {
    let mut harness = Harness::new();
    let idle = {
        let mut frame = harness.frame(shell::view(model(), page(), Some(bar()), true));
        let placed = harness.placed(&mut frame);
        (
            bounds_of(&placed, "Reset"),
            bounds_of(&placed, "Save changes"),
        )
    };
    let saving = BarModel {
        saving: true,
        ..bar()
    };
    let mut frame = harness.frame(shell::view(model(), page(), Some(saving), true));
    // The Save button keeps its place (its label hidden under the spinner, as `Button
    // submitting`); neither button answers.
    let placed = harness.placed(&mut frame);
    assert_eq!(bounds_of(&placed, "Save changes"), idle.1);
    let (reset, save) = idle;
    assert!(
        harness
            .click(&mut frame, reset.center(), mouse::Button::Left)
            .is_empty()
    );
    assert!(
        harness
            .click(&mut frame, save.center(), mouse::Button::Left)
            .is_empty()
    );
}

#[test]
fn bar_error_is_shown() {
    let mut harness = Harness::new();
    let errored = BarModel {
        error: Some("Something went wrong. Try again later.".to_owned()),
        ..bar()
    };
    let mut frame = harness.frame(shell::view(model(), page(), Some(errored), true));
    let texts = harness.texts(&mut frame);
    assert!(
        texts
            .iter()
            .any(|text| text == "Something went wrong. Try again later."),
        "{texts:?}"
    );
}

#[test]
fn flash_counter_restarts_animation() {
    // The state alone: a counter seen when the bar appears does not flash; each new value
    // flashes for `FLASH_DURATION`, and a new one during a flash starts it again.
    let start = Instant::now();
    let mut state = FlashState::new(3);
    state.observe(3, start);
    assert!(!state.is_flashing(start));
    state.observe(4, start);
    assert!(state.is_flashing(start));
    assert!(state.is_flashing(start + FLASH_DURATION - Duration::from_millis(1)));
    assert!(!state.is_flashing(start + FLASH_DURATION));
    let later = start + Duration::from_millis(200);
    state.observe(5, later);
    assert!(state.is_flashing(start + FLASH_DURATION));
    assert!(!state.is_flashing(later + FLASH_DURATION));

    // Drawn: the header turns `--status-danger` while flashing, `--background-primary`
    // otherwise.
    let colors = Theme::DARK.colors();
    let danger = colors.status_danger.into_rgba8();
    let normal = colors.background_primary.into_rgba8();
    let mut harness = Harness::new();
    // Above the bar's text, inside the header.
    let probe = (700, 4);
    let colour_at = |harness: &mut Harness, frame: &headless::Frame<'_, Msg>| {
        let pixels = harness.draw(frame, Point::ORIGIN, "entity_settings_flash");
        pixel(&pixels, probe.0, probe.1)
    };
    let redraw = |at: Instant| Event::Window(window::Event::RedrawRequested(at));

    let mut frame = harness.frame(shell::view(model(), page(), Some(bar()), true));
    harness.event(&mut frame, Point::ORIGIN, &redraw(start));
    assert_eq!(colour_at(&mut harness, &frame), normal);

    let flashed = |flash| BarModel { flash, ..bar() };
    let mut frame = harness.frame_after(
        shell::view(model(), page(), Some(flashed(1)), true),
        frame.into_tree(),
    );
    harness.event(&mut frame, Point::ORIGIN, &redraw(start));
    assert_eq!(colour_at(&mut harness, &frame), danger);
    harness.event(
        &mut frame,
        Point::ORIGIN,
        &redraw(start + FLASH_DURATION + Duration::from_millis(1)),
    );
    assert_eq!(colour_at(&mut harness, &frame), normal);

    let again = start + Duration::from_secs(1);
    let mut frame = harness.frame_after(
        shell::view(model(), page(), Some(flashed(2)), true),
        frame.into_tree(),
    );
    harness.event(&mut frame, Point::ORIGIN, &redraw(again));
    assert_eq!(colour_at(&mut harness, &frame), danger);
}

#[test]
fn escape_emits_close() {
    let escape = Event::Keyboard(keyboard::Event::KeyPressed {
        modified_key: keyboard::Key::Named(key::Named::Escape),
        key: keyboard::Key::Named(key::Named::Escape),
        physical_key: key::Physical::Code(key::Code::Escape),
        location: keyboard::Location::Standard,
        modifiers: Modifiers::empty(),
        text: None,
        repeat: false,
    });
    let mut harness = Harness::new();
    for bar in [None, Some(bar())] {
        let mut frame = harness.frame(shell::view(model(), page(), bar, true));
        assert_eq!(
            harness.event(&mut frame, Point::new(500.0, 300.0), &escape),
            [Msg::Shell(shell::Message::Close)]
        );
    }
}
