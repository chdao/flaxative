//! Data requests (Settings plan, Task 6; spec §9.3, §9.4), answered as the fork's API does:
//!
//! - `POST /users/@me/harvest` and `POST /users/@me/harvest/filtered` (the filter of
//!   "Delete my messages"; `UserContentController.ts:191-235`, `UserContentService.ts:679-733`):
//!   a new export, `pending`, dated with the scenario's clock;
//! - `GET /users/@me/harvest/latest` (the newest, or `null`), `GET /users/@me/harvest/{id}`
//!   (`UNKNOWN_HARVEST`), shaped as `UserHarvest.toResponse` (`UserHarvestModel.ts:59-81`):
//!   `pending` → `processing` (`started_at`) → `completed` or `failed`. An export moves on only
//!   when a scenario step says so (`harvest = "processing" | "completed" | "failed"`);
//! - `GET /users/@me/harvest/{id}/download` (`UserContentService.ts:750-785`): a link to this
//!   server good for seven days; `HARVEST_NOT_READY` before it is complete, `HARVEST_FAILED`
//!   after a failure;
//! - `POST /users/@me/messages/bulk-delete-mine` (`UserAccountController.ts:1295-1328`): the
//!   identity check, then 202 with the check's token. The messages the filter selects that the
//!   user wrote are removed from the histories at once, one `MESSAGE_DELETE_BULK` per channel
//!   (`UserMessageDeletionService.ts:230-260`). `selected` reads `include_dms` (and
//!   `include_dms_closed`, the same here: no DM is closed), `include_group_dms`,
//!   `include_guilds` with `guild_filter_mode` and its id list, `start_date` (inclusive) and
//!   `end_date` (exclusive) against the message's time. `inaccessible_only` selects the
//!   channels the user can no longer see, of which this server has none.
//!
//! Differences, deliberate: no archive is built (the link answers nothing); no rate limit; the
//! totals are not sent as a system DM afterwards. The link is never logged.

use fluxer_proto::{FLUXER_EPOCH, Snowflake};
use serde_json::{Value, json};

use crate::chat::{Refused, snowflake};
use crate::scenario::World;
use crate::settings::{millis, timestamp};

/// Bits of a snowflake below its timestamp.
const TIMESTAMP_SHIFT: u32 = 22;
/// How long a download link lasts (`ZIP_EXPIRY_MS`).
const DOWNLOAD_LIFETIME_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// `ChannelType` of a DM and of a group DM.
const DM: u64 = 1;
const GROUP_DM: u64 = 3;

/// One export and where it is.
#[derive(Clone, Debug)]
struct Harvest {
    id: Snowflake,
    requested_at: u64,
    started_at: Option<u64>,
    completed_at: Option<u64>,
    failed_at: Option<u64>,
}

impl Harvest {
    fn status(&self) -> &'static str {
        if self.failed_at.is_some() {
            "failed"
        } else if self.completed_at.is_some() {
            "completed"
        } else if self.started_at.is_some() {
            "processing"
        } else {
            "pending"
        }
    }

    /// `UserHarvest.toResponse`.
    fn response(&self) -> Value {
        let (progress, step) = match self.status() {
            "pending" => (0, "Queued"),
            "processing" => (42, "Exporting messages"),
            "completed" => (100, "Completed"),
            _ => (0, "Failed"),
        };
        let expires = self
            .completed_at
            .map_or(Value::Null, |at| timestamp(at + DOWNLOAD_LIFETIME_MS));
        json!({
            "harvest_id": self.id.to_string(),
            "status": self.status(),
            "created_at": timestamp(self.requested_at),
            "started_at": self.started_at.map_or(Value::Null, timestamp),
            "completed_at": self.completed_at.map_or(Value::Null, timestamp),
            "failed_at": self.failed_at.map_or(Value::Null, timestamp),
            "file_size": self.completed_at.map(|_| "1048576"),
            "progress_percent": progress,
            "progress_step": step,
            "error_message": self.failed_at.map(|_| "The export failed."),
            "download_url_expires_at": expires,
            "expires_at": expires,
        })
    }
}

/// The exports requested while the server runs, oldest first.
#[derive(Debug, Default)]
pub(crate) struct DataRequests {
    harvests: Vec<Harvest>,
}

fn unknown_harvest() -> Refused {
    Refused::new(404, "UNKNOWN_HARVEST", "Unknown data export.")
}

/// The part of a `MessageFilter` (`UserRequestSchemas.ts:756-845`) this server reads.
struct Filter {
    inaccessible_only: bool,
    dms: bool,
    group_dms: bool,
    guilds: bool,
    include_only: bool,
    guild_ids: Vec<Snowflake>,
    start: Option<u64>,
    end: Option<u64>,
}

