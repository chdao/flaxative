//! The gateway side, at `/gateway`: the real handshake (HELLO, IDENTIFY, READY), heartbeats,
//! `compress=zstd-stream` when the query asks for it, then the scenario's timeline and the
//! echoes of messages sent over REST. Op 14 also answers `threads: true` with a
//! `THREAD_LIST_SYNC` and `thread_member_lists` with `THREAD_MEMBER_LIST_UPDATE`s; op 28 with
//! `FORUM_UNREADS`. Op 4 (voice state update) is answered by
//! [`Voice::op4`](crate::voice::Voice::op4), its viewer stream keys checked as the gateway
//! checks them; the voice connections of a session leave when it ends.
//!
//! The WebSocket upgrade is done by hand on axum's connection so that the server uses the
//! same `tokio-tungstenite` as the client.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::extract::{RawQuery, Request, State};
use axum::http::header::{CONNECTION, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY, UPGRADE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use fluxer_gateway::compression::{StreamDecoder, StreamEncoder};
use fluxer_proto::gateway::LazyRequest;
use fluxer_proto::gateway::voice::VoiceStateUpdateParams;
use fluxer_proto::{CloseCode, Envelope, GatewayEvent, Opcode};
use futures_util::{SinkExt, StreamExt};
use hyper::upgrade::OnUpgrade;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio::sync::{broadcast, watch};
use tokio::time::Instant;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode as WsCloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role};

use crate::http::error;
use crate::member_list::SessionLists;
use crate::personas::{PersonaId, SessionToken};
use crate::presence::{Op3Limit, PASSIVE_SYNC, SessionKey, SessionPassive};
use crate::scenario::{Broadcast, World};
use crate::voice::{ViewerKeys, Voice};

/// How long a closed socket is drained so the peer sees the close frame, not a reset.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

/// `GET /gateway`: answers the WebSocket handshake and hands the socket to a session task.
pub(crate) async fn upgrade(
    State(world): State<Arc<World>>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
    mut request: Request,
) -> Response {
    let wants_websocket = headers
        .get(UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"));
    let key = headers.get(SEC_WEBSOCKET_KEY);
    let on_upgrade = request.extensions_mut().remove::<OnUpgrade>();
    let (true, Some(key), Some(on_upgrade)) = (wants_websocket, key, on_upgrade) else {
        return error(
            StatusCode::BAD_REQUEST,
            "BAD_REQUEST",
            "The gateway only speaks WebSocket",
        );
    };
    let accept = derive_accept_key(key.as_bytes());
    let compressed = url::form_urlencoded::parse(query.unwrap_or_default().as_bytes())
        .any(|(name, value)| name == "compress" && value == "zstd-stream");

    let mut shutdown = world.shutdown.clone();
    tokio::spawn(async move {
        let upgraded = match on_upgrade.await {
            Ok(upgraded) => upgraded,
            Err(error) => {
                tracing::debug!(%error, "gateway upgrade failed");
                return;
            }
        };
        let socket =
            WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, None).await;
        let peer = match Peer::new(socket, compressed) {
            Ok(mut peer) => {
                peer.tags = world.guild_tags.clone();
                peer
            }
            Err(error) => {
                tracing::warn!(%error, "gateway codec could not be created");
                return;
            }
        };
        let mut current = None;
        let parked = tokio::select! {
            parked = connection(peer, &world, &mut current) => parked,
            // The `DevServer` was dropped (or said so): sessions end with it.
            _ = shutdown.changed() => None,
        };
        match parked {
            // The connection was cut and the session waits for a RESUME.
            Some(live) => world.connections.park(live),
            None => {
                if let Some(id) = current {
                    world.voice.session_closed(id);
                    world.presence.end_session(&SessionKey::Gateway(id));
                }
            }
        }
    });

    (
        StatusCode::SWITCHING_PROTOCOLS,
        [
            (CONNECTION, "upgrade".to_owned()),
            (UPGRADE, "websocket".to_owned()),
            (SEC_WEBSOCKET_ACCEPT, accept),
        ],
    )
        .into_response()
}

