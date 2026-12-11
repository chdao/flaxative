//! Codec negotiation as a sharer (spec §3.4, §6.3 "Codec negotiation (sharer)"; the
//! original's `ScreenShareCodecSelection.ts` and `ScreenShareCodecNegotiation.ts`).
//!
//! - [`rank_codecs`] orders the codecs this build encodes: the original's preference
//!   (`av1, h265, h264, vp9, vp8`, H.264 after VP9 and VP8 when it is encoded in software),
//!   hardware codecs first, the pinned codec in front; AV1 and H.265 only with their switches
//!   on, and only in hardware or pinned. (The original also lets "Automatic" pick AV1 in
//!   software once opted in; here AV1 is on by default, #1535, and libaom is not clamped.)
//! - [`select_codec`] picks the codec of a share, rule for rule as the original: the first
//!   ranked codec every viewer decodes; a viewer that has not advertised within
//!   [`CODEC_ADVERTISEMENT_GRACE`] limits the choice to H.264, VP9 and VP8; VP8 when nothing
//!   fits; never an upgrade away from the published codec; a change within
//!   [`CODEC_CHANGE_SUPPRESSION`] of the last change or publication waits for the window to
//!   end.
//! - Viewers are the room's participants whose voice state lists the share's key or lists
//!   nothing (no voice state, or no `viewer_stream_keys`); before the share is published,
//!   every participant.
//! - Each change of the selection goes out as op 14 with a new `media_session_id`, and a
//!   published share is republished with the new codec (`RepublishScreenShare`,
//!   break-before-make). The codec is kept when the last participant leaves.
//! - A share the room says is sent in another codec than the one it was published in
//!   ([`VoiceEvent::ScreenShareCodecRefused`], #842: `livekit-server` 1.12 does not take an
//!   H.265 offer and WebRTC then sends VP8 in software) leaves that codec out of the ranking
//!   until the room is left, and moves to the next codec at once.
//!
//! The store has no clock (issue #109): the grace of each participant and the suppression
//! window are timers ([`Effect::Schedule`]), and [`select_codec`] takes what they say
//! (`grace_over`, `suppressed`) rather than times. Messages on the migration topic are
//! never looked at: the original sends none (spec §3.4).

use std::collections::BTreeMap;
use std::time::Duration;

use fluxer_proto::rtc::{
    CODEC_NEGOTIATION_TOPIC, CodecAdvert, CodecKind, CodecMessage, NegotiationReason, SessionUpdate,
};
use fluxer_proto::stream::StreamKey;
use fluxer_proto::{GatewayEvent, Snowflake};

use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, UserAction};
use crate::ids::TimerId;
use crate::machine::MachineVoice;
use crate::voice::Voice;
use crate::voice::camera::LocalPublication;
use crate::voice::codec_advert::{is_own_identity, media_session_id};
use crate::voice::connection::VoiceConnection;
use crate::voice::live::parse_identity;
use crate::voice::port::{CodecCap, TrackSource, VideoCodec, VoiceCommand, VoiceEvent};
use crate::voice::settings::{
    CodecPreference, ScreenShareEncoderMode, ScreenShareScalabilityMode, VideoSettings,
};
use crate::voice::stream::entitlement::QualityEntitlement;
use crate::voice::stream::golive::GoLive;

/// How long a participant may take to advertise its codecs before it counts as unknown
/// (`SCREEN_SHARE_CODEC_ADVERTISEMENT_GRACE_MS`).
pub const CODEC_ADVERTISEMENT_GRACE: Duration = Duration::from_millis(3000);

/// How long after a codec change or a new publication another change waits
/// (`SCREEN_SHARE_CODEC_CHANGE_SUPPRESSION_MS`).
pub const CODEC_CHANGE_SUPPRESSION: Duration = Duration::from_millis(10_000);

/// The codecs every client is assumed to decode when one has not said
/// (`COMPATIBILITY_CODECS`).
const COMPATIBILITY_CODECS: [VideoCodec; 3] = [VideoCodec::H264, VideoCodec::Vp9, VideoCodec::Vp8];

