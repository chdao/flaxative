//! Uploads: the `multipart/form-data` body of a message send, and the presigned flow (upload
//! URLs on this server, `PUT` without a token, multipart parts completed later), as the fork's
//! `MessageRequestParser.ts` and `AttachmentUploadService.ts` serve them. The bytes stay in
//! memory and are served back under `/media/attachments/`.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use url::Url;

/// Presigned uploads up to this size are a single `PUT` (`ATTACHMENT_UPLOAD_CHUNK_THRESHOLD`,
/// `packages/constants/src/LimitConstants.ts:85`).
pub(crate) const CHUNK_THRESHOLD: u64 = 10 * MIB;
/// Smallest part of a multipart upload, and the step part sizes are rounded to
/// (`LimitConstants.ts:86-88`).
const MIN_PART: u64 = 10 * MIB;
const PART_STEP: u64 = MIB;
const TARGET_PARTS: u64 = 20;
const MIB: u64 = 1024 * 1024;

/// The part size the server picks for a file (`resolveAttachmentUploadPartSize`,
/// `LimitConstants.ts:91-95`).
pub(crate) fn part_size(file_size: u64) -> u64 {
    let raw = file_size.div_ceil(TARGET_PARTS);
    let aligned = raw.div_ceil(PART_STEP) * PART_STEP;
    aligned.max(MIN_PART)
}

/// One part of a `multipart/form-data` body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FormPart {
    pub(crate) name: String,
    pub(crate) filename: Option<String>,
    pub(crate) content_type: Option<String>,
    pub(crate) data: Vec<u8>,
}

/// The `boundary` parameter of a `multipart/form-data` content type.
pub(crate) fn boundary(content_type: &str) -> Option<String> {
    let mut params = content_type.split(';');
    let kind = params.next()?.trim();
    if !kind.eq_ignore_ascii_case("multipart/form-data") {
        return None;
    }
    params.find_map(|param| {
        let (name, value) = param.split_once('=')?;
        name.trim()
            .eq_ignore_ascii_case("boundary")
            .then(|| value.trim().trim_matches('"').to_owned())
    })
}

/// Splits a `multipart/form-data` body (RFC 7578). `None` when it is not one.
pub(crate) fn parse_form(body: &[u8], boundary: &str) -> Option<Vec<FormPart>> {
    let delimiter = format!("--{boundary}").into_bytes();
    let mut parts = Vec::new();
    let mut at = find(body, &delimiter, 0)? + delimiter.len();
    loop {
        if body.get(at..at + 2) == Some(b"--") {
            return Some(parts);
        }
        at = skip_crlf(body, at)?;
        let headers_end = find(body, b"\r\n\r\n", at)?;
        let headers = std::str::from_utf8(&body[at..headers_end]).ok()?;
        let data_start = headers_end + 4;
        let mut closing = b"\r\n".to_vec();
        closing.extend_from_slice(&delimiter);
        let data_end = find(body, &closing, data_start)?;
        let mut part = FormPart {
            name: String::new(),
            filename: None,
            content_type: None,
            data: body[data_start..data_end].to_vec(),
        };
        for line in headers.split("\r\n") {
            let Some((header, value)) = line.split_once(':') else {
                continue;
            };
            if header.trim().eq_ignore_ascii_case("content-disposition") {
                part.name = disposition_param(value, "name")?;
                part.filename = disposition_param(value, "filename");
            } else if header.trim().eq_ignore_ascii_case("content-type") {
                part.content_type = Some(value.trim().to_owned());
            }
        }
        parts.push(part);
        at = data_end + closing.len();
    }
}

fn skip_crlf(body: &[u8], at: usize) -> Option<usize> {
    (body.get(at..at + 2) == Some(b"\r\n")).then_some(at + 2)
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from > haystack.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|at| at + from)
}

/// `name="..."` of a `Content-Disposition` value.
fn disposition_param(value: &str, wanted: &str) -> Option<String> {
    value.split(';').skip(1).find_map(|param| {
        let (name, value) = param.split_once('=')?;
        (name.trim() == wanted).then(|| value.trim().trim_matches('"').to_owned())
    })
}

