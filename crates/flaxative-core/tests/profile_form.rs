//! The profile form (Profile plan, Task 5; spec §6.2, §6.3, §9): its life, filling,
//! editing within the limits, the trimmed dirty test, Reset, Save with only the changed
//! members, the answer, the failure, changes from elsewhere, the preview, and a property
//! test over any sequence of those.

#[path = "support/profile.rs"]
mod support;

use std::collections::BTreeMap;
use std::time::Duration;

use flaxative_core::admin::form::ImageValue;
use flaxative_core::event::SettingsTab;
use flaxative_core::profile_edit::{self, ProfileAction, ProfileDraft, ProfileField};
use flaxative_core::selectors::profile_edit as selectors;
use flaxative_core::{CoreError, CoreEvent, UserAction};
use proptest::prelude::*;
use support::*;

fn form_draft(app: &flaxative_core::App) -> ProfileDraft {
    app.profile_edit
        .form
        .as_ref()
        .expect("the form is open")
        .draft
        .clone()
}

#[test]
fn opening_the_tab_builds_the_form() {
    let mut app = app();
    assert!(app.profile_edit.form.is_none());
    let effects = open_tab(&mut app);
    assert!(sent(&effects).is_empty());
    let form = app.profile_edit.form.as_ref().expect("built");
    assert_eq!(form.server, ProfileDraft::from_user(&me(&app)));
    assert_eq!(form.draft, form.server);
    let draft = &form.draft;
    assert_eq!(draft.global_name, "Charlie");
    assert_eq!(draft.pronouns, "they/them");
    assert_eq!(draft.bio, "Hello there");
    assert_eq!(draft.accent_color, Some(0x0011_2233));
    assert_eq!(
        draft.avatar,
        ImageValue::Server(Some("6d0f3b1e".to_owned()))
    );
    assert_eq!(
        draft.banner,
        ImageValue::Server(Some("e47d52a8".to_owned()))
    );
    assert!(selectors::bar(&app).is_none());
    // Opening the settings on their last tab (the Profile tab) builds it too.
    let mut app = support::app();
    app.apply(user(UserAction::OpenSettings(None)));
    assert!(app.profile_edit.form.is_some());
}

#[test]
fn clean_form_is_dropped_on_leaving() {
    let mut app = app();
    open_tab(&mut app);
    app.apply(user(UserAction::OpenSettings(Some(
        SettingsTab::VoiceVideo,
    ))));
    assert!(app.profile_edit.form.is_none());
    assert_eq!(app.ui.settings, Some(SettingsTab::VoiceVideo));
    open_tab(&mut app);
    app.apply(user(UserAction::CloseSettings));
    assert!(app.profile_edit.form.is_none());
    assert_eq!(app.ui.settings, None);
}

#[test]
fn dirty_form_survives_leaving_and_reopening() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::Bio("A draft".to_owned()));
    // The settings screen left by another route than its own navigation (spec §13 D5):
    // the draft waits.
    app.ui.settings = None;
    app.apply(user(UserAction::OpenSettings(Some(
        SettingsTab::VoiceVideo,
    ))));
    assert_eq!(form_draft(&app).bio, "A draft");
    open_tab(&mut app);
    assert_eq!(form_draft(&app).bio, "A draft");
    assert!(selectors::bar(&app).is_some());
}

#[test]
fn logout_drops_it() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::Bio("A draft".to_owned()));
    app.apply(user(UserAction::Logout));
    assert!(app.profile_edit.form.is_none());
    assert_eq!(app.profile_edit.flash, 0);
    assert!(app.profile_edit.write.is_none());
}

#[test]
fn whitespace_only_change_is_not_dirty() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::GlobalName("  Charlie ".to_owned()));
    edit(&mut app, ProfileField::Bio("Hello there\n".to_owned()));
    assert!(!profile_edit::dirty(
        app.profile_edit.form.as_ref().expect("form")
    ));
    assert!(selectors::bar(&app).is_none());
    // The field shows what was typed.
    assert_eq!(selectors::page(&app).global_name, "  Charlie ");
    let effects = save(&mut app);
    assert!(sent(&effects).is_empty());
    // A clean form goes when the tab is left, and the guard lets it.
    app.apply(user(UserAction::CloseSettings));
    assert_eq!(app.ui.settings, None);
    assert!(app.profile_edit.form.is_none());
}

