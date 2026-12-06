//! Settings → Accessibility, and what it changes (Settings plan Task 19; spec §3.2 rows
//! 52–55, 58, 60, 62–67; §10): the page's sections in the original's order with its strings,
//! what each control sends, and the views that follow the switches: the span builder, the DM
//! list's previews, the composer's focus ring, the DM call's confirmation, the animated
//! emoji, GIFs and stickers (one selector), the GIF picker, the reduced-motion transitions and
//! the unfocused window. The store is driven through `App::apply` with the fixtures; the
//! system's reduced-motion setting is the test's (`media::set_system_reduced_motion`), never
//! the desktop's.

use std::collections::BTreeSet;

use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::accessibility::StickerAnimation;
use flaxative_core::settings::local::LocalChange;
use flaxative_core::{ApiRequest, App, CoreEvent, Effect, PersistOp};
use flaxative_core::{SettingsTab, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::{self, calls, dms, media};
use flaxative_ui::screens::settings::accessibility::{self as page, AccessibilityPanel};
use flaxative_ui::screens::settings::{self, Message, Outcome, Panel, State};
use flaxative_ui::widgets::message_content::{attachments, embed, sticker};
use flaxative_ui::widgets::rich_text::{self, RenderCtx, SpanModel, TextDisplay};
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::prefs::{DmPreview, SyncedPreferences};
use iced::keyboard::{self, key};
use iced::{Event, Point, mouse};

mod common;
mod headless;
use common::{DM_ADA, DM_HEDY, user};
use headless::Harness;

/// The basic scenario (#general open) with the settings open on Accessibility.
fn app_on_page() -> App {
    // The local settings loaded (the `[accessibility]` table is written at once).
    let mut app = common::app_with_history_in_zone(0, Vec::new());
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Accessibility)),
    );
    app
}

/// Runs a settings message through the screen's state, `update_with` and the store; returns
/// the store's effects.
fn act(app: &mut App, state: &mut State, message: page::Message) -> Vec<Effect> {
    let message = Message::Accessibility(message);
    settings::apply_local(state, &message);
    match settings::update_with(state, message, app) {
        Outcome::Action(action) => app.apply(CoreEvent::User(action)),
        Outcome::Actions(actions) => actions
            .into_iter()
            .flat_map(|action| app.apply(CoreEvent::User(action)))
            .collect(),
        Outcome::None => Vec::new(),
        other => panic!("expected an action, got {other:?}"),
    }
}

/// The account writes among `effects`.
fn writes(effects: &[Effect]) -> Vec<&UserSettingsPatch> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::WriteUserSettings { patch, .. },
                ..
            } => Some(&**patch),
            _ => None,
        })
        .collect()
}

/// The synced preferences the first write among `effects` sends.
fn prefs_sent(effects: &[Effect]) -> SyncedPreferences {
    let patch = writes(effects).into_iter().next().expect("a write");
    SyncedPreferences::decode(
        patch
            .synced_preferences
            .as_ref()
            .expect("a synced member")
            .as_deref()
            .unwrap_or(""),
    )
    .expect("decodes")
}

/// The local settings saved among `effects`.
fn saved(effects: &[Effect]) -> Option<&flaxative_core::MachineSettings> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.as_ref()),
        _ => None,
    })
}

/// The page's panels.
fn panels(app: &App) -> Vec<AccessibilityPanel> {
    settings::model(app)
        .panels
        .into_iter()
        .map(|panel| match panel {
            Panel::Accessibility(panel) => panel,
            other => panic!("only Accessibility sections: {other:?}"),
        })
        .collect()
}

fn screen_texts(app: &App, state: &State) -> Vec<String> {
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view_with(app, state));
    harness.texts(&mut frame)
}

fn position(texts: &[String], wanted: &str) -> usize {
    texts
        .iter()
        .position(|text| text == wanted)
        .unwrap_or_else(|| panic!("{wanted:?} is shown: {texts:?}"))
}

fn motion_panel(app: &App) -> page::MotionModel {
    panels(app)
        .into_iter()
        .find_map(|panel| match panel {
            AccessibilityPanel::Motion(motion) => Some(motion),
            _ => None,
        })
        .expect("the Motion section")
}

