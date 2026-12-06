//! Animated custom emoji of soundboard sounds (#1525): the popout's tiles play under the
//! emoji picker grid's rule (visible and "Play animated emojis"), a sound shown as playing
//! (its tile while its effect shows, the emoji after a member's name in the voice sidebar
//! and over the call tile) plays while motion is not reduced and the window is active, and
//! only what is visible or playing is asked for.

use std::time::Duration;

use flaxative_core::{ApiResult, App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::images::{Frame, Images, LoadedImage};
use flaxative_ui::screens::main::soundboard::{self, EmojiImage, Message, State, effect, picker};
use flaxative_ui::screens::main::{self, media};
use flaxative_ui::widgets::emoji::{self as emoji_widget, EmojiRef};
use fluxer_proto::{Endpoints, GatewayEvent, Snowflake, SoundboardSound};
use iced::widget::image::Handle;
use serde_json::{Value, json};
use url::Url;

mod common;
use common::{ADA, CHARLIE, GUILD, HANGOUT, app_with_history, user, voice_state, voice_update};

const MINE: &str = "amber-kestrel";
/// The custom emoji of `fixtures/gateway/guild_emojis_update.json`, given to Forked.
const BLOBWAVE: Snowflake = Snowflake(1_539_982_384_693_272_577);
const PARTYPARROT: Snowflake = Snowflake(1_539_982_384_693_272_578);
/// The emoji picker cell's rung (`EMOJI_PICKER_CUSTOM_EMOJI_SIZE`).
const PICKER_RUNG: u16 = 48;

fn parrot() -> EmojiRef {
    EmojiRef::Custom {
        id: PARTYPARROT,
        name: "partyparrot".to_owned(),
        animated: true,
    }
}

fn sound(id: u64, name: &str, emoji_id: Option<Snowflake>, emoji_name: &str) -> SoundboardSound {
    serde_json::from_value(json!({
        "sound_id": id.to_string(),
        "guild_id": GUILD.to_string(),
        "name": name,
        "volume": 1.0,
        "emoji_id": emoji_id.map(|id| id.to_string()),
        "emoji_name": emoji_name,
        "user_id": CHARLIE.to_string(),
        "available": true,
        "duration_ms": 1200,
        "content_type": "audio/ogg",
        "url": format!("https://media.fluxer.test/soundboard-sounds/{}/{id}.ogg", GUILD.0),
    }))
    .expect("a sound")
}

/// Forked's sounds: a party parrot (animated), a wave (still custom), an airhorn (Unicode),
/// a silence (no emoji).
fn forked_sounds() -> Vec<SoundboardSound> {
    vec![
        sound(101, "party", Some(PARTYPARROT), ""),
        sound(102, "wave", Some(BLOBWAVE), ""),
        sound(103, "airhorn", None, "📯"),
        sound(104, "silence", None, ""),
    ]
}

/// In #Hangout with the window focused, Forked's custom emoji known, the popout's lists
/// answered with `sounds`.
fn in_call_with(sounds: Vec<SoundboardSound>) -> App {
    let mut app = app_with_history(Vec::new());
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/guild_emojis_update.json"
    ))
    .expect("fixture frame");
    let mut data = frame["d"].clone();
    data["guild_id"] = json!(GUILD.to_string());
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("GUILD_EMOJIS_UPDATE", data).expect("an emoji update"),
    ));
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/voice_server_update.json"
    ))
    .expect("fixture frame");
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", frame["d"].clone())
            .expect("a voice server update"),
    ));
    app.apply(CoreEvent::Voice(
        flaxative_core::voice::VoiceEvent::Connected,
    ));
    voice_update(&mut app, voice_state(CHARLIE, MINE));
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    user(&mut app, UserAction::OpenSoundboard);
    app.apply(CoreEvent::Api(ApiResult::GuildSounds {
        guild_id: GUILD,
        sounds,
    }));
    app.apply(CoreEvent::Api(ApiResult::DefaultSounds(Vec::new())));
    app.apply(CoreEvent::User(UserAction::WindowFocus(true)));
    app
}

fn in_call() -> App {
    in_call_with(forked_sounds())
}

