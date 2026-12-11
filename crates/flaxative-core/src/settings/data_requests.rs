//! "Export my data" and "Delete my messages" (Settings plan Task 17; spec §9.3, §9.4).
//!
//! - **The export's status** (`T/privacy_safety_tab/DataExportTab.tsx:24,88-171`): while the
//!   Privacy page is open, the latest export is asked for (`GET /users/@me/harvest/latest`)
//!   on opening, after a request, and every [`POLL_INTERVAL`] while it is pending or
//!   processing; never while the page is closed. This instance sends no email, so the page
//!   shows the status line ([`export_status`]) and "Download export", which asks for the
//!   link and opens it in the browser at once ([`Effect::OpenUrl`]): the link is never kept.
//! - **The wizard** (`data_request_modal/DataRequestModal.tsx:54-56,436-556`): the original's
//!   five steps, of which [`Wizard::visible_steps`] are shown (kinds and communities for a
//!   custom scope, communities only while they are included, "when" for a deletion or a
//!   custom export), with its two checks (one kind at least, start before end). The confirm
//!   step's "Request export" sends the export (no filter for "Everything"); its "Delete
//!   messages" sends the deletion through the identity check
//!   ([`admin::sudo`](crate::admin::sudo)), and nothing is sent before it. The filter is the
//!   original's `buildFilter` ([`Wizard::filter`]). The draft lives in the open wizard only
//!   and its `Debug` is its name.

use std::fmt;
use std::time::Duration;

use flaxative_i18n::{msg, t};
use fluxer_proto::models::data_requests::{
    FilterScope, GuildFilterMode, Harvest, HarvestStatus, MessageFilter,
};
use fluxer_proto::{Snowflake, Timestamp};
use secrecy::ExposeSecret;
use url::Url;

use super::{Private, SettingsAction, UserSettingsState};
use crate::admin::Admin;
use crate::admin::sudo::{self, SudoOutcome};
use crate::effect::{ApiRequest, Effect, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, SettingsTab, UserAction};
use crate::ids::{EffectId, TimerId};
use crate::ui::UiState;

/// How often the latest export is asked for while it runs (`HARVEST_POLL_INTERVAL_MS`,
/// `DataExportTab.tsx:24`).
pub const POLL_INTERVAL: Duration = Duration::from_secs(10);

/// `DataExportTab.tsx:27` (`DOWNLOAD_FAILED_DESCRIPTOR`).
pub const DOWNLOAD_FAILED: &str = msg!("Could not download your data export");
/// `DataRequestModal.tsx:71` (`EXPORT_SUCCESS_IN_APP_DESCRIPTOR`: no email reaches the
/// account on this instance).
pub const EXPORT_REQUESTED: &str = msg!(
    "We'll process this as soon as possible. Check back here to download your archive when it's ready."
);
/// `DataRequestModal.tsx:76` (`DELETE_SUCCESS_DESCRIPTORS.dm`: direct messages are on).
pub const DELETION_REQUESTED: &str =
    msg!("We'll process this as soon as possible. You'll get a DM from us when it's done.");

/// Which of the two the wizard builds (`DataRequestVariant`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RequestKind {
    Export,
    Delete,
}

/// The first step's choice (`ScopeValue`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    /// Export: "Everything".
    Everything,
    /// Export: "Custom selection".
    Custom,
    /// Delete: "Choose what to include".
    Selected,
    /// Delete: "Only places I can't access anymore".
    InaccessibleOnly,
}

/// The two scopes of `kind`, the default first (`getVariantConfig`).
#[must_use]
pub const fn scope_choices(kind: RequestKind) -> [Scope; 2] {
    match kind {
        RequestKind::Export => [Scope::Everything, Scope::Custom],
        RequestKind::Delete => [Scope::Selected, Scope::InaccessibleOnly],
    }
}

/// A step of the wizard (`Step`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Step {
    Scope,
    Kinds,
    Communities,
    When,
    Confirm,
}