/// The spans of `content` as the message list builds them for `app`.
fn spans_of(app: &App, content: &str) -> Vec<SpanModel> {
    let nodes = rich_text::parse_message(content);
    let none = BTreeSet::new();
    let names = |_| String::new();
    let colors = |_| None;
    let ctx = RenderCtx {
        resolve_user: &names,
        resolve_channel: &names,
        resolve_role: &names,
        resolve_role_color: &colors,
        revealed_spoilers: &none,
        utc_offset: time::UtcOffset::UTC,
        now_unix: 0,
        emoji: None,
        animate_emoji: false,
        display: TextDisplay::of(app),
    };
    rich_text::spans(&nodes, &ctx)
}

fn span<'s>(spans: &'s [SpanModel], text: &str) -> &'s SpanModel {
    spans
        .iter()
        .find(|span| span.text == text)
        .unwrap_or_else(|| panic!("a span {text:?}: {spans:?}"))
}

#[test]
fn sections_in_the_originals_order_without_screen_reader() {
    let app = app_on_page();
    let panels = panels(&app);
    // Text-to-speech is built since read aloud Task 15, after Visual as in the original.
    assert_eq!(panels.len(), 5, "{panels:?}");
    assert!(matches!(panels[0], AccessibilityPanel::Visual(_)));
    assert!(matches!(panels[1], AccessibilityPanel::Tts(_)));
    assert!(matches!(panels[2], AccessibilityPanel::Keyboard(_)));
    assert!(matches!(panels[3], AccessibilityPanel::Animation(_)));
    assert!(matches!(panels[4], AccessibilityPanel::Motion(_)));

    let texts = screen_texts(&app, &State::default());
    let order = [
        page::VISUAL,
        page::SATURATION,
        page::ALWAYS_UNDERLINE_LINKS,
        page::DIM_STRIKETHROUGH_TEXT,
        page::DM_MESSAGE_PREVIEWS,
        page::ALL_MESSAGES_DESCRIPTION,
        page::UNREAD_DMS_ONLY_DESCRIPTION,
        page::NONE_DESCRIPTION,
        page::TEXT_TO_SPEECH,
        page::SPEECH_PLAYBACK_SPEED,
        page::NATURAL_VOICE,
        page::NARRATOR_VOICE,
        page::SAMPLE_DESCRIPTION,
        page::KEYBOARD,
        page::SHOW_FOCUS_RING,
        page::CONFIRM_BEFORE_STARTING_CALLS,
        page::ANIMATION,
        page::PLAY_ANIMATED_EMOJIS,
        page::AUTOPLAY_GIFS,
        page::PLAY_GIFS_IN_PICKER,
        page::STICKER_ANIMATIONS,
        page::ALWAYS_ANIMATE_DESCRIPTION,
        page::ANIMATE_ON_INTERACTION_DESCRIPTION,
        page::NEVER_ANIMATE_DESCRIPTION,
        page::MOTION,
        page::SYNC_REDUCED_MOTION,
        page::REDUCE_MOTION,
        page::STAY_INTERACTIVE,
    ];
    let at: Vec<usize> = order.iter().map(|text| position(&texts, text)).collect();
    assert!(at.windows(2).all(|pair| pair[0] < pair[1]), "{texts:?}");
    for absent in [
        "Screen reader",
        "Announce new messages",
        "Escape key exits keyboard mode",
    ] {
        assert!(
            !texts.iter().any(|text| text.contains(absent)),
            "{absent}: {texts:?}"
        );
    }
    assert!(
        !texts.iter().any(|text| text.contains("sub-project")),
        "no placeholder: {texts:?}"
    );
}

