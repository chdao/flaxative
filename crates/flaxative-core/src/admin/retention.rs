//! Message retention (#1589, a feature of Charles's fork): "Message retention" in community
//! settings → Overview and in a channel's Overview.
//!
//! The server deletes a community's messages older than its retention, a channel's own
//! retention overriding the community's (pinned messages are kept, threads follow their parent
//! channel); the deletes reach the client as ordinary `MESSAGE_DELETE` / `MESSAGE_DELETE_BULK`.
//! The client only shows and sends the setting: `message_retention_seconds` on the guild
//! (`null` is off) and on the channel (`null` is the community's, `0` is off), one of
//! [`MESSAGE_RETENTION_CHOICES`].
//!
//! Both dropdowns show, and edit, only on an instance whose discovery document says
//! `features.message_retention: true`
//! ([`Session::message_retention`](crate::Session::message_retention)); a PATCH to any other
//! loses the field ([`strip_retention_fields`](crate::strip_retention_fields)).

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::{MESSAGE_RETENTION_CHOICES, is_message_retention};

/// The dropdown's label (the web app's).
pub const MESSAGE_RETENTION: &str = msg!("Message retention");
/// The line under it.
pub const RETENTION_HELP: &str =
    msg!("Messages older than this are deleted automatically. Pinned messages are kept.");
/// No retention.
pub const OFF: &str = msg!("Off");

/// The durations offered, in seconds, with their labels: the values of
/// [`MESSAGE_RETENTION_CHOICES`], in order.
pub const RETENTION_DURATIONS: [(u32, &str); 6] = [
    (MESSAGE_RETENTION_CHOICES[0], msg!("1 day")),
    (MESSAGE_RETENTION_CHOICES[1], msg!("1 week")),
    (MESSAGE_RETENTION_CHOICES[2], msg!("1 month")),
    (MESSAGE_RETENTION_CHOICES[3], msg!("3 months")),
    (MESSAGE_RETENTION_CHOICES[4], msg!("6 months")),
    (MESSAGE_RETENTION_CHOICES[5], msg!("1 year")),
];

/// One choice of the dropdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetentionChoice {
    /// What picking it edits ([`FieldEdit::MessageRetention`](super::FieldEdit::MessageRetention)).
    pub value: Option<u32>,
    pub label: String,
}

/// "Message retention": the value chosen and the choices, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetentionModel {
    /// On a community `None` is off; on a channel `None` is the community's and `Some(0)` off.
    pub value: Option<u32>,
    pub choices: Vec<RetentionChoice>,
}

/// What `seconds` of retention is called: "Off" for none (or 0), a duration of the list, or,
/// for a value the list does not have (one a newer server allows), the days or seconds.
#[must_use]
pub fn label(seconds: Option<u32>) -> String {
    let Some(seconds) = seconds.filter(|seconds| *seconds > 0) else {
        return t(OFF).to_owned();
    };
    if let Some((_, label)) = RETENTION_DURATIONS
        .iter()
        .find(|(value, _)| *value == seconds)
    {
        return t(label).to_owned();
    }
    if seconds % 86_400 == 0 {
        tf!(
            msg!("{days, plural, one {# day} other {# days}}"),
            days = seconds / 86_400
        )
    } else {
        tf!(
            msg!("{seconds, plural, one {# second} other {# seconds}}"),
            seconds = seconds
        )
    }
}

/// The durations, with `current` (a value the list does not have) first among them, so that
/// the dropdown can show what the server holds.
fn durations(current: Option<u32>) -> Vec<RetentionChoice> {
    let mut choices: Vec<RetentionChoice> = Vec::new();
    if let Some(seconds) = current.filter(|seconds| *seconds > 0 && !is_message_retention(*seconds))
    {
        choices.push(RetentionChoice {
            value: Some(seconds),
            label: label(Some(seconds)),
        });
    }
    choices.extend(
        RETENTION_DURATIONS
            .iter()
            .map(|(seconds, label)| RetentionChoice {
                value: Some(*seconds),
                label: t(label).to_owned(),
            }),
    );
    choices
}

/// A community's dropdown: "Off", then the durations.
#[must_use]
pub fn community_model(value: Option<u32>) -> RetentionModel {
    let mut choices = vec![RetentionChoice {
        value: None,
        label: t(OFF).to_owned(),
    }];
    choices.extend(durations(value));
    RetentionModel { value, choices }
}

/// A channel's dropdown: "Use community setting (<the community's>)", "Off", then the
/// durations. `community` is the community's retention (`None` is off).
#[must_use]
pub fn channel_model(value: Option<u32>, community: Option<u32>) -> RetentionModel {
    let mut choices = vec![
        RetentionChoice {
            value: None,
            label: tf!(
                msg!("Use community setting ({value})"),
                value = label(community)
            ),
        },
        RetentionChoice {
            value: Some(0),
            label: t(OFF).to_owned(),
        },
    ];
    choices.extend(durations(value));
    RetentionModel { value, choices }
}

/// The confirm's title, body and button (#1589, as the web app's).
pub const CONFIRM_TITLE: &str = msg!("Delete old messages?");
pub const CONFIRM_BUTTON: &str = msg!("Delete old messages");

/// The confirm's body for a retention of `seconds`.
#[must_use]
pub fn confirm_body(seconds: u32) -> String {
    tf!(
        msg!(
            "Messages older than {duration} will start being deleted within a few minutes. This cannot be undone. Pinned messages are kept."
        ),
        duration = label(Some(seconds))
    )
}