/// One client socket, with the compression its query asked for.
struct Peer<S> {
    socket: WebSocketStream<S>,
    codec: Option<(StreamEncoder, StreamDecoder)>,
    /// Community tags (#1530): every dispatch carries the contract's `tag` keys.
    tags: Option<std::sync::Arc<crate::guild_tags::GuildTags>>,
}

/// What the client did.
enum Received {
    Frame(Envelope),
    /// Something that is not a gateway frame.
    Garbage,
    Closed,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Peer<S> {
    fn new(socket: WebSocketStream<S>, compressed: bool) -> std::io::Result<Self> {
        let codec = if compressed {
            Some((StreamEncoder::new()?, StreamDecoder::new()?))
        } else {
            None
        };
        Ok(Self {
            socket,
            codec,
            tags: None,
        })
    }

    /// Cancel-safe: a message is only taken off the socket when it is complete.
    async fn recv(&mut self) -> Received {
        loop {
            let Some(Ok(message)) = self.socket.next().await else {
                return Received::Closed;
            };
            let text = match message {
                Message::Text(text) => text.as_bytes().to_vec(),
                Message::Binary(bytes) => match &mut self.codec {
                    Some((_, decoder)) => match decoder.decompress(&bytes) {
                        Ok(plain) => plain,
                        Err(_) => return Received::Garbage,
                    },
                    None => bytes.to_vec(),
                },
                Message::Close(_) => return Received::Closed,
                Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => continue,
            };
            if text.is_empty() {
                continue;
            }
            return match serde_json::from_slice(&text) {
                Ok(frame) => Received::Frame(frame),
                Err(_) => Received::Garbage,
            };
        }
    }

    /// Sends one frame; `false` when the socket is gone.
    async fn send(&mut self, frame: &Envelope) -> bool {
        let Ok(json) = serde_json::to_string(frame) else {
            return false;
        };
        let message = match &mut self.codec {
            Some((encoder, _)) => match encoder.compress(json.as_bytes()) {
                Ok(compressed) => Message::binary(compressed),
                Err(_) => return false,
            },
            None => Message::text(json),
        };
        self.socket.send(message).await.is_ok()
    }

    async fn dispatch(&mut self, seq: u64, t: &str, d: Value) -> bool {
        let mut d = d;
        if let Some(tags) = &self.tags {
            tags.decorate(&mut d);
        }
        self.send(&Envelope {
            op: Opcode::Dispatch,
            d: Some(d),
            s: Some(seq),
            t: Some(t.to_owned()),
        })
        .await
    }

    /// Closes with a gateway close code and waits briefly for the client to notice.
    async fn close(&mut self, code: CloseCode) {
        let frame = CloseFrame {
            code: WsCloseCode::from(u16::from(code)),
            reason: "".into(),
        };
        if self.socket.send(Message::Close(Some(frame))).await.is_ok() {
            let drain = async { while let Some(Ok(_)) = self.socket.next().await {} };
            let _ = tokio::time::timeout(CLOSE_TIMEOUT, drain).await;
        }
    }
}

/// Gateway sessions that outlive their connection, and the cutting of connections
/// ([`GatewayControl`](crate::GatewayControl)).
///
/// A connection ends its session unless the server cuts it with
/// [`Connections::drop_all`]`(true)`: then the session is kept, as the real server keeps a
/// session whose socket went away (`session_monitor.erl` `hold_session_for_resume`), and a
/// `RESUME` naming it picks it up. The dispatches it missed are replayed before `RESUMED`,
/// except the member list updates, which the real server does not replay either.
#[derive(Debug)]
pub(crate) struct Connections {
    drops: broadcast::Sender<DropOrder>,
    parked: Mutex<HashMap<String, Live>>,
    live: AtomicUsize,
    identifies: AtomicUsize,
    /// `IDENTIFY`s received, answered or still held ([`Connections::hold_ready`]).
    identifies_received: AtomicUsize,
    resumes: AtomicUsize,
    /// While `true`, an `IDENTIFY` waits for its `READY` ([`GatewayControl::hold_ready`]
    /// (crate::GatewayControl::hold_ready)).
    held: watch::Sender<bool>,
}

impl Default for Connections {
    fn default() -> Self {
        Self {
            drops: broadcast::channel(DROP_BACKLOG).0,
            parked: Mutex::new(HashMap::new()),
            live: AtomicUsize::new(0),
            identifies: AtomicUsize::new(0),
            identifies_received: AtomicUsize::new(0),
            resumes: AtomicUsize::new(0),
            held: watch::channel(false).0,
        }
    }
}

impl Connections {
    /// Holds the `READY` of every `IDENTIFY` from now on (`true`) until released (`false`).
    pub(crate) fn hold_ready(&self, held: bool) {
        self.held.send_replace(held);
    }