/// What is chosen when nothing else fits (`LAST_RESORT_VIDEO_CODEC`).
const LAST_RESORT: VideoCodec = VideoCodec::Vp8;

/// The original's order when H.264 is encoded in hardware (`CODEC_PREFERENCE`).
const PREFERENCE: [VideoCodec; 5] = VideoCodec::ALL;

/// The order when H.264 is not known to be hardware (`SOFTWARE_H264_CODEC_PREFERENCE`).
const SOFTWARE_H264_PREFERENCE: [VideoCodec; 5] = [
    VideoCodec::Av1,
    VideoCodec::H265,
    VideoCodec::Vp9,
    VideoCodec::H264,
    VideoCodec::Vp8,
];

/// The order when H.264 is encoded in software only and clamped to 720p30
/// (`CLAMPED_H264_CODEC_PREFERENCE`).
const CLAMPED_H264_PREFERENCE: [VideoCodec; 5] = [
    VideoCodec::Av1,
    VideoCodec::H265,
    VideoCodec::Vp9,
    VideoCodec::Vp8,
    VideoCodec::H264,
];

/// Whether a share in `codec` would be encoded in hardware: a hardware encoder for it is
/// listed in `caps`, and the "SVC mode" does not ask an AV1 or VP9 share for temporal layers,
/// which none of this build's hardware encoders makes (#1163: the NVENC AV1 encoder takes
/// `L1T1` only; with `L1T3` WebRTC falls back to libaom). The encoder path is not looked at.
#[must_use]
pub fn hardware_encodes(caps: &[CodecCap], settings: &VideoSettings, codec: VideoCodec) -> bool {
    let layered = matches!(codec, VideoCodec::Av1 | VideoCodec::Vp9)
        && settings.scalability_mode == ScreenShareScalabilityMode::Temporal;
    !layered && caps.iter().any(|cap| cap.codec == codec && cap.hardware)
}

/// The codecs a share may use, best first (`rankScreenShareCodecs`): of the codecs in
/// `caps`, those the settings allow (AV1 and H.265 need their switches on; both also need to
/// be pinned or encoded in hardware outside the software encoder path), in the original's
/// preference order with the hardware codecs first (not on the software path, where H.264 is
/// ranked as a software codec, #231), the pinned codec in front. Never empty: VP8 when nothing is left.
///
/// AV1 in hardware or pinned only is a deviation (#1535): the original ranks a software AV1
/// first once opted in, but here AV1 is on by default, and libaom at 1080p takes more than a
/// core of a fast CPU with nothing to clamp it (only software H.264 is held to 720p30).
#[must_use]
pub fn rank_codecs(caps: &[CodecCap], settings: &VideoSettings) -> Vec<VideoCodec> {
    let supported = |codec: VideoCodec| caps.iter().any(|cap| cap.codec == codec);
    // #1163: a codec whose hardware encoder cannot make the layers asked for is software.
    let hardware_cap = |codec: VideoCodec| hardware_encodes(caps, settings, codec);
    let allowed = |codec: VideoCodec| match codec {
        VideoCodec::Av1 => settings.screen_share_av1,
        VideoCodec::H265 => settings.screen_share_hevc_opt_in,
        VideoCodec::H264 | VideoCodec::Vp9 | VideoCodec::Vp8 => true,
    };
    // `isH264SoftwareClamped`: H.264 is there, but no hardware encoder for it.
    let h264_clamped = supported(VideoCodec::H264) && !hardware_cap(VideoCodec::H264);
    let is_hardware =
        |codec: VideoCodec| hardware_cap(codec) && !(codec == VideoCodec::H264 && h264_clamped);
    let pin = pinned(settings.preferred_screen_share_codec)
        .filter(|codec| allowed(*codec) && supported(*codec));
    let software_path = settings.encoder_mode == ScreenShareEncoderMode::Software;
    let survives = |codec: VideoCodec| {
        if !allowed(codec) || !supported(codec) {
            return false;
        }
        if matches!(codec, VideoCodec::H265 | VideoCodec::Av1) {
            return pin == Some(codec) || (!software_path && is_hardware(codec));
        }
        true
    };
    // #231: on the software path H.264 is OpenH264 whatever the hardware lists, so it is
    // not ranked as a hardware codec.
    let preference = if h264_clamped {
        CLAMPED_H264_PREFERENCE
    } else if is_hardware(VideoCodec::H264) && !software_path {
        PREFERENCE
    } else {
        SOFTWARE_H264_PREFERENCE
    };
    let survivors: Vec<VideoCodec> = preference.into_iter().filter(|c| survives(*c)).collect();
    let mut ranked: Vec<VideoCodec> = if software_path {
        survivors
    } else {
        let (hardware, software): (Vec<_>, Vec<_>) =
            survivors.into_iter().partition(|codec| is_hardware(*codec));
        hardware.into_iter().chain(software).collect()
    };
    if let Some(pin) = pin {
        ranked.retain(|codec| *codec != pin);
        ranked.insert(0, pin);
    }
    if ranked.is_empty() {
        ranked.push(LAST_RESORT);
    }
    ranked
}

