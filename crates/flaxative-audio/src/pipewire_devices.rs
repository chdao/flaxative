//! The Linux device lists (audio devices spec §3.1, #220).
//!
//! The original lists what Chromium's `enumerateDevices()` returns, which on Linux is one
//! entry per PipeWire sink (outputs) or source (inputs) with its description, never an ALSA
//! PCM name. [`devices_from_nodes`] applies the same rules to the property maps of a PipeWire
//! registry snapshot; it is pure, so it is tested on every platform. The snapshot itself
//! (Linux only) connects once, binds the audio nodes and the `default` metadata, and gives up
//! after a deadline enforced by a loop timer, so it never leaves a thread behind.
//!
//! [`filter_alsa`] is the fallback list for a machine without a PipeWire daemon (or with
//! `FLUXER_AUDIO_HOST=alsa`): ALSA's `default`, `pipewire` and `pulse` and one
//! `sysdefault:CARD=…` per card instead of every PCM of every card.

use std::collections::BTreeMap;

use crate::engine::Devices;
use crate::host::DeviceInfo;

/// The properties of one PipeWire node, as the registry reports them.
pub type PwNodeProps = BTreeMap<String, String>;

/// The `default` metadata's key for the default output node.
pub const DEFAULT_SINK_KEY: &str = "default.audio.sink";
/// The `default` metadata's key for the default input node.
pub const DEFAULT_SOURCE_KEY: &str = "default.audio.source";

/// The default nodes WirePlumber chose, by `node.name`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DefaultNodes {
    /// `default.audio.sink`.
    pub sink: Option<String>,
    /// `default.audio.source`.
    pub source: Option<String>,
}

impl DefaultNodes {
    /// The defaults that one entry of the `default` metadata names: `key` is
    /// `default.audio.sink` or `default.audio.source`, `value` its JSON (`{"name":"…"}`).
    /// Any other key, or a value without a name, names nothing.
    pub fn from_metadata(key: &str, value: &str) -> Self {
        let mut defaults = Self::default();
        defaults.apply(key, value);
        defaults
    }

    /// Records one entry of the `default` metadata (see [`from_metadata`](Self::from_metadata)).
    /// A value that names no node clears that default; other keys are ignored.
    pub fn apply(&mut self, key: &str, value: &str) {
        let slot = match key {
            DEFAULT_SINK_KEY => &mut self.sink,
            DEFAULT_SOURCE_KEY => &mut self.source,
            _ => return,
        };
        *slot = json_name(value).filter(|name| !name.is_empty());
    }
}

/// The original's `INTERNAL_VIRTUAL_AUDIO_DEVICE_LABELS` (`VoiceDeviceManager.ts:53-63`) and
/// the descriptions of `flaxative-capture`'s stream-audio sink (since and before the client was
/// renamed to Flaxative), lower case: a label containing one of them is the client's own
/// device.
const INTERNAL_LABELS: [&str; 6] = [
    "fluxer-screen-share",
    "fluxer screen share",
    "fluxer-direct-capture",
    "fluxer direct capture",
    "fluxer native stream audio",
    "flaxative stream audio",
];

/// `node.name` prefixes of `flaxative-capture`'s private stream-audio sink: the current one and
/// the one before the client was renamed.
const OWN_NODE_PREFIXES: [&str; 2] = ["flaxative-stream-audio-", "fluxer-native-stream-audio-"];

/// The id prefix of cpal's PipeWire devices (`DeviceId` text form, `<host>:<node.name>`).
const ID_PREFIX: &str = "pipewire:";