#[test]
fn saturation_slider_repaints_on_release_and_resets() {
    let mut app = app_on_page();
    let mut state = State::default();
    let before = flaxative_ui::app::app_theme(&app, None)
        .colors()
        .brand_primary;
    // Dragging sends nothing; the slider shows the dragged value.
    assert!(act(&mut app, &mut state, page::Message::Saturation(40)).is_empty());
    assert_eq!(state.accessibility.saturation_drag, Some(40));
    assert_eq!(
        flaxative_ui::app::app_theme(&app, None)
            .colors()
            .brand_primary,
        before,
        "not repainted yet"
    );
    // Let go: the factor is written and the theme repaints from the store.
    let effects = act(&mut app, &mut state, page::Message::SaturationReleased);
    let prefs = prefs_sent(&effects);
    assert_eq!(prefs.accessibility.saturation_factor, Some(0.4));
    let after = flaxative_ui::app::app_theme(&app, None)
        .colors()
        .brand_primary;
    assert_ne!(after, before, "repainted at 40 %");
    assert_eq!(state.accessibility.saturation_drag, None);
    match &panels(&app)[0] {
        AccessibilityPanel::Visual(visual) => assert_eq!(visual.saturation, 40),
        other => panic!("{other:?}"),
    }
    // The reset is shown away from 100 % and writes 1.
    let texts = screen_texts(&app, &state);
    assert!(texts.iter().any(|text| text == "100%"), "{texts:?}");
    let effects = act(&mut app, &mut state, page::Message::SaturationReset);
    assert!(
        effects
            .iter()
            .all(|effect| !matches!(effect, Effect::Api { .. }))
            || !writes(&effects).is_empty()
    );
    assert_eq!(
        flaxative_core::selectors::settings_pages::accessibility(&app).saturation_factor,
        1.0
    );
    assert_eq!(
        flaxative_ui::app::app_theme(&app, None)
            .colors()
            .brand_primary,
        before
    );
    // A release at the stored value sends nothing.
    let _ = act(&mut app, &mut state, page::Message::Saturation(100));
    assert!(act(&mut app, &mut state, page::Message::SaturationReleased).is_empty());
}

#[test]
fn underline_and_dim_reach_the_span_builder() {
    let mut app = app_on_page();
    let mut state = State::default();
    let content = "~~gone~~ and https://example.com/docs";
    // The defaults: struck text dimmed (the message text at 55 %), links not underlined.
    let spans = spans_of(&app, content);
    let struck = span(&spans, "gone");
    assert!(struck.strike);
    let chat = flaxative_ui::theme::view_theme().colors().text_chat;
    assert_eq!(
        struck.color,
        Some(chat.scale_alpha(rich_text::STRIKETHROUGH_DIM))
    );
    let link = span(&spans, "https://example.com/docs");
    assert!(!link.underline);
    // "Dim strikethrough text" off: the text's own colour; "Always underline links" on.
    let effects = act(&mut app, &mut state, page::Message::DimStrikethrough(false));
    assert_eq!(
        prefs_sent(&effects).accessibility.dim_strikethrough_text,
        Some(false)
    );
    let _ = act(&mut app, &mut state, page::Message::UnderlineLinks(true));
    let spans = spans_of(&app, content);
    assert_eq!(span(&spans, "gone").color, None);
    assert!(span(&spans, "gone").strike);
    assert!(span(&spans, "https://example.com/docs").underline);
    // A link inside struck text keeps the link's colour.
    let spans = spans_of(&app, "~~see https://example.com~~");
    let inner = span(&spans, "https://example.com");
    assert!(inner.strike && inner.underline);
    assert_eq!(
        inner.color,
        Some(flaxative_ui::theme::view_theme().colors().text_link)
    );
}

