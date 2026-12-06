//! A save's outcome reaches the screen (#1211): the store's attachment toast
//! (`CoreEvent::MediaSave` → `chat.attachments.toast`) shows as the menus' toast after the
//! snapshot, once per toast the store puts up, the same text twice included.

use flaxative_core::CoreEvent;
use flaxative_core::chat::MediaSaved;
use flaxative_ui::Local;
use flaxative_ui::screens::main;

mod common;
use common::dailyuse_app;

const NOW: i64 = 1_000;

/// The toast once a snapshot came at `now`.
fn toast(local: &mut Local, app: &flaxative_core::App, now: i64) -> Option<String> {
    main::sync_camera(local, app);
    local.account.menus.sync(now);
    local.account.menus.toast(now).map(str::to_owned)
}

#[test]
fn a_saved_file_shows_its_toast_once_per_save() {
    let mut app = dailyuse_app();
    let mut local = Local::default();
    assert_eq!(toast(&mut local, &app, NOW), None);

    app.apply(CoreEvent::MediaSave(MediaSaved::Saved {
        name: "cat.png".to_owned(),
    }));
    assert_eq!(
        toast(&mut local, &app, NOW).as_deref(),
        Some("Saved: cat.png")
    );
    // Its time over, the next snapshot does not bring it back.
    assert_eq!(toast(&mut local, &app, NOW + 10), None);

    // The same save again shows again.
    app.apply(CoreEvent::MediaSave(MediaSaved::Saved {
        name: "cat.png".to_owned(),
    }));
    assert_eq!(
        toast(&mut local, &app, NOW + 20).as_deref(),
        Some("Saved: cat.png")
    );

    app.apply(CoreEvent::MediaSave(MediaSaved::SavedToDownloads {
        name: "cat (1).png".to_owned(),
    }));
    assert_eq!(
        toast(&mut local, &app, NOW + 30).as_deref(),
        Some("Saved to Downloads: cat (1).png")
    );
    app.apply(CoreEvent::MediaSave(MediaSaved::Failed {
        name: "cat.png".to_owned(),
    }));
    assert_eq!(
        toast(&mut local, &app, NOW + 40).as_deref(),
        Some("Could not save: cat.png")
    );
}
