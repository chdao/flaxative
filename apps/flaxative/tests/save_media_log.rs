//! Saving an attachment logs neither where it went nor the signed URL it came from (#1211):
//! every path of `desktop_rt::save_attachment` (a chosen file, a file that cannot be written,
//! a failed and a refused download, the Downloads fallback, a cancel), with everything
//! logged at every level captured.
//!
//! Its own binary: the log is captured by the process's one subscriber, which no other test
//! can swap or filter while this one runs.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use flaxative::desktop_rt::save_attachment;
use flaxative_ui::files::{Dialogs, PickedFile, SaveTarget};
use fluxer_api::ApiClient;
use futures_util::future::BoxFuture;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// The log, as the fmt layer writes it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("lock").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A save dialog that answers `0` at once.
struct Answer(SaveTarget);

impl Dialogs for Answer {
    fn pick_files(&self, _multiple: bool) -> BoxFuture<'static, Vec<PickedFile>> {
        Box::pin(async { Vec::new() })
    }

    fn save_file(&self, _suggested: String) -> BoxFuture<'static, SaveTarget> {
        let answer = self.0.clone();
        Box::pin(async move { answer })
    }
}

/// An HTTP server on 127.0.0.1 answering every request with `status` and `body`; its URL of
/// a signed attachment.
async fn media_server(status: u16, body: &'static [u8]) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut request = [0_u8; 4096];
            let _ = stream.read(&mut request).await;
            let head = format!(
                "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(body).await;
            let _ = stream.shutdown().await;
        }
    });
    format!("http://{address}/attachments/1/2/cat.png?ex=6a&is=6b&hm=signature")
}

#[tokio::test]
async fn a_save_logs_neither_the_path_nor_the_signed_url() {
    let captured = Captured::default();
    let writer = captured.clone();
    tracing::subscriber::set_global_default(
        tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish(),
    )
    .expect("the only subscriber");

    let dir = tempfile::tempdir().expect("temp dir");
    let downloads = dir.path().join("Downloads");
    let client = ApiClient::new(
        url::Url::parse("http://127.0.0.1/").expect("a URL"),
        uuid::Uuid::nil(),
    );
    let good = media_server(200, b"\x89PNG not really").await;
    let missing = media_server(404, b"gone").await;
    let refused = "http://127.0.0.1:1/attachments/1/2/cat.png?ex=6a&is=6b&hm=signature";
    let chosen = dir.path().join("chosen.png");
    let unwritable: PathBuf = dir.path().join("gone").join("cat.png");
    let mut outcomes = Vec::new();
    for (answer, url) in [
        (SaveTarget::Chosen(chosen.clone()), good.as_str()),
        (SaveTarget::Chosen(unwritable), good.as_str()),
        (SaveTarget::Chosen(chosen), missing.as_str()),
        (SaveTarget::Chosen(dir.path().join("x.png")), refused),
        (SaveTarget::Unavailable, good.as_str()),
        (SaveTarget::Unavailable, refused),
        (SaveTarget::Cancelled, good.as_str()),
    ] {
        outcomes.push(
            save_attachment(&Answer(answer), &client, Some(&downloads), url, "cat.png").await,
        );
    }
    assert_eq!(
        outcomes.iter().filter(|o| o.is_some()).count(),
        6,
        "{outcomes:?}"
    );

    let log = String::from_utf8(captured.0.lock().expect("lock").clone()).expect("utf-8");
    for line in [
        "attachment saved",
        "the attachment could not be saved",
        "the attachment could not be downloaded",
        "no save dialog could be shown",
        "the save dialog was cancelled",
    ] {
        assert!(log.contains(line), "{line:?} was logged:\n{log}");
    }
    let folder = dir.path().to_string_lossy().into_owned();
    // The HTTP stack's own trace names the host and port, not the path or the query.
    for secret in [
        folder.as_str(),
        "chosen.png",
        "hm=",
        "signature",
        "/attachments/",
    ] {
        assert!(!log.contains(secret), "{secret:?} in the log:\n{log}");
    }
}
