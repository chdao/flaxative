//! The machine's reducers (multi-instance spec §5.2, "Writing machine state"; plan Task 10):
//! [`reduce`] runs a machine event once, [`apply_request`] applies what an account asks of the
//! machine. Only [`Client`](crate::Client) and [`App::apply`] (the store on its own) call them.
//!
//! In phase A1 the machine's reducers still run at their place among the account's, in the
//! order the one store ran them (plan decision 3): a machine event runs them through its host
//! account's reducers, whose half of the voice engine, capture, camera and connection answer
//! the same event. That host is the `MachineStep` of the plan, in the machine's direction.

use std::sync::Arc;

use crate::app::App;
use crate::client::{AccountKey, ClientView};
use crate::effect::Effect;
use crate::event::{CoreEvent, UserAction};
use crate::machine::Machine;
use crate::machine::request::MachineRequest;
use crate::settings::appearance::AppearanceAction;
use crate::settings::{SettingsAction, SettingsQueue};

/// What a machine reducer leaves to do: the effects, in order, and the events it leads to.
#[derive(Debug, Default)]
pub struct MachineOutput {
    pub effects: Vec<Effect>,
    /// Applied after this event, each sorted by its [`scope`](crate::machine::scope()).
    pub follow_ups: Vec<CoreEvent>,
}

/// Runs a machine event once, on `machine`, with `host` (the account the event came through:
/// the one shown, or the one a view named) answering it where the account's half of a domain
/// takes part. `machine` is the machine after the event; the host holds the same `Arc`.
pub fn reduce(
    machine: &mut Arc<Machine>,
    event: &CoreEvent,
    host: &mut App,
    next_id: &mut u64,
) -> MachineOutput {
    if !Arc::ptr_eq(&host.machine, machine) {
        host.machine = Arc::clone(machine);
    }
    let before = Arc::clone(machine);
    let (effects, follow_ups) = host.run(event.clone(), next_id);
    // A machine event that changed nothing keeps the machine every account holds.
    if !Arc::ptr_eq(&host.machine, &before) && *host.machine == *before {
        host.machine = before;
    }
    *machine = Arc::clone(&host.machine);
    MachineOutput {
        effects,
        follow_ups,
    }
}

/// Applies what the account `from` asked of the machine. `view` is the client as it stands.
pub fn apply_request(
    machine: &mut Machine,
    from: AccountKey,
    request: MachineRequest,
    view: &ClientView<'_>,
    next_id: &mut u64,
) -> MachineOutput {
    let _ = next_id;
    let mut output = MachineOutput::default();
    match request {
        MachineRequest::CallJoined => machine.voice.owner = Some(from),
        MachineRequest::CallLeft => {
            if machine.voice.owner == Some(from) {
                machine.voice.owner = None;
            }
        }
        MachineRequest::Rejoin(request) => {
            crate::rejoin::apply(machine.settings.as_mut(), request, &mut output.effects);
        }
        // The shell's pending links already followed the session among the account's
        // reducers (phase A1); nothing of the machine's is left to change.
        MachineRequest::SessionChanged { logged_in } => {
            tracing::debug!(account = %from, logged_in, "session changed");
        }
        MachineRequest::BringToFront(key) => {
            let known = view.accounts.iter().any(|(account, _)| *account == key);
            if known {
                machine.front = Some(key);
            } else {
                tracing::debug!(account = %key, "bring to front: no such account");
            }
        }
        MachineRequest::Write(written) => *machine = Arc::unwrap_or_clone(written),
        // Only the client routes a link to another account (`Client::open_on_instance`); a
        // store on its own has no other account to open it on.
        MachineRequest::OpenOnInstance(_) => {
            tracing::debug!(account = %from, "a link to another instance: no other account here");
        }
        // The appearance account is the first listed (plan decision 11): its settings
        // resolve the pick. Only for a store on its own is every write the requester's; the
        // client sends the synced ones to the appearance account itself
        // (`Client::apply_requests`).
        MachineRequest::AppearanceWrite(action) => {
            let first = view.accounts.first().map(|(_, app)| *app);
            if let Some(app) = first {
                output.follow_ups.extend(
                    appearance_writes(action, &app.user_settings.queue, machine)
                        .into_iter()
                        .map(|write| CoreEvent::User(UserAction::Settings(write))),
                );
            }
        }
        MachineRequest::ReadAloud(request) => {
            let cx = crate::read_aloud::machine::context(machine);
            output.effects.extend(
                machine
                    .read_aloud
                    .apply_request(request, &cx)
                    .into_iter()
                    .map(Effect::Speech),
            );
        }
    }
    output
}

