//! Reporting a message (Daily use spec §3.12): the flow state machine over the server's
//! screens (`fluxer_proto::models::ReportFlow`) and the modal's model ([`report_modal`]).
//!
//! As the original (`feat/moderation/components/report_flow/ReportFlowWalk.ts`,
//! `ReportFlowModal.tsx`):
//!
//! - `ReportAction::Open` fetches `GET /reports/flows/message?surface=in_app&locale=` and the
//!   walk starts at `start_screen_id`.
//! - A screen with a checklist is a checklist (Next once `min_checked` items are ticked, then
//!   its outcome, the step carrying the ticked ids in the checklist's order); else one with
//!   `next_screen_id` is an info screen (Next goes there, the step has neither option nor
//!   items; only its link options may be chosen); else a choice among its options.
//! - Outcomes: `screen` goes to `screen_id`; `submit` shows the summary ("Check your report",
//!   "Send report"), which files `POST /reports/flows/message/submissions` with the flow's
//!   `revision_hash` and `locale` and the steps; `end` finishes without a report, on notice
//!   `notice_id` or, when null, the thank-you screen; `link` opens the page (a `/report`
//!   page gets the message, `resolveLinkUrl`) and changes nothing else.
//! - Back pops the last step (restoring its ticks) from a screen or the summary.
//! - The thank-you screen offers "Block {name}" when the author is someone else, not a system
//!   user and not blocked when the report opened; the button reads "Blocked" once they are.
//!   It goes through the menus' block, which confirms first (`showBlockUserConfirmation`).
//! - Submit failures as `describeSubmitFailure`; `REPORT_FLOW_OUTDATED` and
//!   `INVALID_REPORT_FLOW_ANSWERS` start again from a fresh flow with "The report form
//!   changed. Please start again.".
//! - `ReportAction::OpenLink` opens the summary's "community guidelines" link.
//!
//! The native client's own rule (spec §17 Q14): a flow that does not parse (or an instance
//! without the endpoint), a start or `screen` outcome naming a screen that is not there, or an
//! outcome type this client does not know falls back to the legacy
//! `POST /reports/message {category: "other"}` behind the same summary.

use std::collections::{BTreeMap, BTreeSet};

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::Snowflake;
use fluxer_proto::models::{
    MessageReport, RelationshipType, ReportFlow, ReportOutcome, ReportOutcomeType, ReportStep,
    ReportSubmission,
};
use url::Url;

use crate::App;
use crate::channels::Channels;
use crate::effect::{ApiRequest, Effect, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, FriendAction, FriendSurface, ReportAction, UserAction};
use crate::ids::EffectId;
use crate::messages::Messages;
use crate::selectors::members::display_name;
use crate::session::Session;
use crate::social::Social;

/// The flow target this client reports.
pub const TARGET_MESSAGE: &str = "message";
/// The legacy report's category (spec §17 Q14).
pub const LEGACY_CATEGORY: &str = "other";

// `ReportFlowCopy.ts`, `ReportFlowSummary.tsx` and the shared descriptors.
pub const REPORT_MESSAGE: &str = msg!("Report message");
pub const SUMMARY_TITLE: &str = msg!("Check your report");
pub const SUMMARY_SUBTITLE: &str = msg!("Make sure this looks right before you send it.");
pub const DISCLAIMER_NO_LINK: &str = msg!(
    "Only report what you honestly believe breaks the rules, and please don't send the same report twice."
);
/// Followed by the [`GUIDELINES_LINK`] link and a full stop.
pub const DISCLAIMER_WITH_LINK: &str = msg!(
    "Only report what you honestly believe breaks the rules. Misusing reports goes against our"
);
pub const GUIDELINES_LINK: &str = msg!("community guidelines");
pub const SELECTED_MESSAGE: &str = msg!("Message you're reporting");
pub const YOUR_ANSWERS: &str = msg!("Your answers");
pub const SEND_REPORT: &str = msg!("Send report");
pub const REPORT_SENT: &str = msg!("Report sent");
pub const NO_REPORT_TITLE: &str = msg!("Thanks for flagging this");
pub const NO_REPORT_BODY: &str = msg!(
    "Thanks for telling us. This doesn't break our rules on its own, so we didn't send a report. If it targets someone or uses slurs, report it again and choose Abusive or harmful content."
);
pub const NO_REPORT_SHORT_BODY: &str = msg!(
    "Thanks for telling us. This doesn't break our rules on its own, so we didn't send a report."
);
pub const YOUR_OPTIONS: &str = msg!("Your options");
pub const BLOCK_DESCRIPTION: &str = msg!("Hides their messages and stops them messaging you");
pub const BLOCK: &str = msg!("Block");
pub const BLOCKED: &str = msg!("Blocked");
pub const URGENT_BANNER: &str =
    msg!("If someone is in immediate danger, contact local emergency services first.");
