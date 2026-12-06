//! Message sends with files and the presigned upload flow (Text chat spec §3.1 "Attachments",
//! §5, §14).
//!
//! Two paths, chosen by the caller from the discovery document's
//! `features.presigned_attachment_uploads`:
//!
//! - multipart ([`ApiClient::send_message_with_files`]): one `POST /channels/{id}/messages` as
//!   `multipart/form-data` with `payload_json` and `files[n]`
//!   (`fork:fluxer_api/src/api/channel/services/message/MessageRequestParser.ts:44-180`,
//!   `fork:fluxer_app/src/features/messaging/state/MessageQueue.tsx:973-975`);
//! - presigned: [`ApiClient::presign_attachments`], a `PUT` per URL
//!   ([`ApiClient::put_upload`], [`ApiClient::put_upload_part`]),
//!   [`ApiClient::complete_uploads`] for multipart uploads, then
//!   [`ApiClient::send_message`] with `upload_filename` in each attachment.
//!
//! Upload URLs are credentials and file bodies are user data: none of these calls is shown to
//! the [`Observer`](crate::Observer), no log line or error of this module carries a URL, and
//! `Debug` of the types here prints neither URLs nor bytes. Retrying a part and running parts
//! in parallel is the runtime's job (the original: 4 at once, 4 attempts, 500–8000 ms).

use std::fmt;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use fluxer_proto::models::{
    AttachmentPayload, AttachmentPayloadId, CompleteUploadsRequest, CompleteUploadsResponse,
    PresignRequest, PresignResponse, RefreshUrlsRequest, RefreshUrlsResponse, RefreshedUrl,
};
use fluxer_proto::{Message, SendMessageRequest, Snowflake};
use futures_util::{Stream, StreamExt};
use reqwest::Method;
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE};
use reqwest::multipart::{Form, Part};
use secrecy::{ExposeSecret, SecretString};
use serde::de::DeserializeOwned;
use url::Url;

use crate::client::{ApiClient, Retry};
use crate::error::{ApiError, Result};

/// The MIME type sent for a file whose type is not a valid one.
const OCTET_STREAM: &str = "application/octet-stream";

/// Every request that carries a file gets at least this long, plus [`MIN_UPLOAD_RATE`] for
/// its bytes (the client's 30 s default would cut off any large file).
const UPLOAD_TIMEOUT_BASE: Duration = Duration::from_secs(30);
/// The slowest upload, in bytes per second, that is still waited for.
const MIN_UPLOAD_RATE: u64 = 128 * 1024;

/// Called with `(bytes sent, bytes in total)` as a body goes out: never decreasing, ending at
/// `(total, total)` on success. Called on the task making the request: it must not block (the
/// runtime throttles what it forwards).
pub type Progress = Arc<dyn Fn(u64, u64) + Send + Sync>;

/// One file to send: what the runtime read from a path, a drop or the clipboard.
pub struct UploadFile {
    /// The file name the server stores (`SPOILER_` prefix included).
    pub name: String,
    /// MIME type; an invalid one is sent as `application/octet-stream`.
    pub content_type: String,
    /// Exactly the number of bytes `body` yields.
    pub size: u64,
    pub body: UploadBody,
}