#[test]
fn text_is_cut_at_its_limit() {
    let mut app = app();
    grant(&mut app, false, false, 10 * MIB, 10);
    open_tab(&mut app);
    edit(&mut app, ProfileField::GlobalName("x".repeat(40)));
    assert_eq!(form_draft(&app).global_name, "x".repeat(32));
    edit(&mut app, ProfileField::Pronouns("p".repeat(50)));
    assert_eq!(form_draft(&app).pronouns, "p".repeat(40));
    // The bio counts UTF-16 units: the astral character is two of them and is not split.
    edit(&mut app, ProfileField::Bio("abcdefgh\u{1F600}z".to_owned()));
    assert_eq!(form_draft(&app).bio, "abcdefgh\u{1F600}");
    assert_eq!(selectors::page(&app).bio_length, 10);
    edit(&mut app, ProfileField::Bio("abcdefghi\u{1F600}".to_owned()));
    assert_eq!(form_draft(&app).bio, "abcdefghi");
    // Without a limit document the bio's maximum is 320.
    app.session.limits = None;
    edit(&mut app, ProfileField::Bio("b".repeat(400)));
    assert_eq!(form_draft(&app).bio.len(), 320);
}

#[test]
fn reset_restores_everything() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::GlobalName("Other".to_owned()));
    edit(&mut app, ProfileField::Avatar(Some(png(1))));
    edit(&mut app, ProfileField::Banner(None));
    edit(&mut app, ProfileField::AccentColor(None));
    app.apply(profile(ProfileAction::Reset));
    let form = app.profile_edit.form.as_ref().expect("form");
    assert_eq!(form.draft, form.server);
    assert!(selectors::bar(&app).is_none());
    assert!(app.profile_edit.notice.is_none());
}

#[test]
fn save_sends_only_changed_members() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::Pronouns("  she/her  ".to_owned()));
    let request = only_sent(&save(&mut app));
    assert_eq!(request.patch.pronouns, Some(Some("she/her".to_owned())));
    assert_eq!(request.patch.global_name, None);
    assert_eq!(request.patch.bio, None);
    assert_eq!(request.patch.accent_color, None);
    assert_eq!(request.patch.avatar, None);
    assert_eq!(request.patch.banner, None);
    assert_eq!(request.patch.username, None);
    assert_eq!(request.patch.mention_flags, None);
    assert!(request.avatar.is_none() && request.banner.is_none());
    assert!(!request.sudo, "a profile save goes plainly");
    assert_eq!(app.profile_edit.write, Some(request.id));
    assert!(selectors::bar(&app).expect("bar").saving);
}

/// Profile local time (#1094): the first zone chosen shows it to everyone
/// (`handleTimezoneChange`); the switches set their bit; the save sends both; "Not set" is
/// `null`. The list resolves a zone saved under another identifier of its group.
#[test]
fn time_zone_and_who_sees_it() {
    use fluxer_proto::{PROFILE_FIELD_EVERYONE, PROFILE_FIELD_FRIENDS};
    let mut app = app();
    open_tab(&mut app);
    assert_eq!(selectors::page(&app).timezone, None);
    assert_eq!(
        selectors::page(&app).timezone_privacy,
        PROFILE_FIELD_EVERYONE
    );
    edit(
        &mut app,
        ProfileField::TimezonePrivacy {
            flag: PROFILE_FIELD_EVERYONE,
            on: false,
        },
    );
    edit(
        &mut app,
        ProfileField::Timezone(Some("Europe/Paris".to_owned())),
    );
    assert_eq!(form_draft(&app).timezone_privacy, PROFILE_FIELD_EVERYONE);
    edit(
        &mut app,
        ProfileField::TimezonePrivacy {
            flag: PROFILE_FIELD_EVERYONE,
            on: false,
        },
    );
    edit(
        &mut app,
        ProfileField::TimezonePrivacy {
            flag: PROFILE_FIELD_FRIENDS,
            on: true,
        },
    );
    // A bit outside the three is dropped.
    edit(
        &mut app,
        ProfileField::TimezonePrivacy {
            flag: 1 << 7,
            on: true,
        },
    );
    let page = selectors::page(&app);
    assert_eq!(page.timezone.as_deref(), Some("Europe/Paris"));
    assert_eq!(page.timezone_privacy, PROFILE_FIELD_FRIENDS);
    let request = only_sent(&save(&mut app));
    assert_eq!(
        request.patch.timezone,
        Some(Some("Europe/Paris".to_owned()))
    );
    assert_eq!(
        request.patch.timezone_privacy_flags,
        Some(PROFILE_FIELD_FRIENDS)
    );
    assert_eq!(request.patch.bio, None);
    app.apply(answer(&app, |user| {
        user.timezone = Some("Europe/Paris".to_owned());
        user.timezone_privacy_flags = Some(PROFILE_FIELD_FRIENDS);
    }));
    assert!(selectors::bar(&app).is_none(), "saved");
    // "Not set": `null`; the flags stay as they are.
    edit(&mut app, ProfileField::Timezone(None));
    let request = only_sent(&save(&mut app));
    assert_eq!(request.patch.timezone, Some(None));
    assert_eq!(request.patch.timezone_privacy_flags, None);
    // `findTimeZone`: a zone of a group is its group's entry.
    let eastern = profile_edit::time_zone("America/Detroit").expect("listed");
    assert_eq!(eastern.name, "America/New_York");
    assert!(eastern.label.starts_with("UTC-05:00 Eastern Time"));
    assert!(profile_edit::time_zone("Nowhere/Else").is_none());
    assert!(profile_edit::time_zone("UTC").is_some());
}

