//! The report message modal (Daily use plan, Task 39; spec §3.12): "Report message" in the
//! message menu opens it over the server's flow (`fixtures/rest/report_flow_message.json`),
//! its rows and buttons walk the flow through `UserAction::Report`, the summary sends the
//! report, the thank-you screen offers "Block {name}" through the generic block confirm.
//!
//! Against the devserver `dailyuse` scenario's READY with a message from ada in Forked's
//! #general.

use flaxative_core::chat::{Confirm, MessageAction};
use flaxative_core::report::ReportBody;
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreEvent, Effect, FriendAction, ReportAction, UserAction,
};
use flaxative_ui::Local;
use flaxative_ui::screens::main::message_actions;
use flaxative_ui::screens::main::modals::report::{self, Message};
use flaxative_ui::screens::main::{self as main_screen};
use fluxer_proto::Snowflake;
use fluxer_proto::models::{ReportFlow, ReportResponse};
use iced::{Rectangle, mouse};
use serde_json::Value;

mod common;
mod headless;
use common::{ADA, GENERAL, GUILD, NEW, dailyuse_app, message, user};
use headless::Harness;

const FLOW: &str = include_str!("../../../fixtures/rest/report_flow_message.json");
const MESSAGE: Snowflake = Snowflake(NEW);

/// `UserAction` has no `PartialEq`: compares what `Debug` prints.
macro_rules! assert_actions {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

/// Forked's #general with ada's message in it.
fn general() -> App {
    let mut app = dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: vec![message(NEW, ADA, "2026-11-14T10:00:00Z", "buy cheap stuff")],
    }));
    app
}

fn apply(app: &mut App, actions: Vec<UserAction>) -> Vec<Effect> {
    actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect()
}

fn flow_value() -> Value {
    serde_json::from_str(FLOW).expect("report_flow_message.json")
}

/// "Report message" from ada's message menu, answered with `flow`.
fn opened_with(flow: Value) -> App {
    let mut app = general();
    let mut state = message_actions::State::default();
    let outcome = message_actions::update(
        &mut state,
        message_actions::Message::Action {
            channel_id: GENERAL,
            message_id: MESSAGE,
            action: MessageAction::ReportMessage,
            anchor: None,
        },
        &app,
    );
    assert_actions!(
        outcome.actions,
        vec![UserAction::Report(ReportAction::Open {
            channel_id: GENERAL,
            message_id: MESSAGE,
        })]
    );
    let effects = apply(&mut app, outcome.actions);
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::FetchReportFlow { .. },
                ..
            }
        )),
        "{effects:?}"
    );
    // The modal is up, loading, with nothing to press but the X.
    let shown = report::model(&app).expect("the modal");
    assert_eq!(shown.body, ReportBody::Loading);
    let flow: ReportFlow = serde_json::from_value(flow).expect("a flow");
    app.apply(CoreEvent::Api(ApiResult::ReportFlow(Box::new(flow))));
    app
}

fn opened() -> App {
    opened_with(flow_value())
}

/// The texts of the card with their bounds.
#[derive(Default)]
struct Placed(Vec<(String, Rectangle)>);

impl iced::advanced::widget::Operation for Placed {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation)) {
        operate(self);
    }

    fn text(&mut self, _id: Option<&iced::widget::Id>, bounds: Rectangle, text: &str) {
        self.0.push((text.to_owned(), bounds));
    }
}

/// The card's texts in layout order.
fn texts(app: &App) -> Vec<String> {
    let model = report::model(app).expect("the modal");
    let mut harness = Harness::new();
    let mut frame = harness.frame(report::view(&model, None));
    harness.texts(&mut frame)
}

/// A click on the text `label` of the card: what the card publishes.
fn click(app: &App, label: &str) -> Vec<Message> {
    let model = report::model(app).expect("the modal");
    let bounds = text_bounds(&model, label);
    let mut harness = Harness::new();
    let mut frame = harness.frame(report::view(&model, None));
    harness.click(&mut frame, bounds.center(), mouse::Button::Left)
}