impl Step {
    /// Every step in order (`STEP_ORDER`).
    pub const ORDER: [Self; 5] = [
        Self::Scope,
        Self::Kinds,
        Self::Communities,
        Self::When,
        Self::Confirm,
    ];
}

/// A switch of the kinds step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// "Open DMs".
    Dms,
    /// "Closed DMs".
    ClosedDms,
    /// "Group DMs".
    GroupDms,
    /// "Communities".
    Communities,
}

impl Kind {
    /// The switches in the original's order.
    pub const ALL: [Self; 4] = [
        Self::Dms,
        Self::ClosedDms,
        Self::GroupDms,
        Self::Communities,
    ];
}

/// The "when" step's choice (`DateMode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DateMode {
    /// "All time".
    #[default]
    AllTime,
    /// "Custom range".
    Custom,
}

/// The open wizard: the draft of a filter. Its `Debug` is its name only (spec §13.1).
#[expect(
    clippy::struct_excessive_bools,
    reason = "the original's four kind switches"
)]
#[derive(Clone, PartialEq, Eq)]
pub struct Wizard {
    pub kind: RequestKind,
    pub step: Step,
    pub scope: Scope,
    pub include_dms: bool,
    pub include_dms_closed: bool,
    pub include_group_dms: bool,
    pub include_guilds: bool,
    pub guild_filter_mode: GuildFilterMode,
    /// The communities kept out in [`GuildFilterMode::Exclude`], in the order chosen.
    pub excluded_guild_ids: Vec<Snowflake>,
    /// The communities kept in [`GuildFilterMode::IncludeOnly`], in the order chosen.
    pub included_guild_ids: Vec<Snowflake>,
    pub date_mode: DateMode,
    /// Inclusive.
    pub start: Option<Timestamp>,
    /// Exclusive.
    pub end: Option<Timestamp>,
    submitting: bool,
}

impl fmt::Debug for Wizard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Wizard")
    }
}

impl Wizard {
    /// The wizard as it opens: the default scope, every kind, every community, all time.
    #[must_use]
    pub fn new(kind: RequestKind) -> Self {
        Self {
            kind,
            step: Step::Scope,
            scope: scope_choices(kind)[0],
            include_dms: true,
            include_dms_closed: true,
            include_group_dms: true,
            include_guilds: true,
            guild_filter_mode: GuildFilterMode::Exclude,
            excluded_guild_ids: Vec::new(),
            included_guild_ids: Vec::new(),
            date_mode: DateMode::AllTime,
            start: None,
            end: None,
            submitting: false,
        }
    }

    /// The scope picks what to include (`isCustomScope`): "Custom selection" or "Choose what
    /// to include".
    #[must_use]
    pub fn is_custom_scope(&self) -> bool {
        matches!(self.scope, Scope::Custom | Scope::Selected)
    }

    /// The steps shown, in order (`visibleSteps`).
    #[must_use]
    pub fn visible_steps(&self) -> Vec<Step> {
        Step::ORDER
            .into_iter()
            .filter(|step| self.shows(*step))
            .collect()
    }

    fn shows(&self, step: Step) -> bool {
        let custom = self.is_custom_scope();
        match step {
            Step::Scope | Step::Confirm => true,
            Step::Kinds => custom,
            Step::Communities => custom && self.include_guilds,
            Step::When => custom || self.kind == RequestKind::Delete,
        }
    }

    /// "Pick at least one kind of conversation to include." (`DataRequestModal.tsx:229`).
    #[must_use]
    pub fn needs_inclusion(&self) -> bool {
        self.is_custom_scope()
            && !self.include_dms
            && !self.include_dms_closed
            && !self.include_group_dms
            && !self.include_guilds
    }

    /// "Start date must be earlier than end date." (`DataRequestModal.tsx:233`).
    #[must_use]
    pub fn date_range_error(&self) -> bool {
        self.date_mode == DateMode::Custom
            && matches!((self.start, self.end), (Some(start), Some(end)) if start >= end)
    }

