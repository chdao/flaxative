//! The expression picker (Text chat plan, Task 27; spec §3.4, §9.5): its tabs, the emoji
//! grid's columns, rail and search, what a pick tells the store, the premium banner, the
//! resize rule and which images it asks for. The store is the devserver `textchat`
//! scenario's READY (`fixtures/gateway/textchat_ready.json`) driven through `App::apply`.
//!
//! Nothing here builds a renderer, so this binary runs on every CI runner; the picker's
//! pictures are the `emoji_picker*` and `sticker_picker` screenshot tests.

use flaxative_core::chat::PickTarget;
use flaxative_core::selectors::{EmojiPickerModel, PickerFilter, emoji_picker};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, SettingsTab, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main;
use flaxative_ui::screens::main::composer::InputButton;
use flaxative_ui::screens::main::expressions::{
    self, DEFAULT_SIZE, Edge, Message, PickOwner, State, Tab, emoji_grid, skin_tone, stickers,
};
use flaxative_ui::screens::main::modals::custom_status;
use flaxative_ui::widgets::emoji::{self as emoji_widget, EmojiRef as WidgetEmoji};
use fluxer_proto::{GatewayEvent, Snowflake};
use iced::keyboard::Modifiers;
use iced::{Point, Rectangle, Size};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const DM_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);
const MESSAGE: Snowflake = Snowflake(1_554_260_000_000_000_002);
const BLOBWAVE: Snowflake = Snowflake(1_554_247_000_000_000_001);

fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

/// Logged in with the textchat READY, #general open.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    app
}

fn anchor() -> Rectangle {
    Rectangle::new(Point::new(1100.0, 660.0), Size::new(32.0, 32.0))
}

/// The picker opened from the composer's emoji button in #general.
fn open_emojis(app: &App) -> State {
    let mut state = State::default();
    state.toggle(GENERAL, Tab::Emojis, Some(anchor()));
    assert!(state.is_open(), "the button opens the picker");
    let _ = app;
    state
}

fn model(app: &App, query: &str) -> EmojiPickerModel {
    emoji_picker(
        app,
        query,
        &PickerFilter {
            channel_id: Some(GENERAL),
        },
    )
}

#[test]
fn tabs_and_default_tab() {
    let app = app();
    // The instance has a GIF provider: all four tabs, in the original's order.
    assert_eq!(
        expressions::tabs(
            &app,
            &PickTarget::Composer {
                channel_id: GENERAL
            }
        ),
        vec![Tab::Gifs, Tab::Media, Tab::Stickers, Tab::Emojis]
    );
    assert_eq!(
        Tab::ALL.map(Tab::label),
        ["GIFs", "Media", "Stickers", "Emojis"]
    );
    // Without one, no GIFs tab.
    let mut no_gifs = app.clone();
    no_gifs.session.gif = None;
    assert_eq!(
        expressions::tabs(
            &no_gifs,
            &PickTarget::Composer {
                channel_id: GENERAL
            }
        ),
        vec![Tab::Media, Tab::Stickers, Tab::Emojis]
    );
    // A reaction picks emoji only.
    let reaction = PickTarget::Reaction {
        channel_id: GENERAL,
        message_id: MESSAGE,
    };
    assert_eq!(expressions::tabs(&app, &reaction), vec![Tab::Emojis]);

    // `ExpressionPicker.selectedTab` starts on Emojis.
    let mut state = State::default();
    assert_eq!(state.tab, Tab::Emojis);
    assert!(!state.is_open());
    // The composer's buttons toggle: open on their tab, switch tabs, close on the same one.
    assert_eq!(Tab::from_button(InputButton::Stickers), Some(Tab::Stickers));
    assert_eq!(Tab::from_button(InputButton::Send), None);
    state.toggle(GENERAL, Tab::Stickers, Some(anchor()));
    assert!(state.is_open());
    assert_eq!(state.tab, Tab::Stickers);
    assert_eq!(state.selected_button(), Some(InputButton::Stickers));
    state.toggle(GENERAL, Tab::Media, Some(anchor()));
    assert!(state.is_open());
    assert_eq!(state.tab, Tab::Media);
    state.toggle(GENERAL, Tab::Media, Some(anchor()));
    assert!(!state.is_open());
    // The tab is remembered for the next opening.
    assert_eq!(state.tab, Tab::Media);
    assert_eq!(state.selected_button(), None);

    // A tab click switches; Ctrl+E and Ctrl+S open on their tab.
    let mut state = open_emojis(&app);
    let _ = expressions::update(&mut state, Message::Tab(Tab::Stickers), &app);
    assert_eq!(state.tab, Tab::Stickers);
    let mut state = State::default();
    let _ = expressions::update(&mut state, Message::Shortcut(Tab::Emojis), &app);
    assert!(state.is_open());
    assert_eq!(state.tab, Tab::Emojis);
    let _ = expressions::update(&mut state, Message::Shortcut(Tab::Emojis), &app);
    assert!(!state.is_open(), "the shortcut toggles");
    let _ = expressions::update(&mut state, Message::Shortcut(Tab::Stickers), &app);
    assert_eq!(state.tab, Tab::Stickers);
    // Escape and a click outside close it.
    assert!(state.close());
    assert!(!state.close());
}

