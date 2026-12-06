//! Stale echoes of the client's own settings writes (#1169).
//!
//! Every `PATCH /users/@me/settings` the server takes is answered twice with the same
//! settings: by the HTTP answer ([`ApiResult::UserSettingsPatched`],
//! [`ApiResult::UserSettingsWritten`]) and by a `USER_SETTINGS_UPDATE` on the gateway
//! (`UserAccountSettingsService.ts:308`, both `mapUserSettingsToResponse`). The two travel on
//! different connections, so the echo of one write can arrive after the answer to a later
//! one: a custom status set and cleared quickly came back as set, was sent in op 3 and shown
//! to everyone, until the second echo cleared it again.
//!
//! [`stale`] drops such an echo before any domain sees it. The gateway delivers the echoes in
//! the server's order, so an echo equal to an answer that a later answer followed is older
//! than what the store already holds, and carries nothing the later answer lacks. Every other
//! `USER_SETTINGS_UPDATE` (another device's change, an echo that came before its answer, the
//! echo of the latest answer) goes through as before. An echo that arrives before its answer
//! is remembered, so that answer waits for no echo.

use std::collections::VecDeque;
use std::fmt;

use fluxer_proto::{GatewayEvent, UserSettings};

use crate::event::{ApiResult, CoreEvent};

/// How many answers waiting for their echo, and echoes waiting for their answer, are kept.
/// Writes are spaced (the queue sends at most two a second), so a few suffice; older ones
/// are forgotten, which only means their echo is taken as before.
const KEPT: usize = 16;

/// The answers and echoes not paired yet. Its `Debug` prints the counts only: settings carry
/// the custom status and other personal data.
#[derive(Clone, Default)]
pub(crate) struct Echoes {
    /// The settings of the answers whose echo has not come, oldest first.
    answered: VecDeque<UserSettings>,
    /// `USER_SETTINGS_UPDATE`s not matched to an answer, oldest first: an echo that came
    /// before its answer, or another device's change.
    unmatched: VecDeque<UserSettings>,
}

impl fmt::Debug for Echoes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Echoes")
            .field("answered", &self.answered.len())
            .field("unmatched", &self.unmatched.len())
            .finish()
    }
}

/// Notes the settings answers and echoes `event` carries; `true` when it is the echo of a
/// write that a later answer has already overtaken, which the store then does not apply.
pub(crate) fn stale(echoes: &mut Echoes, event: &CoreEvent) -> bool {
    match event {
        CoreEvent::Api(
            ApiResult::UserSettingsPatched { settings, .. }
            | ApiResult::UserSettingsWritten { settings, .. },
        ) => {
            if let Some(at) = echoes.unmatched.iter().position(|echo| echo == &**settings) {
                // Its echo came first: nothing to wait for.
                echoes.unmatched.drain(..=at);
            } else {
                push(&mut echoes.answered, (**settings).clone());
            }
            false
        }
        CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(settings)) => {
            match echoes.answered.iter().position(|answer| answer == settings) {
                Some(at) => {
                    let overtaken = at + 1 < echoes.answered.len();
                    echoes.answered.drain(..=at);
                    overtaken
                }
                None => {
                    push(&mut echoes.unmatched, settings.clone());
                    false
                }
            }
        }
        // A new session: whatever was on its way is in `READY`.
        CoreEvent::Gateway(GatewayEvent::Ready(_)) => {
            *echoes = Echoes::default();
            false
        }
        _ => false,
    }
}

fn push(list: &mut VecDeque<UserSettings>, settings: UserSettings) {
    if list.len() == KEPT {
        list.pop_front();
    }
    list.push_back(settings);
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn settings(custom: &str) -> UserSettings {
        UserSettings::from(json!({ "status": "online", "custom_status": { "text": custom } }))
    }

    fn answer(text: &str) -> CoreEvent {
        CoreEvent::Api(ApiResult::UserSettingsPatched {
            id: crate::ids::EffectId(1),
            settings: Box::new(settings(text)),
        })
    }

    fn echo(text: &str) -> CoreEvent {
        CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(settings(text)))
    }

    #[test]
    fn an_echo_overtaken_by_a_later_answer_is_stale() {
        let mut echoes = Echoes::default();
        assert!(!stale(&mut echoes, &answer("a")));
        assert!(!stale(&mut echoes, &answer("b")));
        assert!(stale(&mut echoes, &echo("a")), "a is older than b");
        assert!(!stale(&mut echoes, &echo("b")), "the latest answer's echo");
        assert!(!stale(&mut echoes, &echo("a")), "a again: another device");
    }

    #[test]
    fn echoes_in_time_and_other_devices_go_through() {
        let mut echoes = Echoes::default();
        // The echo before its answer, then the answer: nothing waits.
        assert!(!stale(&mut echoes, &echo("a")));
        assert!(!stale(&mut echoes, &answer("a")));
        assert!(!stale(&mut echoes, &answer("b")));
        // Another device's change, then this one's echo: both taken.
        assert!(!stale(&mut echoes, &echo("phone")));
        assert!(!stale(&mut echoes, &echo("b")));
        // The echo of "a" came early, so a late copy of it is another device's.
        assert!(!stale(&mut echoes, &echo("a")));
    }

    #[test]
    fn ready_forgets_what_was_on_its_way() {
        let mut echoes = Echoes::default();
        stale(&mut echoes, &answer("a"));
        stale(&mut echoes, &answer("b"));
        let frame: serde_json::Value =
            serde_json::from_str(include_str!("../../../../fixtures/gateway/ready.json"))
                .expect("ready fixture");
        let ready: fluxer_proto::ReadyPayload =
            serde_json::from_value(frame["d"].clone()).expect("ready");
        stale(
            &mut echoes,
            &CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))),
        );
        assert!(!stale(&mut echoes, &echo("a")));
    }

    #[test]
    fn keeps_a_bounded_number() {
        let mut echoes = Echoes::default();
        for n in 0..100 {
            stale(&mut echoes, &answer(&n.to_string()));
            stale(&mut echoes, &echo(&format!("phone {n}")));
        }
        assert!(echoes.answered.len() <= KEPT && echoes.unmatched.len() <= KEPT);
        assert_eq!(
            format!("{echoes:?}"),
            "Echoes { answered: 16, unmatched: 16 }"
        );
    }
}