const fn pinned(preference: CodecPreference) -> Option<VideoCodec> {
    match preference {
        CodecPreference::Auto => None,
        CodecPreference::Av1 => Some(VideoCodec::Av1),
        CodecPreference::H265 => Some(VideoCodec::H265),
        CodecPreference::H264 => Some(VideoCodec::H264),
        CodecPreference::Vp9 => Some(VideoCodec::Vp9),
        CodecPreference::Vp8 => Some(VideoCodec::Vp8),
    }
}

/// What a viewer of the share said it decodes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewerCaps {
    /// The video codecs of its last advertisement with `decode`; `None` until it advertised.
    pub decode: Option<Vec<VideoCodec>>,
    /// It has not advertised and its [`CODEC_ADVERTISEMENT_GRACE`] is over: it counts as
    /// unknown. Within its grace a silent viewer does not count at all.
    pub grace_over: bool,
}

/// What an evaluation did to the selected codec.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionReason {
    /// The selection stays.
    Unchanged,
    /// A new codec: op 14 goes out and a published share is republished with it.
    Changed,
    /// Another codec is wanted, but the last change or publication is less than
    /// [`CODEC_CHANGE_SUPPRESSION`] ago: the selection stays until the window ends, then
    /// the share is evaluated again.
    Deferred { wanted: VideoCodec },
}

/// The outcome of [`select_codec`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    /// The codec the share uses after the evaluation.
    pub codec: VideoCodec,
    pub reason: SelectionReason,
}

/// Picks the codec of a share (`computeNegotiatedVideoCodec` with the never-upgrade and
/// suppression rules of `ScreenShareCodecNegotiation.updateSelection`).
///
/// - `local`: the codecs this build may share in, best first ([`rank_codecs`]).
/// - `viewers`: who watches (see the module docs).
/// - `published`: the codec of the share's live publication, if any; the selection never
///   moves to a codec ranked above it.
/// - `previous`: the current selection; `None` before the share's first.
/// - `suppressed`: the last change or publication is less than [`CODEC_CHANGE_SUPPRESSION`]
///   ago. The first selection is never suppressed.
#[must_use]
pub fn select_codec(
    local: &[VideoCodec],
    viewers: &[ViewerCaps],
    published: Option<VideoCodec>,
    previous: Option<VideoCodec>,
    suppressed: bool,
) -> Selection {
    let known: Vec<&[VideoCodec]> = viewers
        .iter()
        .filter_map(|viewer| viewer.decode.as_deref())
        .collect();
    let unknown = viewers
        .iter()
        .any(|viewer| viewer.decode.is_none() && viewer.grace_over);
    let all_decode = |codec: VideoCodec| known.iter().all(|decode| decode.contains(&codec));
    let negotiated = local
        .iter()
        .copied()
        .find(|codec| (!unknown || COMPATIBILITY_CODECS.contains(codec)) && all_decode(*codec))
        .unwrap_or_else(|| {
            // `selectCompatibilityFallbackCodec`.
            PREFERENCE
                .into_iter()
                .find(|codec| {
                    COMPATIBILITY_CODECS.contains(codec)
                        && local.contains(codec)
                        && all_decode(*codec)
                })
                .unwrap_or(LAST_RESORT)
        });
    let codec = match published {
        Some(published) if is_upgrade(local, published, negotiated) => published,
        _ => negotiated,
    };
    match previous {
        Some(previous) if previous == codec => Selection {
            codec,
            reason: SelectionReason::Unchanged,
        },
        Some(previous) if suppressed => Selection {
            codec: previous,
            reason: SelectionReason::Deferred { wanted: codec },
        },
        _ => Selection {
            codec,
            reason: SelectionReason::Changed,
        },
    }
}

