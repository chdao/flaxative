//! Reporting a message (Daily use spec §3.12): the walk over the server's screens, the
//! summary and the submission, end notices, links, Back, the legacy fallback and "Block
//! {name}" on the thank-you screen. Behaviour as `ReportFlowWalk.ts` and
//! `ReportFlowModal.tsx` of the original.

use flaxative_core::report::{self, ReportBody, ReportPhase};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreError, CoreEvent, Effect, EffectId, FriendAction,
    FriendSurface, ReportAction, UserAction,
};
use fluxer_proto::models::{
    MessageReport, ReportFlow, ReportResponse, ReportStep, ReportSubmission,
};
use fluxer_proto::{GatewayEvent, Message, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MESSAGE_CREATE: &str = include_str!("../../../fixtures/gateway/message_create.json");
const FLOW: &str = include_str!("../../../fixtures/rest/report_flow_message.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const CHANNEL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const MESSAGE: Snowflake = Snowflake(1_554_250_000_000_000_002);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);

fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    // Ada's message in #general is on screen.
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(CHANNEL)));
    let frame: Value = serde_json::from_str(MESSAGE_CREATE).expect("message_create");
    let message: Message = serde_json::from_value(frame["d"].clone()).expect("message");
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: CHANNEL,
        before: None,
        items: vec![message],
    }));
    app
}

fn flow() -> ReportFlow {
    serde_json::from_str(FLOW).expect("report_flow_message.json")
}

fn flow_with(edit: impl FnOnce(&mut Value)) -> ReportFlow {
    let mut value: Value = serde_json::from_str(FLOW).expect("report_flow_message.json");
    edit(&mut value);
    serde_json::from_value(value).expect("flow")
}

fn act(app: &mut App, action: ReportAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Report(action)))
}

fn choose(app: &mut App, option: &str) -> Vec<Effect> {
    act(app, ReportAction::Choose(option.to_owned()))
}

/// Opens the report of Ada's message and answers the flow fetch with `flow`.
fn opened(flow: ReportFlow) -> App {
    let mut app = self::app();
    let effects = act(
        &mut app,
        ReportAction::Open {
            channel_id: CHANNEL,
            message_id: MESSAGE,
        },
    );
    let (target, locale) = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::FetchReportFlow { target, locale },
                ..
            } => Some((target.clone(), locale.clone())),
            _ => None,
        })
        .expect("the flow is fetched");
    assert_eq!(target, "message");
    assert_eq!(locale.as_deref(), Some("en-US"));
    assert!(matches!(
        report::report_modal(&app).expect("open").body,
        ReportBody::Loading
    ));
    app.apply(CoreEvent::Api(ApiResult::ReportFlow(Box::new(flow))));
    app
}

fn state(app: &App) -> &flaxative_core::report::ReportFlowState {
    app.report.as_ref().expect("a report is open")
}

fn screen_id(app: &App) -> &str {
    &state(app).walk.screen_id
}

fn submissions(effects: &[Effect]) -> Vec<(EffectId, ReportSubmission)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::SubmitMessageReport(body),
            } => Some((*id, (**body).clone())),
            _ => None,
        })
        .collect()
}

fn legacy_reports(effects: &[Effect]) -> Vec<MessageReport> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::ReportMessageLegacy(body),
                ..
            } => Some(body.clone()),
            _ => None,
        })
        .collect()
}

fn sent() -> ReportResponse {
    ReportResponse {
        report_id: Snowflake(1_554_260_000_000_000_000),
        status: "pending".to_owned(),
        reported_at: "2026-11-14T12:05:00.000Z".to_owned(),
    }
}

