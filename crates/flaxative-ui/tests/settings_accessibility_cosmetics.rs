//! "Show member name styles" (Member cosmetics plan, Task 33; spec §5.9, Q12; Decision 9):
//! the switch under Accessibility → Visual, what it writes (this machine's
//! `[accessibility] show_member_name_styles`), that a member list with banners and name fonts
//! draws plain rows while it is off, its parity entry, and that no golden but
//! `settings_accessibility.png` changes on the task's branch.
//!
//! Everything runs on a local instance (`http://127.0.0.1:4567/`, media on
//! `http://127.0.0.2:4568/media`): the store has no I/O, and nothing here names the live one.

use std::collections::BTreeSet;

use flaxative_core::persist::LocalSettings;
use flaxative_core::{App, CoreConfig, CoreEvent, Effect, PersistOp, PersistResult, SettingsTab};
use flaxative_core::{UserAction, selectors::settings_pages};
use flaxative_ui::Local;
use flaxative_ui::images::LoadedImage;
use flaxative_ui::screens::main::{self, media, member_list};
use flaxative_ui::screens::settings::accessibility::{self as page, AccessibilityPanel};
use flaxative_ui::screens::settings::{self, Message, Outcome, Panel, State};
use iced::Point;
use serde_json::{Value, json};
use uuid::Uuid;

mod common;
mod headless;
use common::cosmetics::{DUNES, TIDE, instance, log_in, ready};
use common::name_fonts::{COSMETICS_SANS, name_font_json};
use common::{ADA, GRACE, GUILD, user};
use headless::Harness;

const PARITY_LIST: &str = include_str!("../../../docs/parity/settings.toml");

/// The READY of the `cosmetics` scenario's members as the tests use it: ada wears the
/// "Dunes" banner and the "Cosmetics Sans" name font, grace the "Tide" banner. `wearing`
/// false: the same server (it advertises member cosmetics), nobody wearing anything.
fn cosmetics_ready(wearing: bool) -> Value {
    if !wearing {
        return ready(true, &[]);
    }
    let mut frame = ready(true, &[(ADA, DUNES), (GRACE, TIDE)]);
    let guild = frame["d"]["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"] == json!(GUILD.0.to_string()))
        .expect("Forked");
    let ada = guild["members"]
        .as_array_mut()
        .expect("members")
        .iter_mut()
        .find(|member| member["user"]["id"] == json!(ADA.to_string()))
        .expect("ada");
    ada["cosmetics"]["name_font"] =
        name_font_json(COSMETICS_SANS, "Cosmetics Sans")["name_font"].clone();
    frame
}

/// This machine's settings loaded (the local instance's), then logged in on a server with
/// member cosmetics, Forked's #general open; [`cosmetics_ready`] says who wears what.
fn app(wearing: bool) -> App {
    let mut app = App::new(CoreConfig::new(instance()));
    let mut settings = LocalSettings::new(Uuid::from_u128(7), "status-token".to_owned());
    settings.instance_url = instance();
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    log_in(&mut app, true, &cosmetics_ready(wearing));
    app
}

/// Runs a settings message through the screen's state, `update_with` and the store; returns
/// the store's effects.
fn act(app: &mut App, state: &mut State, message: page::Message) -> Vec<Effect> {
    let message = Message::Accessibility(message);
    settings::apply_local(state, &message);
    match settings::update_with(state, message, app) {
        Outcome::Action(action) => app.apply(CoreEvent::User(action)),
        Outcome::Actions(actions) => actions
            .into_iter()
            .flat_map(|action| app.apply(CoreEvent::User(action)))
            .collect(),
        Outcome::None => Vec::new(),
        other => panic!("expected an action, got {other:?}"),
    }
}

/// What the switch shows.
fn shown(app: &App) -> bool {
    settings::model(app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::Accessibility(AccessibilityPanel::Visual(visual)) => {
                Some(visual.show_member_name_styles)
            }
            _ => None,
        })
        .expect("the Visual section")
}