/// A file field's index: `files[n]` (or the legacy `file`, `fileN`), as the server reads it
/// (`MessageRequestParser.ts`, `getMultipartFileFieldIndex`). `Err` for a `files[...]` name it
/// cannot read.
pub(crate) fn file_index(name: &str, next_legacy: u32) -> Result<Option<(u32, bool)>, ()> {
    if let Some(inner) = name
        .strip_prefix("files[")
        .and_then(|rest| rest.strip_suffix(']'))
    {
        return inner
            .parse()
            .map(|index| Some((index, false)))
            .map_err(|_| ());
    }
    if name.starts_with("files[") {
        return Err(());
    }
    match name.strip_prefix("file") {
        Some("") => Ok(Some((next_legacy, true))),
        Some(digits) if digits.bytes().all(|b| b.is_ascii_digit()) => {
            Ok(digits.parse().ok().map(|index| (index, true)))
        }
        _ => Ok(None),
    }
}

/// An object in the upload bucket: what a presigned `PUT` stored, under its `upload_filename`.
#[derive(Clone, Debug)]
pub(crate) struct Object {
    pub(crate) content_type: String,
    pub(crate) bytes: Arc<[u8]>,
}

/// What an upload URL may write.
#[derive(Clone, Debug)]
enum Target {
    Single {
        key: String,
        size: u64,
        content_type: String,
    },
    Part {
        upload_id: String,
        part_number: u32,
    },
}

/// A multipart upload waiting for its parts and its completion.
#[derive(Clone, Debug)]
struct Pending {
    key: String,
    content_type: String,
    part_count: u32,
    parts: BTreeMap<u32, Vec<u8>>,
}

/// The upload bucket of one server.
#[derive(Debug, Default)]
pub(crate) struct Bucket {
    urls: HashMap<String, Target>,
    multipart: HashMap<String, Pending>,
    objects: HashMap<String, Object>,
    next: u64,
}

/// Why a presigned `PUT` or a completion was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BucketError {
    /// The URL was never handed out.
    UnknownUrl,
    /// The body is not the size the URL was signed for.
    WrongSize,
    /// A completion names an upload that does not exist or misses parts.
    Incomplete,
}

/// One presigned upload, for the answer of `POST /channels/{id}/attachments`.
#[derive(Clone, Debug)]
pub(crate) enum Presigned {
    Single {
        key: String,
        url: String,
    },
    Multipart {
        key: String,
        upload_id: String,
        part_size: u64,
        urls: Vec<String>,
    },
}

impl Bucket {
    fn token(&mut self, prefix: &str) -> String {
        self.next += 1;
        // Unguessable enough for a loopback test server; never a real credential.
        format!(
            "{prefix}{:016x}{:08x}",
            self.next.wrapping_mul(0x9e37_79b9_7f4a_7c15),
            self.next
        )
    }

    /// Hands out the upload URL(s) for one file: one `PUT` up to [`CHUNK_THRESHOLD`], parts of
    /// [`part_size`] above it. URLs point at `<instance>/uploads/<token>`.
    pub(crate) fn presign(
        &mut self,
        instance: &Url,
        file_size: u64,
        content_type: &str,
    ) -> Presigned {
        let key = format!("attachments/uploads/{}", self.token("k"));
        let url = |token: &str| format!("{}uploads/{token}", instance);
        if file_size <= CHUNK_THRESHOLD {
            let token = self.token("s");
            self.urls.insert(
                token.clone(),
                Target::Single {
                    key: key.clone(),
                    size: file_size,
                    content_type: content_type.to_owned(),
                },
            );
            return Presigned::Single {
                key,
                url: url(&token),
            };
        }
        let size = part_size(file_size);
        let count = u32::try_from(file_size.div_ceil(size)).unwrap_or(u32::MAX);
        let upload_id = self.token("u");
        let mut urls = Vec::new();
        for part_number in 1..=count {
            let token = self.token("p");
            self.urls.insert(
                token.clone(),
                Target::Part {
                    upload_id: upload_id.clone(),
                    part_number,
                },
            );
            urls.push(url(&token));
        }
        self.multipart.insert(
            upload_id.clone(),
            Pending {
                key: key.clone(),
                content_type: content_type.to_owned(),
                part_count: count,
                parts: BTreeMap::new(),
            },
        );
        Presigned::Multipart {
            key,
            upload_id,
            part_size: size,
            urls,
        }
    }

