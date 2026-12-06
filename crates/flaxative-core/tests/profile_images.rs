//! The picked-image checks of the profile form (Profile plan, Task 5; spec §6.2 "Images",
//! §9): in the original's order (`AvatarUploader.tsx:135-223`, `BannerUploader.tsx:181-193`),
//! with what the store knows of a file (its size and media type). A refusal shows the
//! original's alert and leaves the draft alone.

#[path = "support/profile.rs"]
mod support;

use flaxative_core::admin::form::ImageValue;
use flaxative_core::profile_edit::images::{
    ANIMATED_AVATARS_NOT_AVAILABLE, ANIMATED_AVATARS_NOT_AVAILABLE_MESSAGE, BANNERS_NOT_ENABLED,
    COULDNT_UPLOAD_AVATAR, COULDNT_UPLOAD_BANNER, INVALID_IMAGE_TRY_ANOTHER,
};
use flaxative_core::profile_edit::{ImageNotice, ImageSlot, ProfileAction, ProfileField};
use flaxative_core::selectors::profile_edit as selectors;
use support::*;

fn avatar(app: &flaxative_core::App) -> ImageValue {
    app.profile_edit
        .form
        .as_ref()
        .expect("form")
        .draft
        .avatar
        .clone()
}

fn banner(app: &flaxative_core::App) -> ImageValue {
    app.profile_edit
        .form
        .as_ref()
        .expect("form")
        .draft
        .banner
        .clone()
}

const SERVER_AVATAR: &str = "6d0f3b1e";
const SERVER_BANNER: &str = "e47d52a8";

#[test]
fn too_large() {
    let mut app = app();
    grant(&mut app, true, true, 2 * MIB, 320);
    open_tab(&mut app);
    // Exactly the limit is allowed.
    edit(
        &mut app,
        ProfileField::Avatar(Some(file(1, "a.png", "image/png", 2 * MIB))),
    );
    assert_eq!(
        avatar(&app),
        ImageValue::Picked(file(1, "a.png", "image/png", 2 * MIB))
    );
    let effects = edit(
        &mut app,
        ProfileField::Avatar(Some(file(2, "b.png", "image/png", 2 * MIB + 1))),
    );
    assert!(!any_request(&effects));
    let notice = ImageNotice::TooLarge {
        slot: ImageSlot::Avatar,
        max: 2 * MIB,
    };
    assert_eq!(app.profile_edit.notice, Some(notice));
    assert_eq!(selectors::page(&app).notice, Some(notice));
    assert_eq!(notice.title(), COULDNT_UPLOAD_AVATAR);
    assert_eq!(COULDNT_UPLOAD_AVATAR, "Couldn't upload avatar");
    assert_eq!(
        notice.message(),
        "Avatar file is too large. Choose a file smaller than 2MB."
    );
    // The banner has the same limit (`GlobalLimits.getAvatarMaxSize`), its own words.
    edit(
        &mut app,
        ProfileField::Banner(Some(file(3, "c.gif", "image/gif", 3 * MIB))),
    );
    let notice = app.profile_edit.notice.expect("refused");
    assert_eq!(
        notice,
        ImageNotice::TooLarge {
            slot: ImageSlot::Banner,
            max: 2 * MIB
        }
    );
    assert_eq!(notice.title(), COULDNT_UPLOAD_BANNER);
    assert_eq!(COULDNT_UPLOAD_BANNER, "Couldn't upload banner");
    assert_eq!(
        notice.message(),
        "Banner file is too large. Choose a file smaller than 2MB."
    );
    assert_eq!(
        banner(&app),
        ImageValue::Server(Some(SERVER_BANNER.to_owned()))
    );
}

#[test]
fn too_large_comes_before_the_rest() {
    let mut app = app();
    grant(&mut app, false, true, MIB, 320);
    open_tab(&mut app);
    edit(
        &mut app,
        ProfileField::Avatar(Some(file(1, "a.gif", "image/gif", MIB + 1))),
    );
    assert!(matches!(
        app.profile_edit.notice,
        Some(ImageNotice::TooLarge { .. })
    ));
}

