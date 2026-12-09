//! Custom (and animated) emoji in channel names: a channel whose name holds `<:name:id>` or
//! `<a:name:id>` draws the emoji's picture in the channel list; the window title shows
//! `:name:`; "Create channel"'s name field puts a picked emoji's token in the name (its emoji
//! button opens the picker's pick-one mode) and completes a typed `:name` to the token, as
//! the channel settings' Overview does. Against the devserver `dailyuse` scenario's READY
//! with `MANAGE_CHANNELS` and two made-up custom emoji in "Forked". Through iced's widget
//! protocol with the software renderer: no window, no GPU.
//!
//! The pictures are the `custom_emoji_names` and `light_custom_emoji_names` screenshot tests.

mod common;
mod headless;

use common::dailyuse::grant_manage_channels;
use common::{GENERAL, GUILD, dailyuse_app, user};
use flaxative_core::admin::channel::ChannelTab;
use flaxative_core::admin::{AdminAction, FieldEdit, FormAction};
use flaxative_core::channel_create::create_modal;
use flaxative_core::chat::EmojiRef;
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::images::LoadedImage;
use flaxative_ui::screens::entity_settings::channel as channel_settings;
use flaxative_ui::screens::main::expressions::{self, PickOwner, emoji_grid};
use flaxative_ui::screens::main::modals::channel_create;
use flaxative_ui::screens::main::{self, Message, channel_name_field};
use fluxer_proto::{GatewayEvent, Snowflake};
use headless::Harness;
use iced::{Point, Rectangle, Size};
use serde_json::json;

/// Made-up custom emoji of "Forked".
const WAVE: Snowflake = Snowflake(1_554_247_100_000_000_001);
const PARTY: Snowflake = Snowflake(1_554_247_100_000_000_002);

/// `UserAction` has no `PartialEq`: compares what `Debug` prints.
macro_rules! assert_actions {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

fn wave() -> EmojiRef {
    EmojiRef::Custom {
        id: WAVE,
        name: "wave".to_owned(),
        animated: false,
    }
}

/// "Forked" with `:wave:` and the animated `:party:`; the user may manage its channels;
/// #general open.
fn forked() -> App {
    let mut app = dailyuse_app();
    grant_manage_channels(&mut app);
    let event = GatewayEvent::from_dispatch(
        "GUILD_EMOJIS_UPDATE",
        json!({
            "guild_id": GUILD.0.to_string(),
            "emojis": [
                {"id": WAVE.0.to_string(), "name": "wave", "animated": false, "nsfw": false},
                {"id": PARTY.0.to_string(), "name": "party", "animated": true, "nsfw": false},
            ],
        }),
    )
    .expect("an emoji update");
    app.apply(CoreEvent::Gateway(event));
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app
}

/// What the main screen tells the store for `message`, which the store then hears.
fn tell(local: &mut Local, app: &mut App, message: Message) -> Vec<UserAction> {
    let actions = main::update(local, message, app);
    for action in &actions {
        app.apply(CoreEvent::User(action.clone()));
    }
    actions
}

fn create(message: channel_create::Message) -> Message {
    Message::ChannelCreate(message)
}

/// "Create channel" open in "Forked".
fn open_create(local: &mut Local, app: &mut App) {
    let _ = tell(
        local,
        app,
        create(channel_create::Message::Open {
            guild_id: GUILD,
            parent_id: None,
        }),
    );
    assert!(create_modal(app).is_some(), "the modal opens");
}

fn name_in_modal(app: &App) -> String {
    create_modal(app).expect("the modal").name.value
}

fn anchor() -> Rectangle {
    Rectangle::new(Point::new(900.0, 300.0), Size::new(28.0, 28.0))
}

/// The emoji button opens the picker's emoji tab for the name, with the community's emoji
/// (the animated one too); the pick puts its token at the end of the name and closes it.
#[test]
fn the_emoji_button_inserts_the_token() {
    let mut app = forked();
    let mut local = Local::default();
    open_create(&mut local, &mut app);
    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Name("lobby ".to_owned())),
    );
    let told = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::NameEmoji(anchor())),
    );
    assert!(told.is_empty(), "{told:?}");
    assert_eq!(local.expressions.pick_owner(), Some(PickOwner::ChannelName));
    assert!(expressions::shown(&app, &local.expressions));
    let model = expressions::emoji_model(&app, &local.expressions);
    let (section, item) = model
        .sections
        .iter()
        .enumerate()
        .find_map(|(section, cells)| {
            cells
                .items
                .iter()
                .position(|cell| cell.names[0] == "party" && !cell.locked)
                .map(|item| (section, item))
        })
        .expect("the animated :party: to pick");
    let told = tell(
        &mut local,
        &mut app,
        Message::Expressions(expressions::Message::Emoji(emoji_grid::Message::Pick(
            section, item,
        ))),
    );
    assert_actions!(
        told,
        [UserAction::ChannelCreate(
            flaxative_core::ChannelCreateAction::SetName(format!("lobby <a:party:{}>", PARTY.0))
        )]
    );
    assert_eq!(name_in_modal(&app), format!("lobby <a:party:{}>", PARTY.0));
    assert!(!local.expressions.is_open(), "the pick closes the picker");

    // A Unicode emoji goes in as its characters.
    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Name("games ".to_owned())),
    );
    let actions = channel_name_field::picked(&app, &EmojiRef::Unicode("🎮".to_owned()));
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    assert_eq!(name_in_modal(&app), "games 🎮");
}