    /// A `PUT` to an upload URL. Returns the part's ETag.
    pub(crate) fn put(&mut self, token: &str, body: &[u8]) -> Result<String, BucketError> {
        let target = self
            .urls
            .get(token)
            .cloned()
            .ok_or(BucketError::UnknownUrl)?;
        match target {
            Target::Single {
                key,
                size,
                content_type,
            } => {
                if body.len() as u64 != size {
                    return Err(BucketError::WrongSize);
                }
                self.objects.insert(
                    key,
                    Object {
                        content_type,
                        bytes: body.into(),
                    },
                );
            }
            Target::Part {
                upload_id,
                part_number,
            } => {
                let pending = self
                    .multipart
                    .get_mut(&upload_id)
                    .ok_or(BucketError::UnknownUrl)?;
                pending.parts.insert(part_number, body.to_vec());
            }
        }
        Ok(format!("\"{:08x}\"", body.len()))
    }

    /// `POST .../attachments/complete`: joins the parts into the object.
    pub(crate) fn complete(&mut self, key: &str, upload_id: &str) -> Result<(), BucketError> {
        let pending = self
            .multipart
            .get(upload_id)
            .filter(|pending| pending.key == key)
            .ok_or(BucketError::Incomplete)?;
        let complete = (1..=pending.part_count).all(|part| pending.parts.contains_key(&part));
        if !complete {
            return Err(BucketError::Incomplete);
        }
        let pending = self
            .multipart
            .remove(upload_id)
            .ok_or(BucketError::Incomplete)?;
        let bytes: Vec<u8> = pending.parts.into_values().flatten().collect();
        self.objects.insert(
            pending.key,
            Object {
                content_type: pending.content_type,
                bytes: bytes.into(),
            },
        );
        Ok(())
    }

    /// The object a finished upload stored.
    pub(crate) fn object(&self, key: &str) -> Option<Object> {
        self.objects.get(key).cloned()
    }
}

/// The content type the server derives from a file name (`getContentTypeFromFilename`), for the
/// common extensions; anything else is `application/octet-stream`.
pub(crate) fn content_type_of(filename: &str) -> &'static str {
    let extension = filename
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        // Voice messages (sub-project 15): the server's `mime` table.
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "json" => "application/json",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_parts_are_split_with_their_headers() {
        let body = b"--b\r\nContent-Disposition: form-data; name=\"payload_json\"\r\n\r\n{\"a\":1}\r\n\
--b\r\nContent-Disposition: form-data; name=\"files[0]\"; filename=\"x.bin\"\r\nContent-Type: application/octet-stream\r\n\r\n\x00\r\n\x01\r\n--b--\r\n";
        let parts = parse_form(body, "b").unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].name, "payload_json");
        assert_eq!(parts[0].data, b"{\"a\":1}");
        assert_eq!(parts[1].filename.as_deref(), Some("x.bin"));
        assert_eq!(parts[1].data, b"\x00\r\n\x01");
        assert!(parse_form(b"garbage", "b").is_none());
        assert_eq!(
            boundary("multipart/form-data; boundary=\"abc\""),
            Some("abc".to_owned())
        );
        assert_eq!(boundary("application/json"), None);
    }

    #[test]
    fn file_field_names_follow_the_server() {
        assert_eq!(file_index("files[3]", 0), Ok(Some((3, false))));
        assert_eq!(file_index("files[x]", 0), Err(()));
        assert_eq!(file_index("file", 2), Ok(Some((2, true))));
        assert_eq!(file_index("file4", 0), Ok(Some((4, true))));
        assert_eq!(file_index("payload_json", 0), Ok(None));
    }

    #[test]
    fn part_sizes_follow_the_server() {
        assert_eq!(part_size(11 * MIB), 10 * MIB);
        assert_eq!(part_size(500 * MIB), 25 * MIB);
        assert_eq!(part_size(201 * MIB + 1), 11 * MIB);
    }

    #[test]
    fn multipart_uploads_need_every_part_before_completion() {
        let mut bucket = Bucket::default();
        let instance = Url::parse("http://127.0.0.1:1/").unwrap();
        let Presigned::Multipart {
            key,
            upload_id,
            urls,
            ..
        } = bucket.presign(&instance, 11 * MIB, "application/octet-stream")
        else {
            panic!("multipart");
        };
        let token = |url: &str| url.rsplit('/').next().unwrap().to_owned();
        bucket.put(&token(&urls[0]), &[1; 4]).unwrap();
        assert_eq!(
            bucket.complete(&key, &upload_id),
            Err(BucketError::Incomplete)
        );
        bucket.put(&token(&urls[1]), &[2; 2]).unwrap();
        bucket.complete(&key, &upload_id).unwrap();
        assert_eq!(&*bucket.object(&key).unwrap().bytes, &[1, 1, 1, 1, 2, 2]);
        assert_eq!(bucket.put("nope", &[]), Err(BucketError::UnknownUrl));
    }
}