pub const LOAD_FAILED: &str = msg!("Couldn't load the report form.");
pub const FLOW_OUTDATED: &str = msg!("The report form changed. Please start again.");
pub const ALREADY_REPORTED: &str = msg!("You've already reported this message.");
pub const RATE_LIMITED: &str = msg!("You're sending reports too quickly. Try again later.");
pub const SUBMIT_FAILED: &str = msg!("Your report didn't go through. Try again.");
pub const NEXT: &str = msg!("Next");
pub const BACK: &str = msg!("Back");
pub const DONE: &str = msg!("Done");
pub const TRY_AGAIN: &str = msg!("Try again");

/// `APIErrorCodes` the report answers carry that `fluxer_proto::errors` does not name.
const CONFLICT: &str = "CONFLICT";
const RATE_LIMITED_CODE: &str = "RATE_LIMITED";
const ACCOUNT_VERIFICATION_REQUIRED: &str = "ACCOUNT_VERIFICATION_REQUIRED";

/// A report being made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportFlowState {
    /// The message reported.
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    /// Its author, when "Block {name}" is to be offered.
    pub block_target: Option<Snowflake>,
    pub load: ReportLoad,
    /// The flow, once the server sent it.
    pub flow: Option<Box<ReportFlow>>,
    pub walk: ReportWalk,
    /// The flow cannot be walked: the summary files the legacy report.
    pub legacy: bool,
    /// The report is on its way.
    pub submitting: bool,
    /// Why the last send failed, on the summary.
    pub submit_note: Option<String>,
    /// The failure is final: the summary offers Done instead of Send.
    pub submit_closed: bool,
    /// A one-off message (the flow changed and started again).
    pub flash: Option<String>,
    fetch: Option<EffectId>,
    submit: Option<EffectId>,
}

/// Whether the flow arrived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportLoad {
    Loading,
    Loaded,
    /// The fetch failed: "Couldn't load the report form." and Try again.
    Failed,
}

/// Where the reporter is (`ReportFlowWalk`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReportWalk {
    /// The steps taken, oldest first.
    pub steps: Vec<ReportStep>,
    /// The screen shown (or last shown, past the screens).
    pub screen_id: String,
    pub phase: ReportPhase,
    /// The ticked items of each checklist screen.
    pub drafts: BTreeMap<String, BTreeSet<String>>,
}

/// `ReportFlowPhase`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ReportPhase {
    #[default]
    Screen,
    /// "Check your report".
    Summary,
    /// An `end` outcome's notice, by id.
    Notice(String),
    /// The thank-you screen; `sent` when a report was filed.
    Thanks { sent: bool },
}

/// What the reducer reads from the rest of the store.
pub(crate) struct ReportCtx<'a> {
    pub me: Snowflake,
    pub session: &'a Session,
    pub channels: &'a Channels,
    pub messages: &'a Messages,
    pub social: &'a Social,
}

/// Sees every event of a logged-in store. Returns the events to apply after it ("Block
/// {name}").
pub(crate) fn reduce(
    report: &mut Option<ReportFlowState>,
    event: &CoreEvent,
    ctx: &ReportCtx<'_>,
    effects: &mut Effects<'_>,
) -> Vec<CoreEvent> {
    match event {
        CoreEvent::User(UserAction::Report(action)) => {
            return on_action(report, action, ctx, effects);
        }
        CoreEvent::Api(ApiResult::ReportFlow(flow)) => {
            if let Some(state) = report.as_mut().filter(|state| state.fetch.is_some()) {
                state.fetch = None;
                state.receive(flow.as_ref().clone());
            }
        }
        CoreEvent::Api(ApiResult::ReportSubmitted(_)) => {
            if let Some(state) = report.as_mut().filter(|state| state.submit.is_some()) {
                state.submit = None;
                state.submitting = false;
                if state.walk.phase == ReportPhase::Summary {
                    state.walk.phase = ReportPhase::Thanks { sent: true };
                }
            }
        }
        CoreEvent::EffectFailed { id, error } => {
            if let Some(state) = report.as_mut() {
                if state.fetch == Some(*id) {
                    state.fetch = None;
                    state.fetch_failed(error);
                } else if state.submit == Some(*id) {
                    state.submit = None;
                    state.submitting = false;
                    state.submit_failed(error, ctx, effects);
                }
            }
        }
        _ => {}
    }
    Vec::new()
}