    /// How many `IDENTIFY`s were received, held ones included.
    pub(crate) fn identifies_received(&self) -> usize {
        self.identifies_received.load(Ordering::SeqCst)
    }

    /// Waits while `READY`s are held.
    async fn ready_released(&self) {
        let mut held = self.held.subscribe();
        let _ = held.wait_for(|held| !*held).await;
    }

    /// Cuts every connection without a close frame, as a network drop does. With
    /// `resumable` the sessions wait for a `RESUME`; without, they end, and so do the
    /// sessions already waiting, so that a `RESUME` is answered with `INVALID_SESSION`.
    pub(crate) fn drop_all(&self, world: &World, resumable: bool) {
        let _ = self.drops.send(DropOrder {
            resumable,
            reach: Reach::All,
        });
        if !resumable {
            let ended: Vec<Live> = self.lock().drain().map(|(_, live)| live).collect();
            Self::end(world, ended);
        }
    }

    /// Ends the sessions of `token` (its logout): their connections are cut and the ones
    /// waiting for a `RESUME` end. Every other session goes on.
    pub(crate) fn drop_token(&self, world: &World, token: &SessionToken) {
        self.drop_only(world, Reach::Token(token.clone()));
    }

    /// Ends the sessions of `persona` (every session of its account ended): their connections
    /// are cut and the ones waiting for a `RESUME` end. The other personas' go on.
    pub(crate) fn drop_persona(&self, world: &World, persona: PersonaId) {
        self.drop_only(world, Reach::Persona(persona));
    }

    fn drop_only(&self, world: &World, reach: Reach) {
        let ended: Vec<Live> = {
            let mut parked = self.lock();
            let ids: Vec<String> = parked
                .iter()
                .filter(|(_, live)| reach.reaches(live))
                .map(|(id, _)| id.clone())
                .collect();
            ids.iter().filter_map(|id| parked.remove(id)).collect()
        };
        let _ = self.drops.send(DropOrder {
            resumable: false,
            reach,
        });
        Self::end(world, ended);
    }

    fn end(world: &World, ended: Vec<Live>) {
        for live in ended {
            world.voice.session_closed(live.id);
            world.presence.end_session(&SessionKey::Gateway(live.id));
        }
    }

    /// Connections with a session (after `READY` or `RESUMED`).
    pub(crate) fn live(&self) -> usize {
        self.live.load(Ordering::SeqCst)
    }

    /// `IDENTIFY`s answered with `READY` so far.
    pub(crate) fn identifies(&self) -> usize {
        self.identifies.load(Ordering::SeqCst)
    }

    /// `RESUME`s answered with `RESUMED` so far.
    pub(crate) fn resumes(&self) -> usize {
        self.resumes.load(Ordering::SeqCst)
    }

    fn park(&self, live: Live) {
        self.lock().insert(live.session_id.clone(), live);
    }