#[test]
fn dm_preview_modes() {
    let mut app = common::dm_previews_app();
    let rows = dms::rows(&app);
    let row = |id| {
        rows.iter()
            .find(|row| row.channel_id == id)
            .cloned()
            .expect("the DM's row")
    };
    let (ada, hedy) = (row(DM_ADA), row(DM_HEDY));
    assert!(!ada.unread && hedy.unread, "{ada:?} {hedy:?}");
    // The default: no previews (the original's desktop default).
    assert_eq!(dms::preview(&app, &ada), None);
    assert_eq!(dms::preview(&app, &hedy), None);

    // "All messages": the user's own line as "You: "; hedy's by name. The text is the
    // message's Markdown, drawn on one line (#1229).
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Accessibility)),
    );
    let mut state = State::default();
    let effects = act(
        &mut app,
        &mut state,
        page::Message::DmPreview(DmPreview::All),
    );
    assert!(!writes(&effects).is_empty());
    let mine = dms::preview(&app, &ada).expect("a preview");
    assert_eq!(mine.prefix, "You: ");
    assert_eq!(
        mine.text,
        "See you at the meetup.\nI'll bring the stickers."
    );
    assert!(mine.markdown);
    // Its line breaks are spaces (`TextRenderer.tsx:12-14`).
    assert_eq!(
        dms::preview_content(&app, &mine.text),
        vec![fluxer_markdown_parser::Node::Text {
            content: "See you at the meetup. I'll bring the stickers.".to_owned()
        }]
    );
    let theirs = dms::preview(&app, &hedy).expect("a preview");
    assert_eq!(theirs.prefix, "Hedy: ");
    assert_eq!(theirs.text, "Did the **new build** land?");
    // Inline Markdown, as the original's `SafeMarkdown` draws it.
    assert!(
        dms::preview_content(&app, &theirs.text)
            .iter()
            .any(|node| matches!(node, fluxer_markdown_parser::Node::Strong { .. })),
        "{:?}",
        dms::preview_content(&app, &theirs.text)
    );
    // The group shows none.
    let group = row(common::GROUP_DM);
    assert_eq!(dms::preview(&app, &group), None);

    // "Unread DMs only": hedy's only.
    let _ = act(
        &mut app,
        &mut state,
        page::Message::DmPreview(DmPreview::UnreadOnly),
    );
    assert_eq!(dms::preview(&app, &ada), None);
    assert!(dms::preview(&app, &hedy).is_some());
    // "None".
    let _ = act(
        &mut app,
        &mut state,
        page::Message::DmPreview(DmPreview::Never),
    );
    assert_eq!(dms::preview(&app, &hedy), None);

    // Drawn under the name in place of the custom status, in the sidebar's list.
    let _ = act(
        &mut app,
        &mut state,
        page::Message::DmPreview(DmPreview::All),
    );
    user(&mut app, UserAction::CloseSettings);
    let local = Local::default();
    let model = main::model(&app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let placed = harness.placed(&mut frame);
    let prefix = placed
        .iter()
        .find(|(text, _)| text == "Hedy: ")
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("hedy's preview: {placed:?}"));
    // The message's text is drawn as Markdown (rich text), never as its plain source.
    assert!(
        !placed
            .iter()
            .any(|(text, _)| text.contains("new build") || text.contains("**")),
        "{placed:?}"
    );
    // A click on the text (a link or a spoiler too) opens the DM.
    let on_text = iced::Point::new(prefix.x + prefix.width + 12.0, prefix.center_y());
    let clicked = harness.click(&mut frame, on_text, mouse::Button::Left);
    assert!(
        clicked
            .iter()
            .any(|message| matches!(message, main::Message::SelectChannel(id) if *id == DM_HEDY)),
        "{clicked:?}"
    );
}

#[test]
fn focus_ring_switch() {
    let mut app = app_on_page();
    let mut state = State::default();
    // On by default; the composer follows the switch.
    let options = main::composer::options(&app, common::GENERAL);
    assert!(main::composer::model(&app, common::GENERAL, &options).focus_ring);
    let effects = act(&mut app, &mut state, page::Message::FocusRing(false));
    assert_eq!(
        prefs_sent(&effects).accessibility.show_textarea_focus_ring,
        Some(false)
    );
    assert!(!main::composer::model(&app, common::GENERAL, &options).focus_ring);

    // The ring: drawn around a focused field once Tab is pressed, gone after a click, never
    // with the switch off.
    let ring_at = |enabled: bool, tab: bool| -> bool {
        let mut harness = Harness::new();
        let field =
            iced::widget::text_input::<(), flaxative_ui::theme::Theme, iced::Renderer>("", "")
                .id("ring-field")
                .on_input(|_| ())
                .width(200);
        let element = iced::widget::container(flaxative_ui::widgets::focus_ring::focus_ring(
            field, enabled, 8.0,
        ))
        .padding(20);
        let mut frame = harness.frame(element);
        let _ = harness.click(&mut frame, Point::new(60.0, 30.0), mouse::Button::Left);
        if tab {
            let _ = harness.event(
                &mut frame,
                Point::new(60.0, 30.0),
                &Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(key::Named::Tab),
                    modified_key: keyboard::Key::Named(key::Named::Tab),
                    physical_key: key::Physical::Code(key::Code::Tab),
                    location: keyboard::Location::Standard,
                    modifiers: keyboard::Modifiers::empty(),
                    text: None,
                    repeat: false,
                }),
            );
        }
        let pixels = harness.draw(&frame, Point::new(0.0, 0.0), "focus_ring");
        // The ring's middle, 1 px outside the field's left edge, half-way down.
        let [r, g, b, _] = headless::pixel(&pixels, 19, 30);
        let ring = flaxative_ui::theme::palette::FOCUS_PRIMARY;
        let close = |channel: u8, wanted: f32| (f32::from(channel) / 255.0 - wanted).abs() < 0.05;
        close(r, ring.r) && close(g, ring.g) && close(b, ring.b)
    };
    assert!(ring_at(true, true), "focused, keyboard in use: the ring");
    assert!(
        !ring_at(true, false),
        "a click is not the keyboard: no ring"
    );
    assert!(!ring_at(false, true), "the switch is off: no ring");
}

