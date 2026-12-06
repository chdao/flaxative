//! "Import Discord template" in the add-a-community modal (#1533): the landing tile, the link
//! view and what it says it sends, the paste fallback (the clipboard, never a text field), the
//! preview (its scrolled box, the channel rows, the role dots, what is left out, a hostile
//! template bounded), the progress while creating, and the outcomes.
//!
//! The pictures are the `add_guild_template_*` screenshot tests.

mod common;
mod headless;

use common::dailyuse_app;
use flaxative_core::invites::{AddGuildBody, add_guild as add_guild_model};
use flaxative_core::{
    AddGuildAction, AddGuildStep, ApiResult, App, CoreError, CoreEvent, Effect, EffectId,
    UserAction,
};
use flaxative_ui::Local;
use flaxative_ui::screens::main::modals::add_guild;
use flaxative_ui::screens::main::{self, Message};
use fluxer_proto::models::{TemplateCode, TemplateDocument, TemplateFetchError};
use headless::Harness;
use iced::{Point, Rectangle, mouse};

const STUDY_GROUP: &str = include_str!("../../../fixtures/templates/study_group.json");

/// `UserAction` has no `PartialEq`: compares what `Debug` prints.
macro_rules! assert_actions {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

fn tell(local: &mut Local, app: &mut App, message: Message) -> Vec<UserAction> {
    let actions = main::update(local, message, app);
    for action in &actions {
        app.apply(CoreEvent::User(action.clone()));
    }
    actions
}

fn add(message: add_guild::Message) -> Message {
    Message::AddGuild(message)
}

fn act(app: &mut App, action: AddGuildAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::AddGuild(action)))
}