/// The machine settings saved among `effects`: the switch's value.
fn saved(effects: &[Effect]) -> Option<bool> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) => {
            Some(settings.accessibility.show_member_name_styles)
        }
        _ => None,
    })
}

#[test]
fn switch_under_visual_writes_this_machines_setting() {
    let mut app = app(true);
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Accessibility)),
    );
    let mut state = State::default();
    // Shown in Visual, after the two switches of the original and before "DM message
    // previews"; on by default.
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view_with(&app, &state));
    let texts = harness.texts(&mut frame);
    let at = |wanted: &str| {
        texts
            .iter()
            .position(|text| text == wanted)
            .unwrap_or_else(|| panic!("{wanted:?} is shown: {texts:?}"))
    };
    assert!(at(page::VISUAL) < at(page::DIM_STRIKETHROUGH_TEXT));
    assert!(at(page::DIM_STRIKETHROUGH_TEXT) < at(page::SHOW_MEMBER_NAME_STYLES));
    assert!(at(page::SHOW_MEMBER_NAME_STYLES) < at(page::DM_MESSAGE_PREVIEWS));
    assert!(at(page::SHOW_MEMBER_NAME_STYLES) < at(page::KEYBOARD));
    // Its line under it (UI review finding 14).
    let description = "Banners behind names and custom name fonts in the member list.";
    assert_eq!(at(description), at(page::SHOW_MEMBER_NAME_STYLES) + 1);
    assert_eq!(page::SHOW_MEMBER_NAME_STYLES, "Show member name styles");
    assert!(shown(&app));

    // Off: this machine's settings, written at once; nothing goes to the account.
    let effects = act(
        &mut app,
        &mut state,
        page::Message::ShowMemberNameStyles(false),
    );
    assert_eq!(saved(&effects), Some(false), "{effects:?}");
    assert!(
        effects
            .iter()
            .all(|effect| !matches!(effect, Effect::Api { .. })),
        "{effects:?}"
    );
    assert!(!settings_pages::accessibility_local(&app).show_member_name_styles);
    assert!(!shown(&app));
    // And on again.
    let effects = act(
        &mut app,
        &mut state,
        page::Message::ShowMemberNameStyles(true),
    );
    assert_eq!(saved(&effects), Some(true), "{effects:?}");
    assert!(shown(&app));
}

/// The member list of `app` drawn alone, every banner it asks for loaded as a plain white
/// picture; its pixels.
fn list_pixels(app: &App) -> Vec<u8> {
    let mut harness = Harness::new();
    let model = main::model(app);
    let mut local = Local::default();
    for url in media::banners_wanted(&model, app, &local) {
        local.media.images.insert(
            url,
            LoadedImage::Still(image::RgbaImage::from_pixel(
                320,
                64,
                image::Rgba([255, 255, 255, 255]),
            )),
        );
    }
    let groups = model.members.clone().expect("the member list");
    let element = member_list::view(
        app,
        &groups,
        &local.media,
        &local.fonts,
        &member_list::State::default(),
        Some(GUILD),
        app.ui.selected_channel,
    );
    let frame = harness.frame(element);
    harness.draw(&frame, Point::new(800.0, 500.0), "name_styles_list")
}