impl Filter {
    fn parse(body: &Value) -> Result<Self, Refused> {
        let inaccessible_only = match body["scope"].as_str() {
            None | Some("selected") => false,
            Some("inaccessible_only") => true,
            Some(_) => return Err(Refused::form("scope", "INVALID_FORMAT")),
        };
        let flag = |key: &str| body[key].as_bool().unwrap_or(false);
        let include_only = match body["guild_filter_mode"].as_str() {
            None | Some("exclude") => false,
            Some("include_only") => true,
            Some(_) => return Err(Refused::form("guild_filter_mode", "INVALID_FORMAT")),
        };
        let key = if include_only {
            "included_guild_ids"
        } else {
            "excluded_guild_ids"
        };
        let guild_ids: Vec<Snowflake> = body[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(snowflake)
            .collect();
        if guild_ids.len() > 500 {
            return Err(Refused::form("guild_ids", "INVALID_FORMAT"));
        }
        let date = |key: &'static str| -> Result<Option<u64>, Refused> {
            match &body[key] {
                Value::Null => Ok(None),
                value => millis(value)
                    .map(Some)
                    .ok_or_else(|| Refused::form(key, "INVALID_FORMAT")),
            }
        };
        let (start, end) = (date("start_date")?, date("end_date")?);
        if let (Some(start), Some(end)) = (start, end)
            && start >= end
        {
            return Err(Refused::form("end_date", "INVALID_FORMAT"));
        }
        let filter = Self {
            inaccessible_only,
            dms: flag("include_dms") || flag("include_dms_closed"),
            group_dms: flag("include_group_dms"),
            guilds: flag("include_guilds"),
            include_only,
            guild_ids,
            start,
            end,
        };
        if !filter.inaccessible_only && !(filter.dms || filter.group_dms || filter.guilds) {
            return Err(Refused::form("include_dms", "INVALID_FORMAT"));
        }
        Ok(filter)
    }

    /// Whether the filter selects a channel: in `guild`, or a DM of `kind`.
    fn channel(&self, guild: Option<Snowflake>, kind: Option<u64>) -> bool {
        if self.inaccessible_only {
            return false;
        }
        match guild {
            Some(guild) => self.guilds && (self.guild_ids.contains(&guild) == self.include_only),
            None if kind == Some(GROUP_DM) => self.group_dms,
            None => self.dms,
        }
    }

    fn time(&self, at: u64) -> bool {
        self.start.is_none_or(|start| at >= start) && self.end.is_none_or(|end| at < end)
    }
}

impl World {
    /// A snowflake of the scenario's time, after every one handed out so far.
    fn harvest_id(requests: &DataRequests, now: u64) -> Snowflake {
        let base = now.saturating_sub(FLUXER_EPOCH) << TIMESTAMP_SHIFT;
        let after = requests.harvests.last().map_or(0, |last| last.id.0 + 1);
        Snowflake(base.max(after))
    }

    /// `POST /users/@me/harvest[/filtered]`.
    pub(crate) fn request_harvest(&self, filter: Option<&Value>) -> Result<Value, Refused> {
        if let Some(filter) = filter {
            Filter::parse(filter)?;
        }
        let mut mutable = self.lock();
        let now = mutable.settings.clock_ms;
        let harvest = Harvest {
            id: Self::harvest_id(&mutable.data_requests, now),
            requested_at: now,
            started_at: None,
            completed_at: None,
            failed_at: None,
        };
        let answer = json!({
            "harvest_id": harvest.id.to_string(),
            "status": harvest.status(),
            "created_at": timestamp(now),
        });
        mutable.data_requests.harvests.push(harvest);
        Ok(answer)
    }

    /// `GET /users/@me/harvest/latest`.
    pub(crate) fn latest_harvest(&self) -> Value {
        self.lock()
            .data_requests
            .harvests
            .last()
            .map_or(Value::Null, Harvest::response)
    }

    /// `GET /users/@me/harvest/{id}`.
    pub(crate) fn harvest(&self, id: Snowflake) -> Result<Value, Refused> {
        self.lock()
            .data_requests
            .harvests
            .iter()
            .find(|harvest| harvest.id == id)
            .map(Harvest::response)
            .ok_or_else(unknown_harvest)
    }

    /// `GET /users/@me/harvest/{id}/download`.
    pub(crate) fn harvest_download(&self, id: Snowflake) -> Result<Value, Refused> {
        let mutable = self.lock();
        let harvest = mutable
            .data_requests
            .harvests
            .iter()
            .find(|harvest| harvest.id == id)
            .ok_or_else(unknown_harvest)?;
        if harvest.failed_at.is_some() {
            return Err(Refused::new(
                400,
                "HARVEST_FAILED",
                "Your data export request failed. Please try again.",
            ));
        }
        if harvest.completed_at.is_none() {
            return Err(Refused::new(
                400,
                "HARVEST_NOT_READY",
                "Your data export is still being prepared. Please check back in a few moments.",
            ));
        }
        let now = mutable.settings.clock_ms;
        Ok(json!({
            "download_url": format!("{}harvest-downloads/{id}?token=EXAMPLE-DOWNLOAD-TOKEN", self.instance),
            "expires_at": timestamp(now + DOWNLOAD_LIFETIME_MS),
        }))
    }

