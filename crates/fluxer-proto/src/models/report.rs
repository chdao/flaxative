//! Reporting a message: the server-driven flow (`fork:packages/schema/src/domains/report/
//! ReportFlowSchemas.ts:66-149`, rendered by `fork:fluxer_api/src/api/report/flows/
//! ReportFlowRegistry.ts:136-210`) and the legacy one-shot report (`ReportSchemas.ts:129-133`).
//!
//! `GET /reports/flows/message?surface=in_app&locale=` answers a [`ReportFlow`]; the client
//! walks it from [`ReportFlow::start_screen_id`] and files a [`ReportSubmission`] with
//! `POST /reports/flows/message/submissions`, which answers a [`ReportResponse`]. The flow is
//! read permissively: an option, screen, checklist item or notice that does not parse is
//! dropped, and an outcome type this client does not know is kept as
//! [`ReportOutcomeType::Unknown`] (the client then falls back to the legacy report, spec §17
//! Q14).

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::null_to_default;
use crate::Snowflake;
use crate::lenient::{lenient_option, lenient_vec};

/// `ReportFlowResponse`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportFlow {
    /// `message`, `user` or `guild`.
    pub target_type: String,
    /// `in_app` or `dsa`.
    pub surface: String,
    /// Identifies this version of the flow; sent back with the answers.
    pub revision_hash: String,
    /// The locale the copy was rendered in.
    pub locale: String,
    pub start_screen_id: String,
    /// The community guidelines page; `null` when the instance has none.
    #[serde(default)]
    pub guidelines_url: Option<String>,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub screens: Vec<ReportScreen>,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub notices: Vec<ReportNotice>,
}

impl ReportFlow {
    /// The screen with this id.
    #[must_use]
    pub fn screen(&self, id: &str) -> Option<&ReportScreen> {
        self.screens.iter().find(|screen| screen.id == id)
    }

    /// The notice with this id.
    #[must_use]
    pub fn notice(&self, id: &str) -> Option<&ReportNotice> {
        self.notices.iter().find(|notice| notice.id == id)
    }
}

/// `ReportFlowScreen`. There is no per-screen kind on the wire: a screen with a
/// [`checklist`](ReportScreen::checklist) is a checklist, else one with a
/// [`next_screen_id`](ReportScreen::next_screen_id) is an info screen (a Next button, its
/// options are links), else it is a choice among [`options`](ReportScreen::options).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportScreen {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    /// Shown with the urgent styling (self-harm, threats, minors).
    #[serde(default, deserialize_with = "null_to_default")]
    pub urgent: bool,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub options: Vec<ReportOption>,
    #[serde(default)]
    pub options_heading: Option<String>,
    /// An unreadable checklist reads as none.
    #[serde(default, deserialize_with = "lenient_option")]
    pub checklist: Option<ReportChecklist>,
    #[serde(default)]
    pub next_screen_id: Option<String>,
}

impl ReportScreen {
    /// An info screen: a Next button to [`ReportScreen::next_screen_id`] instead of choices
    /// (`getReportFlowScreenKind`, `ReportFlowCompiler.ts:59-67`).
    #[must_use]
    pub fn is_info(&self) -> bool {
        self.checklist.is_none() && self.next_screen_id.is_some()
    }
}

/// `ReportFlowOption`: one choice and what it leads to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportOption {
    pub id: String,
    pub label: String,
    pub outcome: ReportOutcome,
}

/// `ReportFlowChecklist`: pick at least `min_checked` items, then follow `outcome`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportChecklist {
    #[serde(deserialize_with = "lenient_vec")]
    pub items: Vec<ReportChecklistItem>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub min_checked: u32,
    pub outcome: ReportOutcome,
}

/// `ReportFlowChecklistItem`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportChecklistItem {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// `ReportFlowOutcome`. Every member but `type` is always sent and `null` unless the type
/// uses it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportOutcome {
    #[serde(rename = "type")]
    pub r#type: ReportOutcomeType,
    /// The next screen, for [`ReportOutcomeType::Screen`].
    #[serde(default)]
    pub screen_id: Option<String>,
    /// The report reason, for [`ReportOutcomeType::Submit`].
    #[serde(default)]
    pub reason: Option<String>,
    /// The notice to show, for [`ReportOutcomeType::End`]; `None` shows the thank-you screen.
    #[serde(default)]
    pub notice_id: Option<String>,
    /// The page to open, for [`ReportOutcomeType::Link`].
    #[serde(default)]
    pub url: Option<String>,
}

/// `ReportFlowOutcomeType`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ReportOutcomeType {
    /// Go to another screen.
    Screen,
    /// Show the summary, then file the report.
    Submit,
    /// Finish without filing a report.
    End,
    /// Open an external page.
    Link,
    /// A type this client does not know; the raw string is kept.
    Unknown(String),
}

impl ReportOutcomeType {
    /// The wire string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Screen => "screen",
            Self::Submit => "submit",
            Self::End => "end",
            Self::Link => "link",
            Self::Unknown(other) => other,
        }
    }
}

impl From<&str> for ReportOutcomeType {
    fn from(value: &str) -> Self {
        match value {
            "screen" => Self::Screen,
            "submit" => Self::Submit,
            "end" => Self::End,
            "link" => Self::Link,
            other => Self::Unknown(other.to_owned()),
        }
    }
}

impl Serialize for ReportOutcomeType {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ReportOutcomeType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(|value| Self::from(value.as_str()))
    }
}

/// `ReportFlowNotice`: shown when an [`ReportOutcomeType::End`] outcome names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportNotice {
    pub id: String,
    pub title: String,
    pub body: String,
}

/// Body of `POST /reports/flows/message/submissions` (`ReportFlowMessageSubmissionRequest`):
/// the path the reporter took, 1 to [`ReportSubmission::MAX_STEPS`] steps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportSubmission {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    /// [`ReportFlow::revision_hash`] of the flow walked.
    pub revision_hash: String,
    /// [`ReportFlow::locale`]; left out when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    pub steps: Vec<ReportStep>,
}

impl ReportSubmission {
    /// The most steps the server takes.
    pub const MAX_STEPS: usize = 16;
}

/// `ReportFlowStep`: a screen and the option chosen on it, or the checklist items ticked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportStep {
    pub screen_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option_id: Option<String>,
    /// 1 to [`ReportStep::MAX_ITEM_IDS`] ids; left out when not a checklist step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_ids: Option<Vec<String>>,
}

impl ReportStep {
    /// The most checklist items one step may carry.
    pub const MAX_ITEM_IDS: usize = 32;
}

/// Body of the legacy `POST /reports/message` (`ReportMessageRequest`): a fixed category such
/// as `other` (`MessageReportCategory`, `ReportSchemas.ts:15-33`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageReport {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    pub category: String,
}

/// `ReportResponse` (`ReportSchemas.ts:67-71`): the answer of a filed report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportResponse {
    pub report_id: Snowflake,
    /// `pending` or `resolved`.
    pub status: String,
    /// ISO 8601, as the server wrote it.
    pub reported_at: String,
}