#[test]
fn grid_columns_from_width() {
    // `getEmojiGridColumns`: 48 px cells, at least 5, 9 before the width is known.
    assert_eq!(emoji_grid::columns(0.0), 9);
    assert_eq!(emoji_grid::columns(528.0), 11);
    assert_eq!(emoji_grid::columns(575.0), 11);
    assert_eq!(emoji_grid::columns(576.0), 12);
    assert_eq!(emoji_grid::columns(200.0), 5);
    // The default 592 px popout leaves 528 px for the grid (rail 46, borders, padding 2 × 8).
    assert!((emoji_grid::grid_width(DEFAULT_SIZE.width) - 528.0).abs() < f32::EPSILON);
    // `getStickerGridColumns`: 120 px tracks with 8 px gaps.
    assert_eq!(stickers::columns(528.0), 4);
    assert_eq!(stickers::columns(100.0), 1);
    assert_eq!(stickers::columns(656.0), 5);

    // Rows: a header per section, then the cells `columns` per row.
    let app = app();
    let model = model(&app, "");
    let layout = emoji_grid::layout(&model, 11);
    let people = model
        .sections
        .iter()
        .position(|section| section.id == "people")
        .expect("a people section");
    let count = model.sections[people].items.len();
    let rows = layout
        .rows
        .iter()
        .filter(
            |row| matches!(row, emoji_grid::GridRow::Cells { section, .. } if *section == people),
        )
        .count();
    assert_eq!(rows, count.div_ceil(11));
}

#[test]
fn rail_jumps_to_section() {
    let app = app();
    let mut state = open_emojis(&app);
    let model = model(&app, "");
    let flags = model
        .sections
        .iter()
        .position(|section| section.id == "flags")
        .expect("a flags section");
    let columns = emoji_grid::columns(emoji_grid::grid_width(state.size.width));
    let layout = emoji_grid::layout(&model, columns);
    let offset = layout.section_offset(flags).expect("the section's header");
    assert!(offset > 1000.0, "flags are far down: {offset}");
    let actions = expressions::update(
        &mut state,
        Message::Emoji(emoji_grid::Message::Jump(flags)),
        &app,
    );
    assert!(actions.is_empty());
    let (_, y) = state.take_scroll().expect("a scroll request");
    assert!((y - offset).abs() < 0.5, "{y} vs {offset}");
    assert!(state.take_scroll().is_none(), "asked once");
    // The rail lists the sections that have a rail entry, in order.
    let rail = emoji_grid::rail(&model);
    assert_eq!(rail.last().map(|(index, _)| *index), Some(flags));
    assert!(
        rail.iter()
            .any(|(_, icon)| *icon == flaxative_core::selectors::SectionIcon::Guild(GUILD))
    );
}

#[test]
fn search_filters() {
    let app = app();
    let mut state = open_emojis(&app);
    let _ = expressions::update(
        &mut state,
        Message::Emoji(emoji_grid::Message::Query("wave".to_owned())),
        &app,
    );
    assert_eq!(state.emoji.query, "wave");
    let shown = expressions::emoji_model(&app, &state);
    assert_eq!(shown.sections.len(), 1);
    let names: Vec<&str> = shown.sections[0]
        .items
        .iter()
        .map(|cell| cell.names[0].as_str())
        .collect();
    assert!(names.contains(&"wave"), "{names:?}");
    assert!(names.contains(&"blobwave"), "{names:?}");
    assert!(!names.contains(&"grinning"));
    // The search bar's placeholder, and the stickers' search.
    assert_eq!(emoji_grid::PLACEHOLDER, "Find the emoji of your dreams");
    let _ = expressions::update(
        &mut state,
        Message::Stickers(stickers::Message::Query("hello".to_owned())),
        &app,
    );
    let sticker_view = stickers::model(&app, Some(GENERAL), &state.stickers.query);
    let found: Vec<&str> = sticker_view
        .sections
        .iter()
        .flat_map(|section| &section.stickers)
        .map(|sticker| sticker.name.as_str())
        .collect();
    assert_eq!(found, vec!["wave"], "matched by its tag");
    // No match: the empty state.
    let _ = expressions::update(
        &mut state,
        Message::Emoji(emoji_grid::Message::Query("zzzzqqq".to_owned())),
        &app,
    );
    assert!(
        expressions::emoji_model(&app, &state).sections[0]
            .items
            .is_empty()
    );
    assert_eq!(emoji_grid::NO_MATCH, "No emojis match that search");
}