    /// The current step's button is enabled (`canContinue`).
    #[must_use]
    pub fn can_continue(&self) -> bool {
        match self.step {
            Step::Scope | Step::Communities => true,
            Step::Kinds => !self.needs_inclusion(),
            Step::When => !self.date_range_error(),
            Step::Confirm => !self.submitting,
        }
    }

    /// The request is on its way.
    #[must_use]
    pub fn submitting(&self) -> bool {
        self.submitting
    }

    /// Whether `guild_id` is chosen in the current community filter's list.
    #[must_use]
    pub fn guild_chosen(&self, guild_id: Snowflake) -> bool {
        self.guild_list().contains(&guild_id)
    }

    fn guild_list(&self) -> &Vec<Snowflake> {
        match self.guild_filter_mode {
            GuildFilterMode::Exclude => &self.excluded_guild_ids,
            GuildFilterMode::IncludeOnly => &self.included_guild_ids,
        }
    }

    /// The filter of `scope` (`buildFilter`, `DataRequestModal.tsx:504-518`).
    #[must_use]
    pub fn filter(&self, scope: FilterScope) -> MessageFilter {
        let selected = scope == FilterScope::Selected;
        let guilds_active = selected && self.include_guilds;
        let custom_dates = self.date_mode == DateMode::Custom;
        MessageFilter {
            scope,
            include_dms: selected && self.include_dms,
            include_dms_closed: selected && self.include_dms_closed,
            include_group_dms: selected && self.include_group_dms,
            include_guilds: !selected || self.include_guilds,
            guild_filter_mode: self.guild_filter_mode,
            excluded_guild_ids: if guilds_active
                && self.guild_filter_mode == GuildFilterMode::Exclude
            {
                self.excluded_guild_ids.clone()
            } else {
                Vec::new()
            },
            included_guild_ids: if guilds_active
                && self.guild_filter_mode == GuildFilterMode::IncludeOnly
            {
                self.included_guild_ids.clone()
            } else {
                Vec::new()
            },
            start_date: self.start.filter(|_| custom_dates),
            end_date: self.end.filter(|_| custom_dates),
        }
    }

    /// The request the confirm step sends (`handleSubmit`): the plain export for
    /// "Everything", the filtered export for a custom one, the deletion otherwise.
    #[must_use]
    pub fn request(&self) -> ApiRequest {
        match (self.kind, self.scope) {
            (RequestKind::Export, Scope::Everything) => ApiRequest::RequestHarvest { filter: None },
            (RequestKind::Export, _) => ApiRequest::RequestHarvest {
                filter: Some(Box::new(self.filter(FilterScope::Selected))),
            },
            (RequestKind::Delete, scope) => ApiRequest::BulkDeleteMyMessages {
                filter: Box::new(self.filter(if scope == Scope::InaccessibleOnly {
                    FilterScope::InaccessibleOnly
                } else {
                    FilterScope::Selected
                })),
                sudo: None,
            },
        }
    }

    fn step_by(&mut self, forward: bool) {
        let steps = self.visible_steps();
        let order = |step: Step| Step::ORDER.iter().position(|s| *s == step).unwrap_or(0);
        let here = order(self.step);
        let next = if forward {
            steps.iter().find(|step| order(**step) > here)
        } else {
            steps.iter().rev().find(|step| order(**step) < here)
        };
        if let Some(next) = next {
            self.step = *next;
        }
    }
}

/// The export's status line at `now` (`DataExportStatus`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportStatus {
    /// "Your export from {requestedAt} is being prepared ({progress}%)."
    InProgress { percent: u8 },
    /// "Your export from {requestedAt} failed. You can request a new one."
    Failed,
    /// "Your export from {requestedAt} has expired. You can request a new one." (also a
    /// status this client does not know, as the original).
    Expired,
    /// "Your export from {requestedAt} is ready." with "The download expires on
    /// {expiresAt}." when the server says, and "Download export".
    Ready { expires_at: Option<Timestamp> },
}

