//! Reporting a message (Daily use spec §3.12), as the fork's API answers it
//! (`fluxer_api/src/api/report/ReportController.ts`):
//!
//! - `GET /reports/flows/{target_type}?surface=&locale=` needs no token and answers the
//!   scenario's flow (`[dailyuse] report_flow`, shaped as
//!   `packages/schema/src/domains/report/ReportFlowSchemas.ts:66-125`). Only the message flow
//!   is recorded; the other targets are a `400`.
//! - `POST /reports/flows/message/submissions` walks the steps as `findInvalidStep`
//!   (`report/flows/ReportFlowRegistry.ts:214-279`) does: from the start screen, an option on
//!   a choice screen, the ticked items on a checklist, nothing on an info screen, until a
//!   `submit` outcome. Answers that do not fit are `400 INVALID_REPORT_FLOW_ANSWERS`, or
//!   `409 REPORT_FLOW_OUTDATED` when they were made on another revision (a valid walk of an
//!   older revision is accepted, as on the server, `ReportRequestService.ts:185-211`).
//! - `POST /reports/message {channel_id, message_id, category}`, the legacy report.
//!
//! Every report filed is kept, body as sent, for tests ([`crate::DevServer::reports`]); the
//! answer is `ReportResponse` (`ReportSchemas.ts:67-71`), `pending`.

use std::collections::HashSet;

use serde_json::{Value, json};

use crate::chat::{Refused, now_iso, snowflake, unknown_channel, unknown_message};
use crate::scenario::World;

/// `ReportFlowAnswerFields.steps`: 1 to 16.
const MAX_STEPS: usize = 16;
/// `ReportFlowStep.item_ids`: 1 to 32.
const MAX_ITEMS: usize = 32;
/// `revision_hash`: 1 to 64 characters.
const MAX_REVISION: usize = 64;
/// `MessageReportCategory` (`ReportSchemas.ts:15-33`).
const CATEGORIES: [&str; 12] = [
    "harassment",
    "hate_speech",
    "violent_content",
    "spam",
    "nsfw_violation",
    "illegal_activity",
    "doxxing",
    "self_harm",
    "child_safety",
    "malicious_links",
    "impersonation",
    "other",
];

fn invalid_answers() -> Refused {
    Refused::new(
        400,
        "INVALID_REPORT_FLOW_ANSWERS",
        "These answers don't match the report form. Start the report again.",
    )
}

fn outdated() -> Refused {
    Refused::new(
        409,
        "REPORT_FLOW_OUTDATED",
        "The report form changed while you were filling it in. Start the report again.",
    )
}

/// A screen of the flow by id.
fn screen<'a>(flow: &'a Value, id: &str) -> Option<&'a Value> {
    flow["screens"]
        .as_array()?
        .iter()
        .find(|screen| screen["id"].as_str() == Some(id))
}

/// Whether `steps` walk the flow from its start screen to a `submit` outcome, and stop there.
fn walks(flow: &Value, steps: &[Value]) -> bool {
    let mut expected = flow["start_screen_id"].as_str().map(str::to_owned);
    let mut submitted = false;
    for step in steps {
        let (Some(wanted), Some(id)) = (expected.take(), step["screen_id"].as_str()) else {
            return false;
        };
        if wanted != id {
            return false;
        }
        let Some(screen) = screen(flow, id) else {
            return false;
        };
        let option_id = step.get("option_id").and_then(Value::as_str);
        let item_ids = step.get("item_ids").and_then(Value::as_array);
        let outcome = if let Some(checklist) = screen["checklist"].as_object() {
            let Some(item_ids) = item_ids.filter(|_| option_id.is_none()) else {
                return false;
            };
            let known: HashSet<&str> = checklist
                .get("items")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|item| item["id"].as_str())
                .collect();
            let chosen: HashSet<&str> = item_ids.iter().filter_map(Value::as_str).collect();
            let minimum = checklist
                .get("min_checked")
                .and_then(Value::as_u64)
                .unwrap_or(1);
            let enough = u64::try_from(chosen.len()).is_ok_and(|count| count >= minimum);
            if chosen.len() != item_ids.len() || !chosen.is_subset(&known) || !enough {
                return false;
            }
            checklist.get("outcome").cloned().unwrap_or(Value::Null)
        } else if let Some(next) = screen["next_screen_id"].as_str() {
            if option_id.is_some() || item_ids.is_some() {
                return false;
            }
            json!({"type": "screen", "screen_id": next})
        } else {
            let option = option_id.filter(|_| item_ids.is_none()).and_then(|wanted| {
                screen["options"]
                    .as_array()?
                    .iter()
                    .find(|option| option["id"].as_str() == Some(wanted))
            });
            let Some(option) = option else {
                return false;
            };
            option["outcome"].clone()
        };
        match outcome["type"].as_str() {
            Some("screen") => expected = outcome["screen_id"].as_str().map(str::to_owned),
            Some("submit") => submitted = true,
            // `end` and `link` file nothing.
            _ => return false,
        }
    }
    submitted
}

impl World {
    /// `GET /reports/flows/{target}`.
    pub(crate) fn report_flow(
        &self,
        target: &str,
        surface: Option<&str>,
    ) -> Result<Value, Refused> {
        let Some(flow) = &self.report_flow else {
            return Err(Refused::new(404, "UNKNOWN_ROUTE", "Not Found"));
        };
        match target {
            "message" => {}
            "user" | "guild" => {
                return Err(Refused::form("target_type", "REPORT_FLOW_NOT_AVAILABLE"));
            }
            _ => return Err(Refused::form("target_type", "INVALID_ENUM_VALUE")),
        }
        let mut flow = flow.clone();
        match surface {
            None | Some("in_app") => {}
            Some("dsa") => flow["surface"] = json!("dsa"),
            Some(_) => return Err(Refused::form("surface", "INVALID_ENUM_VALUE")),
        }
        Ok(flow)
    }

