// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Ported from the Fluxer desktop client's `linux-audio-capture` native module
// (`fluxer_desktop/native/linux-audio-capture/src/{pipewire_bridge.rs,pipewire/*.rs}`),
// Copyright Fluxer contributors, AGPL-3.0-or-later. Changes: no napi and no polling `read`:
// one PipeWire thread per session pushes 10 ms `i16` frames to the sink; the stream's
// `process` runs on that (non-real-time) thread, not PipeWire's data thread; the
// capture stream is created once the private sink is in the registry.

//! Linux stream audio through PipeWire (spec §9), as the original does it: a hidden private
//! null sink, passive links into it from every `Stream/Output/Audio` node the
//! [`AudioRule`] selects (never the client's own), and a capture stream on that sink,
//! converted to 10 ms frames of 48 kHz stereo `i16`.
//!
//! The routing decisions are in [`routing`] (pure, unit-tested), who "the client" is in
//! [`self_identity`].

pub mod routing;
pub mod self_identity;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use pipewire as pw;
use pw::context::ContextRc;
use pw::main_loop::MainLoopRc;
use pw::properties::{PropertiesBox, properties};
use pw::proxy::ProxyT;
use pw::spa;
use pw::types::ObjectType;

use crate::audio::{
    AudioApp, AudioLost, AudioRule, AudioSink, AudioTarget, CHANNELS, FRAME_SAMPLES, SAMPLE_RATE,
};
use crate::audio::{StreamAudioCapturer, StreamAudioFrame};
use crate::error::CaptureError;

use self::routing::{Graph, LinkKey, PortRecord, PropMap, RoutingRule};
use self::self_identity::{
    SelfIdentity, cached_proc_ppid, clear_ppid_cache, flatpak_app_id, process_tree,
};

/// How long `start`, `list_targets` and `list_applications` wait for the PipeWire thread
/// to come up or answer; a listing thread's loop quits by itself after this long.
pub const READY_TIMEOUT: Duration = Duration::from_secs(2);
/// `node.latency` of the sink and the capture stream (the original's 4096/48000).
const LATENCY: &str = "4096/48000";
/// Description of the private sink (hidden, but shown by `pw-dump`).
const SINK_DESCRIPTION: &str = "Flaxative Stream Audio";
/// Name of the capture stream on the sink's monitor.
const CAPTURE_STREAM_NAME: &str = "flaxative-stream-audio";

static SESSION_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Stream audio through PipeWire graph routing. See the module docs.
pub struct PipeWireAudioCapturer {
    remote: Option<String>,
    rule: AudioRule,
    session: Option<Session>,
    /// What a session that ends by itself calls (#225.4).
    lost: Option<AudioLost>,
}

struct Session {
    /// `node.name` of the session's private sink.
    sink_name: String,
    tx: pw::channel::Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

enum Command {
    SetRule(RoutingRule),
    Stop,
}

impl std::fmt::Debug for PipeWireAudioCapturer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PipeWireAudioCapturer")
            .field("remote", &self.remote)
            .field("running", &self.session.is_some())
            .finish()
    }
}

impl PipeWireAudioCapturer {
    /// The backend on this session's PipeWire daemon; [`CaptureError::Unsupported`] when no
    /// daemon answers (no PipeWire, a container, a PulseAudio-only system).
    pub fn new() -> Result<Self, CaptureError> {
        Self::connect_to(None)
    }

    /// The backend on the PipeWire remote named `remote` (`remote.name`; tests point it at
    /// one that does not exist).
    pub fn with_remote(remote: &str) -> Result<Self, CaptureError> {
        Self::connect_to(Some(remote.to_string()))
    }

    fn connect_to(remote: Option<String>) -> Result<Self, CaptureError> {
        probe(remote.as_deref())?;
        Ok(PipeWireAudioCapturer {
            remote,
            rule: AudioRule::default(),
            session: None,
            lost: None,
        })
    }

    /// The applications playing audio now, minus the client itself (this process's tree).
    /// Empty when PipeWire cannot be asked. [`StreamAudioCapturer::list_targets`] lists
    /// every routable node with its properties.
    pub fn list_applications(&self) -> Vec<AudioApp> {
        match self.snapshot() {
            Ok(graph) => graph.applications(&SelfIdentity::for_process_tree(std::process::id())),
            Err(_) => Vec::new(),
        }
    }

    /// One registry snapshot, taken on a short-lived `fluxer-pipewire-list` thread; at most
    /// [`READY_TIMEOUT`]. The thread ends by itself even when the daemon never answers
    /// (`snapshot_graph`'s loop timer).
    fn snapshot(&self) -> Result<Graph, CaptureError> {
        let remote = self.remote.clone();
        let (tx, rx) = sync_channel(1);
        thread::Builder::new()
            .name("fluxer-pipewire-list".into())
            .spawn(move || {
                let _ = tx.send(snapshot_graph(remote.as_deref()));
            })
            .map_err(|e| CaptureError::Backend(format!("cannot start the PipeWire thread: {e}")))?;
        match rx.recv_timeout(READY_TIMEOUT) {
            Ok(Some(graph)) => Ok(graph),
            Ok(None) => Err(CaptureError::Backend(
                "PipeWire could not be asked for its nodes".into(),
            )),
            Err(_) => Err(CaptureError::Backend(
                "PipeWire did not answer in time".into(),
            )),
        }
    }
}