#[test]
fn emptied_text_is_null() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::GlobalName("   ".to_owned()));
    edit(&mut app, ProfileField::Bio(String::new()));
    let request = only_sent(&save(&mut app));
    assert_eq!(request.patch.global_name, Some(None));
    assert_eq!(request.patch.bio, Some(None));
    assert_eq!(request.patch.pronouns, None);
}

#[test]
fn removed_avatar_is_null() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::Avatar(None));
    edit(&mut app, ProfileField::Banner(None));
    assert!(!selectors::page(&app).has_avatar);
    let request = only_sent(&save(&mut app));
    assert_eq!(request.patch.avatar, Some(None));
    assert_eq!(request.patch.banner, Some(None));
    assert!(request.avatar.is_none() && request.banner.is_none());
}

#[test]
fn picked_avatar_rides_as_a_file() {
    let mut app = app();
    grant(&mut app, false, true, 10 * MIB, 320);
    open_tab(&mut app);
    edit(&mut app, ProfileField::Avatar(Some(png(1))));
    edit(&mut app, ProfileField::Banner(Some(png(2))));
    let request = only_sent(&save(&mut app));
    assert_eq!(request.avatar, Some(png(1)));
    assert_eq!(request.banner, Some(png(2)));
    // The runtime fills the members from the files; the store never holds a stale hash.
    assert_eq!(request.patch.avatar, None);
    assert_eq!(request.patch.banner, None);
}

#[test]
fn accent_default_is_null() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::AccentColor(None));
    let request = only_sent(&save(&mut app));
    assert_eq!(request.patch.accent_color, Some(None));
    app.apply(answer(&app, |user| user.accent_color = None));
    edit(&mut app, ProfileField::AccentColor(Some(0x00FF_0000)));
    let request = only_sent(&save(&mut app));
    assert_eq!(request.patch.accent_color, Some(Some(0x00FF_0000)));
}

#[test]
fn no_second_save_while_one_is_out() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::Bio("one".to_owned()));
    let first = only_sent(&save(&mut app));
    edit(&mut app, ProfileField::Bio("two".to_owned()));
    assert!(sent(&save(&mut app)).is_empty());
    assert_eq!(app.profile_edit.write, Some(first.id));
}

#[test]
fn reset_waits_while_a_save_is_out() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::Bio("Sent".to_owned()));
    save(&mut app);
    app.apply(profile(ProfileAction::Reset));
    assert_eq!(form_draft(&app).bio, "Sent");
    app.apply(answer(&app, |user| user.bio = Some("Sent".to_owned())));
    assert!(selectors::bar(&app).is_none());
}

#[test]
fn saved_settles_and_toasts() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::Bio("New bio".to_owned()));
    save(&mut app);
    app.apply(answer(&app, |user| user.bio = Some("New bio".to_owned())));
    assert!(app.profile_edit.write.is_none());
    assert!(selectors::bar(&app).is_none());
    assert_eq!(me(&app).bio.as_deref(), Some("New bio"));
    let form = app.profile_edit.form.as_ref().expect("still on the tab");
    assert_eq!(form.server.bio, "New bio");
    assert!(!form.saving);
    // The toast of the settings forms (the community Overview's "Community updated").
    assert_eq!(
        app.admin.toast.as_deref(),
        Some(profile_edit::PROFILE_UPDATED)
    );
    assert_eq!(profile_edit::PROFILE_UPDATED, "Profile updated");
}

#[test]
fn edits_after_save_survive_the_answer() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::Bio("Sent".to_owned()));
    edit(&mut app, ProfileField::Pronouns("sent/pronouns".to_owned()));
    save(&mut app);
    edit(&mut app, ProfileField::Bio("Typed after".to_owned()));
    app.apply(answer(&app, |user| {
        user.bio = Some("Sent".to_owned());
        user.pronouns = Some("sent/pronouns".to_owned());
    }));
    let form = app.profile_edit.form.as_ref().expect("form");
    assert_eq!(form.draft.bio, "Typed after");
    assert_eq!(form.draft.pronouns, "sent/pronouns");
    assert!(selectors::bar(&app).is_some());
}

