//! "What's new" in Advanced → Updates: the changelog of the manifest the last check fetched
//! (`CHANGELOG.md` through `tools/release/changelog.jq`), the versions newer than the one
//! running, folding, the up-to-date expander and the issue links. No I/O: manifests are parsed
//! from `fixtures/update/`.

use flaxative_core::selectors::{
    ChangeLine, SHOW_ALL_CHANGES, SHOW_FEWER_CHANGES, WHATS_NEW_FOLDED, update_settings, whats_new,
};
use flaxative_core::update::{
    BuildInfo, InstallCapability, UpdateAction, UpdateError, UpdateEvent, issue_url,
};
use flaxative_core::{
    App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistResult, UserAction,
};
use fluxer_proto::update::{
    ChangeKind, ChangelogEntry, ChangelogVersion, Channel, Manifest, PlatformKey, ReleaseVersion,
    parse_manifest,
};
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const CHANGELOG: &[u8] = include_bytes!("../../../fixtures/update/nightly_changelog.json");
const NIGHTLY: &[u8] = include_bytes!("../../../fixtures/update/nightly_v1.json");
const FEED: &str = "https://git.forked.io/charles/fluxer-native/releases/download/update-feed/";

fn v(text: &str) -> ReleaseVersion {
    text.parse().expect("a release version")
}

fn entry(kind: ChangeKind, text: &str, issue: Option<u32>) -> ChangelogEntry {
    ChangelogEntry {
        kind,
        text: text.to_owned(),
        issue,
    }
}

fn version(version: &str, entries: Vec<ChangelogEntry>) -> ChangelogVersion {
    ChangelogVersion {
        version: v(version),
        entries,
    }
}

fn texts(lines: &[ChangeLine]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
}

/// Nightly versions that order by run number, not as text (589 > 74, 1202 > 1130).
fn nightlies() -> Vec<ChangelogVersion> {
    use ChangeKind::{Fix, Highlight, Other};
    vec![
        version(
            "2026.1202.589",
            vec![
                entry(Fix, "fix 589", Some(1541)),
                entry(Highlight, "big 589", None),
            ],
        ),
        version("2026.1202.74", vec![entry(Other, "other 74", None)]),
        version(
            "2026.1130.570",
            vec![
                entry(Highlight, "big 570", Some(1528)),
                entry(Fix, "fix 570", None),
            ],
        ),
        version("2026.1129.550", vec![entry(Fix, "fix 550", None)]),
    ]
}

#[test]
fn offered_shows_versions_newer_than_installed_highlights_first() {
    let model = whats_new(
        &nightlies(),
        v("2026.1129.550"),
        Some(v("2026.1202.589")),
        true,
    )
    .expect("something new");
    assert_eq!(model.title, "What's new");
    assert!(!model.expander);
    assert_eq!(
        texts(&model.lines),
        ["big 589", "big 570", "fix 589", "fix 570", "other 74"]
    );
    assert!(model.lines[0].highlight && !model.lines[2].highlight);
    assert_eq!(model.lines[2].issue, Some(1541));
    assert_eq!(model.toggle, Some((SHOW_FEWER_CHANGES, false)));

    // Folded: the highlights only.
    let folded = whats_new(
        &nightlies(),
        v("2026.1129.550"),
        Some(v("2026.1202.589")),
        false,
    )
    .unwrap();
    assert_eq!(texts(&folded.lines), ["big 589", "big 570"]);
    assert_eq!(folded.toggle, Some((SHOW_ALL_CHANGES, true)));
    assert!(!folded.expanded);

    // Installed 2026.1202.74, offered 589: only 589's lines (74 is not newer than itself).
    let one = whats_new(
        &nightlies(),
        v("2026.1202.74"),
        Some(v("2026.1202.589")),
        true,
    )
    .unwrap();
    assert_eq!(texts(&one.lines), ["big 589", "fix 589"]);
    // Offered 2026.1202.74 to someone on 1130.570: nothing past the offered version.
    let upto = whats_new(
        &nightlies(),
        v("2026.1130.570"),
        Some(v("2026.1202.74")),
        true,
    )
    .unwrap();
    assert_eq!(texts(&upto.lines), ["other 74"]);
    // Nothing between installed and offered: no section.
    assert_eq!(
        whats_new(
            &nightlies(),
            v("2026.1202.589"),
            Some(v("2026.1202.600")),
            false
        ),
        None
    );
}

#[test]
fn without_highlights_the_first_lines_show_folded() {
    let many: Vec<ChangelogEntry> = (0..8)
        .map(|i| entry(ChangeKind::Fix, &format!("fix {i}"), None))
        .collect();
    let changelog = vec![version("2026.1202.9", many)];
    let folded = whats_new(&changelog, v("2026.1202.1"), Some(v("2026.1202.9")), false).unwrap();
    assert_eq!(folded.lines.len(), WHATS_NEW_FOLDED);
    assert_eq!(folded.toggle, Some((SHOW_ALL_CHANGES, true)));
    // Few lines: nothing to fold, no toggle.
    let changelog = vec![version(
        "2026.1202.9",
        vec![entry(ChangeKind::Other, "only", None)],
    )];
    let all = whats_new(&changelog, v("2026.1202.1"), Some(v("2026.1202.9")), false).unwrap();
    assert_eq!(texts(&all.lines), ["only"]);
    assert_eq!(all.toggle, None);
    // Many highlights fold to WHATS_NEW_FOLDED of them.
    let highlights: Vec<ChangelogEntry> = (0..9)
        .map(|i| entry(ChangeKind::Highlight, &format!("big {i}"), None))
        .collect();
    let changelog = vec![version("2026.1202.9", highlights)];
    let folded = whats_new(&changelog, v("2026.1202.1"), Some(v("2026.1202.9")), false).unwrap();
    assert_eq!(folded.lines.len(), WHATS_NEW_FOLDED);
}