#[test]
fn report_walk_option_outcomes() {
    let mut app = opened(flow());
    assert_eq!(screen_id(&app), "root_message");
    let modal = report::report_modal(&app).expect("open");
    assert_eq!(modal.title, "Report message");
    assert_eq!(
        modal.subtitle.as_deref(),
        Some("Pick the closest match. You can check everything before it is sent.")
    );
    let ReportBody::Screen { options, .. } = &modal.body else {
        panic!("a screen: {:?}", modal.body);
    };
    assert_eq!(options.len(), 4);
    assert_eq!(options[0].label, "Sharing someone's private details");
    assert!(!modal.back, "nothing to go back to");

    // `screen` goes to its screen.
    choose(&mut app, "something_else");
    assert_eq!(screen_id(&app), "something_else_message");
    assert_eq!(
        report::report_modal(&app).expect("open").title,
        "What else is going on?"
    );
    // The urgent screen shows the banner.
    choose(&mut app, "self_harm");
    let modal = report::report_modal(&app).expect("open");
    assert_eq!(
        modal.urgent_banner,
        Some("If someone is in immediate danger, contact local emergency services first.")
    );
    // `submit` shows the summary.
    choose(&mut app, "worried_self_harm");
    assert_eq!(state(&app).walk.phase, ReportPhase::Summary);
    let modal = report::report_modal(&app).expect("open");
    assert_eq!(modal.title, "Check your report");
    assert_eq!(
        modal.subtitle.as_deref(),
        Some("Make sure this looks right before you send it.")
    );
    let ReportBody::Summary { answers, .. } = &modal.body else {
        panic!("the summary: {:?}", modal.body);
    };
    let worried = flow().screen("self_harm").expect("screen").options[0]
        .label
        .clone();
    assert_eq!(
        answers,
        &vec![
            "Something else".to_owned(),
            "Someone might hurt themselves, or is encouraging self-harm".to_owned(),
            worried,
        ]
    );
    // The summary of an urgent report keeps the banner.
    assert!(modal.urgent_banner.is_some());
    assert_eq!(modal.submit_label, Some("Send report"));

    // An option that is not on the screen does nothing.
    let before = state(&app).clone();
    choose(&mut app, "nonsense");
    assert_eq!(state(&app), &before);
}

#[test]
fn report_checklist_min_checked_and_item_ids() {
    let mut app = opened(flow());
    choose(&mut app, "private_info");
    let modal = report::report_modal(&app).expect("open");
    assert_eq!(modal.next, Some(false), "Next waits for one item");
    let ReportBody::Screen { checklist, .. } = &modal.body else {
        panic!("a screen");
    };
    assert_eq!(checklist.as_ref().expect("a checklist").len(), 3);

    // Next before min_checked does nothing.
    act(&mut app, ReportAction::Next);
    assert_eq!(screen_id(&app), "private_info");

    act(&mut app, ReportAction::ToggleItem("address".to_owned()));
    act(&mut app, ReportAction::ToggleItem("email".to_owned()));
    act(&mut app, ReportAction::ToggleItem("phone".to_owned()));
    act(&mut app, ReportAction::ToggleItem("phone".to_owned()));
    // An item of no checklist is ignored.
    act(&mut app, ReportAction::ToggleItem("nonsense".to_owned()));
    let modal = report::report_modal(&app).expect("open");
    assert_eq!(modal.next, Some(true));
    let ReportBody::Screen { checklist, .. } = &modal.body else {
        panic!("a screen");
    };
    let checked: Vec<bool> = checklist
        .as_ref()
        .expect("a checklist")
        .iter()
        .map(|item| item.checked)
        .collect();
    assert_eq!(checked, vec![true, false, true]);

    act(&mut app, ReportAction::Next);
    assert_eq!(state(&app).walk.phase, ReportPhase::Summary);
    // The items in the checklist's order.
    assert_eq!(
        state(&app).walk.steps,
        vec![
            ReportStep {
                screen_id: "root_message".to_owned(),
                option_id: Some("private_info".to_owned()),
                item_ids: None,
            },
            ReportStep {
                screen_id: "private_info".to_owned(),
                option_id: None,
                item_ids: Some(vec!["email".to_owned(), "address".to_owned()]),
            },
        ]
    );
}

/// The fixture with an info screen in front of the root: Next goes on, its link options
/// still open.
fn info_flow() -> ReportFlow {
    flow_with(|value| {
        value["screens"].as_array_mut().expect("screens").push(json!({
            "id": "before_you_start",
            "title": "Before you report",
            "subtitle": "Reports go to the instance's safety team.",
            "urgent": false,
            "options": [{
                "id": "learn_more",
                "label": "How reports work",
                "outcome": {"type": "link", "screen_id": null, "reason": null, "notice_id": null, "url": "https://fluxer.app/help/reports"}
            }, {
                "id": "skip",
                "label": "Skip",
                "outcome": {"type": "screen", "screen_id": "root_message", "reason": null, "notice_id": null, "url": null}
            }],
            "options_heading": null,
            "checklist": null,
            "next_screen_id": "root_message"
        }));
        value["start_screen_id"] = json!("before_you_start");
    })
}

