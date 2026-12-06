//! Stream previews as the runtime carries them out (Screen share spec §3.6, §12): the
//! JPEG of this client's latest captured frame uploaded through a presigned URL, and the
//! previews of the others' streams fetched into the `FrameBus`.
//!
//! ```text
//! ApiRequest::UploadStreamPreview ─▶ FrameBus[LocalCapture] ─▶ preview_jpeg ─▶ upload URL (cached) ─▶ PUT
//! ApiRequest::FetchStreamPreview  ─▶ GET /streams/{key}/preview ─▶ JPEG decode ─▶ FrameBus[Preview { key }]
//! ```
//!
//! The upload URL is a credential: it is kept here, in memory, until
//! [`RENEW_BEFORE_EXPIRY`] before it expires, and never logged; `fluxer-api` keeps these
//! requests away from the `--record` observer. A preview is not sent once the privacy
//! switch ("Disable stream previews") is on, even when the store asked for it just before.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bytes::Bytes;
use flaxative_core::ApiResult;
use flaxative_video::{FrameBus, VideoFrame, VideoKey};
use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::Snowflake;
use fluxer_proto::stream::{StreamKey, StreamPreviewUploadUrl};

/// An upload URL is asked for again this long before it expires.
pub const RENEW_BEFORE_EXPIRY: Duration = Duration::from_secs(60);

/// The previews' share of the runtime: the frame bus, the cached upload URL and the privacy
/// switch. `Clone` shares all three.
#[derive(Clone)]
pub(crate) struct Previews {
    bus: FrameBus,
    upload: Arc<Mutex<Option<CachedUpload>>>,
    disabled: Arc<AtomicBool>,
}

/// An upload URL and until when it is used.
struct CachedUpload {
    key: StreamKey,
    channel_id: Snowflake,
    url: StreamPreviewUploadUrl,
    renew_at: Instant,
}

impl CachedUpload {
    fn new(
        key: StreamKey,
        channel_id: Snowflake,
        url: StreamPreviewUploadUrl,
        now: Instant,
    ) -> Self {
        let lifetime = Duration::from_secs(u64::from(url.expires_in));
        Self {
            renew_at: now + lifetime.saturating_sub(RENEW_BEFORE_EXPIRY),
            key,
            channel_id,
            url,
        }
    }

    fn usable(&self, key: &StreamKey, channel_id: Snowflake, now: Instant) -> bool {
        self.key == *key && self.channel_id == channel_id && now < self.renew_at
    }
}

impl Previews {
    pub(crate) fn new(bus: FrameBus) -> Self {
        Self {
            bus,
            upload: Arc::default(),
            disabled: Arc::default(),
        }
    }

    /// Follows the privacy switch; called after every event the store reduced.
    pub(crate) fn set_disabled(&self, disabled: bool) {
        if !self.disabled.swap(disabled, Ordering::Relaxed) && disabled {
            // Nothing is uploaded from here on; the URL is not kept either.
            self.cache().take();
        }
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, Option<CachedUpload>> {
        self.upload.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn refused(&self) -> Option<ApiError> {
        self.disabled
            .load(Ordering::Relaxed)
            .then(|| not_sent("stream previews are switched off (Privacy & Safety)"))
    }

    /// Uploads a JPEG of the latest captured frame as the preview of `key`.
    pub(crate) async fn upload(
        &self,
        client: &ApiClient,
        key: StreamKey,
        channel_id: Snowflake,
    ) -> Result<ApiResult, ApiError> {
        if let Some(refused) = self.refused() {
            return Err(refused);
        }
        let Some((_, frame)) = self.bus.get(&VideoKey::LocalCapture) else {
            return Err(not_sent("no frame has been captured yet"));
        };
        let jpeg = encode(frame).await?;
        let url = self.upload_url(client, &key, channel_id).await?;
        if jpeg.len() > url.max_bytes as usize {
            return Err(not_sent("the preview is larger than the server takes"));
        }
        // The switch may have been turned on while the frame was being encoded.
        if let Some(refused) = self.refused() {
            return Err(refused);
        }
        match client.put_stream_preview(&url, Bytes::from(jpeg)).await {
            Ok(()) => {
                tracing::debug!("screen share: preview uploaded");
                Ok(ApiResult::StreamPreviewUploaded)
            }
            Err(error) => {
                // A URL that stopped working is asked for again next time.
                self.cache().take();
                Err(error)
            }
        }
    }

    /// The cached upload URL of `key`, or a new one.
    async fn upload_url(
        &self,
        client: &ApiClient,
        key: &StreamKey,
        channel_id: Snowflake,
    ) -> Result<StreamPreviewUploadUrl, ApiError> {
        if let Some(cached) = self.cache().as_ref()
            && cached.usable(key, channel_id, Instant::now())
        {
            return Ok(cached.url.clone());
        }
        let url = client.stream_preview_upload_url(key, channel_id).await?;
        *self.cache() = Some(CachedUpload::new(
            key.clone(),
            channel_id,
            url.clone(),
            Instant::now(),
        ));
        Ok(url)
    }

    /// Fetches the preview of `key` into the bus; `found: false` (and the key off the bus)
    /// when the server has none.
    pub(crate) async fn fetch(
        &self,
        client: &ApiClient,
        key: StreamKey,
    ) -> Result<ApiResult, ApiError> {
        let bus_key = VideoKey::Preview {
            stream_key: key.to_string(),
        };
        let found = match client.stream_preview(&key).await? {
            Some(jpeg) => {
                let frame = decode(jpeg).await?;
                self.bus.publish(bus_key, frame);
                true
            }
            None => {
                self.bus.remove(&bus_key);
                false
            }
        };
        Ok(ApiResult::StreamPreview { key, found })
    }
}

/// An error for a preview that was not sent; it never reaches the server.
fn not_sent(why: &str) -> ApiError {
    ApiError::Http {
        status: 0,
        code: Some("PREVIEW_NOT_SENT".to_owned()),
        message: why.to_owned(),
    }
}

/// The preview JPEG of `frame`, made on the blocking pool (a few milliseconds of work).
async fn encode(frame: VideoFrame) -> Result<Vec<u8>, ApiError> {
    tokio::task::spawn_blocking(move || flaxative_video::jpeg::preview_jpeg(&frame))
        .await
        .map_err(|error| not_sent(&format!("the preview encoder stopped: {error}")))?
        .map_err(|error| not_sent(&format!("the preview could not be encoded: {error}")))
}

/// A fetched preview as a frame.
async fn decode(jpeg: Bytes) -> Result<VideoFrame, ApiError> {
    tokio::task::spawn_blocking(move || decode_jpeg(&jpeg))
        .await
        .map_err(|error| ApiError::Http {
            status: 0,
            code: Some("PREVIEW_UNREADABLE".to_owned()),
            message: format!("the preview decoder stopped: {error}"),
        })?
}

/// Decodes a preview JPEG into an RGBA frame. Server data: a broken image is an error,
/// never a panic.
pub(crate) fn decode_jpeg(jpeg: &[u8]) -> Result<VideoFrame, ApiError> {
    let unreadable = |message: String| ApiError::Http {
        status: 0,
        code: Some("PREVIEW_UNREADABLE".to_owned()),
        message,
    };
    let image = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .map_err(|error| unreadable(format!("the preview is not a readable JPEG: {error}")))?
        .to_rgba8();
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Err(unreadable("the preview is empty".to_owned()));
    }
    Ok(VideoFrame::rgba(width, height, 0, image.into_raw()))
}

#[cfg(test)]
mod tests {
    use flaxative_video::pattern::TestPattern;

