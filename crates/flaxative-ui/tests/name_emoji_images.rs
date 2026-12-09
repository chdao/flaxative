//! #655: names drawn with their Unicode emoji as images beyond #622's: the composer's
//! placeholder, the voice panel's line, the rail's tooltips, the modals' channel names.
//! Through iced's widget protocol with the software renderer: no window, no GPU.

use std::sync::Arc;

use flaxative_core::{App, UserAction};
use flaxative_ui::Local;
use flaxative_ui::images::LoadedImage;
use flaxative_ui::screens::main;

mod common;
use common::{GENERAL, GUILD, app_with_history, user};

mod headless;
use headless::Harness;

/// `app`'s wanted Twemoji, loaded as stand-in pictures.
fn with_images(app: &App, local: &mut Local) {
    let model = main::model(app);
    let (still, _) = main::media::wanted(&model, app, local);
    for url in still.into_iter().filter(|url| url.path().ends_with(".svg")) {
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 36 36'>\
                   <circle cx='18' cy='18' r='17' fill='#ffcc4d'/></svg>";
        local
            .media
            .images
            .insert(url, LoadedImage::Svg(Arc::from(svg.as_bytes())));
    }
}

/// With the names' emoji images loaded, the composer's placeholder ("Message #💬 general")
/// draws its emoji as an image, as every other name on screen does: no glyph is left as
/// text.
#[test]
fn placeholder_emoji_are_images() {
    let mut app = app_with_history(Vec::new());
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    // Room for the whole placeholder in the headless window.
    user(&mut app, UserAction::ToggleMemberList);
    app.channels.by_id.get_mut(&GENERAL).expect("#general").name = Some("💬 general".to_owned());
    let mut local = Local::default();
    local.account.messages.sync(&app);
    with_images(&app, &mut local);
    let mut harness = Harness::new();
    let model = main::model(&app);
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    // Where the placeholder is: the stand-in picture's yellow is drawn there.
    let placed = harness.placed(&mut frame);
    let (_, line) = placed
        .iter()
        .find(|(text, _)| text.starts_with("Message #"))
        .expect("the placeholder")
        .clone();
    let pixels = harness.draw(&frame, iced::Point::ORIGIN, "placeholder_emoji");
    let yellow = (line.y as usize..(line.y + line.height) as usize)
        .flat_map(|y| (line.x as usize..(line.x + line.width) as usize).map(move |x| (x, y)))
        .filter(|(x, y)| {
            let [r, g, b, _] = headless::pixel(&pixels, *x, *y);
            r > 0xf0 && (0xbc..0xdc).contains(&g) && (0x3d..0x5d).contains(&b)
        })
        .count();
    assert!(
        yellow > 20,
        "the placeholder's emoji is not the image: {yellow} pixels"
    );
}

/// The yellow of the stand-in Twemoji pictures (`#ffcc4d`).
fn is_yellow([r, g, b, _]: [u8; 4]) -> bool {
    r > 0xf0 && (0xbc..0xdc).contains(&g) && (0x3d..0x5d).contains(&b)
}