#[test]
fn up_to_date_shows_the_installed_versions_lines_behind_an_expander() {
    let closed = whats_new(&nightlies(), v("2026.1130.570"), None, false).unwrap();
    assert_eq!(closed.title, "What's new in 2026.1130.570");
    assert!(closed.expander && !closed.expanded);
    assert!(closed.lines.is_empty());
    assert_eq!(closed.toggle, None);
    let open = whats_new(&nightlies(), v("2026.1130.570"), None, true).unwrap();
    assert_eq!(texts(&open.lines), ["big 570", "fix 570"]);
    // A version the changelog does not have: nothing.
    assert_eq!(whats_new(&nightlies(), v("2026.1201.1"), None, true), None);
    assert_eq!(whats_new(&[], v("2026.1130.570"), None, true), None);
}

// --- through the store --------------------------------------------------------------------

fn manifest(bytes: &[u8]) -> Manifest {
    parse_manifest(bytes, &Url::parse(FEED).unwrap(), Channel::Nightly).expect("fixture parses")
}

fn app_on(installed: &str) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").unwrap(),
    ));
    let mut settings = LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned());
    // Offered releases stay `Available` (no background download).
    settings.update.automatic = false;
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    app.apply(CoreEvent::Update(UpdateEvent::Started {
        build: BuildInfo {
            version: Some(v(installed)),
            channel: Channel::Nightly,
            commit: "0123456789ab".to_owned(),
            platform: Some(PlatformKey::LinuxX86_64),
        },
        install: InstallCapability::Restart,
        install_location: None,
        now_ms: 1_000,
    }));
    app
}

fn act(app: &mut App, action: UpdateAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Update(action)))
}

fn check(app: &mut App, result: Result<Option<Manifest>, UpdateError>) {
    act(app, UpdateAction::CheckNow);
    app.apply(CoreEvent::Update(UpdateEvent::Checked {
        channel: Channel::Nightly,
        result,
        now_ms: 20_000,
    }));
}

#[test]
fn an_offered_update_brings_its_changelog_and_folds() {
    let mut app = app_on("2026.1101.7");
    check(&mut app, Ok(Some(manifest(CHANGELOG))));
    let model = update_settings(&app).whats_new.expect("What's new");
    // Both fixture versions are newer than 2026.1101.7; the one highlight shows folded.
    assert_eq!(texts(&model.lines), ["Community banners per community"]);
    assert_eq!(model.toggle, Some((SHOW_ALL_CHANGES, true)));
    act(&mut app, UpdateAction::ShowAllChanges(true));
    let model = update_settings(&app).whats_new.unwrap();
    assert_eq!(
        texts(&model.lines),
        [
            "Community banners per community",
            "Voice moves keep the connection",
            "Mixed-direction text renders",
            "A new tray icon",
        ]
    );
    act(&mut app, UpdateAction::ShowAllChanges(false));
    assert_eq!(update_settings(&app).whats_new.unwrap().lines.len(), 1);

    // A manifest without a changelog (an older release): the section hides itself.
    check(&mut app, Ok(Some(manifest(NIGHTLY))));
    assert_eq!(update_settings(&app).whats_new, None);
}

#[test]
fn up_to_date_offers_the_installed_versions_lines() {
    let mut app = app_on("2026.1113.412");
    // The feed is at this version (its commit is not the build's, which is fine).
    check(&mut app, Ok(Some(manifest(CHANGELOG))));
    let model = update_settings(&app).whats_new.expect("What's new in");
    assert_eq!(model.title, "What's new in 2026.1113.412");
    assert!(model.lines.is_empty());
    act(&mut app, UpdateAction::ShowAllChanges(true));
    let model = update_settings(&app).whats_new.unwrap();
    assert_eq!(model.lines.len(), 3);
    // No manifest (404): nothing.
    check(&mut app, Ok(None));
    assert_eq!(update_settings(&app).whats_new, None);
}

#[test]
fn a_malformed_changelog_hides_the_section() {
    let mut value: Value = serde_json::from_slice(CHANGELOG).unwrap();
    value["changelog"] = json!({"not": "a list"});
    let bytes = serde_json::to_vec(&value).unwrap();
    let mut app = app_on("2026.1101.7");
    check(&mut app, Ok(Some(manifest(&bytes))));
    assert!(update_settings(&app).status_line.is_some());
    assert_eq!(update_settings(&app).whats_new, None);
}

#[test]
fn an_issue_number_opens_its_page_on_the_tracker() {
    let mut app = app_on("2026.1101.7");
    let effects = act(&mut app, UpdateAction::OpenIssue(1541));
    assert!(
        matches!(effects.as_slice(), [Effect::OpenUrl(url)]
            if url.as_str() == "https://git.forked.io/charles/fluxer-native/issues/1541"),
        "{effects:?}"
    );
    for bad in [0, 10_000_000, u32::MAX] {
        assert!(
            act(&mut app, UpdateAction::OpenIssue(bad)).is_empty(),
            "{bad}"
        );
        assert_eq!(issue_url(bad), None);
    }
}