/// The writes of the appearance pick `action` on the account whose settings are `queue`
/// (the appearance account's), on `machine`'s `[appearance]` table.
pub(crate) fn appearance_writes(
    action: AppearanceAction,
    queue: &SettingsQueue,
    machine: &Machine,
) -> Vec<SettingsAction> {
    crate::settings::appearance::resolve(
        action,
        queue,
        machine
            .settings
            .as_ref()
            .map(|settings| &*settings.appearance),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CoreConfig;

    fn app() -> App {
        App::new(CoreConfig::new(
            url::Url::parse("https://fluxer.example").expect("url"),
        ))
    }

    #[test]
    fn call_joined_and_left_follow_the_owner() {
        let app = app();
        let view = ClientView::solo(&app);
        let mut machine = Machine::default();
        let mut next_id = 1;
        let second = AccountKey::from_stored(2).expect("key");
        apply_request(
            &mut machine,
            AccountKey::FIRST,
            MachineRequest::CallJoined,
            &view,
            &mut next_id,
        );
        assert_eq!(machine.voice.owner, Some(AccountKey::FIRST));
        // Another account leaving its call leaves the owner as it is.
        apply_request(
            &mut machine,
            second,
            MachineRequest::CallLeft,
            &view,
            &mut next_id,
        );
        assert_eq!(machine.voice.owner, Some(AccountKey::FIRST));
        apply_request(
            &mut machine,
            AccountKey::FIRST,
            MachineRequest::CallLeft,
            &view,
            &mut next_id,
        );
        assert_eq!(machine.voice.owner, None);
        assert_eq!(next_id, 1);
    }

    #[test]
    fn bring_to_front_needs_a_known_account() {
        let app = app();
        let view = ClientView::solo(&app);
        let mut machine = Machine::default();
        let mut next_id = 1;
        let second = AccountKey::from_stored(2).expect("key");
        apply_request(
            &mut machine,
            AccountKey::FIRST,
            MachineRequest::BringToFront(second),
            &view,
            &mut next_id,
        );
        assert_eq!(machine.front, None);
        apply_request(
            &mut machine,
            AccountKey::FIRST,
            MachineRequest::BringToFront(AccountKey::FIRST),
            &view,
            &mut next_id,
        );
        assert_eq!(machine.front, Some(AccountKey::FIRST));
    }

    #[test]
    fn write_replaces_the_machine() {
        let app = app();
        let view = ClientView::solo(&app);
        let mut machine = Machine::default();
        let mut written = Machine::default();
        written.ui.sidebar_width = 300;
        let mut next_id = 1;
        apply_request(
            &mut machine,
            AccountKey::FIRST,
            MachineRequest::Write(Arc::new(written)),
            &view,
            &mut next_id,
        );
        assert_eq!(machine.ui.sidebar_width, 300);
    }

    #[test]
    fn rejoin_forget_without_an_intent_saves_nothing() {
        let app = app();
        let view = ClientView::solo(&app);
        let mut machine = Machine::default();
        let mut next_id = 1;
        let output = apply_request(
            &mut machine,
            AccountKey::FIRST,
            MachineRequest::Rejoin(crate::rejoin::RejoinRequest::Forget("logged out")),
            &view,
            &mut next_id,
        );
        assert!(output.effects.is_empty());
    }
}