#[test]
fn pick_emits_with_target_and_keep_open() {
    let app = app();
    let target = PickTarget::Reaction {
        channel_id: GENERAL,
        message_id: MESSAGE,
    };
    let mut state = State::default();
    let _ = expressions::update(
        &mut state,
        Message::Open {
            target,
            anchor: Some(anchor()),
        },
        &app,
    );
    assert!(state.is_open());
    assert_eq!(state.tab, Tab::Emojis);
    let model = expressions::emoji_model(&app, &state);
    let guild = model
        .sections
        .iter()
        .position(|section| section.icon == flaxative_core::selectors::SectionIcon::Guild(GUILD))
        .expect("the guild's section");
    let item = model.sections[guild]
        .items
        .iter()
        .position(|cell| cell.names[0] == "blobwave")
        .expect("blobwave");

    // Shift held: the pick keeps the picker open.
    let _ = expressions::update(&mut state, Message::Modifiers(Modifiers::SHIFT), &app);
    let actions = expressions::update(
        &mut state,
        Message::Emoji(emoji_grid::Message::Pick(guild, item)),
        &app,
    );
    let expected = flaxative_core::chat::EmojiRef::Custom {
        id: BLOBWAVE,
        name: "blobwave".to_owned(),
        animated: false,
    };
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::PickEmoji { target: picked, emoji, keep_open: true }]
                if *picked == target && *emoji == expected
        ),
        "{actions:?}"
    );
    assert!(state.is_open());
    // Without Shift: picked and closed.
    let _ = expressions::update(&mut state, Message::Modifiers(Modifiers::empty()), &app);
    let actions = expressions::update(
        &mut state,
        Message::Emoji(emoji_grid::Message::Pick(guild, item)),
        &app,
    );
    assert!(matches!(
        actions.as_slice(),
        [UserAction::PickEmoji {
            keep_open: false,
            ..
        }]
    ));
    assert!(!state.is_open());

    // From the composer: into the composer; a sticker goes to the store's sticker rule.
    let mut state = open_emojis(&app);
    let actions = expressions::update(
        &mut state,
        Message::Emoji(emoji_grid::Message::Pick(guild, item)),
        &app,
    );
    assert!(matches!(
        actions.as_slice(),
        [UserAction::PickEmoji {
            target: PickTarget::Composer {
                channel_id: GENERAL
            },
            ..
        }]
    ));
    let mut state = State::default();
    state.toggle(GENERAL, Tab::Stickers, None);
    let sticker = Snowflake(1_554_247_100_000_000_001);
    let actions = expressions::update(
        &mut state,
        Message::Stickers(stickers::Message::Pick(sticker)),
        &app,
    );
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::PickSticker { channel_id, sticker_id }]
                if *channel_id == GENERAL && *sticker_id == sticker
        ),
        "{actions:?}"
    );
    assert!(!state.is_open());

    // The skin tone: the current one first, then the others; choosing tells the store.
    assert_eq!(
        skin_tone::options(flaxative_emoji::SkinTone::Medium)[0],
        flaxative_emoji::SkinTone::Medium
    );
    assert_eq!(
        skin_tone::options(flaxative_emoji::SkinTone::Medium).len(),
        6
    );
    let mut state = open_emojis(&app);
    let _ = expressions::update(&mut state, Message::SkinTones(true), &app);
    assert!(state.skin_tones_open);
    let actions = expressions::update(
        &mut state,
        Message::SkinTone(flaxative_emoji::SkinTone::Dark),
        &app,
    );
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::SetSkinTone(flaxative_emoji::SkinTone::Dark)]
        ),
        "{actions:?}"
    );
    assert!(!state.skin_tones_open);
}

#[test]
fn locked_banner_counts() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::SelectGuild(None)));
    app.apply(CoreEvent::User(UserAction::SelectChannel(DM_ADA)));
    let mut state = State::default();
    state.toggle(DM_ADA, Tab::Emojis, None);
    // In a DM the guild's two custom emoji need global expressions: hidden and counted.
    let model = expressions::emoji_model(&app, &state);
    assert_eq!(model.locked_count, 2);
    assert_eq!(model.locked_guilds, vec![GUILD]);
    assert!(
        model
            .sections
            .iter()
            .all(|section| section.icon != flaxative_core::selectors::SectionIcon::Guild(GUILD))
    );
    // The fixture's instance is self-hosted without premium: no banner.
    assert_eq!(expressions::banner(&app, &model, ""), None);
    app.session.premium_features = true;
    assert_eq!(
        expressions::banner(&app, &model, "").map(|banner| banner.text),
        Some("Unlock 2 custom emojis from 1 community with Plutonium.".to_owned())
    );
    // Not while searching.
    assert_eq!(expressions::banner(&app, &model, "wave"), None);
    assert_eq!(
        expressions::banner_text(1, 3, "emoji"),
        "Unlock 1 custom emoji from 3 communities with Plutonium."
    );
    // Dismissed, it stays away.
    let _ = expressions::update(&mut state, Message::DismissBanner, &app);
    assert!(state.banner_dismissed);
}