/// `isScreenShareCodecUpgrade`: `next` is ranked above `published` in `order`.
fn is_upgrade(order: &[VideoCodec], published: VideoCodec, next: VideoCodec) -> bool {
    let rank = |codec| order.iter().position(|ranked| *ranked == codec);
    matches!((rank(published), rank(next)), (Some(published), Some(next)) if next < published)
}

/// The video codecs an advertisement says its sender decodes (`getDecodeSet`).
fn decode_set(codecs: &[CodecAdvert]) -> Vec<VideoCodec> {
    codecs
        .iter()
        .filter(|codec| codec.kind == CodecKind::Video && codec.decode)
        .filter_map(|codec| VideoCodec::from_codec_name(codec.name))
        .collect()
}

/// The negotiation of this client's own share (spec §6.1 `CodecNegotiation`): what the
/// room's participants advertised, and the codec chosen for the share.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodecNegotiation {
    /// By LiveKit identity: the video codecs each participant last said it decodes.
    adverts: BTreeMap<String, Vec<VideoCodec>>,
    /// By LiveKit identity, for participants that have not advertised: the timer of their
    /// [`CODEC_ADVERTISEMENT_GRACE`], or `None` once it is over.
    grace: BTreeMap<String, Option<TimerId>>,
    /// The codec selected for the running share; `None` without one.
    selected: Option<VideoCodec>,
    /// `media_<uuid>` of the last op 14; a new one with each change.
    media_session_id: Option<String>,
    /// How many media sessions this store has started; part of what the id is made from.
    sessions: u64,
    /// The running [`CODEC_CHANGE_SUPPRESSION`] window.
    suppression: Option<TimerId>,
    /// A change waits for the window to end; the reason of the evaluation that wanted it.
    deferred: Option<NegotiationReason>,
    /// The share's video publication last seen.
    publication: Option<String>,
    /// Codecs a share of this room was published in but sent in another (#842): the server
    /// did not take them. Left out of the ranking until the room is left.
    refused: Vec<VideoCodec>,
}

impl CodecNegotiation {
    /// The codec selected for the running share.
    #[must_use]
    pub fn selected(&self) -> Option<VideoCodec> {
        self.selected
    }

    /// The `media_session_id` of the share's last op 14.
    #[must_use]
    pub fn media_session_id(&self) -> Option<&str> {
        self.media_session_id.as_deref()
    }

    /// The timer that ends the running suppression window, if one runs.
    #[must_use]
    pub fn suppression_timer(&self) -> Option<TimerId> {
        self.suppression
    }

    /// The codecs the server did not take for a share in this room (#842).
    #[must_use]
    pub fn refused(&self) -> &[VideoCodec] {
        &self.refused
    }

    /// What a participant last said it decodes; `None` before it advertised.
    #[must_use]
    pub fn decode_of(&self, identity: &str) -> Option<&[VideoCodec]> {
        self.adverts.get(identity).map(Vec::as_slice)
    }

    /// Forgets the share's selection: it ended.
    pub(crate) fn end_share(&mut self) {
        self.selected = None;
        self.media_session_id = None;
        self.suppression = None;
        self.deferred = None;
        self.publication = None;
    }

