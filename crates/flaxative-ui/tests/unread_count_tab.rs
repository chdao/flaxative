//! The unread count tab of the guild rail (unread counts plan, Task 14; spec §8): a
//! community that is not selected and whose number is known draws the count tab ("1" to
//! "99", then "99+") in place of its pill; the selected one keeps its bar (D7); the DM button
//! and the DMs never take a number (D12); without the capability every rail is today's.
//!
//! The scenes of the task are screenshot tests of `tests/screenshots.rs` (built from
//! `common::unread_counts`), where the suite looks for every golden
//! (`tests/screenshot_suite.rs`, `UNREAD_COUNT_SCREENS`).

use flaxative_core::App;
use flaxative_core::selectors::VoiceBadge;
use flaxative_ui::screens::main::{
    COUNT_TAB_MIN_WIDTH, GuildRailItem, LeftEdge, RailModel, count_tab_text, count_tab_width,
    left_edge, rail_model,
};

mod common;

use common::unread_counts::{accounts_client, rail_app, voice_app};

/// What each community of a rail draws on its left edge, by name.
fn edges(guilds: &[GuildRailItem]) -> Vec<(&str, LeftEdge)> {
    guilds
        .iter()
        .map(|guild| {
            (
                guild.name.as_str(),
                left_edge(guild.selected, guild.unread, guild.unread_count),
            )
        })
        .collect()
}

#[test]
fn count_tab_text_caps_at_99_plus() {
    assert_eq!(count_tab_text(1), "1");
    assert_eq!(count_tab_text(9), "9");
    assert_eq!(count_tab_text(42), "42");
    assert_eq!(count_tab_text(99), "99");
    assert_eq!(count_tab_text(100), "99+");
    assert_eq!(count_tab_text(5000), "99+");
    assert_eq!(count_tab_text(u32::MAX), "99+");
}

/// Spec §8.1: at least 16 px; the text with 9 px of padding, in whole pixels.
#[test]
fn count_tab_grows_with_its_text() {
    flaxative_ui::testing::load_fonts();
    let one = count_tab_width("1");
    let two = count_tab_width("42");
    let plus = count_tab_width("99+");
    assert!((one - COUNT_TAB_MIN_WIDTH).abs() < f32::EPSILON, "{one}");
    assert!(two > COUNT_TAB_MIN_WIDTH, "{two}");
    assert!(plus > two, "{plus} > {two}");
    for width in [one, two, plus] {
        assert!((width - width.round()).abs() < f32::EPSILON, "{width}");
    }
}

/// Spec §8.3: selected → the bar, whatever the count; a known count of at least 1 → the
/// tab; else unread → the pill; else nothing.
#[test]
fn the_left_edge_rule() {
    assert_eq!(left_edge(true, true, Some(5)), LeftEdge::Bar);
    assert_eq!(left_edge(true, false, None), LeftEdge::Bar);
    assert_eq!(left_edge(false, true, Some(3)), LeftEdge::Count(3));
    assert_eq!(left_edge(false, true, Some(100)), LeftEdge::Count(100));
    assert_eq!(left_edge(false, true, None), LeftEdge::Pill);
    assert_eq!(left_edge(false, true, Some(0)), LeftEdge::Pill);
    assert_eq!(left_edge(false, false, None), LeftEdge::Nothing);
}