#[test]
fn resize_snaps_48() {
    let window = Size::new(1920.0, 1080.0);
    // `clampResizablePaneDimension` with the 48 px step offset by the 64 px chrome.
    assert!((expressions::snap_width(592.0, 1888.0) - 592.0).abs() < f32::EPSILON);
    assert!((expressions::snap_width(600.0, 1888.0) - 592.0).abs() < f32::EPSILON);
    assert!((expressions::snap_width(639.0, 1888.0) - 592.0).abs() < f32::EPSILON);
    assert!((expressions::snap_width(640.0, 1888.0) - 640.0).abs() < f32::EPSILON);
    // Below the 360 px minimum: the next step up.
    assert!((expressions::snap_width(100.0, 1888.0) - 400.0).abs() < f32::EPSILON);
    // Height: only clamped, between 360 and the window less 2 × 16.
    let size = expressions::clamp_size(Size::new(700.0, 2000.0), window);
    assert!((size.width - 688.0).abs() < f32::EPSILON);
    assert!((size.height - 1048.0).abs() < f32::EPSILON);
    let size = expressions::clamp_size(Size::new(700.0, 100.0), window);
    assert!((size.height - 360.0).abs() < f32::EPSILON);

    // Dragging the top-left corner up and left grows the popout (it is anchored at its
    // bottom right); the width lands on a step.
    let app = app();
    let mut state = open_emojis(&app);
    assert_eq!(state.size, DEFAULT_SIZE);
    let _ = expressions::update(&mut state, Message::ResizeStart(Edge::TopLeft), &app);
    let _ = expressions::update(
        &mut state,
        Message::ResizeMove(Point::new(500.0, 300.0)),
        &app,
    );
    let _ = expressions::update(
        &mut state,
        Message::ResizeMove(Point::new(430.0, 250.0)),
        &app,
    );
    let _ = expressions::update(&mut state, Message::ResizeEnd, &app);
    // 70 px wider asks for 662: 640 after snapping; 50 px taller.
    assert!(
        (state.size.width - 640.0).abs() < f32::EPSILON,
        "{:?}",
        state.size
    );
    assert!(
        (state.size.height - 740.0).abs() < f32::EPSILON,
        "{:?}",
        state.size
    );
    // Moves after the release change nothing.
    let _ = expressions::update(&mut state, Message::ResizeMove(Point::new(0.0, 0.0)), &app);
    assert!((state.size.width - 640.0).abs() < f32::EPSILON);
}

#[test]
fn only_visible_cells_request_images() {
    let app = app();
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        panic!("logged in");
    };
    let mut state = open_emojis(&app);
    let model = expressions::emoji_model(&app, &state);
    let url_of = |cell: &flaxative_core::selectors::EmojiCell| -> Url {
        let emoji = match &cell.emoji {
            flaxative_core::chat::EmojiRef::Unicode(text) => WidgetEmoji::Unicode(text.clone()),
            flaxative_core::chat::EmojiRef::Custom { id, name, animated } => WidgetEmoji::Custom {
                id: *id,
                name: name.clone(),
                animated: *animated,
            },
        };
        emoji_widget::url_at(&emoji, endpoints, emoji_grid::EMOJI_RUNG, false).expect("a URL")
    };
    let first = url_of(&model.sections[0].items[0]);
    let last_section = model.sections.last().expect("sections");
    let last = url_of(last_section.items.last().expect("flags"));

    let wanted = expressions::wanted(&app, &state);
    assert!(wanted.contains(&first), "the first row shows");
    assert!(!wanted.contains(&last), "the last flag is far below");
    // A window's worth of cells at most, not the ~3700 of the dataset.
    assert!(wanted.len() < 250, "{} images asked for", wanted.len());

    // Scrolled to the end: the reverse.
    let columns = emoji_grid::columns(emoji_grid::grid_width(state.size.width));
    let layout = emoji_grid::layout(&model, columns);
    let _ = expressions::update(
        &mut state,
        Message::Emoji(emoji_grid::Message::Scrolled(layout.height())),
        &app,
    );
    let wanted = expressions::wanted(&app, &state);
    assert!(wanted.contains(&last));
    assert!(!wanted.contains(&first));
    // Closed: nothing.
    state.close();
    assert!(expressions::wanted(&app, &state).is_empty());
}

