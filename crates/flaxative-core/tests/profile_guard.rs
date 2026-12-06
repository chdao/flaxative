//! The guard of the settings screen over the profile form (Profile plan, Task 5; spec §6.2
//! "The guard", §13 D5): while the form is dirty and the Profile tab shows, another tab and
//! the close button flash the bar and do nothing else; the same tab and the settings'
//! "last tab" always pass; a clean form never holds anything.

#[path = "support/profile.rs"]
mod support;

use flaxative_core::event::SettingsTab;
use flaxative_core::profile_edit::ProfileField;
use flaxative_core::selectors::profile_edit as selectors;
use flaxative_core::{App, UserAction};
use support::*;

fn on_tab(dirty: bool) -> App {
    let mut app = app();
    open_tab(&mut app);
    if dirty {
        edit(&mut app, ProfileField::Pronouns("she/her".to_owned()));
    }
    app
}

#[test]
fn guard_table() {
    struct Row {
        action: UserAction,
        dirty: bool,
        passes: bool,
        then: Option<SettingsTab>,
    }
    let rows = [
        // Tab switch.
        Row {
            action: UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
            dirty: false,
            passes: true,
            then: Some(SettingsTab::VoiceVideo),
        },
        Row {
            action: UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
            dirty: true,
            passes: false,
            then: Some(SettingsTab::MyProfile),
        },
        // Close (the button and Escape both send it).
        Row {
            action: UserAction::CloseSettings,
            dirty: false,
            passes: true,
            then: None,
        },
        Row {
            action: UserAction::CloseSettings,
            dirty: true,
            passes: false,
            then: Some(SettingsTab::MyProfile),
        },
        // The same tab.
        Row {
            action: UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
            dirty: false,
            passes: true,
            then: Some(SettingsTab::MyProfile),
        },
        Row {
            action: UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
            dirty: true,
            passes: true,
            then: Some(SettingsTab::MyProfile),
        },
        // `OpenSettings(None)`: the last tab, which is this one.
        Row {
            action: UserAction::OpenSettings(None),
            dirty: false,
            passes: true,
            then: Some(SettingsTab::MyProfile),
        },
        Row {
            action: UserAction::OpenSettings(None),
            dirty: true,
            passes: true,
            then: Some(SettingsTab::MyProfile),
        },
    ];
    for row in rows {
        let mut app = on_tab(row.dirty);
        let draft = app.profile_edit.form.clone();
        let label = format!("{:?} dirty={}", row.action, row.dirty);
        let effects = app.apply(user(row.action));
        assert_eq!(app.ui.settings, row.then, "{label}");
        let flash = selectors::bar(&app).map_or(app.profile_edit.flash, |bar| bar.flash);
        if row.passes {
            assert_eq!(flash, 0, "{label}");
        } else {
            assert_eq!(flash, 1, "{label}");
            assert!(effects.is_empty(), "{label}: nothing else happens");
            assert_eq!(app.profile_edit.form, draft, "{label}: the draft stays");
        }
        if row.dirty {
            assert!(
                app.profile_edit.form.is_some(),
                "{label}: a dirty draft is never dropped"
            );
        }
    }
}

#[test]
fn flash_counts_up_once_per_blocked_action() {
    let mut app = on_tab(true);
    app.apply(user(UserAction::CloseSettings));
    assert_eq!(selectors::bar(&app).expect("bar").flash, 1);
    app.apply(user(UserAction::OpenSettings(Some(
        SettingsTab::Appearance,
    ))));
    assert_eq!(selectors::bar(&app).expect("bar").flash, 2);
    // An action that passes does not count.
    app.apply(user(UserAction::OpenSettings(Some(SettingsTab::MyProfile))));
    edit(&mut app, ProfileField::Bio("more".to_owned()));
    assert_eq!(selectors::bar(&app).expect("bar").flash, 2);
    // Once clean, leaving works and nothing flashes.
    app.apply(profile(flaxative_core::profile_edit::ProfileAction::Reset));
    app.apply(user(UserAction::CloseSettings));
    assert_eq!(app.ui.settings, None);
    assert_eq!(app.profile_edit.flash, 2);
}

#[test]
fn guard_holds_only_on_the_profile_tab() {
    // The settings were left another way with a dirty draft (spec §13 D5): opening them on
    // another tab, or closing them from there, is not the profile's to refuse.
    let mut app = on_tab(true);
    app.ui.settings = Some(SettingsTab::VoiceVideo);
    app.apply(user(UserAction::CloseSettings));
    assert_eq!(app.ui.settings, None);
    app.apply(user(UserAction::OpenSettings(Some(
        SettingsTab::Appearance,
    ))));
    assert_eq!(app.ui.settings, Some(SettingsTab::Appearance));
    assert_eq!(app.profile_edit.flash, 0);
    assert!(app.profile_edit.form.is_some(), "the draft waits");
}

#[test]
fn a_whitespace_only_draft_does_not_hold() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::Pronouns("they/them  ".to_owned()));
    app.apply(user(UserAction::OpenSettings(Some(
        SettingsTab::VoiceVideo,
    ))));
    assert_eq!(app.ui.settings, Some(SettingsTab::VoiceVideo));
    assert!(app.profile_edit.form.is_none());
}
