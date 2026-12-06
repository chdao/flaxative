// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Ported from the Fluxer desktop client's `linux-audio-capture` native module
// (`fluxer_desktop/native/linux-audio-capture/src/routing.rs`,
// `src/pipewire/{common.rs,routing.rs}`, and the rule normalisation of
// `fluxer_desktop/src/main/NativeAudio.ts` / `fluxer_app/.../ScreenShareStartFlow.ts`),
// Copyright Fluxer contributors, AGPL-3.0-or-later. Changes: no napi; the rule is built from
// `AudioRule` instead of a JavaScript object; the graph is a plain value so the link
// decisions are unit-testable.

//! Which PipeWire nodes are routed into the capture sink: the routing rule of the original
//! and the pure part of the graph bookkeeping (no PipeWire types here).

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::audio::{AUDIO_TARGET_FIELDS, AppMatch, AudioMode, AudioRule, AudioTarget};

use super::self_identity::SelfIdentity;

/// A PipeWire property dictionary (`node`, `client` or `port` properties).
pub type PropMap = HashMap<String, String>;
/// A pattern: every key must be present with exactly this value.
pub type PropPattern = PropMap;

/// `media.class` of an application's playback stream: the only nodes ever routed.
pub const MEDIA_CLASS_PLAYBACK_STREAM: &str = "Stream/Output/Audio";
/// `media.class` of a recording stream.
pub const MEDIA_CLASS_CAPTURE_STREAM: &str = "Stream/Input/Audio";
/// The original's pattern key matching a stream's `target.object` / `node.target` against
/// newline-separated values (device-targeted sources).
const TARGET_OBJECTS_PATTERN_KEY: &str = "fluxer.target.objects";
/// Pattern keys with this prefix are display data and never matched.
const DISPLAY_PATTERN_PREFIX: &str = "fluxer.display.";
/// `node.name` prefix of the private sinks (and their capture streams) of stream audio
/// sessions: never listed as a target.
pub const OWN_SINK_PREFIX: &str = "flaxative-stream-audio-";
/// [`OWN_SINK_PREFIX`] before the client was renamed (another instance may still run an
/// old build): never listed either.
pub const LEGACY_OWN_SINK_PREFIX: &str = "fluxer-native-stream-audio-";

/// Whether `node_name` is a stream audio sink (or its capture stream) of this client, under
/// its current or its former name.
pub fn is_own_sink(node_name: &str) -> bool {
    node_name.starts_with(OWN_SINK_PREFIX) || node_name.starts_with(LEGACY_OWN_SINK_PREFIX)
}

/// The property PipeWire gives every client of a Flatpak sandbox (and `pipewire-pulse` each
/// of its PulseAudio streams): the app id from the sandbox's `.flatpak-info` (#1270, seen
/// on PipeWire 1.6.11 with a sandboxed `pw-play` and `pacat`).
pub const FLATPAK_APP_ID: &str = "pipewire.access.portal.app_id";

/// `common.rs` `is_routable_media_class`: the nodes the graph routes or lists.
pub fn is_routable_media_class(class: &str) -> bool {
    matches!(
        class,
        MEDIA_CLASS_PLAYBACK_STREAM | MEDIA_CLASS_CAPTURE_STREAM | "Audio/Source" | "Audio/Sink"
    )
}

/// The original's routing rule (`routing.rs` `RoutingRule`, minus the bridge-only
/// `pin_target_for`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoutingRule {
    /// Non-empty: route only nodes matching one of these.
    pub include_when: Vec<PropPattern>,
    /// Never route nodes matching one of these.
    pub never_when: Vec<PropPattern>,
    /// Never route hardware device nodes (nodes with a `device.id`).
    pub skip_hardware_devices: bool,
    /// With no include patterns: route playback streams (to an output device).
    pub only_audio_sinks: bool,
    /// With `only_audio_sinks`: only streams that target the default sink (or none).
    pub only_default_audio_sink: bool,
    /// Route streams of these processes too: the [`AppMatch::Pid`] trees as they were when
    /// the rule was built (matched against [`stream_pids`]).
    pub include_pids: Vec<u32>,
    /// The roots of the [`AppMatch::Pid`] trees: a stream of any descendant of one of them is
    /// routed too, also one of a process started after the rule was built (#1162: a player
    /// that starts its audio process when playback starts).
    pub include_pid_roots: Vec<u32>,
    /// How a process's parent is found for `include_pid_roots`; without it only
    /// `include_pids` count.
    pub ancestry: Ancestry,
}

/// The parent of a process (`/proc/<pid>/stat` in production, a table in tests), for
/// [`RoutingRule::include_pid_roots`]. Compares equal to any other: it is how the rule is
/// evaluated, not part of the rule.
#[derive(Clone, Copy, Default)]
pub struct Ancestry(pub Option<fn(u32) -> Option<u32>>);

impl std::fmt::Debug for Ancestry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "Ancestry(walk)"
        } else {
            "Ancestry(none)"
        })
    }
}

