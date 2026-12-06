// Copyright 2025 LiveKit, Inc.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use std::{
    collections::{HashMap, HashSet},
    fmt::Debug,
    sync::Arc,
    time::Duration,
};

use libwebrtc::prelude::*;
use livekit_protocol as proto;
use parking_lot::Mutex;
use tokio::time::timeout;

use super::{
    ClientCapability, ConnectionQuality, ParticipantInner, ParticipantKind, ParticipantKindDetail,
    ParticipantState, TrackKind,
};
use crate::{prelude::*, rtc_engine::RtcEngine, track::TrackError};

const ADD_TRACK_TIMEOUT: Duration = Duration::from_secs(5);

type TrackPublishedHandler = Box<dyn Fn(RemoteParticipant, RemoteTrackPublication) + Send>;
type TrackUnpublishedHandler = Box<dyn Fn(RemoteParticipant, RemoteTrackPublication) + Send>;
type TrackSubscribedHandler =
    Box<dyn Fn(RemoteParticipant, RemoteTrackPublication, RemoteTrack) + Send>;
type TrackUnsubscribedHandler =
    Box<dyn Fn(RemoteParticipant, RemoteTrackPublication, RemoteTrack) + Send>;
type TrackSubscriptionFailedHandler = Box<dyn Fn(RemoteParticipant, TrackSid, TrackError) + Send>;

#[derive(Default)]
struct RemoteEvents {
    track_published: Mutex<Option<TrackPublishedHandler>>,
    track_unpublished: Mutex<Option<TrackUnpublishedHandler>>,
    track_subscribed: Mutex<Option<TrackSubscribedHandler>>,
    track_unsubscribed: Mutex<Option<TrackUnsubscribedHandler>>,
    track_subscription_failed: Mutex<Option<TrackSubscriptionFailedHandler>>,
}

struct RemoteInfo {
    events: Arc<RemoteEvents>,
    auto_subscribe: bool, // better way to access this from room?
    /// fluxer-native patch (PATCHES.md): the track signals to the SFU, sent in order.
    signals: SignalQueue<proto::signal_request::Message>,
}

impl Drop for RemoteInfo {
    /// fluxer-native patch (PATCHES.md, #573): a participant that is gone sends no more.
    fn drop(&mut self) {
        self.signals.close();
    }
}

#[derive(Clone)]
pub struct RemoteParticipant {
    inner: Arc<ParticipantInner>,
    remote: Arc<RemoteInfo>,
}

impl Debug for RemoteParticipant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteParticipant")
            .field("sid", &self.sid())
            .field("identity", &self.identity())
            .field("name", &self.name())
            .field("state", &self.state())
            .finish()
    }
}

impl RemoteParticipant {
    pub(crate) fn new(
        rtc_engine: Arc<RtcEngine>,
        kind: ParticipantKind,
        kind_details: Vec<ParticipantKindDetail>,
        sid: ParticipantSid,
        identity: ParticipantIdentity,
        name: String,
        state: ParticipantState,
        metadata: String,
        attributes: HashMap<String, String>,
        joined_at: i64,
        auto_subscribe: bool,
        permission: Option<proto::ParticipantPermission>,
        client_protocol: i32,
        capabilities: Vec<ClientCapability>,
    ) -> Self {
        let signal_engine = rtc_engine.clone();
        Self {
            inner: super::new_inner(
                rtc_engine,
                sid,
                identity,
                name,
                state,
                metadata,
                attributes,
                kind,
                kind_details,
                joined_at,
                permission,
                client_protocol,
                capabilities,
            ),
            remote: Arc::new(RemoteInfo {
                events: Default::default(),
                auto_subscribe,
                signals: SignalQueue::new(
                    {
                        let rtc_engine = signal_engine.clone();
                        move || rtc_engine.session_generation()
                    },
                    move |message, session| {
                        let rtc_engine = signal_engine.clone();
                        Box::pin(async move {
                            let subscription = match &message {
                                proto::signal_request::Message::Subscription(update) => {
                                    Some((update.track_sids.clone(), update.subscribe))
                                }
                                _ => None,
                            };
                            let handed = rtc_engine.send_request_in(session, message).await;
                            if let Some((tracks, subscribe)) = subscription {
                                if handed {
                                    log::debug!(
                                        "subscriber: UpdateSubscription handed to the signal \
                                         client: tracks={:?}, subscribe={}",
                                        tracks,
                                        subscribe
                                    );
                                } else {
                                    log::debug!(
                                        "subscriber: UpdateSubscription dropped, its session \
                                         ended: tracks={:?}, subscribe={}",
                                        tracks,
                                        subscribe
                                    );
                                }
                            }
                        })
                    },
                ),
            }),
        }
    }

