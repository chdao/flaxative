//! Message sends with files (`Effect::Upload`, Text chat spec §12): one task per job, which
//! reads the files the job names, sends them on the path the job says (multipart, or the
//! presigned flow) and reports progress and the outcome as `CoreEvent::Upload`.
//!
//! - **Multipart**: one `POST /channels/{id}/messages` with `payload_json` and `files[n]`
//!   (`fluxer_api::ApiClient::send_message_with_files`).
//! - **Presigned**: `POST /channels/{id}/attachments` for the upload plans, a `PUT` per file
//!   (singlepart) or per part (multipart: [`PARALLEL_PARTS`] at once, [`PART_ATTEMPTS`]
//!   attempts each, [`RETRY_BACKOFF`] doubling up to [`RETRY_BACKOFF_MAX`], as the original's
//!   `ChunkedAttachmentUploader.ts:12-16`), `POST …/attachments/complete` for the multipart
//!   ones, then the message with `upload_filename` in each attachment.
//!
//! Forum and media posts with files ([`UploadCommand::StartForumPost`], Text chat 42) take
//! the same two paths: one multipart `POST /channels/{forum}/threads`, or the presigned
//! uploads in the forum then the JSON post (`fluxer_api::ApiClient::create_forum_post`). They
//! report [`UploadEvent::ForumPostDone`] instead of `Done`.
//!
//! Progress is reported at most every [`PROGRESS_INTERVAL`], and always at the end.
//! [`UploadCommand::Cancel`] aborts the job's task; nothing more is reported for it.
//!
//! Files are read through an [`UploadReader`]: by default [`FileReader`], which streams a
//! path in 1 MiB chunks (`flaxative_platform::upload_files`), serves a pasted image from
//! [`PastedImages`] and turns text into bytes. No upload URL, file path or file content is
//! logged: the errors reported carry neither.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bytes::{Bytes, BytesMut};
use flaxative_core::CoreError;
use flaxative_core::chat::{
    FileRef, FileSource, ForumPostUploadSpec, UploadCommand, UploadEvent, UploadJobSpec, UploadPath,
};
use fluxer_api::{ApiClient, ApiError, Progress, UploadBody, UploadFile};
use fluxer_proto::models::{
    AttachmentPayload, AttachmentPayloadId, CompleteUpload, CompleteUploadsRequest,
    ForumPostCreated, PresignItem, PresignRequest, PresignedUpload, UploadMode, UploadPart,
};
use fluxer_proto::{Message, Snowflake};
use futures_util::{Stream, StreamExt as _};
use secrecy::SecretString;
use tokio::task::{AbortHandle, JoinSet};

/// Shortest time between two progress reports of one job.
pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
/// Parts of a multipart presigned upload sent at once.
pub const PARALLEL_PARTS: usize = 4;
/// Attempts per part (and per singlepart `PUT`) before the job fails.
pub const PART_ATTEMPTS: u32 = 4;
/// Wait before the second attempt; doubled for each further one.
pub const RETRY_BACKOFF: Duration = Duration::from_millis(500);
/// Longest wait between two attempts.
pub const RETRY_BACKOFF_MAX: Duration = Duration::from_millis(8000);

/// The content type of a file nothing says anything about.
const OCTET_STREAM: &str = "application/octet-stream";
/// The content type of text sent as a file (`message.txt`).
const TEXT_PLAIN: &str = "text/plain";

/// A file opened for an upload.
pub struct OpenedFile {
    /// Exactly the number of bytes `body` yields.
    pub size: u64,
    /// What the file is, when the reader can tell; else the [`FileRef`]'s.
    pub content_type: Option<String>,
    pub body: FileStream,
}

/// The bytes of an opened file, in chunks; an `Err` aborts the upload.
pub type FileStream = Pin<Box<dyn Stream<Item = io::Result<Bytes>> + Send + 'static>>;