fn on_action(
    report: &mut Option<ReportFlowState>,
    action: &ReportAction,
    ctx: &ReportCtx<'_>,
    effects: &mut Effects<'_>,
) -> Vec<CoreEvent> {
    if let ReportAction::Open {
        channel_id,
        message_id,
    } = action
    {
        // Try again: the same message whose flow did not load.
        if let Some(state) = report.as_mut().filter(|state| {
            state.channel_id == *channel_id
                && state.message_id == *message_id
                && state.load == ReportLoad::Failed
        }) {
            state.load = ReportLoad::Loading;
            state.fetch = Some(fetch_flow(ctx.session, effects));
            return Vec::new();
        }
        *report = Some(ReportFlowState::open(
            *channel_id,
            *message_id,
            ctx,
            effects,
        ));
        return Vec::new();
    }
    let Some(state) = report.as_mut() else {
        return Vec::new();
    };
    state.flash = None;
    match action {
        ReportAction::Open { .. } => {}
        ReportAction::Close => *report = None,
        ReportAction::Choose(option) => state.choose(option, ctx, effects),
        ReportAction::ToggleItem(item) => state.toggle(item),
        ReportAction::Next => state.next(),
        ReportAction::Back => state.back(),
        ReportAction::Submit => state.submit(effects),
        ReportAction::OpenLink => {
            if let Some(url) = state
                .flow
                .as_ref()
                .and_then(|flow| flow.guidelines_url.as_deref())
                .and_then(web_url)
            {
                effects.push(Effect::OpenUrl(url));
            }
        }
        ReportAction::BlockAuthor => {
            if let Some(user) = state.block_target {
                return vec![CoreEvent::User(block(user))];
            }
        }
    }
    Vec::new()
}

/// `GET /reports/flows/message?surface=in_app&locale=`.
fn fetch_flow(session: &Session, effects: &mut Effects<'_>) -> EffectId {
    effects.api(ApiRequest::FetchReportFlow {
        target: TARGET_MESSAGE.to_owned(),
        locale: Some(locale(session)),
    })
}

/// The account's locale, English (US) until the settings say otherwise.
pub(crate) fn locale(session: &Session) -> String {
    session
        .user_settings
        .as_ref()
        .and_then(|settings| settings.locale())
        .filter(|locale| !locale.is_empty())
        .unwrap_or("en-US")
        .to_owned()
}

/// The block the thank-you screen's button asks for, as the menus' (it confirms first).
fn block(user: Snowflake) -> UserAction {
    UserAction::Friend {
        action: FriendAction::Block(user),
        surface: FriendSurface::Menu,
        confirmed: false,
    }
}