impl PartialEq for Ancestry {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Ancestry {}

/// How deep [`Ancestry`] walks a stream's parent chain looking for a root.
const MAX_ANCESTRY_DEPTH: usize = 64;

impl Ancestry {
    /// Whether `pid` is one of `roots` or descends from one.
    pub fn descends_from_any(&self, pid: u32, roots: &[u32]) -> bool {
        let Some(ppid_of) = self.0 else {
            return false;
        };
        let mut pid = pid;
        for _ in 0..MAX_ANCESTRY_DEPTH {
            if roots.contains(&pid) {
                return true;
            }
            match ppid_of(pid) {
                Some(parent) if parent > 1 && parent != pid => pid = parent,
                _ => return false,
            }
        }
        false
    }
}

/// `client.api` of a stream that a PulseAudio application plays through `pipewire-pulse`.
pub const PULSE_CLIENT_API: &str = "pipewire-pulse";

/// Whether a node is a stream of a PulseAudio client: its `pipewire.sec.pid` is the
/// `pipewire-pulse` daemon's, not the application's (#1162).
pub fn is_pulse_stream(properties: &PropMap) -> bool {
    properties.get("client.api").map(String::as_str) == Some(PULSE_CLIENT_API)
}

/// The process ids a stream may belong to: `application.process.id`, and `pipewire.sec.pid`
/// unless that is the `pipewire-pulse` daemon's.
pub fn stream_pids(properties: &PropMap) -> Vec<u32> {
    let mut keys = vec!["application.process.id"];
    if !is_pulse_stream(properties) {
        keys.push("pipewire.sec.pid");
    }
    let mut pids: Vec<u32> = keys
        .into_iter()
        .filter_map(|key| properties.get(key)?.parse::<u32>().ok())
        .filter(|pid| *pid > 1)
        .collect();
    pids.dedup();
    pids
}

fn pattern(entries: &[(&str, &str)]) -> PropPattern {
    entries
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

/// A pattern given as an [`AppMatch::Props`] or an exclude entry, without its display keys
/// (`toNativeLinuxAudioPatterns` drops them; they never match anyway).
fn routable_pattern(props: &BTreeMap<String, String>) -> PropPattern {
    props
        .iter()
        .filter(|(k, _)| !k.starts_with(DISPLAY_PATTERN_PREFIX))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn push_unique(out: &mut Vec<PropPattern>, pattern: PropPattern) {
    if !pattern.is_empty() && !out.contains(&pattern) {
        out.push(pattern);
    }
}

impl RoutingRule {
    /// The rule the original builds for a screen share's audio (`ScreenShareStartFlow.ts`
    /// `buildLinuxNativeAudioRule`, then `NativeAudio.ts` `normalizeLinuxRoutingRule`).
    /// `pid_tree` expands an [`AppMatch::Pid`] into that process and its descendants (a
    /// browser plays from a child process).
    pub fn from_audio_rule(rule: &AudioRule, pid_tree: impl Fn(u32) -> Vec<u32>) -> Self {
        let mut include = Vec::new();
        let mut exclude = Vec::new();
        let mut out = RoutingRule {
            skip_hardware_devices: rule.ignore_devices,
            ..RoutingRule::default()
        };
        if let AudioMode::Applications(apps) = &rule.mode {
            for app in apps {
                match app {
                    AppMatch::Name(name) => {
                        push_unique(&mut include, pattern(&[("application.name", name)]));
                    }
                    AppMatch::Binary(binary) => push_unique(
                        &mut include,
                        pattern(&[("application.process.binary", binary)]),
                    ),
                    // Matched against [`stream_pids`]: `application.process.id` is the
                    // client's own `getpid()`, an id of its pid namespace;
                    // `pipewire.sec.pid` is the server's, from the socket's peer
                    // credentials, so a native client in a sandbox (a Flatpak game) is
                    // matched by its host id too (Game activity spikes §3.2), but not a
                    // PulseAudio client's, whose peer is the `pipewire-pulse` daemon (#1162).
                    AppMatch::Pid(pid) => {
                        if *pid > 1 && !out.include_pid_roots.contains(pid) {
                            out.include_pid_roots.push(*pid);
                        }
                        for pid in pid_tree(*pid) {
                            if !out.include_pids.contains(&pid) {
                                out.include_pids.push(pid);
                            }
                        }
                    }
                    // Empty once the display keys are gone: selects nothing.
                    AppMatch::Props(props) => push_unique(&mut include, routable_pattern(props)),
                }
            }
        }
        // "Specific" with nothing selected falls back to the system rule, as in the
        // original (`buildLinuxNativeAudioRule`).
        if include.is_empty() && out.include_pids.is_empty() {
            out.only_audio_sinks = rule.only_speakers;
            out.only_default_audio_sink = rule.only_default_speakers;
            // `normalizeLinuxRoutingRule`: no include patterns and not "only speakers" means
            // every playback stream.
            if !rule.only_speakers {
                push_unique(
                    &mut include,
                    pattern(&[("media.class", MEDIA_CLASS_PLAYBACK_STREAM)]),
                );
            }
        }
        for props in &rule.exclude {
            push_unique(&mut exclude, routable_pattern(props));
        }
        if rule.ignore_input_media {
            push_unique(
                &mut exclude,
                pattern(&[("media.class", MEDIA_CLASS_CAPTURE_STREAM)]),
            );
        }
        if rule.ignore_virtual {
            push_unique(&mut exclude, pattern(&[("node.virtual", "true")]));
        }
        out.include_when = include;
        out.never_when = exclude;
        out
    }

    /// The rule, with later descendants of its [`AppMatch::Pid`] roots recognised through
    /// `ppid_of`.
    #[must_use]
    pub fn with_ancestry(mut self, ppid_of: fn(u32) -> Option<u32>) -> Self {
        self.ancestry = Ancestry(Some(ppid_of));
        self
    }

    /// The rule, with the streams of the Flatpak app each [`AppMatch::Pid`] root runs in
    /// (`app_id_of`, [`super::self_identity::flatpak_app_id`] in production) included too
    /// (#1270). A Flatpak app's PulseAudio stream carries only its sandbox's process id
    /// (`application.process.id`) and the `pipewire-pulse` daemon's (`pipewire.sec.pid`),
    /// never the host id the window list gives, so no pid can match it; but PipeWire marks
    /// every client of a sandbox, and the PulseAudio streams themselves, with the app id it
    /// read from the sandbox's `.flatpak-info` (`pipewire.access.portal.app_id`), which the
    /// window's process shows too.
    #[must_use]
    pub fn with_flatpak_app_ids(mut self, app_id_of: impl Fn(u32) -> Option<String>) -> Self {
        let mut include = std::mem::take(&mut self.include_when);
        for root in &self.include_pid_roots {
            if let Some(app_id) = app_id_of(*root) {
                push_unique(&mut include, pattern(&[(FLATPAK_APP_ID, &app_id)]));
            }
        }
        self.include_when = include;
        self
    }

    /// Whether the rule selects streams (patterns or processes) rather than "every stream
    /// to the speakers".
    pub fn has_includes(&self) -> bool {
        !self.include_when.is_empty() || !self.include_pids.is_empty()
    }

    /// Whether a playback stream with these (enriched) properties is selected by the
    /// rule's include part: a pattern, or a process of an [`AppMatch::Pid`] tree.
    fn includes(&self, properties: &PropMap) -> bool {
        if matches_any(properties, &self.include_when) {
            return true;
        }
        if self.include_pids.is_empty() {
            return false;
        }
        stream_pids(properties).into_iter().any(|pid| {
            self.include_pids.contains(&pid)
                || self
                    .ancestry
                    .descends_from_any(pid, &self.include_pid_roots)
        })
    }
}

/// `routing.rs` `matches_pattern`.
pub fn matches_pattern(candidate: &PropMap, expected: &PropPattern) -> bool {
    for (key, value) in expected {
        if key.starts_with(DISPLAY_PATTERN_PREFIX) {
            continue;
        }
        if key == TARGET_OBJECTS_PATTERN_KEY {
            if !matches_target_object(candidate, value) {
                return false;
            }
            continue;
        }
        match candidate.get(key) {
            Some(actual) if actual == value => {}
            _ => return false,
        }
    }
    true
}

fn matches_target_object(candidate: &PropMap, expected_values: &str) -> bool {
    let Some(actual) = candidate
        .get("target.object")
        .or_else(|| candidate.get("node.target"))
    else {
        return false;
    };
    expected_values
        .split('\n')
        .filter(|value| !value.is_empty())
        .any(|expected| actual == expected)
}

/// `routing.rs` `matches_any`.
pub fn matches_any(candidate: &PropMap, patterns: &[PropPattern]) -> bool {
    patterns.iter().any(|p| matches_pattern(candidate, p))
}

/// Where the default sink is, as far as the routing rule cares.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DefaultSink {
    /// `node.name` from the `default.audio.sink` metadata.
    pub name: String,
    /// That node's `object.serial`.
    pub target_id: String,
}

/// `routing.rs` `should_route_node`: whether node `id` (enriched properties) is linked into
/// the capture sink `sink_id`.
pub fn should_route_node(
    id: u32,
    properties: &PropMap,
    rule: &RoutingRule,
    default_sink: &DefaultSink,
    sink_id: u32,
    self_identity: &SelfIdentity,
) -> bool {
    if id == sink_id {
        return false;
    }
    if self_identity.matches(properties) {
        return false;
    }
    if matches_any(properties, &rule.never_when) {
        return false;
    }
    if rule.skip_hardware_devices && properties.contains_key("device.id") {
        return false;
    }
    let Some(class) = properties.get("media.class") else {
        return false;
    };
    if class != MEDIA_CLASS_PLAYBACK_STREAM {
        return false;
    }
    if rule.has_includes() {
        return rule.includes(properties);
    }
    if rule.only_audio_sinks {
        return !rule.only_default_audio_sink || targets_default_sink(properties, default_sink);
    }
    false
}

/// `routing.rs` `targets_default_sink`: a stream with no explicit target follows the default.
pub fn targets_default_sink(properties: &PropMap, default_sink: &DefaultSink) -> bool {
    if default_sink.name.is_empty() && default_sink.target_id.is_empty() {
        return true;
    }
    let Some(target) = properties
        .get("target.object")
        .or_else(|| properties.get("node.target"))
    else {
        return true;
    };
    (!default_sink.name.is_empty() && *target == default_sink.name)
        || (!default_sink.target_id.is_empty() && *target == default_sink.target_id)
}

/// `routing.rs` `parse_default_sink_name`: the `name` of a `{"name": "…"}` metadata value,
/// without a JSON dependency; anything malformed is the empty string.
pub fn parse_default_sink_name(blob: &str) -> String {
    let trimmed = blob.trim();
    if !trimmed.starts_with('{') {
        return String::new();
    }
    let bytes = trimmed.as_bytes();
    let mut i = 1usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'"' {
            return String::new();
        }
        i += 1;
        let key_start = i;
        while i < bytes.len() && bytes[i] != b'"' {
            if bytes[i] == b'\\' {
                i += 2;
            } else {
                i += 1;
            }
        }
        if i >= bytes.len() {
            return String::new();
        }
        let key = &trimmed[key_start..i];
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b':' {
            return String::new();
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            return String::new();
        }
        if bytes[i] != b'"' {
            let mut depth = 0usize;
            while i < bytes.len() {
                match bytes[i] {
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        if depth == 0 {
                            return String::new();
                        }
                        depth -= 1;
                    }
                    b',' if depth == 0 => break,
                    _ => {}
                }
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b',' {
                i += 1;
                continue;
            }
            return String::new();
        }
        i += 1;
        let val_start = i;
        let mut escaped_any = false;
        let mut buf = Vec::new();
        while i < bytes.len() && bytes[i] != b'"' {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                buf.push(bytes[i + 1]);
                escaped_any = true;
                i += 2;
            } else {
                buf.push(bytes[i]);
                i += 1;
            }
        }
        if i >= bytes.len() {
            return String::new();
        }
        if key == "name" {
            if !escaped_any {
                return trimmed[val_start..i].to_string();
            }
            return String::from_utf8_lossy(&buf).into_owned();
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b',' {
            i += 1;
        }
    }
    String::new()
}

/// A port as the registry announces it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PortRecord {
    pub node_id: u32,
    /// `"in"` or `"out"`.
    pub direction: String,
    /// `audio.channel` (`FL`, `FR`, `MONO`, …).
    pub channel: String,
}