/// Where the card draws the text `label`, laid out as [`Harness::frame`] does.
fn text_bounds(model: &flaxative_core::report::ReportModalModel, label: &str) -> Rectangle {
    use iced::advanced::{Layout, layout};
    let _fonts = Harness::new();
    let renderer = iced::futures::executor::block_on(
        <iced::Renderer as iced::advanced::renderer::Headless>::new(
            flaxative_ui::theme::fonts::FONT_SANS,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ),
    )
    .expect("the software renderer");
    let mut element: flaxative_ui::Element<'_, Message> = report::view(model, None);
    let mut tree = iced::advanced::widget::Tree::new(&element);
    let node = element.as_widget_mut().layout(
        &mut tree,
        &renderer,
        &layout::Limits::new(iced::Size::ZERO, headless::SIZE),
    );
    let mut placed = Placed::default();
    element
        .as_widget_mut()
        .operate(&mut tree, Layout::new(&node), &renderer, &mut placed);
    let found: Vec<String> = placed.0.iter().map(|(text, _)| text.clone()).collect();
    placed
        .0
        .into_iter()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| bounds)
        .unwrap_or_else(|| panic!("no text {label:?} in {found:?}"))
}

/// Clicks `label` and tells the store what the card asked for.
fn press(app: &mut App, label: &str) -> Vec<Effect> {
    let published = click(app, label);
    assert!(!published.is_empty(), "{label:?} published nothing");
    let actions: Vec<UserAction> = published
        .into_iter()
        .flat_map(|message| report::update(message, &*app))
        .collect();
    apply(app, actions)
}

fn title(app: &App) -> String {
    report::model(app).expect("the modal").title
}

#[test]
fn renders_options_and_navigates() {
    let mut app = opened();
    let shown = report::model(&app).expect("the modal");
    assert!(
        report::shows_preview(&shown),
        "the first screen shows the message"
    );
    assert_eq!(report::target(&app), Some((GENERAL, MESSAGE)));
    let texts = texts(&app);
    for label in [
        "Report message",
        "Pick the closest match. You can check everything before it is sent.",
        "Sharing someone's private details",
        "Spam or unwanted ads",
        "Something else",
        "It's just not for me",
    ] {
        assert!(
            texts.iter().any(|text| text == label),
            "{label:?} in {texts:?}"
        );
    }
    // No footer on the first choice screen: nothing to go back to.
    assert!(!texts.iter().any(|text| text == "Back"), "{texts:?}");

    // A `screen` outcome: the next screen, with Back.
    press(&mut app, "Something else");
    assert_eq!(title(&app), "What else is going on?");
    let texts = self::texts(&app);
    assert!(texts.iter().any(|text| text == "Back"), "{texts:?}");
    assert!(
        texts
            .iter()
            .any(|text| text == "Copyright or trademark complaint")
    );
    assert!(!report::shows_preview(&report::model(&app).expect("open")));

    // A `link` outcome opens the page and stays.
    let effects = press(&mut app, "Copyright or trademark complaint");
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenUrl(_))),
        "{effects:?}"
    );
    assert_eq!(title(&app), "What else is going on?");

    // An urgent screen shows the banner.
    press(
        &mut app,
        "Someone might hurt themselves, or is encouraging self-harm",
    );
    let texts = self::texts(&app);
    assert!(
        texts.iter().any(|text| text
            == "If someone is in immediate danger, contact local emergency services first."),
        "{texts:?}"
    );

    // Back, twice: the first screen again, without a footer.
    press(&mut app, "Back");
    assert_eq!(title(&app), "What else is going on?");
    press(&mut app, "Back");
    assert_eq!(title(&app), "Report message");

    // The X closes it.
    let published = click(&app, "Report message");
    assert!(published.is_empty(), "the title is no button");
    {
        let actions = report::update(Message::Close, &app);
        apply(&mut app, actions)
    };
    assert!(report::model(&app).is_none());
}