fn endpoints(app: &App) -> Endpoints {
    match &app.session.auth {
        flaxative_core::Auth::LoggedIn { endpoints, .. } => endpoints.clone(),
        _ => panic!("logged in"),
    }
}

/// The popout, open.
fn opened() -> State {
    let mut state = State::default();
    let _ = soundboard::toggle(&mut state);
    state
}

/// `user_id` plays sound `sound_id` of Forked with `emoji_id` in #Hangout.
fn play(app: &mut App, user_id: u64, sound_id: u64, emoji_id: Option<Snowflake>) {
    let data = json!({
        "channel_id": HANGOUT.to_string(),
        "guild_id": GUILD.to_string(),
        "user_id": user_id.to_string(),
        "sound_id": sound_id.to_string(),
        "source_guild_id": GUILD.to_string(),
        "sound_volume": 1,
        "emoji_id": emoji_id.map(|id| id.to_string()),
        "emoji_name": null,
        "url": "https://media.fluxer.test/soundboard-sounds/1/1.wav",
        "duration_ms": 300,
        "content_type": "audio/wav",
    });
    let event = GatewayEvent::from_dispatch("VOICE_CHANNEL_EFFECT_SEND", data).expect("an effect");
    app.apply(CoreEvent::Gateway(event));
}

/// The animated URLs the main screen asks for and plays (`State::playing`).
fn animated_wanted(app: &App, local: &Local) -> Vec<Url> {
    main::media::wanted(&main::model(app), app, local).1
}

/// Root cause, popout: the tile of a sound whose emoji is animated asks for the still
/// image only, so its first frame is all that is ever drawn.
#[test]
fn the_grid_asks_for_an_animated_icon_s_animation() {
    let app = in_call();
    let local = Local {
        soundboard: opened(),
        ..Local::default()
    };
    let animation = emoji_widget::url_at(&parrot(), &endpoints(&app), PICKER_RUNG, true)
        .expect("an animated URL");
    assert!(
        animation
            .query()
            .is_some_and(|query| query.contains("animated=true"))
    );
    assert!(
        animated_wanted(&app, &local).contains(&animation),
        "the popout's party parrot is asked for animated"
    );
}

/// Root cause, voice sidebar and call tile: the emoji of a sound just played is drawn from
/// its still image (`emoji_of` dropped the emoji's animation).
#[test]
fn a_played_animated_icon_asks_for_its_animation() {
    let mut app = in_call();
    play(&mut app, CHARLIE, 101, Some(PARTYPARROT));
    let effect = soundboard::effect::of_user(
        &app,
        Snowflake(CHARLIE),
        HANGOUT,
        soundboard::effect::INLINE_SIZE,
    )
    .expect("charlie's effect");
    assert_eq!(effect.emoji.expect("an emoji").emoji, parrot());
    let local = Local::default();
    let wanted = animated_wanted(&app, &local);
    for size in [
        soundboard::effect::INLINE_SIZE,
        soundboard::effect::TILE_SIZE,
    ] {
        let animation =
            emoji_widget::url(&parrot(), &endpoints(&app), size, true).expect("an animated URL");
        assert!(wanted.contains(&animation), "{size} px: {wanted:?}");
    }
}

const DELAY: Duration = Duration::from_millis(100);

/// A three-frame animation at `url`, as a finished load would put it in.
fn load_animation(images: &mut Images, url: &Url) {
    images.insert(
        url.clone(),
        LoadedImage::Animated(
            [10u8, 20, 30]
                .into_iter()
                .map(|shade| Frame {
                    image: image::RgbaImage::from_pixel(
                        8,
                        8,
                        image::Rgba([shade, shade, shade, 255]),
                    ),
                    delay: DELAY,
                })
                .collect(),
        ),
    );
}

fn load_still(images: &mut Images, url: &Url) {
    images.insert(
        url.clone(),
        LoadedImage::Still(image::RgbaImage::from_pixel(
            8,
            8,
            image::Rgba([1, 2, 3, 255]),
        )),
    );
}

fn id(handle: Option<&Handle>) -> Option<iced::advanced::image::Id> {
    handle.map(Handle::id)
}