impl PortRecord {
    /// A port from its registry properties; `None` without a usable `node.id`.
    pub fn from_props(props: &PropMap) -> Option<Self> {
        let node_id = props.get("node.id").and_then(|s| s.parse::<u32>().ok())?;
        if node_id == 0 {
            return None;
        }
        Some(PortRecord {
            node_id,
            direction: props
                .get("port.direction")
                .map(String::as_str)
                .unwrap_or("")
                .to_ascii_lowercase(),
            channel: props.get("audio.channel").cloned().unwrap_or_default(),
        })
    }
}

/// `common.rs` `pick_node_ports`: the (left, right) ports of a node in one direction; a mono
/// node feeds both.
pub fn pick_node_ports(
    node_id: u32,
    direction: &str,
    ports: &HashMap<u32, PortRecord>,
) -> Option<(u32, u32)> {
    let mut fl = None;
    let mut fr = None;
    let mut mono = None;
    let mut candidates = Vec::new();
    for (port_id, rec) in ports {
        if rec.node_id != node_id || rec.direction != direction {
            continue;
        }
        candidates.push(*port_id);
        match rec.channel.to_ascii_uppercase().as_str() {
            "FL" => fl = Some(*port_id),
            "FR" => fr = Some(*port_id),
            "" | "MONO" => mono = Some(*port_id),
            _ => {}
        }
    }
    if let (Some(l), Some(r)) = (fl, fr) {
        return Some((l, r));
    }
    candidates.sort_unstable();
    if candidates.len() >= 2 {
        return Some((candidates[0], candidates[1]));
    }
    mono.map(|m| (m, m))
}

/// One passive link from a source node's output port to the capture sink's input port.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LinkKey {
    pub src_node: u32,
    pub src_port: u32,
    pub sink_node: u32,
    pub sink_port: u32,
}

/// What the playback streams of the graph are to a rule, for the "matched nothing" log line
/// (#1162): counts only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlaybackCensus {
    /// `Stream/Output/Audio` nodes.
    pub streams: usize,
    /// Of those, the client's own.
    pub own: usize,
    /// Excluded by the rule's exclude patterns (or as hardware or virtual nodes).
    pub excluded: usize,
    /// Neither own nor excluded, and not selected by the rule.
    pub not_selected: usize,
    /// Selected, but without two output ports yet.
    pub selected_without_ports: usize,
    /// PulseAudio clients' streams (through `pipewire-pulse`).
    pub pulse: usize,
    /// Of those, the ones whose process id is not known (their full properties never came).
    pub pulse_without_pid: usize,
}

/// What the registry has announced so far: the inputs of every routing decision.
#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub nodes: HashMap<u32, PropMap>,
    pub clients: HashMap<u32, PropMap>,
    pub ports: HashMap<u32, PortRecord>,
    pub default_sink_name: String,
}

impl Graph {
    /// Removes global `id` (node, client or port). Whether anything changed.
    pub fn remove(&mut self, id: u32) -> bool {
        let a = self.nodes.remove(&id).is_some();
        let b = self.clients.remove(&id).is_some();
        let c = self.ports.remove(&id).is_some();
        a || b || c
    }

    /// `common.rs` `enriched_node_props`: a node's properties plus its client's
    /// `application.*` / `pipewire.sec.*` and its Flatpak app id ([`FLATPAK_APP_ID`], #1270)
    /// (the node's own win), and
    /// `application.process.id` from `pipewire.sec.pid` when missing.
    pub fn enriched(&self, props: &PropMap) -> PropMap {
        let mut enriched: PropMap = props
            .get("client.id")
            .and_then(|id| id.parse::<u32>().ok())
            .and_then(|id| self.clients.get(&id))
            .map(|client| {
                client
                    .iter()
                    .filter(|(k, _)| {
                        k.starts_with("application.")
                            || k.starts_with("pipewire.sec.")
                            || *k == FLATPAK_APP_ID
                    })
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            })
            .unwrap_or_default();
        for (k, v) in props {
            enriched.insert(k.clone(), v.clone());
        }
        // Not for a PulseAudio client's stream: its `pipewire.sec.pid` is the
        // `pipewire-pulse` daemon's (#1162); its `application.process.id` comes with the
        // node's and the client's full properties (`merge_info`).
        if !enriched.contains_key("application.process.id")
            && !is_pulse_stream(&enriched)
            && let Some(pid) = enriched.get("pipewire.sec.pid").cloned()
        {
            enriched.insert("application.process.id".to_string(), pid);
        }
        enriched
    }

    /// Merges the full properties of a bound node or client (its `info` event) over what the
    /// registry announced. The registry's global properties are a subset: a
    /// PulseAudio client's stream has no `application.process.id` there, and its client's
    /// `pipewire.sec.pid` is the `pipewire-pulse` daemon's (#1162). Whether anything changed;
    /// nothing for an id the graph does not have (it went meanwhile).
    pub fn merge_info(&mut self, id: u32, info: &PropMap) -> bool {
        let Some(props) = self
            .nodes
            .get_mut(&id)
            .or_else(|| self.clients.get_mut(&id))
        else {
            return false;
        };
        let mut changed = false;
        for (k, v) in info {
            if props.get(k) != Some(v) {
                props.insert(k.clone(), v.clone());
                changed = true;
            }
        }
        changed
    }

    /// Every node with enriched properties.
    pub fn enriched_nodes(&self) -> HashMap<u32, PropMap> {
        self.nodes
            .iter()
            .map(|(id, props)| (*id, self.enriched(props)))
            .collect()
    }

    /// The default sink's name and `object.serial` (`routing.rs` `default_sink_target_id`).
    pub fn default_sink(&self) -> DefaultSink {
        let target_id = if self.default_sink_name.is_empty() {
            String::new()
        } else {
            self.nodes
                .values()
                .find(|p| p.get("node.name") == Some(&self.default_sink_name))
                .and_then(|p| p.get("object.serial").cloned())
                .unwrap_or_default()
        };
        DefaultSink {
            name: self.default_sink_name.clone(),
            target_id,
        }
    }

    /// The node id of the node named `name`.
    pub fn node_named(&self, name: &str) -> Option<u32> {
        self.nodes
            .iter()
            .find(|(_, p)| p.get("node.name").is_some_and(|n| n == name))
            .map(|(id, _)| *id)
    }