/// The voice settings' device lists from the audio nodes of a PipeWire snapshot.
///
/// Outputs are `Audio/Sink` and `Audio/Duplex` nodes, inputs `Audio/Source`,
/// `Audio/Source/Virtual` and `Audio/Duplex` (never a sink's monitor, as Chromium's list).
/// Hidden nodes and the client's own are left out. Ids are `pipewire:<node.name>`, names the
/// description, nick or node name without a USB id suffix, defaults from `defaults`. Each id
/// is listed once, in the order of `nodes`.
pub fn devices_from_nodes(nodes: &[PwNodeProps], defaults: &DefaultNodes) -> Devices {
    let mut devices = Devices::default();
    for props in nodes {
        let get = |key: &str| props.get(key).map(String::as_str);
        let (output, input) = match get("media.class") {
            Some("Audio/Sink") => (true, false),
            Some("Audio/Source" | "Audio/Source/Virtual") => (false, true),
            Some("Audio/Duplex") => (true, true),
            _ => continue,
        };
        let Some(node_name) = get("node.name").filter(|name| !name.is_empty()) else {
            continue;
        };
        if get("node.hidden") == Some("true")
            || OWN_NODE_PREFIXES
                .iter()
                .any(|prefix| node_name.starts_with(prefix))
        {
            continue;
        }
        let label = ["node.description", "node.nick", "node.name"]
            .into_iter()
            .filter_map(get)
            .map(str::trim)
            .find(|label| !label.is_empty())
            .unwrap_or(node_name);
        let lower = label.to_lowercase();
        if INTERNAL_LABELS.iter().any(|own| lower.contains(own)) {
            continue;
        }
        let id = format!("{ID_PREFIX}{node_name}");
        let name = clean_label(label).to_owned();
        let add = |list: &mut Vec<DeviceInfo>, default: &Option<String>| {
            if list.iter().any(|known| known.id == id) {
                return;
            }
            list.push(DeviceInfo {
                id: id.clone(),
                name: name.clone(),
                is_default: default.as_deref() == Some(node_name),
            });
        };
        if output {
            add(&mut devices.outputs, &defaults.sink);
        }
        if input {
            add(&mut devices.inputs, &defaults.source);
        }
    }
    devices
}

/// `cleanAudioDeviceLabel` (`VoiceDeviceManager.ts:120,140`): drops a trailing USB id
/// ` (1b3f:2008)` (`/\s*\([0-9a-f]{4}:[0-9a-f]{4}\)\s*$/i`), then trims.
fn clean_label(label: &str) -> &str {
    let trimmed = label.trim_end();
    let is_usb_id = |inner: &str| {
        let bytes = inner.as_bytes();
        bytes.len() == 9
            && bytes[4] == b':'
            && bytes
                .iter()
                .enumerate()
                .all(|(n, byte)| n == 4 || byte.is_ascii_hexdigit())
    };
    let stripped = trimmed
        .strip_suffix(')')
        .and_then(|rest| rest.rsplit_once('('))
        .filter(|(_, inner)| is_usb_id(inner))
        .map_or(trimmed, |(before, _)| before);
    stripped.trim()
}

/// The string `"name"` of a JSON object such as `{"name":"alsa_output.x"}`, which is how the
/// `default` metadata names nodes. `None` for anything else.
fn json_name(value: &str) -> Option<String> {
    let mut parser = Json {
        rest: value.trim_start(),
    };
    parser.eat('{')?;
    loop {
        let key = parser.string()?;
        parser.eat(':')?;
        if key == "name" {
            return parser.string();
        }
        parser.skip_value()?;
        parser.eat(',')?;
    }
}

/// Just enough JSON to read the `default` metadata: objects of strings.
struct Json<'a> {
    rest: &'a str,
}