#[test]
fn report_info_screen_next() {
    let mut app = opened(info_flow());
    assert_eq!(screen_id(&app), "before_you_start");
    let modal = report::report_modal(&app).expect("open");
    assert_eq!(modal.next, Some(true), "an info screen has Next");

    // Only links may be chosen on an info screen.
    choose(&mut app, "skip");
    assert_eq!(screen_id(&app), "before_you_start");
    let effects = choose(&mut app, "learn_more");
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenUrl(url) if url.as_str() == "https://fluxer.app/help/reports"))
    );

    act(&mut app, ReportAction::Next);
    assert_eq!(screen_id(&app), "root_message");
    assert_eq!(
        state(&app).walk.steps,
        vec![ReportStep {
            screen_id: "before_you_start".to_owned(),
            option_id: None,
            item_ids: None,
        }]
    );
    let modal = report::report_modal(&app).expect("open");
    assert_eq!(modal.next, None, "a choice screen has no Next");
    assert!(modal.back);
}

#[test]
fn report_end_outcome_shows_notice() {
    let mut app = opened(flow());
    choose(&mut app, "something_else");
    choose(&mut app, "too_young");
    choose(&mut app, "age_no");
    assert_eq!(
        state(&app).walk.phase,
        ReportPhase::Notice("need_more_info".to_owned())
    );
    let notice = flow().notice("need_more_info").expect("notice").clone();
    let modal = report::report_modal(&app).expect("open");
    assert_eq!(modal.title, notice.title);
    assert!(matches!(&modal.body, ReportBody::Notice { body, .. } if *body == notice.body));
    assert!(!modal.back, "no Back after the end");
    assert_eq!(modal.done_label, Some("Done"));

    // `end` without a notice: the thank-you screen, nothing sent.
    let mut app = opened(flow());
    let effects = choose(&mut app, "dislike");
    assert!(submissions(&effects).is_empty());
    assert_eq!(state(&app).walk.phase, ReportPhase::Thanks { sent: false });
    let modal = report::report_modal(&app).expect("open");
    assert_eq!(modal.title, "Thanks for flagging this");
    let ReportBody::Thanks { body, .. } = &modal.body else {
        panic!("thanks");
    };
    // Ended on the first screen: the long text.
    assert!(body.starts_with("Thanks for telling us. This doesn't break our rules on its own"));
    assert!(body.contains("Abusive or harmful content"));
}

#[test]
fn report_link_outcome_opens_url() {
    let mut app = opened(flow());
    choose(&mut app, "something_else");
    let effects = choose(&mut app, "copyright");
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenUrl(url) if url.as_str() == "https://fluxer.app/help/copyright"))
    );
    // A link changes nothing in the walk.
    assert_eq!(screen_id(&app), "something_else_message");
    assert_eq!(state(&app).walk.steps.len(), 1);

    // A `/report` page gets the message to report (`resolveLinkUrl`).
    let mut app = opened(flow_with(|value| {
        value["screens"][2]["options"][2]["outcome"]["url"] = json!("https://fluxer.app/report/");
    }));
    choose(&mut app, "something_else");
    let effects = choose(&mut app, "copyright");
    let url = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::OpenUrl(url) => Some(url.clone()),
            _ => None,
        })
        .expect("opened");
    let query: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    assert!(query.contains(&("type".to_owned(), "message".to_owned())));
    assert!(query.contains(&(
        "message_link".to_owned(),
        format!("https://fluxer.forked.io/channels/1554245914976059392/{CHANNEL}/{MESSAGE}")
    )));

    // A link that is not a web link is not opened.
    let mut app = opened(flow_with(|value| {
        value["screens"][2]["options"][2]["outcome"]["url"] = json!("file:///etc/passwd");
    }));
    choose(&mut app, "something_else");
    let effects = choose(&mut app, "copyright");
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenUrl(_)))
    );

    // The summary's guidelines link.
    let mut app = opened(flow());
    choose(&mut app, "spam");
    let effects = act(&mut app, ReportAction::OpenLink);
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenUrl(url) if url.as_str() == "https://fluxer.forked.io/guidelines"))
    );
}

#[test]
fn report_back() {
    let mut app = opened(flow());
    choose(&mut app, "private_info");
    act(&mut app, ReportAction::ToggleItem("phone".to_owned()));
    act(&mut app, ReportAction::Next);
    assert_eq!(state(&app).walk.phase, ReportPhase::Summary);
    assert!(report::report_modal(&app).expect("open").back);

    // Back from the summary: the checklist with its ticks.
    act(&mut app, ReportAction::Back);
    assert_eq!(state(&app).walk.phase, ReportPhase::Screen);
    assert_eq!(screen_id(&app), "private_info");
    let ReportBody::Screen { checklist, .. } = report::report_modal(&app).expect("open").body
    else {
        panic!("a screen");
    };
    assert!(checklist.expect("checklist")[1].checked);

    // Back again: the root, and then nothing further.
    act(&mut app, ReportAction::Back);
    assert_eq!(screen_id(&app), "root_message");
    assert!(state(&app).walk.steps.is_empty());
    act(&mut app, ReportAction::Back);
    assert_eq!(screen_id(&app), "root_message");
    assert!(!report::report_modal(&app).expect("open").back);

    // Close ends it.
    act(&mut app, ReportAction::Close);
    assert!(app.report.is_none());
    assert!(report::report_modal(&app).is_none());
}