/// A stream of one chunk.
fn one_chunk(bytes: Bytes) -> FileStream {
    Box::pin(futures_util::stream::iter([Ok(bytes)]))
}

impl fmt::Debug for OpenedFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenedFile")
            .field("size", &self.size)
            .field("content_type", &self.content_type)
            .finish_non_exhaustive()
    }
}

/// Opens the files of upload jobs. [`FileReader`] is the one the runtime uses unless it is
/// given another ([`Runtime::with_upload_reader`](crate::Runtime::with_upload_reader), for
/// tests).
pub trait UploadReader: Send + Sync {
    /// Opens `file` for reading. Called on the runtime, once per attempt (a failed singlepart
    /// `PUT` reads the file again). The error is the system's message, without the path.
    fn open(&self, file: &FileRef) -> Result<OpenedFile, String>;
}

/// Images pasted into the composer, kept by the runtime under the handle a
/// [`FileSource::Clipboard`] names. Nothing calls [`PastedImages::forget`] yet: an image is
/// kept for as long as the runtime runs (#365 forgets it after its upload and on a session
/// change). Cheap to clone; clones share the images.
#[derive(Clone, Default)]
pub struct PastedImages {
    next: Arc<AtomicU64>,
    images: Arc<Mutex<HashMap<u64, Bytes>>>,
}

impl PastedImages {
    /// Keeps `png` and returns the handle a [`FileSource::Clipboard`] names it with.
    pub fn keep(&self, png: Bytes) -> u64 {
        let handle = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        self.lock().insert(handle, png);
        handle
    }

    /// The image under `handle`, if it is still kept.
    #[must_use]
    pub fn get(&self, handle: u64) -> Option<Bytes> {
        self.lock().get(&handle).cloned()
    }

