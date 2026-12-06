//! Stream previews (spec §3.6, §6.3 "Previews (sharer)" and "Previews (viewer)"): the
//! thumbnails the sidebar's hover card, the stream tiles and the watch overlay show of a
//! stream nobody here watches yet. The store decides when to upload and when to fetch; the
//! runtime does the HTTP, encodes the JPEG of the latest captured frame and puts fetched
//! images into the `FrameBus` under `Preview { key }`. No pixel, upload URL or token is
//! ever in the store.
//!
//! **Sharer** (the original's `StreamPreviewUploadScheduler` and
//! `useScreensharePreviewUploader`). While this client's share is published and the privacy
//! switch ([`VoiceSettings::disable_stream_previews`]) is off:
//!
//! - an upload ([`ApiRequest::UploadStreamPreview`]) goes out at once, then every
//!   [`PREVIEW_BOOTSTRAP_INTERVAL`] until one succeeded
//!   ([`ApiResult::StreamPreviewUploaded`]) or [`PREVIEW_BOOTSTRAP_ATTEMPTS`] were made;
//! - after that, an upload every [`PREVIEW_UPLOAD_INTERVAL`] ± [`PREVIEW_UPLOAD_JITTER`]
//!   ([`upload_delay`]) while someone watches the share, and a check every
//!   [`PREVIEW_IDLE_POLL`] while nobody does; a first viewer arriving uploads at once (the
//!   original's "wake on demand");
//! - the privacy switch, stopping the share or losing the connection end the uploads at
//!   once: the pending turn does nothing. Switched off again, the schedule starts over.
//!
//! **Viewer** (the original's `useStreamPreview`). The previews of the streams of the
//! selected channel, and of a stream the user hovers ([`UserAction::RequestStreamPreview`]),
//! are fetched ([`ApiRequest::FetchStreamPreview`]) and fetched again every
//! [`PREVIEW_REFRESH_INTERVAL`]; while the server has none ([`ApiResult::StreamPreview`]
//! with `found: false`, its 404) every [`PREVIEW_BOOTSTRAP_INTERVAL`] for the first
//! [`PREVIEW_BOOTSTRAP_ATTEMPTS`] answers. A hover keeps a stream fetched until its next
//! answer with an image (a hover within the minute refreshes it when the minute is over).
//! The own share is never fetched; what was known of a stream goes when it ends.
//!
//! The store has no clock and no randomness (issue #109): the schedules are timers
//! ([`Effect::Schedule`](crate::Effect::Schedule)) and the jitter is derived from the key
//! and the number of the upload ([`jitter`]), where the original draws it at random.
//!
//! [`VoiceSettings::disable_stream_previews`]: crate::voice::VoiceSettings::disable_stream_previews
//! [`ApiRequest::UploadStreamPreview`]: crate::ApiRequest::UploadStreamPreview
//! [`ApiRequest::FetchStreamPreview`]: crate::ApiRequest::FetchStreamPreview
//! [`ApiResult::StreamPreviewUploaded`]: crate::ApiResult::StreamPreviewUploaded
//! [`ApiResult::StreamPreview`]: crate::ApiResult::StreamPreview
//! [`UserAction::RequestStreamPreview`]: crate::UserAction::RequestStreamPreview

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use fluxer_proto::Snowflake;
use fluxer_proto::gateway::VoiceState;
use fluxer_proto::stream::StreamKey;

use crate::app::App;
use crate::effect::{ApiRequest, Effects};
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::{EffectId, TimerId};
use crate::machine::MachineVoice;
use crate::voice::Voice;