#[test]
fn report_submit_steps_revision_hash_locale() {
    let mut app = opened(flow());
    choose(&mut app, "something_else");
    choose(&mut app, "other");
    let effects = act(&mut app, ReportAction::Submit);
    let submitted = submissions(&effects);
    assert_eq!(submitted.len(), 1);
    assert_eq!(
        submitted[0].1,
        ReportSubmission {
            channel_id: CHANNEL,
            message_id: MESSAGE,
            revision_hash: "4be1c09a7f3d2e65".to_owned(),
            locale: Some("en-US".to_owned()),
            steps: vec![
                ReportStep {
                    screen_id: "root_message".to_owned(),
                    option_id: Some("something_else".to_owned()),
                    item_ids: None,
                },
                ReportStep {
                    screen_id: "something_else_message".to_owned(),
                    option_id: Some("other".to_owned()),
                    item_ids: None,
                },
            ],
        }
    );
    // Sending: the button waits, a second press sends nothing.
    assert!(report::report_modal(&app).expect("open").submitting);
    assert!(submissions(&act(&mut app, ReportAction::Submit)).is_empty());

    // Refused as a duplicate: the note, and Done instead of Send.
    app.apply(CoreEvent::EffectFailed {
        id: submitted[0].0,
        error: CoreError::Http {
            status: 409,
            code: Some("CONFLICT".to_owned()),
            message: "conflict".to_owned(),
        },
    });
    let modal = report::report_modal(&app).expect("open");
    assert!(!modal.submitting);
    assert_eq!(
        modal.submit_note.as_deref(),
        Some("You've already reported this message.")
    );
    assert_eq!(modal.submit_label, None);
    assert_eq!(modal.done_label, Some("Done"));

    // A plain failure can be retried; the answer thanks the reporter.
    let mut app = opened(flow());
    choose(&mut app, "spam");
    let id = submissions(&act(&mut app, ReportAction::Submit))[0].0;
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    let modal = report::report_modal(&app).expect("open");
    assert_eq!(
        modal.submit_note.as_deref(),
        Some("Your report didn't go through. Try again.")
    );
    assert_eq!(modal.submit_label, Some("Send report"));
    assert_eq!(submissions(&act(&mut app, ReportAction::Submit)).len(), 1);
    app.apply(CoreEvent::Api(ApiResult::ReportSubmitted(sent())));
    assert_eq!(state(&app).walk.phase, ReportPhase::Thanks { sent: true });
    let modal = report::report_modal(&app).expect("open");
    assert_eq!(modal.title, "Report sent");

    // The form changed meanwhile: it starts again from a fresh flow.
    let mut app = opened(flow());
    choose(&mut app, "spam");
    let id = submissions(&act(&mut app, ReportAction::Submit))[0].0;
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some("REPORT_FLOW_OUTDATED".to_owned()),
            message: "outdated".to_owned(),
        },
    });
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Api {
            req: ApiRequest::FetchReportFlow { .. },
            ..
        }
    )));
    assert_eq!(
        report::report_modal(&app).expect("open").flash.as_deref(),
        Some("The report form changed. Please start again.")
    );
    app.apply(CoreEvent::Api(ApiResult::ReportFlow(Box::new(flow()))));
    assert_eq!(screen_id(&app), "root_message");
    assert!(state(&app).walk.steps.is_empty());
}

