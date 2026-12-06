//! The text of text and code attachments, for their inline preview (#377;
//! `fork:fluxer_app/src/features/channel/components/embeds/attachments/TextualAttachmentPreview.tsx`,
//! `feat/messaging/utils/AttachmentPreviewUtils.ts`).
//!
//! Which files get a preview is the original's rule ([`should_preview`]: a textual type or
//! extension, at most [`TEXT_PREVIEW_MAX_BYTES`]). The UI sends
//! [`UserAction::LoadTextPreview`] for a preview it shows; the store asks the runtime once per
//! attachment (`ApiRequest::FetchMedia` with [`MediaPurpose::Text`]), which answers with
//! [`ApiResult::AttachmentText`] (`None` past the size cap, the original's
//! `PreviewSizeLimitError`) or fails (the original's network error). The result is kept per
//! attachment ([`TextPreviews::get`]) for the session.
//!
//! The copy button puts a loaded text on the clipboard ([`UserAction::CopyTextPreview`]);
//! "Wrap text" ([`UserAction::ToggleTextPreviewWrap`], [`TextPreviews::wrap`]) wraps the
//! long lines of every preview, for the session (the original keeps it as a synced setting).
//! A CSV file ([`is_csv`]) shows as a table of its rows ([`csv_rows`]).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use fluxer_proto::Snowflake;
use fluxer_proto::models::Attachment;

use crate::chat::port::ClipboardWrite;
use crate::effect::{ApiRequest, Effect, Effects};
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::EffectId;
use crate::voice::MediaPurpose;

/// `TEXT_PREVIEW_MAX_BYTES`: larger files are not previewed (nor read past this).
pub const TEXT_PREVIEW_MAX_BYTES: u64 = 128 * 1024;

/// `TEXTUAL_MIME_PREFIXES`.
const TEXTUAL_MIME_PREFIXES: [&str; 5] = [
    "text/",
    "application/json",
    "application/ld+json",
    "application/xml",
    "application/javascript",
];
/// `TEXTUAL_MIME_EXACT`.
const TEXTUAL_MIME_EXACT: [&str; 6] = [
    "application/x-sh",
    "application/x-shellscript",
    "application/x-bash",
    "application/sql",
    "application/x-yaml",
    "package/manifest+json",
];
/// `EXTENSION_LANGUAGE_MAP` (every `TEXTUAL_EXTENSIONS` entry has one).
const EXTENSION_LANGUAGES: [(&str, &str); 36] = [
    ("txt", "plaintext"),
    ("md", "markdown"),
    ("markdown", "markdown"),
    ("log", "plaintext"),
    ("json", "json"),
    ("js", "javascript"),
    ("jsx", "javascript"),
    ("ts", "typescript"),
    ("tsx", "typescript"),
    ("py", "python"),
    ("java", "java"),
    ("c", "c"),
    ("cpp", "cpp"),
    ("h", "cpp"),
    ("cs", "csharp"),
    ("css", "css"),
    ("scss", "scss"),
    ("sass", "scss"),
    ("html", "xml"),
    ("htm", "xml"),
    ("xml", "xml"),
    ("yml", "yaml"),
    ("yaml", "yaml"),
    ("sh", "bash"),
    ("bash", "bash"),
    ("ps1", "powershell"),
    ("go", "go"),
    ("rb", "ruby"),
    ("php", "php"),
    ("rust", "rust"),
    ("dockerfile", "dockerfile"),
    ("sql", "sql"),
    ("ini", "ini"),
    ("cfg", "ini"),
    ("conf", "ini"),
    ("csv", "plaintext"),
];
/// `MIME_LANGUAGE_MAP`.
const MIME_LANGUAGES: [(&str, &str); 26] = [
    ("application/json", "json"),
    ("application/ld+json", "json"),
    ("application/javascript", "javascript"),
    ("application/x-javascript", "javascript"),
    ("text/javascript", "javascript"),
    ("application/typescript", "typescript"),
    ("text/typescript", "typescript"),
    ("text/html", "xml"),
    ("application/xhtml+xml", "xml"),
    ("application/xml", "xml"),
    ("text/xml", "xml"),
    ("text/css", "css"),
    ("application/xml+rss", "xml"),
    ("application/atom+xml", "xml"),
    ("application/x-yaml", "yaml"),
    ("text/yaml", "yaml"),
    ("text/markdown", "markdown"),
    ("text/x-markdown", "markdown"),
    ("text/csv", "plaintext"),
    ("application/csv", "plaintext"),
    ("application/x-sh", "bash"),
    ("application/x-shellscript", "bash"),
    ("application/x-bash", "bash"),
    ("application/x-php", "php"),
    ("application/x-python", "python"),
    ("application/x-ruby", "ruby"),
];

fn mime(attachment: &Attachment) -> String {
    attachment
        .content_type
        .as_deref()
        .unwrap_or("")
        .to_lowercase()
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_owned()
}

fn extension(attachment: &Attachment) -> Option<String> {
    attachment
        .filename
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_lowercase())
        .or_else(|| Some(attachment.filename.to_lowercase()))
        .filter(|extension| !extension.is_empty())
}