/// Animated custom emoji play in the grid while "Animate emoji" is on, and in the hovered
/// cell's inspector always (`EmojiPicker.tsx`: `useShouldAnimate({kind: 'emoji'})`,
/// `EmojiPickerInspector.tsx`: `isHovering`).
#[test]
fn animated_emoji_play_in_the_picker() {
    let mut app = app();
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        panic!("logged in");
    };
    let endpoints = endpoints.clone();
    let mut state = open_emojis(&app);
    let model = expressions::emoji_model(&app, &state);
    let (section, item) = model
        .sections
        .iter()
        .enumerate()
        .find_map(|(s, section)| {
            section
                .items
                .iter()
                .position(|cell| {
                    matches!(&cell.emoji, flaxative_core::chat::EmojiRef::Custom { name, .. } if name == "partyparrot")
                })
                .map(|i| (s, i))
        })
        .expect("partyparrot in the picker");
    let parrot = WidgetEmoji::Custom {
        id: Snowflake(1_554_247_000_000_000_002),
        name: "partyparrot".to_owned(),
        animated: true,
    };
    let animated = emoji_widget::url_at(&parrot, &endpoints, emoji_grid::EMOJI_RUNG, true)
        .expect("an animated URL");
    // Scrolled to its section.
    let columns = emoji_grid::columns(emoji_grid::grid_width(state.size.width));
    let layout = emoji_grid::layout(&model, columns);
    let row = layout
        .rows
        .iter()
        .position(|row| matches!(row, emoji_grid::GridRow::Header { section: s } if *s == section))
        .expect("the section header");
    let _ = expressions::update(
        &mut state,
        Message::Emoji(emoji_grid::Message::Scrolled(layout.offsets[row])),
        &app,
    );
    assert!(
        expressions::wanted_animated(&app, &state).contains(&animated),
        "the setting is on by default: the grid plays it"
    );

    // The account's settings as shown (the one source, Settings plan Task 19).
    app.apply(flaxative_core::CoreEvent::User(
        flaxative_core::UserAction::Settings(flaxative_core::settings::SettingsAction::Write(
            Box::new(fluxer_proto::models::UserSettingsPatch {
                animate_emoji: Some(false),
                ..Default::default()
            }),
        )),
    ));
    assert!(!expressions::wanted_animated(&app, &state).contains(&animated));
    // Hovered: the inspector plays it anyway.
    let _ = expressions::update(
        &mut state,
        Message::Emoji(emoji_grid::Message::Hover(Some((section, item)))),
        &app,
    );
    let inspector = emoji_widget::url(&parrot, &endpoints, emoji_grid::INSPECTOR_EMOJI, true)
        .expect("an animated URL");
    assert!(expressions::wanted_animated(&app, &state).contains(&inspector));
}

/// A resize writes the picker's size to this machine's settings (`UI_EXPRESSION_PICKER_SIZE`,
/// #414); a picker opened later starts at the stored size.
#[test]
fn resize_is_stored_and_read_back() {
    use flaxative_core::settings::{LocalChange, Popout, SettingsAction};
    let app = app();
    let mut state = open_emojis(&app);
    let _ = expressions::update(&mut state, Message::ResizeStart(Edge::TopLeft), &app);
    let _ = expressions::update(
        &mut state,
        Message::ResizeMove(Point::new(500.0, 300.0)),
        &app,
    );
    let _ = expressions::update(
        &mut state,
        Message::ResizeMove(Point::new(430.0, 250.0)),
        &app,
    );
    let actions = expressions::update(&mut state, Message::ResizeEnd, &app);
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::Settings(SettingsAction::Local(
                LocalChange::PopoutSize(Popout::ExpressionPicker, 640, 740)
            ))]
        ),
        "{actions:?}"
    );
    // A press and a release without a move writes nothing.
    let _ = expressions::update(&mut state, Message::ResizeStart(Edge::Top), &app);
    assert!(expressions::update(&mut state, Message::ResizeEnd, &app).is_empty());

    // The stored size is the next session's.
    let mut app = app;
    let mut machine =
        flaxative_core::persist::LocalSettings::new(uuid::Uuid::nil(), "t".repeat(32))
            .split()
            .0;
    machine
        .chat_local
        .popout_sizes
        .set(Popout::ExpressionPicker, (688, 700));
    std::sync::Arc::make_mut(&mut app.machine).settings = Some(machine);
    let mut state = State::default();
    state.toggle_from_composer(GENERAL, Tab::Emojis, anchor(), &app);
    assert_eq!(state.size, Size::new(688.0, 700.0));
}

/// With the picker open, the composer's other expression buttons switch its tab instead of
/// the click outside closing it; its own tab's button closes it (#414).
#[test]
fn composer_buttons_switch_tabs_while_open() {
    let app = app();
    let mut state = State::default();
    state.toggle_from_composer(GENERAL, Tab::Emojis, anchor(), &app);
    assert!(state.is_open());
    // The shown buttons, side by side left of the emoji button.
    let tabs: Vec<Tab> = state.buttons.iter().map(|(tab, _)| *tab).collect();
    assert_eq!(
        tabs,
        vec![Tab::Gifs, Tab::Media, Tab::Stickers, Tab::Emojis]
    );
    let stickers = state.buttons[2].1;
    assert!(
        (stickers.x - (anchor().x - 36.0)).abs() < f32::EPSILON,
        "{stickers:?}"
    );
    let _ = expressions::update(&mut state, Message::ComposerButton(Tab::Stickers), &app);
    assert!(state.is_open());
    assert_eq!(state.tab, Tab::Stickers);
    assert_eq!(state.open.and_then(|open| open.anchor), Some(stickers));
    let _ = expressions::update(&mut state, Message::ComposerButton(Tab::Stickers), &app);
    assert!(!state.is_open());
}