    /// fluxer-native patch (PATCHES.md, #573): the participant is disconnected (left, or torn
    /// down by a full reconnect): its track signals not yet sent are dropped, and no more are
    /// sent.
    pub(crate) fn close_signals(&self) {
        self.remote.signals.close();
    }

    pub(crate) fn internal_track_publications(&self) -> HashMap<TrackSid, TrackPublication> {
        self.inner.track_publications.read().clone()
    }

    pub(crate) async fn add_subscribed_media_track(
        &self,
        sid: TrackSid,
        media_track: MediaStreamTrack,
        transceiver: RtpTransceiver,
    ) {
        let wait_publication = {
            let participant = self.clone();
            let sid = sid.clone();
            async move {
                loop {
                    let publication = participant.get_track_publication(&sid);
                    if let Some(publication) = publication {
                        return publication;
                    }

                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
        };

        if let Ok(remote_publication) = timeout(ADD_TRACK_TIMEOUT, wait_publication).await {
            let track = match remote_publication.kind() {
                TrackKind::Audio => {
                    if let MediaStreamTrack::Audio(rtc_track) = media_track {
                        let audio_track = RemoteAudioTrack::new(
                            remote_publication.sid(),
                            remote_publication.name(),
                            rtc_track,
                        );
                        RemoteTrack::Audio(audio_track)
                    } else {
                        unreachable!();
                    }
                }
                TrackKind::Video => {
                    if let MediaStreamTrack::Video(rtc_track) = media_track {
                        let video_track = RemoteVideoTrack::new(
                            remote_publication.sid(),
                            remote_publication.name(),
                            rtc_track,
                        );
                        RemoteTrack::Video(video_track)
                    } else {
                        unreachable!()
                    }
                }
            };

            track.set_transceiver(Some(transceiver));

            //track.set_muted(remote_publication.is_muted());
            track.update_info(proto::TrackInfo {
                sid: remote_publication.sid().to_string(),
                name: remote_publication.name(),
                r#type: proto::TrackType::from(remote_publication.kind()) as i32,
                source: proto::TrackSource::from(remote_publication.source()) as i32,
                muted: remote_publication.is_muted(),
                ..Default::default()
            });

            self.add_publication(TrackPublication::Remote(remote_publication.clone()));
            track.enable();

            remote_publication.set_track(Some(track)); // This will fire TrackSubscribed on the
                                                       // publication
        } else {
            log::error!("could not find published track with sid: {:?}", sid);

            if let Some(track_subscription_failed) =
                self.remote.events.track_subscription_failed.lock().as_ref()
            {
                track_subscription_failed(
                    self.clone(),
                    sid.clone(),
                    TrackError::TrackNotFound(sid),
                );
            }
        }
    }

    pub(crate) fn unpublish_track(&self, sid: &TrackSid) {
        if let Some(publication) = self.get_track_publication(sid) {
            // Unsubscribe to the track if needed
            if let Some(track) = publication.track() {
                track.disable();
                publication.set_track(None); // This will fire TrackUnsubscribed on the publication
            }

            self.remove_publication(sid);

            if let Some(track_unpublished) = self.remote.events.track_unpublished.lock().as_ref() {
                track_unpublished(self.clone(), publication);
            }
        }
    }

    pub(crate) fn update_info(&self, info: proto::ParticipantInfo) {
        super::update_info(&self.inner, &Participant::Remote(self.clone()), info.clone());

        let mut valid_tracks = HashSet::<TrackSid>::new();
        for track in info.tracks {
            let track_sid = track.sid.clone().try_into().unwrap();
            if let Some(publication) = self.get_track_publication(&track_sid) {
                publication.update_info(track.clone());
            } else {
                let publication =
                    RemoteTrackPublication::new(track.clone(), None, self.remote.auto_subscribe);

                self.add_publication(TrackPublication::Remote(publication.clone()));

                // This is a new track, dispatch publish event
                if let Some(track_published) = self.remote.events.track_published.lock().as_ref() {
                    track_published(self.clone(), publication);
                }
            }

            valid_tracks.insert(track_sid);
        }

        // remove tracks that are no longer valid
        let tracks = self.inner.track_publications.read().clone();
        for sid in tracks.keys() {
            if valid_tracks.contains(sid) {
                continue;
            }

            self.unpublish_track(sid);
        }
    }

    pub(crate) fn on_track_published(
        &self,
        track_published: impl Fn(RemoteParticipant, RemoteTrackPublication) + Send + 'static,
    ) {
        *self.remote.events.track_published.lock() = Some(Box::new(track_published));
    }

    pub(crate) fn on_track_unpublished(
        &self,
        track_unpublished: impl Fn(RemoteParticipant, RemoteTrackPublication) + Send + 'static,
    ) {
        *self.remote.events.track_unpublished.lock() = Some(Box::new(track_unpublished));
    }

    pub(crate) fn on_track_subscribed(
        &self,
        track_subscribed: impl Fn(RemoteParticipant, RemoteTrackPublication, RemoteTrack)
            + Send
            + 'static,
    ) {
        *self.remote.events.track_subscribed.lock() = Some(Box::new(track_subscribed));
    }

    pub(crate) fn on_track_unsubscribed(
        &self,
        track_unsubscribed: impl Fn(RemoteParticipant, RemoteTrackPublication, RemoteTrack)
            + Send
            + 'static,
    ) {
        *self.remote.events.track_unsubscribed.lock() = Some(Box::new(track_unsubscribed));
    }

    pub(crate) fn on_track_subscription_failed(
        &self,
        track_subscription_failed: impl Fn(RemoteParticipant, TrackSid, TrackError) + Send + 'static,
    ) {
        *self.remote.events.track_subscription_failed.lock() =
            Some(Box::new(track_subscription_failed));
    }

    pub(crate) fn on_track_muted(
        &self,
        handler: impl Fn(Participant, TrackPublication) + Send + 'static,
    ) {
        super::on_track_muted(&self.inner, handler)
    }

    pub(crate) fn on_track_unmuted(
        &self,
        handler: impl Fn(Participant, TrackPublication) + Send + 'static,
    ) {
        super::on_track_unmuted(&self.inner, handler)
    }

    pub(crate) fn on_metadata_changed(
        &self,
        handler: impl Fn(Participant, String, String) + Send + 'static,
    ) {
        super::on_metadata_changed(&self.inner, handler)
    }

    pub(crate) fn on_name_changed(
        &self,
        handler: impl Fn(Participant, String, String) + Send + 'static,
    ) {
        super::on_name_changed(&self.inner, handler)
    }

    pub(crate) fn on_attributes_changed(
        &self,
        handler: impl Fn(Participant, HashMap<String, String>) + Send + 'static,
    ) {
        super::on_attributes_changed(&self.inner, handler)
    }

    pub(crate) fn on_permission_changed(
        &self,
        handler: impl Fn(Participant, Option<proto::ParticipantPermission>) + Send + 'static,
    ) {
        super::on_permission_changed(&self.inner, handler)
    }

    pub(crate) fn on_encryption_status_changed(
        &self,
        handler: impl Fn(Participant, bool) + Send + 'static,
    ) {
        super::on_encryption_status_changed(&self.inner, handler);
    }

    pub(crate) fn set_speaking(&self, speaking: bool) {
        super::set_speaking(&self.inner, &Participant::Remote(self.clone()), speaking);
    }

    pub(crate) fn set_audio_level(&self, level: f32) {
        super::set_audio_level(&self.inner, &Participant::Remote(self.clone()), level);
    }

    pub(crate) fn set_connection_quality(&self, quality: ConnectionQuality) {
        super::set_connection_quality(&self.inner, &Participant::Remote(self.clone()), quality);
    }

    pub(crate) fn add_publication(&self, publication: TrackPublication) {
        super::add_publication(
            &self.inner,
            &Participant::Remote(self.clone()),
            publication.clone(),
        );

        let TrackPublication::Remote(publication) = publication else {
            panic!("expected remote publication");
        };

        // fluxer-native patch (PATCHES.md): every signal about this participant's tracks goes
        // through one ordered queue. A task spawned per update raced the next one, so an
        // unsubscribe asked just before a subscribe could reach the SFU after it (#573).
        publication.on_subscription_update_needed({
            let signals = self.remote.signals.clone();
            let psid = self.sid();
            move |publication, subscribed| {
                let tsid: String = publication.sid().into();
                let update_subscription = proto::UpdateSubscription {
                    track_sids: vec![tsid.clone()],
                    subscribe: subscribed,
                    participant_tracks: vec![proto::ParticipantTracks {
                        participant_sid: psid.clone().into(),
                        track_sids: vec![tsid],
                    }],
                };
                signals.push(proto::signal_request::Message::Subscription(update_subscription));
            }
        });

        publication.on_subscribed({
            let events = self.remote.events.clone();
            let participant = self.clone();
            move |publication, track| {
                if let Some(track_subscribed) = events.track_subscribed.lock().as_ref() {
                    track_subscribed(participant.clone(), publication, track);
                }
            }
        });

        publication.on_unsubscribed({
            let events = self.remote.events.clone();
            let participant = self.clone();
            move |publication, track| {
                if let Some(track_unsubscribed) = events.track_unsubscribed.lock().as_ref() {
                    track_unsubscribed(participant.clone(), publication, track);
                }
            }
        });

        publication.on_enabled_status_changed({
            let signals = self.remote.signals.clone();
            move |publication, enabled| {
                let tsid: String = publication.sid().into();
                let TrackDimension(width, height) = publication.dimension();
                let update_track_settings = proto::UpdateTrackSettings {
                    track_sids: vec![tsid.clone()],
                    disabled: !enabled,
                    width,
                    height,
                    ..Default::default()
                };
                signals.push(proto::signal_request::Message::TrackSetting(update_track_settings));
            }
        });

        publication.on_video_dimensions_changed({
            let signals = self.remote.signals.clone();
            move |publication, dimension| {
                let tsid: String = publication.sid().into();
                let TrackDimension(width, height) = dimension;
                let enabled = publication.is_enabled();
                let update_track_settings = proto::UpdateTrackSettings {
                    track_sids: vec![tsid.clone()],
                    disabled: !enabled,
                    width,
                    height,
                    ..Default::default()
                };
                signals.push(proto::signal_request::Message::TrackSetting(update_track_settings));
            }
        });

        publication.on_video_quality_changed({
            let signals = self.remote.signals.clone();
            move |publication, quality| {
                let tsid: String = publication.sid().into();
                let quality: i32 = proto::VideoQuality::from(quality).into();
                let update_track_settings = proto::UpdateTrackSettings {
                    track_sids: vec![tsid.clone()],
                    quality,
                    ..Default::default()
                };

                log::info!(
                    "subscriber: sending UpdateTrackSettings to SFU: track={}, quality={:?}",
                    tsid,
                    proto::VideoQuality::try_from(quality),
                );
                signals.push(proto::signal_request::Message::TrackSetting(update_track_settings));
            }
        });
    }

    pub(crate) fn remove_publication(&self, sid: &TrackSid) -> Option<TrackPublication> {
        let publication =
            super::remove_publication(&self.inner, &Participant::Remote(self.clone()), sid);

        if let Some(publication) = publication.clone() {
            let TrackPublication::Remote(publication) = publication else {
                panic!("expected remote publication");
            };

            publication.on_subscription_update_needed(|_, _| {});
            publication.on_subscribed(|_, _| {});
            publication.on_unsubscribed(|_, _| {});
        }

        publication
    }

    pub fn get_track_publication(&self, sid: &TrackSid) -> Option<RemoteTrackPublication> {
        self.inner.track_publications.read().get(sid).map(|track| {
            if let TrackPublication::Remote(remote) = track {
                return remote.clone();
            }
            unreachable!()
        })
    }

    pub fn sid(&self) -> ParticipantSid {
        self.inner.info.read().sid.clone()
    }

    pub fn identity(&self) -> ParticipantIdentity {
        self.inner.info.read().identity.clone()
    }

    pub fn name(&self) -> String {
        self.inner.info.read().name.clone()
    }

    pub fn state(&self) -> ParticipantState {
        self.inner.info.read().state
    }

    pub fn metadata(&self) -> String {
        self.inner.info.read().metadata.clone()
    }

    pub fn attributes(&self) -> HashMap<String, String> {
        self.inner.info.read().attributes.clone()
    }

    pub fn is_speaking(&self) -> bool {
        self.inner.info.read().speaking
    }

    pub fn track_publications(&self) -> HashMap<TrackSid, RemoteTrackPublication> {
        self.inner
            .track_publications
            .read()
            .clone()
            .into_iter()
            .map(|(sid, track)| {
                if let TrackPublication::Remote(remote) = track {
                    return (sid, remote);
                }
                unreachable!()
            })
            .collect()
    }

    pub fn audio_level(&self) -> f32 {
        self.inner.info.read().audio_level
    }

    pub fn connection_quality(&self) -> ConnectionQuality {
        self.inner.info.read().connection_quality
    }

    pub fn kind(&self) -> ParticipantKind {
        self.inner.info.read().kind
    }

    pub fn kind_details(&self) -> Vec<ParticipantKindDetail> {
        self.inner.info.read().kind_details.clone()
    }

    pub fn disconnect_reason(&self) -> DisconnectReason {
        self.inner.info.read().disconnect_reason
    }

    pub fn joined_at(&self) -> i64 {
        self.inner.info.read().joined_at
    }

    pub fn permission(&self) -> Option<proto::ParticipantPermission> {
        self.inner.info.read().permission.clone()
    }

    pub fn client_protocol(&self) -> i32 {
        self.inner.info.read().client_protocol
    }

    /// The capabilities this remote participant's client advertised at join.
    pub fn capabilities(&self) -> Vec<ClientCapability> {
        self.inner.info.read().capabilities.clone()
    }

    pub fn is_encrypted(&self) -> bool {
        *self.inner.is_encrypted.read()
    }

    #[doc(hidden)]
    pub fn update_data_encryption_status(&self, is_encrypted: bool) {
        super::update_data_encryption_status(
            &self.inner,
            &super::Participant::Remote(self.clone()),
            is_encrypted,
        );
    }
}

/// fluxer-native patch (PATCHES.md, #573): signals sent in the order they were pushed.
///
/// `push` (called from synchronous callbacks) appends to a FIFO and starts a sender task when
/// none is running; that one task sends the signals one at a time, oldest first, until the
/// FIFO is empty. Whether a sender runs is decided under the FIFO's lock, both when a push
/// looks and when the sender finds the FIFO empty and stops, so no signal is left without a
/// sender.
struct SignalQueue<T> {
    shared: Arc<Mutex<Signals<T>>>,
    session: Arc<dyn Fn() -> u64 + Send + Sync>,
    send: Arc<SendSignal<T>>,
}

/// The FIFO (each signal with the session it was asked in), whether a sender task is running
/// for it, and whether it is closed (its participant is gone).
struct Signals<T> {
    pending: std::collections::VecDeque<(T, u64)>,
    sending: bool,
    closed: bool,
}

type SendSignal<T> =
    dyn Fn(T, u64) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync;

impl<T> Clone for SignalQueue<T> {
    fn clone(&self) -> Self {
        Self { shared: self.shared.clone(), session: self.session.clone(), send: self.send.clone() }
    }
}

impl<T: Send + 'static> SignalQueue<T> {
    /// `session` names the session signals are asked in now; `send` sends a signal for the
    /// session it was asked in.
    fn new(
        session: impl Fn() -> u64 + Send + Sync + 'static,
        send: impl Fn(T, u64) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>
            + Send
            + Sync
            + 'static,
    ) -> Self {
        Self {
            shared: Arc::new(Mutex::new(Signals {
                pending: Default::default(),
                sending: false,
                closed: false,
            })),
            session: Arc::new(session),
            send: Arc::new(send),
        }
    }

    /// Drops every signal not yet sent, and every signal pushed from now on: the participant
    /// they are about is disconnected (a full reconnect makes new participants, with queues
    /// of their own). A send under way finishes.
    fn close(&self) {
        let mut shared = self.shared.lock();
        shared.closed = true;
        shared.pending.clear();
    }

    /// Queues `signal` behind every signal pushed before it, and sends it in its turn, if its
    /// session is still the current one then.
    fn push(&self, signal: T) {
        let session = (self.session)();
        let start = {
            let mut shared = self.shared.lock();
            if shared.closed {
                log::debug!("a track signal was dropped: its participant is disconnected");
                return;
            }
            shared.pending.push_back((signal, session));
            !std::mem::replace(&mut shared.sending, true)
        };
        if start {
            tokio::spawn(self.clone().send_all());
        }
    }

    /// The sender: sends the oldest signal until there is none. A send that panics loses its
    /// signal only. If the task is dropped (its runtime shut down), the next push starts a
    /// new sender, which sends what was left.
    async fn send_all(self) {
        let mut running = Running { shared: &self.shared, stopped: false };
        loop {
            let next = {
                let mut shared = self.shared.lock();
                let next = shared.pending.pop_front();
                if next.is_none() {
                    // Under the lock a push takes: it sees no sender, and starts one.
                    shared.sending = false;
                    running.stopped = true;
                }
                next
            };
            let Some((next, session)) = next else { return };
            if session != (self.session)() {
                // Its session ended (a full reconnect): on the next one it could undo a newer
                // request made there.
                log::debug!("a track signal was dropped: its session ended");
                continue;
            }
            let send = &self.send;
            let mut sending = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                send(next, session)
            })) {
                Ok(sending) => sending,
                Err(_) => {
                    log::warn!("a track signal was lost: its send panicked");
                    continue;
                }
            };
            let outcome = std::future::poll_fn(|cx| {
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    sending.as_mut().poll(cx)
                })) {
                    Ok(std::task::Poll::Ready(())) => std::task::Poll::Ready(true),
                    Ok(std::task::Poll::Pending) => std::task::Poll::Pending,
                    Err(_) => std::task::Poll::Ready(false),
                }
            })
            .await;
            if !outcome {
                log::warn!("a track signal was lost: its send panicked");
            }
        }
    }
}

