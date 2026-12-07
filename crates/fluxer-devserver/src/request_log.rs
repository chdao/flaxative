//! What reached a world, and with which token (multi-instance plan, Task 2; spec §11, §12):
//! every HTTP request and every gateway `IDENTIFY`/`RESUME` (logged as path `/gateway`), with
//! whether its token was this world's, another world's or nobody's. The tokens themselves are
//! never stored here.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fluxer_proto::Snowflake;

/// Which token a request carried, as the world that received it sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthSeen {
    /// No token.
    None,
    /// A live session of this world: the user it signs in.
    Own(Snowflake),
    /// A token handed out by another world of the same [`DevWorlds`](crate::DevWorlds): a
    /// token that went to the wrong instance.
    Foreign,
    /// A token no world handed out, or one whose session has ended.
    Unknown,
}

/// One request a world received.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeenRequest {
    /// The URL path (`/api/v1/users/@me`), or `/gateway` for an `IDENTIFY` or a `RESUME`.
    pub path: String,
    /// The HTTP method (`GET`, `POST`, …), or `WS` for a gateway `IDENTIFY` or `RESUME`.
    pub method: String,
    /// Whether its body is `multipart/form-data` (a message sent with its files).
    pub multipart: bool,
    /// Its token.
    pub auth: AuthSeen,
    /// Its JSON body, for a request to a member cosmetics route (a path naming `cosmetics` or
    /// `nameplate`), a `PATCH /api/v1/guilds/{id}` or a `POST /api/v1/read-states/unread-counts`
    /// (the channels asked for), of at most [`BODY_KEPT`] bytes, so a test can tell which
    /// fields reached the server (personal name banners' acceptance test). `None` otherwise: no body, another route (a password or a code is never kept),
    /// another type, larger, or not JSON.
    pub body: Option<serde_json::Value>,
}

/// The largest JSON body a [`SeenRequest`] keeps.
pub const BODY_KEPT: usize = 64 * 1024;

/// The requests a world received, oldest first ([`DevServer::request_log`](crate::DevServer::request_log)).
#[derive(Clone, Debug, Default)]
pub struct RequestLog {
    entries: Arc<Mutex<Vec<SeenRequest>>>,
}

impl RequestLog {
    /// Every request so far, oldest first.
    #[must_use]
    pub fn entries(&self) -> Vec<SeenRequest> {
        self.lock().clone()
    }

    /// Forgets every request so far.
    pub fn clear(&self) {
        self.lock().clear();
    }

    pub(crate) fn push(&self, method: &str, path: &str, multipart: bool, auth: AuthSeen) {
        self.push_with_body(method, path, multipart, auth, None);
    }

    pub(crate) fn push_with_body(
        &self,
        method: &str,
        path: &str,
        multipart: bool,
        auth: AuthSeen,
        body: Option<serde_json::Value>,
    ) {
        self.lock().push(SeenRequest {
            path: path.to_owned(),
            method: method.to_owned(),
            multipart,
            auth,
            body,
        });
    }

    fn lock(&self) -> MutexGuard<'_, Vec<SeenRequest>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