/// The status line of `harvest` at `now`.
#[must_use]
pub fn export_status(harvest: &Harvest, now: Timestamp) -> ExportStatus {
    match harvest.status {
        HarvestStatus::Pending | HarvestStatus::Processing => ExportStatus::InProgress {
            percent: percent(harvest.progress_percent),
        },
        HarvestStatus::Failed => ExportStatus::Failed,
        HarvestStatus::Completed if harvest.expires_at.is_none_or(|end| end > now) => {
            ExportStatus::Ready {
                expires_at: harvest.expires_at,
            }
        }
        HarvestStatus::Completed | HarvestStatus::Unknown(_) => ExportStatus::Expired,
    }
}

/// `Math.round` of a percentage, kept within 0–100.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0-100 first"
)]
fn percent(value: f64) -> u8 {
    if value.is_nan() {
        return 0;
    }
    (value + 0.5).floor().clamp(0.0, 100.0) as u8
}

/// The export part of the page as shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportRow {
    /// The status line, when there was ever an export.
    pub status: Option<ExportStatus>,
    /// When the export shown was asked for.
    pub requested_at: Option<Timestamp>,
    /// "Export my data" is enabled: no export runs and none is being asked for.
    pub can_request: bool,
    /// The link is being asked for.
    pub downloading: bool,
}

/// The export and the wizard ([`UserSettingsState::data_requests`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DataRequests {
    /// The latest export, as last asked for.
    pub latest: Option<Harvest>,
    /// The open wizard.
    pub wizard: Option<Wizard>,
    page_open: bool,
    fetch: Option<EffectId>,
    poll: Option<TimerId>,
    download: Option<EffectId>,
    export_request: Option<EffectId>,
}

impl DataRequests {
    /// The export part of the page at `now`.
    #[must_use]
    pub fn export_row(&self, now: Timestamp) -> ExportRow {
        let running = self
            .latest
            .as_ref()
            .is_some_and(|harvest| harvest.status.is_in_progress());
        ExportRow {
            status: self
                .latest
                .as_ref()
                .map(|harvest| export_status(harvest, now)),
            requested_at: self.latest.as_ref().map(|harvest| harvest.created_at),
            can_request: !running && self.export_request.is_none(),
            downloading: self.download.is_some(),
        }
    }

    fn fetch_latest(&mut self, effects: &mut Effects<'_>) {
        if self.fetch.is_none() {
            self.poll = None;
            self.fetch = Some(effects.api(ApiRequest::FetchLatestHarvest));
        }
    }
}

/// Something done in the export part of the page or in the wizard, carried by
/// [`SettingsAction::DataRequest`](super::SettingsAction::DataRequest). What names a
/// community or a date travels in [`Private`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataRequestAction {
    /// "Export my data" or "Delete my messages": the wizard opens.
    OpenWizard(RequestKind),
    /// The wizard closed.
    CloseWizard,
    SetScope(Scope),
    SetKind {
        kind: Kind,
        on: bool,
    },
    SetGuildFilterMode(GuildFilterMode),
    /// A community's switch, in the current filter mode's list.
    SetGuild {
        guild_id: Private<Snowflake>,
        on: bool,
    },
    SetDateMode(DateMode),
    SetStart(Private<Option<Timestamp>>),
    SetEnd(Private<Option<Timestamp>>),
    /// "Continue".
    Next,
    /// "Go back".
    Back,
    /// The confirm step's "Request export" or "Delete messages".
    Submit,
    /// "Download export".
    DownloadExport,
}

/// Whether the Privacy page is open once `event` is applied (the UI state is reduced after
/// the settings).
pub(crate) fn page_open(ui: &UiState, event: &CoreEvent) -> bool {
    let tab = match event {
        CoreEvent::User(UserAction::OpenSettings(tab)) => Some(tab.unwrap_or(ui.last_settings_tab)),
        CoreEvent::User(UserAction::CloseSettings) => None,
        _ => ui.settings,
    };
    tab == Some(SettingsTab::PrivacySafety)
}