#[test]
fn confirm_before_calls_asks_once_per_call() {
    let app = common::textchat_app(None);
    let mut local = Local::default();
    // On by default: the call button asks first.
    let actions = main::update(
        &mut local,
        main::Message::Calls(calls::Message::Start(DM_ADA)),
        &app,
    );
    assert!(actions.is_empty(), "{actions:?}");
    assert_eq!(local.account.call_confirm, Some(DM_ADA));
    assert!(main::open_modals(&local, &app).contains(&main::Modal::CallConfirm));
    let confirm = calls::start_confirm(local.account.call_confirm).expect("the confirmation");
    assert_eq!(confirm.title, "Start voice call");
    assert_eq!(confirm.body, "Start a voice call?");
    assert_eq!(confirm.primary, "Start voice call");
    assert!(confirm.shift_tip);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &main::model(&app),
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let texts = harness.texts(&mut frame);
    assert!(
        texts.iter().any(|text| text == "Start a voice call?"),
        "{texts:?}"
    );
    drop(frame);
    // Its "Start voice call" starts the call, once, without asking again.
    let actions = main::update(
        &mut local,
        main::Message::Calls(calls::Message::ConfirmStart(DM_ADA)),
        &app,
    );
    assert_eq!(
        format!("{actions:?}"),
        format!("{:?}", [UserAction::StartCall(DM_ADA)])
    );
    assert_eq!(local.account.call_confirm, None);
    // Cancel starts nothing.
    let _ = main::update(
        &mut local,
        main::Message::Calls(calls::Message::Start(DM_ADA)),
        &app,
    );
    let actions = main::update(
        &mut local,
        main::Message::Calls(calls::Message::CancelStart),
        &app,
    );
    assert!(actions.is_empty());
    assert_eq!(local.account.call_confirm, None);
    // Shift skips it.
    local.account.messages.actions.shift = true;
    let actions = main::update(
        &mut local,
        main::Message::Calls(calls::Message::Start(DM_ADA)),
        &app,
    );
    assert_eq!(
        format!("{actions:?}"),
        format!("{:?}", [UserAction::StartCall(DM_ADA)])
    );
    local.account.messages.actions.shift = false;
    // The switch off: the call starts at once.
    let mut app = app;
    user(
        &mut app,
        UserAction::Settings(SettingsAction::WritePrefs(vec![
            flaxative_core::settings::queue::PrefsChange::ConfirmBeforeStartingCalls(false),
        ])),
    );
    let actions = main::update(
        &mut local,
        main::Message::Calls(calls::Message::Start(DM_ADA)),
        &app,
    );
    assert_eq!(
        format!("{actions:?}"),
        format!("{:?}", [UserAction::StartCall(DM_ADA)])
    );
    assert_eq!(local.account.call_confirm, None);
}

/// Every animated path's answer for `app`: emoji, GIF attachments, embeds' GIFs, stickers.
fn paths(app: &App) -> [bool; 4] {
    [
        media::animate_emoji(app),
        attachments::gifs_play(app, false),
        embed::autoplay(app),
        sticker::animates(app, false),
    ]
}