/// `isTextualAttachment`: a file with a URL, not expired, of a textual type or extension.
#[must_use]
pub fn is_textual(attachment: &Attachment) -> bool {
    if attachment.url.is_empty() || attachment.expired {
        return false;
    }
    let mime = mime(attachment);
    if !mime.is_empty()
        && (TEXTUAL_MIME_PREFIXES
            .iter()
            .any(|prefix| mime.starts_with(prefix))
            || TEXTUAL_MIME_EXACT.contains(&mime.as_str()))
    {
        return true;
    }
    extension(attachment).is_some_and(|extension| {
        EXTENSION_LANGUAGES
            .iter()
            .any(|(known, _)| *known == extension)
    })
}

/// `shouldPreviewAttachment`: textual and at most [`TEXT_PREVIEW_MAX_BYTES`].
#[must_use]
pub fn should_preview(attachment: &Attachment) -> bool {
    is_textual(attachment) && attachment.size <= TEXT_PREVIEW_MAX_BYTES
}

/// `getLanguageFromAttachment`: by extension, else by type; `None` when neither says.
#[must_use]
pub fn language_of(attachment: &Attachment) -> Option<&'static str> {
    extension(attachment)
        .and_then(|extension| {
            EXTENSION_LANGUAGES
                .iter()
                .find(|(known, _)| *known == extension)
                .map(|(_, language)| *language)
        })
        .or_else(|| {
            let mime = mime(attachment);
            MIME_LANGUAGES
                .iter()
                .find(|(known, _)| *known == mime)
                .map(|(_, language)| *language)
        })
}

/// `isCsvAttachment`: a `.csv` file, or of type `text/csv` or `application/csv`.
#[must_use]
pub fn is_csv(attachment: &Attachment) -> bool {
    let extension = attachment
        .filename
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_lowercase();
    let mime = mime(attachment);
    extension == "csv" || mime == "text/csv" || mime == "application/csv"
}

/// `parseCsvRows`: the rows of a CSV text, its cells split on commas outside double quotes
/// (`""` inside quotes is one quote), its rows on `\n`, `\r` or `\r\n` outside quotes.
#[must_use]
pub fn csv_rows(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut cell)),
            '\n' | '\r' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
                if character == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
            }
            other => cell.push(other),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

/// An attachment's text, as far as the store has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextPreview {
    /// Asked for, not answered yet.
    Loading,
    /// The file's text (invalid UTF-8 replaced).
    Loaded(Arc<str>),
    /// Larger than [`TEXT_PREVIEW_MAX_BYTES`] (`PreviewError { type: 'size' }`).
    TooLarge,
    /// The download failed (`PreviewError { type: 'network' }`).
    Failed,
}

/// The texts asked for and their answers (`app.chat.text_previews`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextPreviews {
    by_attachment: HashMap<Snowflake, TextPreview>,
    requests: HashMap<EffectId, Snowflake>,
    /// The previews shown expanded (`previewExpansionState`, for the session).
    expanded: HashSet<Snowflake>,
    /// Long lines wrap ("Wrap text", `TextualPreview.wrapText`).
    pub wrap: bool,
}

impl TextPreviews {
    /// What the store has of `attachment`'s text; `None` before it was asked for.
    #[must_use]
    pub fn get(&self, attachment: Snowflake) -> Option<&TextPreview> {
        self.by_attachment.get(&attachment)
    }

    /// Whether `attachment`'s preview is expanded.
    #[must_use]
    pub fn is_expanded(&self, attachment: Snowflake) -> bool {
        self.expanded.contains(&attachment)
    }

    pub(crate) fn reduce(&mut self, event: &CoreEvent, effects: &mut Effects<'_>) {
        match event {
            CoreEvent::User(UserAction::LoadTextPreview { attachment_id, url })
                if !self.by_attachment.contains_key(attachment_id) =>
            {
                if url.is_empty() {
                    self.by_attachment
                        .insert(*attachment_id, TextPreview::Failed);
                    return;
                }
                let id = effects.api(ApiRequest::FetchMedia {
                    url: url.clone(),
                    purpose: MediaPurpose::Text {
                        attachment_id: *attachment_id,
                    },
                });
                self.requests.insert(id, *attachment_id);
                self.by_attachment
                    .insert(*attachment_id, TextPreview::Loading);
            }
            CoreEvent::Api(ApiResult::AttachmentText {
                attachment_id,
                text,
            }) => {
                self.requests.retain(|_, waiting| waiting != attachment_id);
                self.by_attachment.insert(
                    *attachment_id,
                    text.as_ref().map_or(TextPreview::TooLarge, |text| {
                        TextPreview::Loaded(Arc::from(text.as_str()))
                    }),
                );
            }
            CoreEvent::User(UserAction::ToggleTextPreview(attachment)) => {
                if !self.expanded.remove(attachment) {
                    self.expanded.insert(*attachment);
                }
            }
            CoreEvent::User(UserAction::CopyTextPreview(attachment)) => {
                if let Some(TextPreview::Loaded(text)) = self.by_attachment.get(attachment) {
                    effects.push(Effect::Clipboard(ClipboardWrite::Text(text.to_string())));
                }
            }
            CoreEvent::User(UserAction::ToggleTextPreviewWrap) => self.wrap = !self.wrap,
            CoreEvent::EffectFailed { id, .. } => {
                if let Some(attachment) = self.requests.remove(id) {
                    self.by_attachment.insert(attachment, TextPreview::Failed);
                }
            }
            _ => {}
        }
    }
}