/// The bootstrap's pace, and the viewer's retry while the server has no preview
/// (`STREAM_PREVIEW_INITIAL_UPLOAD_INTERVAL_MS`).
pub const PREVIEW_BOOTSTRAP_INTERVAL: Duration = Duration::from_millis(1000);
/// How many bootstrap uploads, and how many fast retries of a missing preview
/// (`STREAM_PREVIEW_INITIAL_UPLOAD_MAX_ATTEMPTS`).
pub const PREVIEW_BOOTSTRAP_ATTEMPTS: u32 = 10;
/// The steady upload interval while someone watches (`STREAM_PREVIEW_UPLOAD_INTERVAL_MS`).
pub const PREVIEW_UPLOAD_INTERVAL: Duration = Duration::from_secs(4 * 60);
/// How far a steady upload may move from [`PREVIEW_UPLOAD_INTERVAL`], either way
/// (`STREAM_PREVIEW_UPLOAD_JITTER_MS`).
pub const PREVIEW_UPLOAD_JITTER: Duration = Duration::from_secs(60);
/// How often a share nobody watches checks again (`STREAM_PREVIEW_DEMAND_IDLE_POLL_MS`).
pub const PREVIEW_IDLE_POLL: Duration = Duration::from_secs(5);
/// How often a viewer fetches a preview again (`STREAM_PREVIEW_REFRESH_INTERVAL_MS`).
pub const PREVIEW_REFRESH_INTERVAL: Duration = Duration::from_secs(60);

/// What a view knows of a stream's preview; the image itself is in the `FrameBus` under
/// `Preview { key }`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreviewState {
    /// How many images were fetched; 0 for none yet. A view uploads the bus's image again
    /// when it changes.
    pub version: u64,
    /// The server's last answer was that there is no preview (yet): the view shows its
    /// placeholder ("No preview yet") rather than an older image.
    pub missing: bool,
}

/// What [`preview_state`] gives for `key`.
#[must_use]
pub fn preview_state(app: &App, key: &StreamKey) -> PreviewState {
    app.voice.streams.previews.state(key)
}

/// The jitter of the `n`-th steady upload of the share `key`, from 0 to twice
/// [`PREVIEW_UPLOAD_JITTER`]: the upload waits [`PREVIEW_UPLOAD_INTERVAL`] −
/// [`PREVIEW_UPLOAD_JITTER`] + this, which is 4 min ± 60 s ([`upload_delay`]). Derived from
/// the key and `n` alone, so the same share always has the same schedule and two shares
/// rarely upload in step.
#[must_use]
pub fn jitter(key: &StreamKey, n: u64) -> Duration {
    // FNV-1a over the key and the count, then the SplitMix64 finaliser: stable across
    // builds and platforms, unlike `std`'s hashers.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.to_string().bytes().chain(n.to_le_bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash = (hash ^ (hash >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    hash = (hash ^ (hash >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    hash ^= hash >> 31;
    let span = u64::try_from(PREVIEW_UPLOAD_JITTER.as_millis() * 2).unwrap_or(u64::MAX);
    Duration::from_millis(hash % (span + 1))
}

/// How long after the `n`-th steady upload of `key` the next one goes out.
#[must_use]
pub fn upload_delay(key: &StreamKey, n: u64) -> Duration {
    PREVIEW_UPLOAD_INTERVAL - PREVIEW_UPLOAD_JITTER + jitter(key, n)
}

/// The previews part of [`Streams`](crate::voice::Streams): the own share's upload
/// schedule and what is known of the others' previews.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Previews {
    /// The streams whose preview was shown or asked for, while they last.
    fetched: BTreeMap<StreamKey, Fetched>,
    /// The own share's uploads, while they run.
    upload: Option<Upload>,
}

impl Previews {
    /// What is known of `key`'s preview; the default for a stream never fetched.
    #[must_use]
    pub fn state(&self, key: &StreamKey) -> PreviewState {
        self.fetched
            .get(key)
            .map(|fetched| fetched.state)
            .unwrap_or_default()
    }

    /// Whether the own share uploads previews (it is published and the privacy switch is
    /// off).
    #[must_use]
    pub fn is_uploading(&self) -> bool {
        self.upload.is_some()
    }
}

/// One stream's preview, as a viewer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Fetched {
    state: PreviewState,
    /// The answers in a row that there is none.
    misses: u32,
    /// The fetch on its way.
    fetching: Option<EffectId>,
    /// The fetch is not due before this fires.
    timer: Option<TimerId>,
    /// Hovered since the last answer with an image: fetched even outside the shown channel.
    requested: bool,
}

impl Fetched {
    fn is_idle(&self) -> bool {
        self.fetching.is_none() && self.timer.is_none()
    }
}

