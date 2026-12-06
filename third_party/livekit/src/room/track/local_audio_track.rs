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

use core::panic;
use std::{fmt::Debug, sync::Arc};

use libwebrtc::{prelude::*, stats::RtcStats};
use livekit_protocol as proto;

use super::TrackInner;
use crate::{prelude::*, rtc_engine::lk_runtime::LkRuntime};

#[derive(Clone)]
pub struct LocalAudioTrack {
    inner: Arc<TrackInner>,
    source: RtcAudioSource,
}

impl Debug for LocalAudioTrack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalAudioTrack")
            .field("sid", &self.sid())
            .field("name", &self.name())
            .field("source", &self.source())
            .finish()
    }
}

impl LocalAudioTrack {
    pub(crate) fn new(name: String, rtc_track: RtcAudioTrack, source: RtcAudioSource) -> Self {
        Self {
            inner: Arc::new(super::new_inner(
                "TR_unknown".to_owned().try_into().unwrap(),
                name,
                TrackKind::Audio,
                MediaStreamTrack::Audio(rtc_track),
            )),
            source,
        }
    }

    pub fn create_audio_track(name: &str, source: RtcAudioSource) -> LocalAudioTrack {
        let rtc_track = match source.clone() {
            #[cfg(not(target_arch = "wasm32"))]
            RtcAudioSource::Native(native_source) => {
                use libwebrtc::peer_connection_factory::native::PeerConnectionFactoryExt;
                LkRuntime::instance()
                    .pc_factory()
                    .create_audio_track(&libwebrtc::native::create_random_uuid(), native_source)
            }
            #[cfg(not(target_arch = "wasm32"))]
            RtcAudioSource::Device => {
                // Create an audio track that uses the Platform ADM for capture.
                // Use PlatformAudio::new() to enable platform audio before creating this track.
                use libwebrtc::peer_connection_factory::native::PeerConnectionFactoryExt;
                LkRuntime::instance()
                    .pc_factory()
                    .create_device_audio_track(&libwebrtc::native::create_random_uuid())
            }
            #[allow(unreachable_patterns)]
            _ => panic!("unsupported audio source"),
        };
        Self::new(name.to_string(), rtc_track, source)
    }

    pub fn sid(&self) -> TrackSid {
        self.inner.info.read().sid.clone()
    }

    pub fn name(&self) -> String {
        self.inner.info.read().name.clone()
    }

    pub fn kind(&self) -> TrackKind {
        self.inner.info.read().kind
    }

    pub fn source(&self) -> TrackSource {
        self.inner.info.read().source
    }

    pub fn stream_state(&self) -> StreamState {
        self.inner.info.read().stream_state
    }

    pub fn is_enabled(&self) -> bool {
        self.inner.rtc_track.enabled()
    }

    pub fn enable(&self) {
        self.inner.rtc_track.set_enabled(true);
    }

    pub fn disable(&self) {
        self.inner.rtc_track.set_enabled(false);
    }

    pub fn is_muted(&self) -> bool {
        self.inner.info.read().muted
    }

    pub fn mute(&self) {
        super::set_muted(&self.inner, &Track::LocalAudio(self.clone()), true);
    }

    pub fn unmute(&self) {
        super::set_muted(&self.inner, &Track::LocalAudio(self.clone()), false);
    }

    pub fn rtc_track(&self) -> RtcAudioTrack {
        if let MediaStreamTrack::Audio(audio) = self.inner.rtc_track.clone() {
            return audio;
        }
        unreachable!();
    }

    pub fn rtc_source(&self) -> RtcAudioSource {
        self.source.clone()
    }

    pub fn is_remote(&self) -> bool {
        false
    }

    pub async fn get_stats(&self) -> RoomResult<Vec<RtcStats>> {
        super::local_track::get_stats(&self.inner).await
    }

    pub(crate) fn on_muted(&self, f: impl Fn(Track) + Send + 'static) {
        self.inner.events.lock().muted.replace(Box::new(f));
    }

    pub(crate) fn on_unmuted(&self, f: impl Fn(Track) + Send + 'static) {
        self.inner.events.lock().unmuted.replace(Box::new(f));
    }

    pub(crate) fn transceiver(&self) -> Option<RtpTransceiver> {
        self.inner.info.read().transceiver.clone()
    }

    /// Changes the published track's RTP sender parameters in place (`RtpSender::
    /// set_parameters`): `update` is given the sender's current parameters (the encodings'
    /// `max_bitrate`) and what it leaves there is applied, with no new publish. An error when
    /// the track is not published, or when libwebrtc refuses the parameters (nothing then
    /// changes). (fluxer-native patch, see PATCHES.md, #1561.)
    pub fn update_sender_parameters(
        &self,
        update: impl FnOnce(&mut RtpParameters),
    ) -> Result<(), RtcError> {
        let sender =
            self.transceiver().map(|transceiver| transceiver.sender()).ok_or_else(|| RtcError {
                error_type: RtcErrorType::InvalidState,
                message: "the track is not published".to_owned(),
            })?;
        let mut parameters = sender.parameters();
        update(&mut parameters);
        sender.set_parameters(parameters)
    }

    /// The published track's RTP sender parameters, `None` when it is not published.
    /// (fluxer-native patch, see PATCHES.md, #1561.)
    pub fn sender_parameters(&self) -> Option<RtpParameters> {
        self.transceiver().map(|transceiver| transceiver.sender().parameters())
    }

    pub(crate) fn set_transceiver(&self, transceiver: Option<RtpTransceiver>) {
        self.inner.info.write().transceiver = transceiver;
    }

    pub(crate) fn update_info(&self, info: proto::TrackInfo) {
        super::update_info(&self.inner, &Track::LocalAudio(self.clone()), info);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// fluxer-native patch (PATCHES.md, #1561): a published audio track's sender parameters
    /// change in place; an unpublished track says so and changes nothing.
    #[tokio::test]
    async fn sender_parameters_change_in_place() {
        use libwebrtc::audio_source::{native::NativeAudioSource, AudioSourceOptions};

        let source = NativeAudioSource::new(AudioSourceOptions::default(), 48_000, 1, 0);
        let track =
            LocalAudioTrack::create_audio_track("microphone", RtcAudioSource::Native(source));
        assert!(track.sender_parameters().is_none());
        let refused = track.update_sender_parameters(|_| {}).unwrap_err();
        assert_eq!(refused.error_type, RtcErrorType::InvalidState);

        let factory = LkRuntime::instance().pc_factory().clone();
        let pc = factory.create_peer_connection(RtcConfiguration::default()).unwrap();
        let transceiver = pc
            .add_transceiver(
                MediaStreamTrack::Audio(track.rtc_track()),
                RtpTransceiverInit {
                    direction: RtpTransceiverDirection::SendOnly,
                    stream_ids: vec!["microphone".to_owned()],
                    send_encodings: vec![RtpEncodingParameters {
                        max_bitrate: Some(64_000),
                        ..RtpEncodingParameters::default()
                    }],
                },
            )
            .unwrap();
        track.set_transceiver(Some(transceiver));

        track
            .update_sender_parameters(|parameters| {
                for encoding in &mut parameters.encodings {
                    encoding.max_bitrate = Some(128_000);
                }
            })
            .unwrap();
        let now = track.sender_parameters().unwrap();
        assert_eq!(now.encodings.len(), 1);
        assert_eq!(now.encodings[0].max_bitrate, Some(128_000));
    }
}