#[test]
fn animation_switches_are_the_only_source() {
    let mut app = app_on_page();
    let mut state = State::default();
    assert_eq!(paths(&app), [true; 4], "the defaults play");
    // The account's switches, as shown before the server answers: every path follows.
    let _ = act(&mut app, &mut state, page::Message::AnimateEmoji(false));
    let _ = act(&mut app, &mut state, page::Message::GifAutoPlay(false));
    let _ = act(
        &mut app,
        &mut state,
        page::Message::Stickers(StickerAnimation::Never),
    );
    assert_eq!(paths(&app), [false; 4]);
    assert!(sticker::animates(&app, false) == sticker::animates(&app, true));
    assert!(
        attachments::gifs_play(&app, true),
        "a hovered GIF still plays"
    );
    let _ = act(
        &mut app,
        &mut state,
        page::Message::Stickers(StickerAnimation::OnInteraction),
    );
    assert!(!sticker::animates(&app, false) && sticker::animates(&app, true));
    let _ = act(&mut app, &mut state, page::Message::AnimateEmoji(true));
    let _ = act(&mut app, &mut state, page::Message::GifAutoPlay(true));
    let _ = act(
        &mut app,
        &mut state,
        page::Message::Stickers(StickerAnimation::Always),
    );
    assert_eq!(paths(&app), [true; 4]);

    // Reduced motion (the system's, as the shell read it): all stop, stickers on
    // interaction only.
    media::set_system_reduced_motion(Some(true));
    assert_eq!(paths(&app), [false; 4]);
    assert!(sticker::animates(&app, true));
    // Turned on under reduced motion, each keeps playing (the machine's keep switch).
    let effects = act(&mut app, &mut state, page::Message::AnimateEmoji(true));
    assert!(
        saved(&effects)
            .expect("saved")
            .accessibility
            .keep_animated_emoji
    );
    let _ = act(&mut app, &mut state, page::Message::GifAutoPlay(true));
    let _ = act(
        &mut app,
        &mut state,
        page::Message::Stickers(StickerAnimation::Always),
    );
    assert_eq!(paths(&app), [true; 4]);
    let animation = page::animation_model(&app);
    assert_eq!(
        animation.emoji_description,
        Some(page::PLAYING_DESPITE_REDUCED_MOTION)
    );
    assert!(animation.reduced_motion);

    // The GIF picker: its own switch, whatever reduced motion says; a hovered tile plays.
    assert!(main::expressions::gifs::tile_plays(&app, false));
    let _ = act(&mut app, &mut state, page::Message::GifPicker(false));
    assert!(!main::expressions::gifs::tile_plays(&app, false));
    assert!(main::expressions::gifs::tile_plays(&app, true));
    media::set_system_reduced_motion(None);
}

#[test]
fn reduce_motion_disabled_while_syncing() {
    let mut app = app_on_page();
    let mut state = State::default();
    // The system answers "no": syncing, the manual switch disabled and showing the system's.
    media::set_system_reduced_motion(Some(false));
    let motion = motion_panel(&app);
    assert!(motion.sync && motion.sync_available && !motion.reduce_motion);
    assert!(act(&mut app, &mut state, page::Message::ReduceMotion(true)).is_empty());
    assert!(!media::reduced_motion(&app));
    // The system says "yes": shown on, still disabled.
    media::set_system_reduced_motion(Some(true));
    assert!(motion_panel(&app).reduce_motion);
    assert!(media::reduced_motion(&app));
    // Sync off: the manual switch decides.
    let effects = act(
        &mut app,
        &mut state,
        page::Message::SyncReducedMotion(false),
    );
    assert!(
        !saved(&effects)
            .expect("saved")
            .accessibility
            .sync_reduced_motion
    );
    assert!(!media::reduced_motion(&app));
    let effects = act(&mut app, &mut state, page::Message::ReduceMotion(true));
    assert!(saved(&effects).expect("saved").accessibility.reduced_motion);
    assert!(media::reduced_motion(&app));
    let texts = screen_texts(&app, &state);
    assert!(
        texts.iter().any(|text| text
            == &format!(
                "{} {}",
                page::REDUCE_MOTION_MANUAL,
                page::CONTENT_ANIMATIONS_HINT
            )),
        "{texts:?}"
    );

    // No system answer (this client today, with no reader injected): the sync switch is off
    // and disabled with its sentence, and does nothing.
    media::set_system_reduced_motion(None);
    let mut app = app_on_page();
    let motion = motion_panel(&app);
    assert!(!motion.sync && !motion.sync_available);
    let texts = screen_texts(&app, &state);
    assert!(
        texts.iter().any(|text| text == page::SYNC_UNAVAILABLE),
        "{texts:?}"
    );
    assert!(
        !texts
            .iter()
            .any(|text| text == page::SYNC_REDUCED_MOTION_DESCRIPTION)
    );
    assert!(
        act(
            &mut app,
            &mut state,
            page::Message::SyncReducedMotion(false)
        )
        .is_empty()
    );
    // "Reduce motion" is the control then.
    let effects = act(&mut app, &mut state, page::Message::ReduceMotion(true));
    assert!(saved(&effects).is_some());
    assert!(media::reduced_motion(&app));
    // The reader's value is what the shell hands the views.
    let (tx, rx) = tokio::sync::watch::channel(Some(true));
    assert_eq!(
        flaxative_ui::app::read_reduced_motion(Some(&rx)),
        Some(true)
    );
    assert_eq!(flaxative_ui::app::read_reduced_motion(None), None);
    // A source the desktop gave nothing (no portal, no key) is no answer either.
    tx.send(None).expect("the source listens");
    assert_eq!(flaxative_ui::app::read_reduced_motion(Some(&rx)), None);
}