impl StreamAudioCapturer for PipeWireAudioCapturer {
    fn start(
        &mut self,
        rule: &AudioRule,
        exclude_pid_tree: u32,
        sink: AudioSink,
    ) -> Result<(), CaptureError> {
        if self.session.is_some() {
            return Err(CaptureError::AlreadyStarted);
        }
        self.rule = rule.clone();
        let routing = RoutingRule::from_audio_rule(rule, process_tree)
            .with_ancestry(cached_proc_ppid)
            .with_flatpak_app_ids(flatpak_app_id);
        tracing::info!(
            target_kind = describe_mode(&rule.mode),
            only_speakers = rule.only_speakers,
            only_default_speakers = rule.only_default_speakers,
            ignore_devices = rule.ignore_devices,
            ignore_input_media = rule.ignore_input_media,
            ignore_virtual = rule.ignore_virtual,
            excluded = rule.exclude.len(),
            exclude_pid_tree,
            "stream audio: starting PipeWire capture"
        );
        let identity = SelfIdentity::for_process_tree(exclude_pid_tree);
        let lost = self.lost.clone();
        let (tx, rx) = pw::channel::channel::<Command>();
        let (ready_tx, ready_rx) = sync_channel(1);
        let remote = self.remote.clone();
        let sink_name = format!(
            "{}{}-{}",
            routing::OWN_SINK_PREFIX,
            std::process::id(),
            SESSION_COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let session_sink_name = sink_name.clone();
        let thread = thread::Builder::new()
            .name("fluxer-pipewire-audio".into())
            .spawn(move || {
                run_session(SessionInputs {
                    remote,
                    rule: routing,
                    identity,
                    sink_name: session_sink_name,
                    sink,
                    lost,
                    commands: rx,
                    ready: ready_tx,
                });
            })
            .map_err(|e| CaptureError::Backend(format!("cannot start the PipeWire thread: {e}")))?;
        let mut session = Session {
            sink_name,
            tx,
            thread: Some(thread),
        };
        match ready_rx.recv_timeout(READY_TIMEOUT) {
            Ok(Ok(())) => {
                tracing::info!(sink = %session.sink_name, "stream audio: PipeWire capture started");
                self.session = Some(session);
                Ok(())
            }
            Ok(Err(error)) => {
                session.shut_down();
                tracing::warn!(%error, "stream audio: PipeWire capture could not start");
                Err(error)
            }
            Err(_) => {
                session.shut_down();
                let error = CaptureError::Backend("PipeWire did not answer in time".to_string());
                tracing::warn!(%error, "stream audio: PipeWire capture could not start");
                Err(error)
            }
        }
    }

    fn set_rule(&mut self, rule: &AudioRule) -> Result<(), CaptureError> {
        self.rule = rule.clone();
        if let Some(session) = &self.session {
            let routing = RoutingRule::from_audio_rule(rule, process_tree)
                .with_ancestry(cached_proc_ppid)
                .with_flatpak_app_ids(flatpak_app_id);
            if session.tx.send(Command::SetRule(routing)).is_err() {
                return Err(CaptureError::Backend(
                    "the PipeWire session has ended".to_string(),
                ));
            }
        }
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(mut session) = self.session.take() {
            session.shut_down();
            tracing::info!(sink = %session.sink_name, "stream audio: PipeWire capture stopped");
        }
    }

    /// The routable nodes of a registry snapshot, minus this process's tree and the
    /// session's private sink, projected to [`AUDIO_TARGET_FIELDS`](crate::AUDIO_TARGET_FIELDS)
    /// (`routing::Graph::targets`). At most [`READY_TIMEOUT`].
    fn list_targets(&mut self) -> Result<Vec<AudioTarget>, CaptureError> {
        let graph = self.snapshot()?;
        let identity = SelfIdentity::for_process_tree(std::process::id());
        let own_sink = self.session.as_ref().map(|s| s.sink_name.as_str());
        Ok(graph.targets(&identity, own_sink))
    }

    /// [`PipeWireAudioCapturer::list_applications`], with the snapshot's failure as an
    /// error.
    fn list_applications(&mut self) -> Result<Vec<AudioApp>, CaptureError> {
        let graph = self.snapshot()?;
        Ok(graph.applications(&SelfIdentity::for_process_tree(std::process::id())))
    }

    fn on_lost(&mut self, lost: AudioLost) {
        self.lost = Some(lost);
    }
}

impl Session {
    /// Asks the thread to tear the graph down and waits for it; the sink is dropped with it.
    fn shut_down(&mut self) {
        let _ = self.tx.send(Command::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for PipeWireAudioCapturer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// What a rule takes, for the log: never the applications' names.
fn describe_mode(mode: &crate::audio::AudioMode) -> String {
    match mode {
        crate::audio::AudioMode::System => "entire system".to_owned(),
        crate::audio::AudioMode::Applications(apps) => format!("{} application(s)", apps.len()),
    }
}

/// Whether an `error` event of the core ends the session. Only a broken connection
/// (`EPIPE` on the core) does: the daemon reports a request it could not serve as an error
/// on the core too, for instance `ENOENT` "unknown resource N op:7" when a `destroy` names a
/// link the daemon had already removed with its stream (#751). Such an error says nothing
/// about the session, which goes on.
pub fn core_error_is_fatal(id: u32, res: i32) -> bool {
    id == pw::core::PW_ID_CORE && res == -EPIPE
}

/// `EPIPE` without a `libc` dependency (the same value on every Linux architecture).
const EPIPE: i32 = 32;

fn connect_props(remote: Option<&str>) -> Option<PropertiesBox> {
    remote.map(|name| properties! { *pw::keys::REMOTE_NAME => name })
}

/// Initialises PipeWire for this process; `false` when `libpipewire-0.3` cannot be loaded.
/// [`crate::initialize_pipewire`] says why libwebrtc's stubs must be filled first.
fn init_pipewire() -> bool {
    crate::desktop::initialize_pipewire()
}

/// Whether a daemon answers at all.
fn probe(remote: Option<&str>) -> Result<(), CaptureError> {
    if !init_pipewire() {
        return Err(CaptureError::Unsupported(
            "no PipeWire (libpipewire-0.3.so.0 cannot be loaded)".into(),
        ));
    }
    let unsupported =
        |what: &str| CaptureError::Unsupported(format!("no PipeWire daemon ({what})"));
    let mainloop = MainLoopRc::new(None).map_err(|_| unsupported("main loop"))?;
    let context = ContextRc::new(&mainloop, None).map_err(|_| unsupported("context"))?;
    context
        .connect_rc(connect_props(remote))
        .map(|_| ())
        .map_err(|_| unsupported("cannot connect"))
}

/// Converts what the capture stream delivers (interleaved `f32`, any channel count) into
/// 10 ms stereo `i16` frames. Mono is duplicated to both sides; beyond two channels only
/// the first two are kept.
#[derive(Debug, Default)]
pub struct FrameChunker {
    pending: Vec<i16>,
}

impl FrameChunker {
    pub fn new() -> Self {
        FrameChunker {
            pending: Vec::with_capacity(FRAME_SAMPLES * usize::from(CHANNELS)),
        }
    }

    /// Feeds interleaved samples of `channels` channels; calls `emit` for every complete
    /// 10 ms frame. A trailing partial sample frame (fewer than `channels` values) is dropped.
    pub fn push(
        &mut self,
        samples: &[f32],
        channels: usize,
        mut emit: impl FnMut(StreamAudioFrame),
    ) {
        if channels == 0 {
            return;
        }
        let frame_len = FRAME_SAMPLES * usize::from(CHANNELS);
        for frame in samples.chunks_exact(channels) {
            let left = frame[0];
            let right = if channels >= 2 { frame[1] } else { frame[0] };
            self.pending.push(to_i16(left));
            self.pending.push(to_i16(right));
            if self.pending.len() == frame_len {
                let samples = std::mem::replace(&mut self.pending, Vec::with_capacity(frame_len));
                emit(StreamAudioFrame {
                    samples,
                    channels: CHANNELS,
                });
            }
        }
    }
}

fn to_i16(sample: f32) -> i16 {
    if sample.is_nan() {
        return 0;
    }
    (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16
}

/// Connects, enumerates the registry once and returns what it saw; `None` when PipeWire
/// cannot be reached or does not finish the round trip within [`READY_TIMEOUT`] (a loop
/// timer quits the main loop, so the calling thread always ends: #225.6).
fn snapshot_graph(remote: Option<&str>) -> Option<Graph> {
    if !init_pipewire() {
        return None;
    }
    let mainloop = MainLoopRc::new(None).ok()?;
    let context = ContextRc::new(&mainloop, None).ok()?;
    let core = context.connect_rc(connect_props(remote)).ok()?;
    let registry = core.get_registry_rc().ok()?;
    let graph = Rc::new(RefCell::new(Graph::default()));
    // Clients and playback streams are bound for their full properties, as in a session
    // (`bind_for_info`): the listing shows the same process ids the routing matches.
    let bound: Rc<RefCell<Vec<Bound>>> = Rc::new(RefCell::new(Vec::new()));
    let graph_for_global = graph.clone();
    let bound_for_global = bound.clone();
    let registry_for_global = registry.clone();
    let _registry_listener = registry
        .add_listener_local()
        .global(move |obj| {
            let props = collect_props(obj.props);
            let bind = match obj.type_ {
                ObjectType::Node => {
                    let bind = props.get("media.class").map(String::as_str)
                        == Some(routing::MEDIA_CLASS_PLAYBACK_STREAM);
                    graph_for_global.borrow_mut().nodes.insert(obj.id, props);
                    bind
                }
                ObjectType::Client => {
                    graph_for_global.borrow_mut().clients.insert(obj.id, props);
                    true
                }
                _ => false,
            };
            if bind
                && let Some(b) = bind_with(&registry_for_global, obj, {
                    let graph = Rc::downgrade(&graph_for_global);
                    let id = obj.id;
                    move |info| {
                        if let Some(graph) = graph.upgrade()
                            && let Ok(mut graph) = graph.try_borrow_mut()
                        {
                            graph.merge_info(id, &info);
                        }
                    }
                })
            {
                bound_for_global.borrow_mut().push(b);
            }
        })
        .register();
    // Two round trips: the first ends the globals (and so the binds), the second the
    // `info` events of what was bound.
    let first = core.sync(0).ok()?;
    let second = Rc::new(Cell::new(None));
    let done = Rc::new(std::cell::Cell::new(false));
    let done_for_listener = done.clone();
    let mainloop_for_done = mainloop.downgrade();
    let core_for_done = core.downgrade();
    let second_for_done = second.clone();
    let _core_listener = core
        .add_listener_local()
        .done(move |id, seq| {
            if id != pw::core::PW_ID_CORE {
                return;
            }
            if seq == first {
                match core_for_done.upgrade().and_then(|core| core.sync(0).ok()) {
                    Some(next) => second_for_done.set(Some(next)),
                    None => {
                        done_for_listener.set(true);
                        if let Some(mainloop) = mainloop_for_done.upgrade() {
                            mainloop.quit();
                        }
                    }
                }
            } else if second_for_done.get() == Some(seq) {
                done_for_listener.set(true);
                if let Some(mainloop) = mainloop_for_done.upgrade() {
                    mainloop.quit();
                }
            }
        })
        .register();
    let mainloop_for_timer = mainloop.downgrade();
    let timer = mainloop.loop_().add_timer(move |_| {
        if let Some(mainloop) = mainloop_for_timer.upgrade() {
            mainloop.quit();
        }
    });
    timer
        .update_timer(Some(READY_TIMEOUT), None)
        .into_result()
        .ok()?;
    mainloop.run();
    if !done.get() {
        return None;
    }
    bound.borrow_mut().clear();
    let graph = graph.borrow().clone();
    Some(graph)
}

fn collect_props(dict: Option<&spa::utils::dict::DictRef>) -> PropMap {
    let mut props = PropMap::new();
    if let Some(dict) = dict {
        for (k, v) in dict.iter() {
            props.insert(k.to_string(), v.to_string());
        }
    }
    props
}

struct SessionInputs {
    remote: Option<String>,
    rule: RoutingRule,
    identity: SelfIdentity,
    /// `node.name` of the private sink to create.
    sink_name: String,
    sink: AudioSink,
    lost: Option<AudioLost>,
    commands: pw::channel::Receiver<Command>,
    ready: SyncSender<Result<(), CaptureError>>,
}

/// The session's [`AudioLost`], called at most once: taken by the first loss, emptied by
/// the teardown so a stop reports nothing.
#[derive(Clone, Default)]
struct LostSlot(Rc<RefCell<Option<AudioLost>>>);

impl LostSlot {
    fn new(lost: Option<AudioLost>) -> Self {
        Self(Rc::new(RefCell::new(lost)))
    }

    /// The session ended by itself: says so, once.
    fn lose(&self, error: CaptureError) {
        let lost = self.0.borrow_mut().take();
        if let Some(lost) = lost {
            lost(error);
        }
    }

    /// The session is being stopped: nothing is reported from now on.
    fn disarm(&self) {
        self.0.borrow_mut().take();
    }
}

/// Per-stream state of the capture stream's callbacks.
struct StreamData {
    sink: AudioSink,
    lost: LostSlot,
    chunker: FrameChunker,
    /// The samples of the buffer being converted, kept between buffers so `process`
    /// allocates nothing once it has grown (#225.5).
    samples: Vec<f32>,
    channels: usize,
    format: spa::param::audio::AudioInfoRaw,
    /// The stream reached `Streaming` (logged once at `info`).
    streamed: bool,
    /// A frame arrived (logged once).
    got_frame: bool,
    /// A frame with sound arrived (logged once).
    heard: bool,
}

/// A link this session made, and whether the daemon has removed it.
struct OwnedLink {
    // Declared first, so dropped first: the listener unhooks while the proxy still lives.
    _listener: pw::proxy::ProxyListener,
    removed: Rc<Cell<bool>>,
    /// Dropping it destroys the link unless the daemon removed it already
    /// (`pw_proxy_destroy`).
    _link: pw::link::Link,
}

impl OwnedLink {
    fn new(link: pw::link::Link) -> Self {
        let removed = Rc::new(Cell::new(false));
        let removed_for_listener = removed.clone();
        let listener = link
            .upcast_ref()
            .add_listener_local()
            .removed(move || removed_for_listener.set(true))
            .register();
        OwnedLink {
            _listener: listener,
            removed,
            _link: link,
        }
    }
}

/// A node or client bound for its full properties (its `info` events): the registry's global
/// properties lack what an application rule needs for a PulseAudio client (#1162). The
/// listener is declared first, so it unhooks before the proxy goes.
enum Bound {
    Node {
        _listener: pw::node::NodeListener,
        _proxy: pw::node::Node,
    },
    Client {
        _listener: pw::client::ClientListener,
        _proxy: pw::client::Client,
    },
}

/// How long an application rule may match no playback stream before the session says so
/// (once, at `info`).
const NO_MATCH_REPORT_AFTER: Duration = Duration::from_secs(15);
/// How often the session checks that.
const NO_MATCH_CHECK_EVERY: Duration = Duration::from_secs(5);

/// Everything the PipeWire thread of a session owns.
struct SessionState {
    core: pw::core::CoreRc,
    graph: Graph,
    rule: RoutingRule,
    identity: SelfIdentity,
    sink_name: String,
    sink_proxy: Option<pw::node::Node>,
    sink_id: Option<u32>,
    links: HashMap<LinkKey, OwnedLink>,
    /// Links whose stream or port went: the daemon removes them by itself, and the proxy
    /// is kept until it says so (dropping it earlier would `destroy` a link that is gone).
    dying: Vec<OwnedLink>,
    /// The sink's input ports were logged.
    sink_ports_logged: bool,
    /// Taken by the stream when it is created.
    audio_sink: Option<AudioSink>,
    stream: Option<(pw::stream::StreamRc, pw::stream::StreamListener<StreamData>)>,
    metadata: Vec<(pw::metadata::Metadata, pw::metadata::MetadataListener)>,
    /// Nodes and clients bound for their full properties, by global id.
    bound: HashMap<u32, Bound>,
    /// Since when no playback stream has been linked (`None` while one is).
    unlinked_since: Option<Instant>,
    /// "Matched nothing" was logged for this share.
    no_match_logged: bool,
    /// The first round trip is done: the registry's initial globals are all in `graph`.
    /// Until then a global only records itself, and the links are computed once at the
    /// round trip (#225.2: the initial burst no longer walks every process's ancestry per
    /// global, within `READY_TIMEOUT`).
    synced: bool,
    lost: LostSlot,
}

impl SessionState {
    /// Brings the owned links in line with the rule (`common.rs` `sync_owned_links`) and
    /// creates the capture stream once the sink exists.
    fn recompute(&mut self) {
        if !self.synced {
            return;
        }
        // A process's parent is read once per computation (#225.2).
        clear_ppid_cache();
        if self.sink_id.is_none() {
            self.sink_id = self.graph.node_named(&self.sink_name);
        }
        let Some(sink_id) = self.sink_id else {
            return;
        };
        if !self.sink_ports_logged
            && let Some((left, right)) = routing::pick_node_ports(sink_id, "in", &self.graph.ports)
        {
            self.sink_ports_logged = true;
            tracing::info!(
                sink_node = sink_id,
                left_port = left,
                right_port = right,
                "stream audio: capture sink is in the graph"
            );
        }
        let desired: Vec<LinkKey> = self
            .graph
            .desired_links(&self.rule, sink_id, &self.identity);
        let stale: Vec<LinkKey> = self
            .links
            .keys()
            .filter(|key| !desired.contains(key))
            .copied()
            .collect();
        for key in stale {
            if let Some(link) = self.links.remove(&key) {
                tracing::debug!(?key, "stream audio: link removed");
                self.release(key, link);
            }
        }
        self.dying.retain(|link| !link.removed.get());
        let mut linked_nodes: Vec<(u32, u32, u32)> = Vec::new();
        for key in desired {
            if self.links.contains_key(&key) {
                continue;
            }
            let props = properties! {
                "object.linger" => "false",
                "link.passive" => "true",
                *pw::keys::LINK_OUTPUT_NODE => key.src_node.to_string(),
                *pw::keys::LINK_OUTPUT_PORT => key.src_port.to_string(),
                *pw::keys::LINK_INPUT_NODE => key.sink_node.to_string(),
                *pw::keys::LINK_INPUT_PORT => key.sink_port.to_string(),
            };
            match self
                .core
                .create_object::<pw::link::Link>("link-factory", &props)
            {
                Ok(link) => {
                    self.links.insert(key, OwnedLink::new(link));
                    match linked_nodes
                        .iter_mut()
                        .find(|(node, _, _)| *node == key.src_node)
                    {
                        Some((_, _, second)) => *second = key.src_port,
                        None => linked_nodes.push((key.src_node, key.src_port, key.src_port)),
                    }
                }
                Err(error) => tracing::warn!(
                    ?error,
                    src_node = key.src_node,
                    src_port = key.src_port,
                    "stream audio: link not created"
                ),
            }
        }
        if self.links.is_empty() {
            self.unlinked_since.get_or_insert_with(Instant::now);
        } else {
            self.unlinked_since = None;
        }
        for (node, left, right) in linked_nodes {
            // Ids only: the node's properties (application names, pids) are not logged.
            tracing::info!(
                node,
                ports = ?(left, right),
                sink_node = sink_id,
                links = self.links.len(),
                "stream audio: playback stream linked into the capture sink"
            );
        }
        if self.stream.is_none()
            && let Some(audio_sink) = self.audio_sink.take()
        {
            match build_stream(&self.core, &self.sink_name, audio_sink, self.lost.clone()) {
                Ok(stream) => {
                    tracing::info!(sink = %self.sink_name, "stream audio: capture stream created");
                    self.stream = Some(stream);
                }
                Err(error) => tracing::warn!(?error, "stream audio: capture stream not created"),
            }
        }
    }

    /// Logs once per share, at `info`, that the rule has linked no playback stream for
    /// [`NO_MATCH_REPORT_AFTER`], with counts of what the graph has (never names or pids).
    fn report_if_unmatched(&mut self) {
        let Some(since) = self.unlinked_since else {
            return;
        };
        if self.no_match_logged || since.elapsed() < NO_MATCH_REPORT_AFTER {
            return;
        }
        self.no_match_logged = true;
        let Some(sink_id) = self.sink_id else {
            return;
        };
        clear_ppid_cache();
        let census = self
            .graph
            .playback_census(&self.rule, sink_id, &self.identity);
        tracing::info!(
            seconds = since.elapsed().as_secs(),
            playback_streams = census.streams,
            own = census.own,
            excluded = census.excluded,
            not_selected = census.not_selected,
            selected_without_ports = census.selected_without_ports,
            pulse_streams = census.pulse,
            pulse_streams_without_process_id = census.pulse_without_pid,
            "stream audio: the rule has matched no playback stream yet"
        );
    }

    /// Lets go of the link `key`. Dropping the proxy destroys the link
    /// (`pw_proxy_destroy` sends the `destroy`) unless the daemon has removed it already.
    /// A link whose port or node is gone is being removed by the daemon itself, but its
    /// removal may not have reached us yet: that proxy waits in `dying`. Destroying links
    /// with `Core::destroy_object` and then dropping the proxy, as before, destroyed every
    /// link twice, and a link removed with its stream once more: the daemon answered
    /// "unknown resource N op:7" (`ENOENT` for `core.destroy`), which ended the session
    /// (#751).
    fn release(&mut self, key: LinkKey, link: OwnedLink) {
        let ends_present = [key.src_port, key.sink_port]
            .iter()
            .all(|port| self.graph.ports.contains_key(port))
            && self.graph.nodes.contains_key(&key.src_node)
            && self.graph.nodes.contains_key(&key.sink_node);
        if !ends_present {
            self.let_go(link);
        }
    }

    /// Keeps the proxy of a link the daemon is removing by itself until it has (see
    /// [`SessionState::release`]).
    fn let_go(&mut self, link: OwnedLink) {
        if !link.removed.get() {
            self.dying.push(link);
        }
    }

    /// Removes every owned link, the stream and the sink (`DirectCommand::Shutdown`).
    fn tear_down(&mut self) {
        // Stopped, not lost.
        self.lost.disarm();
        // Each dropped proxy destroys its link once (see `release`); the rest go with the
        // connection.
        self.links.clear();
        self.dying.clear();
        self.stream = None;
        self.audio_sink = None;
        self.sink_proxy = None;
        self.metadata.clear();
        self.bound.clear();
    }
}

fn run_session(inputs: SessionInputs) {
    let SessionInputs {
        remote,
        rule,
        identity,
        sink_name,
        sink,
        lost,
        commands,
        ready,
    } = inputs;
    let lost = LostSlot::new(lost);
    let fail = |ready: &SyncSender<Result<(), CaptureError>>, error: CaptureError| {
        let _ = ready.send(Err(error));
    };
    if !init_pipewire() {
        return fail(
            &ready,
            CaptureError::Unsupported("no PipeWire (libpipewire-0.3.so.0 cannot be loaded)".into()),
        );
    }
    let Ok(mainloop) = MainLoopRc::new(None) else {
        return fail(&ready, CaptureError::Backend("PipeWire main loop".into()));
    };
    let Ok(context) = ContextRc::new(&mainloop, None) else {
        return fail(&ready, CaptureError::Backend("PipeWire context".into()));
    };
    let Ok(core) = context.connect_rc(connect_props(remote.as_deref())) else {
        return fail(
            &ready,
            CaptureError::Unsupported("no PipeWire daemon (cannot connect)".into()),
        );
    };
    let Ok(registry) = core.get_registry_rc() else {
        return fail(&ready, CaptureError::Backend("PipeWire registry".into()));
    };

    let sink_props = properties! {
        "factory.name" => "support.null-audio-sink",
        *pw::keys::NODE_NAME => sink_name.as_str(),
        "node.nick" => sink_name.as_str(),
        *pw::keys::NODE_DESCRIPTION => SINK_DESCRIPTION,
        *pw::keys::MEDIA_CLASS => "Audio/Sink",
        "node.virtual" => "true",
        "node.passive" => "true",
        "node.hidden" => "true",
        "node.dont-move" => "true",
        "node.dont-reconnect" => "true",
        "node.latency" => LATENCY,
        "audio.rate" => SAMPLE_RATE.to_string(),
        "audio.channels" => "2",
        "audio.position" => "[FL,FR]",
        "monitor.channel-volumes" => "true",
    };
    let sink_proxy = match core.create_object::<pw::node::Node>("adapter", &sink_props) {
        Ok(node) => node,
        Err(error) => {
            return fail(
                &ready,
                CaptureError::Backend(format!("cannot create the capture sink: {error}")),
            );
        }
    };

    let sink_proxy_id = sink_proxy.upcast_ref().id();
    let state = Rc::new(RefCell::new(SessionState {
        core: core.clone(),
        graph: Graph::default(),
        rule,
        identity,
        sink_name,
        sink_proxy: Some(sink_proxy),
        sink_id: None,
        links: HashMap::new(),
        dying: Vec::new(),
        sink_ports_logged: false,
        audio_sink: Some(sink),
        stream: None,
        metadata: Vec::new(),
        bound: HashMap::new(),
        unlinked_since: Some(Instant::now()),
        no_match_logged: false,
        synced: false,
        lost: lost.clone(),
    }));

    let registry_for_global = registry.clone();
    let state_for_global = state.clone();
    let state_for_remove = state.clone();
    let _registry_listener = registry
        .add_listener_local()
        .global(move |obj| {
            on_global(&registry_for_global, &state_for_global, obj);
        })
        .global_remove(move |id| {
            let mut st = state_for_remove.borrow_mut();
            // A port going means its node is going or changing its ports: the daemon
            // removes the node's links by itself, the ones on its other ports too.
            let port_node = st.graph.ports.get(&id).map(|port| port.node_id);
            let changed = st.graph.remove(id);
            st.bound.remove(&id);
            let sink_gone =
                st.sink_id == Some(id) || (port_node.is_some() && port_node == st.sink_id);
            if st.sink_id == Some(id) {
                // The sink is gone (the daemon restarted it away): nothing to capture into.
                tracing::warn!(
                    sink_node = id,
                    "stream audio: the capture sink was removed; the share has no sound from now on"
                );
                st.sink_id = None;
                st.lost.lose(CaptureError::Backend(
                    "the capture sink was removed from the PipeWire graph".into(),
                ));
            }
            let gone: Vec<LinkKey> = st
                .links
                .keys()
                .filter(|key| {
                    sink_gone
                        || key.src_node == id
                        || key.sink_node == id
                        || Some(key.src_node) == port_node
                })
                .copied()
                .collect();
            for key in gone {
                if let Some(link) = st.links.remove(&key) {
                    st.let_go(link);
                }
            }
            if changed {
                st.recompute();
            }
        })
        .register();

    // Ready once the daemon has seen the sink and answered a round trip; an error before
    // that fails `start`.
    let ready = Rc::new(RefCell::new(Some(ready)));
    let pending = core.sync(0).ok();
    let ready_for_done = ready.clone();
    let ready_for_error = ready.clone();
    let state_for_done = state.clone();
    let lost_for_error = lost.clone();
    let mainloop_for_done = mainloop.downgrade();
    let mainloop_for_error = mainloop.downgrade();
    let _core_listener = core
        .add_listener_local()
        .done(move |id, seq| {
            if id == pw::core::PW_ID_CORE
                && Some(seq) == pending
                && let Some(ready) = ready_for_done.borrow_mut().take()
            {
                // The initial globals are in: the links are computed once now.
                {
                    let mut st = state_for_done.borrow_mut();
                    st.synced = true;
                    st.recompute();
                }
                // The daemon announces a node it made before it answers the round trip.
                if state_for_done.borrow().sink_id.is_some() {
                    let _ = ready.send(Ok(()));
                } else {
                    let _ = ready.send(Err(CaptureError::Backend(
                        "the capture sink did not appear in the PipeWire graph".into(),
                    )));
                    if let Some(mainloop) = mainloop_for_done.upgrade() {
                        mainloop.quit();
                    }
                }
            }
        })
        .error(move |id, _seq, res, message| {
            let fatal = core_error_is_fatal(id, res);
            let sink_refused = id == sink_proxy_id;
            if !fatal && !sink_refused {
                // A request the daemon could not serve (a link to a port that just went):
                // the session goes on.
                tracing::warn!(id, res, message, "stream audio: PipeWire refused a request");
                return;
            }
            let reason = if sink_refused {
                format!("cannot create the capture sink: {message}")
            } else {
                format!("the PipeWire connection broke: {message}")
            };
            match ready_for_error.borrow_mut().take() {
                Some(ready) => {
                    let _ = ready.send(Err(CaptureError::Backend(reason)));
                }
                None => {
                    tracing::warn!(
                        id,
                        res,
                        %reason,
                        "stream audio: capture ended; the share has no sound from now on"
                    );
                    lost_for_error.lose(CaptureError::Backend(reason));
                }
            }
            if let Some(mainloop) = mainloop_for_error.upgrade() {
                mainloop.quit();
            }
        })
        .register();

    let state_for_timer = state.clone();
    let no_match_timer = mainloop.loop_().add_timer(move |_| {
        state_for_timer.borrow_mut().report_if_unmatched();
    });
    let _ = no_match_timer
        .update_timer(Some(NO_MATCH_CHECK_EVERY), Some(NO_MATCH_CHECK_EVERY))
        .into_result();

    let state_for_cmd = state.clone();
    let mainloop_for_cmd = mainloop.downgrade();
    let _commands = commands.attach(mainloop.loop_(), move |command| match command {
        Command::SetRule(rule) => {
            let mut st = state_for_cmd.borrow_mut();
            st.rule = rule;
            st.recompute();
        }
        Command::Stop => {
            state_for_cmd.borrow_mut().tear_down();
            if let Some(mainloop) = mainloop_for_cmd.upgrade() {
                mainloop.quit();
            }
        }
    });

    mainloop.run();
    state.borrow_mut().tear_down();
    if let Some(ready) = ready.borrow_mut().take() {
        let _ = ready.send(Err(CaptureError::Backend(
            "PipeWire session ended before it was ready".into(),
        )));
    }
}

fn on_global(
    registry: &pw::registry::RegistryRc,
    state: &Rc<RefCell<SessionState>>,
    obj: &pw::registry::GlobalObject<&spa::utils::dict::DictRef>,
) {
    let props = collect_props(obj.props);
    match obj.type_ {
        ObjectType::Client => {
            let bound = bind_for_info(registry, state, obj);
            let mut st = state.borrow_mut();
            st.graph.clients.insert(obj.id, props);
            if let Some(bound) = bound {
                st.bound.insert(obj.id, bound);
            }
            st.recompute();
        }
        ObjectType::Node => {
            let mut st = state.borrow_mut();
            let class = props.get("media.class").cloned().unwrap_or_default();
            let ours = props.get("node.name") == Some(&st.sink_name);
            // Sinks are kept too: the default sink's `object.serial` comes from them.
            if !ours && !routing::is_routable_media_class(&class) {
                return;
            }
            st.graph.nodes.insert(obj.id, props);
            if class == routing::MEDIA_CLASS_PLAYBACK_STREAM {
                tracing::debug!(node = obj.id, "stream audio: playback stream appeared");
                // Bound outside the borrow: binding sends a request, the info comes later.
                drop(st);
                let bound = bind_for_info(registry, state, obj);
                st = state.borrow_mut();
                if let Some(bound) = bound {
                    st.bound.insert(obj.id, bound);
                }
            }
            st.recompute();
        }
        ObjectType::Port => {
            let Some(record) = PortRecord::from_props(&props) else {
                return;
            };
            let mut st = state.borrow_mut();
            st.graph.ports.insert(obj.id, record);
            st.recompute();
        }
        ObjectType::Metadata => {
            if obj.props.and_then(|p| p.get("metadata.name")) != Some("default") {
                return;
            }
            let Ok(metadata) = registry.bind::<pw::metadata::Metadata, _>(obj) else {
                return;
            };
            let state_for_property = state.clone();
            let listener = metadata
                .add_listener_local()
                .property(move |_subject, key, _type, value| {
                    if key == Some("default.audio.sink") {
                        let mut st = state_for_property.borrow_mut();
                        st.graph.default_sink_name = value
                            .map(routing::parse_default_sink_name)
                            .unwrap_or_default();
                        st.recompute();
                    }
                    0
                })
                .register();
            state.borrow_mut().metadata.push((metadata, listener));
        }
        _ => {}
    }
}

/// Binds a client or a playback stream's node so that its full properties reach the session's
/// graph (`Graph::merge_info`) and the routing is redone with them. `None` for other objects
/// or when the daemon refuses.
fn bind_for_info(
    registry: &pw::registry::RegistryRc,
    state: &Rc<RefCell<SessionState>>,
    obj: &pw::registry::GlobalObject<&spa::utils::dict::DictRef>,
) -> Option<Bound> {
    let id = obj.id;
    let state = Rc::downgrade(state);
    bind_with(registry, obj, move |info| {
        let Some(state) = state.upgrade() else { return };
        let Ok(mut st) = state.try_borrow_mut() else {
            return;
        };
        if st.graph.merge_info(id, &info) {
            st.recompute();
        }
    })
}

/// Binds a node or client and calls `on_info` with its full properties at every `info` event.
fn bind_with(
    registry: &pw::registry::RegistryRc,
    obj: &pw::registry::GlobalObject<&spa::utils::dict::DictRef>,
    on_info: impl Fn(PropMap) + 'static,
) -> Option<Bound> {
    match obj.type_ {
        ObjectType::Node => {
            let node = registry.bind::<pw::node::Node, _>(obj).ok()?;
            let listener = node
                .add_listener_local()
                .info(move |info| on_info(collect_props(info.props())))
                .register();
            Some(Bound::Node {
                _listener: listener,
                _proxy: node,
            })
        }
        ObjectType::Client => {
            let client = registry.bind::<pw::client::Client, _>(obj).ok()?;
            let listener = client
                .add_listener_local()
                .info(move |info| on_info(collect_props(info.props())))
                .register();
            Some(Bound::Client {
                _listener: listener,
                _proxy: client,
            })
        }
        _ => None,
    }
}

/// The capture stream on the private sink's monitor (`stream_ops.rs` `build_direct_stream`),
/// without `RT_PROCESS`: `process` runs on the session's own thread, so the sink may
/// allocate a frame.
fn build_stream(
    core: &pw::core::CoreRc,
    sink_name: &str,
    sink: AudioSink,
    lost: LostSlot,
) -> Result<(pw::stream::StreamRc, pw::stream::StreamListener<StreamData>), pw::Error> {
    let stream_name = format!("{sink_name}-capture");
    let props = properties! {
        *pw::keys::NODE_NAME => stream_name.as_str(),
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Music",
        *pw::keys::MEDIA_CLASS => "Stream/Input/Audio",
        *pw::keys::STREAM_CAPTURE_SINK => "true",
        *pw::keys::APP_NAME => self_identity::CLIENT_APPLICATION_NAME,
        "node.latency" => LATENCY,
        "node.passive" => "true",
        "node.virtual" => "true",
        "node.hidden" => "true",
        "node.dont-fallback" => "true",
        "node.dont-move" => "true",
        "node.dont-reconnect" => "true",
        "stream.dont-remix" => "true",
        "audio.rate" => SAMPLE_RATE.to_string(),
        "audio.channels" => "2",
        "audio.position" => "[FL,FR]",
        "target.object" => sink_name,
    };
    let stream = pw::stream::StreamRc::new(core.clone(), CAPTURE_STREAM_NAME, props)?;
    let data = StreamData {
        sink,
        lost,
        chunker: FrameChunker::new(),
        samples: Vec::new(),
        channels: usize::from(CHANNELS),
        format: spa::param::audio::AudioInfoRaw::new(),
        streamed: false,
        got_frame: false,
        heard: false,
    };
    let listener = stream
        .add_local_listener_with_user_data(data)
        .state_changed(|_, data, old, new| match new {
            pw::stream::StreamState::Error(message) => {
                tracing::warn!(%message, "stream audio: capture stream failed");
                data.lost.lose(CaptureError::Backend(format!(
                    "the capture stream failed: {message}"
                )));
            }
            pw::stream::StreamState::Streaming if !data.streamed => {
                data.streamed = true;
                tracing::info!("stream audio: capture stream is streaming");
            }
            new => tracing::debug!(?old, ?new, "stream audio: capture stream state"),
        })
        .param_changed(|_, data, id, param| {
            let Some(param) = param else { return };
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let Ok((media_type, media_subtype)) = spa::param::format_utils::parse_format(param)
            else {
                return;
            };
            if media_type != spa::param::format::MediaType::Audio
                || media_subtype != spa::param::format::MediaSubtype::Raw
            {
                return;
            }
            if data.format.parse(param).is_ok() {
                data.channels = data.format.channels().max(1) as usize;
                if data.format.rate() != SAMPLE_RATE {
                    tracing::warn!(rate = data.format.rate(), "stream audio: unexpected rate");
                }
            }
        })
        .process(|stream, data| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let datas = buffer.datas_mut();
            let Some(first) = datas.first_mut() else {
                return;
            };
            let chunk = first.chunk();
            let offset = chunk.offset() as usize;
            let size = chunk.size() as usize;
            let Some(raw) = first.data() else { return };
            let Some(bytes) = offset
                .checked_add(size)
                .map(|end| end.min(raw.len()))
                .and_then(|end| raw.get(offset..end))
            else {
                return;
            };
            let mut samples = std::mem::take(&mut data.samples);
            samples.clear();
            samples.extend(
                bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_ne_bytes(*b)),
            );
            if !data.got_frame && !samples.is_empty() {
                data.got_frame = true;
                tracing::info!(
                    channels = data.channels,
                    "stream audio: first frame captured"
                );
            }
            if !data.heard && samples.iter().any(|s| *s != 0.0) {
                data.heard = true;
                tracing::info!("stream audio: first non-silent frame captured");
            }
            let StreamData {
                sink,
                chunker,
                channels,
                ..
            } = data;
            chunker.push(&samples, *channels, sink);
            data.samples = samples;
        })
        .register()?;

    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::F32LE);
    info.set_rate(SAMPLE_RATE);
    info.set_channels(u32::from(CHANNELS));
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
    position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
    info.set_position(position);
    let object = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    };
    let bytes = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(object),
    )
    .map_err(|_| pw::Error::CreationFailed)?
    .0
    .into_inner();
    let mut params = [spa::pod::Pod::from_bytes(&bytes).ok_or(pw::Error::CreationFailed)?];
    stream.connect(
        spa::utils::Direction::Input,
        None,
        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
        &mut params,
    )?;
    Ok((stream, listener))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #751: "unknown resource 14 op:7" (`ENOENT` on the core) killed the session.
    #[test]
    fn only_a_broken_connection_ends_the_session() {
        let core = pw::core::PW_ID_CORE;
        assert!(!core_error_is_fatal(core, -2), "ENOENT: a destroyed link");
        assert!(!core_error_is_fatal(core, -22), "EINVAL: a refused request");
        assert!(
            core_error_is_fatal(core, -32),
            "EPIPE: the connection broke"
        );
        assert!(!core_error_is_fatal(14, -32), "an error on another object");
    }