    use super::*;

    fn url(expires_in: u32) -> StreamPreviewUploadUrl {
        serde_json::from_value(serde_json::json!({
            "upload_url": "https://uploads.example/abc",
            "method": "PUT",
            "content_type": "image/jpeg",
            "expires_at": "2026-11-12T00:00:00Z",
            "expires_in": expires_in,
            "max_bytes": 1_000_000,
        }))
        .expect("an upload URL")
    }

    #[test]
    fn the_upload_url_is_renewed_a_minute_before_it_expires() {
        let key = StreamKey::new(Some(Snowflake(1)), Some(Snowflake(2)), "c");
        let now = Instant::now();
        let cached = CachedUpload::new(key.clone(), Snowflake(2), url(600), now);
        assert!(cached.usable(&key, Snowflake(2), now));
        assert!(cached.usable(&key, Snowflake(2), now + Duration::from_secs(539)));
        assert!(!cached.usable(&key, Snowflake(2), now + Duration::from_secs(540)));
        let other = StreamKey::new(Some(Snowflake(1)), Some(Snowflake(2)), "d");
        assert!(!cached.usable(&other, Snowflake(2), now), "another share");
        assert!(!cached.usable(&key, Snowflake(3), now), "another channel");
        // One that is valid for less than a minute is never reused.
        let short = CachedUpload::new(key.clone(), Snowflake(2), url(30), now);
        assert!(!short.usable(&key, Snowflake(2), now));
    }

    #[test]
    fn previews_round_trip_through_jpeg() {
        let frame = TestPattern::new(320, 180).frame(4);
        let jpeg = flaxative_video::jpeg::preview_jpeg(&frame).expect("a JPEG");
        let decoded = decode_jpeg(&jpeg).expect("decodes");
        assert_eq!((decoded.width, decoded.height), (320, 180));
    }

    #[test]
    fn a_broken_preview_is_an_error() {
        assert!(decode_jpeg(b"not a jpeg").is_err());
        assert!(decode_jpeg(&[0xFF, 0xD8, 0xFF, 0x00]).is_err());
    }

    #[test]
    fn the_privacy_switch_drops_the_url_and_refuses() {
        let previews = Previews::new(FrameBus::new());
        let key = StreamKey::new(Some(Snowflake(1)), Some(Snowflake(2)), "c");
        *previews.cache() = Some(CachedUpload::new(
            key,
            Snowflake(2),
            url(600),
            Instant::now(),
        ));
        assert!(previews.refused().is_none());
        previews.set_disabled(true);
        assert!(previews.cache().is_none());
        assert!(previews.refused().is_some());
        previews.set_disabled(false);
        assert!(previews.refused().is_none());
    }
}