#[test]
fn checklist_enables_next_at_min() {
    let mut app = opened();
    press(&mut app, "Sharing someone's private details");
    assert_eq!(title(&app), "Which private details are involved?");
    let texts = texts(&app);
    for label in [
        "Email address",
        "Phone number",
        "Home address or workplace",
        "Back",
        "Next",
    ] {
        assert!(
            texts.iter().any(|text| text == label),
            "{label:?} in {texts:?}"
        );
    }
    // Next is disabled until one item (`min_checked: 1`) is ticked.
    assert!(click(&app, "Next").is_empty(), "Next is disabled");
    assert_eq!(
        click(&app, "Phone number"),
        vec![Message::Toggle("phone".to_owned())]
    );
    press(&mut app, "Phone number");
    assert_eq!(
        report::model(&app).expect("open").next,
        Some(true),
        "Next is enabled at one item"
    );
    assert_eq!(click(&app, "Next"), vec![Message::Next]);
    // Unticking disables it again.
    press(&mut app, "Phone number");
    assert!(click(&app, "Next").is_empty());
    press(&mut app, "Email address");
    press(&mut app, "Next");
    // The checklist's `submit` outcome: the summary.
    assert_eq!(title(&app), "Check your report");
}

#[test]
fn info_screen_next() {
    let mut flow = flow_value();
    // An info screen: no options, `next_screen_id`; the root's "Something else" leads to it.
    flow["screens"]
        .as_array_mut()
        .expect("screens")
        .push(serde_json::json!({
            "id": "info",
            "title": "Before you go on",
            "subtitle": "Reports are anonymous.",
            "urgent": false,
            "options": [],
            "options_heading": null,
            "checklist": null,
            "next_screen_id": "something_else_message",
        }));
    flow["screens"][0]["options"][2]["outcome"]["screen_id"] = "info".into();
    let mut app = opened_with(flow);
    press(&mut app, "Something else");
    assert_eq!(title(&app), "Before you go on");
    let texts = texts(&app);
    assert!(texts.iter().any(|text| text == "Reports are anonymous."));
    assert!(texts.iter().any(|text| text == "Back"), "{texts:?}");
    press(&mut app, "Next");
    assert_eq!(title(&app), "What else is going on?");
}

#[test]
fn review_and_submit() {
    let mut app = opened();
    press(&mut app, "Spam or unwanted ads");
    let shown = report::model(&app).expect("open");
    assert_eq!(shown.title, "Check your report");
    assert!(report::shows_preview(&shown));
    let texts = texts(&app);
    for label in [
        "Make sure this looks right before you send it.",
        "Your answers",
        "Spam or unwanted ads",
        "Back",
        "Send report",
    ] {
        assert!(
            texts.iter().any(|text| text == label),
            "{label:?} in {texts:?}"
        );
    }
    // The good-faith statement links the instance's guidelines.
    assert!(matches!(
        &shown.body,
        ReportBody::Summary { guidelines: Some(url), .. } if url == "https://fluxer.forked.io/guidelines"
    ));
    let effects = {
        let actions = report::update(Message::Guidelines, &app);
        apply(&mut app, actions)
    };
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenUrl(url) if url.as_str().starts_with("https://fluxer.forked.io/guidelines"))),
        "{effects:?}"
    );

    let effects = press(&mut app, "Send report");
    let submission = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::SubmitMessageReport(body),
                ..
            } => Some(body.clone()),
            _ => None,
        })
        .expect("the report is sent");
    assert_eq!(submission.revision_hash, "4be1c09a7f3d2e65");
    assert_eq!(submission.steps.len(), 1);
    assert_eq!(submission.steps[0].option_id.as_deref(), Some("spam"));
    // While it is on its way, neither Back nor "Send report" can be pressed.
    assert!(click(&app, "Send report").is_empty());
    assert!(click(&app, "Back").is_empty());
    app.apply(CoreEvent::Api(ApiResult::ReportSubmitted(ReportResponse {
        report_id: Snowflake(1_554_260_000_000_000_001),
        status: "pending".to_owned(),
        reported_at: "2026-11-14T12:05:00.000Z".to_owned(),
    })));
    assert_eq!(title(&app), "Report sent");
    let texts = self::texts(&app);
    assert!(
        texts.iter().any(|text| text
            == "The Fluxer safety team will review your report. We won't reveal that it came from you."),
        "{texts:?}"
    );
    assert_eq!(click(&app, "Done"), vec![Message::Close]);
}