#[test]
fn failure_keeps_the_draft_and_shows_the_message() {
    let mut app = app();
    grant(&mut app, false, true, 10 * MIB, 320);
    open_tab(&mut app);
    edit(&mut app, ProfileField::GlobalName("everyone".to_owned()));
    edit(&mut app, ProfileField::Avatar(Some(png(1))));
    let request = only_sent(&save(&mut app));
    app.apply(CoreEvent::EffectFailed {
        id: request.id,
        error: CoreError::Http {
            status: 400,
            code: Some("INVALID_FORM_BODY".to_owned()),
            message: "This display name is reserved.".to_owned(),
        },
    });
    let bar = selectors::bar(&app).expect("still dirty");
    assert!(!bar.saving);
    assert_eq!(bar.error.as_deref(), Some("This display name is reserved."));
    let draft = form_draft(&app);
    assert_eq!(draft.global_name, "everyone");
    assert_eq!(
        draft.avatar,
        ImageValue::Picked(png(1)),
        "a refused picture stays picked"
    );
    assert!(app.profile_edit.write.is_none());
    assert!(app.admin.toast.is_none());
    // No body: the original's generic sentence.
    let request = only_sent(&save(&mut app));
    assert!(selectors::bar(&app).expect("bar").error.is_none());
    app.apply(CoreEvent::EffectFailed {
        id: request.id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert_eq!(
        selectors::bar(&app).expect("bar").error.as_deref(),
        Some("An unexpected error occurred. Try again.")
    );
    // Reset takes the error away.
    app.apply(profile(ProfileAction::Reset));
    assert!(
        app.profile_edit
            .form
            .as_ref()
            .expect("form")
            .error
            .is_none()
    );
}

/// #1560: a validation refusal naming the form's fields shows under them, not in the bar;
/// a field's message goes when it is edited, the rest on the next save; a field the form has
/// not got goes to the bar.
#[test]
fn field_refusals_show_under_their_fields() {
    use fluxer_proto::errors::ApiFieldError;
    let field = |path: &str, message: &str| ApiFieldError {
        path: path.to_owned(),
        code: None,
        message: message.to_owned(),
    };
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::Pronouns("they/them".to_owned()));
    edit(&mut app, ProfileField::Bio("hello".to_owned()));
    let request = only_sent(&save(&mut app));
    app.apply(CoreEvent::EffectFailed {
        id: request.id,
        error: CoreError::Invalid {
            message: "Pronouns are too long. Bio has a banned word.".to_owned(),
            fields: vec![
                field("pronouns", "Pronouns are too long."),
                field("bio", "Bio has a banned word."),
            ],
        },
    });
    let bar = selectors::bar(&app).expect("still dirty");
    assert!(!bar.saving);
    assert!(bar.error.is_none(), "the messages are under the fields");
    let page = selectors::page(&app);
    assert_eq!(
        page.errors.pronouns.as_deref(),
        Some("Pronouns are too long.")
    );
    assert_eq!(page.errors.bio.as_deref(), Some("Bio has a banned word."));
    assert!(page.errors.global_name.is_none());
    // Editing the bio takes its message away, not the pronouns'.
    edit(&mut app, ProfileField::Bio("hello there".to_owned()));
    let page = selectors::page(&app);
    assert!(page.errors.bio.is_none());
    assert!(page.errors.pronouns.is_some());
    // The next save starts clean; a field the form has not got is the bar's.
    let request = only_sent(&save(&mut app));
    assert!(selectors::page(&app).errors.is_empty());
    app.apply(CoreEvent::EffectFailed {
        id: request.id,
        error: CoreError::Invalid {
            message: "x".to_owned(),
            fields: vec![
                field("global_name", "Display name is reserved."),
                field("flags", "Not yours to set."),
            ],
        },
    });
    assert_eq!(
        selectors::page(&app).errors.global_name.as_deref(),
        Some("Display name is reserved.")
    );
    assert_eq!(
        selectors::bar(&app).expect("bar").error.as_deref(),
        Some("Not yours to set.")
    );
    // Reset clears them all.
    app.apply(profile(ProfileAction::Reset));
    assert!(selectors::page(&app).errors.is_empty());
}

#[test]
fn rate_limited_shows_the_wait() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::Bio("x".to_owned()));
    for (wait, text) in [
        (
            Duration::from_secs(3),
            "You're being rate limited. Wait 3 seconds before trying again.",
        ),
        (
            Duration::from_millis(400),
            "You're being rate limited. Wait 1 second before trying again.",
        ),
        (
            Duration::from_secs(60),
            "You're being rate limited. Wait 1 minute before trying again.",
        ),
        (
            Duration::from_secs(125),
            "You're being rate limited. Wait 2 minutes and 5 seconds before trying again.",
        ),
        (
            Duration::ZERO,
            "Slow down \u{2014} wait a moment before trying again.",
        ),
    ] {
        let request = only_sent(&save(&mut app));
        app.apply(CoreEvent::EffectFailed {
            id: request.id,
            error: CoreError::RateLimited { retry_after: wait },
        });
        assert_eq!(
            selectors::bar(&app).expect("bar").error.as_deref(),
            Some(text)
        );
    }
}

