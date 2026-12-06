//! The server-driven report flow (Daily use Task 2; spec §3.12, `S/report/ReportFlowSchemas.ts`).

use std::path::PathBuf;

use fluxer_proto::Snowflake;
use fluxer_proto::models::{
    MessageReport, ReportFlow, ReportOutcomeType, ReportResponse, ReportScreen, ReportStep,
    ReportSubmission,
};
use proptest::prelude::*;
use serde_json::{Value, json};

fn rest(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/rest")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).expect("fixture")).expect("json")
}

fn flow() -> ReportFlow {
    serde_json::from_value(rest("report_flow_message.json")).expect("flow")
}

#[test]
fn report_flow_parses_screens_options_checklists_notices() {
    let flow = flow();
    assert_eq!(flow.target_type, "message");
    assert_eq!(flow.surface, "in_app");
    assert_eq!(flow.revision_hash, "4be1c09a7f3d2e65");
    assert_eq!(flow.locale, "en-US");
    assert_eq!(
        flow.guidelines_url.as_deref(),
        Some("https://fluxer.forked.io/guidelines")
    );
    let start = flow.screen(&flow.start_screen_id).expect("start screen");
    assert_eq!(start.title, "Report message");
    assert!(start.subtitle.is_some());
    assert!(!start.urgent);
    assert!(!start.is_info());
    let ids: Vec<&str> = start.options.iter().map(|o| o.id.as_str()).collect();
    assert_eq!(ids, ["private_info", "spam", "something_else", "dislike"]);
    let next = &start.options[0].outcome;
    assert_eq!(next.r#type, ReportOutcomeType::Screen);
    assert_eq!(next.screen_id.as_deref(), Some("private_info"));
    assert_eq!(start.options[1].outcome.r#type, ReportOutcomeType::Submit);
    assert_eq!(start.options[1].outcome.reason.as_deref(), Some("spam"));
    assert_eq!(start.options[3].outcome.r#type, ReportOutcomeType::End);
    assert_eq!(start.options[3].outcome.notice_id, None);

    let checklist_screen = flow.screen("private_info").expect("checklist screen");
    let checklist = checklist_screen.checklist.as_ref().expect("checklist");
    assert!(checklist_screen.options.is_empty());
    assert_eq!(checklist.min_checked, 1);
    assert_eq!(checklist.items.len(), 3);
    assert_eq!(checklist.items[2].label, "Home address or workplace");
    assert_eq!(checklist.items[2].description, None);
    assert_eq!(checklist.outcome.reason.as_deref(), Some("doxxing"));

    let self_harm = flow.screen("self_harm").expect("urgent screen");
    assert!(self_harm.urgent);
    let link = &self_harm.options[1].outcome;
    assert_eq!(link.r#type, ReportOutcomeType::Link);
    assert_eq!(link.url.as_deref(), Some("https://befrienders.org"));

    let age = flow.screen("age_stated_message").expect("age screen");
    let end = &age.options[1].outcome;
    assert_eq!(end.r#type, ReportOutcomeType::End);
    let notice = flow
        .notice(end.notice_id.as_deref().expect("notice id"))
        .expect("notice");
    assert_eq!(notice.title, "We can't act on this yet");
    assert!(flow.screen("nowhere").is_none());

    // Everything round-trips as the server wrote it, nulls included.
    assert_eq!(
        serde_json::to_value(&flow).unwrap(),
        rest("report_flow_message.json")
    );
}

#[test]
fn report_unknown_outcome_type_kept() {
    let mut value = rest("report_flow_message.json");
    value["screens"][0]["options"][1]["outcome"]["type"] = json!("appeal");
    let flow: ReportFlow = serde_json::from_value(value).unwrap();
    let outcome = &flow.screens[0].options[1].outcome;
    assert_eq!(
        outcome.r#type,
        ReportOutcomeType::Unknown("appeal".to_owned())
    );
    assert_eq!(serde_json::to_value(outcome).unwrap()["type"], "appeal");
    // An option that does not parse costs that option; a screen, that screen.
    let mut value = rest("report_flow_message.json");
    value["screens"][0]["options"][0] = json!({"id": 1});
    value["screens"][1] = json!("not a screen");
    let flow: ReportFlow = serde_json::from_value(value).unwrap();
    assert_eq!(flow.screens[0].options.len(), 3);
    assert_eq!(flow.screens.len(), 4);
    // An unreadable checklist reads as none.
    let mut value = rest("report_flow_message.json");
    value["screens"][1]["checklist"] = json!({"items": 2});
    let flow: ReportFlow = serde_json::from_value(value).unwrap();
    assert!(flow.screens[1].checklist.is_none());
}

#[test]
fn report_info_screen_has_next_and_no_options() {
    // `profile_intro` of the user flow (`ReportFlowScreens.ts:475-482`): an info screen
    // carries `next_screen_id`, may carry link options, and has no checklist
    // (`getReportFlowScreenKind`, `ReportFlowCompiler.ts:59-67`).
    let info: ReportScreen = serde_json::from_value(json!({
        "id": "profile_intro",
        "title": "Report profile",
        "subtitle": "Tell us what's wrong with this profile. They won't be told who reported them.",
        "urgent": false,
        "options": [],
        "options_heading": null,
        "checklist": null,
        "next_screen_id": "profile_parts"
    }))
    .unwrap();
    assert!(info.is_info());
    assert!(info.options.is_empty());
    assert_eq!(info.next_screen_id.as_deref(), Some("profile_parts"));
    // A choice screen and a checklist screen are not info screens.
    let flow = flow();
    assert!(!flow.screen("root_message").unwrap().is_info());
    assert!(!flow.screen("private_info").unwrap().is_info());
}

#[test]
fn report_submission_body_locale_optional_item_ids_skipped() {
    let submission = ReportSubmission {
        channel_id: Snowflake(1_533_494_601_355_112_451),
        message_id: Snowflake(1_569_823_346_768_498_692),
        revision_hash: "4be1c09a7f3d2e65".to_owned(),
        locale: Some("en-US".to_owned()),
        steps: vec![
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
        ],
    };
    assert_eq!(
        serde_json::to_value(&submission).unwrap(),
        rest("report_submission.json")
    );
    let bare = ReportSubmission {
        locale: None,
        steps: vec![ReportStep {
            screen_id: "root_message".to_owned(),
            option_id: Some("spam".to_owned()),
            item_ids: None,
        }],
        ..submission
    };
    let written = serde_json::to_value(&bare).unwrap();
    assert!(written.get("locale").is_none());
    assert_eq!(
        written["steps"],
        json!([{"screen_id": "root_message", "option_id": "spam"}])
    );
    assert_eq!(ReportSubmission::MAX_STEPS, 16);
    assert_eq!(ReportStep::MAX_ITEM_IDS, 32);

    // The legacy endpoint and the answer both take.
    assert_eq!(
        serde_json::to_value(MessageReport {
            channel_id: Snowflake(1),
            message_id: Snowflake(2),
            category: "other".to_owned(),
        })
        .unwrap(),
        json!({"channel_id": "1", "message_id": "2", "category": "other"})
    );
    let answer: ReportResponse = serde_json::from_value(json!({
        "report_id": "1570000000000000010",
        "status": "pending",
        "reported_at": "2026-11-14T09:30:00.000Z"
    }))
    .unwrap();
    assert_eq!(answer.report_id, Snowflake(1_570_000_000_000_000_010));
    assert_eq!(answer.status, "pending");
}

fn arbitrary_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        ".{0,12}".prop_map(Value::from),
        prop_oneof![Just("screen"), Just("submit"), Just("end"), Just("link")]
            .prop_map(Value::from),
    ];
    leaf.prop_recursive(4, 48, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Value::from),
            prop::collection::btree_map(
                prop_oneof![
                    Just("screens".to_owned()),
                    Just("options".to_owned()),
                    Just("outcome".to_owned()),
                    Just("type".to_owned()),
                    Just("checklist".to_owned()),
                    Just("items".to_owned()),
                    Just("notices".to_owned()),
                    Just("id".to_owned()),
                    Just("label".to_owned()),
                    Just("title".to_owned()),
                    "[a-z_]{1,10}",
                ],
                inner,
                0..6,
            )
            .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

proptest! {
    /// Review Focus 7: a report flow of any shape is a flow or an error, never a panic.
    #[test]
    fn arbitrary_report_flow_json_never_panics(value in arbitrary_json(), base in any::<bool>()) {
        let value = if base {
            let mut flow = rest("report_flow_message.json");
            if let (Some(object), Value::Object(extra)) = (flow.as_object_mut(), &value) {
                for (key, entry) in extra {
                    object.insert(key.clone(), entry.clone());
                }
            }
            flow
        } else {
            value
        };
        if let Ok(flow) = serde_json::from_value::<ReportFlow>(value) {
            for screen in &flow.screens {
                let _ = screen.is_info();
            }
            let written = serde_json::to_value(&flow).unwrap();
            prop_assert!(serde_json::from_value::<ReportFlow>(written).is_ok());
        }
    }
}