    /// Forgets the image under `handle`.
    pub fn forget(&self, handle: u64) {
        self.lock().remove(&handle);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<u64, Bytes>> {
        self.images.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Debug for PastedImages {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PastedImages")
            .field("images", &self.lock().len())
            .finish()
    }
}

/// Reads files from disk, pasted images from [`PastedImages`] and text as UTF-8.
#[derive(Clone, Debug, Default)]
pub struct FileReader {
    pasted: PastedImages,
}

impl FileReader {
    #[must_use]
    pub fn new(pasted: PastedImages) -> Self {
        Self { pasted }
    }
}

impl UploadReader for FileReader {
    fn open(&self, file: &FileRef) -> Result<OpenedFile, String> {
        match &file.source {
            FileSource::Path(path) => {
                let (size, content_type, stream) = flaxative_platform::upload_files::open(path)
                    .map_err(|error| error.to_string())?;
                Ok(OpenedFile {
                    size,
                    content_type: Some(content_type),
                    body: Box::pin(stream),
                })
            }
            FileSource::Clipboard(handle) => {
                let png = self
                    .pasted
                    .get(*handle)
                    .ok_or_else(|| "the pasted image is no longer available".to_owned())?;
                Ok(OpenedFile {
                    size: png.len() as u64,
                    content_type: Some("image/png".to_owned()),
                    body: one_chunk(png),
                })
            }
            FileSource::Text(text) => {
                let bytes = Bytes::from(text.clone().into_bytes());
                Ok(OpenedFile {
                    size: bytes.len() as u64,
                    content_type: Some(TEXT_PLAIN.to_owned()),
                    body: one_chunk(bytes),
                })
            }
        }
    }
}

/// Where a job's reports go.
pub(crate) type Report = Arc<dyn Fn(UploadEvent) + Send + Sync>;

/// The jobs that are running, by nonce.
pub(crate) struct Uploads {
    reader: Arc<dyn UploadReader>,
    jobs: HashMap<String, AbortHandle>,
}

impl Uploads {
    pub(crate) fn new(reader: Arc<dyn UploadReader>) -> Self {
        Self {
            reader,
            jobs: HashMap::new(),
        }
    }

    /// Carries out `command`; a started job uses `client` and reports to `report`.
    pub(crate) fn execute(&mut self, command: UploadCommand, client: ApiClient, report: Report) {
        self.jobs.retain(|_, job| !job.is_finished());
        match command {
            UploadCommand::Start(spec) => {
                let nonce = spec.nonce.clone();
                tracing::debug!(
                    files = spec.files.len(),
                    mode = ?spec.mode,
                    "starting an upload"
                );
                let reader = Arc::clone(&self.reader);
                let task = tokio::spawn(run_job(client, reader, spec, report));
                if let Some(earlier) = self.jobs.insert(nonce, task.abort_handle()) {
                    // "Try again" of a job that is somehow still running: the new one wins.
                    earlier.abort();
                }
            }
            UploadCommand::StartForumPost(spec) => {
                let nonce = spec.nonce.clone();
                tracing::debug!(
                    files = spec.files.len(),
                    mode = ?spec.mode,
                    "starting a forum post upload"
                );
                let reader = Arc::clone(&self.reader);
                let task = tokio::spawn(run_forum_post(client, reader, spec, report));
                if let Some(earlier) = self.jobs.insert(nonce, task.abort_handle()) {
                    earlier.abort();
                }
            }
            UploadCommand::Cancel { nonce } => {
                if let Some(job) = self.jobs.remove(&nonce) {
                    tracing::debug!("cancelling an upload");
                    job.abort();
                }
            }
        }
    }

    /// Stops every job: the session they belong to is over.
    pub(crate) fn cancel_all(&mut self) {
        for (_, job) in self.jobs.drain() {
            job.abort();
        }
    }

    /// How many jobs are still running.
    #[cfg(test)]
    pub(crate) fn running(&self) -> usize {
        self.jobs.values().filter(|job| !job.is_finished()).count()
    }
}

impl Drop for Uploads {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

/// Carries out `command` to its end on this task, with `client` and `reader`, and returns
/// every report it made, in order (progress, then the outcome). What the runtime does with an
/// [`UploadCommand`], without the runtime: for the end-to-end tests of jobs the store does not
/// start yet. A `Cancel` reports nothing.
#[doc(hidden)]
pub async fn perform_upload(
    client: ApiClient,
    reader: Arc<dyn UploadReader>,
    command: UploadCommand,
) -> Vec<UploadEvent> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let report: Report = {
        let seen = Arc::clone(&seen);
        Arc::new(move |event| {
            seen.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(event);
        })
    };
    match command {
        UploadCommand::Start(spec) => run_job(client, reader, spec, report).await,
        UploadCommand::StartForumPost(spec) => run_forum_post(client, reader, spec, report).await,
        UploadCommand::Cancel { .. } => {}
    }
    let mut reports = seen.lock().unwrap_or_else(PoisonError::into_inner);
    std::mem::take(&mut *reports)
}

/// One message send, from the first byte to its report.
async fn run_job(
    client: ApiClient,
    reader: Arc<dyn UploadReader>,
    spec: UploadJobSpec,
    report: Report,
) {
    let nonce = spec.nonce.clone();
    match send_message(&client, reader.as_ref(), &spec, &report).await {
        Ok(message) => {
            tracing::debug!("upload done");
            report(UploadEvent::Done {
                nonce,
                message: Box::new(message),
            });
        }
        Err(error) => {
            tracing::debug!(%error, "upload failed");
            report(UploadEvent::Failed { nonce, error });
        }
    }
}

/// One forum or media post with files, from the first byte to its report.
async fn run_forum_post(
    client: ApiClient,
    reader: Arc<dyn UploadReader>,
    spec: ForumPostUploadSpec,
    report: Report,
) {
    let nonce = spec.nonce.clone();
    match create_post(&client, reader.as_ref(), &spec, &report).await {
        Ok(created) => {
            tracing::debug!("forum post upload done");
            report(UploadEvent::ForumPostDone {
                nonce,
                created: Box::new(created),
            });
        }
        Err(error) => {
            tracing::debug!(%error, "forum post upload failed");
            report(UploadEvent::Failed { nonce, error });
        }
    }
}

/// Why a job failed, as the store knows it.
fn failure(error: ApiError) -> CoreError {
    crate::runtime::core_error(error)
}

/// The files of a job and what they are sent with: a message's or a post's starter's.
struct Job<'a> {
    nonce: &'a str,
    /// The channel the files are presigned in: the message's, or the forum.
    channel_id: Snowflake,
    /// One entry per file, in the order of `files` (missing entries are made up).
    attachments: &'a [AttachmentPayload],
    files: &'a [FileRef],
}

impl<'a> Job<'a> {
    fn message(spec: &'a UploadJobSpec) -> Self {
        Self {
            nonce: &spec.nonce,
            channel_id: spec.channel_id,
            attachments: &spec.request.attachments,
            files: &spec.files,
        }
    }