/// `:wav` typed at the end of the name offers `:wave:`; a click on it, or Enter, puts the
/// token in place of `:wav` (Enter does not create the channel then).
#[test]
fn typing_a_name_completes_to_the_token() {
    let mut app = forked();
    let mut local = Local::default();
    open_create(&mut local, &mut app);
    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Name("lobby-:wav".to_owned())),
    );
    let (value, place) = channel_name_field::open_field(&app).expect("the name field");
    let suggestions = channel_name_field::suggestions(&app, place, &value);
    assert_eq!(
        suggestions.first().map(|suggestion| &suggestion.emoji),
        Some(&wave()),
        "{suggestions:?}"
    );
    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::NameSuggestion(wave())),
    );
    assert_eq!(name_in_modal(&app), format!("lobby-<:wave:{}>", WAVE.0));

    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Name("hello :wav".to_owned())),
    );
    // Enter in another field (the URL's) or the button does not complete: it submits.
    assert_eq!(
        channel_create::route(&app, channel_create::Message::Submit),
        channel_create::Routed::Store(flaxative_core::ChannelCreateAction::Submit)
    );
    let told = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::NameSubmit),
    );
    assert_actions!(
        told,
        [UserAction::ChannelCreate(
            flaxative_core::ChannelCreateAction::SetName(format!("hello <:wave:{}>", WAVE.0))
        )]
    );
    assert!(
        create_modal(&app).is_some(),
        "Enter picked, it did not submit"
    );
    // Nothing left to complete: Enter submits.
    let told = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::NameSubmit),
    );
    assert_actions!(
        told,
        [UserAction::ChannelCreate(
            flaxative_core::ChannelCreateAction::Submit
        )]
    );
}

/// The channel settings' Overview completes `:name` the same way, into the draft; its emoji
/// button is the shell's (it opens the picker).
#[test]
fn the_settings_name_field_completes_to_the_token() {
    let mut app = forked();
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenChannelSettings {
            channel_id: GENERAL,
            tab: Some(ChannelTab::Overview),
        },
    )));
    let edit = |app: &mut App, name: &str| {
        app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Form(
            FormAction::Edit(FieldEdit::Name(name.to_owned())),
        ))));
    };
    edit(&mut app, "general :wav");
    let mut state = channel_settings::State::default();
    // Enter in another field (the URL's) saves; it does not complete the name.
    let told = channel_settings::update_with(
        &mut state,
        channel_settings::Message::Overview(channel_settings::overview::Message::Submit),
        &app,
    );
    assert_actions!(
        told,
        [UserAction::Admin(AdminAction::Form(FormAction::Save))]
    );
    let told = channel_settings::update_with(
        &mut state,
        channel_settings::Message::Overview(channel_settings::overview::Message::NameSubmit),
        &app,
    );
    assert_actions!(
        told,
        [UserAction::Admin(AdminAction::Form(FormAction::Edit(
            FieldEdit::Name(format!("general <:wave:{}>", WAVE.0))
        )))]
    );
    let told = channel_settings::update_with(
        &mut state,
        channel_settings::Message::Overview(channel_settings::overview::Message::NameEmoji(
            anchor(),
        )),
        &app,
    );
    assert!(told.is_empty(), "{told:?}");
    // A pick for the open settings goes into the draft.
    let picked = channel_name_field::picked(&app, &wave());
    assert_actions!(
        picked,
        [UserAction::Admin(AdminAction::Form(FormAction::Edit(
            FieldEdit::Name(format!("general :wav<:wave:{}>", WAVE.0))
        )))]
    );
}

