//! The developer-mode "Debug …" dialogs of the menus (#1243; the original's
//! `RecordDebugModal.tsx` over `DebugModal.tsx`): "Debug user", "Debug member", "Debug
//! channel" and "Debug community" open a modal titled "User debug", "Community member debug",
//! "Channel debug" or "Community debug" whose one tab ("User record", …) shows the record as
//! indented JSON in a code block.
//!
//! The original shows its client model's `toJSON()`; this client shows the record it keeps,
//! as the server's wire form ([`fluxer_proto`]'s types serialised): the same data, in the
//! API's field names. The rows show only in developer mode ([`rows_shown`]).

use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use serde_json::Value;

use crate::app::App;
use crate::event::{CoreEvent, UserAction};
use crate::menus::MenuItem;

/// `DEBUG_USER_DESCRIPTOR`.
pub const DEBUG_USER: &str = msg!("Debug user");
/// `DEBUG_MEMBER_DESCRIPTOR`.
pub const DEBUG_MEMBER: &str = msg!("Debug member");
/// `DEBUG_CHANNEL_DESCRIPTOR`.
pub const DEBUG_CHANNEL: &str = msg!("Debug channel");
/// `DEBUG_COMMUNITY_DESCRIPTOR`.
pub const DEBUG_COMMUNITY: &str = msg!("Debug community");
/// `NO_DATA_AVAILABLE`: what the code block says when the record is gone.
pub const NO_DATA: &str = msg!("No data available");

/// Which record a dialog shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordKind {
    User,
    /// The member `id` of this guild.
    Member {
        guild_id: Snowflake,
    },
    Channel,
    Community,
}

/// An open "Debug …" dialog: the record's kind and id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordDebug {
    pub kind: RecordKind,
    pub id: Snowflake,
}

impl RecordDebug {
    /// The modal's title (`USER_DEBUG_DESCRIPTOR`, …).
    #[must_use]
    pub fn title(self) -> &'static str {
        match self.kind {
            RecordKind::User => t(msg!("User debug")),
            RecordKind::Member { .. } => t(msg!("Community member debug")),
            RecordKind::Channel => t(msg!("Channel debug")),
            RecordKind::Community => t(msg!("Community debug")),
        }
    }

    /// The label of its one tab (`USER_RECORD_DESCRIPTOR`, …); the original shows the tab
    /// bar only with two tabs or more, so it is not drawn.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self.kind {
            RecordKind::User => t(msg!("User record")),
            RecordKind::Member { .. } => t(msg!("Community member record")),
            RecordKind::Channel => t(msg!("Channel record")),
            RecordKind::Community => t(msg!("Community record")),
        }
    }

    /// The menu row's label.
    #[must_use]
    pub fn row_label(self) -> &'static str {
        match self.kind {
            RecordKind::User => t(DEBUG_USER),
            RecordKind::Member { .. } => t(DEBUG_MEMBER),
            RecordKind::Channel => t(DEBUG_CHANNEL),
            RecordKind::Community => t(DEBUG_COMMUNITY),
        }
    }

    /// The record as the code block shows it: `JSON.stringify(record, null, 2)`, or
    /// [`NO_DATA`] when the client no longer has it.
    #[must_use]
    pub fn json(self, app: &App) -> String {
        self.value(app)
            .and_then(|value| serde_json::to_string_pretty(&value).ok())
            .unwrap_or_else(|| t(NO_DATA).to_owned())
    }

    fn value(self, app: &App) -> Option<Value> {
        match self.kind {
            RecordKind::User => serde_json::to_value(app.users.get(self.id)?).ok(),
            RecordKind::Member { guild_id } => {
                serde_json::to_value(app.guilds.by_id.get(&guild_id)?.members.get(&self.id)?).ok()
            }
            RecordKind::Channel => serde_json::to_value(app.channels.by_id.get(&self.id)?).ok(),
            RecordKind::Community => {
                let record = app.guilds.by_id.get(&self.id)?;
                let mut value = serde_json::to_value(&record.guild).ok()?;
                // The record's roles are the ones kept up to date, not the snapshot's.
                if let Value::Object(map) = &mut value {
                    let roles = record.roles.values().collect::<Vec<_>>();
                    map.insert("roles".to_owned(), serde_json::to_value(roles).ok()?);
                }
                Some(value)
            }
        }
    }
}

/// Whether the menus show the "Debug …" rows: in developer mode only.
#[must_use]
pub fn rows_shown(app: &App) -> bool {
    app.user_settings.developer_mode()
}

/// The menu row that opens `record`'s dialog.
#[must_use]
pub fn row(record: RecordDebug) -> MenuItem {
    let id = match record.kind {
        RecordKind::User => "debug-user",
        RecordKind::Member { .. } => "debug-member",
        RecordKind::Channel => "debug-channel",
        RecordKind::Community => "debug-community",
    };
    MenuItem::action(id, record.row_label(), UserAction::OpenRecordDebug(record))
}

/// The row for `record` in developer mode, none otherwise.
#[must_use]
pub fn row_if_shown(app: &App, record: RecordDebug) -> Option<MenuItem> {
    rows_shown(app).then(|| row(record))
}

/// Opens and closes the dialog.
pub fn reduce(open: &mut Option<RecordDebug>, event: &CoreEvent) {
    match event {
        CoreEvent::User(UserAction::OpenRecordDebug(record)) => *open = Some(*record),
        CoreEvent::User(UserAction::CloseRecordDebug) => *open = None,
        _ => {}
    }
}