fn tile<'m>(model: &'m picker::PopoutModel, name: &str) -> &'m picker::TileModel {
    model
        .sections
        .iter()
        .flat_map(|section| section.rows.iter().flatten())
        .find(|tile| tile.name == name)
        .expect("the tile")
}

/// What `tile` draws for its emoji at `elapsed`.
fn tile_picture(tile: &picker::TileModel, images: &Images, elapsed: Duration) -> Option<Handle> {
    soundboard::custom_handle(
        &EmojiImage {
            emoji: tile.emoji.clone().expect("an emoji"),
            url: tile.emoji_url.clone(),
            animated: tile.emoji_animated.clone(),
        },
        images,
        elapsed,
    )
}

fn turn_off_animated_emoji(app: &mut App) {
    app.apply(CoreEvent::User(UserAction::Settings(
        flaxative_core::settings::SettingsAction::Write(Box::new(
            fluxer_proto::models::UserSettingsPatch {
                animate_emoji: Some(false),
                ..Default::default()
            },
        )),
    )));
}

/// The emoji picker grid's rule: the tiles in view play while "Play animated emojis" is on,
/// at the window's clock; nothing plays under reduced motion or while the window is not
/// active; still, Unicode and missing emoji are unchanged.
#[test]
fn grid_tiles_play_under_the_picker_grid_rule() {
    let mut app = in_call();
    let state = opened();
    let model = picker::model(&app, &state);
    let party = tile(&model, "party");
    let animation = emoji_widget::url_at(&parrot(), &endpoints(&app), PICKER_RUNG, true)
        .expect("an animated URL");
    assert_eq!(party.emoji_animated.as_ref(), Some(&animation));
    assert_eq!(
        soundboard::wanted_animated(&app, &state),
        vec![animation.clone()]
    );
    // The still stays asked for, and drawn until the animation has loaded.
    let still = party.emoji_url.clone().expect("the still");
    assert!(soundboard::wanted(&app, &state).contains(&still));
    let mut images = Images::default();
    load_still(&mut images, &still);
    let still_id = id(images.get(&still));
    assert_eq!(
        id(tile_picture(party, &images, Duration::ZERO).as_ref()),
        still_id
    );
    // Loaded: its frames follow the clock.
    load_animation(&mut images, &animation);
    let first = tile_picture(party, &images, Duration::ZERO);
    let second = tile_picture(party, &images, DELAY);
    assert_ne!(id(first.as_ref()), still_id);
    assert_ne!(
        id(first.as_ref()),
        id(second.as_ref()),
        "the frame advances"
    );

    // The other tiles do not change.
    for name in ["wave", "airhorn", "silence"] {
        assert_eq!(tile(&model, name).emoji_animated, None, "{name}");
    }
    assert_eq!(tile(&model, "silence").emoji, None);
    assert!(!tile(&model, "party").playing);

    // The setting off: the grid plays nothing (and the tile draws its still).
    let mut off = app.clone();
    turn_off_animated_emoji(&mut off);
    let model = picker::model(&off, &state);
    assert_eq!(tile(&model, "party").emoji_animated, None);
    assert_eq!(
        id(tile_picture(tile(&model, "party"), &images, DELAY).as_ref()),
        still_id
    );
    assert!(soundboard::wanted_animated(&off, &state).is_empty());

    // Reduced motion.
    media::set_system_reduced_motion(Some(true));
    assert!(soundboard::wanted_animated(&app, &state).is_empty());
    media::set_system_reduced_motion(None);

    // The window not active.
    app.apply(CoreEvent::User(UserAction::WindowFocus(false)));
    assert!(soundboard::wanted_animated(&app, &state).is_empty());
    let local = Local {
        soundboard: state.clone(),
        ..Local::default()
    };
    assert!(!animated_wanted(&app, &local).contains(&animation));

    // Closed: nothing.
    let mut closed = state;
    let _ = closed.close();
    app.apply(CoreEvent::User(UserAction::WindowFocus(true)));
    assert!(soundboard::wanted_animated(&app, &closed).is_empty());
}