    /// Forgets the room and the share's selection.
    fn leave_room(&mut self) {
        self.end_share();
        self.adverts.clear();
        self.grace.clear();
        self.refused.clear();
    }

    fn forget(&mut self, identity: &str) {
        self.adverts.remove(identity);
        self.grace.remove(identity);
    }
}

impl Voice {
    /// Runs the codec negotiation for one event, after the go-live machine took it in.
    /// Called only while an account is logged in.
    pub(crate) fn reduce_codec(
        &mut self,
        machine: &MachineVoice,
        event: &CoreEvent,
        me: Snowflake,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        if !self.connection.is_live() {
            self.streams.negotiation.leave_room();
            return;
        }
        let Some(connection_id) = self.connection.connection_id() else {
            return;
        };
        let reason = match event {
            CoreEvent::Voice(VoiceEvent::Data {
                identity,
                topic,
                payload,
            }) if topic == CODEC_NEGOTIATION_TOPIC => {
                if parse_identity(identity).is_none()
                    || is_own_identity(identity, me, connection_id)
                {
                    return;
                }
                let codecs = match CodecMessage::parse(payload) {
                    Ok(CodecMessage::SelectProtocol(advert)) => advert.codecs,
                    Ok(CodecMessage::SessionUpdate(update)) => update.codecs,
                    // Dropped; codec_advert logs why.
                    Ok(CodecMessage::Unknown) | Err(_) => return,
                };
                let negotiation = &mut self.streams.negotiation;
                negotiation
                    .adverts
                    .insert(identity.clone(), decode_set(&codecs));
                negotiation.grace.remove(identity);
                NegotiationReason::Data
            }
            CoreEvent::Voice(VoiceEvent::ParticipantJoined { identity }) => {
                // Not a user's connection: the live room ignores it too.
                if parse_identity(identity).is_none()
                    || is_own_identity(identity, me, connection_id)
                {
                    return;
                }
                self.start_grace(identity, effects);
                NegotiationReason::ParticipantConnected
            }
            CoreEvent::Voice(VoiceEvent::ParticipantLeft { identity }) => {
                self.streams.negotiation.forget(identity);
                // The original keeps the codec when the last participant is gone.
                if self.live.participants().next().is_none()
                    && self.streams.negotiation.selected.is_some()
                {
                    return;
                }
                NegotiationReason::ParticipantDisconnected
            }
            CoreEvent::Voice(VoiceEvent::Reconnected) => NegotiationReason::Reconnected,
            CoreEvent::Voice(VoiceEvent::LocalTrackPublished {
                sid,
                source: TrackSource::ScreenShare,
                publication: LocalPublication::Share(share),
            }) => {
                // A late publication of a share that is over is not this share's (#923).
                if self.running_codec().is_some()
                    && self.is_own_publication(*share)
                    && self.streams.negotiation.publication.as_deref() != Some(sid.as_str())
                {
                    self.streams.negotiation.publication = Some(sid.clone());
                    self.arm_suppression(effects);
                }
                return;
            }
            // #842: the share goes out in another codec than the one it was published in (the
            // server's answer did not take it). That codec is left out for this room, and a
            // running share in it moves to the next one at once: a fact, not a preference,
            // so the suppression window does not hold it back.
            CoreEvent::Voice(VoiceEvent::ScreenShareCodecRefused { asked, sent }) => {
                tracing::warn!(
                    ?asked,
                    ?sent,
                    "the screen share was not sent in its codec; that codec is left out in this \
                     room"
                );
                let running = self.running_codec().map(|(codec, _)| codec);
                let negotiation = &mut self.streams.negotiation;
                if !negotiation.refused.contains(asked) {
                    negotiation.refused.push(*asked);
                }
                // A late word on an earlier publication changes nothing more.
                if running != Some(*asked) {
                    return;
                }
                negotiation.suppression = None;
                negotiation.deferred = None;
                NegotiationReason::Manual
            }
            // What this build encodes, or what the settings allow of it, may have changed.
            CoreEvent::Voice(VoiceEvent::CodecCapabilities { .. })
            | CoreEvent::User(UserAction::SetVoiceSetting(_)) => NegotiationReason::Manual,
            // Who watches may have changed. (The original evaluates on room events only;
            // a participant that starts watching would keep a codec it cannot decode.)
            CoreEvent::Gateway(GatewayEvent::VoiceStateUpdate(_)) => NegotiationReason::Manual,
            CoreEvent::Timer(id) => {
                let negotiation = &mut self.streams.negotiation;
                if negotiation.suppression == Some(*id) {
                    negotiation.suppression = None;
                    match negotiation.deferred.take() {
                        Some(reason) => reason,
                        None => return,
                    }
                } else if let Some(running) = negotiation
                    .grace
                    .values_mut()
                    .find(|timer| **timer == Some(*id))
                {
                    *running = None;
                    NegotiationReason::ParticipantConnected
                } else {
                    return;
                }
            }
            _ => return,
        };
        self.evaluate_codec(machine, reason, me, quality, effects);
    }