impl ReportFlowState {
    fn open(
        channel_id: Snowflake,
        message_id: Snowflake,
        ctx: &ReportCtx<'_>,
        effects: &mut Effects<'_>,
    ) -> Self {
        // `getReportedUser`, decided once as the original's `useState`.
        let author = ctx
            .messages
            .by_channel
            .get(&channel_id)
            .and_then(|channel| channel.items.get(&message_id))
            .map(|record| &record.message.author);
        let block_target = author
            .filter(|author| author.id != ctx.me && !author.system)
            .filter(|author| {
                ctx.social
                    .relationship(author.id)
                    .is_none_or(|relationship| relationship.r#type != RelationshipType::Blocked)
            })
            .map(|author| author.id);
        Self {
            channel_id,
            message_id,
            block_target,
            load: ReportLoad::Loading,
            flow: None,
            walk: ReportWalk::default(),
            legacy: false,
            submitting: false,
            submit_note: None,
            submit_closed: false,
            flash: None,
            fetch: Some(fetch_flow(ctx.session, effects)),
            submit: None,
        }
    }

    /// The flow arrived: start the walk, unless it is the same flow as before.
    fn receive(&mut self, flow: ReportFlow) {
        let same = self
            .flow
            .as_ref()
            .is_some_and(|known| known.revision_hash == flow.revision_hash);
        self.load = ReportLoad::Loaded;
        if !same {
            self.walk = ReportWalk {
                screen_id: flow.start_screen_id.clone(),
                ..ReportWalk::default()
            };
            self.submit_note = None;
            self.submit_closed = false;
            self.legacy = false;
            if flow.screen(&flow.start_screen_id).is_none() {
                self.fall_back("the start screen is missing");
            }
        }
        self.flow = Some(Box::new(flow));
    }

    fn fetch_failed(&mut self, error: &CoreError) {
        let unreadable = matches!(
            error,
            CoreError::Decode(_)
                | CoreError::Http {
                    status: 404 | 405,
                    ..
                }
        );
        if unreadable {
            self.load = ReportLoad::Loaded;
            self.fall_back("the flow cannot be read");
        } else {
            self.load = ReportLoad::Failed;
        }
    }

    /// Falls back to the legacy report from where the walk is.
    fn fall_back(&mut self, why: &str) {
        tracing::warn!(
            why,
            "the report flow cannot be followed; using the legacy report"
        );
        self.legacy = true;
        self.walk.phase = ReportPhase::Summary;
    }

    fn walking(&self) -> bool {
        self.load == ReportLoad::Loaded && !self.legacy && self.walk.phase == ReportPhase::Screen
    }

    fn choose(&mut self, option_id: &str, ctx: &ReportCtx<'_>, effects: &mut Effects<'_>) {
        if !self.walking() {
            return;
        }
        let Some(flow) = self.flow.as_deref() else {
            return;
        };
        let Some(screen) = flow.screen(&self.walk.screen_id) else {
            return;
        };
        let Some(option) = screen.options.iter().find(|option| option.id == option_id) else {
            return;
        };
        if option.outcome.r#type == ReportOutcomeType::Link {
            if let Some(url) = option.outcome.url.as_deref().and_then(web_url) {
                effects.push(Effect::OpenUrl(self.resolve_link(url, ctx)));
            }
            return;
        }
        if screen.checklist.is_some() || screen.is_info() {
            return;
        }
        let step = ReportStep {
            screen_id: screen.id.clone(),
            option_id: Some(option.id.clone()),
            item_ids: None,
        };
        let outcome = option.outcome.clone();
        self.apply_outcome(step, &outcome);
    }

    fn toggle(&mut self, item_id: &str) {
        if !self.walking() {
            return;
        }
        let Some(screen) = self
            .flow
            .as_deref()
            .and_then(|flow| flow.screen(&self.walk.screen_id))
        else {
            return;
        };
        let known = screen
            .checklist
            .as_ref()
            .is_some_and(|checklist| checklist.items.iter().any(|item| item.id == item_id));
        if !known {
            return;
        }
        let ticked = self.walk.drafts.entry(screen.id.clone()).or_default();
        if !ticked.remove(item_id) {
            ticked.insert(item_id.to_owned());
        }
    }

    fn next(&mut self) {
        if !self.walking() {
            return;
        }
        let Some(screen) = self
            .flow
            .as_deref()
            .and_then(|flow| flow.screen(&self.walk.screen_id))
            .cloned()
        else {
            return;
        };
        if let Some(checklist) = &screen.checklist {
            if !self.can_continue() {
                return;
            }
            let ticked = self
                .walk
                .drafts
                .get(&screen.id)
                .cloned()
                .unwrap_or_default();
            let item_ids: Vec<String> = checklist
                .items
                .iter()
                .filter(|item| ticked.contains(&item.id))
                .map(|item| item.id.clone())
                .take(ReportStep::MAX_ITEM_IDS)
                .collect();
            let step = ReportStep {
                screen_id: screen.id.clone(),
                option_id: None,
                item_ids: Some(item_ids),
            };
            self.apply_outcome(step, &checklist.outcome);
        } else if let Some(next) = &screen.next_screen_id {
            if self
                .flow
                .as_deref()
                .and_then(|flow| flow.screen(next))
                .is_none()
            {
                self.fall_back("an info screen leads to a missing screen");
                return;
            }
            self.walk.steps.push(ReportStep {
                screen_id: screen.id.clone(),
                option_id: None,
                item_ids: None,
            });
            self.walk.screen_id.clone_from(next);
        }
    }