/// The own share's upload schedule.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Upload {
    key: StreamKey,
    channel_id: Snowflake,
    /// Uploads made before the first success.
    attempts: u32,
    /// One upload succeeded: the bootstrap is over.
    uploaded: bool,
    /// Steady uploads made, which picks the next one's jitter.
    steady: u64,
    /// The next turn of the schedule.
    timer: Option<TimerId>,
    /// Someone watched the share at the last look.
    demand: bool,
}

impl Upload {
    fn bootstrapping(&self) -> bool {
        !self.uploaded && self.attempts < PREVIEW_BOOTSTRAP_ATTEMPTS
    }
}

impl Voice {
    /// Runs the preview schedules for one event, after the selection (`selected_channel`)
    /// and the voice states took it in. Called only while an account is logged in.
    pub(crate) fn reduce_previews(
        &mut self,
        machine: &MachineVoice,
        event: &CoreEvent,
        me: Snowflake,
        selected_channel: Option<Snowflake>,
        effects: &mut Effects<'_>,
    ) {
        // About 40 level reports a second; none changes a schedule.
        if matches!(event, CoreEvent::Audio(_)) {
            return;
        }
        let live = self.live_stream_keys();
        self.on_preview_event(event, &live, effects);
        self.sync_upload(machine, me, effects);
        self.sync_fetches(&live, selected_channel, effects);
    }

    fn on_preview_event(
        &mut self,
        event: &CoreEvent,
        live: &BTreeSet<StreamKey>,
        effects: &mut Effects<'_>,
    ) {
        let previews = &mut self.streams.previews;
        match event {
            CoreEvent::Timer(id) => {
                if let Some(upload) = previews.upload.as_mut()
                    && upload.timer == Some(*id)
                {
                    upload.timer = None;
                    let demand = upload.demand;
                    drive_upload(upload, demand, effects);
                }
                if let Some(fetched) = previews
                    .fetched
                    .values_mut()
                    .find(|fetched| fetched.timer == Some(*id))
                {
                    // Fetched again below if it is still wanted.
                    fetched.timer = None;
                }
            }
            CoreEvent::Api(ApiResult::StreamPreviewUploaded) => {
                if let Some(upload) = previews.upload.as_mut() {
                    upload.uploaded = true;
                }
            }
            CoreEvent::Api(ApiResult::StreamPreview { key, found }) => {
                if let Some(fetched) = previews.fetched.get_mut(key) {
                    fetched.fetching = None;
                    let wait = if *found {
                        fetched.state.version += 1;
                        fetched.state.missing = false;
                        fetched.misses = 0;
                        fetched.requested = false;
                        PREVIEW_REFRESH_INTERVAL
                    } else {
                        fetched.state.missing = true;
                        fetched.misses = fetched.misses.saturating_add(1);
                        if fetched.misses < PREVIEW_BOOTSTRAP_ATTEMPTS {
                            PREVIEW_BOOTSTRAP_INTERVAL
                        } else {
                            fetched.requested = false;
                            PREVIEW_REFRESH_INTERVAL
                        }
                    };
                    fetched.timer = Some(effects.schedule(wait));
                }
            }
            CoreEvent::EffectFailed { id, .. } => {
                if let Some(fetched) = previews
                    .fetched
                    .values_mut()
                    .find(|fetched| fetched.fetching == Some(*id))
                {
                    fetched.fetching = None;
                    fetched.requested = false;
                    fetched.timer = Some(effects.schedule(PREVIEW_REFRESH_INTERVAL));
                }
            }
            CoreEvent::User(UserAction::RequestStreamPreview(key)) if live.contains(key) => {
                previews.fetched.entry(key.clone()).or_default().requested = true;
            }
            _ => {}
        }
    }

    /// Starts, keeps or ends the own share's uploads, and uploads at once when a first
    /// viewer arrives after the bootstrap.
    fn sync_upload(&mut self, machine: &MachineVoice, me: Snowflake, effects: &mut Effects<'_>) {
        let wanted = if machine.settings.disable_stream_previews {
            None
        } else {
            self.uploading_share()
        };
        let Some((key, channel_id)) = wanted else {
            self.streams.previews.upload = None;
            return;
        };
        let demand = self.has_viewers(&key, me);
        let previews = &mut self.streams.previews;
        match previews.upload.as_mut() {
            Some(upload) if upload.key == key && upload.channel_id == channel_id => {
                let woken = demand && !upload.demand && !upload.bootstrapping();
                upload.demand = demand;
                if woken {
                    drive_upload(upload, demand, effects);
                }
            }
            _ => {
                let mut upload = Upload {
                    key,
                    channel_id,
                    attempts: 0,
                    uploaded: false,
                    steady: 0,
                    timer: None,
                    demand,
                };
                drive_upload(&mut upload, demand, effects);
                previews.upload = Some(upload);
            }
        }
    }

