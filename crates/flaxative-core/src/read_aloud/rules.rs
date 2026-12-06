//! Who hears what (read aloud spec §3.3 with Charles's Q1, §3.4): a `MESSAGE_CREATE` judged by
//! the account it arrived on, with that account's mutes, blocks and synced field 49, and the
//! machine's deafen and narration mode.

use fluxer_proto::Message;

use crate::client::{AccountKey, ClientView};
use crate::notif_settings;
use crate::settings::local::Narration;

/// Why a message is heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hear {
    /// A `/tts` message with "Enable /tts speech playback" on: from any channel (Q1).
    Tts,
    /// Automatic narration.
    Narration { current_channel_only: bool },
}

/// Whether the account `from` hears `message` (spec §3.3's order with Q1):
/// self-deafened → no; field 49 on and `message.tts` → `/tts` (any channel, own echo
/// included); own message → no; narration "Every channel" → someone else's anywhere,
/// "Current channel" → someone else's in the channel `from` shows in front (window focus does
/// not count); then a blocked author, an unknown channel or a muted channel, category, guild
/// or thread → no.
#[must_use]
pub fn hear(
    view: &ClientView<'_>,
    from: AccountKey,
    message: &Message,
    narration: Narration,
) -> Option<Hear> {
    let app = view
        .accounts
        .iter()
        .find(|(key, _)| *key == from)
        .map(|(_, app)| *app)?;
    if view.machine.voice.local.self_deaf {
        return None;
    }
    let me = app.session.user()?;
    let tts_on = crate::settings::accessibility::values(
        app.user_settings
            .queue
            .prefs()
            .map(|prefs| &prefs.accessibility),
    )
    .enable_tts_command;
    let hear = if tts_on && message.tts {
        Hear::Tts
    } else if message.author.id == me.id {
        return None;
    } else {
        match narration {
            Narration::Never => return None,
            Narration::EveryChannel => Hear::Narration {
                current_channel_only: false,
            },
            Narration::CurrentChannel => {
                let viewing = view.front == Some(from)
                    && view.machine.adding.is_none_or(|adding| adding == from)
                    && app.ui.selected_channel == Some(message.channel_id);
                if !viewing {
                    return None;
                }
                Hear::Narration {
                    current_channel_only: true,
                }
            }
        }
    };
    if notif_settings::is_blocked(app, message.author.id) {
        return None;
    }
    app.channels.by_id.get(&message.channel_id)?;
    if notif_settings::is_muted(app, message.channel_id) {
        return None;
    }
    Some(hear)
}