    /// `canContinueReportFlowChecklist`.
    fn can_continue(&self) -> bool {
        let Some(checklist) = self
            .flow
            .as_deref()
            .and_then(|flow| flow.screen(&self.walk.screen_id))
            .and_then(|screen| screen.checklist.as_ref())
        else {
            return false;
        };
        let ticked = self
            .walk
            .drafts
            .get(&self.walk.screen_id)
            .map_or(0, BTreeSet::len);
        u32::try_from(ticked).unwrap_or(u32::MAX) >= checklist.min_checked
    }

    /// `applyOutcome`, with the legacy fallback for what cannot be followed.
    fn apply_outcome(&mut self, step: ReportStep, outcome: &ReportOutcome) {
        match &outcome.r#type {
            ReportOutcomeType::Screen => {
                let Some(target) = outcome.screen_id.clone() else {
                    return;
                };
                if self
                    .flow
                    .as_deref()
                    .and_then(|flow| flow.screen(&target))
                    .is_none()
                {
                    self.fall_back("an outcome names a missing screen");
                    return;
                }
                self.walk.steps.push(step);
                self.walk.screen_id = target;
            }
            ReportOutcomeType::Submit => {
                self.walk.steps.push(step);
                self.walk.phase = ReportPhase::Summary;
            }
            ReportOutcomeType::End => {
                let notice = outcome.notice_id.as_deref().filter(|notice| {
                    self.flow
                        .as_deref()
                        .is_some_and(|flow| flow.notice(notice).is_some())
                });
                self.walk.phase = match notice {
                    Some(notice) => ReportPhase::Notice(notice.to_owned()),
                    None => ReportPhase::Thanks { sent: false },
                };
            }
            // A checklist leading to a link: nothing, as the original.
            ReportOutcomeType::Link => {}
            ReportOutcomeType::Unknown(kind) => {
                tracing::warn!(kind, "unknown report outcome type");
                self.fall_back("an unknown outcome type");
            }
        }
    }

    /// `backReportFlowWalk`; from the legacy summary, back to the walk where it stopped.
    fn back(&mut self) {
        if self.submitting {
            return;
        }
        self.submit_note = None;
        self.submit_closed = false;
        if self.legacy {
            let on_a_screen = self
                .flow
                .as_deref()
                .is_some_and(|flow| flow.screen(&self.walk.screen_id).is_some());
            if on_a_screen && self.walk.phase == ReportPhase::Summary {
                self.legacy = false;
                self.walk.phase = ReportPhase::Screen;
            }
            return;
        }
        if !matches!(self.walk.phase, ReportPhase::Screen | ReportPhase::Summary) {
            return;
        }
        let Some(last) = self.walk.steps.pop() else {
            return;
        };
        if let Some(items) = &last.item_ids {
            self.walk
                .drafts
                .insert(last.screen_id.clone(), items.iter().cloned().collect());
        }
        self.walk.screen_id = last.screen_id;
        self.walk.phase = ReportPhase::Screen;
    }

    fn submit(&mut self, effects: &mut Effects<'_>) {
        if self.walk.phase != ReportPhase::Summary || self.submitting || self.submit_closed {
            return;
        }
        self.submit_note = None;
        let request = if self.legacy {
            ApiRequest::ReportMessageLegacy(MessageReport {
                channel_id: self.channel_id,
                message_id: self.message_id,
                category: LEGACY_CATEGORY.to_owned(),
            })
        } else {
            let Some(flow) = self.flow.as_deref() else {
                return;
            };
            ApiRequest::SubmitMessageReport(Box::new(ReportSubmission {
                channel_id: self.channel_id,
                message_id: self.message_id,
                revision_hash: flow.revision_hash.clone(),
                locale: Some(flow.locale.clone()).filter(|locale| !locale.is_empty()),
                steps: self
                    .walk
                    .steps
                    .iter()
                    .take(ReportSubmission::MAX_STEPS)
                    .cloned()
                    .collect(),
            }))
        };
        self.submitting = true;
        self.submit = Some(effects.api(request));
    }

    /// `describeSubmitFailure` and `isTerminalSubmitFailure`.
    fn submit_failed(&mut self, error: &CoreError, ctx: &ReportCtx<'_>, effects: &mut Effects<'_>) {
        use fluxer_proto::errors::{
            INVALID_REPORT_FLOW_ANSWERS, REPORT_BANNED, REPORT_EMAIL_VERIFICATION_REQUIRED,
            REPORT_FLOW_OUTDATED, UNCLAIMED_ACCOUNT_CANNOT_SUBMIT_REPORTS, UNKNOWN_MESSAGE,
            UNKNOWN_USER,
        };
        let (status, code, message) = match error {
            CoreError::Http {
                status,
                code,
                message,
            } => (Some(*status), code.as_deref(), Some(message.as_str())),
            CoreError::RateLimited { .. } => (Some(429), None, None),
            _ => (None, None, None),
        };
        let code = code.unwrap_or_default();
        if !self.legacy && (code == REPORT_FLOW_OUTDATED || code == INVALID_REPORT_FLOW_ANSWERS) {
            // Start again from the flow as it is now.
            self.flow = None;
            self.load = ReportLoad::Loading;
            self.walk = ReportWalk::default();
            self.flash = Some(t(FLOW_OUTDATED).to_owned());
            self.fetch = Some(fetch_flow(ctx.session, effects));
            return;
        }
        let cannot_report = code.starts_with("CANNOT_REPORT_");
        let terminal =
            code == CONFLICT || code == UNKNOWN_MESSAGE || code == UNKNOWN_USER || cannot_report;
        let server_text = cannot_report
            || [
                REPORT_BANNED,
                REPORT_EMAIL_VERIFICATION_REQUIRED,
                UNCLAIMED_ACCOUNT_CANNOT_SUBMIT_REPORTS,
                ACCOUNT_VERIFICATION_REQUIRED,
                UNKNOWN_MESSAGE,
                UNKNOWN_USER,
            ]
            .contains(&code);
        let note = if code == CONFLICT {
            t(ALREADY_REPORTED)
        } else if code == RATE_LIMITED_CODE || status == Some(429) {
            t(RATE_LIMITED)
        } else if server_text {
            message
                .filter(|text| !text.trim().is_empty())
                .unwrap_or_else(|| t(SUBMIT_FAILED))
        } else {
            t(SUBMIT_FAILED)
        };
        self.submit_closed = terminal;
        self.submit_note = Some(note.to_owned());
    }

    /// `resolveLinkUrl`: a `/report` page gets the message to report.
    fn resolve_link(&self, mut url: Url, ctx: &ReportCtx<'_>) -> Url {
        if !url.path().trim_end_matches('/').ends_with("/report") {
            return url;
        }
        let guild_id = ctx
            .channels
            .by_id
            .get(&self.channel_id)
            .and_then(|channel| channel.guild_id);
        let link = message_link(ctx.session, guild_id, self.channel_id, self.message_id);
        let kept: Vec<(String, String)> = url
            .query_pairs()
            .filter(|(key, _)| key != "type" && key != "message_link")
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
        url.query_pairs_mut()
            .clear()
            .extend_pairs(kept)
            .append_pair("type", "message")
            .append_pair("message_link", &link);
        url
    }
}