    /// The links that should exist from matching nodes into the sink `sink_id`
    /// (`routing.rs` `build_direct_desired_links`), sorted. Empty until the sink and its
    /// two input ports are known.
    pub fn desired_links(
        &self,
        rule: &RoutingRule,
        sink_id: u32,
        identity: &SelfIdentity,
    ) -> Vec<LinkKey> {
        let Some((sink_fl, sink_fr)) = pick_node_ports(sink_id, "in", &self.ports) else {
            return Vec::new();
        };
        let default_sink = self.default_sink();
        let mut links = Vec::new();
        for (node_id, props) in self.enriched_nodes() {
            if !should_route_node(node_id, &props, rule, &default_sink, sink_id, identity) {
                continue;
            }
            let Some((src_l, src_r)) = pick_node_ports(node_id, "out", &self.ports) else {
                continue;
            };
            links.push(LinkKey {
                src_node: node_id,
                src_port: src_l,
                sink_node: sink_id,
                sink_port: sink_fl,
            });
            links.push(LinkKey {
                src_node: node_id,
                src_port: src_r,
                sink_node: sink_id,
                sink_port: sink_fr,
            });
        }
        links.sort_unstable();
        links
    }

    /// Counts the playback streams by what `rule` makes of them (see [`PlaybackCensus`]).
    pub fn playback_census(
        &self,
        rule: &RoutingRule,
        sink_id: u32,
        identity: &SelfIdentity,
    ) -> PlaybackCensus {
        let default_sink = self.default_sink();
        let mut census = PlaybackCensus::default();
        for (node_id, props) in self.enriched_nodes() {
            if props.get("media.class").map(String::as_str) != Some(MEDIA_CLASS_PLAYBACK_STREAM) {
                continue;
            }
            census.streams += 1;
            if is_pulse_stream(&props) {
                census.pulse += 1;
                if !props.contains_key("application.process.id") {
                    census.pulse_without_pid += 1;
                }
            }
            if identity.matches(&props) {
                census.own += 1;
            } else if matches_any(&props, &rule.never_when)
                || (rule.skip_hardware_devices && props.contains_key("device.id"))
            {
                census.excluded += 1;
            } else if !should_route_node(node_id, &props, rule, &default_sink, sink_id, identity) {
                census.not_selected += 1;
            } else if pick_node_ports(node_id, "out", &self.ports).is_none() {
                census.selected_without_ports += 1;
            }
        }
        census
    }

    /// The audio targets a person can pick for "Audio sources" (`virtmic:list`,
    /// `LinuxAudioCapture.ts` `listVirtmicTargets`): every routable node (enriched with its
    /// client's properties), minus the client itself (`identity`), the session's private
    /// sink `own_sink` and any node named [`OWN_SINK_PREFIX`]`…` (or the legacy prefix), projected to
    /// [`AUDIO_TARGET_FIELDS`] and sorted by `object.serial` (numerically; nodes without one
    /// last), then `node.name`.
    pub fn targets(&self, identity: &SelfIdentity, own_sink: Option<&str>) -> Vec<AudioTarget> {
        let mut targets: Vec<AudioTarget> = self
            .enriched_nodes()
            .into_values()
            .filter(|props| {
                props
                    .get("media.class")
                    .is_some_and(|class| is_routable_media_class(class))
            })
            .filter(|props| {
                props
                    .get("node.name")
                    .is_none_or(|name| !is_own_sink(name) && Some(name.as_str()) != own_sink)
            })
            .filter(|props| !identity.matches(props))
            .map(|mut props| AudioTarget {
                props: AUDIO_TARGET_FIELDS
                    .iter()
                    .filter_map(|key| props.remove_entry(*key))
                    .collect(),
            })
            .collect();
        targets.sort_by_cached_key(|target| {
            let serial = target.props.get("object.serial");
            (
                serial
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(u64::MAX),
                serial.cloned().unwrap_or_default(),
                target.props.get("node.name").cloned().unwrap_or_default(),
            )
        });
        targets
    }