    /// Starts the grace of a participant that has not advertised.
    fn start_grace(&mut self, identity: &str, effects: &mut Effects<'_>) {
        let negotiation = &self.streams.negotiation;
        if negotiation.adverts.contains_key(identity) || negotiation.grace.contains_key(identity) {
            return;
        }
        let timer = effects.schedule(CODEC_ADVERTISEMENT_GRACE);
        self.streams
            .negotiation
            .grace
            .insert(identity.to_owned(), Some(timer));
    }

    fn arm_suppression(&mut self, effects: &mut Effects<'_>) {
        self.streams.negotiation.suppression = Some(effects.schedule(CODEC_CHANGE_SUPPRESSION));
    }

    /// The codec and publication of the running share.
    fn running_codec(&self) -> Option<(VideoCodec, bool)> {
        match self.running_share()? {
            GoLive::Live {
                codec, video_sid, ..
            } => Some((*codec, video_sid.is_some())),
            _ => None,
        }
    }

    /// The codecs this build may share in, best first, without those the server did not
    /// take in this room (#842). Never empty: VP8 when nothing is left.
    fn local_ranking(&self, machine: &MachineVoice) -> Vec<VideoCodec> {
        let caps = self
            .streams
            .codecs
            .as_ref()
            .map_or(&[][..], |codecs| codecs.encode.as_slice());
        let refused = &self.streams.negotiation.refused;
        let mut ranked: Vec<VideoCodec> = rank_codecs(caps, &machine.settings.video)
            .into_iter()
            .filter(|codec| !refused.contains(codec))
            .collect();
        if ranked.is_empty() {
            ranked.push(LAST_RESORT);
        }
        ranked
    }

    /// The viewers of the share: with `published`, the participants whose voice state lists
    /// the share's key or nothing; otherwise every participant. By LiveKit identity.
    fn viewer_identities(&self, published: bool) -> Vec<String> {
        let own_key = published
            .then(|| {
                let target = self.connection.target()?;
                let connection_id = self.connection.connection_id()?;
                Some(
                    StreamKey::new(target.guild_id, Some(target.channel_id), connection_id)
                        .to_string(),
                )
            })
            .flatten();
        self.live
            .participants()
            .filter(|participant| {
                if !published {
                    return true;
                }
                match self
                    .states
                    .by_connection(&participant.connection_id)
                    .and_then(|state| state.viewer_stream_keys.as_ref())
                {
                    None => true,
                    Some(keys) => own_key.as_ref().is_some_and(|own| keys.contains(own)),
                }
            })
            .map(|participant| participant.identity.clone())
            .collect()
    }

    /// What the negotiation knows of each of `identities`.
    fn viewer_caps(&self, identities: &[String]) -> Vec<ViewerCaps> {
        let negotiation = &self.streams.negotiation;
        identities
            .iter()
            .map(|identity| ViewerCaps {
                decode: negotiation.adverts.get(identity).cloned(),
                grace_over: matches!(negotiation.grace.get(identity), Some(None)),
            })
            .collect()
    }