/// The export's and the wizard's reducer. Runs after the identity check, whose outcomes
/// for the deletion it reads from `state.sudo_outcomes`.
pub(crate) fn reduce(
    state: &mut UserSettingsState,
    event: &CoreEvent,
    page_open: bool,
    admin: &mut Admin,
    effects: &mut Effects<'_>,
) {
    let requests = &mut state.data_requests;
    if page_open && !requests.page_open {
        requests.fetch_latest(effects);
    }
    requests.page_open = page_open;
    if !page_open {
        requests.poll = None;
    }
    for outcome in &state.sudo_outcomes {
        if !matches!(outcome.request, ApiRequest::BulkDeleteMyMessages { .. }) {
            continue;
        }
        match &outcome.outcome {
            SudoOutcome::Done => {
                requests.wizard = None;
                admin.toast = Some(t(DELETION_REQUESTED).to_owned());
            }
            SudoOutcome::Failed(error) => {
                admin.toast = Some(error_text(error));
                stop_submitting(requests);
            }
            SudoOutcome::Abandoned => stop_submitting(requests),
        }
    }
    match event {
        CoreEvent::User(UserAction::Settings(SettingsAction::DataRequest(action))) => {
            act(requests, action, admin, effects);
        }
        CoreEvent::Api(ApiResult::LatestHarvest(latest)) => {
            requests.fetch = None;
            requests.latest = latest.as_deref().cloned();
            let running = latest
                .as_ref()
                .is_some_and(|harvest| harvest.status.is_in_progress());
            if running && requests.page_open {
                requests.poll = Some(effects.schedule(POLL_INTERVAL));
            }
        }
        CoreEvent::Timer(id) if requests.poll == Some(*id) => {
            requests.poll = None;
            if requests.page_open {
                requests.fetch_latest(effects);
            }
        }
        CoreEvent::Api(ApiResult::HarvestRequested(_)) => {
            if requests.export_request.take().is_some() {
                requests.wizard = None;
                admin.toast = Some(t(EXPORT_REQUESTED).to_owned());
                if requests.page_open {
                    requests.fetch_latest(effects);
                }
            }
        }
        CoreEvent::Api(ApiResult::HarvestDownload { download, .. }) => {
            if requests.download.take().is_some() {
                // Opened at once and not kept: neither the link nor the URL stays here.
                match Url::parse(download.download_url.expose_secret()) {
                    Ok(url) => effects.push(Effect::OpenUrl(url)),
                    Err(_) => admin.toast = Some(t(DOWNLOAD_FAILED).to_owned()),
                }
            }
        }
        CoreEvent::EffectFailed { id, error } => {
            if requests.fetch == Some(*id) {
                // As the original: a failed status check stops the polling quietly.
                requests.fetch = None;
            } else if requests.download == Some(*id) {
                requests.download = None;
                admin.toast = Some(t(DOWNLOAD_FAILED).to_owned());
            } else if requests.export_request == Some(*id) {
                requests.export_request = None;
                admin.toast = Some(error_text(error));
                stop_submitting(requests);
            }
        }
        _ => {}
    }
}

fn stop_submitting(requests: &mut DataRequests) {
    if let Some(wizard) = &mut requests.wizard {
        wizard.submitting = false;
    }
}