    /// The playback streams a person can pick for "Audio sources": every
    /// `Stream/Output/Audio` node with an `application.name`, minus the client itself, one
    /// entry per (name, pid), sorted by name.
    pub fn applications(&self, identity: &SelfIdentity) -> Vec<crate::audio::AudioApp> {
        let mut seen = HashSet::new();
        let mut apps = Vec::new();
        for props in self.enriched_nodes().values() {
            if props.get("media.class").map(String::as_str) != Some(MEDIA_CLASS_PLAYBACK_STREAM) {
                continue;
            }
            if identity.matches(props) {
                continue;
            }
            let Some(name) = props.get("application.name").filter(|n| !n.is_empty()) else {
                continue;
            };
            let pid = props
                .get("application.process.id")
                .and_then(|p| p.parse::<u32>().ok());
            if !seen.insert((name.clone(), pid)) {
                continue;
            }
            apps.push(crate::audio::AudioApp {
                name: name.clone(),
                pid,
                binary: props
                    .get("application.process.binary")
                    .filter(|b| !b.is_empty())
                    .cloned(),
            });
        }
        apps.sort_by(|a, b| a.name.cmp(&b.name).then(a.pid.cmp(&b.pid)));
        apps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(entries: &[(&str, &str)]) -> PropMap {
        pattern(entries)
    }

    fn playback(app: &str, pid: &str) -> PropMap {
        props(&[
            ("media.class", MEDIA_CLASS_PLAYBACK_STREAM),
            ("application.name", app),
            ("application.process.id", pid),
            ("application.process.binary", app),
        ])
    }

    fn no_self() -> SelfIdentity {
        SelfIdentity::default()
    }

    fn default_sink() -> DefaultSink {
        DefaultSink {
            name: "alsa_output.speakers".into(),
            target_id: "42".into(),
        }
    }

    /// The routing table of the original (`routing.rs` `should_route_node` with the rule
    /// `ScreenShareStartFlow.ts` / `NativeAudio.ts` build from the settings).
    #[test]
    fn rule_matches_like_the_fork() {
        let system = RoutingRule::from_audio_rule(&AudioRule::default(), |p| vec![p]);
        // Defaults: only speakers, only the default speakers, devices and input ignored.
        assert!(system.include_when.is_empty());
        assert!(system.only_audio_sinks && system.only_default_audio_sink);
        assert!(system.skip_hardware_devices);
        let sink = default_sink();
        let route =
            |p: &PropMap, rule: &RoutingRule| should_route_node(7, p, rule, &sink, 99, &no_self());

        // (node properties, routed by the default system rule)
        let table: Vec<(PropMap, bool)> = vec![
            // A playback stream following the default sink.
            (playback("Firefox", "100"), true),
            // Explicitly targeting the default sink, by name or by serial.
            (
                {
                    let mut p = playback("mpv", "101");
                    p.insert("target.object".into(), "alsa_output.speakers".into());
                    p
                },
                true,
            ),
            (
                {
                    let mut p = playback("mpv", "101");
                    p.insert("node.target".into(), "42".into());
                    p
                },
                true,
            ),
            // Targeting another sink: not with "only default speakers".
            (
                {
                    let mut p = playback("mpv", "101");
                    p.insert("target.object".into(), "alsa_output.headset".into());
                    p
                },
                false,
            ),
            // Not a playback stream.
            (props(&[("media.class", "Audio/Sink")]), false),
            (props(&[("media.class", "Audio/Source")]), false),
            (props(&[("application.name", "no class")]), false),
        ];
        for (node, expected) in &table {
            assert_eq!(route(node, &system), *expected, "{node:?}");
        }

        // The capture sink itself is never routed.
        assert!(!should_route_node(
            99,
            &playback("x", "1"),
            &system,
            &sink,
            99,
            &no_self()
        ));

        // "Only default speakers" off: other sinks too.
        let any_sink = RoutingRule::from_audio_rule(
            &AudioRule {
                only_default_speakers: false,
                ..AudioRule::default()
            },
            |p| vec![p],
        );
        assert!(route(&table[3].0, &any_sink));

        // "Only speakers" off: every playback stream through an include pattern.
        let everything = RoutingRule::from_audio_rule(
            &AudioRule {
                only_speakers: false,
                ..AudioRule::default()
            },
            |p| vec![p],
        );
        assert_eq!(
            everything.include_when,
            vec![props(&[("media.class", MEDIA_CLASS_PLAYBACK_STREAM)])]
        );
        assert!(route(&table[3].0, &everything));
        assert!(!route(&table[4].0, &everything));

        // Both off with no include: the original routes nothing.
        let nothing = RoutingRule {
            only_audio_sinks: false,
            ..system.clone()
        };
        assert!(!route(&playback("Firefox", "100"), &nothing));

        // Applications: name, binary or PID tree; nothing else.
        let apps = RoutingRule::from_audio_rule(
            &AudioRule {
                mode: AudioMode::Applications(vec![
                    AppMatch::Name("Firefox".into()),
                    AppMatch::Binary("mpv".into()),
                    AppMatch::Pid(500),
                ]),
                ..AudioRule::default()
            },
            |p| vec![p, p + 1],
        );
        assert!(route(&playback("Firefox", "100"), &apps));
        assert!(route(&playback("mpv", "101"), &apps));
        assert!(route(&playback("game", "500"), &apps));
        assert!(route(&playback("game-child", "501"), &apps));
        assert!(!route(&playback("Spotify", "102"), &apps));
        // A sandboxed native client: its own id is the sandbox's, the server's is the host's.
        let mut sandboxed = playback("flatpak-game", "2");
        sandboxed.insert("pipewire.sec.pid".into(), "501".into());
        assert!(route(&sandboxed, &apps));
        let mut other_sandboxed = playback("flatpak-other", "2");
        other_sandboxed.insert("pipewire.sec.pid".into(), "777".into());
        assert!(!route(&other_sandboxed, &apps));
        // An application's stream to another sink still counts: no default-sink filter.
        let mut elsewhere = playback("Firefox", "100");
        elsewhere.insert("target.object".into(), "alsa_output.headset".into());
        assert!(route(&elsewhere, &apps));

        // Applications with nothing selected falls back to the system rule.
        let empty = RoutingRule::from_audio_rule(
            &AudioRule {
                mode: AudioMode::Applications(Vec::new()),
                ..AudioRule::default()
            },
            |p| vec![p],
        );
        assert_eq!(empty, system);

        // "Ignore virtual": virtual nodes excluded.
        let no_virtual = RoutingRule::from_audio_rule(
            &AudioRule {
                ignore_virtual: true,
                ..AudioRule::default()
            },
            |p| vec![p],
        );
        let mut virt = playback("loopback", "103");
        virt.insert("node.virtual".into(), "true".into());
        assert!(route(&virt, &system));
        assert!(!route(&virt, &no_virtual));

        // Pattern details of `matches_pattern`.
        let mut targeted = playback("x", "1");
        targeted.insert("target.object".into(), "b".into());
        assert!(matches_pattern(
            &targeted,
            &props(&[
                ("fluxer.target.objects", "a\nb"),
                ("fluxer.display.name", "ignored")
            ])
        ));
        assert!(!matches_pattern(
            &playback("x", "1"),
            &props(&[("fluxer.target.objects", "a\nb")])
        ));
    }

    #[test]
    fn input_media_and_devices_ignored_by_default() {
        let rule = RoutingRule::from_audio_rule(&AudioRule::default(), |p| vec![p]);
        assert!(
            rule.never_when
                .contains(&props(&[("media.class", MEDIA_CLASS_CAPTURE_STREAM)]))
        );
        let sink = default_sink();
        // A device node playing (e.g. a loopback with a device.id) is skipped.
        let mut device = playback("loopback", "104");
        device.insert("device.id".into(), "12".into());
        assert!(!should_route_node(7, &device, &rule, &sink, 99, &no_self()));
        let keep_devices = RoutingRule::from_audio_rule(
            &AudioRule {
                ignore_devices: false,
                ..AudioRule::default()
            },
            |p| vec![p],
        );
        assert!(should_route_node(
            7,
            &device,
            &keep_devices,
            &sink,
            99,
            &no_self()
        ));
        // Recording streams are never routed, even when an include pattern matches them.
        let recording = props(&[
            ("media.class", MEDIA_CLASS_CAPTURE_STREAM),
            ("application.name", "OBS"),
        ]);
        let obs = RoutingRule::from_audio_rule(
            &AudioRule {
                mode: AudioMode::Applications(vec![AppMatch::Name("OBS".into())]),
                ignore_input_media: false,
                ..AudioRule::default()
            },
            |p| vec![p],
        );
        assert!(!should_route_node(
            7,
            &recording,
            &obs,
            &sink,
            99,
            &no_self()
        ));
        assert!(!should_route_node(
            7,
            &recording,
            &rule,
            &sink,
            99,
            &no_self()
        ));
    }

    #[test]
    fn default_sink_name_parses_like_the_fork() {
        assert_eq!(
            parse_default_sink_name(r#"{ "name": "alsa_output.pci-0000_00_1f.3" }"#),
            "alsa_output.pci-0000_00_1f.3"
        );
        assert_eq!(
            parse_default_sink_name(r#"{"other": {"a": 1}, "name": "x\"y"}"#),
            "x\"y"
        );
        assert_eq!(parse_default_sink_name("not json"), "");
        assert_eq!(parse_default_sink_name(r#"{"name": "unterminated"#), "");
        assert_eq!(parse_default_sink_name(""), "");
    }

    #[test]
    fn graph_links_left_and_right_into_the_sink_and_enriches_from_the_client() {
        let mut graph = Graph::default();
        // Sink 99 with FL/FR inputs.
        graph.nodes.insert(
            99,
            props(&[("node.name", "cap"), ("media.class", "Audio/Sink")]),
        );
        let port = |node: u32, dir: &str, ch: &str| PortRecord {
            node_id: node,
            direction: dir.into(),
            channel: ch.into(),
        };
        graph.ports.insert(200, port(99, "in", "FL"));
        graph.ports.insert(201, port(99, "in", "FR"));
        // Stereo stream 10 whose identity comes from client 5.
        graph.clients.insert(
            5,
            props(&[
                ("application.name", "Firefox"),
                ("pipewire.sec.pid", "100"),
                ("unrelated", "x"),
            ]),
        );
        graph.nodes.insert(
            10,
            props(&[
                ("media.class", MEDIA_CLASS_PLAYBACK_STREAM),
                ("client.id", "5"),
            ]),
        );
        graph.ports.insert(300, port(10, "out", "FL"));
        graph.ports.insert(301, port(10, "out", "FR"));
        // Mono stream 11.
        graph.nodes.insert(11, playback("mono", "101"));
        graph.ports.insert(310, port(11, "out", "MONO"));
        // Our own stream 12 (pid 4000).
        graph.nodes.insert(12, playback("self", "4000"));
        graph.ports.insert(320, port(12, "out", "FL"));
        graph.ports.insert(321, port(12, "out", "FR"));

        let enriched = graph.enriched(&graph.nodes[&10]);
        assert_eq!(enriched["application.name"], "Firefox");
        assert_eq!(enriched["application.process.id"], "100");
        assert!(!enriched.contains_key("unrelated"));

        let mut me = SelfIdentity::default();
        me.add_pid(4000);
        let rule = RoutingRule::from_audio_rule(&AudioRule::default(), |p| vec![p]);
        let links = graph.desired_links(&rule, 99, &me);
        let key = |src_node, src_port, sink_port| LinkKey {
            src_node,
            src_port,
            sink_node: 99,
            sink_port,
        };
        assert_eq!(
            links,
            vec![
                key(10, 300, 200),
                key(10, 301, 201),
                key(11, 310, 200),
                key(11, 310, 201),
            ]
        );
        assert_eq!(graph.node_named("cap"), Some(99));

        // No sink ports yet: nothing.
        graph.ports.remove(&200);
        assert!(graph.desired_links(&rule, 99, &me).is_empty());

        // Applications: own stream hidden, one entry per (name, pid).
        let apps = graph.applications(&me);
        let names: Vec<_> = apps.iter().map(|a| (a.name.as_str(), a.pid)).collect();
        assert_eq!(names, vec![("Firefox", Some(100)), ("mono", Some(101))]);
        assert_eq!(apps[1].binary.as_deref(), Some("mono"));
    }

    fn bprops(entries: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
        entries
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    fn apps_rule(apps: Vec<AppMatch>) -> AudioRule {
        AudioRule {
            mode: AudioMode::Applications(apps),
            ..AudioRule::default()
        }
    }

    #[test]
    fn props_match_is_an_include_pattern_without_display_keys() {
        let rule = RoutingRule::from_audio_rule(
            &apps_rule(vec![AppMatch::Props(bprops(&[
                ("application.name", "Firefox"),
                ("media.name", "Video"),
                ("fluxer.display.name", "Firefox [Video]"),
                ("fluxer.display.kind", "app"),
            ]))]),
            |p| vec![p],
        );
        assert_eq!(
            rule.include_when,
            vec![props(&[
                ("application.name", "Firefox"),
                ("media.name", "Video")
            ])]
        );
        // An include rule: no default-sink filter.
        let sink = default_sink();
        let mut video = playback("Firefox", "100");
        video.insert("media.name".into(), "Video".into());
        video.insert("target.object".into(), "alsa_output.headset".into());
        assert!(should_route_node(7, &video, &rule, &sink, 99, &no_self()));
        let mut other = playback("Firefox", "100");
        other.insert("media.name".into(), "Other tab".into());
        assert!(!should_route_node(7, &other, &rule, &sink, 99, &no_self()));
        assert!(!should_route_node(
            7,
            &playback("mpv", "101"),
            &rule,
            &sink,
            99,
            &no_self()
        ));
    }

    #[test]
    fn display_only_props_match_is_ignored() {
        let rule = RoutingRule::from_audio_rule(
            &apps_rule(vec![
                AppMatch::Props(bprops(&[("fluxer.display.name", "Gone")])),
                AppMatch::Props(std::collections::BTreeMap::new()),
            ]),
            |p| vec![p],
        );
        // Nothing routable selected: the system rule, as for an empty selection.
        let system = RoutingRule::from_audio_rule(&AudioRule::default(), |p| vec![p]);
        assert_eq!(rule, system);
    }

    #[test]
    fn exclude_patterns_become_never_when() {
        let rule = RoutingRule::from_audio_rule(
            &AudioRule {
                exclude: vec![
                    bprops(&[
                        ("application.name", "Spotify"),
                        ("fluxer.display.name", "Spotify"),
                    ]),
                    bprops(&[("fluxer.display.name", "only display")]),
                    std::collections::BTreeMap::new(),
                ],
                ..AudioRule::default()
            },
            |p| vec![p],
        );
        assert_eq!(
            rule.never_when,
            vec![
                props(&[("application.name", "Spotify")]),
                props(&[("media.class", MEDIA_CLASS_CAPTURE_STREAM)]),
            ]
        );
        let sink = default_sink();
        assert!(!should_route_node(
            7,
            &playback("Spotify", "100"),
            &rule,
            &sink,
            99,
            &no_self()
        ));
        assert!(should_route_node(
            7,
            &playback("Firefox", "101"),
            &rule,
            &sink,
            99,
            &no_self()
        ));
        // An exclude wins over an include.
        let both = RoutingRule::from_audio_rule(
            &AudioRule {
                mode: AudioMode::Applications(vec![AppMatch::Name("Spotify".into())]),
                exclude: vec![bprops(&[("application.process.id", "100")])],
                ..AudioRule::default()
            },
            |p| vec![p],
        );
        assert!(!should_route_node(
            7,
            &playback("Spotify", "100"),
            &both,
            &sink,
            99,
            &no_self()
        ));
        assert!(should_route_node(
            7,
            &playback("Spotify", "200"),
            &both,
            &sink,
            99,
            &no_self()
        ));
    }

    #[test]
    fn target_objects_pattern_routes_streams_to_that_sink() {
        // "Device selection": every stream playing to the headset (by serial or by name).
        let rule = RoutingRule::from_audio_rule(
            &apps_rule(vec![AppMatch::Props(bprops(&[
                ("fluxer.target.objects", "57\nalsa_output.headset"),
                ("fluxer.display.name", "Headset"),
            ]))]),
            |p| vec![p],
        );
        let sink = default_sink();
        let to = |key: &str, target: &str| {
            let mut p = playback("mpv", "101");
            p.insert(key.into(), target.into());
            p
        };
        let route = |p: &PropMap| should_route_node(7, p, &rule, &sink, 99, &no_self());
        assert!(route(&to("target.object", "57")));
        assert!(route(&to("target.object", "alsa_output.headset")));
        assert!(route(&to("node.target", "57")));
        assert!(!route(&to("target.object", "alsa_output.speakers")));
        // A stream with no explicit target follows the default: not the headset.
        assert!(!route(&playback("mpv", "101")));
    }

    /// A graph with every kind of node `targets` must sort out.
    fn inventory_graph() -> Graph {
        let mut graph = Graph::default();
        graph.clients.insert(
            5,
            props(&[
                ("application.name", "Firefox"),
                ("application.process.binary", "firefox"),
                ("pipewire.sec.pid", "100"),
                ("pipewire.access", "flatpak"),
            ]),
        );
        graph.nodes.insert(
            10,
            props(&[
                ("media.class", MEDIA_CLASS_PLAYBACK_STREAM),
                ("media.name", "Video"),
                ("node.name", "Firefox"),
                ("client.id", "5"),
                ("object.serial", "120"),
                ("object.id", "10"),
                ("stream.is-live", "true"),
            ]),
        );
        graph.nodes.insert(
            11,
            props(&[
                ("media.class", "Audio/Sink"),
                ("node.name", "alsa_output.speakers"),
                ("node.description", "Speakers"),
                ("node.nick", "HDA"),
                ("device.id", "40"),
                ("object.serial", "42"),
                ("api.alsa.path", "front:0"),
            ]),
        );
        graph.nodes.insert(
            12,
            props(&[
                ("media.class", "Audio/Source"),
                ("node.name", "alsa_input.mic"),
                ("object.serial", "43"),
            ]),
        );
        graph.nodes.insert(
            13,
            props(&[
                ("media.class", MEDIA_CLASS_CAPTURE_STREAM),
                ("node.name", "OBS"),
                ("application.name", "OBS"),
                ("object.serial", "200"),
            ]),
        );
        // Not routable: video, MIDI, a node without a class.
        graph.nodes.insert(
            14,
            props(&[
                ("media.class", "Video/Source"),
                ("node.name", "v4l2_input.webcam"),
                ("object.serial", "44"),
            ]),
        );
        graph.nodes.insert(
            15,
            props(&[
                ("media.class", "Midi/Bridge"),
                ("node.name", "Midi-Bridge"),
                ("object.serial", "45"),
            ]),
        );
        graph.nodes.insert(
            16,
            props(&[("node.name", "no-class"), ("object.serial", "46")]),
        );
        // Ours: a stream of our process, our private sink and its capture stream, and
        // another session's sink.
        graph.nodes.insert(
            17,
            props(&[
                ("media.class", MEDIA_CLASS_PLAYBACK_STREAM),
                ("node.name", "fluxer voice"),
                ("application.process.id", "4000"),
                ("object.serial", "300"),
            ]),
        );
        graph.nodes.insert(
            18,
            props(&[
                ("media.class", "Audio/Sink"),
                ("node.name", "my-private-sink"),
                ("object.serial", "301"),
            ]),
        );
        graph.nodes.insert(
            19,
            props(&[
                ("media.class", MEDIA_CLASS_CAPTURE_STREAM),
                ("node.name", "flaxative-stream-audio-1-1-capture"),
                ("object.serial", "302"),
            ]),
        );
        graph.nodes.insert(
            20,
            props(&[
                ("media.class", "Audio/Sink"),
                ("node.name", "fluxer-native-stream-audio-1-2"),
                ("object.serial", "303"),
            ]),
        );
        // Same serial-less pair, ordered by name.
        graph.nodes.insert(
            21,
            props(&[
                ("media.class", MEDIA_CLASS_PLAYBACK_STREAM),
                ("node.name", "b-stream"),
            ]),
        );
        graph.nodes.insert(
            22,
            props(&[
                ("media.class", MEDIA_CLASS_PLAYBACK_STREAM),
                ("node.name", "a-stream"),
            ]),
        );
        graph
    }

    #[test]
    fn targets_are_routable_nodes_minus_self_and_own_sink() {
        let graph = inventory_graph();
        let mut me = SelfIdentity::default();
        me.add_pid(4000);
        let targets = graph.targets(&me, Some("my-private-sink"));
        let names: Vec<&str> = targets
            .iter()
            .map(|t| t.props.get("node.name").map_or("", String::as_str))
            .collect();
        // Sorted by `object.serial` (numerically), then `node.name`; serial-less last.
        assert_eq!(
            names,
            vec![
                "alsa_output.speakers",
                "alsa_input.mic",
                "Firefox",
                "OBS",
                "a-stream",
                "b-stream",
            ]
        );
        // Without the own sink's name, only that one comes back.
        let more = graph.targets(&me, None);
        assert_eq!(more.len(), targets.len() + 1);
        assert!(
            more.iter()
                .any(|t| t.props.get("node.name").map(String::as_str) == Some("my-private-sink"))
        );
        // Nobody to exclude: our playback stream is listed too.
        assert!(
            graph
                .targets(&SelfIdentity::default(), Some("my-private-sink"))
                .iter()
                .any(|t| t.props.get("node.name").map(String::as_str) == Some("fluxer voice"))
        );
        // An empty graph lists nothing.
        assert!(Graph::default().targets(&me, None).is_empty());
    }

    #[test]
    fn targets_are_projected_to_the_fourteen_fields() {
        use crate::audio::AUDIO_TARGET_FIELDS;
        assert_eq!(
            AUDIO_TARGET_FIELDS,
            [
                "media.class",
                "media.name",
                "media.title",
                "node.name",
                "node.nick",
                "node.description",
                "node.virtual",
                "device.id",
                "application.name",
                "application.process.binary",
                "application.process.id",
                "pipewire.sec.pid",
                "client.id",
                "object.serial",
            ]
        );
        let graph = inventory_graph();
        let targets = graph.targets(&SelfIdentity::default(), None);
        for target in &targets {
            for key in target.props.keys() {
                assert!(AUDIO_TARGET_FIELDS.contains(&key.as_str()), "{key}");
            }
        }
        let firefox = targets
            .iter()
            .find(|t| t.props.get("node.name").map(String::as_str) == Some("Firefox"))
            .expect("Firefox listed");
        // Enriched from its client, `application.process.id` from `pipewire.sec.pid`.
        assert_eq!(
            firefox.props,
            bprops(&[
                ("media.class", MEDIA_CLASS_PLAYBACK_STREAM),
                ("media.name", "Video"),
                ("node.name", "Firefox"),
                ("application.name", "Firefox"),
                ("application.process.binary", "firefox"),
                ("application.process.id", "100"),
                ("pipewire.sec.pid", "100"),
                ("client.id", "5"),
                ("object.serial", "120"),
            ])
        );
        let speakers = targets
            .iter()
            .find(|t| t.props.get("node.name").map(String::as_str) == Some("alsa_output.speakers"))
            .expect("speakers listed");
        assert_eq!(
            speakers.props,
            bprops(&[
                ("media.class", "Audio/Sink"),
                ("node.name", "alsa_output.speakers"),
                ("node.nick", "HDA"),
                ("node.description", "Speakers"),
                ("device.id", "40"),
                ("object.serial", "42"),
            ])
        );
    }

    #[test]
    fn own_sink_matches_both_prefixes() {
        assert_eq!(OWN_SINK_PREFIX, "flaxative-stream-audio-");
        assert_eq!(LEGACY_OWN_SINK_PREFIX, "fluxer-native-stream-audio-");
        assert!(is_own_sink("flaxative-stream-audio-4242-1"));
        assert!(is_own_sink("flaxative-stream-audio-4242-1-capture"));
        assert!(is_own_sink("fluxer-native-stream-audio-4242-1"));
        assert!(!is_own_sink("alsa_output.speakers"));
        assert!(!is_own_sink("flaxative"));

        let mut graph = Graph::default();
        for (id, name) in [
            (1, "flaxative-stream-audio-1-1"),
            (2, "fluxer-native-stream-audio-1-1"),
            (3, "speakers"),
        ] {
            graph.nodes.insert(
                id,
                props(&[("media.class", "Audio/Sink"), ("node.name", name)]),
            );
        }
        let targets = graph.targets(&SelfIdentity::default(), None);
        let names: Vec<&str> = targets
            .iter()
            .map(|t| t.props.get("node.name").map_or("", String::as_str))
            .collect();
        assert_eq!(names, ["speakers"]);
    }

    /// A process table for the pid-tree tests: 500 (the shared window's process) → 501
    /// (there when the share started) → 502 (started later); 600 is unrelated; 700 is the
    /// `pipewire-pulse` daemon.
    fn later_tree(pid: u32) -> Option<u32> {
        match pid {
            501 => Some(500),
            502 => Some(501),
            500 | 600 | 700 => Some(1),
            _ => None,
        }
    }

    /// The registry's view of a PulseAudio client's stream (#1162): the node's and the
    /// client's global properties, as `pw-cli ls` shows them in a private session.
    fn pulse_graph() -> Graph {
        let mut graph = Graph::default();
        graph.clients.insert(
            47,
            props(&[
                ("application.name", "TestPlayer"),
                ("pipewire.sec.pid", "700"),
                ("pipewire.protocol", "protocol-native"),
            ]),
        );
        graph.nodes.insert(
            48,
            props(&[
                ("client.id", "47"),
                ("client.api", PULSE_CLIENT_API),
                ("application.name", "TestPlayer"),
                ("node.name", "TestPlayer"),
                ("media.class", MEDIA_CLASS_PLAYBACK_STREAM),
            ]),
        );
        graph
    }

    /// #1270: a Flatpak app's streams, as a private session showed them for a sandboxed
    /// `pacat` and `pw-play` (PipeWire 1.6.11): the PulseAudio stream has the sandbox's pid
    /// (2) and the app id, its client is `pipewire-pulse`; the native client has the
    /// sandbox's pid, the host pid as `pipewire.sec.pid` and the app id.
    fn flatpak_graph() -> Graph {
        let mut graph = Graph::default();
        graph.clients.insert(
            47,
            props(&[
                ("application.name", "pipewire"),
                ("pipewire.sec.pid", "700"),
            ]),
        );
        graph.nodes.insert(
            48,
            props(&[
                ("client.id", "47"),
                ("client.api", PULSE_CLIENT_API),
                ("application.name", "pacat"),
                ("application.process.id", "2"),
                (FLATPAK_APP_ID, "org.example.FakePlayer"),
                ("pipewire.client.access", "flatpak"),
                ("node.name", "pacat"),
                ("media.class", MEDIA_CLASS_PLAYBACK_STREAM),
            ]),
        );
        graph.clients.insert(
            49,
            props(&[
                ("application.name", "pw-cat"),
                ("application.process.id", "2"),
                ("pipewire.sec.pid", "9001"),
                (FLATPAK_APP_ID, "org.example.FakePlayer"),
            ]),
        );
        graph.nodes.insert(
            50,
            props(&[
                ("client.id", "49"),
                ("application.name", "pw-play"),
                ("node.name", "pw-play"),
                ("media.class", MEDIA_CLASS_PLAYBACK_STREAM),
            ]),
        );
        graph
    }

    #[test]
    fn flatpak_streams_are_matched_by_the_windows_app_id() {
        // The window's process (host pid 500) runs in `org.example.FakePlayer`.
        let app_id_of = |pid| (pid == 500).then(|| "org.example.FakePlayer".to_owned());
        let rule = |root: u32| {
            RoutingRule::from_audio_rule(
                &AudioRule {
                    mode: AudioMode::Applications(vec![AppMatch::Pid(root)]),
                    ..AudioRule::default()
                },
                |p| vec![p],
            )
            .with_ancestry(later_tree)
        };
        let sink = default_sink();
        let graph = flatpak_graph();
        let pulse = graph.enriched(&graph.nodes[&48]);
        let native = graph.enriched(&graph.nodes[&50]);
        assert_eq!(
            native.get(FLATPAK_APP_ID).map(String::as_str),
            Some("org.example.FakePlayer"),
            "the client's app id reaches its node"
        );
        // By pid alone the PulseAudio stream is lost: its pids are the sandbox's and the
        // daemon's.
        assert!(!should_route_node(
            48,
            &pulse,
            &rule(500),
            &sink,
            99,
            &no_self()
        ));
        // By the app id it is found.
        let flatpak = rule(500).with_flatpak_app_ids(app_id_of);
        assert!(should_route_node(
            48,
            &pulse,
            &flatpak,
            &sink,
            99,
            &no_self()
        ));
        assert!(should_route_node(
            50,
            &native,
            &flatpak,
            &sink,
            99,
            &no_self()
        ));
        // Another window, not in that app: neither.
        let other = rule(600).with_flatpak_app_ids(app_id_of);
        assert!(!should_route_node(
            48,
            &pulse,
            &other,
            &sink,
            99,
            &no_self()
        ));
        assert!(!should_route_node(
            50,
            &native,
            &other,
            &sink,
            99,
            &no_self()
        ));
        assert_eq!(other, rule(600), "no app id, no pattern");
        // The system rule has no roots: nothing is added.
        let system = RoutingRule::from_audio_rule(&AudioRule::default(), |p| vec![p]);
        assert_eq!(system.clone().with_flatpak_app_ids(app_id_of), system);
    }

    #[test]
    fn pulse_stream_is_matched_by_its_process_once_its_full_properties_arrive() {
        let rule = RoutingRule::from_audio_rule(
            &AudioRule {
                mode: AudioMode::Applications(vec![AppMatch::Pid(500)]),
                ..AudioRule::default()
            },
            |p| vec![p],
        )
        .with_ancestry(later_tree);
        let sink = default_sink();
        let mut graph = pulse_graph();
        // The registry's subset: the daemon's pid is not taken for the application's.
        let enriched = graph.enriched(&graph.nodes[&48]);
        assert_eq!(
            enriched.get("pipewire.sec.pid").map(String::as_str),
            Some("700")
        );
        assert!(!enriched.contains_key("application.process.id"));
        assert!(stream_pids(&enriched).is_empty());
        assert!(!should_route_node(
            48,
            &enriched,
            &rule,
            &sink,
            99,
            &no_self()
        ));

        // The node's `info` brings the application's process id.
        assert!(graph.merge_info(
            48,
            &props(&[
                ("application.process.id", "500"),
                ("application.process.binary", "player"),
            ])
        ));
        assert!(!graph.merge_info(48, &props(&[("application.process.id", "500")])));
        assert!(
            !graph.merge_info(4242, &props(&[("a", "b")])),
            "a node that went"
        );
        let enriched = graph.enriched(&graph.nodes[&48]);
        assert_eq!(stream_pids(&enriched), vec![500]);
        assert!(should_route_node(
            48,
            &enriched,
            &rule,
            &sink,
            99,
            &no_self()
        ));

        // A client whose own pid is the daemon's is never "the application".
        let daemon = RoutingRule::from_audio_rule(
            &AudioRule {
                mode: AudioMode::Applications(vec![AppMatch::Pid(700)]),
                ..AudioRule::default()
            },
            |p| vec![p],
        )
        .with_ancestry(later_tree);
        assert!(!should_route_node(
            48,
            &enriched,
            &daemon,
            &sink,
            99,
            &no_self()
        ));

        // The client's own pid stays the fallback for a native client.
        let mut native = pulse_graph();
        native.nodes.get_mut(&48).unwrap().remove("client.api");
        let enriched = native.enriched(&native.nodes[&48]);
        assert_eq!(
            enriched.get("application.process.id").map(String::as_str),
            Some("700")
        );
    }

    #[test]
    fn a_pid_rule_routes_processes_started_after_it_was_built() {
        // The tree as it was when the rule was built: 500 and 501.
        let rule = RoutingRule::from_audio_rule(
            &AudioRule {
                mode: AudioMode::Applications(vec![AppMatch::Pid(500)]),
                ..AudioRule::default()
            },
            |p| vec![p, p + 1],
        );
        assert_eq!(rule.include_pid_roots, vec![500]);
        let sink = default_sink();
        let late = playback("player", "502");
        // Without ancestry, only the tree of then.
        assert!(should_route_node(
            7,
            &playback("player", "501"),
            &rule,
            &sink,
            99,
            &no_self()
        ));
        assert!(!should_route_node(7, &late, &rule, &sink, 99, &no_self()));
        let rule = rule.with_ancestry(later_tree);
        assert!(should_route_node(7, &late, &rule, &sink, 99, &no_self()));
        assert!(!should_route_node(
            7,
            &playback("other", "600"),
            &rule,
            &sink,
            99,
            &no_self()
        ));
        // A sandboxed native client: the server's pid is the host's.
        let mut sandboxed = playback("game", "2");
        sandboxed.insert("pipewire.sec.pid".into(), "502".into());
        assert!(should_route_node(
            7,
            &sandboxed,
            &rule,
            &sink,
            99,
            &no_self()
        ));
        // The client's own tree still wins.
        let me = SelfIdentity::default().with_ancestry(501, later_tree);
        assert!(!should_route_node(7, &late, &rule, &sink, 99, &me));
        // Pid 1 and 0 are never roots.
        let init = RoutingRule::from_audio_rule(
            &AudioRule {
                mode: AudioMode::Applications(vec![AppMatch::Pid(1)]),
                ..AudioRule::default()
            },
            |p| vec![p],
        );
        assert!(init.include_pid_roots.is_empty());
    }

    #[test]
    fn census_counts_what_a_rule_makes_of_the_playback_streams() {
        let rule = RoutingRule::from_audio_rule(
            &AudioRule {
                mode: AudioMode::Applications(vec![AppMatch::Pid(500)]),
                exclude: vec![BTreeMap::from([(
                    "application.name".to_owned(),
                    "Excluded".to_owned(),
                )])],
                ..AudioRule::default()
            },
            |p| vec![p],
        );
        let mut graph = pulse_graph();
        graph.nodes.insert(60, playback("other", "600"));
        graph.nodes.insert(61, playback("Excluded", "500"));
        graph.nodes.insert(62, playback("Flaxative", "601"));
        graph.nodes.insert(63, playback("player", "500"));
        graph
            .nodes
            .insert(99, props(&[("media.class", "Audio/Sink")]));
        let census = graph.playback_census(&rule, 99, &SelfIdentity::with_product_names());
        assert_eq!(
            census,
            PlaybackCensus {
                streams: 5,
                own: 1,
                excluded: 1,
                not_selected: 2,
                selected_without_ports: 1,
                pulse: 1,
                pulse_without_pid: 1,
            }
        );
    }
}
