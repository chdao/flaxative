//! Settings → Profile → "Badges" (#1095; `ProfileBadgeSettings.tsx`, `useProfileBadgePreview`,
//! `MyProfileTab.tsx`): the preview is asked for when the form is built and again when a
//! switch changes the badge settings, one at a time; its answer is the list; a failure says
//! so until "Try again"; the switches are form fields, saved with the bar as only what
//! changed.

#[path = "support/profile.rs"]
mod support;

use flaxative_core::profile_edit::badges::{BadgeList, BadgeVariant};
use flaxative_core::profile_edit::{ProfileAction, ProfileField};
use flaxative_core::selectors::profile_edit as selectors;
use flaxative_core::{ApiRequest, ApiResult, CoreError, CoreEvent, Effect, EffectId};
use fluxer_proto::models::{ProfileBadgePreview, ProfileBadgePreviewRequest};
use support::*;

const PREVIEW: &str = include_str!("../../../fixtures/rest/profile_badge_preview.json");

/// The badge previews among `effects`.
fn previews(effects: &[Effect]) -> Vec<(EffectId, ProfileBadgePreviewRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::PreviewProfileBadges(request),
            } => Some((*id, request.clone())),
            _ => None,
        })
        .collect()
}

fn preview() -> ProfileBadgePreview {
    serde_json::from_str(PREVIEW).expect("fixture")
}

fn answer_preview(app: &mut flaxative_core::App, id: EffectId) -> Vec<Effect> {
    app.apply(CoreEvent::Api(ApiResult::ProfileBadgePreview {
        id,
        preview: Box::new(preview()),
    }))
}

#[test]
fn the_tab_asks_once_and_lists_the_answer() {
    let mut app = app();
    let opened = open_tab(&mut app);
    let asked = previews(&opened);
    assert_eq!(asked.len(), 1, "{opened:?}");
    assert_eq!(asked[0].1, ProfileBadgePreviewRequest::default());
    assert_eq!(app.profile_edit.badges.list, BadgeList::Loading);
    // Typing in the form asks nothing more.
    let typed = edit(&mut app, ProfileField::Bio("x".to_owned()));
    assert!(previews(&typed).is_empty());
    let after = answer_preview(&mut app, asked[0].0);
    assert!(previews(&after).is_empty(), "the settings were asked for");
    let BadgeList::Loaded(own) = &app.profile_edit.badges.list else {
        panic!("loaded");
    };
    assert_eq!(own.len(), 3);
}

#[test]
fn a_switch_asks_again_once_the_answer_is_in() {
    let mut app = app();
    let first = previews(&open_tab(&mut app))[0].0;
    // A change while the first is out waits for it.
    let hidden = edit(
        &mut app,
        ProfileField::BadgeHidden {
            key: "staff".to_owned(),
            hidden: true,
        },
    );
    assert!(previews(&hidden).is_empty());
    let next = previews(&answer_preview(&mut app, first));
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].1.hidden_profile_badges, ["staff"]);
    // A variant.
    answer_preview(&mut app, next[0].0);
    let masked = previews(&edit(
        &mut app,
        ProfileField::BadgeVariant {
            variant: BadgeVariant::PremiumMasked,
            on: true,
        },
    ));
    assert_eq!(masked.len(), 1);
    assert!(masked[0].1.premium_badge_masked);
}

#[test]
fn a_failure_offers_try_again() {
    let mut app = app();
    let id = previews(&open_tab(&mut app))[0].0;
    let failed = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert!(previews(&failed).is_empty(), "not asked again by itself");
    assert_eq!(app.profile_edit.badges.list, BadgeList::Failed);
    assert!(
        selectors::bar(&app).is_none(),
        "the form is not the preview's"
    );
    let retried = app.apply(profile(ProfileAction::RetryBadges));
    assert_eq!(previews(&retried).len(), 1);
    assert_eq!(app.profile_edit.badges.list, BadgeList::Loading);
}