/// A sound shown as playing: its tile plays for as long as its effect shows, even with
/// "Play animated emojis" off, but not under reduced motion or while the window is not
/// active.
#[test]
fn a_playing_tile_plays_while_its_effect_shows() {
    let mut app = in_call();
    turn_off_animated_emoji(&mut app);
    let state = opened();
    assert!(soundboard::wanted_animated(&app, &state).is_empty());
    play(&mut app, CHARLIE, 101, Some(PARTYPARROT));
    let model = picker::model(&app, &state);
    let party = tile(&model, "party");
    assert!(party.playing);
    let animation = emoji_widget::url_at(&parrot(), &endpoints(&app), PICKER_RUNG, true)
        .expect("an animated URL");
    assert_eq!(party.emoji_animated.as_ref(), Some(&animation));
    let mut images = Images::default();
    load_animation(&mut images, &animation);
    assert_ne!(
        id(tile_picture(party, &images, Duration::ZERO).as_ref()),
        id(tile_picture(party, &images, DELAY * 2).as_ref())
    );
    // Someone else playing it shows it as playing too; another sound's tile does not.
    assert!(!tile(&model, "wave").playing);

    media::set_system_reduced_motion(Some(true));
    assert_eq!(
        tile(&picker::model(&app, &state), "party").emoji_animated,
        None
    );
    media::set_system_reduced_motion(None);
    let mut unfocused = app.clone();
    unfocused.apply(CoreEvent::User(UserAction::WindowFocus(false)));
    assert_eq!(
        tile(&picker::model(&unfocused, &state), "party").emoji_animated,
        None
    );

    // The effect's timer ends it: the tile is still again.
    let mut ended = in_call();
    turn_off_animated_emoji(&mut ended);
    play(&mut ended, ADA, 102, Some(BLOBWAVE));
    let model = picker::model(&ended, &state);
    assert!(tile(&model, "wave").playing);
    assert_eq!(
        tile(&model, "wave").emoji_animated,
        None,
        "a still emoji stays still"
    );
    assert!(!tile(&model, "party").playing);
}

/// The emoji after the member's name in the voice sidebar and over their call tile plays
/// while the effect shows, at the window's clock; not under reduced motion or while the
/// window is not active; a still or Unicode emoji is unchanged.
#[test]
fn a_played_icon_plays_in_the_sidebar_and_on_the_tile() {
    let mut app = in_call();
    turn_off_animated_emoji(&mut app);
    play(&mut app, CHARLIE, 101, Some(PARTYPARROT));
    let endpoints = endpoints(&app);
    for size in [effect::INLINE_SIZE, effect::TILE_SIZE] {
        let model =
            effect::of_user(&app, Snowflake(CHARLIE), HANGOUT, size).expect("charlie's effect");
        let emoji = model.emoji.clone().expect("an emoji");
        let animation = emoji_widget::url(&parrot(), &endpoints, size, true).expect("animated");
        assert_eq!(emoji.animated.as_ref(), Some(&animation), "{size} px");
        let mut images = Images::default();
        load_still(&mut images, emoji.url.as_ref().expect("the still"));
        let still = match effect::resolve(&model, &images, Duration::ZERO) {
            effect::Glyph::Image(handle) => handle,
            other => panic!("{other:?}"),
        };
        load_animation(&mut images, &animation);
        let frame = |elapsed| match effect::resolve(&model, &images, elapsed) {
            effect::Glyph::Image(handle) => handle,
            other => panic!("{other:?}"),
        };
        assert_ne!(frame(Duration::ZERO).id(), still.id());
        assert_ne!(frame(Duration::ZERO).id(), frame(DELAY).id(), "{size} px");
    }
    // The sidebar's row carries it.
    let sidebar = main::voice_participants::channel(
        &app,
        HANGOUT,
        &main::voice_participants::State::default(),
    );
    let charlie = sidebar
        .participants
        .iter()
        .find(|participant| participant.user_id == Snowflake(CHARLIE))
        .expect("charlie's row");
    assert!(
        charlie
            .effect
            .as_ref()
            .and_then(|effect| effect.emoji.as_ref())
            .is_some_and(|emoji| emoji.animated.is_some())
    );

    media::set_system_reduced_motion(Some(true));
    assert!(effect::wanted_animated(&app).is_empty());
    media::set_system_reduced_motion(None);
    let mut unfocused = app.clone();
    unfocused.apply(CoreEvent::User(UserAction::WindowFocus(false)));
    assert!(effect::wanted_animated(&unfocused).is_empty());
    assert!(!effect::wanted_animated(&app).is_empty());

    // A still custom emoji and a Unicode one have no animation.
    let mut still = in_call();
    play(&mut still, ADA, 102, Some(BLOBWAVE));
    let model = effect::of_user(&still, Snowflake(ADA), HANGOUT, effect::INLINE_SIZE)
        .expect("ada's effect");
    assert_eq!(model.emoji.expect("an emoji").animated, None);
    assert!(effect::wanted_animated(&still).is_empty());
}