impl Json<'_> {
    fn eat(&mut self, expected: char) -> Option<()> {
        self.rest = self.rest.trim_start().strip_prefix(expected)?;
        Some(())
    }

    fn string(&mut self) -> Option<String> {
        self.eat('"')?;
        let mut out = String::new();
        let mut chars = self.rest.char_indices();
        while let Some((at, c)) = chars.next() {
            match c {
                '"' => {
                    self.rest = &self.rest[at + 1..];
                    return Some(out);
                }
                '\\' => {
                    let (_, escaped) = chars.next()?;
                    out.push(match escaped {
                        '"' | '\\' | '/' => escaped,
                        'b' => '\u{8}',
                        'f' => '\u{c}',
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        'u' => {
                            let mut code = 0u32;
                            for _ in 0..4 {
                                code = code * 16 + chars.next()?.1.to_digit(16)?;
                            }
                            // Surrogate pairs are not node names; refuse rather than guess.
                            char::from_u32(code)?
                        }
                        _ => return None,
                    });
                }
                c if u32::from(c) < 0x20 => return None,
                c => out.push(c),
            }
        }
        None
    }

    /// Skips a string, number, literal, array or object value.
    fn skip_value(&mut self) -> Option<()> {
        self.rest = self.rest.trim_start();
        match self.rest.chars().next()? {
            '"' => self.string().map(drop),
            '{' | '[' => {
                let mut depth = 0usize;
                loop {
                    self.rest = self.rest.trim_start();
                    match self.rest.chars().next()? {
                        '"' => {
                            self.string()?;
                            continue;
                        }
                        '{' | '[' => depth += 1,
                        '}' | ']' => depth = depth.checked_sub(1)?,
                        _ => {}
                    }
                    let mut chars = self.rest.chars();
                    chars.next();
                    self.rest = chars.as_str();
                    if depth == 0 {
                        return Some(());
                    }
                }
            }
            _ => {
                let end = self
                    .rest
                    .find(|c: char| c == ',' || c == '}' || c == ']' || c.is_whitespace())
                    .unwrap_or(self.rest.len());
                if end == 0 {
                    return None;
                }
                self.rest = &self.rest[end..];
                Some(())
            }
        }
    }
}

/// The ALSA fallback list: `alsa:default`, `alsa:pipewire`, `alsa:pulse` and one
/// `alsa:sysdefault:CARD=…` per card, in the order given (audio devices spec §3.1, §9 Q2).
pub fn filter_alsa(ids: &[DeviceInfo]) -> Vec<DeviceInfo> {
    let mut kept: Vec<DeviceInfo> = Vec::new();
    for device in ids {
        let wanted = matches!(
            device.id.as_str(),
            "alsa:default" | "alsa:pipewire" | "alsa:pulse"
        ) || device
            .id
            .strip_prefix("alsa:sysdefault:CARD=")
            .is_some_and(|card| !card.is_empty());
        if wanted && !kept.iter().any(|known| known.id == device.id) {
            kept.push(device.clone());
        }
    }
    kept
}

/// The registry snapshot behind [`devices_from_nodes`] (Linux only).
#[cfg(target_os = "linux")]
pub(crate) mod snapshot {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;
    use std::time::Duration;

    use pipewire as pw;
    use pw::context::ContextRc;
    use pw::main_loop::MainLoopRc;
    use pw::metadata::{Metadata, MetadataListener};
    use pw::node::{Node, NodeListener};
    use pw::spa::utils::dict::DictRef;
    use pw::spa::utils::result::AsyncSeq;
    use pw::types::ObjectType;

    use super::{DEFAULT_SINK_KEY, DEFAULT_SOURCE_KEY, DefaultNodes, PwNodeProps};

    /// The media classes [`devices_from_nodes`](super::devices_from_nodes) may list: only
    /// these nodes are bound for their full properties.
    fn is_device_class(class: &str) -> bool {
        matches!(
            class,
            "Audio/Sink" | "Audio/Source" | "Audio/Source/Virtual" | "Audio/Duplex"
        )
    }

    fn collect(dict: &DictRef, into: &mut PwNodeProps) {
        for (key, value) in dict.iter() {
            into.insert(key.to_owned(), value.to_owned());
        }
    }

    #[derive(Default)]
    struct State {
        /// By global id: the registry's properties, then the node's own (`node.hidden`,
        /// `node.virtual` and the rest are only in the latter).
        nodes: BTreeMap<u32, PwNodeProps>,
        defaults: DefaultNodes,
        /// Round trips still to answer; the snapshot is complete when none is left.
        pending: Vec<AsyncSeq>,
        complete: bool,
        bound_nodes: Vec<(Node, NodeListener)>,
        bound_metadata: Vec<(Metadata, MetadataListener)>,
    }

