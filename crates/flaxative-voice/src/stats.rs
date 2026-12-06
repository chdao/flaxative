//! The RTC statistics of one video, for the stream details panel (#1166): what
//! [`LiveKitRoom`](crate::LiveKitRoom) answers to [`Room::stats_reader`](crate::Room::stats_reader).
//!
//! A sent video (this client's screen share or camera) is read from its sender
//! (`RTCRtpSender.getStats`: `outbound-rtp` per encoding with its `codec`, `media-source` and
//! `remote-inbound-rtp`, and the transport's `candidate-pair`); the screen share's sound from
//! its own sender. A received video is read from its receiver (`inbound-rtp` and its
//! `codec`), with what the room says of the publication (simulcast, top layer size). The
//! numbers are passed on as they are: the store computes the rates from two readings.
//!
//! What the vendored SDK does not carry is not reported: its `scalabilityMode` field is
//! spelled `scalibilityMode` and never filled (the store uses the mode the share was
//! published with instead).

use std::sync::Arc;
use std::time::Duration;

use flaxative_core::voice::VideoCodec;
use flaxative_core::voice::details::{
    DetailsTarget, QualityLimit, ReceivedStats, SentAudio, SentLayer, SentStats, TrackStats,
};
use livekit as lk;
use livekit::webrtc::stats::{QualityLimitationReason, RtcStats};

use crate::room::StatsRead;

/// How long a reading may take before it is given up.
const READ_TIMEOUT: Duration = Duration::from_secs(1);

/// A reading of `target` in `room`; `None` when the room has no such video.
pub(crate) fn reader(room: &Arc<lk::Room>, target: &DetailsTarget) -> Option<StatsRead> {
    match target {
        DetailsTarget::OwnScreenShare => {
            let video = local_track(room, lk::track::TrackSource::Screenshare)?;
            let audio = local_track(room, lk::track::TrackSource::ScreenshareAudio);
            Some(Box::pin(async move {
                let stats = read(video.get_stats()).await?;
                let mut sent = sent_stats(&stats)?;
                if let Some(audio) = audio
                    && let Some(stats) = read(audio.get_stats()).await
                {
                    sent.audio = sent_audio(&stats);
                }
                Some(TrackStats::Sent(sent))
            }))
        }
        DetailsTarget::OwnCamera => {
            let video = local_track(room, lk::track::TrackSource::Camera)?;
            Some(Box::pin(async move {
                let stats = read(video.get_stats()).await?;
                sent_stats(&stats).map(TrackStats::Sent)
            }))
        }
        DetailsTarget::Remote { sid } => {
            let publication = room
                .remote_participants()
                .into_values()
                .find_map(|participant| {
                    participant
                        .track_publications()
                        .into_iter()
                        .find(|(track_sid, _)| track_sid.as_str() == sid)
                        .map(|(_, publication)| publication)
                })?;
            let track = publication.track()?;
            let simulcast = publication.simulcasted();
            let lk::track::TrackDimension(width, height) = publication.dimension();
            let published = (width > 0 && height > 0).then_some((width, height));
            Some(Box::pin(async move {
                let stats = read(track.get_stats()).await?;
                let mut received = received_stats(&stats)?;
                received.simulcast = simulcast;
                received.published = published;
                Some(TrackStats::Received(received))
            }))
        }
    }
}

/// The published track of this client with `source`.
fn local_track(room: &lk::Room, source: lk::track::TrackSource) -> Option<lk::track::LocalTrack> {
    room.local_participant()
        .track_publications()
        .into_values()
        .find(|publication| publication.source() == source)
        .and_then(|publication| publication.track())
}

/// The statistics `call` answers within [`READ_TIMEOUT`].
async fn read(call: impl Future<Output = lk::RoomResult<Vec<RtcStats>>>) -> Option<Vec<RtcStats>> {
    tokio::time::timeout(READ_TIMEOUT, call).await.ok()?.ok()
}

/// The codec of a video MIME type (`video/AV1`), whatever its case.
fn codec_of_mime(mime: &str) -> Option<VideoCodec> {
    let (kind, name) = mime.split_once('/')?;
    if !kind.eq_ignore_ascii_case("video") {
        return None;
    }
    [
        ("av1", VideoCodec::Av1),
        ("h265", VideoCodec::H265),
        ("h264", VideoCodec::H264),
        ("vp9", VideoCodec::Vp9),
        ("vp8", VideoCodec::Vp8),
    ]
    .into_iter()
    .find(|(rtp, _)| name.eq_ignore_ascii_case(rtp))
    .map(|(_, codec)| codec)
}