/// `count` sounds of Forked, each with its own animated custom emoji.
fn many_animated(app: &mut App, count: u64) -> Vec<SoundboardSound> {
    let emojis: Vec<Value> = (0..count)
        .map(|n| {
            json!({
                "id": (1_600_000_000_000_000_000 + n).to_string(),
                "name": format!("dance{n}"),
                "animated": true,
                "nsfw": false,
            })
        })
        .collect();
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch(
            "GUILD_EMOJIS_UPDATE",
            json!({ "guild_id": GUILD.to_string(), "emojis": emojis }),
        )
        .expect("an emoji update"),
    ));
    (0..count)
        .map(|n| {
            sound(
                1_000 + n,
                &format!("dance {n:03}"),
                Some(Snowflake(1_600_000_000_000_000_000 + n)),
                "",
            )
        })
        .collect()
}

/// A soundboard of 150 animated emoji plays the tiles in view only (a few rows), whatever is
/// scrolled to; what scrolled away or closed is dropped at once.
#[test]
fn many_animated_icons_play_only_what_is_in_view() {
    let mut app = in_call();
    let sounds = many_animated(&mut app, 150);
    app.apply(CoreEvent::Api(ApiResult::GuildSounds {
        guild_id: GUILD,
        sounds,
    }));
    let mut state = opened();
    let top = soundboard::wanted_animated(&app, &state);
    assert!(!top.is_empty());
    assert!(top.len() <= picker::MAX_ANIMATED_TILES, "{}", top.len());
    // The rows a 448 px list shows, three tiles each.
    assert!(top.len() <= 12 * picker::COLUMNS, "{}", top.len());
    let model = picker::model(&app, &state);
    let first = &model.sections[0].rows[0][0];
    assert_eq!(first.name, "dance 000");
    assert!(top.contains(first.emoji_animated.as_ref().expect("in view")));
    let last = model.sections[0]
        .rows
        .last()
        .expect("rows")
        .last()
        .expect("a tile");
    assert_eq!(last.emoji_animated, None, "far below the viewport");

    // Scrolled to the middle: other tiles, as many.
    let tops = picker::row_tops(&model.sections);
    let _ = soundboard::update(
        &mut state,
        Message::Scrolled(picker::Viewport {
            y: tops[0][25],
            height: 300.0,
        }),
        &app,
    );
    let middle = soundboard::wanted_animated(&app, &state);
    assert!(
        !middle.is_empty() && middle.len() <= 8 * picker::COLUMNS,
        "{}",
        middle.len()
    );
    assert!(middle.iter().all(|url| !top.contains(url)));

    // The ones scrolled away are dropped once the screen asks for the others.
    let mut local = Local {
        soundboard: state.clone(),
        ..Local::default()
    };
    for url in &top {
        load_animation(&mut local.media.images, url);
    }
    local.media.retain_soundboard_animations(&top);
    assert_eq!(local.media.soundboard_animations_decoded(), top.len());
    for url in &middle {
        load_animation(&mut local.media.images, url);
    }
    let (still, animated) = main::media::wanted(&main::model(&app), &app, &local);
    let _ = local
        .media
        .images
        .request_all(still.iter().chain(&animated));
    let wanted = main::media::soundboard_animations(&app, &local);
    assert_eq!(wanted, middle);
    local.media.retain_soundboard_animations(&wanted);
    assert_eq!(local.media.soundboard_animations_decoded(), middle.len());
    assert!(
        top.iter()
            .all(|url| local.media.images.picture(url).is_none())
    );

    // Closed: every one is dropped.
    let _ = local.soundboard.close();
    let (still, animated) = main::media::wanted(&main::model(&app), &app, &local);
    let _ = local
        .media
        .images
        .request_all(still.iter().chain(&animated));
    let wanted = main::media::soundboard_animations(&app, &local);
    assert!(wanted.is_empty());
    local.media.retain_soundboard_animations(&wanted);
    assert_eq!(local.media.soundboard_animations_decoded(), 0);
}

