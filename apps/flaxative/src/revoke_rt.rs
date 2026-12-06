//! Ending the server session of a stored token nothing points to any more (review of #1278,
//! F3; PR #1412, M1 c, S6): `POST /auth/logout` on the token's own instance, then the keyring
//! entry is cleared only if it still holds exactly that token.
//!
//! | The instance answers | Then |
//! | --- | --- |
//! | 2xx | the session is ended: the entry is cleared |
//! | 401 | the token was already invalid: cleared |
//! | 404, 410 | the instance cannot end it (no such route, gone): cleared |
//! | anything else (5xx, 429, a redirect to another origin, which is never followed), or no answer | kept: the next start tries again, at most `FORGET_ATTEMPTS` starts or `FORGET_DAYS` days, then the entry is cleared without a logout |
//!
//! The entry is re-read before it is cleared: a token saved there meanwhile (the same user
//! signing in again) is never cleared for the old one.

use std::sync::Arc;

use flaxative_platform::TokenStore;
use fluxer_api::{ApiClient, ApiError};
use secrecy::ExposeSecret;

use crate::storage_rt::Revocation;

/// What became of a revocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Revoked {
    /// The server answered for good; the entry is cleared if it still held the token.
    Ended,
    /// No answer that settles it: the entry is kept for a later start.
    Kept,
}

/// Sends the logout of `revocation` and clears its entry as the module documentation says.
pub(crate) async fn revoke(tokens: Arc<dyn TokenStore>, revocation: Revocation) -> Revoked {
    let Revocation {
        instance,
        token,
        entry,
        installation_id,
    } = revocation;
    let api = ApiClient::new(instance, installation_id).with_token(token.clone());
    match api.logout().await {
        Ok(())
        | Err(
            ApiError::Unauthorized
            | ApiError::Http {
                status: 404 | 410, ..
            },
        ) => {}
        Err(error) => {
            tracing::warn!(%error, "cannot end a forgotten session; trying again at the next start");
            return Revoked::Kept;
        }
    }
    let cleared = tokio::task::spawn_blocking(move || match tokens.load(&entry)? {
        Some(stored) if stored.expose_secret() == token.expose_secret() => {
            tokens.clear(&entry).map(|()| true)
        }
        _ => Ok(false),
    })
    .await;
    match cleared {
        Ok(Ok(true)) => tracing::info!("a forgotten session is ended and its token cleared"),
        Ok(Ok(false)) => tracing::info!(
            "a forgotten session is ended; its entry holds another token now and is kept"
        ),
        Ok(Err(error)) => {
            tracing::warn!(%error, "cannot clear a forgotten token; trying again at the next start")
        }
        Err(error) => tracing::warn!(%error, "cannot clear a forgotten token"),
    }
    Revoked::Ended
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use flaxative_platform::MemoryTokenStore;
    use secrecy::SecretString;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use url::Url;
    use uuid::Uuid;

    use super::*;

    const ENTRY: &str = "http://127.0.0.1#7";

    /// A server on 127.0.0.1 that answers every request with `status` (and `location`), and
    /// counts the requests it got.
    async fn server(status: &'static str, location: Option<String>) -> (Url, Arc<Mutex<u32>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("address").port();
        let hits = Arc::new(Mutex::new(0));
        let counted = Arc::clone(&hits);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buffer = vec![0_u8; 8192];
                let _ = socket.read(&mut buffer).await;
                *counted.lock().expect("lock") += 1;
                let location = location
                    .as_ref()
                    .map(|to| format!("Location: {to}\r\n"))
                    .unwrap_or_default();
                let answer = format!(
                    "HTTP/1.1 {status}\r\n{location}Content-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = socket.write_all(answer.as_bytes()).await;
            }
        });
        let url = Url::parse(&format!("http://127.0.0.1:{port}/")).expect("url");
        (url, hits)
    }

    fn revocation(instance: Url) -> Revocation {
        Revocation {
            instance,
            token: SecretString::from("flx_forgotten"),
            entry: ENTRY.to_owned(),
            installation_id: Uuid::nil(),
        }
    }

    fn store() -> Arc<MemoryTokenStore> {
        let tokens = Arc::new(MemoryTokenStore::new());
        tokens.insert(ENTRY, SecretString::from("flx_forgotten"));
        tokens
    }

    #[tokio::test]
    async fn a_settled_answer_clears_the_entry() {
        for status in [
            "204 No Content",
            "401 Unauthorized",
            "404 Not Found",
            "410 Gone",
        ] {
            let (url, hits) = server(status, None).await;
            let tokens = store();
            assert_eq!(
                revoke(tokens.clone(), revocation(url)).await,
                Revoked::Ended,
                "{status}"
            );
            assert_eq!(*hits.lock().expect("lock"), 1, "{status}");
            assert!(tokens.load(ENTRY).expect("memory").is_none(), "{status}");
        }
    }

    #[tokio::test]
    async fn no_settled_answer_keeps_the_entry() {
        let (url, _) = server("500 Internal Server Error", None).await;
        let tokens = store();
        assert_eq!(revoke(tokens.clone(), revocation(url)).await, Revoked::Kept);
        assert!(tokens.load(ENTRY).expect("memory").is_some());
        // Nothing listens there.
        let closed = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = closed.local_addr().expect("address").port();
        drop(closed);
        let url = Url::parse(&format!("http://127.0.0.1:{port}/")).expect("url");
        assert_eq!(revoke(tokens.clone(), revocation(url)).await, Revoked::Kept);
        assert!(tokens.load(ENTRY).expect("memory").is_some());
    }

    #[tokio::test]
    async fn a_redirect_to_another_origin_is_not_followed() {
        let (elsewhere, elsewhere_hits) = server("204 No Content", None).await;
        let (url, hits) = server(
            "307 Temporary Redirect",
            Some(format!("{elsewhere}api/v1/auth/logout")),
        )
        .await;
        let tokens = store();
        assert_eq!(revoke(tokens.clone(), revocation(url)).await, Revoked::Kept);
        assert_eq!(*hits.lock().expect("lock"), 1);
        assert_eq!(
            *elsewhere_hits.lock().expect("lock"),
            0,
            "the token went nowhere else"
        );
        assert!(tokens.load(ENTRY).expect("memory").is_some());
    }

    #[tokio::test]
    async fn a_token_saved_meanwhile_is_not_cleared() {
        let (url, _) = server("204 No Content", None).await;
        let tokens = store();
        // The same user signs in again before the answer: another token under the name.
        tokens.insert(ENTRY, SecretString::from("flx_new_login"));
        assert_eq!(
            revoke(tokens.clone(), revocation(url)).await,
            Revoked::Ended
        );
        assert_eq!(
            tokens
                .load(ENTRY)
                .expect("memory")
                .map(|token| token.expose_secret().to_owned())
                .as_deref(),
            Some("flx_new_login")
        );
    }
}
