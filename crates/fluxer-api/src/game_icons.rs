//! Game icons (game icons spec §6.7): the own client's lookup of the icon the instance stored
//! for a Steam app, `POST /game-icons/steam/lookup` with `{"app_id": n}`.
//!
//! Transport only. The server advertises the route with `features.game_icons` in discovery and
//! `game_icons` in READY's `gateway_features`; the caller sends nothing for a session that did
//! not advertise it (there is no probe). The route answers from the instance's store only and
//! never starts a fetch, so right after the first play of a new game it may answer `null` and
//! have an icon a few seconds later (the caller asks once more, spec §6.7).
//!
//! The app id names the game the user plays, so it is never in a URL (privacy review,
//! 2026-11-28: an edge's access log would pair it with the client's address): it goes in the
//! body, the exchange is not handed to the observer (the fixture recorder), and a transport
//! error loses its URL.

use std::num::NonZeroU32;

use fluxer_proto::models::OwnGameIcon;
use reqwest::Method;
use serde::Serialize;

use crate::client::{ApiClient, Retry};
use crate::error::{ApiError, Result};

/// The lookup's body.
#[derive(Serialize)]
struct Lookup {
    app_id: NonZeroU32,
}

impl ApiClient {
    /// `POST /game-icons/steam/lookup` `{app_id}`: the stored icon of a Steam app,
    /// `{icon: {source, hash} | null}`, read leniently (a garbled `icon` is none). A 404,
    /// which the server answers when game icons are off for this user, is `icon: None` too. A
    /// read that changes nothing, so a 429 is waited out once and sent again; any other
    /// failure is an [`ApiError`] whose text names no app id.
    pub async fn own_game_icon(&self, app_id: NonZeroU32) -> Result<OwnGameIcon> {
        let api = self.unobserved();
        let request = api
            .request(Method::POST, api.api_url("/game-icons/steam/lookup"))
            .json(&Lookup { app_id });
        match api.execute_json(request, Retry::Once).await {
            Err(ApiError::Http { status: 404, .. }) => Ok(OwnGameIcon { icon: None }),
            Err(ApiError::Transport(error)) => Err(ApiError::Transport(error.without_url())),
            other => other,
        }
    }
}