/// The codec entry `codec_id` points to.
fn codec_of(stats: &[RtcStats], codec_id: &str) -> Option<VideoCodec> {
    stats.iter().find_map(|entry| match entry {
        RtcStats::Codec(codec) if codec.rtc.id == codec_id => codec_of_mime(&codec.codec.mime_type),
        _ => None,
    })
}

const fn quality_limit(reason: QualityLimitationReason) -> QualityLimit {
    match reason {
        QualityLimitationReason::None => QualityLimit::None,
        QualityLimitationReason::Cpu => QualityLimit::Cpu,
        QualityLimitationReason::Bandwidth => QualityLimit::Bandwidth,
        QualityLimitationReason::Other => QualityLimit::Other,
    }
}

/// A sender's statistics: one layer per video `outbound-rtp`; `None` without any.
pub(crate) fn sent_stats(stats: &[RtcStats]) -> Option<SentStats> {
    let outbound: Vec<_> = stats
        .iter()
        .filter_map(|entry| match entry {
            RtcStats::OutboundRtp(out) if out.stream.kind == "video" => Some(out),
            _ => None,
        })
        .collect();
    let first = outbound.first()?;
    let layers = outbound
        .iter()
        .map(|out| SentLayer {
            rid: out.outbound.rid.clone(),
            width: out.outbound.frame_width,
            height: out.outbound.frame_height,
            fps: out.outbound.frames_per_second,
            bytes_sent: out.sent.bytes_sent,
            frames_encoded: out.outbound.frames_encoded,
            active: out.outbound.active,
            encoder: out.outbound.encoder_implementation.clone(),
            hardware: out.outbound.power_efficient_encoder,
            limitation: quality_limit(out.outbound.quality_limitation_reason),
            scalability_mode: out.outbound.scalibility_mode.clone(),
        })
        .collect();
    let source = stats.iter().find_map(|entry| match entry {
        RtcStats::MediaSource(source)
            if source.rtc.id == first.outbound.media_source_id && source.video.width > 0 =>
        {
            Some((source.video.width, source.video.height))
        }
        _ => None,
    });
    // The receiver's report of the first encoding, else the transport's own measurement.
    let remote = stats.iter().find_map(|entry| match entry {
        RtcStats::RemoteInboundRtp(remote)
            if remote.remote_inbound.local_id == first.rtc.id
                || remote.rtc.id == first.outbound.remote_id =>
        {
            Some(remote)
        }
        _ => None,
    });
    let pair_round_trip = stats.iter().find_map(|entry| match entry {
        RtcStats::CandidatePair(pair)
            if pair.candidate_pair.nominated
                && pair.candidate_pair.current_round_trip_time > 0.0 =>
        {
            Some(pair.candidate_pair.current_round_trip_time)
        }
        _ => None,
    });
    let round_trip = remote
        .map(|remote| remote.remote_inbound.round_trip_time)
        .filter(|rtt| *rtt > 0.0)
        .or(pair_round_trip);
    Some(SentStats {
        timestamp_us: first.rtc.timestamp,
        codec: codec_of(stats, &first.stream.codec_id),
        layers,
        source,
        round_trip,
        fraction_lost: remote.map(|remote| remote.remote_inbound.fraction_lost),
        audio: None,
    })
}

/// The screen share sound's sender.
fn sent_audio(stats: &[RtcStats]) -> Option<SentAudio> {
    stats.iter().find_map(|entry| match entry {
        RtcStats::OutboundRtp(out) if out.stream.kind == "audio" => Some(SentAudio {
            timestamp_us: out.rtc.timestamp,
            bytes_sent: out.sent.bytes_sent,
        }),
        _ => None,
    })
}