#[test]
fn reduced_motion_stops_the_listed_transitions() {
    let mut app = app_on_page();
    // The update button spins, a speaking avatar plays, an autoplaying GIF plays.
    assert!(!media::reduced_motion(&app));
    assert!(media::speaking_animates(&app, true));
    assert!(media::gif_auto_play(&app));
    user(
        &mut app,
        UserAction::Settings(SettingsAction::Local(LocalChange::SyncReducedMotion(false))),
    );
    user(
        &mut app,
        UserAction::Settings(SettingsAction::Local(LocalChange::ReducedMotion(true))),
    );
    // Reduced: the button stands still (`update_button::Spin { reduced_motion }`), the
    // speaking avatar shows its still picture, the GIF waits for the pointer.
    assert!(media::reduced_motion(&app));
    assert!(!media::speaking_animates(&app, true));
    assert!(!media::gif_auto_play(&app));
    // Turned back on, all move again.
    user(
        &mut app,
        UserAction::Settings(SettingsAction::Local(LocalChange::ReducedMotion(false))),
    );
    assert!(media::speaking_animates(&app, true) && media::gif_auto_play(&app));
}

#[test]
fn gifs_keep_playing_unfocused_only_with_the_switch() {
    let mut app = app_on_page();
    let mut state = State::default();
    assert!(media::gif_auto_play(&app) && media::animate_emoji(&app));
    user(&mut app, UserAction::WindowFocus(false));
    assert!(!media::gif_auto_play(&app), "behind another window: still");
    assert!(!media::animate_emoji(&app));
    assert!(!attachments::gifs_play(&app, false));
    let effects = act(&mut app, &mut state, page::Message::StayInteractive(true));
    assert_eq!(
        prefs_sent(&effects)
            .accessibility
            .stay_interactive_when_unfocused,
        Some(true)
    );
    assert!(media::gif_auto_play(&app), "the switch keeps them playing");
    assert!(media::animate_emoji(&app));
    assert!(media::playback_allowed_unfocused(&app));
    user(&mut app, UserAction::WindowFocus(true));
    assert!(media::gif_auto_play(&app));
}

#[test]
fn the_three_keep_switches_are_written_only_under_reduced_motion() {
    let app = app_on_page();
    let mut state = page::State::default();
    let told = |state: &mut page::State, message| -> Vec<String> {
        page::update(state, message, &app)
            .iter()
            .map(|action| format!("{action:?}"))
            .collect()
    };
    let write = |patch: UserSettingsPatch| {
        format!(
            "{:?}",
            UserAction::Settings(SettingsAction::Write(Box::new(patch)))
        )
    };
    let keep =
        |change: LocalChange| format!("{:?}", UserAction::Settings(SettingsAction::Local(change)));
    // Without reduced motion: the account's member alone.
    assert_eq!(
        told(&mut state, page::Message::AnimateEmoji(false)),
        [write(UserSettingsPatch {
            animate_emoji: Some(false),
            ..UserSettingsPatch::default()
        })]
    );
    media::set_system_reduced_motion(Some(true));
    // On under reduced motion: the member and its keep.
    assert_eq!(
        told(&mut state, page::Message::GifAutoPlay(true)),
        [
            write(UserSettingsPatch {
                gif_auto_play: Some(true),
                ..UserSettingsPatch::default()
            }),
            keep(LocalChange::KeepGifAutoPlay(true)),
        ]
    );
    // Off under reduced motion: only the keep goes.
    assert_eq!(
        told(&mut state, page::Message::AnimateEmoji(false)),
        [keep(LocalChange::KeepAnimatedEmoji(false))]
    );
    // Stickers: always written, the keep follows "Always animate".
    assert_eq!(
        told(&mut state, page::Message::Stickers(StickerAnimation::Never)),
        [
            write(UserSettingsPatch {
                animate_stickers: Some(2),
                ..UserSettingsPatch::default()
            }),
            keep(LocalChange::KeepStickerAnimation(false)),
        ]
    );
    media::set_system_reduced_motion(None);
}