#[test]
fn report_unknown_outcome_falls_back() {
    // An outcome type this client does not know: the legacy report with "other".
    let mut app = opened(flow_with(|value| {
        value["screens"][0]["options"][1]["outcome"]["type"] = json!("escalate");
    }));
    choose(&mut app, "spam");
    assert!(state(&app).legacy);
    let modal = report::report_modal(&app).expect("open");
    assert_eq!(modal.title, "Check your report");
    let effects = act(&mut app, ReportAction::Submit);
    assert!(submissions(&effects).is_empty());
    assert_eq!(
        legacy_reports(&effects),
        vec![MessageReport {
            channel_id: CHANNEL,
            message_id: MESSAGE,
            category: "other".to_owned(),
        }]
    );
    app.apply(CoreEvent::Api(ApiResult::ReportSubmitted(sent())));
    assert_eq!(state(&app).walk.phase, ReportPhase::Thanks { sent: true });

    // A screen outcome to a screen that is not there.
    let mut app = opened(flow_with(|value| {
        value["screens"][0]["options"][0]["outcome"]["screen_id"] = json!("gone");
    }));
    choose(&mut app, "private_info");
    assert!(state(&app).legacy);
    // Back returns to the walk.
    act(&mut app, ReportAction::Back);
    assert!(!state(&app).legacy);
    assert_eq!(screen_id(&app), "root_message");

    // A flow whose start screen is missing.
    let app = opened(flow_with(|value| value["start_screen_id"] = json!("gone")));
    assert!(state(&app).legacy);

    // A flow answer that does not parse (or an instance without the flow endpoint).
    let mut app = self::app();
    let effects = act(
        &mut app,
        ReportAction::Open {
            channel_id: CHANNEL,
            message_id: MESSAGE,
        },
    );
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::FetchReportFlow { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("fetch");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Decode("expected a string".to_owned()),
    });
    assert!(state(&app).legacy);
    assert_eq!(
        legacy_reports(&act(&mut app, ReportAction::Submit)).len(),
        1
    );

    // A network failure is not a fallback: "Couldn't load the report form." and Try again.
    let mut app = self::app();
    let effects = act(
        &mut app,
        ReportAction::Open {
            channel_id: CHANNEL,
            message_id: MESSAGE,
        },
    );
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::FetchReportFlow { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("fetch");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    let modal = report::report_modal(&app).expect("open");
    assert!(
        matches!(modal.body, ReportBody::LoadFailed { text } if text == "Couldn't load the report form.")
    );
    assert_eq!(modal.retry_label, Some("Try again"));
    let effects = act(
        &mut app,
        ReportAction::Open {
            channel_id: CHANNEL,
            message_id: MESSAGE,
        },
    );
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Api {
            req: ApiRequest::FetchReportFlow { .. },
            ..
        }
    )));
}

#[test]
fn report_done_offers_block() {
    let mut app = opened(flow());
    assert_eq!(state(&app).block_target, Some(ADA));
    choose(&mut app, "spam");
    act(&mut app, ReportAction::Submit);
    app.apply(CoreEvent::Api(ApiResult::ReportSubmitted(sent())));
    let modal = report::report_modal(&app).expect("open");
    let ReportBody::Thanks { body, block, .. } = &modal.body else {
        panic!("thanks");
    };
    assert_eq!(
        body,
        "The Fluxer safety team will review your report. We won't reveal that it came from you."
    );
    let block = block.as_ref().expect("Block offered");
    assert_eq!(block.heading, "Your options");
    assert_eq!(block.title, "Block ada");
    assert_eq!(
        block.description,
        "Hides their messages and stops them messaging you"
    );
    assert_eq!(block.button, "Block");
    assert!(!block.blocked);

    // "Block" goes through the block confirm, like the original's
    // (`showBlockUserConfirmation`): the menu's block, not confirmed yet.
    assert!(matches!(
        report::block_action(&app),
        Some(UserAction::Friend {
            action: FriendAction::Block(user),
            surface: FriendSurface::Menu,
            confirmed: false,
        }) if user == ADA
    ));
    act(&mut app, ReportAction::BlockAuthor);
    assert!(
        app.report.is_some(),
        "the report stays open behind the confirm"
    );

    // Once blocked, the button says so.
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch(
            "RELATIONSHIP_ADD",
            json!({"id": ADA.to_string(), "type": 2, "since": "2026-11-14T12:06:00.000Z", "nickname": null,
                   "user": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000", "global_name": "Ada L.", "avatar": null, "flags": 0}}),
        )
        .expect("relationship add"),
    ));
    let modal = report::report_modal(&app).expect("open");
    let ReportBody::Thanks { block, .. } = &modal.body else {
        panic!("thanks");
    };
    let block = block.as_ref().expect("still offered");
    assert!(block.blocked);
    assert_eq!(block.button, "Blocked");

    // No offer for one's own message.
    let mut app = self::app();
    let mut message: Value =
        serde_json::from_str::<Value>(MESSAGE_CREATE).expect("frame")["d"].clone();
    message["id"] = json!("1554250000000000099");
    message["author"]["id"] = json!("1554240000000000001");
    message["author"]["username"] = json!("charlie");
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        serde_json::from_value(message).expect("message"),
    ))));
    act(
        &mut app,
        ReportAction::Open {
            channel_id: CHANNEL,
            message_id: Snowflake(1_554_250_000_000_000_099),
        },
    );
    assert_eq!(state(&app).block_target, None);
    assert!(report::block_action(&app).is_none());
}