/// #1575, root cause: the emoji field of the upload and edit dialogs drew every emoji from
/// its still image at a stopped clock, and asked for no animation. Its grid and its chosen
/// emoji now play an animated custom emoji under the emoji picker grid's rule.
#[test]
fn the_sound_emoji_field_plays_animated_emoji() {
    use flaxative_core::voice::SoundEmoji;
    use soundboard::{edit, upload};
    // No sound has the party parrot: the popout's grid asks for nothing animated.
    let mut app = in_call_with(vec![sound(103, "airhorn", None, "📯")]);
    let mut local = Local {
        soundboard: opened(),
        ..Local::default()
    };
    let animation = emoji_widget::url_at(&parrot(), &endpoints(&app), PICKER_RUNG, true)
        .expect("an animated URL");
    soundboard::update(&mut local.soundboard, Message::OpenUpload, &app);
    assert!(!animated_wanted(&app, &local).contains(&animation));
    soundboard::update(
        &mut local.soundboard,
        Message::Upload(upload::Message::Emoji(edit::EmojiMessage::Toggle)),
        &app,
    );
    // The grid: the parrot's choice plays.
    let form = local.soundboard.upload.as_ref().expect("the upload dialog");
    let model = edit::field_model(&app, &form.emoji, GUILD);
    let choice = model
        .choices
        .as_ref()
        .and_then(|choices| {
            choices
                .iter()
                .find(|choice| choice.emoji == SoundEmoji::Custom(PARTYPARROT))
        })
        .expect("the party parrot is offered");
    assert_eq!(choice.animated.as_ref(), Some(&animation));
    let wave = model
        .choices
        .iter()
        .flatten()
        .find(|choice| choice.emoji == SoundEmoji::Custom(BLOBWAVE))
        .expect("the wave is offered");
    assert_eq!(wave.animated, None, "a still emoji has no animation");
    assert!(animated_wanted(&app, &local).contains(&animation));

    // Picked, the field's emoji plays, at the window's clock.
    soundboard::update(
        &mut local.soundboard,
        Message::Upload(upload::Message::Emoji(edit::EmojiMessage::Pick(
            SoundEmoji::Custom(PARTYPARROT),
        ))),
        &app,
    );
    let form = local.soundboard.upload.as_ref().expect("the upload dialog");
    let value = edit::field_model(&app, &form.emoji, GUILD)
        .value
        .expect("the parrot");
    assert_eq!(value.animated.as_ref(), Some(&animation));
    assert!(animated_wanted(&app, &local).contains(&animation));
    let mut images = Images::default();
    load_animation(&mut images, &animation);
    let first = soundboard::custom_handle(&value, &images, Duration::ZERO);
    let later = soundboard::custom_handle(&value, &images, DELAY + DELAY / 2);
    assert!(first.is_some() && later.is_some());
    assert_ne!(id(first.as_ref()), id(later.as_ref()), "the frames move on");

    // "Play animated emojis" off: still.
    turn_off_animated_emoji(&mut app);
    let form = local.soundboard.upload.as_ref().expect("the upload dialog");
    assert_eq!(
        edit::field_model(&app, &form.emoji, GUILD)
            .value
            .and_then(|value| value.animated),
        None
    );
    assert!(!animated_wanted(&app, &local).contains(&animation));
}