    fn forum_post(spec: &'a ForumPostUploadSpec) -> Self {
        Self {
            nonce: &spec.nonce,
            channel_id: spec.forum_id,
            attachments: &spec.request.message.attachments,
            files: &spec.files,
        }
    }
}

/// A message with files: one multipart request, or the presigned uploads then the message.
async fn send_message(
    client: &ApiClient,
    reader: &dyn UploadReader,
    spec: &UploadJobSpec,
    report: &Report,
) -> Result<Message, CoreError> {
    let job = Job::message(spec);
    match spec.mode {
        UploadPath::Multipart => {
            let (files, progress) = multipart_files(reader, &job, report)?;
            client
                .send_message_with_files(spec.channel_id, &spec.request, files, progress)
                .await
                .map_err(failure)
        }
        UploadPath::Presigned => {
            let attachments = presigned(client, reader, &job, report).await?;
            let mut request = spec.request.clone();
            request.attachments = attachments;
            client
                .send_message(spec.channel_id, &request)
                .await
                .map_err(failure)
        }
    }
}

/// A forum or media post with files (`ForumCommands.ts:58-102`): one multipart
/// `POST /channels/{forum}/threads`, or the presigned uploads in the forum then the JSON post
/// with `upload_filename` in each of the starter's attachments.
async fn create_post(
    client: &ApiClient,
    reader: &dyn UploadReader,
    spec: &ForumPostUploadSpec,
    report: &Report,
) -> Result<ForumPostCreated, CoreError> {
    let job = Job::forum_post(spec);
    match spec.mode {
        UploadPath::Multipart => {
            let (files, progress) = multipart_files(reader, &job, report)?;
            client
                .create_forum_post_with_files(spec.forum_id, &spec.request, files, progress)
                .await
                .map_err(failure)
        }
        UploadPath::Presigned => {
            let attachments = presigned(client, reader, &job, report).await?;
            let mut request = spec.request.clone();
            request.message.attachments = attachments;
            client
                .create_forum_post(spec.forum_id, &request)
                .await
                .map_err(failure)
        }
    }
}

/// Opens every file of `job`, in order.
fn open_all(reader: &dyn UploadReader, job: &Job<'_>) -> Result<Vec<OpenedFile>, CoreError> {
    job.files
        .iter()
        .map(|file| {
            reader
                .open(file)
                .map_err(|error| CoreError::Other(format!("cannot read a file: {error}")))
        })
        .collect()
}

/// The name file `index` is stored under: the attachment entry's (with its `SPOILER_`
/// prefix), else the file's own.
fn stored_name(job: &Job<'_>, index: usize) -> String {
    job.attachments
        .get(index)
        .map(|entry| entry.filename.clone())
        .filter(|name| !name.is_empty())
        .or_else(|| job.files.get(index).map(|file| file.name.clone()))
        .unwrap_or_else(|| "file".to_owned())
}

/// The content type file `index` is sent as.
fn content_type(job: &Job<'_>, index: usize, opened: &OpenedFile) -> String {
    opened
        .content_type
        .clone()
        .or_else(|| job.files.get(index).map(|file| file.content_type.clone()))
        .filter(|kind| !kind.is_empty())
        .unwrap_or_else(|| OCTET_STREAM.to_owned())
}

/// The files of `job` as multipart parts, and the progress callback of the request.
fn multipart_files(
    reader: &dyn UploadReader,
    job: &Job<'_>,
    report: &Report,
) -> Result<(Vec<UploadFile>, Progress), CoreError> {
    let opened = open_all(reader, job)?;
    let files = opened
        .into_iter()
        .enumerate()
        .map(|(index, file)| UploadFile {
            name: stored_name(job, index),
            content_type: content_type(job, index, &file),
            size: file.size,
            body: UploadBody::new(file.body),
        })
        .collect();
    let progress = Throttle::new(job.nonce.to_owned(), Arc::clone(report));
    let callback: Progress = Arc::new(move |sent, total| progress.offer(sent, total));
    Ok((files, callback))
}

/// Uploads the files of `job` on presigned URLs and returns the attachment entries that name
/// the uploads, to send in place of the job's.
async fn presigned(
    client: &ApiClient,
    reader: &dyn UploadReader,
    job: &Job<'_>,
    report: &Report,
) -> Result<Vec<AttachmentPayload>, CoreError> {
    let opened = open_all(reader, job)?;
    let sizes: Vec<u64> = opened.iter().map(|file| file.size).collect();
    let kinds: Vec<String> = opened
        .iter()
        .enumerate()
        .map(|(index, file)| content_type(job, index, file))
        .collect();
    let items = (0..opened.len())
        .map(|index| PresignItem {
            id: u32::try_from(index).unwrap_or(u32::MAX),
            filename: stored_name(job, index),
            file_size: sizes[index],
            content_type: kinds[index].clone(),
        })
        .collect();
    let plans = client
        .presign_attachments(job.channel_id, &PresignRequest { attachments: items })
        .await
        .map_err(failure)?
        .attachments;

    let total = sizes.iter().sum::<u64>();
    let progress = Arc::new(Throttle::new(job.nonce.to_owned(), Arc::clone(report)));
    let sent = Arc::new(AtomicU64::new(0));
    progress.offer(0, total);

    let mut opened: Vec<Option<OpenedFile>> = opened.into_iter().map(Some).collect();
    let mut stored = Vec::with_capacity(opened.len());
    let mut complete = Vec::new();
    for (index, slot) in opened.iter_mut().enumerate() {
        let id = u32::try_from(index).unwrap_or(u32::MAX);
        let plan = plans
            .iter()
            .find(|plan| plan.id == id)
            .ok_or_else(|| CoreError::Decode(format!("no upload plan for file {index}")))?;
        let file = slot
            .take()
            .ok_or_else(|| CoreError::Other("a file was read twice".to_owned()))?;
        let counter = Counted {
            sent: Arc::clone(&sent),
            total,
            progress: Arc::clone(&progress),
        };
        match &plan.upload_mode {
            UploadMode::Singlepart { upload_url } => {
                single(client, reader, job, index, plan, upload_url, file, &counter).await?;
            }
            UploadMode::Multipart {
                upload_id,
                part_size,
                parts,
            } => {
                multi(client, file, *part_size, parts, &counter).await?;
                complete.push(CompleteUpload {
                    upload_filename: plan.upload_filename.clone(),
                    upload_id: upload_id.clone(),
                });
            }
        }
        stored.push(plan.upload_filename.clone());
    }
    if !complete.is_empty() {
        let answer = client
            .complete_uploads(
                job.channel_id,
                &CompleteUploadsRequest { uploads: complete },
            )
            .await
            .map_err(failure)?;
        tracing::debug!(
            completed = answer.uploads.len(),
            "multipart uploads completed"
        );
    }
    progress.finish(total);

    Ok(presigned_attachments(job, &stored, &sizes, &kinds, &plans))
}

/// The attachment entries as sent after a presigned upload: each names its upload.
fn presigned_attachments(
    job: &Job<'_>,
    stored: &[String],
    sizes: &[u64],
    kinds: &[String],
    plans: &[PresignedUpload],
) -> Vec<AttachmentPayload> {
    let mut attachments = job.attachments.to_vec();
    for (index, upload_filename) in stored.iter().enumerate() {
        let id = u32::try_from(index).unwrap_or(u32::MAX);
        // The type the server derived for the upload, which is what it stored.
        let kind = plans
            .iter()
            .find(|plan| plan.id == id)
            .map(|plan| plan.content_type.clone())
            .filter(|kind| !kind.is_empty())
            .unwrap_or_else(|| kinds[index].clone());
        let name = stored_name(job, index);
        match attachments.get_mut(index) {
            Some(entry) => {
                entry.id = AttachmentPayloadId::Index(id);
                entry.upload_filename = Some(upload_filename.clone());
                entry.file_size = Some(sizes[index]);
                entry.content_type = Some(kind);
            }
            None => attachments.push(AttachmentPayload {
                id: AttachmentPayloadId::Index(id),
                filename: name,
                upload_filename: Some(upload_filename.clone()),
                file_size: Some(sizes[index]),
                content_type: Some(kind),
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

/// Bytes sent of a job, across its files and parts.
struct Counted {
    sent: Arc<AtomicU64>,
    total: u64,
    progress: Arc<Throttle>,
}

impl Counted {
    fn add(&self, bytes: u64) {
        let now = self.sent.fetch_add(bytes, Ordering::Relaxed) + bytes;
        self.progress.offer(now.min(self.total), self.total);
    }

    fn take_back(&self, bytes: u64) {
        let _ = self
            .sent
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |sent| {
                Some(sent.saturating_sub(bytes))
            });
    }
}

/// One `PUT` of a whole file, tried [`PART_ATTEMPTS`] times (reading the file again for each).
#[allow(clippy::too_many_arguments, reason = "the pieces of one job, borrowed")]
async fn single(
    client: &ApiClient,
    reader: &dyn UploadReader,
    job: &Job<'_>,
    index: usize,
    plan: &PresignedUpload,
    url: &SecretString,
    first: OpenedFile,
    counter: &Counted,
) -> Result<(), CoreError> {
    let kind = if plan.content_type.is_empty() {
        content_type(job, index, &first)
    } else {
        plan.content_type.clone()
    };
    let mut file = Some(first);
    let mut wait = RETRY_BACKOFF;
    let mut attempt = 1;
    loop {
        let opened = match file.take() {
            Some(file) => file,
            None => reader
                .open(&job.files[index])
                .map_err(|error| CoreError::Other(format!("cannot read a file: {error}")))?,
        };
        let size = opened.size;
        let reported = Arc::new(AtomicU64::new(0));
        let callback: Progress = {
            let reported = Arc::clone(&reported);
            let sent = Arc::clone(&counter.sent);
            let progress = Arc::clone(&counter.progress);
            let total = counter.total;
            Arc::new(move |now, _| {
                let before = reported.swap(now, Ordering::Relaxed);
                let delta = now.saturating_sub(before);
                let all = sent.fetch_add(delta, Ordering::Relaxed) + delta;
                progress.offer(all.min(total), total);
            })
        };
        match client
            .put_upload(url, &kind, UploadBody::new(opened.body), size, callback)
            .await
        {
            Ok(()) => return Ok(()),
            Err(error) if attempt < PART_ATTEMPTS && retryable(&error) => {
                tracing::debug!(%error, attempt, "retrying an upload");
                counter.take_back(reported.load(Ordering::Relaxed));
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(RETRY_BACKOFF_MAX);
                attempt += 1;
            }
            Err(error) => return Err(failure(error)),
        }
    }
}

/// The parts of a multipart upload: the file cut into `part_size` pieces, [`PARALLEL_PARTS`]
/// on their way at once, each tried [`PART_ATTEMPTS`] times.
async fn multi(
    client: &ApiClient,
    file: OpenedFile,
    part_size: u64,
    parts: &[UploadPart],
    counter: &Counted,
) -> Result<(), CoreError> {
    let part_size = usize::try_from(part_size)
        .ok()
        .filter(|size| *size > 0)
        .ok_or_else(|| CoreError::Decode("an upload plan has no part size".to_owned()))?;
    let expected = usize::try_from(file.size.div_ceil(part_size as u64)).unwrap_or(usize::MAX);
    if expected != parts.len() {
        return Err(CoreError::Decode(format!(
            "the upload plan has {} parts, the file needs {expected}",
            parts.len()
        )));
    }
    let mut parts = parts.iter();
    let mut running: JoinSet<Result<u64, ApiError>> = JoinSet::new();
    let mut body = file.body;
    let mut buffer = BytesMut::with_capacity(part_size);
    let mut finished = false;
    while !finished {
        // Fill one part (the last one may be shorter).
        while buffer.len() < part_size {
            match body.next().await {
                Some(Ok(chunk)) => buffer.extend_from_slice(&chunk),
                Some(Err(error)) => {
                    return Err(CoreError::Other(format!("cannot read a file: {error}")));
                }
                None => {
                    finished = true;
                    break;
                }
            }
        }
        while !buffer.is_empty() {
            let take = buffer.len().min(part_size);
            if take < part_size && !finished {
                break;
            }
            let chunk = buffer.split_to(take).freeze();
            let part = parts.next().ok_or_else(|| {
                CoreError::Decode("the file is longer than its upload plan".to_owned())
            })?;
            while running.len() >= PARALLEL_PARTS {
                joined(&mut running, counter).await?;
            }
            let client = client.clone();
            let url = part.upload_url.clone();
            running.spawn(async move { put_part(&client, &url, chunk).await });
        }
    }
    while !running.is_empty() {
        joined(&mut running, counter).await?;
    }
    if parts.next().is_some() {
        return Err(CoreError::Decode(
            "the file is shorter than its upload plan".to_owned(),
        ));
    }
    Ok(())
}

/// Waits for one part of `running` and counts its bytes.
async fn joined(
    running: &mut JoinSet<Result<u64, ApiError>>,
    counter: &Counted,
) -> Result<(), CoreError> {
    match running.join_next().await {
        Some(Ok(Ok(bytes))) => {
            counter.add(bytes);
            Ok(())
        }
        Some(Ok(Err(error))) => Err(failure(error)),
        Some(Err(error)) => Err(CoreError::Other(format!("an upload part stopped: {error}"))),
        None => Ok(()),
    }
}

/// One part, tried [`PART_ATTEMPTS`] times with growing waits; its length on success.
async fn put_part(client: &ApiClient, url: &SecretString, chunk: Bytes) -> Result<u64, ApiError> {
    let mut wait = RETRY_BACKOFF;
    let mut attempt = 1;
    loop {
        match client.put_upload_part(url, chunk.clone()).await {
            Ok(()) => return Ok(chunk.len() as u64),
            Err(error) if attempt < PART_ATTEMPTS && retryable(&error) => {
                tracing::debug!(%error, attempt, "retrying an upload part");
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(RETRY_BACKOFF_MAX);
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

/// Whether a failed `PUT` is worth another attempt: the network, the storage having a bad
/// moment, or a rate limit.
fn retryable(error: &ApiError) -> bool {
    match error {
        ApiError::Transport(_) | ApiError::RateLimited { .. } | ApiError::Unavailable { .. } => {
            true
        }
        ApiError::Http { status, .. } => *status >= 500 || *status == 408 || *status == 429,
        ApiError::Unauthorized
        | ApiError::CaptchaRequired { .. }
        | ApiError::IpAuthorizationRequired
        | ApiError::Invalid { .. }
        | ApiError::Decode(_) => false,
    }
}

/// Passes progress on at most every [`PROGRESS_INTERVAL`], and always the end.
struct Throttle {
    nonce: String,
    report: Report,
    last: Mutex<Option<Instant>>,
}

impl Throttle {
    fn new(nonce: String, report: Report) -> Self {
        Self {
            nonce,
            report,
            last: Mutex::new(None),
        }
    }

    fn offer(&self, sent: u64, total: u64) {
        let now = Instant::now();
        let due = {
            let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
            let due = sent >= total
                || last.is_none_or(|last| now.duration_since(last) >= PROGRESS_INTERVAL);
            if due {
                *last = Some(now);
            }
            due
        };
        if due {
            (self.report)(UploadEvent::Progress {
                nonce: self.nonce.clone(),
                sent,
                total,
            });
        }
    }

    fn finish(&self, total: u64) {
        self.offer(total, total);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collecting() -> (Report, Arc<Mutex<Vec<UploadEvent>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let report: Report = {
            let seen = Arc::clone(&seen);
            Arc::new(move |event| seen.lock().expect("lock").push(event))
        };
        (report, seen)
    }

    #[test]
    fn progress_is_throttled_to_100ms_but_keeps_the_end() {
        let (report, seen) = collecting();
        let throttle = Throttle::new("n".to_owned(), report);
        for sent in 0..100 {
            throttle.offer(sent, 100);
        }
        throttle.offer(100, 100);
        let seen = seen.lock().expect("lock");
        assert_eq!(seen.len(), 2, "the first and the last: {seen:?}");
        assert!(matches!(
            seen[1],
            UploadEvent::Progress {
                sent: 100,
                total: 100,
                ..
            }
        ));
    }

    #[test]
    fn pasted_images_are_kept_under_their_handle() {
        let pasted = PastedImages::default();
        let a = pasted.keep(Bytes::from_static(b"one"));
        let b = pasted.keep(Bytes::from_static(b"two"));
        assert_ne!(a, b);
        assert_eq!(pasted.get(b).as_deref(), Some(&b"two"[..]));
        pasted.forget(a);
        assert!(pasted.get(a).is_none());
    }

    #[tokio::test]
    async fn text_and_pasted_images_are_read_from_memory() {
        let pasted = PastedImages::default();
        let handle = pasted.keep(Bytes::from_static(b"\x89PNG"));
        let reader = FileReader::new(pasted);
        let text = FileRef {
            id: 1,
            source: FileSource::Text("hello".to_owned()),
            name: "message.txt".to_owned(),
            size: 5,
            content_type: TEXT_PLAIN.to_owned(),
        };
        let opened = reader.open(&text).expect("text opens");
        assert_eq!(opened.size, 5);
        assert_eq!(opened.content_type.as_deref(), Some(TEXT_PLAIN));
        let image = FileRef {
            source: FileSource::Clipboard(handle),
            ..text.clone()
        };
        assert_eq!(reader.open(&image).expect("the image opens").size, 4);
        let gone = FileRef {
            source: FileSource::Clipboard(handle + 1),
            ..text
        };
        assert!(reader.open(&gone).is_err());
    }

    #[test]
    fn a_missing_file_is_an_error_without_its_path() {
        let reader = FileReader::default();
        let file = FileRef {
            id: 1,
            source: FileSource::Path("/nonexistent/secret-dir/file.bin".into()),
            name: "file.bin".to_owned(),
            size: 1,
            content_type: OCTET_STREAM.to_owned(),
        };
        let error = reader.open(&file).expect_err("no such file");
        assert!(!error.contains("secret-dir"), "{error}");
    }

    #[test]
    fn only_trouble_another_attempt_can_fix_is_retried() {
        assert!(retryable(&ApiError::Http {
            status: 503,
            code: None,
            message: String::new()
        }));
        assert!(!retryable(&ApiError::Http {
            status: 403,
            code: None,
            message: String::new()
        }));
        assert!(!retryable(&ApiError::Unauthorized));
    }
}