#[test]
fn a_failure_of_another_request_is_not_the_saves() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::Bio("x".to_owned()));
    let request = only_sent(&save(&mut app));
    app.apply(CoreEvent::EffectFailed {
        id: flaxative_core::EffectId(request.id.0 + 1000),
        error: CoreError::Network("offline".to_owned()),
    });
    assert!(selectors::bar(&app).expect("bar").saving);
}

#[test]
fn user_update_refills_a_clean_form() {
    let mut app = app();
    open_tab(&mut app);
    app.apply(user_update(&app, |user| {
        user.bio = Some("From the phone".to_owned());
        user.avatar = None;
    }));
    let form = app.profile_edit.form.as_ref().expect("form");
    assert_eq!(form.draft.bio, "From the phone");
    assert_eq!(form.draft.avatar, ImageValue::Server(None));
    assert!(!profile_edit::dirty(form));
}

#[test]
fn user_update_keeps_touched_fields() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::Bio("Mine".to_owned()));
    app.apply(user_update(&app, |user| {
        user.bio = Some("From the phone".to_owned());
        user.pronouns = Some("he/him".to_owned());
    }));
    let form = app.profile_edit.form.as_ref().expect("form");
    assert_eq!(form.draft.bio, "Mine");
    assert_eq!(form.draft.pronouns, "he/him");
    assert_eq!(form.server.bio, "From the phone");
    let request = only_sent(&save(&mut app));
    assert_eq!(request.patch.bio, Some(Some("Mine".to_owned())));
    assert_eq!(request.patch.pronouns, None);
}

#[test]
fn own_save_then_user_update_is_a_no_op() {
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::Bio("Saved".to_owned()));
    save(&mut app);
    let saved = answer(&app, |user| user.bio = Some("Saved".to_owned()));
    app.apply(saved);
    let before = app.profile_edit.clone();
    let effects = app.apply(user_update(&app, |_| {}));
    assert_eq!(app.profile_edit, before);
    assert!(sent(&effects).is_empty());
}

#[test]
fn an_edit_back_to_the_old_value_during_a_save_survives_a_remote_change() {
    // Found by the property below: while a save is out, a field set back to the server's
    // old value is still the user's, and a `USER_UPDATE` must not take it.
    let mut app = app();
    open_tab(&mut app);
    edit(&mut app, ProfileField::GlobalName("Sent".to_owned()));
    save(&mut app);
    edit(&mut app, ProfileField::GlobalName("Charlie".to_owned()));
    app.apply(user_update(&app, |user| {
        user.global_name = Some("Remote".to_owned());
    }));
    assert_eq!(form_draft(&app).global_name, "Charlie");
    app.apply(answer(&app, |user| {
        user.global_name = Some("Sent".to_owned())
    }));
    assert_eq!(form_draft(&app).global_name, "Charlie");
    assert!(selectors::bar(&app).is_some());
}

#[test]
fn preview_follows_the_draft() {
    let mut app = app();
    open_tab(&mut app);
    edit(
        &mut app,
        ProfileField::GlobalName("Preview Name".to_owned()),
    );
    edit(&mut app, ProfileField::Pronouns("xe/xem".to_owned()));
    edit(&mut app, ProfileField::Bio("**bold** bio".to_owned()));
    edit(&mut app, ProfileField::AccentColor(Some(0x00AB_CDEF)));
    edit(&mut app, ProfileField::Banner(None));
    let card = selectors::preview(&app);
    assert!(card.is_self);
    assert_eq!(card.display_name, "Preview Name");
    assert_eq!(card.pronouns.as_deref(), Some("xe/xem"));
    assert_eq!(card.bio.as_deref(), Some("**bold** bio"));
    assert_eq!(card.accent, 0x00AB_CDEF);
    assert!(
        card.banner.is_none(),
        "a removed banner is gone from the preview"
    );
    // An emptied display name shows the username, as the card does.
    edit(&mut app, ProfileField::GlobalName(String::new()));
    assert_eq!(selectors::preview(&app).display_name, me(&app).username);
    // A removed avatar shows the default one.
    edit(&mut app, ProfileField::Avatar(None));
    assert!(matches!(
        selectors::preview(&app).avatar,
        flaxative_core::Avatar::Default(_)
    ));
}