/// The bytes of an upload as a stream, so a file is never held in memory whole. The runtime
/// builds it from a file reader; [`UploadBody::from_bytes`] serves tests and pasted text.
pub struct UploadBody(Pin<Box<dyn Stream<Item = io::Result<Bytes>> + Send + 'static>>);

impl UploadBody {
    /// A body that yields what `stream` yields; an `Err` aborts the request.
    pub fn new<S>(stream: S) -> Self
    where
        S: Stream<Item = io::Result<Bytes>> + Send + 'static,
    {
        Self(Box::pin(stream))
    }

    /// A body of one chunk.
    #[must_use]
    pub fn from_bytes(bytes: Bytes) -> Self {
        Self::new(futures_util::stream::iter([Ok(bytes)]))
    }

    /// The stream, reporting each chunk to `counter` as it is handed to the connection.
    fn counted(self, counter: Arc<Counter>) -> reqwest::Body {
        reqwest::Body::wrap_stream(self.0.map(move |chunk| {
            if let Ok(bytes) = &chunk {
                counter.add(bytes.len() as u64);
            }
            chunk
        }))
    }
}

/// Bytes sent so far of a body of `total` bytes, reported to a [`Progress`].
struct Counter {
    sent: std::sync::Mutex<u64>,
    total: u64,
    progress: Progress,
}

impl Counter {
    fn new(total: u64, progress: Progress) -> Arc<Self> {
        Arc::new(Self {
            sent: std::sync::Mutex::new(0),
            total,
            progress,
        })
    }

    fn add(&self, bytes: u64) {
        let now = {
            let Ok(mut sent) = self.sent.lock() else {
                return;
            };
            // A body longer than announced fails on the wire; the report stays in range.
            *sent = sent.saturating_add(bytes).min(self.total);
            *sent
        };
        (self.progress)(now, self.total);
    }

    /// The body was accepted: report the end if the last chunk did not.
    fn finish(&self) {
        let already_reported = self.sent.lock().is_ok_and(|mut sent| {
            let done = *sent == self.total;
            *sent = self.total;
            done
        });
        if !already_reported || self.total == 0 {
            (self.progress)(self.total, self.total);
        }
    }
}

/// The chunks a JSON body is handed to the connection in, so its progress moves.
const JSON_CHUNK: usize = 64 * 1024;

/// A JSON body of `body`'s bytes, its progress reported to `progress` as each chunk is handed
/// to the connection (`total` is the body's length); call [`JsonProgress::finish`] once the
/// answer arrived (a personal name banner's upload, #1546).
pub(crate) fn counted_json(body: Vec<u8>, progress: Progress) -> (reqwest::Body, JsonProgress) {
    let total = body.len() as u64;
    let counter = Counter::new(total, progress);
    let body = Bytes::from(body);
    let chunks: Vec<io::Result<Bytes>> = (0..body.len())
        .step_by(JSON_CHUNK)
        .map(|start| Ok(body.slice(start..(start + JSON_CHUNK).min(body.len()))))
        .collect();
    let stream = UploadBody::new(futures_util::stream::iter(chunks));
    (stream.counted(Arc::clone(&counter)), JsonProgress(counter))
}

/// The progress of a [`counted_json`] body.
pub(crate) struct JsonProgress(Arc<Counter>);

impl JsonProgress {
    /// The body was accepted: its end is reported.
    pub(crate) fn finish(&self) {
        self.0.finish();
    }
}

/// Whether reqwest accepts `value` as a part's MIME type.
fn valid_mime(value: &str) -> bool {
    Part::bytes(Vec::new()).mime_str(value).is_ok()
}

/// How long a request carrying `size` bytes may take in all.
fn upload_timeout(size: u64) -> Duration {
    UPLOAD_TIMEOUT_BASE + Duration::from_secs(size / MIN_UPLOAD_RATE)
}

/// Never prints the bytes.
impl fmt::Debug for UploadBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UploadBody(..)")
    }
}

impl fmt::Debug for UploadFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UploadFile")
            .field("name", &self.name)
            .field("content_type", &self.content_type)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// `entries` with one attachment entry per file, `id` = its part index. The caller's entries
/// keep their metadata (title, description, spoiler flag); a file without one gets
/// `{id, filename, flags: 0}`.
pub(crate) fn attachments_for(
    entries: &[AttachmentPayload],
    files: &[UploadFile],
) -> Vec<AttachmentPayload> {
    let mut attachments = entries.to_vec();
    for (index, file) in files.iter().enumerate() {
        let id = AttachmentPayloadId::Index(u32::try_from(index).unwrap_or(u32::MAX));
        match attachments.get_mut(index) {
            Some(entry) => entry.id = id,
            None => attachments.push(AttachmentPayload {
                id,
                filename: file.name.clone(),
                upload_filename: None,
                file_size: None,
                content_type: None,
                title: None,
                description: None,
                flags: 0,
                duration: None,
                waveform: None,
            }),
        }
    }
    attachments
}