#[test]
fn toggle_off_draws_plain_rows() {
    // Nobody wearing anything: the plain list.
    let plain = app(false);
    let plain_model = main::model(&plain);
    let plain_pixels = list_pixels(&plain);

    // ada and grace wear banners, ada a name font: with the switch on, their rows say so,
    // the list asks for their pictures and ada's font, and it draws otherwise.
    let mut styled = app(true);
    let model = main::model(&styled);
    let worn: Vec<_> = model
        .members
        .iter()
        .flatten()
        .flat_map(|group| &group.members)
        .filter(|row| row.cosmetics.is_some())
        .map(|row| row.user_id.0)
        .collect();
    assert_eq!(
        worn.iter().copied().collect::<BTreeSet<_>>(),
        BTreeSet::from([ADA, GRACE])
    );
    assert!(!media::banners_wanted(&model, &styled, &Local::default()).is_empty());
    assert!(!media::wanted_fonts(&model, &Local::default()).is_empty());
    assert_ne!(list_pixels(&styled), plain_pixels, "the banners are drawn");

    // Off: the same rows as without cosmetics, nothing asked for, the same pixels.
    user(&mut styled, UserAction::SetShowMemberNameStyles(false));
    let model = main::model(&styled);
    assert_eq!(model.members, plain_model.members);
    assert!(media::banners_wanted(&model, &styled, &Local::default()).is_empty());
    assert!(media::wanted_fonts(&model, &Local::default()).is_empty());
    assert_eq!(list_pixels(&styled), plain_pixels);

    // On again: the banners are back.
    user(&mut styled, UserAction::SetShowMemberNameStyles(true));
    assert_ne!(list_pixels(&styled), plain_pixels);
}

/// The value of `key = "value"` in one `[[setting]]` block of the parity list.
fn field<'a>(block: &'a str, key: &str) -> Option<&'a str> {
    block.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == key).then(|| value.trim().trim_matches('"'))
    })
}

#[test]
fn parity_entry_exists() {
    let block = PARITY_LIST
        .split("[[setting]]")
        .find(|block| field(block, "id") == Some("accessibility-show-member-name-styles"))
        .expect("the parity entry");
    assert_eq!(field(block, "tab"), Some("accessibility"));
    assert_eq!(field(block, "section"), Some("visual"));
    assert_eq!(field(block, "label"), Some(page::SHOW_MEMBER_NAME_STYLES));
    assert_eq!(field(block, "status"), Some("done"));
    assert_eq!(field(block, "owner"), Some("21"));
    assert!(
        field(block, "note").is_some_and(|note| note.contains("Flaxative-only")),
        "{block}"
    );
}

/// `git` in the workspace: its output, or `None` when git is missing or the command fails.
fn git(args: &[&str]) -> Option<String> {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Plan Task 33 (Global Constraints, "Goldens"): against the merge base with the integration
/// branch, the only golden changed, removed or renamed is `settings_accessibility.png`; new
/// goldens are added files.
///
/// The base is `FLUXER_GOLDEN_BASE` when set, else `origin/cosmetics` on a task branch of the
/// sub-project (`cosmetics-*`). Skipped elsewhere, and where git, the base or the history to
/// the merge base is missing (CI checks out one commit, detached).
#[test]
fn changed_goldens_are_only_settings_accessibility() {
    let base = match std::env::var("FLUXER_GOLDEN_BASE") {
        Ok(base) if !base.is_empty() => base,
        _ => match git(&["rev-parse", "--abbrev-ref", "HEAD"]) {
            Some(branch) if branch.starts_with("cosmetics-") => "origin/cosmetics".to_owned(),
            other => {
                eprintln!("skipped: not on a cosmetics task branch ({other:?})");
                return;
            }
        },
    };
    let Some(merge_base) = git(&["merge-base", "HEAD", &base]) else {
        eprintln!("skipped: no merge base with {base}");
        return;
    };
    // The working tree too: a golden redrawn but not committed counts.
    let Some(changed) = git(&[
        "diff",
        "--name-only",
        "--diff-filter=DMRT",
        &merge_base,
        "--",
        "fixtures/golden",
    ]) else {
        eprintln!("skipped: git diff failed");
        return;
    };
    let others: Vec<&str> = changed
        .lines()
        .filter(|path| !path.is_empty() && *path != "fixtures/golden/settings_accessibility.png")
        .collect();
    assert!(
        others.is_empty(),
        "goldens changed that Task 33 may not change (against {base}): {others:?}"
    );
}