    /// Connects to the PipeWire daemon, reads every audio device node and the `default`
    /// metadata, and disconnects. `None` when no daemon answers completely within
    /// `deadline`, which a loop timer enforces on the calling thread: no thread is left
    /// behind. PipeWire must be initialised already (see `CpalHost::with_pipewire_init`).
    pub(crate) fn take(deadline: Duration) -> Option<(Vec<PwNodeProps>, DefaultNodes)> {
        let mainloop = MainLoopRc::new(None).ok()?;
        let context = ContextRc::new(&mainloop, None).ok()?;
        let core = context.connect_rc(None).ok()?;
        let registry = core.get_registry_rc().ok()?;
        let state = Rc::new(RefCell::new(State::default()));

        let _core_listener = core
            .add_listener_local()
            .done({
                let state = Rc::clone(&state);
                let mainloop = mainloop.downgrade();
                move |id, seq| {
                    if id != pw::core::PW_ID_CORE {
                        return;
                    }
                    let mut state = state.borrow_mut();
                    state.pending.retain(|pending| *pending != seq);
                    if state.pending.is_empty() {
                        state.complete = true;
                        if let Some(mainloop) = mainloop.upgrade() {
                            mainloop.quit();
                        }
                    }
                }
            })
            .register();

        let _registry_listener = registry
            .add_listener_local()
            .global({
                let state = Rc::clone(&state);
                let registry = registry.clone();
                let core = core.clone();
                move |global| {
                    let Some(props) = global.props else { return };
                    match global.type_ {
                        ObjectType::Node => {
                            if !props.get("media.class").is_some_and(is_device_class) {
                                return;
                            }
                            let Ok(node) = registry.bind::<Node, _>(global) else {
                                return;
                            };
                            let id = global.id;
                            let mut known = PwNodeProps::new();
                            collect(props, &mut known);
                            let listener = node
                                .add_listener_local()
                                .info({
                                    let state = Rc::clone(&state);
                                    move |info| {
                                        if let Some(props) = info.props()
                                            && let Some(node) =
                                                state.borrow_mut().nodes.get_mut(&id)
                                        {
                                            collect(props, node);
                                        }
                                    }
                                })
                                .register();
                            let mut state = state.borrow_mut();
                            state.nodes.insert(id, known);
                            state.bound_nodes.push((node, listener));
                            if let Ok(seq) = core.sync(0) {
                                state.pending.push(seq);
                            }
                        }
                        ObjectType::Metadata => {
                            if props.get("metadata.name") != Some("default") {
                                return;
                            }
                            let Ok(metadata) = registry.bind::<Metadata, _>(global) else {
                                return;
                            };
                            let listener = metadata
                                .add_listener_local()
                                .property({
                                    let state = Rc::clone(&state);
                                    move |subject, key, _, value| {
                                        if subject == pw::core::PW_ID_CORE
                                            && let Some(
                                                key @ (DEFAULT_SINK_KEY | DEFAULT_SOURCE_KEY),
                                            ) = key
                                        {
                                            state
                                                .borrow_mut()
                                                .defaults
                                                .apply(key, value.unwrap_or_default());
                                        }
                                        0
                                    }
                                })
                                .register();
                            let mut state = state.borrow_mut();
                            state.bound_metadata.push((metadata, listener));
                            if let Ok(seq) = core.sync(0) {
                                state.pending.push(seq);
                            }
                        }
                        _ => {}
                    }
                }
            })
            .register();

        let first = core.sync(0).ok()?;
        state.borrow_mut().pending.push(first);

        let timer = mainloop.loop_().add_timer({
            let mainloop = mainloop.downgrade();
            move |_| {
                if let Some(mainloop) = mainloop.upgrade() {
                    mainloop.quit();
                }
            }
        });
        // An error here leaves only the daemon's answer to end the loop; without a
        // deadline that could block, so give up instead.
        timer
            .update_timer(Some(deadline), None)
            .into_result()
            .ok()?;
        mainloop.run();
        drop(timer);

        let mut state = state.borrow_mut();
        // Proxies and their listeners go before the core they belong to.
        state.bound_nodes.clear();
        state.bound_metadata.clear();
        if !state.complete {
            return None;
        }
        let nodes = std::mem::take(&mut state.nodes).into_values().collect();
        Some((nodes, std::mem::take(&mut state.defaults)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(pairs: &[(&str, &str)]) -> PwNodeProps {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn sink(name: &str, description: &str) -> PwNodeProps {
        node(&[
            ("media.class", "Audio/Sink"),
            ("node.name", name),
            ("node.description", description),
        ])
    }

    fn source(name: &str, description: &str) -> PwNodeProps {
        node(&[
            ("media.class", "Audio/Source"),
            ("node.name", name),
            ("node.description", description),
        ])
    }

    fn ids(devices: &[DeviceInfo]) -> Vec<&str> {
        devices.iter().map(|device| device.id.as_str()).collect()
    }

    fn names(devices: &[DeviceInfo]) -> Vec<&str> {
        devices.iter().map(|device| device.name.as_str()).collect()
    }

    fn info(id: &str) -> DeviceInfo {
        DeviceInfo {
            id: id.to_owned(),
            name: id.to_owned(),
            is_default: false,
        }
    }

    #[test]
    fn sinks_are_outputs_and_sources_are_inputs() {
        let devices = devices_from_nodes(
            &[sink("speakers", "Speakers"), source("mic", "Microphone")],
            &DefaultNodes::default(),
        );
        assert_eq!(ids(&devices.outputs), ["pipewire:speakers"]);
        assert_eq!(ids(&devices.inputs), ["pipewire:mic"]);
    }

    #[test]
    fn duplex_nodes_are_both() {
        let duplex = node(&[
            ("media.class", "Audio/Duplex"),
            ("node.name", "interface"),
            ("node.description", "Audio Interface"),
        ]);
        let virtual_source = node(&[
            ("media.class", "Audio/Source/Virtual"),
            ("node.name", "soundboard_mic"),
            ("node.description", "Soundboard Mic"),
        ]);
        let devices = devices_from_nodes(&[duplex, virtual_source], &DefaultNodes::default());
        assert_eq!(ids(&devices.outputs), ["pipewire:interface"]);
        assert_eq!(
            ids(&devices.inputs),
            ["pipewire:interface", "pipewire:soundboard_mic"]
        );
    }

    #[test]
    fn streams_and_midi_and_video_are_not_devices() {
        let classes = [
            "Stream/Output/Audio",
            "Stream/Input/Audio",
            "Midi/Bridge",
            "Video/Source",
            "Video/Device",
            "Audio/Device",
            "",
        ];
        let nodes: Vec<PwNodeProps> = classes
            .iter()
            .enumerate()
            .map(|(n, class)| {
                node(&[
                    ("media.class", class),
                    ("node.name", &format!("node{n}")),
                    ("node.description", "Something"),
                ])
            })
            .chain(std::iter::once(node(&[("node.name", "no class")])))
            .collect();
        let devices = devices_from_nodes(&nodes, &DefaultNodes::default());
        assert_eq!(devices, Devices::default());
    }

    #[test]
    fn sinks_are_never_inputs() {
        let devices = devices_from_nodes(
            &[
                sink("speakers", "Speakers"),
                node(&[
                    ("media.class", "Audio/Sink"),
                    ("node.name", "speakers.monitor"),
                    ("node.description", "Monitor of Speakers"),
                    ("stream.capture.sink", "true"),
                ]),
            ],
            &DefaultNodes::default(),
        );
        assert!(devices.inputs.is_empty(), "{:?}", devices.inputs);
        assert_eq!(devices.outputs.len(), 2);
    }

    #[test]
    fn hidden_and_own_nodes_are_left_out() {
        let mut hidden = sink("hidden", "Hidden");
        hidden.insert("node.hidden".into(), "true".into());
        let mut shown = sink("shown", "Shown");
        shown.insert("node.hidden".into(), "false".into());
        let own_sink = sink("fluxer-native-stream-audio-4242-1", "Something else");
        let own_by_label = sink("own", "Fluxer Native Stream Audio");
        let devices = devices_from_nodes(
            &[hidden, shown, own_sink, own_by_label],
            &DefaultNodes::default(),
        );
        assert_eq!(ids(&devices.outputs), ["pipewire:shown"]);
    }

    #[test]
    fn internal_virtual_labels_are_left_out() {
        // `VoiceDeviceManager.ts` `INTERNAL_VIRTUAL_AUDIO_DEVICE_LABELS`: contained, any case.
        let devices = devices_from_nodes(
            &[
                source("a", "fluxer-screen-share"),
                source("b", "My Fluxer Screen Share input"),
                source("c", "  FLUXER-DIRECT-CAPTURE "),
                source("d", "fluxer direct capture (2)"),
                source("e", "Studio Mic"),
            ],
            &DefaultNodes::default(),
        );
        assert_eq!(ids(&devices.inputs), ["pipewire:e"]);
    }

    #[test]
    fn ids_are_cpal_pipewire_ids() {
        let name = "alsa_output.usb-Razer_Inc_BlackShark_V3_Pro_0000000000000000-00.iec958-stereo";
        let devices = devices_from_nodes(&[sink(name, "BlackShark")], &DefaultNodes::default());
        let id = &devices.outputs[0].id;
        assert_eq!(id, &format!("pipewire:{name}"));
        // The text form cpal parses back into its PipeWire device id.
        #[cfg(target_os = "linux")]
        {
            let parsed: cpal::DeviceId = id.parse().expect("cpal parses the id");
            assert_eq!(parsed.host(), cpal::HostId::PipeWire);
            assert_eq!(parsed.id(), name);
        }
        // A node without a name cannot be opened by id.
        let nameless = node(&[("media.class", "Audio/Sink"), ("node.description", "X")]);
        assert!(
            devices_from_nodes(&[nameless], &DefaultNodes::default())
                .outputs
                .is_empty()
        );
    }

    #[test]
    fn names_prefer_description_then_nick_then_name() {
        let all = node(&[
            ("media.class", "Audio/Sink"),
            ("node.name", "n1"),
            ("node.nick", "Nick 1"),
            ("node.description", "Description 1"),
        ]);
        let nick = node(&[
            ("media.class", "Audio/Sink"),
            ("node.name", "n2"),
            ("node.nick", "Nick 2"),
            ("node.description", "  "),
        ]);
        let bare = node(&[("media.class", "Audio/Sink"), ("node.name", "n3")]);
        let devices = devices_from_nodes(&[all, nick, bare], &DefaultNodes::default());
        assert_eq!(names(&devices.outputs), ["Description 1", "Nick 2", "n3"]);
    }

    #[test]
    fn usb_id_suffix_is_stripped() {
        let devices = devices_from_nodes(
            &[
                source("a", "USB Microphone (1b3f:2008)"),
                source("b", "Headset (046D:0A8F)  "),
                source("c", "Mic (not:anid)"),
                source("d", "Mic (12345:6789)"),
            ],
            &DefaultNodes::default(),
        );
        assert_eq!(
            names(&devices.inputs),
            [
                "USB Microphone",
                "Headset",
                "Mic (not:anid)",
                "Mic (12345:6789)"
            ]
        );
    }

    #[test]
    fn default_nodes_come_from_metadata() {
        let sink_value = r#"{"name":"alsa_output.usb-Razer.iec958-stereo"}"#;
        let source_value = r#"{ "name" : "alsa_input.usb-Razer.mono-fallback" }"#;
        assert_eq!(
            DefaultNodes::from_metadata(DEFAULT_SINK_KEY, sink_value),
            DefaultNodes {
                sink: Some("alsa_output.usb-Razer.iec958-stereo".into()),
                source: None,
            }
        );
        let mut defaults = DefaultNodes::from_metadata(DEFAULT_SINK_KEY, sink_value);
        defaults.apply(DEFAULT_SOURCE_KEY, source_value);
        // Not the configured default, the one in use.
        defaults.apply("default.configured.audio.sink", r#"{"name":"other"}"#);
        assert_eq!(
            defaults.source.as_deref(),
            Some("alsa_input.usb-Razer.mono-fallback")
        );
        assert_eq!(
            defaults.sink.as_deref(),
            Some("alsa_output.usb-Razer.iec958-stereo")
        );
        // Escapes in the JSON string.
        assert_eq!(
            DefaultNodes::from_metadata(DEFAULT_SOURCE_KEY, r#"{"name":"a\"b\\cA"}"#).source,
            Some("a\"b\\cA".into())
        );

        let devices = devices_from_nodes(
            &[
                sink("other", "Other"),
                sink("alsa_output.usb-Razer.iec958-stereo", "Razer"),
                source("alsa_input.usb-Razer.mono-fallback", "Razer Mic"),
            ],
            &defaults,
        );
        let default_outputs: Vec<bool> = devices.outputs.iter().map(|d| d.is_default).collect();
        assert_eq!(default_outputs, [false, true]);
        assert!(devices.inputs[0].is_default);
    }

    #[test]
    fn malformed_metadata_means_no_default() {
        for value in [
            "",
            "alsa_output.x",
            "{}",
            r#"{"name":}"#,
            r#"{"name":"unterminated}"#,
            r#"{"name":42}"#,
            r#"{"nom":"x"}"#,
            r#"["name","x"]"#,
            r#"{"name":"bad \u12"}"#,
            r#"{"name":""}"#,
        ] {
            assert_eq!(
                DefaultNodes::from_metadata(DEFAULT_SINK_KEY, value),
                DefaultNodes::default(),
                "{value:?}"
            );
        }
        // A malformed update clears a default that was known.
        let mut defaults = DefaultNodes::from_metadata(DEFAULT_SINK_KEY, r#"{"name":"x"}"#);
        defaults.apply(DEFAULT_SINK_KEY, "garbage");
        assert_eq!(defaults.sink, None);
    }

    #[test]
    fn duplicate_nodes_are_listed_once() {
        let devices = devices_from_nodes(
            &[
                sink("speakers", "Speakers"),
                sink("speakers", "Speakers again"),
                sink("other", "Other"),
            ],
            &DefaultNodes::default(),
        );
        assert_eq!(
            ids(&devices.outputs),
            ["pipewire:speakers", "pipewire:other"]
        );
        assert_eq!(devices.outputs[0].name, "Speakers");
    }

    #[test]
    fn alsa_fallback_keeps_default_and_one_entry_per_card() {
        let listed: Vec<DeviceInfo> = [
            "alsa:hw:CARD=Generic,DEV=0",
            "alsa:plughw:CARD=Generic,DEV=0",
            "alsa:default",
            "alsa:sysdefault:CARD=Generic",
            "alsa:front:CARD=Generic,DEV=0",
            "alsa:surround51:CARD=Generic,DEV=0",
            "alsa:dmix:CARD=Generic,DEV=0",
            "alsa:pipewire",
            "alsa:pulse",
            "alsa:null",
            "alsa:sysdefault:CARD=Pro",
            "alsa:sysdefault:CARD=Pro",
            "alsa:sysdefault",
            "alsa:jack",
        ]
        .into_iter()
        .map(info)
        .collect();
        assert_eq!(
            ids(&filter_alsa(&listed)),
            [
                "alsa:default",
                "alsa:sysdefault:CARD=Generic",
                "alsa:pipewire",
                "alsa:pulse",
                "alsa:sysdefault:CARD=Pro",
            ]
        );
        // Flags and names come through untouched.
        let mut default = info("alsa:default");
        default.is_default = true;
        default.name = "Default ALSA Output".into();
        assert_eq!(filter_alsa(std::slice::from_ref(&default)), [default]);
    }

    #[test]
    fn own_nodes_hidden_under_both_names() {
        let devices = devices_from_nodes(
            &[
                sink("flaxative-stream-audio-4242-1", "Something else"),
                sink("fluxer-native-stream-audio-4242-1", "Something else"),
                sink("own-new", "Flaxative Stream Audio"),
                sink("own-old", "Fluxer Native Stream Audio"),
                sink("speakers", "Speakers"),
            ],
            &DefaultNodes::default(),
        );
        assert_eq!(ids(&devices.outputs), ["pipewire:speakers"]);
    }
}