/// `buildMessageJumpLink`, written as `chat::actions::message_link` writes it.
fn message_link(
    session: &Session,
    guild_id: Option<Snowflake>,
    channel_id: Snowflake,
    message_id: Snowflake,
) -> String {
    let base = session
        .endpoints
        .as_ref()
        .map_or(session.instance.as_str(), |endpoints| {
            endpoints.webapp.as_str()
        })
        .trim_end_matches('/');
    let guild = guild_id.map_or_else(|| "@me".to_owned(), |guild| guild.to_string());
    format!("{base}/channels/{guild}/{channel_id}/{message_id}")
}

/// A web link the server sent, or `None` (nothing else is opened).
fn web_url(text: &str) -> Option<Url> {
    Url::parse(text)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
}

/// The report modal, as it is to be drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportModalModel {
    pub title: String,
    pub subtitle: Option<String>,
    pub body: ReportBody,
    /// The safety banner of urgent screens and urgent summaries.
    pub urgent_banner: Option<&'static str>,
    /// The footer's Back.
    pub back: bool,
    /// Next, and whether it is enabled.
    pub next: Option<bool>,
    /// "Send report" on the summary.
    pub submit_label: Option<&'static str>,
    /// The report is on its way (the send button spins).
    pub submitting: bool,
    /// Why the last send failed.
    pub submit_note: Option<String>,
    /// "Done" (after the end, or after a final refusal).
    pub done_label: Option<&'static str>,
    /// "Try again" after a failed load.
    pub retry_label: Option<&'static str>,
    /// A one-off message to show as a toast.
    pub flash: Option<String>,
}