#[test]
fn gif_without_grant() {
    let mut app = app();
    grant(&mut app, false, true, 10 * MIB, 320);
    open_tab(&mut app);
    edit(
        &mut app,
        ProfileField::Avatar(Some(file(1, "a.gif", "image/gif", 1000))),
    );
    let notice = app.profile_edit.notice.expect("refused");
    assert_eq!(notice, ImageNotice::AnimatedAvatarNotAllowed);
    assert_eq!(notice.title(), ANIMATED_AVATARS_NOT_AVAILABLE);
    assert_eq!(
        ANIMATED_AVATARS_NOT_AVAILABLE,
        "Animated avatars not available"
    );
    assert_eq!(notice.message(), ANIMATED_AVATARS_NOT_AVAILABLE_MESSAGE);
    assert_eq!(
        ANIMATED_AVATARS_NOT_AVAILABLE_MESSAGE,
        "Animated avatars (GIF, APNG, WebP) are not available on this instance. Upload a static image instead."
    );
    assert_eq!(
        avatar(&app),
        ImageValue::Server(Some(SERVER_AVATAR.to_owned()))
    );
    // The media type's parameters and case do not matter.
    app.apply(profile(ProfileAction::DismissNotice));
    edit(
        &mut app,
        ProfileField::Avatar(Some(file(2, "a.gif", "Image/GIF; charset=binary", 1000))),
    );
    assert_eq!(
        app.profile_edit.notice,
        Some(ImageNotice::AnimatedAvatarNotAllowed)
    );
}

#[test]
fn gif_with_grant() {
    let mut app = app();
    grant(&mut app, true, false, 10 * MIB, 320);
    open_tab(&mut app);
    let gif = file(1, "a.gif", "image/gif", 1000);
    edit(&mut app, ProfileField::Avatar(Some(gif.clone())));
    assert_eq!(app.profile_edit.notice, None);
    assert_eq!(avatar(&app), ImageValue::Picked(gif.clone()));
    let request = only_sent(&save(&mut app));
    assert_eq!(request.avatar, Some(gif));
}

#[test]
fn apng() {
    let mut app = app();
    grant(&mut app, false, false, 10 * MIB, 320);
    open_tab(&mut app);
    edit(
        &mut app,
        ProfileField::Avatar(Some(file(1, "a.png", "image/apng", 1000))),
    );
    assert_eq!(
        app.profile_edit.notice,
        Some(ImageNotice::AnimatedAvatarNotAllowed)
    );
    grant(&mut app, true, false, 10 * MIB, 320);
    edit(
        &mut app,
        ProfileField::Avatar(Some(file(2, "a.png", "image/apng", 1000))),
    );
    assert_eq!(
        avatar(&app),
        ImageValue::Picked(file(2, "a.png", "image/apng", 1000))
    );
    // A good pick takes the last refusal's alert away.
    assert_eq!(app.profile_edit.notice, None);
}

#[test]
fn still_formats_are_taken() {
    let mut app = app();
    open_tab(&mut app);
    for (id, content_type) in [
        "image/png",
        "image/jpeg",
        "image/webp",
        "image/avif",
        "image/heic",
        "image/heif",
        "image/jxl",
    ]
    .into_iter()
    .enumerate()
    {
        let picked = file(id as u64, "x", content_type, 1000);
        edit(&mut app, ProfileField::Avatar(Some(picked.clone())));
        assert_eq!(app.profile_edit.notice, None, "{content_type}");
        assert_eq!(avatar(&app), ImageValue::Picked(picked));
    }
}