/// #1566: a user mention whose name has an emoji ("@🎉 grace") is drawn as one box, its emoji
/// as the Twemoji picture, as channel and role pills are (#655); the box still opens the
/// user's popout on a click (with its bounds) and the user's menu on a right press, as the
/// text run did.
#[test]
fn user_pill_emoji_are_images() {
    use std::collections::BTreeSet;

    use flaxative_ui::images::Images;
    use flaxative_ui::widgets::emoji::EmojiImages;
    use flaxative_ui::widgets::emoji_text;
    use flaxative_ui::widgets::rich_text::{self, RenderCtx};
    use fluxer_proto::{Snowflake, WellKnown};
    use iced::{Point, mouse};

    const GRACE: u64 = 1_554_240_000_000_000_004;
    let endpoints = serde_json::from_str::<WellKnown>(common::WELL_KNOWN)
        .expect("the well-known fixture")
        .endpoints;
    let mut images = Images::default();
    let wanted = emoji_text::wanted("\u{1F389} grace", &endpoints);
    assert_eq!(wanted.len(), 1, "{wanted:?}");
    for url in wanted {
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 36 36'>\
                   <circle cx='18' cy='18' r='17' fill='#ffcc4d'/></svg>";
        images.insert(url, LoadedImage::Svg(Arc::from(svg.as_bytes())));
    }
    let revealed = BTreeSet::new();
    let name = |id: Snowflake| {
        if id == Snowflake(GRACE) {
            "\u{1F389} grace".to_owned()
        } else {
            "someone".to_owned()
        }
    };
    let none = |_: Snowflake| String::new();
    let no_color = |_: Snowflake| None;
    let ctx = RenderCtx {
        resolve_user: &name,
        resolve_channel: &none,
        resolve_role: &none,
        resolve_role_color: &no_color,
        revealed_spoilers: &revealed,
        utc_offset: time::UtcOffset::UTC,
        now_unix: 0,
        emoji: Some(EmojiImages {
            images: &images,
            endpoints: &endpoints,
            elapsed: std::time::Duration::ZERO,
            animate: false,
        }),
        animate_emoji: false,
        display: Default::default(),
    };
    let content = format!("hi <@{GRACE}>");
    let nodes = rich_text::parse_message(&content);
    let spans = rich_text::spans(&nodes, &ctx);
    let pill = spans
        .iter()
        .find(|span| span.user == Some(Snowflake(GRACE)))
        .expect("grace's pill");
    assert!(rich_text::emoji_pill(pill), "{pill:?}");

    // The emoji is the picture: its yellow is drawn on the pill's line.
    let mut harness = Harness::new();
    let frame = harness.frame(rich_text::rich_text(&nodes, &ctx));
    let pixels = harness.draw(&frame, Point::ORIGIN, "user_pill_emoji");
    let yellow = (0..24)
        .flat_map(|y| (0..200).map(move |x| (x, y)))
        .filter(|(x, y)| is_yellow(headless::pixel(&pixels, *x, *y)))
        .count();
    assert!(
        yellow > 20,
        "the pill's emoji is not the image: {yellow} pixels"
    );

    // A click on the pill opens grace's popout next to it; a right press, her menu; the
    // plain text before it does neither.
    let at = Point::new(40.0, 10.0);
    let mut frame = harness.frame(rich_text::rich_text(&nodes, &ctx));
    let pressed = harness.click(&mut frame, at, mouse::Button::Left);
    let [rich_text::Message::UserPopout { user_id, bounds }] = pressed.as_slice() else {
        panic!("{pressed:?}");
    };
    assert_eq!(*user_id, Snowflake(GRACE));
    assert!(bounds.contains(at) && bounds.x > 0.0, "{bounds:?}");
    let mut frame = harness.frame(rich_text::rich_text(&nodes, &ctx));
    let pressed = harness.click(&mut frame, at, mouse::Button::Right);
    assert!(
        pressed.iter().any(|message| matches!(
            message,
            rich_text::Message::UserMenu { user_id, .. } if *user_id == Snowflake(GRACE)
        )),
        "{pressed:?}"
    );
    let mut frame = harness.frame(rich_text::rich_text(&nodes, &ctx));
    let pressed = harness.click(&mut frame, Point::new(4.0, 10.0), mouse::Button::Left);
    assert!(pressed.is_empty(), "{pressed:?}");
}

/// #1566: the open channel's messages ask for the Twemoji of the emoji in the names of the
/// users they mention, which their pills draw.
#[test]
fn mentioned_user_names_ask_for_their_emoji() {
    use flaxative_ui::widgets::emoji_text;
    use fluxer_proto::WellKnown;

    const ADA: u64 = 1_554_240_000_000_000_002;
    let mention = common::message(
        1_554_260_000_000_000_500,
        ADA,
        "2026-11-11T14:00:00.000Z",
        &format!("thanks <@{ADA}>"),
    );
    let mut app = app_with_history(vec![mention]);
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    // Her nickname in the guild, which the pill shows (and no other name on screen).
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .and_then(|guild| guild.members.get_mut(&fluxer_proto::Snowflake(ADA)))
        .expect("ada is a member")
        .nick = Some("\u{1F98A} ada".to_owned());
    let name = flaxative_core::selectors::members::display_name(
        &app,
        fluxer_proto::Snowflake(ADA),
        Some(GUILD),
    );
    assert_eq!(name, "\u{1F98A} ada");
    let mut local = Local::default();
    local.account.messages.sync(&app);
    let endpoints = serde_json::from_str::<WellKnown>(common::WELL_KNOWN)
        .expect("the well-known fixture")
        .endpoints;
    let fox = emoji_text::wanted("\u{1F98A}", &endpoints);
    let model = main::model(&app);
    let (still, _) = main::media::wanted(&model, &app, &local);
    assert!(
        fox.iter().all(|url| still.contains(url)),
        "{fox:?} not in {still:?}"
    );
}