    /// The own share's key and channel while the room has its video published.
    fn uploading_share(&self) -> Option<(StreamKey, Snowflake)> {
        let target = self.connection.target()?;
        let key = self.own_stream_key(target)?;
        let key = key.parse::<StreamKey>().ok()?;
        Some((key, target.channel_id))
    }

    /// Whether anyone but this user watches `key` (the original's spectator demand).
    fn has_viewers(&self, key: &StreamKey, me: Snowflake) -> bool {
        let own_connection = self.connection.connection_id();
        self.states.iter().any(|state| {
            state.user_id != me
                && own_connection != Some(state.connection_id.as_str())
                && lists_key(state, key)
        })
    }

    /// Forgets the streams that ended, and fetches what is due: the streams of the
    /// selected channel and the hovered ones.
    fn sync_fetches(
        &mut self,
        live: &BTreeSet<StreamKey>,
        selected_channel: Option<Snowflake>,
        effects: &mut Effects<'_>,
    ) {
        let fetched = &mut self.streams.previews.fetched;
        fetched.retain(|key, _| live.contains(key));
        if let Some(channel) = selected_channel {
            for key in live.iter().filter(|key| key.channel_id == Some(channel)) {
                fetched.entry(key.clone()).or_default();
            }
        }
        for (key, record) in fetched.iter_mut() {
            let shown = selected_channel.is_some() && key.channel_id == selected_channel;
            if record.is_idle() && (shown || record.requested) {
                record.fetching =
                    Some(effects.api(ApiRequest::FetchStreamPreview { key: key.clone() }));
            }
        }
    }

    /// The keys of everyone's shares but this connection's own.
    fn live_stream_keys(&self) -> BTreeSet<StreamKey> {
        let own_connection = self.connection.connection_id();
        self.states
            .iter()
            .filter(|state| own_connection != Some(state.connection_id.as_str()))
            .filter_map(|state| {
                let channel_id = state.channel_id?;
                state.self_stream.then(|| {
                    StreamKey::new(
                        state.guild_id,
                        Some(channel_id),
                        state.connection_id.clone(),
                    )
                })
            })
            .collect()
    }
}

/// One turn of the upload schedule (the original's `StreamPreviewUploadScheduler::decide`):
/// upload or not, and when to look again.
fn drive_upload(upload: &mut Upload, demand: bool, effects: &mut Effects<'_>) {
    let wait = if upload.bootstrapping() {
        upload.attempts += 1;
        send_upload(upload, effects);
        PREVIEW_BOOTSTRAP_INTERVAL
    } else if demand {
        send_upload(upload, effects);
        let wait = upload_delay(&upload.key, upload.steady);
        upload.steady = upload.steady.wrapping_add(1);
        wait
    } else {
        PREVIEW_IDLE_POLL
    };
    upload.timer = Some(effects.schedule(wait));
}

fn send_upload(upload: &Upload, effects: &mut Effects<'_>) {
    effects.api(ApiRequest::UploadStreamPreview {
        key: upload.key.clone(),
        channel_id: upload.channel_id,
    });
}

/// Whether a voice state watches `key`. Keys that do not parse watch nothing.
fn lists_key(state: &VoiceState, key: &StreamKey) -> bool {
    state.viewer_stream_keys.as_ref().is_some_and(|keys| {
        keys.iter()
            .any(|raw| raw.parse::<StreamKey>().is_ok_and(|parsed| parsed == *key))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_delay_stays_within_four_minutes_give_or_take_one() {
        let key = StreamKey::new(Some(Snowflake(1)), Some(Snowflake(2)), "conn");
        for n in [0, 1, 2, 1000, u64::MAX] {
            let delay = upload_delay(&key, n);
            assert!(delay >= Duration::from_secs(180) && delay <= Duration::from_secs(300));
        }
    }
}