    /// A scenario step: the newest export moves to `state`.
    pub(crate) fn advance_harvest(&self, state: &str) {
        let mut mutable = self.lock();
        let now = mutable.settings.clock_ms;
        let Some(harvest) = mutable.data_requests.harvests.last_mut() else {
            return;
        };
        harvest.started_at.get_or_insert(now);
        match state {
            "completed" => harvest.completed_at = Some(now),
            "failed" => harvest.failed_at = Some(now),
            _ => {}
        }
    }

    /// `POST /users/@me/messages/bulk-delete-mine`: the check's token.
    pub(crate) fn bulk_delete_my_messages(
        &self,
        body: &Value,
        token: Option<&str>,
    ) -> Result<String, Refused> {
        let filter = Filter::parse(body)?;
        let mut mutable = self.lock();
        let token = Self::identity(&mut mutable, token, body)?;
        let me = self.me_id;
        let channels: Vec<Snowflake> = mutable.history.keys().copied().collect();
        let mut events = Vec::new();
        for channel in channels {
            let Some(guild) = self.guild_of_in(&mutable, channel) else {
                continue;
            };
            let kind = mutable
                .chat
                .private_channels
                .get(&channel)
                .and_then(|dm| dm["type"].as_u64())
                .or(guild.is_none().then_some(DM));
            if !filter.channel(guild, kind) {
                continue;
            }
            let Some(messages) = mutable.history.get_mut(&channel) else {
                continue;
            };
            let mut ids = Vec::new();
            messages.retain(|(id, message)| {
                let selected = snowflake(&message["author"]["id"]) == Some(me)
                    && filter.time(id.timestamp_millis());
                if selected {
                    ids.push(id.to_string());
                }
                !selected
            });
            if !ids.is_empty() {
                let mut event = json!({"channel_id": channel.to_string(), "ids": ids});
                if let Some(guild) = guild {
                    event["guild_id"] = json!(guild.to_string());
                }
                events.push(event);
            }
        }
        drop(mutable);
        for event in events {
            self.dispatch("MESSAGE_DELETE_BULK", event);
        }
        Ok(token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(body: Value) -> Result<Filter, Refused> {
        Filter::parse(&body)
    }

    #[test]
    fn one_kind_at_least_and_start_before_end() {
        assert!(filter(json!({"scope": "selected"})).is_err());
        assert!(filter(json!({"include_dms": true})).is_ok());
        assert!(
            filter(json!({
                "include_dms": true,
                "start_date": "2026-11-02T00:00:00.000Z",
                "end_date": "2026-11-01T00:00:00.000Z",
            }))
            .is_err()
        );
        assert!(filter(json!({"scope": "inaccessible_only"})).is_ok());
    }

    #[test]
    fn guild_modes_select_as_named() {
        let a = Snowflake(10);
        let b = Snowflake(11);
        let exclude =
            filter(json!({"include_guilds": true, "excluded_guild_ids": ["10"]})).unwrap();
        assert!(!exclude.channel(Some(a), None));
        assert!(exclude.channel(Some(b), None));
        assert!(!exclude.channel(None, Some(DM)));
        let only = filter(json!({
            "include_guilds": true,
            "include_group_dms": true,
            "guild_filter_mode": "include_only",
            "included_guild_ids": ["10"],
        }))
        .unwrap();
        assert!(only.channel(Some(a), None));
        assert!(!only.channel(Some(b), None));
        assert!(only.channel(None, Some(GROUP_DM)));
        assert!(!only.channel(None, Some(DM)));
    }

    #[test]
    fn dates_are_inclusive_then_exclusive() {
        let f = filter(json!({
            "include_dms": true,
            "start_date": "1970-01-01T00:00:01.000Z",
            "end_date": "1970-01-01T00:00:02.000Z",
        }))
        .unwrap();
        assert!(!f.time(999));
        assert!(f.time(1000));
        assert!(!f.time(2000));
    }

    #[test]
    fn harvest_status_follows_its_dates() {
        let mut harvest = Harvest {
            id: Snowflake(1),
            requested_at: 0,
            started_at: None,
            completed_at: None,
            failed_at: None,
        };
        assert_eq!(harvest.response()["status"], "pending");
        harvest.started_at = Some(1);
        assert_eq!(harvest.response()["status"], "processing");
        harvest.completed_at = Some(2);
        assert_eq!(harvest.response()["status"], "completed");
        assert_eq!(harvest.response()["progress_percent"], 100);
    }
}
