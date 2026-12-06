//! [`MachineRequest`]: a change of the machine that an account's reducers ask for
//! (multi-instance spec §5.2, "Writing machine state"; plan Task 10).
//!
//! [`App::apply_account`](crate::App::apply_account) never writes the
//! [`Machine`](crate::Machine): where an account reducer changes machine state, the account
//! returns a request next to its effects, and [`Client`](crate::Client) applies it with
//! [`machine::apply_request`](crate::machine::apply_request) and hands every account the new
//! machine.
//!
//! The registry is append-only.

use std::fmt;
use std::sync::Arc;

use crate::client::AccountKey;
use crate::machine::Machine;
use crate::rejoin::RejoinRequest;
use crate::settings::appearance::AppearanceAction;
use url::Url;

/// What an account asks of the machine.
#[derive(Clone)]
pub enum MachineRequest {
    /// This account's voice connection is in a call: the account owns the call (spec §8).
    CallJoined,
    /// This account's voice connection left its call.
    CallLeft,
    /// Remember or forget the voice channel to join again after the updater's restart.
    Rejoin(RejoinRequest),
    /// The account logged in or out (the shell's pending links wait for a login).
    SessionChanged { logged_in: bool },
    /// Bring this account to the front (a quick switcher "Switch to" row, plan Task 17).
    BringToFront(AccountKey),
    /// Appended (plan Task 10): the machine as this account's reducers left it, for the
    /// machine state that a reducer of the account's still writes in the middle of the
    /// account's reducers (the startup load, the voice engine's microphone test, capture
    /// level and push-to-talk key, `persist`'s machine settings, the shell's badge and tray,
    /// the rejoin). The account wrote it on a copy; the client takes it as the machine.
    /// Each part leaves this variant for one of its own when its reducer leaves the account.
    Write(Arc<Machine>),
    /// Appended (plan Task 27): open this link to an instance (an invite link of another
    /// signed-in account's instance, found in a message) on the account on that instance:
    /// the front account when it is on it, else the first one on it, else an account being
    /// added there, which keeps the link until its login (spec §7).
    OpenOnInstance(Url),
    /// Appended (plan Task 23): a pick of the Themes or Appearance page, or a zoom key, on
    /// this account. The window's appearance is the appearance account's (the first in rail
    /// order, plan decision 11): the pick is resolved against that account's settings and its
    /// synced writes go to that account's queue, whichever account is in front; its writes
    /// of this machine's `[appearance]` table are the machine's.
    AppearanceWrite(AppearanceAction),
    /// Appended (read aloud plan Task 12, Decision 2): what this account's rules heard, or a
    /// delete, channel switch, speed change or logout the machine-wide speaker follows. Its
    /// `Debug` carries no text.
    ReadAloud(crate::read_aloud::machine::ReadAloudRequest),
}

/// The variant only: the machine's settings hold the status API's token.
impl fmt::Debug for MachineRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CallJoined => f.write_str("CallJoined"),
            Self::CallLeft => f.write_str("CallLeft"),
            Self::Rejoin(request) => f.debug_tuple("Rejoin").field(request).finish(),
            Self::SessionChanged { logged_in } => f
                .debug_struct("SessionChanged")
                .field("logged_in", logged_in)
                .finish(),
            // A link may carry an invite code: only that there is one.
            Self::OpenOnInstance(_) => f.write_str("OpenOnInstance(…)"),
            Self::BringToFront(key) => f
                .debug_tuple("BringToFront")
                .field(&key.to_string())
                .finish(),
            Self::Write(_) => f.write_str("Write(..)"),
            Self::AppearanceWrite(action) => {
                f.debug_tuple("AppearanceWrite").field(action).finish()
            }
            // The request prints lengths, never text.
            Self::ReadAloud(request) => f.debug_tuple("ReadAloud").field(request).finish(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_debug_shows_no_machine() {
        let request = MachineRequest::Write(Arc::new(Machine::default()));
        assert_eq!(format!("{request:?}"), "Write(..)");
        assert_eq!(
            format!("{:?}", MachineRequest::BringToFront(AccountKey::FIRST)),
            "BringToFront(\"a1\")"
        );
    }
}