/// A receiver's statistics; `None` without a video `inbound-rtp`.
pub(crate) fn received_stats(stats: &[RtcStats]) -> Option<ReceivedStats> {
    stats.iter().find_map(|entry| match entry {
        RtcStats::InboundRtp(inbound) if inbound.stream.kind == "video" => Some(ReceivedStats {
            timestamp_us: inbound.rtc.timestamp,
            codec: codec_of(stats, &inbound.stream.codec_id),
            width: inbound.inbound.frame_width,
            height: inbound.inbound.frame_height,
            fps: inbound.inbound.frames_per_second,
            frames_received: inbound.inbound.frames_received,
            frames_decoded: inbound.inbound.frames_decoded,
            frames_dropped: inbound.inbound.frames_dropped,
            freeze_count: inbound.inbound.freeze_count,
            bytes_received: inbound.inbound.bytes_received,
            packets_received: inbound.received.packets_received,
            packets_lost: inbound.received.packets_lost,
            jitter: inbound.received.jitter,
            decoder: inbound.inbound.decoder_implementation.clone(),
            hardware: inbound.inbound.power_efficient_decoder,
            simulcast: false,
            published: None,
        }),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use livekit::webrtc::stats::{
        CodecStats, InboundRtpStats, MediaSourceStats, OutboundRtpStats, RemoteInboundRtpStats,
    };

    use super::*;

    const AT: i64 = 1_700_000_000_000_000;

    fn codec(id: &str, mime: &str) -> RtcStats {
        let mut codec = CodecStats::default();
        codec.rtc.id = id.to_owned();
        codec.codec.mime_type = mime.to_owned();
        RtcStats::Codec(codec)
    }

    /// A recorded sender report, trimmed to the entries read here.
    fn sender_report() -> Vec<RtcStats> {
        let mut out = OutboundRtpStats::default();
        out.rtc.id = "OT01V1".to_owned();
        out.rtc.timestamp = AT;
        out.stream.kind = "video".to_owned();
        out.stream.codec_id = "COT01_45".to_owned();
        out.outbound.media_source_id = "SV1".to_owned();
        out.outbound.remote_id = "RIV1".to_owned();
        out.sent.bytes_sent = 1_048_576;
        out.outbound.frame_width = 2560;
        out.outbound.frame_height = 1440;
        out.outbound.frames_per_second = 60.0;
        out.outbound.frames_encoded = 600;
        out.outbound.active = true;
        out.outbound.encoder_implementation = "libaom".to_owned();
        out.outbound.quality_limitation_reason = QualityLimitationReason::Cpu;
        let mut source = MediaSourceStats::default();
        source.rtc.id = "SV1".to_owned();
        source.video.width = 3840;
        source.video.height = 2160;
        let mut remote = RemoteInboundRtpStats::default();
        remote.rtc.id = "RIV1".to_owned();
        remote.remote_inbound.local_id = "OT01V1".to_owned();
        remote.remote_inbound.round_trip_time = 0.024;
        remote.remote_inbound.fraction_lost = 0.003;
        vec![
            RtcStats::OutboundRtp(out),
            codec("COT01_45", "video/AV1"),
            RtcStats::MediaSource(source),
            RtcStats::RemoteInboundRtp(remote),
        ]
    }

    #[test]
    fn a_sender_report_is_read() {
        let stats = sender_report();
        let sent = sent_stats(&stats).expect("a sent video");
        assert_eq!(sent.timestamp_us, AT);
        assert_eq!(sent.codec, Some(VideoCodec::Av1));
        assert_eq!(sent.source, Some((3840, 2160)));
        assert_eq!(sent.round_trip, Some(0.024));
        assert_eq!(sent.fraction_lost, Some(0.003));
        let [layer] = sent.layers.as_slice() else {
            panic!("one layer: {:?}", sent.layers);
        };
        assert_eq!(
            (layer.width, layer.height, layer.bytes_sent),
            (2560, 1440, 1_048_576)
        );
        assert_eq!(layer.encoder, "libaom");
        assert!(!layer.hardware);
        assert_eq!(layer.limitation, QualityLimit::Cpu);
        assert!(received_stats(&stats).is_none());
    }

    #[test]
    fn a_receiver_report_is_read() {
        let mut inbound = InboundRtpStats::default();
        inbound.rtc.timestamp = AT;
        inbound.stream.kind = "video".to_owned();
        inbound.stream.codec_id = "CIT01_102".to_owned();
        inbound.inbound.bytes_received = 762_500;
        inbound.received.packets_received = 995;
        inbound.received.packets_lost = 5;
        inbound.received.jitter = 0.004;
        inbound.inbound.frame_width = 1920;
        inbound.inbound.frame_height = 1080;
        inbound.inbound.decoder_implementation = "FFmpeg".to_owned();
        let stats = vec![
            RtcStats::InboundRtp(inbound),
            codec("CIT01_102", "video/H264"),
        ];
        let received = received_stats(&stats).expect("a received video");
        assert_eq!(received.codec, Some(VideoCodec::H264));
        assert_eq!((received.width, received.height), (1920, 1080));
        assert_eq!(received.bytes_received, 762_500);
        assert_eq!(received.packets_lost, 5);
        assert_eq!(received.decoder, "FFmpeg");
        assert!(sent_stats(&stats).is_none());
    }

    #[test]
    fn mime_types_name_their_codec() {
        assert_eq!(codec_of_mime("video/VP9"), Some(VideoCodec::Vp9));
        assert_eq!(codec_of_mime("video/h265"), Some(VideoCodec::H265));
        assert_eq!(codec_of_mime("audio/opus"), None);
        assert_eq!(codec_of_mime("nonsense"), None);
    }
}