/// The arrow keys move the selection over the emoji grid and Enter picks it
/// (`usePickerGridKeyboard`, #414); a section header folds its section.
#[test]
fn grid_keys_and_folding() {
    use emoji_grid::Arrow;
    let app = app();
    let mut state = open_emojis(&app);
    let arrow = |state: &mut State, arrow| {
        let _ = expressions::update(
            state,
            Message::Emoji(emoji_grid::Message::Arrow(arrow)),
            &app,
        );
        state.emoji.hovered
    };
    let columns = emoji_grid::columns(emoji_grid::grid_width(state.size.width));
    let model = model(&app, "");
    let first = model
        .sections
        .iter()
        .position(|section| !section.items.is_empty())
        .expect("a section");
    // The first press selects the first cell.
    assert_eq!(arrow(&mut state, Arrow::Down), Some((first, 0)));
    assert_eq!(arrow(&mut state, Arrow::Right), Some((first, 1)));
    assert_eq!(arrow(&mut state, Arrow::Left), Some((first, 0)));
    // Left of the first cell stays there.
    assert_eq!(arrow(&mut state, Arrow::Left), Some((first, 0)));
    assert_eq!(arrow(&mut state, Arrow::Up), Some((first, 0)));
    if model.sections[first].items.len() > columns {
        assert_eq!(arrow(&mut state, Arrow::Down), Some((first, columns)));
    }
    // Enter in the search picks the selection.
    let selected = state.emoji.hovered.expect("a selection");
    let actions = expressions::update(
        &mut state,
        Message::Emoji(emoji_grid::Message::Submit),
        &app,
    );
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::PickEmoji { emoji, .. }]
                if *emoji == model.sections[selected.0].items[selected.1].emoji
        ),
        "{actions:?}"
    );

    // A header click asks the store to fold the section.
    let mut state = open_emojis(&app);
    let actions = expressions::update(
        &mut state,
        Message::Emoji(emoji_grid::Message::ToggleSection(first)),
        &app,
    );
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::ToggleEmojiSection(id)] if *id == model.sections[first].id
        ),
        "{actions:?}"
    );
    // Folded, its cells leave the grid.
    let mut folded = model.clone();
    folded.sections[first].collapsed = true;
    let layout = emoji_grid::layout(&folded, columns);
    assert!(!layout.rows.iter().any(|row| matches!(
        row,
        emoji_grid::GridRow::Cells { section, .. } if *section == first
    )));
    assert!(
        layout
            .rows
            .contains(&emoji_grid::GridRow::Header { section: first })
    );
}

/// The sticker grid takes the arrow keys and Enter as the emoji grid does, and its section
/// headers fold (`StickerPicker.toggleCategory`, #414); a folded section's stickers are not
/// stepped through, and search results never fold.
#[test]
fn sticker_keys_and_folding() {
    use emoji_grid::Arrow;
    use flaxative_core::chat::expressions::sticker_section_id;
    let mut app = app();
    let mut state = State::default();
    state.toggle(GENERAL, Tab::Stickers, None);
    let model = stickers::model(&app, Some(GENERAL), "");
    let first = model.sections.first().expect("a guild with stickers");
    let ids: Vec<Snowflake> = first.stickers.iter().map(|sticker| sticker.id).collect();
    assert!(
        ids.len() >= 2,
        "the fixture's guild has two stickers or more"
    );
    // Nothing used yet: no "Frequently used", the guild's stickers come first.
    assert!(model.frequently_used.is_empty());
    let arrow = |state: &mut State, app: &App, arrow| {
        let _ = expressions::update(
            state,
            Message::Stickers(stickers::Message::Arrow(arrow)),
            app,
        );
        state.stickers.hovered
    };
    assert_eq!(arrow(&mut state, &app, Arrow::Down), Some(ids[0]));
    assert_eq!(arrow(&mut state, &app, Arrow::Right), Some(ids[1]));
    assert_eq!(arrow(&mut state, &app, Arrow::Left), Some(ids[0]));
    assert_eq!(arrow(&mut state, &app, Arrow::Up), Some(ids[0]));
    arrow(&mut state, &app, Arrow::Right);
    let actions = expressions::update(
        &mut state,
        Message::Stickers(stickers::Message::Submit),
        &app,
    );
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::PickSticker { sticker_id, .. }] if *sticker_id == ids[1]
        ),
        "{actions:?}"
    );

    // The header asks the store to fold the guild's section.
    let mut state = State::default();
    state.toggle(GENERAL, Tab::Stickers, None);
    let actions = expressions::update(
        &mut state,
        Message::Stickers(stickers::Message::ToggleSection(0)),
        &app,
    );
    let id = sticker_section_id(first.guild_id);
    assert!(
        matches!(actions.as_slice(), [UserAction::ToggleStickerSection(folded)] if *folded == id),
        "{actions:?}"
    );
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    let model = stickers::model(&app, Some(GENERAL), "");
    assert!(model.sections[0].collapsed);
    // Folded, the keys skip its stickers; Enter picks nothing from it.
    let before = state.stickers.hovered;
    arrow(&mut state, &app, Arrow::Down);
    assert!(
        state
            .stickers
            .hovered
            .is_none_or(|hovered| !ids.contains(&hovered)),
        "{before:?} -> {:?}",
        state.stickers.hovered
    );
    // A search unfolds everything, and its headers fold nothing.
    let searched = stickers::model(&app, Some(GENERAL), &first.stickers[0].name);
    assert!(searched.sections.iter().all(|section| !section.collapsed));
    let _ = expressions::update(
        &mut state,
        Message::Stickers(stickers::Message::Query(first.stickers[0].name.clone())),
        &app,
    );
    let actions = expressions::update(
        &mut state,
        Message::Stickers(stickers::Message::ToggleSection(0)),
        &app,
    );
    assert!(actions.is_empty(), "{actions:?}");
}