/// Every text drawn, with where.
fn placed(app: &App, local: &Local) -> Vec<(String, Rectangle)> {
    let model = main::model(app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.placed(&mut frame)
}

fn texts(app: &App, local: &Local) -> Vec<String> {
    placed(app, local)
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

/// A click on the middle of the text `label`: what the screen publishes.
fn click_text(app: &App, local: &Local, label: &str) -> Vec<Message> {
    let model = main::model(app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    let bounds = harness
        .placed(&mut frame)
        .into_iter()
        .rev()
        .find(|(text, _)| text == label)
        .unwrap_or_else(|| panic!("{label:?} is drawn"))
        .1;
    harness.click(&mut frame, bounds.center(), mouse::Button::Left)
}

fn containers(app: &App, local: &Local, id: &'static str) -> Vec<Rectangle> {
    let model = main::model(app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.containers(&mut frame, id)
}

fn fetched(app: &mut App, code: &str, outcome: Result<TemplateDocument, TemplateFetchError>) {
    app.apply(CoreEvent::Api(ApiResult::TemplateFetched {
        code: TemplateCode::new(code).expect("code"),
        outcome: outcome.map(Box::new),
    }));
}

fn document(text: &str) -> TemplateDocument {
    TemplateDocument::parse(text.as_bytes()).expect("a document")
}

/// The modal on the preview of `text`.
fn previewing(text: &str) -> (App, Local) {
    let mut app = dailyuse_app();
    let local = Local::default();
    act(&mut app, AddGuildAction::Open(AddGuildStep::Import));
    act(
        &mut app,
        AddGuildAction::SetTemplateLink("flaxdemo".to_owned()),
    );
    act(&mut app, AddGuildAction::FetchTemplate);
    fetched(&mut app, "flaxdemo", Ok(document(text)));
    (app, local)
}

#[test]
fn the_landing_tile_opens_the_link_view() {
    let mut app = dailyuse_app();
    let mut local = Local::default();
    let _ = tell(&mut local, &mut app, add(add_guild::Message::Open));
    let published = click_text(&app, &local, "Import Discord template");
    assert!(
        published.contains(&add(add_guild::Message::Show(AddGuildStep::Import))),
        "{published:?}"
    );
    let told = tell(
        &mut local,
        &mut app,
        add(add_guild::Message::Show(AddGuildStep::Import)),
    );
    assert_actions!(
        told,
        [UserAction::AddGuild(AddGuildAction::Open(
            AddGuildStep::Import
        ))]
    );
    let drawn = texts(&app, &local);
    for expected in [
        "Import a template",
        "Paste a Discord template link to import its structure into a new community.",
        "Template link",
        "Next asks Discord for this template's public outline once. Discord sees your IP \
         address, as any website does. No account data is sent. You'll see what will be \
         created before anything is.",
        "Back",
        "Next",
    ] {
        assert!(
            drawn.iter().any(|t| t == expected),
            "{expected:?} in {drawn:?}"
        );
    }
    // "Next" does nothing without a link.
    assert!(click_text(&app, &local, "Next").is_empty());
    let told = tell(
        &mut local,
        &mut app,
        add(add_guild::Message::TemplateLink(
            "https://discord.new/flaxdemo".to_owned(),
        )),
    );
    assert_actions!(
        told,
        [UserAction::AddGuild(AddGuildAction::SetTemplateLink(
            "https://discord.new/flaxdemo".to_owned()
        ))]
    );
    let published = click_text(&app, &local, "Next");
    assert_eq!(published, [add(add_guild::Message::FetchTemplate)]);
    let told = tell(&mut local, &mut app, add(add_guild::Message::FetchTemplate));
    assert_actions!(told, [UserAction::AddGuild(AddGuildAction::FetchTemplate)]);
    // While the lookup is out, "Next" does nothing.
    assert!(click_text(&app, &local, "Next").is_empty());
}

#[test]
fn a_refused_link_says_why_under_the_field() {
    let mut app = dailyuse_app();
    let local = Local::default();
    act(&mut app, AddGuildAction::Open(AddGuildStep::Import));
    act(
        &mut app,
        AddGuildAction::SetTemplateLink("https://evil.example/x".to_owned()),
    );
    let effects = act(&mut app, AddGuildAction::FetchTemplate);
    assert!(!effects.iter().any(|e| matches!(e, Effect::Api { .. })));
    let drawn = placed(&app, &local);
    let field = drawn
        .iter()
        .find(|(t, _)| t == "Template link")
        .expect("label")
        .1;
    let error = drawn
        .iter()
        .find(|(t, _)| t == "Enter a valid Discord template URL or code.")
        .expect("the refusal is drawn")
        .1;
    assert!(error.y > field.y, "under the field");
}

#[test]
fn the_paste_fallback_reads_the_clipboard_whole() {
    let mut app = dailyuse_app();
    let mut local = Local::default();
    act(&mut app, AddGuildAction::Open(AddGuildStep::Import));
    act(
        &mut app,
        AddGuildAction::SetTemplateLink("flaxdemo".to_owned()),
    );
    act(&mut app, AddGuildAction::FetchTemplate);
    fetched(&mut app, "flaxdemo", Err(TemplateFetchError::Network));
    let drawn = texts(&app, &local);
    for expected in [
        "Couldn't load the template automatically. Open the link below in your browser, then \
         copy the entire JSON response and paste it into the box.",
        "Open template document",
        "Template JSON",
        "Paste from clipboard",
    ] {
        assert!(
            drawn.iter().any(|t| t == expected),
            "{expected:?} in {drawn:?}"
        );
    }
    assert_eq!(
        click_text(&app, &local, "Open template document"),
        [add(add_guild::Message::OpenTemplateDocument)]
    );
    assert_eq!(
        click_text(&app, &local, "Paste from clipboard"),
        [add(add_guild::Message::PasteDocument)]
    );
    assert!(!local.account.add_guild.take_paste_request());
    assert!(tell(&mut local, &mut app, add(add_guild::Message::PasteDocument)).is_empty());
    assert!(
        local.account.add_guild.take_paste_request(),
        "the clipboard is read"
    );
    assert!(!local.account.add_guild.take_paste_request(), "once");
    // An empty clipboard sends nothing; a document goes to the store and is read at once.
    assert!(
        tell(
            &mut local,
            &mut app,
            add(add_guild::Message::DocumentPasted(None))
        )
        .is_empty()
    );
    let told = tell(
        &mut local,
        &mut app,
        add(add_guild::Message::DocumentPasted(Some(
            STUDY_GROUP.to_owned(),
        ))),
    );
    assert_actions!(
        told,
        [
            UserAction::AddGuild(AddGuildAction::SetTemplateDocument(STUDY_GROUP.to_owned())),
            UserAction::AddGuild(AddGuildAction::ReadTemplateDocument),
        ]
    );
    assert!(matches!(
        add_guild_model(&app).modal.map(|m| m.body),
        Some(AddGuildBody::ImportPreview(_))
    ));
    // The document itself is never drawn.
    assert!(
        !texts(&app, &local)
            .iter()
            .any(|t| t.contains("serialized_source_guild"))
    );
}

#[test]
fn the_preview_lists_channels_roles_and_what_is_left_out() {
    let (mut app, mut local) = previewing(STUDY_GROUP);
    let drawn = placed(&app, &local);
    let find = |label: &str| {
        drawn
            .iter()
            .find(|(t, _)| t == label)
            .unwrap_or_else(|| {
                panic!(
                    "{label:?} in {:?}",
                    drawn.iter().map(|d| &d.0).collect::<Vec<_>>()
                )
            })
            .1
    };
    for label in [
        "TEMPLATE",
        "Study Group",
        "5 text channels, 1 forum channel, 2 voice channels, 3 categories, 3 roles",
        "CHANNELS",
        "INFORMATION",
        "welcome",
        "homework-help",
        "Lecture hall",
        "ROLES",
        "Moderator",
        "Tutor",
        "Member",
        "LEFT OUT",
        "Community name",
        "Upload icon",
        "Create community",
    ] {
        let _ = find(label);
    }
    // Nested channels are drawn further in than their category; the roles highest first.
    assert!(find("welcome").x > find("INFORMATION").x);
    assert!(find("off-topic").x < find("welcome").x);
    assert!(find("Moderator").y < find("Tutor").y);
    assert!(find("Tutor").y < find("Member").y);
    // A dot per role.
    assert_eq!(containers(&app, &local, add_guild::ROLE_DOT).len(), 3);
    // The list scrolls inside a box of fixed height; the card fits the window.
    let boxes = containers(&app, &local, add_guild::PREVIEW_BOX);
    assert_eq!(boxes.len(), 1);
    assert!(
        (boxes[0].height - add_guild::PREVIEW_HEIGHT - 2.0).abs() <= 2.0,
        "{boxes:?}"
    );
    let window = Harness::new().size();
    let last = find("Create community");
    assert!(
        last.y + last.height <= window.height,
        "the footer is on screen"
    );

    // The name is the form's; "Create community" creates.
    let told = tell(
        &mut local,
        &mut app,
        add(add_guild::Message::Name("Study club".to_owned())),
    );
    assert_actions!(
        told,
        [UserAction::AddGuild(AddGuildAction::SetName(
            "Study club".to_owned()
        ))]
    );
    assert_eq!(
        click_text(&app, &local, "Create community"),
        [add(add_guild::Message::Create)]
    );
}

#[test]
fn creating_shows_progress_and_holds_the_buttons() {
    let (mut app, local) = previewing(STUDY_GROUP);
    act(&mut app, AddGuildAction::Create);
    let drawn = texts(&app, &local);
    assert!(
        drawn
            .iter()
            .any(|t| t == "Creating the community and everything in it…"),
        "{drawn:?}"
    );
    assert!(click_text(&app, &local, "Create community").is_empty());
    assert!(click_text(&app, &local, "Back").is_empty());
}

fn create_id(app: &mut App) -> EffectId {
    let effects = act(app, AddGuildAction::Create);
    effects
        .iter()
        .find_map(|e| match e {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the request")
}

#[test]
fn the_outcomes_are_drawn_with_what_to_do() {
    let (mut app, local) = previewing(STUDY_GROUP);
    let id = create_id(&mut app);
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("timed out".to_owned()),
    });
    let drawn = texts(&app, &local);
    assert!(
        drawn
            .iter()
            .any(|t| t.starts_with("The server didn't answer")),
        "{drawn:?}"
    );
    assert!(click_text(&app, &local, "Create community").is_empty());
    assert_eq!(
        click_text(&app, &local, "Back"),
        [add(add_guild::Message::Back)]
    );
}

#[test]
fn a_hostile_template_is_drawn_bounded() {
    let long = "W".repeat(400);
    let channels: Vec<serde_json::Value> = (0..900)
        .map(|id| serde_json::json!({"id": id, "type": id % 5, "name": long, "parent_id": (id + 1) % 900}))
        .collect();
    let roles: Vec<serde_json::Value> = (0..300)
        .map(|id| serde_json::json!({"id": id, "name": long, "color": id * 1000}))
        .collect();
    let template = serde_json::json!({"name": long, "serialized_source_guild": {"name": long, "roles": roles, "channels": channels}});
    let (app, local) = previewing(&template.to_string());
    let drawn = placed(&app, &local);
    let window = Harness::new().size();
    let names = drawn.iter().filter(|(text, _)| text.starts_with("WWW"));
    let mut rows = 0;
    for (index, (text, bounds)) in names.enumerate() {
        assert!(text.chars().count() <= 100, "cut to 100: {}", text.len());
        // The template's name (first) wraps; every row of the lists stays on its line.
        if index > 0 {
            assert!(
                bounds.height <= 20.0,
                "a long name stays on its line: {bounds:?}"
            );
            rows += 1;
        }
    }
    assert!(rows > 0);
    // At most LIST_ROWS_MAX rows of each list, the rest counted.
    assert!(
        drawn
            .iter()
            .any(|(t, _)| t.starts_with("and ") && t.ends_with(" more"))
    );
    assert!(containers(&app, &local, add_guild::ROLE_DOT).len() <= add_guild::LIST_ROWS_MAX);
    let footer = drawn
        .iter()
        .rfind(|(t, _)| t == "Create community")
        .expect("footer")
        .1;
    assert!(footer.y + footer.height <= window.height);
    let _ = Point::ORIGIN;
}

#[test]
fn powerful_permissions_for_everyone_are_warned_about_above_the_list() {
    let danger = fluxer_devserver::dangerous_template().to_string();
    let (mut app, mut local) = previewing(&danger);
    let drawn = placed(&app, &local);
    let find = |label: &str| {
        drawn
            .iter()
            .find(|(t, _)| t == label)
            .unwrap_or_else(|| {
                panic!(
                    "{label:?} in {:?}",
                    drawn.iter().map(|d| &d.0).collect::<Vec<_>>()
                )
            })
            .1
    };
    let warning = find("Everyone who joins will have: Administrator, Manage roles, Ban members");
    let _ = find("Remove these from @everyone");
    let _ = find("Roles with Administrator: Moderator");
    let boxes = containers(&app, &local, add_guild::POWERS_WARNING);
    let list = containers(&app, &local, add_guild::PREVIEW_BOX);
    assert_eq!(boxes.len(), 1);
    assert!(boxes[0].y < list[0].y, "above the list");
    assert!(warning.y >= boxes[0].y && warning.y < boxes[0].y + boxes[0].height);
    assert_eq!(containers(&app, &local, add_guild::STRIP_CHECK).len(), 1);
    // The footer is still on screen.
    let window = Harness::new().size();
    let footer = find("Create community");
    assert!(footer.y + footer.height <= window.height, "{footer:?}");
    // The box: ticked by default; a click unticks it, another ticks it again.
    assert_eq!(
        click_text(&app, &local, "Remove these from @everyone"),
        [add(add_guild::Message::StripPowers(false))]
    );
    let told = tell(
        &mut local,
        &mut app,
        add(add_guild::Message::StripPowers(false)),
    );
    assert_actions!(
        told,
        [UserAction::AddGuild(AddGuildAction::SetStripPowers(false))]
    );
    assert_eq!(
        click_text(&app, &local, "Remove these from @everyone"),
        [add(add_guild::Message::StripPowers(true))]
    );
}

#[test]
fn a_safe_template_shows_no_warning() {
    let (app, local) = previewing(STUDY_GROUP);
    assert!(containers(&app, &local, add_guild::POWERS_WARNING).is_empty());
    assert!(
        !texts(&app, &local)
            .iter()
            .any(|t| t.starts_with("Everyone who joins"))
    );
}