/// Review Focus 5: the apps of the existing rail scenes have no capability, so no community
/// has a number and every rail draws what it drew before.
#[test]
fn rail_without_the_capability_is_unchanged() {
    let apps: Vec<(&str, App)> = vec![
        ("textchat", common::textchat_app(None)),
        ("unread dms", common::app_with_unread_dms()),
        ("history", common::app_with_history(Vec::new())),
        ("second world", common::second_world_app()),
        ("demo2", common::demo2_app()),
        ("dailyuse", common::dailyuse_app()),
        ("counts world on a server without counts", rail_app(false)),
    ];
    for (name, app) in &apps {
        assert!(!app.unread_counts_supported(), "{name}");
        let rail = RailModel::solo(app);
        for guild in rail.groups.iter().flat_map(|group| &group.guilds) {
            assert_eq!(guild.unread_count, None, "{name}: {}", guild.name);
        }
    }
    // The same world without the capability: every unread community its plain pill.
    let rail = RailModel::solo(&rail_app(false));
    assert_eq!(
        edges(&rail.groups[0].guilds),
        [
            ("All Read", LeftEdge::Nothing),
            ("Three New", LeftEdge::Pill),
            ("Forty Two", LeftEdge::Pill),
            ("Firehose", LeftEdge::Pill),
            ("Pings", LeftEdge::Pill),
            ("Back Room", LeftEdge::Pill),
            ("Lounge", LeftEdge::Bar),
            ("Hushed", LeftEdge::Nothing),
        ]
    );
    let client = common::client_with(
        vec![common::app_with_unread_dms(), common::second_world_app()],
        0,
    );
    for guild in rail_model(&client).groups.iter().flat_map(|g| &g.guilds) {
        assert_eq!(guild.unread_count, None, "{}", guild.name);
    }
}

/// `rail_unread_counts`: what the scene shows, read from the rail model.
#[test]
fn the_scene_shows_numbers_pills_the_bar_and_nothing() {
    let app = rail_app(true);
    assert!(app.unread_counts_supported());
    let rail = RailModel::solo(&app);
    let group = &rail.groups[0];
    assert_eq!(
        edges(&group.guilds),
        [
            ("All Read", LeftEdge::Nothing),
            ("Three New", LeftEdge::Count(3)),
            ("Forty Two", LeftEdge::Count(42)),
            ("Firehose", LeftEdge::Count(100)),
            ("Pings", LeftEdge::Count(7)),
            // One channel's count is unknown: never a partial sum.
            ("Back Room", LeftEdge::Pill),
            // D7: the selected community keeps its bar.
            ("Lounge", LeftEdge::Bar),
            // Muted: nothing, as today.
            ("Hushed", LeftEdge::Nothing),
        ]
    );
    let pings = &group.guilds[4];
    assert_eq!(pings.mentions, 2, "the mention badge stays beside the tab");
}

/// `rail_unread_counts_voice`: the tab, the mention badge and the voice badge at once.
#[test]
fn the_voice_scene_has_all_three() {
    let rail = RailModel::solo(&voice_app());
    let night = &rail.groups[0].guilds[1];
    assert_eq!(night.name, "Voice Night");
    assert_eq!(
        left_edge(night.selected, night.unread, night.unread_count),
        LeftEdge::Count(12)
    );
    assert_eq!(night.mentions, 3);
    assert_eq!(night.voice, Some(VoiceBadge::Voice));
    let quiet = &rail.groups[0].guilds[2];
    assert_eq!(
        left_edge(quiet.selected, quiet.unread, quiet.unread_count),
        LeftEdge::Nothing
    );
    assert_eq!(quiet.voice, Some(VoiceBadge::Voice));
}

/// `rail_unread_counts_accounts`: each group follows its own server; a collapsed group's DM
/// button carries the plain pill of what it hides, never a number (spec §8.4, D12).
#[test]
fn a_collapsed_group_shows_no_number() {
    let rail = rail_model(&accounts_client());
    let [front, upstream, collapsed] = rail.groups.as_slice() else {
        panic!("three groups: {rail:?}");
    };
    assert_eq!(
        edges(&front.guilds),
        [
            ("Lounge", LeftEdge::Bar),
            ("Three New", LeftEdge::Count(3)),
            ("Firehose", LeftEdge::Count(100)),
        ]
    );
    assert_eq!(
        edges(&upstream.guilds),
        [("Three New", LeftEdge::Pill), ("Pings", LeftEdge::Pill)]
    );
    assert_eq!(upstream.guilds[1].mentions, 2);
    assert!(collapsed.collapsed);
    assert!(collapsed.guilds.is_empty());
    assert!(collapsed.home.unread, "the hidden numbers become the pill");
    assert_eq!(
        left_edge(collapsed.home.selected, collapsed.home.unread, None),
        LeftEdge::Pill
    );
}