#[test]
fn unknown_type() {
    let mut app = app();
    grant(&mut app, true, true, 10 * MIB, 320);
    open_tab(&mut app);
    for (slot, field) in [
        (
            ImageSlot::Avatar,
            ProfileField::Avatar(Some(file(1, "notes.png", "text/plain", 10))),
        ),
        (
            ImageSlot::Banner,
            ProfileField::Banner(Some(file(2, "x.bin", "application/octet-stream", 10))),
        ),
    ] {
        edit(&mut app, field);
        let notice = app.profile_edit.notice.expect("refused");
        assert_eq!(notice, ImageNotice::InvalidImage { slot });
        assert_eq!(notice.message(), INVALID_IMAGE_TRY_ANOTHER);
    }
    assert_eq!(
        INVALID_IMAGE_TRY_ANOTHER,
        "That image is invalid. Try another one."
    );
    assert_eq!(
        ImageNotice::InvalidImage {
            slot: ImageSlot::Banner
        }
        .title(),
        COULDNT_UPLOAD_BANNER
    );
    assert_eq!(
        avatar(&app),
        ImageValue::Server(Some(SERVER_AVATAR.to_owned()))
    );
    assert_eq!(
        banner(&app),
        ImageValue::Server(Some(SERVER_BANNER.to_owned()))
    );
}

#[test]
fn svg_goes_as_picked() {
    let mut app = app();
    open_tab(&mut app);
    let svg = file(1, "logo.svg", "image/svg+xml", 1000);
    edit(&mut app, ProfileField::Avatar(Some(svg.clone())));
    assert_eq!(app.profile_edit.notice, None);
    assert_eq!(avatar(&app), ImageValue::Picked(svg));
}

#[test]
fn banner_without_grant_is_refused() {
    let mut app = app();
    grant(&mut app, true, false, 10 * MIB, 320);
    open_tab(&mut app);
    let effects = edit(&mut app, ProfileField::Banner(Some(png(1))));
    assert!(!any_request(&effects));
    let notice = app.profile_edit.notice.expect("refused");
    assert_eq!(notice, ImageNotice::BannerNotAllowed);
    assert_eq!(notice.title(), COULDNT_UPLOAD_BANNER);
    assert_eq!(notice.message(), BANNERS_NOT_ENABLED);
    assert_eq!(
        BANNERS_NOT_ENABLED,
        "Profile banners are not enabled on this instance."
    );
    assert_eq!(
        banner(&app),
        ImageValue::Server(Some(SERVER_BANNER.to_owned()))
    );
    assert!(!selectors::page(&app).limits.banner);
    // Removing one is always allowed (the server hides a banner it does not grant).
    edit(&mut app, ProfileField::Banner(None));
    assert_eq!(banner(&app), ImageValue::Server(None));
    // With the grant, an animated banner is fine.
    grant(&mut app, false, true, 10 * MIB, 320);
    let gif = file(2, "b.gif", "image/gif", 1000);
    edit(&mut app, ProfileField::Banner(Some(gif.clone())));
    assert_eq!(banner(&app), ImageValue::Picked(gif));
}

#[test]
fn notice_does_not_change_the_draft() {
    let mut app = app();
    grant(&mut app, false, false, 10 * MIB, 320);
    open_tab(&mut app);
    edit(&mut app, ProfileField::Bio("typed".to_owned()));
    let before = app.profile_edit.form.clone();
    edit(
        &mut app,
        ProfileField::Avatar(Some(file(1, "a.gif", "image/gif", 10))),
    );
    assert_eq!(app.profile_edit.form, before);
    assert!(app.profile_edit.notice.is_some());
    app.apply(profile(ProfileAction::DismissNotice));
    assert!(app.profile_edit.notice.is_none());
    assert_eq!(app.profile_edit.form, before);
    // A refusal on a clean form does not make it dirty.
    app.apply(profile(ProfileAction::Reset));
    edit(
        &mut app,
        ProfileField::Avatar(Some(file(2, "a.gif", "image/gif", 10))),
    );
    assert!(selectors::bar(&app).is_none());
    // Reset takes the alert away.
    app.apply(profile(ProfileAction::Reset));
    assert!(app.profile_edit.notice.is_none());
}