    /// The viewers' capabilities for an evaluation; a participant seen for the first time
    /// starts its grace.
    fn evaluated_viewers(&mut self, published: bool, effects: &mut Effects<'_>) -> Vec<ViewerCaps> {
        let identities = self.viewer_identities(published);
        for identity in &identities {
            self.start_grace(identity, effects);
        }
        self.viewer_caps(&identities)
    }

    /// The codec a share starting now would use: [`select_codec`] for every participant,
    /// without telling anyone.
    pub(crate) fn starting_codec(&self, machine: &MachineVoice) -> VideoCodec {
        let local = self.local_ranking(machine);
        let viewers = self.viewer_caps(&self.viewer_identities(false));
        select_codec(&local, &viewers, None, None, false).codec
    }

    /// The share's capture started: selects its codec and announces it (op 14).
    pub(crate) fn select_starting_codec(
        &mut self,
        machine: &MachineVoice,
        me: Snowflake,
        effects: &mut Effects<'_>,
    ) -> VideoCodec {
        let local = self.local_ranking(machine);
        let viewers = self.evaluated_viewers(false, effects);
        let selection = select_codec(&local, &viewers, None, None, false);
        self.commit_codec(
            machine,
            selection.codec,
            NegotiationReason::Manual,
            me,
            effects,
        );
        selection.codec
    }

    /// Evaluates the running share's codec, and changes it where the rules say so.
    fn evaluate_codec(
        &mut self,
        machine: &MachineVoice,
        reason: NegotiationReason,
        me: Snowflake,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        let Some((codec, published)) = self.running_codec() else {
            return;
        };
        let local = self.local_ranking(machine);
        let viewers = self.evaluated_viewers(published, effects);
        let negotiation = &self.streams.negotiation;
        let selection = select_codec(
            &local,
            &viewers,
            published.then_some(codec),
            negotiation.selected,
            negotiation.suppression.is_some(),
        );
        match selection.reason {
            SelectionReason::Unchanged => {}
            SelectionReason::Deferred { wanted } => {
                tracing::debug!(?wanted, "a screen-share codec change waits for its window");
                self.streams.negotiation.deferred.get_or_insert(reason);
            }
            SelectionReason::Changed => {
                self.commit_codec(machine, selection.codec, reason, me, effects);
                if selection.codec != codec {
                    self.set_share_codec(selection.codec);
                    effects.push(Effect::Voice(VoiceCommand::RepublishScreenShare {
                        codec: selection.codec,
                    }));
                    // The layers and the software H.264 clamp follow the codec.
                    self.refresh_share(machine, quality, effects);
                }
            }
        }
    }

    /// Takes `codec` as the selection: a new media session, op 14, a new suppression window.
    fn commit_codec(
        &mut self,
        machine: &MachineVoice,
        codec: VideoCodec,
        reason: NegotiationReason,
        me: Snowflake,
        effects: &mut Effects<'_>,
    ) {
        tracing::debug!(
            ?codec,
            reason = reason.as_str(),
            "selected a screen-share codec"
        );
        self.arm_suppression(effects);
        let media_session = {
            let negotiation = &mut self.streams.negotiation;
            negotiation.selected = Some(codec);
            negotiation.sessions = negotiation.sessions.wrapping_add(1);
            negotiation.sessions
        };
        let Some(connection_id) = self.connection.connection_id() else {
            return;
        };
        let id = media_session_id(me, connection_id, media_session);
        self.streams.negotiation.media_session_id = Some(id.clone());
        // Nothing can be sent on a connection that is down.
        if matches!(self.connection, VoiceConnection::Reconnecting { .. }) {
            return;
        }
        let codecs = self.own_advert_codecs(machine);
        let update = SessionUpdate::new(codec.codec_name(), id, reason, codecs);
        effects.push(Effect::Voice(VoiceCommand::PublishData {
            topic: CODEC_NEGOTIATION_TOPIC.to_owned(),
            payload: update.encode(),
            reliable: true,
        }));
    }
}