/// `req` with its attachments mapped to the parts by [`attachments_for`].
fn payload_for(req: &SendMessageRequest, files: &[UploadFile]) -> SendMessageRequest {
    let mut payload = req.clone();
    payload.attachments = attachments_for(&req.attachments, files);
    payload
}

/// A `PUT` to a presigned URL: no token, no `X-Fluxer-*` header (the URL is the credential,
/// on another origin), the body's length, and a failure without the URL.
async fn put_presigned(
    api: &ApiClient,
    url: &SecretString,
    content_type: Option<&str>,
    body: reqwest::Body,
    size: u64,
) -> Result<()> {
    let mut request = api
        .http()
        .put(url.expose_secret())
        .header(CONTENT_LENGTH, size)
        .timeout(upload_timeout(size))
        .body(body);
    if let Some(content_type) = content_type.filter(|value| !value.is_empty()) {
        request = request.header(CONTENT_TYPE, content_type);
    }
    let response = request
        .send()
        .await
        .map_err(|error| ApiError::Transport(error.without_url()))?;
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    tracing::debug!(%status, "presigned upload failed");
    // The body (S3's XML echoes the signed request) is not read.
    Err(ApiError::from_response(status, response.headers(), &[]))
}

impl ApiClient {
    /// `POST /channels/{id}/messages` as `multipart/form-data`: `payload_json` is `req` with
    /// `attachments[i].id = i` (see the module docs), and file `i` is the part `files[i]`.
    /// `progress` follows the files' bytes (`total` is the sum of their sizes). Never repeated:
    /// a 429 surfaces as [`ApiError::RateLimited`]. Not shown to the observer.
    pub async fn send_message_with_files(
        &self,
        channel: Snowflake,
        req: &SendMessageRequest,
        files: Vec<UploadFile>,
        progress: Progress,
    ) -> Result<Message> {
        let payload = serde_json::to_string(&payload_for(req, &files))?;
        self.post_multipart(
            &format!("/channels/{channel}/messages"),
            payload,
            files,
            progress,
        )
        .await
    }

    /// `POST {path}` as `multipart/form-data`: the `payload_json` text part, then file `i` as
    /// `files[i]`, `progress` following the files' bytes. Never repeated; not shown to the
    /// observer. The answer is read as JSON.
    pub(crate) async fn post_multipart<T: DeserializeOwned>(
        &self,
        path: &str,
        payload_json: String,
        files: Vec<UploadFile>,
        progress: Progress,
    ) -> Result<T> {
        let total = files.iter().map(|file| file.size).sum::<u64>();
        let counter = Counter::new(total, progress);
        let mut form = Form::new().text("payload_json", payload_json);
        for (index, file) in files.into_iter().enumerate() {
            let content_type = if valid_mime(&file.content_type) {
                file.content_type.as_str()
            } else {
                OCTET_STREAM
            };
            let body = file.body.counted(Arc::clone(&counter));
            let part = Part::stream_with_length(body, file.size)
                .file_name(file.name.clone())
                .mime_str(content_type)
                .map_err(|error| ApiError::Transport(error.without_url()))?;
            form = form.part(format!("files[{index}]"), part);
        }
        let request = self
            .request(Method::POST, self.api_url(path))
            .timeout(upload_timeout(total))
            .multipart(form);
        let answer = self
            .unobserved()
            .execute_json(request, Retry::Never)
            .await?;
        counter.finish();
        Ok(answer)
    }