/// The magenta of the stand-in emoji picture.
fn is_magenta([r, g, b, _]: [u8; 4]) -> bool {
    r > 0xe0 && g < 0x30 && b > 0xe0
}

/// #general renamed `<:wave:…> general`: the channel list asks for the emoji's picture and
/// draws it in the row, and reads the row as `:wave: general`; the window title, which draws
/// no images, says `:wave:`.
#[test]
fn the_sidebar_draws_a_custom_emoji_image() {
    let mut app = forked();
    app.channels.by_id.get_mut(&GENERAL).expect("#general").name =
        Some(format!("<:wave:{}> general", WAVE.0));
    let mut local = Local::default();
    local.account.messages.sync(&app);
    let model = main::model(&app);
    let (still, _) = main::media::wanted(&model, &app, &local);
    let picture = still
        .into_iter()
        .find(|url| url.path().ends_with(&format!("/emojis/{}.webp", WAVE.0)))
        .expect("the channel list asks for the emoji's picture");
    local.media.images.insert(
        picture,
        LoadedImage::Still(image::RgbaImage::from_pixel(
            128,
            128,
            image::Rgba([255, 0, 255, 255]),
        )),
    );

    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let placed = harness.placed(&mut frame);
    let (_, row) = placed
        .iter()
        .find(|(text, bounds)| text == ":wave: general" && bounds.x < 320.0)
        .unwrap_or_else(|| panic!("the channel row: {placed:?}"))
        .clone();
    let pixels = harness.draw(&frame, Point::ORIGIN, "custom_emoji_sidebar");
    let magenta = (row.y as usize..(row.y + row.height) as usize)
        .flat_map(|y| (row.x as usize..(row.x + row.width) as usize).map(move |x| (x, y)))
        .filter(|(x, y)| is_magenta(headless::pixel(&pixels, *x, *y)))
        .count();
    assert!(
        magenta > 100,
        "the row's emoji is not the picture: {magenta} pixels"
    );

    let title = flaxative_ui::app::window_title(&app, "dev");
    assert!(title.starts_with("#:wave: general | "), "{title}");
}

/// An animated custom emoji in a name asks for its animation while "Play animated emoji"
/// plays (the window focused), as a message's does; never otherwise.
#[test]
fn an_animated_name_emoji_plays_with_the_setting() {
    let mut app = forked();
    app.channels.by_id.get_mut(&GENERAL).expect("#general").name =
        Some(format!("<a:party:{}> general", PARTY.0));
    let local = Local::default();
    let animation = |urls: &[url::Url]| {
        urls.iter()
            .any(|url| url.path().contains(&PARTY.0.to_string()))
    };
    assert!(
        animation(&main::media::name_emoji_animated(&app)),
        "the name's animation is known"
    );
    user(&mut app, UserAction::WindowFocus(true));
    assert!(main::media::animate_emoji(&app), "focused, emoji play");
    let model = main::model(&app);
    let (still, animated) = main::media::wanted(&model, &app, &local);
    assert!(
        still
            .iter()
            .any(|url| url.path().ends_with(&format!("/emojis/{}.webp", PARTY.0))),
        "{still:?}"
    );
    assert!(animation(&animated), "{animated:?}");
    user(&mut app, UserAction::WindowFocus(false));
    assert!(
        !main::media::animate_emoji(&app),
        "unfocused, emoji are still"
    );
    let model = main::model(&app);
    let (still, animated) = main::media::wanted(&model, &app, &local);
    assert!(!animation(&animated), "{animated:?}");
    // The still stays.
    assert!(
        still
            .iter()
            .any(|url| url.path().ends_with(&format!("/emojis/{}.webp", PARTY.0))),
        "{still:?}"
    );
}