/// Marks the queue as having no sender when the sender task is dropped before it stopped.
struct Running<'a, T> {
    shared: &'a Mutex<Signals<T>>,
    stopped: bool,
}

impl<T> Drop for Running<'_, T> {
    fn drop(&mut self) {
        if !self.stopped {
            self.shared.lock().sending = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    };

    use parking_lot::Mutex;
    use tokio::sync::oneshot;

    use super::SignalQueue;

    type Sent<T> = Arc<Mutex<Vec<T>>>;

    /// A queue whose sends are recorded; the first send of `held` is held up until the
    /// returned sender is used.
    fn recording<T: Clone + PartialEq + Send + Sync + 'static>(
        sent: &Sent<T>,
        held: Option<T>,
    ) -> (SignalQueue<T>, oneshot::Sender<()>) {
        let (release, gate) = oneshot::channel::<()>();
        let gate = Arc::new(Mutex::new(Some(gate)));
        let sent = sent.clone();
        let queue = SignalQueue::new(
            || 0,
            move |signal: T, _| {
                let sent = sent.clone();
                let gate = if held.as_ref() == Some(&signal) { gate.lock().take() } else { None };
                Box::pin(async move {
                    if let Some(gate) = gate {
                        let _ = gate.await;
                    }
                    sent.lock().push(signal);
                })
            },
        );
        (queue, release)
    }

    /// [`recording`], with the session each signal was sent for: the one `session` holds
    /// when it was pushed.
    fn recording_in<T: Clone + PartialEq + Send + Sync + 'static>(
        session: &Arc<AtomicU64>,
        sent: &Sent<(u64, T)>,
        held: Option<T>,
    ) -> (SignalQueue<T>, oneshot::Sender<()>) {
        let (release, gate) = oneshot::channel::<()>();
        let gate = Arc::new(Mutex::new(Some(gate)));
        let current = session.clone();
        let sent = sent.clone();
        let queue = SignalQueue::new(
            move || current.load(Ordering::SeqCst),
            move |signal: T, session| {
                let sent = sent.clone();
                let gate = if held.as_ref() == Some(&signal) { gate.lock().take() } else { None };
                Box::pin(async move {
                    if let Some(gate) = gate {
                        let _ = gate.await;
                    }
                    sent.lock().push((session, signal));
                })
            },
        );
        (queue, release)
    }

    /// Lets every task that can run do so.
    async fn settle() {
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    }

    /// An unsubscribe asked just before a subscribe reaches the server first, even when the
    /// first send is slow (#573: the per-update tasks let the subscribe overtake it, and the
    /// SFU was left unsubscribed while the client waited for the track).
    #[tokio::test(flavor = "current_thread")]
    async fn signals_reach_the_server_in_the_order_they_were_asked() {
        let sent = Sent::default();
        // The first signal is held up on its way out, as a busy runtime or a send waiting for
        // the signalling lock may hold it.
        let (queue, release) = recording(&sent, Some(false));

        queue.push(false);
        queue.push(true);
        settle().await;
        assert_eq!(*sent.lock(), Vec::<bool>::new(), "nothing overtakes the held signal");
        release.send(()).expect("the first signal is waiting");
        settle().await;
        assert_eq!(*sent.lock(), vec![false, true]);
    }

    /// Deafen, then a full reconnect, then undeafen (review of #573, caveat c). The old
    /// participant's queue still holds the unsubscribe (the subscribe before it is held up on
    /// its way out) when the new participant's queue sends the subscribe on the new session.
    /// The stale unsubscribe must not follow it there, or the new session ends unsubscribed
    /// although the last request was to subscribe.
    #[tokio::test(flavor = "current_thread")]
    async fn a_signal_of_an_ended_session_is_not_sent_on_the_next_one() {
        let session = Arc::new(AtomicU64::new(1));
        let sent = Sent::default();
        let (old, release) = recording_in(&session, &sent, Some(true));
        old.push(true);
        settle().await; // on its way out, held up
        old.push(false); // deafen: queued behind it

        session.store(2, Ordering::SeqCst); // the full reconnect closes session 1
        let (new, _) = recording_in(&session, &sent, None);
        new.push(true); // undeafen, asked of the new participant
        settle().await;
        release.send(()).expect("the old subscribe is waiting");
        settle().await;

        assert_eq!(*sent.lock(), vec![(2, true), (1, true)], "the stale unsubscribe is dropped");
    }

    /// The same sequence when the old participant is disconnected (its queue closed) before
    /// the session changes: nothing more of the old queue goes out, pushed before or after.
    #[tokio::test(flavor = "current_thread")]
    async fn a_closed_queue_sends_nothing_more() {
        let session = Arc::new(AtomicU64::new(1));
        let sent = Sent::default();
        let (old, release) = recording_in(&session, &sent, Some(true));
        old.push(true);
        settle().await; // on its way out, held up
        old.push(false); // deafen: queued behind it

        old.close(); // the participant is disconnected
        old.push(false);
        let (new, _) = recording_in(&session, &sent, None);
        new.push(true);
        settle().await;
        release.send(()).expect("the old subscribe is waiting");
        settle().await;

        assert_eq!(*sent.lock(), vec![(1, true), (1, true)], "no unsubscribe went out");
    }

    /// One task sends a queue's signals, however many are pushed while a send is held up
    /// (a long resume): the waiting signals do not each keep a task waiting (review of #573,
    /// caveat b).
    #[tokio::test(flavor = "current_thread")]
    async fn one_task_sends_however_many_are_waiting() {
        let sent = Sent::default();
        let (queue, release) = recording(&sent, Some(0u32));
        for n in 0..50u32 {
            queue.push(n);
        }
        settle().await;
        let tasks = tokio::runtime::Handle::current().metrics().num_alive_tasks();
        assert_eq!(tasks, 1, "tasks alive while the first send is held up");
        release.send(()).expect("the first signal is waiting");
        settle().await;
        assert_eq!(*sent.lock(), (0..50).collect::<Vec<_>>());
    }

    /// A task dropped while sending (its runtime shut down) does not leave the queue one
    /// behind: the next push sends what was waiting, then itself (review of #573, caveat a).
    #[test]
    fn a_dropped_sender_task_does_not_leave_the_queue_behind() {
        let sent = Sent::default();
        let (queue, _release) = recording(&sent, Some(1u32));
        let first = tokio::runtime::Builder::new_current_thread().build().unwrap();
        first.block_on(async {
            queue.push(1); // held up on its way out
            settle().await;
            queue.push(2);
            settle().await;
        });
        drop(first); // its tasks are dropped, the held send with them

        let second = tokio::runtime::Builder::new_current_thread().build().unwrap();
        second.block_on(async {
            queue.push(3);
            settle().await;
        });
        assert_eq!(*sent.lock(), vec![2, 3]);
    }

    /// Pushes from another thread just as the queue's sender finishes (the lost wake-up race
    /// of a single sender: it finds the queue empty, a push sees it still running and starts
    /// none, the sender stops, and the signal waits for good). Each round pushes one signal,
    /// then a second one a varying moment later, and waits until both are sent: every signal
    /// is sent exactly once, in push order, and none is left waiting.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn pushes_racing_the_sender_are_all_sent_once_in_order() {
        const ROUNDS: u32 = 3000;
        let sent: Sent<u32> = Sent::default();
        let (queue, _release) = recording(&sent, None);
        let pusher = {
            let (queue, sent) = (queue.clone(), sent.clone());
            let runtime = tokio::runtime::Handle::current();
            std::thread::spawn(move || {
                let _entered = runtime.enter();
                for round in 0..ROUNDS {
                    queue.push(2 * round);
                    for _ in 0..(round % 200) * 10 {
                        std::hint::spin_loop();
                    }
                    queue.push(2 * round + 1);
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
                    while sent.lock().len() < 2 * (round as usize + 1) {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "round {round}: a signal was never sent ({} of {})",
                            sent.lock().len(),
                            2 * (round + 1)
                        );
                        std::thread::yield_now();
                    }
                }
            })
        };
        tokio::task::spawn_blocking(move || pusher.join()).await.unwrap().expect("every round");
        // Nothing more arrives afterwards (no signal sent twice).
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let sent = sent.lock();
        assert_eq!(sent.len(), 2 * ROUNDS as usize, "every signal sent once");
        assert!(sent.iter().copied().eq(0..2 * ROUNDS), "in push order");
    }

    /// A send that panics loses that signal only: the ones after it are still sent.
    #[tokio::test(flavor = "current_thread")]
    async fn a_send_that_panics_loses_only_its_signal() {
        let sent: Sent<u32> = Sent::default();
        let queue = SignalQueue::new(|| 0, {
            let sent = sent.clone();
            move |n: u32, _| {
                let sent = sent.clone();
                Box::pin(async move {
                    tokio::task::yield_now().await;
                    assert_ne!(n, 2, "this send panics (on purpose)");
                    sent.lock().push(n);
                })
            }
        });
        for n in 1..=4 {
            queue.push(n);
        }
        settle().await;
        assert_eq!(*sent.lock(), vec![1, 3, 4]);
    }
}
