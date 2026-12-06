//! One WebSocket to the gateway: URL, TLS, JSON framing and compression. It moves
//! [`Envelope`]s and knows nothing about what they mean.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use fluxer_proto::Envelope;
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode as WsCloseCode;
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};
use url::Url;

use crate::compression::{StreamDecoder, StreamEncoder};
use crate::machine::Compression;
use crate::{Error, Result};

/// Gateway protocol version, the `v` query parameter.
const GATEWAY_VERSION: &str = "1";
/// TCP + TLS + WebSocket handshake must finish within this.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a closing handshake may hold up a reconnect.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

/// What [`Transport::recv`] produced.
pub(crate) enum Received {
    /// A frame.
    Frame(Envelope),
    /// The socket ended, with the server's close code if it sent one.
    Closed(Option<u16>),
    /// The compressed stream could not be decoded; the socket is unusable.
    DecodeFailed,
}

/// The gateway URL with the query this client connects with. Other query parameters of
/// `base` are kept.
pub(crate) fn gateway_url(base: &Url, compression: Compression) -> Url {
    const OWN: [&str; 4] = ["v", "encoding", "compress", "stream"];
    let kept: Vec<(String, String)> = base
        .query_pairs()
        .filter(|(name, _)| !OWN.contains(&name.as_ref()))
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    let mut url = base.clone();
    {
        let mut query = url.query_pairs_mut();
        query.clear();
        query.extend_pairs(kept);
        query.append_pair("v", GATEWAY_VERSION);
        query.append_pair("encoding", "json");
        match compression {
            Compression::ZstdStream => {
                query.append_pair("compress", "zstd-stream");
                query.append_pair("stream", "1");
            }
            Compression::None => {
                query.append_pair("compress", "none");
            }
        }
    }
    url
}

/// TLS client configuration: the platform's root certificates and the `ring` provider, named
/// explicitly so that it does not depend on which rustls features the rest of the build enables.
fn tls_config() -> Result<Arc<rustls::ClientConfig>> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(config.clone());
    }
    let mut roots = rustls::RootCertStore::empty();
    let native = rustls_native_certs::load_native_certs();
    for error in &native.errors {
        tracing::warn!(%error, "could not load a platform root certificate");
    }
    let (added, _ignored) = roots.add_parsable_certificates(native.certs);
    if added == 0 {
        return Err(Error::Tls(
            "no usable root certificates on this system".to_owned(),
        ));
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| Error::Tls(error.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(CONFIG.get_or_init(|| Arc::new(config)).clone())
}

/// An open gateway socket.
pub(crate) struct Transport {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    /// `Some` when the connection was opened with zstd streaming.
    codec: Option<(StreamEncoder, StreamDecoder)>,
}

impl Transport {
    /// Opens a socket to `base` with the gateway query for `compression`.
    pub(crate) async fn open(base: &Url, compression: Compression) -> Result<Self> {
        let url = gateway_url(base, compression);
        let connector = match url.scheme() {
            "wss" => Connector::Rustls(tls_config()?),
            "ws" => Connector::Plain,
            other => return Err(Error::Url(format!("unsupported scheme {other:?}"))),
        };
        let codec = match compression {
            Compression::ZstdStream => Some((
                StreamEncoder::new().map_err(Error::Codec)?,
                StreamDecoder::new().map_err(Error::Codec)?,
            )),
            Compression::None => None,
        };
        let connecting = tokio_tungstenite::connect_async_tls_with_config(
            url.as_str(),
            None,
            true,
            Some(connector),
        );
        let (socket, _response) = tokio::time::timeout(CONNECT_TIMEOUT, connecting)
            .await
            .map_err(|_| Error::Timeout)?
            .map_err(|error| Error::Connect(Box::new(error)))?;
        Ok(Self { socket, codec })
    }

    /// The next frame, or how the socket ended. Cancel-safe: dropping the future loses nothing.
    ///
    /// A message that is not a gateway frame (bad JSON) is logged and skipped: one odd frame
    /// is not a reason to drop the session.
    pub(crate) async fn recv(&mut self) -> Received {
        loop {
            let message = match self.socket.next().await {
                Some(Ok(message)) => message,
                Some(Err(error)) => {
                    tracing::debug!(%error, "gateway socket failed");
                    return Received::Closed(None);
                }
                None => return Received::Closed(None),
            };
            let text = match message {
                Message::Text(text) => text.as_bytes().to_vec(),
                Message::Binary(bytes) => match &mut self.codec {
                    Some((_, decoder)) => match decoder.decompress(&bytes) {
                        Ok(plain) => plain,
                        Err(error) => {
                            tracing::warn!(%error, "gateway stream could not be decompressed");
                            return Received::DecodeFailed;
                        }
                    },
                    None => bytes.to_vec(),
                },
                Message::Close(frame) => {
                    return Received::Closed(frame.map(|frame| u16::from(frame.code)));
                }
                Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => continue,
            };
            if text.is_empty() {
                // A flush that carried no complete message yet.
                continue;
            }
            match serde_json::from_slice::<Envelope>(&text) {
                Ok(frame) => return Received::Frame(frame),
                Err(error) => {
                    // The error names a position and a category, never payload content.
                    tracing::warn!(%error, "skipping a gateway message that is not a frame");
                }
            }
        }
    }

    /// Sends one frame, compressed if the connection is.
    pub(crate) async fn send(&mut self, frame: &Envelope) -> Result<()> {
        let json = serde_json::to_string(frame).map_err(Error::Encode)?;
        let message = match &mut self.codec {
            Some((encoder, _)) => {
                Message::binary(encoder.compress(json.as_bytes()).map_err(Error::Codec)?)
            }
            None => Message::text(json),
        };
        self.socket
            .send(message)
            .await
            .map_err(|error| Error::Connect(Box::new(error)))
    }

    /// Closes the socket with `code`, without waiting long for the server.
    pub(crate) async fn close(mut self, code: u16) {
        let frame = CloseFrame {
            code: WsCloseCode::from(code),
            reason: "".into(),
        };
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, self.socket.close(Some(frame))).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_for_zstd_stream() {
        let base = Url::parse("wss://gateway.example.test/").unwrap();
        assert_eq!(
            gateway_url(&base, Compression::ZstdStream).as_str(),
            "wss://gateway.example.test/?v=1&encoding=json&compress=zstd-stream&stream=1"
        );
    }

    #[test]
    fn query_for_no_compression_replaces_stale_parameters() {
        let base =
            Url::parse("wss://gateway.example.test/gw?v=9&compress=zstd-stream&stream=1&x=y")
                .unwrap();
        assert_eq!(
            gateway_url(&base, Compression::None).as_str(),
            "wss://gateway.example.test/gw?x=y&v=1&encoding=json&compress=none"
        );
    }
}