/// Whether going from the effective retention `from` to `to` (`None` off) deletes messages
/// that are kept now: turning it on, or shortening it. Turning it off or lengthening it does
/// not. Answers the new retention when it does.
#[must_use]
pub fn deletes_more(from: Option<u32>, to: Option<u32>) -> Option<u32> {
    let to = to.filter(|seconds| *seconds > 0)?;
    match from.filter(|seconds| *seconds > 0) {
        Some(from) if from <= to => None,
        _ => Some(to),
    }
}

/// A channel's effective retention: its own (`Some(0)` off), else the community's.
#[must_use]
pub fn effective(channel: Option<u32>, community: Option<u32>) -> Option<u32> {
    match channel {
        None => community_value(community),
        Some(0) => None,
        Some(seconds) => Some(seconds),
    }
}

/// A community's retention as the form holds it: `None` for off (a server's `0` too).
#[must_use]
pub fn community_value(seconds: Option<u32>) -> Option<u32> {
    seconds.filter(|seconds| *seconds > 0)
}

/// What a community's dropdown takes: off (`None` or 0), a duration of the list, or the value
/// the server holds (`server`). Anything else is refused (`None` out).
#[must_use]
pub fn community_pick(pick: Option<u32>, server: Option<u32>) -> Option<Option<u32>> {
    match pick {
        None | Some(0) => Some(None),
        Some(seconds) if is_message_retention(seconds) || Some(seconds) == server => {
            Some(Some(seconds))
        }
        Some(_) => None,
    }
}

/// What a channel's dropdown takes: the community's (`None`), off (`Some(0)`), a duration of
/// the list, or the value the server holds (`server`). Anything else is refused (`None` out).
#[must_use]
pub fn channel_pick(pick: Option<u32>, server: Option<u32>) -> Option<Option<u32>> {
    match pick {
        None => Some(None),
        Some(0) => Some(Some(0)),
        Some(seconds) if is_message_retention(seconds) || Some(seconds) == server => {
            Some(Some(seconds))
        }
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_durations_are_the_servers() {
        let seconds: Vec<u32> = RETENTION_DURATIONS.iter().map(|(s, _)| *s).collect();
        assert_eq!(seconds, MESSAGE_RETENTION_CHOICES);
    }

    #[test]
    fn labels() {
        assert_eq!(label(None), "Off");
        assert_eq!(label(Some(0)), "Off");
        assert_eq!(label(Some(86_400)), "1 day");
        assert_eq!(label(Some(31_536_000)), "1 year");
        assert_eq!(label(Some(172_800)), "2 days");
        assert_eq!(label(Some(90)), "90 seconds");
    }

    #[test]
    fn the_community_dropdown() {
        let model = community_model(Some(604_800));
        let labels: Vec<&str> = model.choices.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Off", "1 day", "1 week", "1 month", "3 months", "6 months", "1 year"
            ]
        );
        assert_eq!(model.choices[0].value, None);
        assert_eq!(model.value, Some(604_800));
        // A value the list lacks is offered, so the dropdown shows it.
        let odd = community_model(Some(172_800));
        assert_eq!(odd.choices[1].value, Some(172_800));
        assert_eq!(odd.choices[1].label, "2 days");
        assert_eq!(odd.choices.len(), 8);
    }

    #[test]
    fn the_channel_dropdown() {
        let model = channel_model(None, Some(2_592_000));
        let labels: Vec<&str> = model.choices.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Use community setting (1 month)",
                "Off",
                "1 day",
                "1 week",
                "1 month",
                "3 months",
                "6 months",
                "1 year"
            ]
        );
        let values: Vec<Option<u32>> = model.choices.iter().map(|c| c.value).collect();
        assert_eq!(values[..2], [None, Some(0)]);
        let off = channel_model(Some(0), None);
        assert_eq!(off.choices[0].label, "Use community setting (Off)");
        assert_eq!(off.value, Some(0));
        assert_eq!(off.choices.len(), 8, "0 is \"Off\", not an extra choice");
    }

    #[test]
    fn what_deletes_more() {
        assert_eq!(deletes_more(None, Some(86_400)), Some(86_400), "on");
        assert_eq!(
            deletes_more(Some(604_800), Some(86_400)),
            Some(86_400),
            "shorter"
        );
        assert_eq!(deletes_more(Some(86_400), Some(604_800)), None, "longer");
        assert_eq!(deletes_more(Some(86_400), Some(86_400)), None, "same");
        assert_eq!(deletes_more(Some(86_400), None), None, "off");
        assert_eq!(deletes_more(Some(86_400), Some(0)), None, "off");
        assert_eq!(effective(None, Some(604_800)), Some(604_800));
        assert_eq!(effective(Some(0), Some(604_800)), None);
        assert_eq!(effective(Some(86_400), None), Some(86_400));
        assert_eq!(
            confirm_body(2_592_000),
            "Messages older than 1 month will start being deleted within a few minutes. This cannot be undone. Pinned messages are kept."
        );
    }

    #[test]
    fn picks() {
        assert_eq!(community_pick(None, None), Some(None));
        assert_eq!(community_pick(Some(0), Some(86_400)), Some(None));
        assert_eq!(community_pick(Some(86_400), None), Some(Some(86_400)));
        assert_eq!(community_pick(Some(1_000), None), None, "not allowed");
        assert_eq!(
            community_pick(Some(172_800), Some(172_800)),
            Some(Some(172_800))
        );
        assert_eq!(channel_pick(None, Some(0)), Some(None));
        assert_eq!(channel_pick(Some(0), None), Some(Some(0)));
        assert_eq!(channel_pick(Some(15_552_000), None), Some(Some(15_552_000)));
        assert_eq!(channel_pick(Some(3_600), None), None, "not allowed");
        assert_eq!(community_value(Some(0)), None);
        assert_eq!(community_value(Some(86_400)), Some(86_400));
    }
}
