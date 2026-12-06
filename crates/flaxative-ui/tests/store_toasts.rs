//! Every toast the store puts up reaches the screen (#1551, #1552): the admin pages', the
//! friends', the invites', the DMs', the announcements' and the thread actions' toasts show
//! as the menus' toast over the main screen once a snapshot shows their count grew, and go
//! when their time is over. The store's counting is `flaxative-core`'s (`App::run`, tested
//! with each field's own flow there).

use flaxative_core::App;
use flaxative_ui::Local;
use flaxative_ui::screens::main;

mod common;
mod headless;
use common::dailyuse_app;
use headless::Harness;

const NOW: i64 = 1_000;

/// The window's texts after a snapshot at `now`.
fn window_texts(app: &App, local: &mut Local, now: i64) -> Vec<String> {
    main::sync_camera(local, app);
    local.account.messages.now_unix = now;
    local.account.menus.sync(now);
    let mut harness = Harness::new();
    let mut frame = harness.frame(flaxative_ui::view(app, local));
    harness.texts(&mut frame)
}

/// Each of the store's toast fields, as a reducer puts one up (`App::run`): the text and
/// one more in its count.
type PutUp = fn(&mut App, &str);

fn fields() -> [(&'static str, PutUp); 5] {
    [
        ("social", |app, text| {
            app.social.toast = Some(text.to_owned());
            app.social.toasts += 1;
        }),
        ("invites", |app, text| {
            app.invites.toast = Some(text.to_owned());
            app.invites.toasts += 1;
        }),
        ("dms", |app, text| {
            app.chat.dms.toast = Some(text.to_owned());
            app.chat.dms.toasts += 1;
        }),
        ("announcements", |app, text| {
            app.chat.announcements.toast = Some(text.to_owned());
            app.chat.announcements.toasts += 1;
        }),
        ("thread_admin", |app, text| {
            app.chat.thread_admin.toast = Some(text.to_owned());
            app.chat.thread_admin.toasts += 1;
        }),
    ]
}

#[test]
fn each_store_toast_shows_over_the_main_screen_and_goes() {
    for (name, put_up) in fields() {
        let mut app = dailyuse_app();
        let mut local = Local::default();
        let text = format!("Example toast of {name}");
        assert!(!window_texts(&app, &mut local, NOW).contains(&text));

        put_up(&mut app, &text);
        let shown = window_texts(&app, &mut local, NOW);
        assert!(shown.contains(&text), "{name}: {shown:?}");
        assert!(
            window_texts(&app, &mut local, NOW + 2).contains(&text),
            "{name}"
        );
        // Its time over, the next snapshots do not bring it back.
        assert!(
            !window_texts(&app, &mut local, NOW + 3).contains(&text),
            "{name}"
        );
        assert!(
            !window_texts(&app, &mut local, NOW + 4).contains(&text),
            "{name}"
        );

        // The same toast again shows again.
        put_up(&mut app, &text);
        assert!(
            window_texts(&app, &mut local, NOW + 10).contains(&text),
            "{name}"
        );
    }
}