    #[test]
    fn f32_chunks_become_10ms_stereo_i16_frames() {
        let mut chunker = FrameChunker::new();
        let mut frames = Vec::new();
        // 15 ms of stereo in odd-sized pieces → one frame, 5 ms pending.
        let stereo: Vec<f32> = (0..720).flat_map(|n| [n as f32 / 1000.0, -0.5]).collect();
        for piece in stereo.chunks(333 * 2) {
            chunker.push(piece, 2, |f| frames.push(f));
        }
        assert_eq!(frames.len(), 1);
        let frame = &frames[0];
        assert_eq!(frame.channels, 2);
        assert_eq!(frame.samples.len(), FRAME_SAMPLES * 2);
        assert_eq!(frame.samples[0], 0);
        assert_eq!(frame.samples[1], -16384);
        assert_eq!(frame.samples[2 * 100], (0.1f32 * 32767.0).round() as i16);
        // Another 5 ms completes the second frame.
        chunker.push(&stereo[..240 * 2], 2, |f| frames.push(f));
        assert_eq!(frames.len(), 2);

        // Mono is duplicated; 6 channels keep the front pair; clipping and NaN are safe.
        let mut chunker = FrameChunker::new();
        let mut frames = Vec::new();
        chunker.push(&vec![2.0; FRAME_SAMPLES], 1, |f| frames.push(f));
        assert!(frames[0].samples.iter().all(|&s| s == i16::MAX));
        let six: Vec<f32> = (0..FRAME_SAMPLES)
            .flat_map(|_| [-2.0, f32::NAN, 0.3, 0.3, 0.3, 0.3])
            .collect();
        chunker.push(&six, 6, |f| frames.push(f));
        assert_eq!(&frames[1].samples[..2], &[-i16::MAX, 0]);
        // No channels: nothing, no panic.
        chunker.push(&[0.0; 10], 0, |f| frames.push(f));
        assert_eq!(frames.len(), 2);
    }
}