// The pick-one mode's owner (Bio editor plan, Task 8; spec §5.5): the custom status modal
// and the bio both pick one emoji outside any channel; the bio keeps the picker open with
// Shift, the custom status modal does not.

/// The first emoji of the open picker that is not locked: (section, item, emoji).
fn first_usable(app: &App, state: &State) -> (usize, usize, flaxative_core::chat::EmojiRef) {
    let model = expressions::emoji_model(app, state);
    model
        .sections
        .iter()
        .enumerate()
        .find_map(|(section, cells)| {
            cells
                .items
                .iter()
                .position(|cell| !cell.locked)
                .map(|item| (section, item, cells.items[item].emoji.clone()))
        })
        .expect("an emoji to pick")
}

fn pick(state: &mut State, app: &App, (section, item): (usize, usize)) -> Vec<UserAction> {
    expressions::update(
        state,
        Message::Emoji(emoji_grid::Message::Pick(section, item)),
        app,
    )
}

#[test]
fn bio_pick_is_taken_with_its_owner() {
    let app = app();
    let mut state = State::default();
    state.open_pick_one(PickOwner::Bio, anchor(), &app);
    assert!(state.is_open());
    assert!(state.pick_one());
    assert_eq!(state.pick_owner(), Some(PickOwner::Bio));
    assert_eq!(state.take_picked(), None, "nothing picked yet");

    let (section, item, emoji) = first_usable(&app, &state);
    let actions = pick(&mut state, &app, (section, item));
    assert!(actions.is_empty(), "nothing goes to the store: {actions:?}");
    assert!(!state.is_open(), "a pick without Shift closes the picker");
    assert_eq!(state.pick_owner(), None);
    assert!(!state.pick_one());
    assert_eq!(state.take_picked(), Some((PickOwner::Bio, emoji)));
    assert_eq!(state.take_picked(), None, "taken once");
}

#[test]
fn bio_pick_with_shift_keeps_the_picker_open() {
    let app = app();
    let mut state = State::default();
    state.open_pick_one(PickOwner::Bio, anchor(), &app);
    let (section, item, emoji) = first_usable(&app, &state);

    let _ = expressions::update(&mut state, Message::Modifiers(Modifiers::SHIFT), &app);
    let actions = pick(&mut state, &app, (section, item));
    assert!(actions.is_empty(), "{actions:?}");
    assert!(state.is_open(), "Shift keeps the bio's picker open");
    assert_eq!(state.pick_owner(), Some(PickOwner::Bio));
    assert_eq!(state.take_picked(), Some((PickOwner::Bio, emoji.clone())));

    // A second pick with Shift is taken as well.
    let _ = pick(&mut state, &app, (section, item));
    assert!(state.is_open());
    assert_eq!(state.take_picked(), Some((PickOwner::Bio, emoji.clone())));

    // Shift let go: the next pick closes it.
    let _ = expressions::update(&mut state, Message::Modifiers(Modifiers::empty()), &app);
    let _ = pick(&mut state, &app, (section, item));
    assert!(!state.is_open());
    assert_eq!(state.take_picked(), Some((PickOwner::Bio, emoji)));
}

#[test]
fn custom_status_pick_closes_even_with_shift() {
    let app = app();
    let mut state = State::default();
    state.open_pick_one(PickOwner::CustomStatus, anchor(), &app);
    assert_eq!(state.pick_owner(), Some(PickOwner::CustomStatus));
    let (section, item, emoji) = first_usable(&app, &state);

    let _ = expressions::update(&mut state, Message::Modifiers(Modifiers::SHIFT), &app);
    let actions = pick(&mut state, &app, (section, item));
    assert!(actions.is_empty(), "{actions:?}");
    assert!(
        !state.is_open(),
        "the custom status modal's pick closes the picker, Shift or not"
    );
    assert_eq!(state.take_picked(), Some((PickOwner::CustomStatus, emoji)));
}