#[test]
fn page_shows_the_draft_and_the_limits() {
    let mut app = app();
    grant(&mut app, true, true, 5 * MIB, 190);
    open_tab(&mut app);
    edit(&mut app, ProfileField::Bio("\u{1F600}".to_owned()));
    let page = selectors::page(&app);
    assert_eq!(page.bio_length, 2);
    assert_eq!(page.limits.bio_max, 190);
    assert!(page.limits.banner && page.limits.animated_avatar);
    assert_eq!(page.global_name_placeholder, me(&app).username);
    assert!(page.has_avatar && page.has_banner);
}

// The property: any sequence of edits, resets, saves, answers, failures and changes from
// elsewhere never sends a member the user did not change and never loses an edit.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Text {
    GlobalName,
    Pronouns,
    Bio,
}

#[derive(Clone, Debug)]
enum Step {
    Edit(Text, &'static str),
    Accent(Option<u32>),
    RemoveAvatar,
    PickAvatar,
    Reset,
    Save,
    Answer,
    Fail,
    Remote(Text, &'static str),
}

fn step() -> impl Strategy<Value = Step> {
    let text = prop_oneof![
        Just(Text::GlobalName),
        Just(Text::Pronouns),
        Just(Text::Bio)
    ];
    prop_oneof![
        3 => (text.clone(), prop_oneof![Just("a"), Just("b"), Just("")])
            .prop_map(|(field, value)| Step::Edit(field, value)),
        1 => prop_oneof![Just(None), Just(Some(1_u32)), Just(Some(2_u32))].prop_map(Step::Accent),
        1 => Just(Step::RemoveAvatar),
        1 => Just(Step::PickAvatar),
        1 => Just(Step::Reset),
        2 => Just(Step::Save),
        2 => Just(Step::Answer),
        1 => Just(Step::Fail),
        2 => (text, prop_oneof![Just("r"), Just("s")]).prop_map(|(field, value)| Step::Remote(field, value)),
    ]
}

/// One member of the model: a text, the accent colour, or the avatar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Member {
    Text(Text),
    Accent,
    Avatar,
}

/// A model value: texts as they are, the accent as a number (`u32::MAX` the default), the
/// avatar as "picked" or a hash.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Value {
    Text(String),
    Accent(Option<u32>),
    Avatar(Option<String>),
    Picked,
}

fn text_of(user: &fluxer_proto::UserPrivate, field: Text) -> String {
    match field {
        Text::GlobalName => user.global_name.clone(),
        Text::Pronouns => user.pronouns.clone(),
        Text::Bio => user.bio.clone(),
    }
    .unwrap_or_default()
}

fn server_value(user: &fluxer_proto::UserPrivate, member: Member) -> Value {
    match member {
        Member::Text(field) => Value::Text(text_of(user, field)),
        Member::Accent => Value::Accent(user.accent_color),
        Member::Avatar => Value::Avatar(user.avatar.clone()),
    }
}

fn draft_value(draft: &ProfileDraft, member: Member) -> Value {
    match member {
        Member::Text(Text::GlobalName) => Value::Text(draft.global_name.clone()),
        Member::Text(Text::Pronouns) => Value::Text(draft.pronouns.clone()),
        Member::Text(Text::Bio) => Value::Text(draft.bio.clone()),
        Member::Accent => Value::Accent(draft.accent_color),
        Member::Avatar => match &draft.avatar {
            ImageValue::Server(hash) => Value::Avatar(hash.clone()),
            ImageValue::Picked(_) => Value::Picked,
        },
    }
}

fn set_text(user: &mut fluxer_proto::UserPrivate, field: Text, value: Option<String>) {
    match field {
        Text::GlobalName => user.global_name = value,
        Text::Pronouns => user.pronouns = value,
        Text::Bio => user.bio = value,
    }
}