fn act(
    requests: &mut DataRequests,
    action: &DataRequestAction,
    admin: &mut Admin,
    effects: &mut Effects<'_>,
) {
    if let DataRequestAction::OpenWizard(kind) = action {
        requests.wizard = Some(Wizard::new(*kind));
        return;
    }
    if *action == DataRequestAction::DownloadExport {
        if requests.download.is_none()
            && let Some(harvest) = requests
                .latest
                .as_ref()
                .filter(|harvest| harvest.status == HarvestStatus::Completed)
        {
            requests.download = Some(effects.api(ApiRequest::FetchHarvestDownload {
                harvest_id: harvest.harvest_id,
            }));
        }
        return;
    }
    if *action == DataRequestAction::CloseWizard {
        requests.wizard = None;
        return;
    }
    let Some(wizard) = &mut requests.wizard else {
        return;
    };
    match action {
        DataRequestAction::OpenWizard(_)
        | DataRequestAction::DownloadExport
        | DataRequestAction::CloseWizard => {}
        DataRequestAction::SetScope(scope) => {
            if scope_choices(wizard.kind).contains(scope) {
                wizard.scope = *scope;
            }
        }
        DataRequestAction::SetKind { kind, on } => match kind {
            Kind::Dms => wizard.include_dms = *on,
            Kind::ClosedDms => wizard.include_dms_closed = *on,
            Kind::GroupDms => wizard.include_group_dms = *on,
            Kind::Communities => wizard.include_guilds = *on,
        },
        DataRequestAction::SetGuildFilterMode(mode) => wizard.guild_filter_mode = *mode,
        DataRequestAction::SetGuild {
            guild_id: Private(guild_id),
            on,
        } => {
            let list = match wizard.guild_filter_mode {
                GuildFilterMode::Exclude => &mut wizard.excluded_guild_ids,
                GuildFilterMode::IncludeOnly => &mut wizard.included_guild_ids,
            };
            list.retain(|id| id != guild_id);
            if *on {
                list.push(*guild_id);
            }
        }
        DataRequestAction::SetDateMode(mode) => wizard.date_mode = *mode,
        DataRequestAction::SetStart(Private(start)) => wizard.start = *start,
        DataRequestAction::SetEnd(Private(end)) => wizard.end = *end,
        DataRequestAction::Next => {
            if wizard.step != Step::Confirm && wizard.can_continue() {
                wizard.step_by(true);
            }
        }
        DataRequestAction::Back => {
            if !wizard.submitting {
                wizard.step_by(false);
            }
        }
        DataRequestAction::Submit => {
            if wizard.step != Step::Confirm || !wizard.can_continue() {
                return;
            }
            wizard.submitting = true;
            let request = wizard.request();
            match wizard.kind {
                RequestKind::Export => requests.export_request = Some(effects.api(request)),
                // Through the identity check, which may ask and send it again.
                RequestKind::Delete => {
                    sudo::send(&mut admin.sudo, effects, request);
                }
            }
        }
    }
}

/// A refusal's text: the server's message, else the error's own.
fn error_text(error: &CoreError) -> String {
    match error {
        CoreError::Http { message, .. } if !message.trim().is_empty() => message.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_rounds_as_math_round() {
        assert_eq!(percent(41.5), 42);
        assert_eq!(percent(41.49), 41);
        assert_eq!(percent(-3.0), 0);
        assert_eq!(percent(250.0), 100);
        assert_eq!(percent(f64::NAN), 0);
    }

    #[test]
    fn the_draft_and_its_actions_debug_without_the_filter() {
        let mut wizard = Wizard::new(RequestKind::Delete);
        wizard.excluded_guild_ids.push(Snowflake(1_234_567));
        wizard.start = Timestamp::from_unix_millis(1_795_348_800_000);
        assert_eq!(format!("{wizard:?}"), "Wizard");
        let state = DataRequests {
            wizard: Some(wizard),
            ..DataRequests::default()
        };
        assert!(!format!("{state:?}").contains("1234567"));
        let action = DataRequestAction::SetGuild {
            guild_id: Private(Snowflake(1_234_567)),
            on: true,
        };
        assert!(!format!("{action:?}").contains("1234567"));
        let action = DataRequestAction::SetStart(Private(Timestamp::from_unix_millis(0)));
        assert!(!format!("{action:?}").contains("1970"));
    }
}