    fn take(&self, session_id: &str) -> Option<Live> {
        self.lock().remove(session_id)
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Live>> {
        self.parked.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Drop orders waiting for a slow connection.
const DROP_BACKLOG: usize = 8;

/// The server cuts connections: all of them, or those of one token or one persona.
#[derive(Clone, Debug)]
struct DropOrder {
    /// The sessions wait for a `RESUME`.
    resumable: bool,
    /// The connections it cuts.
    reach: Reach,
}

/// Which sessions a [`DropOrder`] ends.
#[derive(Clone, Debug)]
enum Reach {
    All,
    Token(SessionToken),
    Persona(PersonaId),
}

impl Reach {
    fn reaches(&self, live: &Live) -> bool {
        match self {
            Reach::All => true,
            Reach::Token(token) => *token == live.token,
            Reach::Persona(persona) => *persona == live.persona,
        }
    }
}

impl DropOrder {
    fn reaches(&self, live: &Live) -> bool {
        self.reach.reaches(live)
    }
}

/// One gateway session: what a resumable drop keeps.
#[derive(Debug)]
pub(crate) struct Live {
    id: u64,
    /// `session_id` of its `READY`.
    session_id: String,
    /// The persona its token signs in, and the token (for its logout).
    persona: PersonaId,
    token: SessionToken,
    seq: u64,
    /// The dispatches for every session; kept while parked, so the missed ones wait in it.
    broadcasts: broadcast::Receiver<Broadcast>,
    passive: SessionPassive,
    lists: SessionLists,
    /// When `READY` was sent: the timeline's clock.
    started: Instant,
    /// The timeline's next event.
    next_event: usize,
}

/// Counts a connection with a session for as long as it lives.
struct LiveGuard<'a>(&'a AtomicUsize);

impl<'a> LiveGuard<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count)
    }
}

impl Drop for LiveGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Plays one connection: the handshake, then its session until the client leaves. Returns
/// the session when the server cut the connection and keeps it for a `RESUME`. `current`
/// is the id of the session once there is one.
async fn connection<S: AsyncRead + AsyncWrite + Unpin>(
    mut peer: Peer<S>,
    world: &Arc<World>,
    current: &mut Option<u64>,
) -> Option<Live> {
    let live = handshake(&mut peer, world).await?;
    *current = Some(live.id);
    session(peer, world, live).await
}

/// HELLO, then `IDENTIFY` (answered with `READY`) or `RESUME` (the missed dispatches and
/// `RESUMED` for a kept session, `INVALID_SESSION` otherwise). `None` when the client left
/// or was closed.
async fn handshake<S: AsyncRead + AsyncWrite + Unpin>(
    peer: &mut Peer<S>,
    world: &Arc<World>,
) -> Option<Live> {
    if !peer
        .send(&Envelope::new(Opcode::Hello, Some(world.hello.clone())))
        .await
    {
        return None;
    }

    // Until IDENTIFY, only heartbeats are answered.
    loop {
        let frame = match peer.recv().await {
            Received::Frame(frame) => frame,
            Received::Garbage => {
                peer.close(CloseCode::DecodeError).await;
                return None;
            }
            Received::Closed => return None,
        };
        let token = frame
            .d
            .as_ref()
            .and_then(|d| d.get("token"))
            .and_then(Value::as_str);
        if matches!(frame.op, Opcode::Identify | Opcode::Resume) {
            world
                .request_log
                .push("WS", "/gateway", false, world.auth_seen(token));
        }
        match frame.op {
            Opcode::Heartbeat => {
                if !peer.send(&Envelope::new(Opcode::HeartbeatAck, None)).await {
                    return None;
                }
            }
            Opcode::Identify => {
                let (Some(persona), Some(token)) = (world.session_of(token), token) else {
                    peer.close(CloseCode::AuthenticationFailed).await;
                    return None;
                };
                let presence = frame.d.as_ref().and_then(|d| d.get("presence"));
                let flags = frame
                    .d
                    .as_ref()
                    .and_then(|d| d.get("flags"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let signed_in = (persona, SessionToken::new(token));
                return identify(peer, world, presence, flags, signed_in).await;
            }
            Opcode::Resume => {
                let Some(persona) = world.session_of(token) else {
                    peer.close(CloseCode::AuthenticationFailed).await;
                    return None;
                };
                // A kept session resumes only with a token of its own persona.
                let kept = frame
                    .d
                    .as_ref()
                    .and_then(|d| d.get("session_id"))
                    .and_then(Value::as_str)
                    .and_then(|session_id| world.connections.take(session_id))
                    .and_then(|live| {
                        if live.persona == persona {
                            Some(live)
                        } else {
                            world.connections.park(live);
                            None
                        }
                    });
                match kept {
                    Some(live) => return resume(peer, world, live).await,
                    None => {
                        // An ended or unknown session: "not resumable", the client
                        // identifies afresh.
                        let invalid = Envelope::new(Opcode::InvalidSession, Some(json!(false)));
                        if !peer.send(&invalid).await {
                            return None;
                        }
                    }
                }
            }
            _ => {
                peer.close(CloseCode::NotAuthenticated).await;
                return None;
            }
        }
    }
}

/// A new session of `persona`, signed in with `token`, starting from the IDENTIFY's
/// `presence` and `flags`: `READY` (the persona's own).
async fn identify<S: AsyncRead + AsyncWrite + Unpin>(
    peer: &mut Peer<S>,
    world: &Arc<World>,
    presence: Option<&Value>,
    flags: u64,
    (persona, token): (PersonaId, SessionToken),
) -> Option<Live> {
    world
        .connections
        .identifies_received
        .fetch_add(1, Ordering::SeqCst);
    world.connections.ready_released().await;
    let id = world.new_session();
    if persona == PersonaId::FIRST {
        world.presence.identify(id, presence);
    } else if let Some(presence) = presence {
        world.persona_presence(persona, presence);
    }
    // Subscribed before READY so that no echo of a send made right after it is lost.
    let broadcasts = world.dispatches.subscribe();
    let mut ready = world.ready_for(persona);
    // Unread counts: only for a session that identified with the flag.
    world.count_unread_in_ready(persona, flags, &mut ready);
    let session_id = format!(
        "{}-{id}",
        ready["session_id"].as_str().unwrap_or("devserver")
    );
    ready["session_id"] = json!(session_id);
    let mut lists = world.members.session();
    lists.catch_up(&world.member_statuses.changed());
    let live = Live {
        id,
        session_id,
        persona,
        token,
        seq: 1,
        broadcasts,
        passive: SessionPassive::default(),
        lists,
        started: Instant::now(),
        next_event: 0,
    };
    // Counted before the READY goes out, so that a client holding its READY finds it
    // counted (#1464); taken back if it could not be sent.
    world.connections.identifies.fetch_add(1, Ordering::SeqCst);
    if !peer.dispatch(live.seq, "READY", ready).await {
        world.connections.identifies.fetch_sub(1, Ordering::SeqCst);
        // The session never started: the caller has no id to close.
        world.voice.session_closed(id);
        world.presence.end_session(&SessionKey::Gateway(id));
        return None;
    }
    Voice::start_timeline(world);
    World::start_chat_timeline(world);
    World::start_passive_clock(world);
    World::start_admin_timeline(world);
    World::start_activity_timeline(world);
    World::start_cosmetics_timeline(world);
    Some(live)
}

/// A kept session picked up again: what it missed, then `RESUMED`.
async fn resume<S: AsyncRead + AsyncWrite + Unpin>(
    peer: &mut Peer<S>,
    world: &Arc<World>,
    mut live: Live,
) -> Option<Live> {
    // The member list updates of the time away are lost; the statuses are not.
    live.lists.catch_up(&world.member_statuses.changed());
    loop {
        match live.broadcasts.try_recv() {
            Ok(broadcast) => {
                if !deliver(peer, world, &mut live, broadcast).await {
                    world.connections.park(live);
                    return None;
                }
            }
            Err(TryRecvError::Lagged(missed)) => {
                tracing::warn!(missed, "a kept gateway session lost dispatches");
            }
            Err(TryRecvError::Empty | TryRecvError::Closed) => break,
        }
    }
    live.seq += 1;
    // Counted before it goes out, as an IDENTIFY's READY is.
    world.connections.resumes.fetch_add(1, Ordering::SeqCst);
    if !peer.dispatch(live.seq, "RESUMED", json!({})).await {
        world.connections.resumes.fetch_sub(1, Ordering::SeqCst);
        world.connections.park(live);
        return None;
    }
    Some(live)
}

/// Sends one dispatch meant for every session (or for this one), unless the session's
/// passive guilds hold it back; `false` when the socket is gone.
async fn deliver<S: AsyncRead + AsyncWrite + Unpin>(
    peer: &mut Peer<S>,
    world: &Arc<World>,
    live: &mut Live,
    broadcast: Broadcast,
) -> bool {
    if broadcast.to.is_some_and(|to| to != live.id) || !world.reaches(live.persona, &broadcast) {
        return true;
    }
    if broadcast.t == PASSIVE_SYNC {
        for update in live.passive.sync(world) {
            live.seq += 1;
            if !peer.dispatch(live.seq, "PASSIVE_UPDATES", update).await {
                return false;
            }
        }
        return true;
    }
    if live.passive.holds_back(world, &broadcast) {
        return true;
    }
    // Another persona's presence (#1512) also changes its row of the member list.
    let row = if broadcast.t == "PRESENCE_UPDATE" {
        match GatewayEvent::from_dispatch(&broadcast.t, broadcast.d.clone()) {
            Ok(GatewayEvent::PresenceUpdate(presence)) => {
                live.lists.presence(&world.members, &presence, &broadcast.d)
            }
            _ => None,
        }
    } else {
        None
    };
    live.seq += 1;
    if !peer.dispatch(live.seq, &broadcast.t, broadcast.d).await {
        return false;
    }
    let Some(update) = row else {
        return true;
    };
    live.seq += 1;
    peer.dispatch(live.seq, "GUILD_MEMBER_LIST_UPDATE", update)
        .await
}

/// Plays one gateway session until the client leaves. Returns it when the server cut the
/// connection with a resumable drop.
async fn session<S: AsyncRead + AsyncWrite + Unpin>(
    mut peer: Peer<S>,
    world: &Arc<World>,
    mut live: Live,
) -> Option<Live> {
    let _counted = LiveGuard::new(&world.connections.live);
    let mut drops = world.connections.drops.subscribe();
    let mut statuses = world.member_statuses.subscribe();
    let mut rows = world.member_rows.subscribe();
    // Per connection, as on the real server; only a server with game activity has it here,
    // so that every older scenario takes op 3s as before.
    let mut op3_limit = Op3Limit::default();

    loop {
        let upcoming = world.timeline.get(live.next_event);
        let due = upcoming.map(|event| live.started + event.after);
        tokio::select! {
            () = async {
                match due {
                    Some(due) => tokio::time::sleep_until(due).await,
                    None => std::future::pending().await,
                }
            } => {
                let Some(event) = upcoming else { continue };
                live.next_event += 1;
                if event.t == "MESSAGE_CREATE" {
                    world.remember(&event.d);
                }
                world.remember_relationship(&event.t, &event.d);
                world.remember_for_unread_counts(&event.t, &event.d);
                live.seq += 1;
                if !peer.dispatch(live.seq, &event.t, event.d.clone()).await {
                    return None;
                }
                // A guild member's presence changes their row of the member list.
                match GatewayEvent::from_dispatch(&event.t, event.d.clone()) {
                    Ok(GatewayEvent::PresenceUpdate(presence)) => {
                        let update = live.lists.presence(&world.members, &presence, &event.d);
                        if let Some(update) = update {
                            live.seq += 1;
                            if !peer.dispatch(live.seq, "GUILD_MEMBER_LIST_UPDATE", update).await {
                                return None;
                            }
                        }
                    }
                    Ok(GatewayEvent::GuildCreate(guild)) => {
                        live.lists.guild_create(&world.members, guild.id);
                    }
                    _ => {}
                }
            }
            // The member list's coalescing window ends: what was merged in it is subscribed.
            () = async {
                match live.lists.window_ends() {
                    Some(ends) => tokio::time::sleep_until(ends).await,
                    None => std::future::pending().await,
                }
            } => {
                for update in live.lists.end_window(&world.members) {
                    live.seq += 1;
                    if !peer.dispatch(live.seq, "GUILD_MEMBER_LIST_UPDATE", update).await {
                        return None;
                    }
                }
            }
            broadcast = live.broadcasts.recv() => match broadcast {
                Ok(broadcast) => {
                    if !deliver(&mut peer, world, &mut live, broadcast).await {
                        return None;
                    }
                }
                Err(RecvError::Lagged(missed)) => {
                    tracing::warn!(missed, "gateway session fell behind; dispatches were dropped");
                }
                Err(RecvError::Closed) => return None,
            },
            // A member's status changed on the server: the subscribed list says so.
            change = statuses.recv() => match change {
                Ok((user, status)) => {
                    if let Some(update) = live.lists.status(&world.members, user, &status) {
                        live.seq += 1;
                        if !peer.dispatch(live.seq, "GUILD_MEMBER_LIST_UPDATE", update).await {
                            return None;
                        }
                    }
                }
                Err(RecvError::Lagged(missed)) => {
                    tracing::warn!(missed, "gateway session fell behind; member list updates were dropped");
                }
                Err(RecvError::Closed) => {}
            },
            // A member's row changed (what they wear): the subscribed list says so.
            change = rows.recv() => match change {
                Ok((guild, user)) => {
                    if let Some(update) = live.lists.member_changed(&world.members, guild, user) {
                        live.seq += 1;
                        if !peer.dispatch(live.seq, "GUILD_MEMBER_LIST_UPDATE", update).await {
                            return None;
                        }
                    }
                }
                Err(RecvError::Lagged(missed)) => {
                    tracing::warn!(missed, "gateway session fell behind; member list updates were dropped");
                }
                Err(RecvError::Closed) => {}
            },
            // The server cuts the connection: no close frame, as when the network drops.
            dropped = drops.recv() => match dropped {
                Ok(order) if order.reaches(&live) => {
                    return order.resumable.then_some(live);
                }
                Ok(_) | Err(RecvError::Lagged(_) | RecvError::Closed) => {}
            },
            received = peer.recv() => match received {
                Received::Frame(frame) => match frame.op {
                    Opcode::Heartbeat => {
                        if !peer.send(&Envelope::new(Opcode::HeartbeatAck, None)).await {
                            return None;
                        }
                    }
                    Opcode::Identify | Opcode::Resume => {
                        peer.close(CloseCode::AlreadyAuthenticated).await;
                        return None;
                    }
                    Opcode::VoiceStateUpdate => {
                        // The viewer keys are read apart: absent, `null` and a list mean
                        // different things, and a wrong one is a gateway error, not a decode
                        // error.
                        let mut d = frame.d.unwrap_or(Value::Null);
                        let keys = ViewerKeys::take(&mut d);
                        let params = serde_json::from_value::<VoiceStateUpdateParams>(d).ok();
                        let Some(params) = params else {
                            peer.close(CloseCode::DecodeError).await;
                            return None;
                        };
                        if let Err(error) = world.voice.op4(live.id, params, keys) {
                            let frame = Envelope::new(Opcode::GatewayError, Some(json!(error)));
                            if !peer.send(&frame).await {
                                return None;
                            }
                        }
                    }
                    Opcode::LazyRequest => {
                        if let Some(d) = &frame.d {
                            live.passive.lazy_request(d);
                        }
                        let request = frame
                            .d
                            .and_then(|d| serde_json::from_value::<LazyRequest>(d).ok());
                        // The real server skips what it cannot read.
                        let Some(request) = request else { continue };
                        world.member_list_requests.record(&request);
                        let answers =
                            live.lists.lazy_request(&world.members, &request, Instant::now());
                        for update in answers {
                            live.seq += 1;
                            if !peer.dispatch(live.seq, "GUILD_MEMBER_LIST_UPDATE", update).await {
                                return None;
                            }
                        }
                        for (t, d) in world.thread_subscriptions(&request) {
                            live.seq += 1;
                            if !peer.dispatch(live.seq, t, d).await {
                                return None;
                            }
                        }
                    }
                    Opcode::RequestForumUnreads => {
                        // Unreadable requests get no answer, as on the real server.
                        let Some(unreads) = frame.d.and_then(|d| world.forum_unreads(&d)) else {
                            continue;
                        };
                        live.seq += 1;
                        if !peer.dispatch(live.seq, "FORUM_UNREADS", unreads).await {
                            return None;
                        }
                    }
                    Opcode::PresenceUpdate => {
                        // Past the rate limit the command is dropped and changes nothing.
                        if world.presence.activities() && !op3_limit.allow(Instant::now()) {
                            world.presence.op3_dropped();
                            continue;
                        }
                        let d = frame.d.unwrap_or(Value::Null);
                        if live.persona == PersonaId::FIRST {
                            world.presence.op3(live.id, d);
                        } else {
                            // Another persona's presence is its own, not the user's (#1512).
                            world.persona_presence(live.persona, &d);
                        }
                    }
                    // The rest needs no answer here.
                    _ => {}
                },
                Received::Garbage => {
                    peer.close(CloseCode::DecodeError).await;
                    return None;
                }
                Received::Closed => return None,
            },
        }
    }
}