#[test]
fn switches_are_saved_with_the_bar() {
    let mut app = app();
    let id = previews(&open_tab(&mut app))[0].0;
    answer_preview(&mut app, id);
    edit(
        &mut app,
        ProfileField::BadgeHidden {
            key: "premium".to_owned(),
            hidden: true,
        },
    );
    edit(
        &mut app,
        ProfileField::BadgeHidden {
            key: "custom:9".to_owned(),
            hidden: true,
        },
    );
    edit(
        &mut app,
        ProfileField::BadgeHidden {
            key: "premium".to_owned(),
            hidden: true,
        },
    );
    edit(
        &mut app,
        ProfileField::BadgeVariant {
            variant: BadgeVariant::OperatorPassCountHidden,
            on: true,
        },
    );
    assert!(selectors::bar(&app).is_some(), "dirty");
    let sent = only_sent(&save(&mut app));
    assert_eq!(
        sent.patch.hidden_profile_badges.as_deref(),
        Some(&["custom:9".to_owned(), "premium".to_owned()][..])
    );
    assert_eq!(sent.patch.operator_pass_badge_count_hidden, Some(true));
    assert_eq!(sent.patch.premium_badge_masked, None, "unchanged: not sent");
    assert_eq!(sent.patch.bio, None);
    // Hidden and shown again: back to the server's value, the form is clean.
    let mut app = support::app();
    open_tab(&mut app);
    for hidden in [true, false] {
        edit(
            &mut app,
            ProfileField::BadgeHidden {
                key: "premium".to_owned(),
                hidden,
            },
        );
    }
    assert!(selectors::bar(&app).is_none(), "clean again");
}

#[test]
fn the_page_rows_follow_the_original() {
    let mut app = app();
    let id = previews(&open_tab(&mut app))[0].0;
    let mut answer = preview();
    let mut visionary = answer.own_badges[1].clone();
    visionary.badge.key = "visionary".to_owned();
    visionary.badge.kind = "visionary".to_owned();
    let mut number = answer.own_badges[2].clone();
    number.badge.key = "visionary_number".to_owned();
    number.badge.kind = "visionary_number".to_owned();
    answer.own_badges = vec![answer.own_badges[0].clone(), visionary, number];
    app.apply(CoreEvent::Api(ApiResult::ProfileBadgePreview {
        id,
        preview: Box::new(answer),
    }));
    let page = selectors::page(&app);
    let selectors::BadgesSection::Loaded(rows) = &page.badges else {
        panic!("rows: {:?}", page.badges);
    };
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|row| row.shown), "none hidden in the form");
    // Visionary shown: its two variants; the number's switch works.
    let labels: Vec<&str> = rows[1].variants.iter().map(|v| v.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Mask Visionary as subscription",
            "Hide Visionary purchase date"
        ]
    );
    assert!(rows[2].enabled && !rows[2].needs_visionary);
    // Visionary hidden: no variants, and the number's switch is off with its note.
    edit(
        &mut app,
        ProfileField::BadgeHidden {
            key: "visionary".to_owned(),
            hidden: true,
        },
    );
    let page = selectors::page(&app);
    let selectors::BadgesSection::Loaded(rows) = &page.badges else {
        panic!("rows");
    };
    assert!(!rows[1].shown && rows[1].variants.is_empty());
    assert!(!rows[2].enabled && rows[2].needs_visionary);
}

/// The preview card draws what the preview says other people see (`ProfilePreview.tsx:119`,
/// #1569): nothing of the preview before its first answer, its `profile_badges` after, kept
/// while the next preview is out.
#[test]
fn the_preview_card_draws_the_previewed_badges() {
    let mut app = app();
    let first = previews(&open_tab(&mut app))[0].0;
    assert!(app.profile_edit.badges.shown.is_none());
    let saved = selectors::preview(&app).badges;
    assert!(saved.is_empty(), "the own profile is not loaded: {saved:?}");
    answer_preview(&mut app, first);
    let card = selectors::preview(&app);
    let labels: Vec<&str> = card
        .badges
        .iter()
        .map(|badge| badge.label.as_str())
        .collect();
    assert_eq!(labels, ["Fluxer Staff"]);
    // A switch asks again; the card keeps the last answer meanwhile.
    let again = edit(
        &mut app,
        ProfileField::BadgeHidden {
            key: "staff".to_owned(),
            hidden: true,
        },
    );
    let second = previews(&again)[0].0;
    assert_eq!(selectors::preview(&app).badges.len(), 1);
    app.apply(CoreEvent::Api(ApiResult::ProfileBadgePreview {
        id: second,
        preview: Box::new(ProfileBadgePreview {
            profile_badges: Vec::new(),
            ..preview()
        }),
    }));
    assert!(selectors::preview(&app).badges.is_empty());
}