/// An animated name in a guild that is not shown asks for its still only: its animation
/// would keep the animation clock ticking for nothing (the shell ticks while an animation in
/// `media::State::playing`, the `wanted` animations, has loaded).
#[test]
fn an_animated_name_in_another_guild_does_not_play() {
    let mut app = forked();
    user(&mut app, UserAction::WindowFocus(true));
    assert!(main::media::animate_emoji(&app));
    // A channel of another guild named with the animated :party:.
    let other_guild = Snowflake(1_554_247_100_000_000_900);
    let mut other = app.channels.by_id[&GENERAL].clone();
    other.id = Snowflake(1_554_247_100_000_000_901);
    other.guild_id = Some(other_guild);
    other.name = Some(format!("<a:party:{}> elsewhere", PARTY.0));
    app.channels.by_id.insert(other.id, other);
    let local = Local::default();
    let model = main::model(&app);
    let (still, animated) = main::media::wanted(&model, &app, &local);
    assert!(
        still
            .iter()
            .any(|url| url.path().ends_with(&format!("/emojis/{}.webp", PARTY.0))),
        "its still: {still:?}"
    );
    assert!(
        !animated
            .iter()
            .any(|url| url.path().contains(&PARTY.0.to_string())),
        "no animation: {animated:?}"
    );
    // What `wanted` asks to animate is what the shell keeps in `media::State::playing` and
    // ticks the clock for: the other guild's name is not in it.
    assert!(
        !main::media::name_emoji_animated(&app)
            .iter()
            .any(|url| url.path().contains(&PARTY.0.to_string()))
    );
}

/// An emoji that would push the name past 100 characters is not put in (the store would cut
/// its token in half): the field stays as it was, from the button, a suggestion or Enter.
#[test]
fn an_emoji_past_the_longest_name_is_not_put_in() {
    let mut app = forked();
    let mut local = Local::default();
    open_create(&mut local, &mut app);
    let long = "a".repeat(95);
    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Name(long.clone())),
    );
    assert!(channel_name_field::picked(&app, &wave()).is_empty());
    assert_eq!(channel_name_field::completed(&long, &wave()), None);
    // A Unicode emoji still fits.
    assert!(!channel_name_field::picked(&app, &EmojiRef::Unicode("🎮".to_owned())).is_empty());

    let typed = format!("{}-:wav", "a".repeat(90));
    let _ = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::Name(typed.clone())),
    );
    let told = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::NameSuggestion(wave())),
    );
    assert!(told.is_empty(), "{told:?}");
    let told = tell(
        &mut local,
        &mut app,
        create(channel_create::Message::NameSubmit),
    );
    assert!(told.is_empty(), "{told:?}");
    assert_eq!(name_in_modal(&app), typed);
}

/// Only channel names hold custom emoji: a guild's name with a token asks for no picture and
/// shows the token as text, as the web app does (nobody dresses a name up as an emoji).
#[test]
fn a_guild_name_shows_a_token_as_text() {
    let mut app = forked();
    let token = format!("<:wave:{}>", WAVE.0);
    app.guilds.by_id.get_mut(&GUILD).expect("Forked").guild.name = format!("{token} Forked");
    let still = main::media::name_emoji(&app);
    assert!(
        !still
            .iter()
            .any(|url| url.path().ends_with(&format!("/emojis/{}.webp", WAVE.0))),
        "{still:?}"
    );
    let pieces = flaxative_ui::widgets::emoji_text::pieces(&format!("{token} Forked"), None);
    assert_eq!(
        pieces,
        vec![flaxative_ui::widgets::emoji_text::Piece::Text(format!(
            "{token} Forked"
        ))]
    );
    // The same token in a channel's name is a picture.
    app.channels.by_id.get_mut(&GENERAL).expect("#general").name = Some(token.clone());
    assert!(
        main::media::name_emoji(&app)
            .iter()
            .any(|url| url.path().ends_with(&format!("/emojis/{}.webp", WAVE.0)))
    );
}
