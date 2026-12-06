//! Images on the system clipboard: [`ArboardClipboard`] implements
//! `flaxative_ui::files::ClipboardImages` with `arboard`, PNG in and out.
//!
//! Text is not here, but for one read-back: the UI copies and pastes text through iced's own
//! clipboard, and a secret it copied (a recovery key, backup codes) is cleared here after a
//! while if the clipboard still holds it ([`ClipboardImages::clear_text_if`], #1469). Images
//! need `arboard`: on Wayland through the data-control protocol (wl-clipboard-rs; KDE Plasma,
//! wlroots compositors; GNOME does not offer it, and `arboard` then uses X11 through
//! XWayland), on X11 directly, on Windows through `CF_DIBV5`/PNG.
//!
//! One thread owns the clipboard for the life of the client: on X11 an image written to the
//! clipboard is served by the process that wrote it, so the handle must outlive the write.
//! The futures only wait for that thread's answer.

use std::future::Future;
use std::io::Cursor;
use std::pin::Pin;
use std::sync::mpsc;

use flaxative_ui::files::{ClipboardImages, FileError, PngBytes};
use image::{ImageFormat, RgbaImage};
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::oneshot;

/// What the clipboard thread is asked to do.
enum Command {
    Read(oneshot::Sender<Option<PngBytes>>),
    Write(Vec<u8>, oneshot::Sender<Result<(), FileError>>),
    /// Clear the clipboard if its text is this secret.
    ClearIf(SecretString, oneshot::Sender<bool>),
}

/// The system clipboard's images. Cheap to clone; clones share the clipboard thread.
#[derive(Clone, Debug)]
pub struct ArboardClipboard {
    commands: mpsc::Sender<Command>,
}

impl ArboardClipboard {
    /// Starts the thread that owns the clipboard. The clipboard itself is opened at the
    /// first use (and again after a failure), so a session without one costs nothing.
    #[must_use]
    pub fn new() -> Self {
        let (commands, receiver) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("clipboard".to_owned())
            .spawn(move || serve(&receiver));
        if let Err(error) = spawned {
            // Every request then answers "no clipboard".
            tracing::warn!(%error, "cannot start the clipboard thread");
        }
        Self { commands }
    }
}

impl Default for ArboardClipboard {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipboardImages for ArboardClipboard {
    fn read_image(&self) -> Pin<Box<dyn Future<Output = Option<PngBytes>> + Send + 'static>> {
        let (answer, answered) = oneshot::channel();
        let sent = self.commands.send(Command::Read(answer)).is_ok();
        Box::pin(async move {
            if !sent {
                return None;
            }
            answered.await.ok().flatten()
        })
    }

    fn write_image(
        &self,
        png: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(), FileError>> + Send + 'static>> {
        let (answer, answered) = oneshot::channel();
        let sent = self.commands.send(Command::Write(png, answer)).is_ok();
        Box::pin(async move {
            if !sent {
                return Err(FileError::Io("the clipboard is not available".to_owned()));
            }
            answered
                .await
                .unwrap_or_else(|_| Err(FileError::Io("the clipboard is not available".to_owned())))
        })
    }

    fn clear_text_if(
        &self,
        secret: SecretString,
    ) -> Pin<Box<dyn Future<Output = bool> + Send + 'static>> {
        let (answer, answered) = oneshot::channel();
        let sent = self.commands.send(Command::ClearIf(secret, answer)).is_ok();
        Box::pin(async move { sent && answered.await.unwrap_or(false) })
    }
}

/// The clipboard thread: answers commands until every [`ArboardClipboard`] is dropped.
fn serve(commands: &mpsc::Receiver<Command>) {
    let mut clipboard: Option<arboard::Clipboard> = None;
    while let Ok(command) = commands.recv() {
        if clipboard.is_none() {
            match arboard::Clipboard::new() {
                Ok(opened) => clipboard = Some(opened),
                Err(error) => tracing::debug!(%error, "no clipboard"),
            }
        }
        match command {
            Command::Read(answer) => {
                let image = clipboard.as_mut().and_then(read);
                let _ = answer.send(image);
            }
            Command::Write(png, answer) => {
                let result = match clipboard.as_mut() {
                    Some(clipboard) => write(clipboard, &png),
                    None => Err(FileError::Io("the clipboard is not available".to_owned())),
                };
                let _ = answer.send(result);
            }
            Command::ClearIf(secret, answer) => {
                let cleared = clipboard
                    .as_mut()
                    .is_some_and(|clipboard| clear_if(clipboard, &secret));
                let _ = answer.send(cleared);
            }
        }
    }
}

/// Empties the clipboard when its text is `secret`; anything else copied since stays. The
/// text read is compared and dropped, never logged.
fn clear_if(clipboard: &mut arboard::Clipboard, secret: &SecretString) -> bool {
    let holds = clipboard
        .get_text()
        .is_ok_and(|text| holds_secret(&text, secret.expose_secret()));
    if !holds {
        return false;
    }
    match clipboard.clear() {
        Ok(()) => true,
        Err(error) => {
            tracing::debug!(%error, "cannot clear the clipboard");
            false
        }
    }
}

/// Whether the clipboard's `text` is the `secret` copied: the same, but for line endings
/// (a system may hand back CRLF for LF) and a trailing newline.
fn holds_secret(text: &str, secret: &str) -> bool {
    let normal = |text: &str| text.replace("\r\n", "\n").trim_end_matches('\n').to_owned();
    !secret.is_empty() && normal(text) == normal(secret)
}

/// The clipboard's image as PNG, if it holds one.
fn read(clipboard: &mut arboard::Clipboard) -> Option<PngBytes> {
    let data = match clipboard.get_image() {
        Ok(data) => data,
        // `ContentNotAvailable` is the usual case: text, or nothing, was copied.
        Err(error) => {
            tracing::debug!(%error, "no image on the clipboard");
            return None;
        }
    };
    let image = RgbaImage::from_raw(
        u32::try_from(data.width).ok()?,
        u32::try_from(data.height).ok()?,
        data.bytes.into_owned(),
    )?;
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

/// Puts the image `encoded` (PNG or another format `image` decodes) on the clipboard.
fn write(clipboard: &mut arboard::Clipboard, encoded: &[u8]) -> Result<(), FileError> {
    let image = image::load_from_memory(encoded)
        .map_err(|error| FileError::Io(format!("not an image: {error}")))?
        .into_rgba8();
    let (width, height) = image.dimensions();
    let data = arboard::ImageData {
        width: usize::try_from(width).unwrap_or(0),
        height: usize::try_from(height).unwrap_or(0),
        bytes: image.into_raw().into(),
    };
    clipboard
        .set_image(data)
        .map_err(|error| FileError::Io(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::holds_secret;

    #[test]
    fn only_the_secret_itself_is_cleared() {
        assert!(holds_secret("ABCD-EFGH", "ABCD-EFGH"));
        assert!(holds_secret("one\r\ntwo\n", "one\ntwo"));
        assert!(!holds_secret("something else", "ABCD-EFGH"));
        assert!(!holds_secret("ABCD-EFGH and more", "ABCD-EFGH"));
        assert!(!holds_secret("", ""));
    }
}
