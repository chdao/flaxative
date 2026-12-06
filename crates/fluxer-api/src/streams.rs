//! Stream previews: the JPEG thumbnail of a screen share (spec §3.6).
//!
//! None of these requests is shown to the [`Observer`](crate::Observer): their bodies are
//! frame content or the presigned upload URL, which is a credential, and neither may reach a
//! `--record` file. For the same reason no error or log line of this module carries the
//! upload URL.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use fluxer_proto::Snowflake;
use fluxer_proto::stream::{
    StreamKey, StreamPreviewUploadRequest, StreamPreviewUploadUrl, StreamPreviewUploadUrlRequest,
};
use reqwest::Method;
use reqwest::header::CONTENT_TYPE;
use secrecy::ExposeSecret;

use crate::client::{ApiClient, Retry};
use crate::error::{ApiError, Result};

/// The only preview format the server accepts.
const JPEG: &str = "image/jpeg";

impl ApiClient {
    /// `GET /streams/{key}/preview`: the stream's latest preview JPEG, or `None` when there
    /// is none yet (404). Viewers refetch it every 60 s; limited to 60 per 10 s.
    pub async fn stream_preview(&self, key: &StreamKey) -> Result<Option<Bytes>> {
        let request = self.request(Method::GET, self.api_url(&preview_path(key)));
        match self.unobserved().execute(request, Retry::Once).await {
            Ok(body) => Ok(Some(Bytes::from(body))),
            Err(ApiError::Http { status: 404, .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// `POST /streams/{key}/preview/upload-url`: a presigned URL to `PUT` the sharer's
    /// preview to ([`ApiClient::put_stream_preview`]). Needs STREAM in `channel_id` and the
    /// key's connection to be the caller's; limited to 20 per 10 s. Cache the answer until
    /// 60 s before it expires.
    pub async fn stream_preview_upload_url(
        &self,
        key: &StreamKey,
        channel_id: Snowflake,
    ) -> Result<StreamPreviewUploadUrl> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("{}/upload-url", preview_path(key))),
            )
            .json(&StreamPreviewUploadUrlRequest {
                channel_id,
                content_type: Some(JPEG.to_owned()),
            });
        self.unobserved().execute_json(request, Retry::Never).await
    }

    /// `PUT`s `jpeg` to the presigned URL of `upload`, with its `Content-Type` and nothing
    /// else: no token and no `X-Fluxer-*` headers (the URL is the credential, and it is
    /// another origin). At most `upload.max_bytes`; the caller checks before encoding again.
    ///
    /// A failure is [`ApiError::Http`] with the status (the body is not read) or
    /// [`ApiError::Transport`] stripped of the URL. Not retried.
    pub async fn put_stream_preview(
        &self,
        upload: &StreamPreviewUploadUrl,
        jpeg: Bytes,
    ) -> Result<()> {
        let content_type = if upload.content_type.is_empty() {
            JPEG
        } else {
            upload.content_type.as_str()
        };
        let response = self
            .http()
            .put(upload.upload_url.expose_secret())
            .header(CONTENT_TYPE, content_type)
            .body(jpeg)
            .send()
            .await
            .map_err(|error| ApiError::Transport(error.without_url()))?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        tracing::debug!(%status, "stream preview upload failed");
        Err(ApiError::from_response(status, response.headers(), &[]))
    }

    /// `POST /streams/{key}/preview` (204): uploads `jpeg` inline, base64 in the JSON body,
    /// when the presigned upload is not available. Same permission and limit as the upload
    /// URL; at most 1 000 000 bytes.
    pub async fn post_stream_preview(
        &self,
        key: &StreamKey,
        channel_id: Snowflake,
        jpeg: &[u8],
    ) -> Result<()> {
        let request = self
            .request(Method::POST, self.api_url(&preview_path(key)))
            .json(&StreamPreviewUploadRequest {
                channel_id,
                thumbnail: STANDARD.encode(jpeg),
                content_type: Some(JPEG.to_owned()),
            });
        self.unobserved().execute_empty(request, Retry::Never).await
    }
}

/// `/streams/{key}/preview`. A key is digits, `:`, `dm`/`stream` and the server's
/// connection id (a word pair); anything else in it is percent-encoded, so a connection id
/// can never change the path.
fn preview_path(key: &StreamKey) -> String {
    let mut segment = String::new();
    for byte in key.to_string().bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'-' | b'_' | b'.' | b'~') {
            segment.push(char::from(byte));
        } else {
            segment.push_str(&format!("%{byte:02X}"));
        }
    }
    format!("/streams/{segment}/preview")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_connection_ids_stay_in_their_segment() {
        let key = StreamKey::new(None, Some(Snowflake(1)), "a/../b?c");
        assert_eq!(preview_path(&key), "/streams/dm:1:a%2F..%2Fb%3Fc/preview");
        let plain = StreamKey::new(Some(Snowflake(2)), Some(Snowflake(1)), "amber-kestrel");
        assert_eq!(preview_path(&plain), "/streams/2:1:amber-kestrel/preview");
    }
}
