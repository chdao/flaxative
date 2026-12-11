//! The active-share menu
//! (`fork:fluxer_app/src/features/voice/components/ActiveScreenShareMenu.tsx`): "Stop
//! streaming" (danger), "Change stream" (the picker in switch mode), "Share a capture
//! device…" where the in-app picker is not offered (Capture card spec §3), then the compact live
//! stream settings ([`settings_menu::compact_live`]: "Stream quality", "Share stream
//! audio"; the original shows them on the desktop app only, which this client is).

use flaxative_core::App;
use flaxative_i18n::t;

use super::{
    CHANGE_STREAM, Entry, Message, STOP_STREAMING, device_row, offers_device_row, settings_menu,
};

/// The rows of the active-share menu.
#[must_use]
pub fn entries(app: &App) -> Vec<Entry> {
    let mut entries = vec![
        Entry::Action {
            label: t(STOP_STREAMING),
            danger: true,
            on_press: Message::Stop,
        },
        Entry::Action {
            label: t(CHANGE_STREAM),
            danger: false,
            on_press: Message::ChangeStream,
        },
    ];
    if offers_device_row(app) {
        entries.push(device_row());
    }
    entries.extend(settings_menu::compact_live(app));
    entries
}