    /// `POST /channels/{id}/attachments`: an upload plan per file (1–10). Needs SEND_MESSAGES
    /// and ATTACH_FILES; 10 per 10 s. Not shown to the observer (the answer holds the URLs).
    pub async fn presign_attachments(
        &self,
        channel: Snowflake,
        req: &PresignRequest,
    ) -> Result<PresignResponse> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/channels/{channel}/attachments")),
            )
            .json(req);
        self.unobserved().execute_json(request, Retry::Never).await
    }

    /// `PUT`s a whole file to a singlepart presigned `url`. `content_type` must be the
    /// [`PresignedUpload::content_type`](fluxer_proto::models::PresignedUpload::content_type) the
    /// server answered (the URL signs it); `size` is the body's length. No token and no
    /// `X-Fluxer-*` header; a failure is [`ApiError::Http`] with the status (the body is not
    /// read) or [`ApiError::Transport`] without the URL. Not retried.
    pub async fn put_upload(
        &self,
        url: &SecretString,
        content_type: &str,
        body: UploadBody,
        size: u64,
        progress: Progress,
    ) -> Result<()> {
        let counter = Counter::new(size, progress);
        put_presigned(
            self,
            url,
            Some(content_type),
            body.counted(Arc::clone(&counter)),
            size,
        )
        .await?;
        counter.finish();
        Ok(())
    }

    /// `PUT`s one part of a multipart presigned upload, as [`ApiClient::put_upload`] does.
    /// A part's URL signs no content type. Not retried: the runtime retries a part.
    pub async fn put_upload_part(&self, url: &SecretString, chunk: Bytes) -> Result<()> {
        let size = chunk.len() as u64;
        put_presigned(self, url, None, reqwest::Body::from(chunk), size).await
    }

    /// `POST /channels/{id}/attachments/complete`: finalises multipart uploads once every
    /// part is in, before the send. Not shown to the observer.
    pub async fn complete_uploads(
        &self,
        channel: Snowflake,
        req: &CompleteUploadsRequest,
    ) -> Result<CompleteUploadsResponse> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/channels/{channel}/attachments/complete")),
            )
            .json(req);
        self.unobserved().execute_json(request, Retry::Never).await
    }

    /// `POST /attachments/refresh-urls`: re-signs expired attachment URLs, one entry per URL
    /// in the order given (a URL that is not the instance's comes back unchanged). Sent in
    /// batches of [`RefreshUrlsRequest::MAX_URLS`]; no request for an empty list. Not shown
    /// to the observer (signed URLs are credentials).
    pub async fn refresh_attachment_urls(&self, urls: &[Url]) -> Result<Vec<RefreshedUrl>> {
        let mut refreshed = Vec::with_capacity(urls.len());
        for batch in urls.chunks(RefreshUrlsRequest::MAX_URLS) {
            let body = RefreshUrlsRequest {
                attachment_urls: batch.iter().map(|url| url.as_str().to_owned()).collect(),
            };
            let request = self
                .request(Method::POST, self.api_url("/attachments/refresh-urls"))
                .json(&body);
            let answer: RefreshUrlsResponse = self
                .unobserved()
                .execute_json(request, Retry::Never)
                .await?;
            refreshed.extend(answer.refreshed_urls);
        }
        Ok(refreshed)
    }

    /// `DELETE /channels/{id}/messages/{id}/attachments/{id}` (204): removes one attachment
    /// and keeps the message. The author, or a moderator.
    pub async fn delete_attachment(
        &self,
        channel: Snowflake,
        message: Snowflake,
        attachment: Snowflake,
    ) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!(
                "/channels/{channel}/messages/{message}/attachments/{attachment}"
            )),
        );
        self.execute_empty(request, Retry::Never).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_grows_with_size() {
        assert_eq!(upload_timeout(0), UPLOAD_TIMEOUT_BASE);
        assert_eq!(
            upload_timeout(25 * 1024 * 1024),
            UPLOAD_TIMEOUT_BASE + Duration::from_secs(200)
        );
    }

    #[test]
    fn counter_stays_in_range_and_finishes_once() {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = Arc::clone(&calls);
        let counter = Counter::new(
            10,
            Arc::new(move |sent, total| {
                sink.lock().unwrap().push((sent, total));
            }),
        );
        counter.add(4);
        counter.add(40);
        counter.finish();
        assert_eq!(*calls.lock().unwrap(), [(4, 10), (10, 10)]);
    }
}