#[test]
fn a_locked_cell_picks_nothing() {
    let app = app();
    for owner in [PickOwner::Bio, PickOwner::CustomStatus] {
        let mut state = State::default();
        state.open_pick_one(owner, anchor(), &app);
        // Outside any channel the guild's two custom emoji need global expressions: they are
        // locked, so the model leaves them out and counts them (`usable(app, emoji, None)`).
        let model = expressions::emoji_model(&app, &state);
        assert_eq!(model.locked_count, 2, "{owner:?}");
        assert!(
            model
                .sections
                .iter()
                .flat_map(|section| &section.items)
                .all(|cell| !cell.locked
                    && !matches!(&cell.emoji, flaxative_core::chat::EmojiRef::Custom { id, .. } if *id == BLOBWAVE)),
            "{owner:?}: no locked cell to pick"
        );
        // A cell that is not there picks nothing and leaves the picker open.
        let sections = model.sections.len();
        let actions = pick(&mut state, &app, (sections, 0));
        assert!(actions.is_empty(), "{owner:?}: {actions:?}");
        let actions = pick(&mut state, &app, (0, usize::MAX));
        assert!(actions.is_empty(), "{owner:?}: {actions:?}");
        assert!(state.is_open(), "{owner:?}");
        assert_eq!(state.take_picked(), None, "{owner:?}");
    }
}

#[test]
fn bio_picker_is_shown_only_on_the_profile_tab() {
    let mut app = app();
    let mut state = State::default();
    state.open_pick_one(PickOwner::Bio, anchor(), &app);

    app.ui.settings = None;
    assert!(
        !expressions::shown(&app, &state),
        "not over the main screen"
    );
    app.ui.settings = Some(SettingsTab::MyProfile);
    assert!(expressions::shown(&app, &state), "on Settings → Profile");
    app.ui.settings = Some(SettingsTab::Appearance);
    assert!(!expressions::shown(&app, &state), "not on another tab");

    // The custom status modal's picker shows wherever the modal is.
    let mut state = State::default();
    state.open_pick_one(PickOwner::CustomStatus, anchor(), &app);
    for tab in [
        None,
        Some(SettingsTab::MyProfile),
        Some(SettingsTab::Appearance),
    ] {
        app.ui.settings = tab;
        assert!(expressions::shown(&app, &state), "{tab:?}");
    }
}

#[test]
fn pick_one_shows_the_emoji_tab_only() {
    let app = app();
    for owner in [PickOwner::Bio, PickOwner::CustomStatus] {
        let mut state = State::default();
        // The tab last shown was another one.
        state.tab = Tab::Stickers;
        state.open_pick_one(owner, anchor(), &app);
        assert_eq!(state.offered(&app), vec![Tab::Emojis], "{owner:?}");
        assert_eq!(state.shown_tab(&app), Tab::Emojis, "{owner:?}");
        assert_eq!(state.selected_button(), None, "{owner:?}");
        // Usability is judged outside any channel.
        let model = expressions::emoji_model(&app, &state);
        assert_eq!(
            model,
            emoji_picker(&app, "", &PickerFilter { channel_id: None }),
            "{owner:?}"
        );
        // The composer's button takes the picker back for the composer.
        state.toggle(GENERAL, Tab::Emojis, Some(anchor()));
        assert_eq!(state.pick_owner(), None, "{owner:?}");
        assert!(state.is_open(), "{owner:?}");
    }
}

#[test]
fn closing_the_status_modal_leaves_a_bio_picker_alone() {
    let app = app();
    let mut local = Local::default();
    local.account.status.custom_status = Some(custom_status::Form::open(&app));
    local
        .expressions
        .open_pick_one(PickOwner::Bio, anchor(), &app);
    let _ = main::update(
        &mut local,
        main::Message::CustomStatus(custom_status::Message::Close),
        &app,
    );
    assert!(
        local.account.status.custom_status.is_none(),
        "the modal closed"
    );
    assert!(local.expressions.is_open(), "the bio's picker stays");
    assert_eq!(local.expressions.pick_owner(), Some(PickOwner::Bio));

    // The modal's own picker closes with it, as before.
    local.account.status.custom_status = Some(custom_status::Form::open(&app));
    local
        .expressions
        .open_pick_one(PickOwner::CustomStatus, anchor(), &app);
    let _ = main::update(
        &mut local,
        main::Message::CustomStatus(custom_status::Message::Close),
        &app,
    );
    assert!(!local.expressions.is_open());
    assert_eq!(local.expressions.pick_owner(), None);
}