/// The modal's body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReportBody {
    Loading,
    LoadFailed {
        text: &'static str,
    },
    Screen {
        /// The first screen shows the reported message above its options.
        preview: bool,
        options_heading: Option<String>,
        options: Vec<ReportOptionView>,
        checklist: Option<Vec<ReportItemView>>,
    },
    /// "Check your report".
    Summary {
        /// The good-faith statement; followed by the guidelines link when the instance has
        /// one.
        disclaimer: &'static str,
        guidelines: Option<String>,
        preview_heading: &'static str,
        answers_heading: &'static str,
        /// The labels of the answers given, in order (`getReportFlowAnswerLabels`).
        answers: Vec<String>,
    },
    Notice {
        title: String,
        body: String,
    },
    Thanks {
        body: String,
        block: Option<BlockOffer>,
    },
}

/// An option row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportOptionView {
    pub id: String,
    pub label: String,
    /// Opens a page (the external-link icon) instead of going on (the caret).
    pub link: bool,
}

/// A checklist item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportItemView {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
    pub checked: bool,
}

/// "Your options" on the thank-you screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockOffer {
    pub heading: &'static str,
    /// "Block {name}".
    pub title: String,
    pub description: &'static str,
    /// "Block", or "Blocked" (disabled) once they are.
    pub button: &'static str,
    pub blocked: bool,
}

/// The block "Block {name}" asks for, while it is offered and the author is not blocked yet.
#[must_use]
pub fn block_action(app: &App) -> Option<UserAction> {
    let state = app.report.as_ref()?;
    let user = state.block_target?;
    (!is_blocked(app, user)).then(|| block(user))
}