fn in_patch(patch: &fluxer_proto::models::UserPatch, member: Member) -> bool {
    match member {
        Member::Text(Text::GlobalName) => patch.global_name.is_some(),
        Member::Text(Text::Pronouns) => patch.pronouns.is_some(),
        Member::Text(Text::Bio) => patch.bio.is_some(),
        Member::Accent => patch.accent_color.is_some(),
        Member::Avatar => patch.avatar.is_some(),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn never_sends_an_untouched_member_and_never_loses_an_edit(
        steps in proptest::collection::vec(step(), 1..40)
    ) {
        let mut app = app();
        open_tab(&mut app);
        // What the user changed and has not seen settle: member → value typed or picked.
        let mut edits: BTreeMap<Member, Value> = BTreeMap::new();
        // The request out: its id and the members it carries, with their values.
        let mut out: Option<(flaxative_core::EffectId, fluxer_proto::models::UserPatch)> = None;
        let mut hashes = 0_u32;
        let mut picks = 100_u64;
        for step in steps {
            match step {
                Step::Edit(field, value) => {
                    let field_event = match field {
                        Text::GlobalName => ProfileField::GlobalName(value.to_owned()),
                        Text::Pronouns => ProfileField::Pronouns(value.to_owned()),
                        Text::Bio => ProfileField::Bio(value.to_owned()),
                    };
                    edit(&mut app, field_event);
                    edits.insert(Member::Text(field), Value::Text(value.to_owned()));
                }
                Step::Accent(color) => {
                    edit(&mut app, ProfileField::AccentColor(color));
                    edits.insert(Member::Accent, Value::Accent(color));
                }
                Step::RemoveAvatar => {
                    edit(&mut app, ProfileField::Avatar(None));
                    edits.insert(Member::Avatar, Value::Avatar(None));
                }
                Step::PickAvatar => {
                    picks += 1;
                    edit(&mut app, ProfileField::Avatar(Some(png(picks))));
                    edits.insert(Member::Avatar, Value::Picked);
                }
                Step::Reset => {
                    app.apply(profile(ProfileAction::Reset));
                    // While a save is out, Reset does nothing (the bar's buttons wait).
                    if out.is_none() {
                        edits.clear();
                    }
                }
                Step::Save => {
                    let effects = save(&mut app);
                    let requests = sent(&effects);
                    if out.is_some() {
                        prop_assert!(requests.is_empty(), "a second save while one is out");
                        continue;
                    }
                    let server = me(&app);
                    // The members the model says differ from the server.
                    let changed: BTreeMap<Member, Value> = edits
                        .iter()
                        .filter(|(member, value)| {
                            let now = server_value(&server, **member);
                            match (value, &now) {
                                (Value::Text(a), Value::Text(b)) => a.trim() != b.trim(),
                                _ => **value != now,
                            }
                        })
                        .map(|(member, value)| (*member, value.clone()))
                        .collect();
                    if changed.is_empty() {
                        prop_assert!(requests.is_empty(), "nothing changed, nothing sent");
                        continue;
                    }
                    prop_assert_eq!(requests.len(), 1);
                    let request = &requests[0];
                    let patch = &request.patch;
                    let sent_members: Vec<Member> = [
                        (Member::Text(Text::GlobalName), patch.global_name.is_some()),
                        (Member::Text(Text::Pronouns), patch.pronouns.is_some()),
                        (Member::Text(Text::Bio), patch.bio.is_some()),
                        (Member::Accent, patch.accent_color.is_some()),
                        (Member::Avatar, patch.avatar.is_some() || request.avatar.is_some()),
                    ]
                    .into_iter()
                    .filter_map(|(member, set)| set.then_some(member))
                    .collect();
                    let expected: Vec<Member> = changed.keys().copied().collect();
                    prop_assert_eq!(sent_members, expected);
                    prop_assert!(patch.username.is_none() && patch.banner.is_none());
                    prop_assert!(patch.mention_flags.is_none());
                    for text in [&patch.global_name, &patch.pronouns, &patch.bio] {
                        prop_assert!(text.as_ref().is_none_or(|value| value.as_deref() != Some("")));
                    }
                    let mut patch = patch.clone();
                    if request.avatar.is_some() {
                        hashes += 1;
                        patch.avatar = Some(Some(format!("picked{hashes}")));
                    }
                    out = Some((request.id, patch));
                }
                Step::Answer => {
                    let Some((_, patch)) = out.take() else { continue };
                    let mut user = me(&app);
                    for (field, value) in [
                        (Text::GlobalName, &patch.global_name),
                        (Text::Pronouns, &patch.pronouns),
                        (Text::Bio, &patch.bio),
                    ] {
                        if let Some(value) = value {
                            set_text(&mut user, field, value.clone());
                        }
                    }
                    if let Some(color) = patch.accent_color {
                        user.accent_color = color;
                    }
                    if let Some(avatar) = &patch.avatar {
                        user.avatar.clone_from(avatar);
                        // The picked file became this hash: the edit has settled.
                        if edits.get(&Member::Avatar) == Some(&Value::Picked)
                            && app.profile_edit.form.as_ref().is_some_and(|form| {
                                form.sent.as_ref().is_some_and(|sent| {
                                    matches!(sent.avatar, ImageValue::Picked(_))
                                        && sent.avatar == form.draft.avatar
                                })
                            })
                        {
                            edits.remove(&Member::Avatar);
                        }
                    }
                    app.apply(CoreEvent::Api(flaxative_core::ApiResult::ProfileSaved(Box::new(user))));
                }
                Step::Fail => {
                    let Some((id, _)) = out.take() else { continue };
                    app.apply(CoreEvent::EffectFailed {
                        id,
                        error: CoreError::Network("offline".to_owned()),
                    });
                }
                Step::Remote(field, value) => {
                    let event = user_update(&app, |user| set_text(user, field, Some(value.to_owned())));
                    app.apply(event);
                }
            }
            // An edit equal to what the server now says has nothing left to keep, unless
            // the save that is out is about to change that member.
            let server = me(&app);
            edits.retain(|member, value| {
                *value != server_value(&server, *member)
                    || out.as_ref().is_some_and(|(_, patch)| in_patch(patch, *member))
            });
            // Never loses an edit: every pending edit still shows.
            let draft = form_draft(&app);
            for (member, value) in &edits {
                prop_assert_eq!(&draft_value(&draft, *member), value, "{:?} lost", member);
            }
        }
    }
}

/// The account gates (#1099, `MyProfileTab.tsx:262-265, 742-755`): under the legacy limits
/// an unverified account is told to confirm its email, an unclaimed one to add an email (or
/// an email and a password on an instance that sends none) or to set a password; an
/// account whose messaging is paused is told so; the enforced limits let unclaimed and
/// unverified accounts edit. An unclaimed account also gets the "Unclaimed account" alert.
#[test]
fn account_gates_lock_the_form() {
    use flaxative_core::ApiResult;
    let mut app = app();
    let set = |app: &mut flaxative_core::App, tier: Option<&str>, need: Option<&str>, limited| {
        let mut me = me(app);
        me.account_tier = tier.map(str::to_owned);
        me.verification_need = need.map(str::to_owned);
        me.account_limited = limited;
        app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me))));
        let page = selectors::page(app);
        (page.locked, page.unclaimed)
    };
    // A server that does not say, or a verified account: nothing.
    assert_eq!(set(&mut app, None, None, None), (None, None));
    assert_eq!(
        set(&mut app, Some("verified"), None, Some(false)),
        (None, None)
    );
    // Unverified: confirm the email.
    assert_eq!(
        set(&mut app, Some("unverified"), Some("confirm_email"), None),
        (Some(selectors::CONFIRM_EMAIL_TO_EDIT), None)
    );
    // Unclaimed with an email: set a password (the alert says so too).
    let with_email = me(&app).email.is_some();
    let (locked, unclaimed) = set(&mut app, Some("unclaimed"), Some("password"), None);
    if with_email {
        assert_eq!(locked, Some(selectors::SET_PASSWORD_TO_EDIT));
    }
    assert_eq!(unclaimed, Some(selectors::UNCLAIMED_SET_PASSWORD));
    // Unclaimed without an email, on an instance that sends none: an email and a password.
    let mut me_without = me(&app);
    me_without.email = None;
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me_without))));
    app.session.emails_enabled = false;
    app.session.username_sign_in = false;
    let (locked, unclaimed) = set(&mut app, Some("unclaimed"), Some("add_email"), None);
    assert_eq!(locked, Some(selectors::ADD_EMAIL_AND_PASSWORD_TO_EDIT));
    assert_eq!(unclaimed, Some(selectors::UNCLAIMED_ADD_EMAIL));
    app.session.emails_enabled = true;
    assert_eq!(
        set(&mut app, Some("unclaimed"), Some("add_email"), None).0,
        Some(selectors::ADD_EMAIL_TO_EDIT)
    );
    // Where people sign in with a username, the alert asks to claim the account.
    app.session.username_sign_in = true;
    let (locked, unclaimed) = set(&mut app, Some("unclaimed"), Some("password"), None);
    assert_eq!(locked, Some(selectors::SET_PASSWORD_TO_EDIT));
    assert_eq!(unclaimed, Some(selectors::UNCLAIMED_USERNAME));
    // The enforced limits let them edit; the alert stays.
    app.session.interaction_tier_enforced = true;
    assert_eq!(
        set(&mut app, Some("unclaimed"), Some("password"), None),
        (None, Some(selectors::UNCLAIMED_USERNAME))
    );
    assert_eq!(set(&mut app, Some("unverified"), None, None), (None, None));
    // Messaging paused: in any mode.
    assert_eq!(
        set(&mut app, Some("verified"), None, Some(true)),
        (Some(selectors::ACCOUNT_LIMITED), None)
    );
}