#[test]
fn done_offers_block() {
    let mut app = opened();
    // "It's just not for me": an `end` outcome without a notice, the thank-you screen.
    press(&mut app, "It's just not for me");
    assert_eq!(title(&app), "Thanks for flagging this");
    let texts = texts(&app);
    let _name = texts
        .iter()
        .find(|text| text.starts_with("Block "))
        .cloned()
        .expect("the block offer");
    for label in [
        "Your options",
        "Hides their messages and stops them messaging you",
        "Block",
        "Done",
    ] {
        assert!(
            texts.iter().any(|text| text == label),
            "{label:?} in {texts:?}"
        );
    }
    // Block goes through the menus' block, which asks first.
    assert_eq!(click(&app, "Block"), vec![Message::Block]);
    press(&mut app, "Block");
    assert!(
        matches!(
            app.chat.confirm,
            Some(Confirm::Relationship {
                action: flaxative_core::chat::RelationshipConfirm::Block,
                user_id,
            }) if user_id == Snowflake(ADA)
        ),
        "{:?}",
        app.chat.confirm
    );
    // The modal stays under the confirm; once blocked the button reads "Blocked".
    let accept =
        flaxative_core::social::confirm_accept(app.chat.confirm.as_ref().expect("confirm"), false)
            .expect("the confirm's action");
    assert_actions!(
        accept,
        UserAction::Friend {
            action: FriendAction::Block(Snowflake(ADA)),
            surface: flaxative_core::FriendSurface::Menu,
            confirmed: true,
        }
    );
    app.apply(CoreEvent::Api(ApiResult::UserBlocked {
        user_id: Snowflake(ADA),
    }));
    assert!(report::model(&app).is_some());
    let texts = self::texts(&app);
    assert!(texts.iter().any(|text| text == "Blocked"), "{texts:?}");
    assert!(click(&app, "Blocked").is_empty(), "disabled once blocked");
    assert!(report::update(Message::Block, &app).is_empty());
}

#[test]
fn load_failure_offers_try_again_and_main_screen_routes() {
    let mut app = general();
    let mut local = Local::default();
    // Nothing open: the main screen's message asks nothing.
    let actions = main_screen::update(
        &mut local,
        main_screen::Message::Report(Message::Retry),
        &app,
    );
    assert!(actions.is_empty(), "{actions:?}");
    let effects = apply(
        &mut app,
        vec![UserAction::Report(ReportAction::Open {
            channel_id: GENERAL,
            message_id: MESSAGE,
        })],
    );
    let fetch = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::FetchReportFlow { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the flow is fetched");
    app.apply(CoreEvent::EffectFailed {
        id: fetch,
        error: flaxative_core::CoreError::Http {
            status: 500,
            code: None,
            message: "oops".to_owned(),
        },
    });
    let texts = texts(&app);
    assert!(
        texts
            .iter()
            .any(|text| text == "Couldn't load the report form."),
        "{texts:?}"
    );
    assert_eq!(click(&app, "Try again"), vec![Message::Retry]);
    // Try again, through the main screen: the same message's flow once more.
    let actions = main_screen::update(
        &mut local,
        main_screen::Message::Report(Message::Retry),
        &app,
    );
    assert_actions!(
        actions,
        vec![UserAction::Report(ReportAction::Open {
            channel_id: GENERAL,
            message_id: MESSAGE,
        })]
    );
    let effects = apply(&mut app, actions);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Api {
            req: ApiRequest::FetchReportFlow { .. },
            ..
        }
    )));
    let actions = main_screen::update(
        &mut local,
        main_screen::Message::Report(Message::Close),
        &app,
    );
    assert_actions!(actions, vec![UserAction::Report(ReportAction::Close)]);
}