fn is_blocked(app: &App, user: Snowflake) -> bool {
    app.social
        .relationship(user)
        .is_some_and(|relationship| relationship.r#type == RelationshipType::Blocked)
}

/// The report modal; `None` while no report is open.
#[must_use]
pub fn report_modal(app: &App) -> Option<ReportModalModel> {
    let state = app.report.as_ref()?;
    let mut model = ReportModalModel {
        title: t(REPORT_MESSAGE).to_owned(),
        subtitle: None,
        body: ReportBody::Loading,
        urgent_banner: None,
        back: false,
        next: None,
        submit_label: None,
        submitting: state.submitting,
        submit_note: None,
        done_label: None,
        retry_label: None,
        flash: state.flash.clone(),
    };
    match state.load {
        ReportLoad::Loading => return Some(model),
        ReportLoad::Failed => {
            model.body = ReportBody::LoadFailed {
                text: t(LOAD_FAILED),
            };
            model.retry_label = Some(t(TRY_AGAIN));
            return Some(model);
        }
        ReportLoad::Loaded => {}
    }
    let flow = state.flow.as_deref();
    match &state.walk.phase {
        ReportPhase::Screen => screen_model(state, flow, &mut model),
        ReportPhase::Summary => {
            model.title = t(SUMMARY_TITLE).to_owned();
            model.subtitle = Some(t(SUMMARY_SUBTITLE).to_owned());
            model.back = if state.legacy {
                flow.is_some_and(|flow| flow.screen(&state.walk.screen_id).is_some())
            } else {
                !state.walk.steps.is_empty()
            };
            let urgent = flow.is_some_and(|flow| {
                state.walk.steps.iter().any(|step| {
                    flow.screen(&step.screen_id)
                        .is_some_and(|screen| screen.urgent)
                })
            });
            model.urgent_banner = urgent.then(|| t(URGENT_BANNER));
            let guidelines = flow.and_then(|flow| flow.guidelines_url.clone());
            model.body = ReportBody::Summary {
                disclaimer: t(if guidelines.is_some() {
                    DISCLAIMER_WITH_LINK
                } else {
                    DISCLAIMER_NO_LINK
                }),
                guidelines,
                preview_heading: t(SELECTED_MESSAGE),
                answers_heading: t(YOUR_ANSWERS),
                answers: flow.map_or_else(Vec::new, |flow| answer_labels(flow, &state.walk.steps)),
            };
            model.submit_note.clone_from(&state.submit_note);
            if state.submit_closed {
                model.done_label = Some(t(DONE));
            } else {
                model.submit_label = Some(t(SEND_REPORT));
            }
        }
        ReportPhase::Notice(id) => {
            if let Some(notice) = flow.and_then(|flow| flow.notice(id)) {
                model.title.clone_from(&notice.title);
                model.body = ReportBody::Notice {
                    title: notice.title.clone(),
                    body: notice.body.clone(),
                };
            }
            model.done_label = Some(t(DONE));
        }
        ReportPhase::Thanks { sent } => {
            model.title = t(if *sent { REPORT_SENT } else { NO_REPORT_TITLE }).to_owned();
            let ended_on_start =
                flow.is_some_and(|flow| flow.start_screen_id == state.walk.screen_id);
            let body = if *sent {
                tf!(
                    msg!(
                        "The {productName} safety team will review your report. We won't reveal that it came from you."
                    ),
                    productName = crate::selectors::profile::PRODUCT_NAME
                )
            } else if ended_on_start {
                t(NO_REPORT_BODY).to_owned()
            } else {
                t(NO_REPORT_SHORT_BODY).to_owned()
            };
            let block = state.block_target.map(|user| {
                let guild = app
                    .channels
                    .by_id
                    .get(&state.channel_id)
                    .and_then(|channel| channel.guild_id);
                let blocked = is_blocked(app, user);
                BlockOffer {
                    heading: t(YOUR_OPTIONS),
                    title: tf!(msg!("Block {name}"), name = display_name(app, user, guild)),
                    description: t(BLOCK_DESCRIPTION),
                    button: t(if blocked { BLOCKED } else { BLOCK }),
                    blocked,
                }
            });
            model.body = ReportBody::Thanks { body, block };
            model.done_label = Some(t(DONE));
        }
    }
    Some(model)
}

/// The model of the screen the walk is on.
fn screen_model(state: &ReportFlowState, flow: Option<&ReportFlow>, model: &mut ReportModalModel) {
    let Some(screen) = flow.and_then(|flow| flow.screen(&state.walk.screen_id)) else {
        return;
    };
    model.title.clone_from(&screen.title);
    model.subtitle.clone_from(&screen.subtitle);
    model.urgent_banner = screen.urgent.then(|| t(URGENT_BANNER));
    model.back = !state.walk.steps.is_empty();
    let ticked = state.walk.drafts.get(&screen.id);
    let checklist = screen.checklist.as_ref().map(|checklist| {
        checklist
            .items
            .iter()
            .map(|item| ReportItemView {
                id: item.id.clone(),
                label: item.label.clone(),
                description: item.description.clone(),
                checked: ticked.is_some_and(|ticked| ticked.contains(&item.id)),
            })
            .collect()
    });
    if screen.checklist.is_some() {
        model.next = Some(state.can_continue());
    } else if screen.is_info() {
        model.next = Some(true);
    }
    let is_start =
        state.walk.steps.is_empty() && flow.is_some_and(|flow| flow.start_screen_id == screen.id);
    let options = if screen.checklist.is_some() {
        Vec::new()
    } else {
        screen
            .options
            .iter()
            .map(|option| ReportOptionView {
                id: option.id.clone(),
                label: option.label.clone(),
                link: option.outcome.r#type == ReportOutcomeType::Link,
            })
            .collect()
    };
    model.body = ReportBody::Screen {
        preview: is_start,
        options_heading: screen.options_heading.clone(),
        options,
        checklist,
    };
}

/// `getReportFlowAnswerLabels`.
fn answer_labels(flow: &ReportFlow, steps: &[ReportStep]) -> Vec<String> {
    let mut labels = Vec::new();
    for step in steps {
        let Some(screen) = flow.screen(&step.screen_id) else {
            continue;
        };
        if let Some(option_id) = &step.option_id {
            if let Some(option) = screen.options.iter().find(|option| &option.id == option_id) {
                labels.push(option.label.clone());
            }
            continue;
        }
        if let (Some(items), Some(checklist)) = (&step.item_ids, &screen.checklist) {
            labels.extend(
                checklist
                    .items
                    .iter()
                    .filter(|item| items.contains(&item.id))
                    .map(|item| item.label.clone()),
            );
        }
    }
    labels
}