    /// The message a report names, which must exist.
    fn reported(&self, body: &Value) -> Result<(), Refused> {
        let (Some(channel), Some(message)) = (
            snowflake(&body["channel_id"]),
            snowflake(&body["message_id"]),
        ) else {
            return Err(Refused::form("channel_id", "INVALID_SNOWFLAKE"));
        };
        let mutable = self.lock();
        if self.guild_of_in(&mutable, channel).is_none() {
            return Err(unknown_channel());
        }
        let exists = mutable
            .history
            .get(&channel)
            .is_some_and(|messages| messages.iter().any(|(id, _)| *id == message));
        if exists {
            Ok(())
        } else {
            Err(unknown_message())
        }
    }

    /// Keeps a filed report and answers `ReportResponse`.
    fn file_report(&self, body: &Value) -> Value {
        let mut mutable = self.lock();
        let id = Self::new_id(&mut mutable);
        mutable.reports.push(body.clone());
        json!({"report_id": id.to_string(), "status": "pending", "reported_at": now_iso()})
    }

    /// `POST /reports/flows/message/submissions`.
    pub(crate) fn submit_message_report(&self, body: &Value) -> Result<Value, Refused> {
        let Some(flow) = &self.report_flow else {
            return Err(Refused::new(404, "UNKNOWN_ROUTE", "Not Found"));
        };
        let revision = body["revision_hash"]
            .as_str()
            .filter(|hash| (1..=MAX_REVISION).contains(&hash.len()))
            .ok_or_else(|| Refused::form("revision_hash", "BASE_TYPE_BAD_LENGTH"))?;
        let steps = body["steps"]
            .as_array()
            .filter(|steps| (1..=MAX_STEPS).contains(&steps.len()))
            .ok_or_else(|| Refused::form("steps", "BASE_TYPE_BAD_LENGTH"))?;
        for step in steps {
            let bad_items = step.get("item_ids").is_some_and(|items| {
                items
                    .as_array()
                    .is_none_or(|items| !(1..=MAX_ITEMS).contains(&items.len()))
            });
            if !step["screen_id"].is_string() || bad_items {
                return Err(Refused::form("steps", "BASE_TYPE_INVALID"));
            }
        }
        if !matches!(&body["locale"], Value::Null | Value::String(_)) {
            return Err(Refused::form("locale", "BASE_TYPE_INVALID"));
        }
        self.reported(body)?;
        let current = flow["revision_hash"].as_str() == Some(revision);
        if !walks(flow, steps) {
            return Err(if current {
                invalid_answers()
            } else {
                outdated()
            });
        }
        Ok(self.file_report(body))
    }

    /// `POST /reports/message`.
    pub(crate) fn report_message(&self, body: &Value) -> Result<Value, Refused> {
        if !body["category"]
            .as_str()
            .is_some_and(|category| CATEGORIES.contains(&category))
        {
            return Err(Refused::form("category", "INVALID_ENUM_VALUE"));
        }
        self.reported(body)?;
        Ok(self.file_report(body))
    }

    /// Every report filed so far, bodies as sent.
    pub(crate) fn reports(&self) -> Vec<Value> {
        self.lock().reports.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow() -> Value {
        json!({
            "start_screen_id": "root",
            "screens": [
                {"id": "root", "options": [
                    {"id": "go", "outcome": {"type": "screen", "screen_id": "info"}},
                    {"id": "now", "outcome": {"type": "submit"}},
                    {"id": "bye", "outcome": {"type": "end"}},
                ], "checklist": null, "next_screen_id": null},
                {"id": "info", "options": [], "checklist": null, "next_screen_id": "list"},
                {"id": "list", "options": [], "checklist": {
                    "items": [{"id": "a"}, {"id": "b"}], "min_checked": 1,
                    "outcome": {"type": "submit"},
                }, "next_screen_id": null},
            ],
        })
    }

    #[test]
    fn walks_like_the_server() {
        let flow = flow();
        let ok = |steps: Value| walks(&flow, steps.as_array().unwrap());
        assert!(ok(json!([{"screen_id": "root", "option_id": "now"}])));
        assert!(ok(json!([
            {"screen_id": "root", "option_id": "go"},
            {"screen_id": "info"},
            {"screen_id": "list", "item_ids": ["b", "a"]},
        ])));
        // An end outcome files nothing; a walk must reach a submit.
        assert!(!ok(json!([{"screen_id": "root", "option_id": "bye"}])));
        assert!(!ok(json!([{"screen_id": "root", "option_id": "go"}])));
        // Wrong screen, unknown option, an option on an info screen, unknown or repeated
        // items, nothing ticked, something after the submit.
        assert!(!ok(json!([{"screen_id": "info"}])));
        assert!(!ok(json!([{"screen_id": "root", "option_id": "nope"}])));
        assert!(!ok(json!([
            {"screen_id": "root", "option_id": "go"},
            {"screen_id": "info", "option_id": "go"},
        ])));
        for items in [json!(["c"]), json!(["a", "a"]), json!([])] {
            assert!(!ok(json!([
                {"screen_id": "root", "option_id": "go"},
                {"screen_id": "info"},
                {"screen_id": "list", "item_ids": items},
            ])));
        }
        assert!(!ok(json!([
            {"screen_id": "root", "option_id": "now"},
            {"screen_id": "root", "option_id": "now"},
        ])));
    }
}
