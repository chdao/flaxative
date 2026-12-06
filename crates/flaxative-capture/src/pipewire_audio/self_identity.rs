// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Ported from the Fluxer desktop client's `linux-audio-capture` native module
// (`fluxer_desktop/native/linux-audio-capture/src/self_identity.rs` and `SelfIdentity` of
// `src/routing.rs`), Copyright Fluxer contributors, AGPL-3.0-or-later. Changes: no napi; the
// excluded tree is rooted at any PID (the trait's `exclude_pid_tree`), descendants started
// after the capture began are recognised too, and Electron's binary names are not excluded
// (this client is not Electron, and excluding them would silence every Electron app).

//! Who "the client itself" is to PipeWire, so that stream audio never captures its own
//! playback: its process tree, its binary names and the names it gives the audio server.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use super::routing::PropMap;

/// The name the native client gives PipeWire (`application.name`), spec §9.
pub const CLIENT_APPLICATION_NAME: &str = "Flaxative";

/// Display names always excluded: the native client's (current and former) and the
/// original's.
const PRODUCT_DISPLAY_NAMES: &[&str] = &[
    "Flaxative",
    "flaxative",
    "Fluxer",
    "Fluxer Canary",
    "Fluxer Native",
    "fluxer-native",
];
/// Display-name prefixes always excluded (`self_identity.rs` `PRODUCT_DISPLAY_PREFIXES`,
/// plus the native client's name).
const PRODUCT_DISPLAY_PREFIXES: &[&str] = &[
    "Flaxative ",
    "flaxative ",
    "Flaxative-",
    "flaxative-",
    "Flaxative_",
    "flaxative_",
    "Flaxative.",
    "flaxative.",
    "Fluxer ",
    "fluxer ",
    "Fluxer-",
    "fluxer-",
    "Fluxer_",
    "fluxer_",
    "Fluxer.",
    "fluxer.",
];

/// How deep [`SelfIdentity::matches`] walks a stream's parent chain looking for the root.
const MAX_ANCESTRY_DEPTH: usize = 64;

/// The client's identity as PipeWire node properties show it (`routing.rs` `SelfIdentity`).
#[derive(Clone, Debug, Default)]
pub struct SelfIdentity {
    /// Root of the excluded process tree; streams of its later descendants are recognised
    /// through `ppid_of`.
    pub root: Option<u32>,
    pub pids: HashSet<String>,
    pub binaries: HashSet<String>,
    pub display_names: HashSet<String>,
    pub display_prefixes: Vec<String>,
    /// Parent of a PID; `/proc/<pid>/stat` in production, a table in tests.
    ppid_of: Option<fn(u32) -> Option<u32>>,
}

impl SelfIdentity {
    /// The identity of the process tree rooted at `root` on this machine: every PID of the
    /// tree now (from `/proc`), later descendants on demand, the root's binary names
    /// (`/proc/<root>/comm`, `/proc/<root>/exe`), and the product's display names.
    pub fn for_process_tree(root: u32) -> Self {
        let mut out = SelfIdentity::with_product_names();
        out.root = Some(root);
        out.ppid_of = Some(cached_proc_ppid);
        out.add_pid(root);
        for pid in descendants(root, &proc_parent_table()) {
            out.add_pid(pid);
        }
        if let Ok(comm) = fs::read_to_string(format!("/proc/{root}/comm")) {
            out.add_binary(comm.trim());
        }
        if let Ok(exe) = fs::read_link(format!("/proc/{root}/exe"))
            && let Some(name) = exe.file_name().and_then(|s| s.to_str())
        {
            out.add_binary(name);
            if let Some(stripped) = strip_exe_suffix(name) {
                out.add_binary(stripped);
            }
        }
        out
    }

    /// Only the product's display names and prefixes.
    pub fn with_product_names() -> Self {
        let mut out = SelfIdentity::default();
        for name in PRODUCT_DISPLAY_NAMES {
            out.add_display_name(name);
        }
        for prefix in PRODUCT_DISPLAY_PREFIXES {
            if !prefix.is_empty() {
                out.display_prefixes.push((*prefix).to_string());
            }
        }
        out
    }

    /// Recognise later descendants of `root` through `ppid_of` (tests pass a table).
    pub fn with_ancestry(mut self, root: u32, ppid_of: fn(u32) -> Option<u32>) -> Self {
        self.root = Some(root);
        self.ppid_of = Some(ppid_of);
        self.add_pid(root);
        self
    }

    pub fn add_pid(&mut self, pid: u32) {
        self.pids.insert(pid.to_string());
    }

    pub fn add_binary(&mut self, name: &str) {
        if !name.is_empty() {
            self.binaries.insert(name.to_string());
        }
    }

    pub fn add_display_name(&mut self, name: &str) {
        if !name.is_empty() {
            self.display_names.insert(name.to_string());
        }
    }

    /// Whether a node with these (enriched) properties belongs to the client.
    pub fn matches(&self, properties: &PropMap) -> bool {
        for key in ["application.process.id", "pipewire.sec.pid"] {
            if let Some(raw) = properties.get(key)
                && (self.pids.contains(raw) || self.descends_from_root(raw))
            {
                return true;
            }
        }
        if let Some(raw) = properties.get("application.process.binary")
            && contains_case_insensitive(&self.binaries, raw)
        {
            return true;
        }
        for key in [
            "application.name",
            "node.name",
            "node.nick",
            "node.description",
        ] {
            if let Some(raw) = properties.get(key)
                && self.matches_display_identity(raw)
            {
                return true;
            }
        }
        false
    }

    fn descends_from_root(&self, raw_pid: &str) -> bool {
        let (Some(root), Some(ppid_of)) = (self.root, self.ppid_of) else {
            return false;
        };
        let Ok(mut pid) = raw_pid.parse::<u32>() else {
            return false;
        };
        for _ in 0..MAX_ANCESTRY_DEPTH {
            if pid == root {
                return true;
            }
            match ppid_of(pid) {
                Some(parent) if parent != 0 && parent != pid => pid = parent,
                _ => return false,
            }
        }
        false
    }

    fn matches_display_identity(&self, raw: &str) -> bool {
        contains_case_insensitive(&self.binaries, raw)
            || contains_case_insensitive(&self.display_names, raw)
            || self
                .display_prefixes
                .iter()
                .any(|prefix| starts_with_case_insensitive(raw, prefix))
    }
}

fn contains_case_insensitive(values: &HashSet<String>, needle: &str) -> bool {
    values.iter().any(|c| c.eq_ignore_ascii_case(needle))
}

fn starts_with_case_insensitive(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn strip_exe_suffix(name: &str) -> Option<&str> {
    for suffix in [".AppImage", ".bin"] {
        if name.len() > suffix.len()
            && name.is_char_boundary(name.len() - suffix.len())
            && name[name.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
        {
            return Some(&name[..name.len() - suffix.len()]);
        }
    }
    None
}

/// The parent PID from a `/proc/<pid>/stat` line (`self_identity.rs`
/// `parse_ppid_from_stat`); the command name may contain spaces and parentheses.
pub fn parse_ppid_from_stat(blob: &str) -> Option<u32> {
    let close = blob.rfind(')')?;
    let mut fields = blob[close + 1..].split_ascii_whitespace();
    let _state = fields.next()?;
    fields.next()?.parse::<u32>().ok()
}

/// The parent of `pid` now, from `/proc/<pid>/stat`.
pub fn proc_ppid(pid: u32) -> Option<u32> {
    parse_ppid_from_stat(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// The Flatpak app the process `pid` runs in: the `name` of the `[Application]` group of
/// its sandbox's `/.flatpak-info` (`/proc/<pid>/root/.flatpak-info`, which PipeWire reads
/// too); `None` outside a sandbox, or when it cannot be read (#1270).
pub fn flatpak_app_id(pid: u32) -> Option<String> {
    parse_flatpak_app_id(&fs::read_to_string(format!("/proc/{pid}/root/.flatpak-info")).ok()?)
}

/// The app id of a `.flatpak-info` file: `name` in the `[Application]` group, when it is a
/// well-formed app id (letters, digits, `_`, `-` and dots, at most 255 bytes).
pub fn parse_flatpak_app_id(info: &str) -> Option<String> {
    let mut in_application = false;
    for line in info.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_application = line == "[Application]";
            continue;
        }
        if !in_application {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "name" {
            continue;
        }
        let id = value.trim();
        let valid = !id.is_empty()
            && id.len() <= 255
            && id.contains('.')
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        return valid.then(|| id.to_owned());
    }
    None
}

/// Most parents [`cached_proc_ppid`] keeps before it starts over.
const PPID_CACHE_LIMIT: usize = 4096;

thread_local! {
    /// The parents read by [`cached_proc_ppid`] on this thread since [`clear_ppid_cache`].
    static PPID_CACHE: std::cell::RefCell<std::collections::HashMap<u32, Option<u32>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// [`proc_ppid`], read once per process until [`clear_ppid_cache`] (#225.2): a stream
/// session computes its links for every global, and each computation asks the ancestry of
/// every stream's processes, for the client's tree and for the rule's; their parents are
/// read from `/proc` once per computation instead of once per question.
pub fn cached_proc_ppid(pid: u32) -> Option<u32> {
    if let Some(parent) = PPID_CACHE.with(|cache| cache.borrow().get(&pid).copied()) {
        return parent;
    }
    let parent = proc_ppid(pid);
    PPID_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= PPID_CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(pid, parent);
    });
    parent
}

/// Forgets what [`cached_proc_ppid`] read on this thread: a process may have gone and its
/// id been reused since.
pub fn clear_ppid_cache() {
    PPID_CACHE.with(|cache| cache.borrow_mut().clear());
}

/// (pid, ppid) of every process in `/proc`.
fn proc_parent_table() -> Vec<(u32, u32)> {
    let Ok(dir) = fs::read_dir(Path::new("/proc")) else {
        return Vec::new();
    };
    dir.filter_map(|entry| {
        let pid = entry.ok()?.file_name().to_str()?.parse::<u32>().ok()?;
        Some((pid, proc_ppid(pid)?))
    })
    .collect()
}

/// Every descendant of `root` in a (pid, ppid) table, not `root` itself.
pub fn descendants(root: u32, table: &[(u32, u32)]) -> HashSet<u32> {
    let mut ours = HashSet::new();
    let mut frontier = vec![root];
    while let Some(parent) = frontier.pop() {
        for &(pid, ppid) in table {
            if ppid == parent && pid != root && ours.insert(pid) {
                frontier.push(pid);
            }
        }
    }
    ours
}

/// `pid` and its descendants now, from `/proc` (for [`AppMatch::Pid`](crate::AppMatch)).
pub fn process_tree(pid: u32) -> Vec<u32> {
    let mut out: Vec<u32> = descendants(pid, &proc_parent_table()).into_iter().collect();
    out.push(pid);
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(entries: &[(&str, &str)]) -> PropMap {
        entries
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    /// A process table: 4000 (the client) → 4001 → 4002; 4100 is unrelated.
    fn ppid_table(pid: u32) -> Option<u32> {
        match pid {
            4001 => Some(4000),
            4002 => Some(4001),
            4000 => Some(1),
            4100 => Some(1),
            _ => None,
        }
    }

    #[test]
    fn self_identity_excludes_own_tree_and_names() {
        let mut me = SelfIdentity::with_product_names().with_ancestry(4000, ppid_table);
        me.add_binary("fluxer");

        // Own PID, through either key; a descendant started later; not an unrelated one.
        assert!(me.matches(&node(&[("application.process.id", "4000")])));
        assert!(me.matches(&node(&[("pipewire.sec.pid", "4000")])));
        assert!(me.matches(&node(&[("application.process.id", "4002")])));
        assert!(!me.matches(&node(&[("application.process.id", "4100")])));
        assert!(!me.matches(&node(&[("application.process.id", "garbage")])));

        // Binary names, case-insensitively, also as display names.
        assert!(me.matches(&node(&[("application.process.binary", "Fluxer")])));
        assert!(me.matches(&node(&[("node.name", "fluxer")])));

        // The client's PipeWire name and the original's product names and prefixes.
        assert!(me.matches(&node(&[("application.name", CLIENT_APPLICATION_NAME)])));
        assert!(me.matches(&node(&[("application.name", "Fluxer Canary")])));
        assert!(me.matches(&node(&[("node.description", "fluxer-direct-capture-1-2")])));
        assert!(me.matches(&node(&[("node.nick", "Fluxer Screen Share Audio")])));

        // Other applications, including Electron ones, stay.
        for other in [
            "Firefox",
            "Electron",
            "pw-play",
            "Flux",
            "ALSA plug-in [mpv]",
        ] {
            assert!(
                !me.matches(&node(&[
                    ("application.name", other),
                    ("application.process.binary", other)
                ])),
                "{other}"
            );
        }
    }

    #[test]
    fn stat_parsing_and_tree_walk() {
        assert_eq!(
            parse_ppid_from_stat("123 (a (weird) name) S 45 123 123 0"),
            Some(45)
        );
        assert_eq!(parse_ppid_from_stat("garbage"), None);
        let table = [(2, 1), (3, 2), (4, 3), (5, 1), (6, 5)];
        let mut tree: Vec<_> = descendants(2, &table).into_iter().collect();
        tree.sort_unstable();
        assert_eq!(tree, vec![3, 4]);

        // On this machine: our own tree contains us, and our binary name is known.
        let me = SelfIdentity::for_process_tree(std::process::id());
        assert!(me.pids.contains(&std::process::id().to_string()));
        assert!(!me.binaries.is_empty());
        assert!(process_tree(std::process::id()).contains(&std::process::id()));
    }

    #[test]
    fn flatpak_info_gives_the_app_id() {
        let info = "[Application]\nname=org.example.FakePlayer\nruntime=runtime/org.freedesktop.Platform/x86_64/24.08\n\n[Instance]\ninstance-id=1234567890\nname=not.this.one\n";
        assert_eq!(
            parse_flatpak_app_id(info).as_deref(),
            Some("org.example.FakePlayer")
        );
        assert_eq!(
            parse_flatpak_app_id("[Instance]\nname=org.example.App\n"),
            None,
            "only the [Application] group"
        );
        assert_eq!(parse_flatpak_app_id("[Application]\nname=no dots\n"), None);
        assert_eq!(parse_flatpak_app_id("[Application]\nname=a.b/c\n"), None);
        assert_eq!(parse_flatpak_app_id(""), None);
        // This process runs in no sandbox.
        assert_eq!(flatpak_app_id(std::process::id()), None);
    }

    /// #225.2: a parent is read from `/proc` once until the cache is cleared, and the cached
    /// answer is `/proc`'s.
    #[test]
    fn cached_parents_match_proc_and_clear() {
        let me = std::process::id();
        clear_ppid_cache();
        assert_eq!(cached_proc_ppid(me), proc_ppid(me));
        assert_eq!(PPID_CACHE.with(|cache| cache.borrow().len()), 1);
        assert_eq!(cached_proc_ppid(me), proc_ppid(me));
        assert_eq!(
            PPID_CACHE.with(|cache| cache.borrow().len()),
            1,
            "read once"
        );
        // A process that does not exist is remembered as having no parent.
        assert_eq!(cached_proc_ppid(u32::MAX), None);
        clear_ppid_cache();
        assert_eq!(PPID_CACHE.with(|cache| cache.borrow().len()), 0);
    }

    #[test]
    fn self_identity_matches_new_and_old_names() {
        let me = SelfIdentity::with_product_names();
        for name in [
            "Flaxative",
            "flaxative",
            "FLAXATIVE",
            "Flaxative Stream Audio",
            "flaxative-stream-audio-1-2",
            "Flaxative_thing",
            "flaxative.voice",
            // Every old name stays excluded.
            "Fluxer",
            "fluxer",
            "Fluxer Canary",
            "Fluxer Native",
            "fluxer-native",
            "Fluxer Native Stream Audio",
            "fluxer-native-stream-audio-1-2",
        ] {
            for key in ["application.name", "node.name", "node.description"] {
                assert!(me.matches(&node(&[(key, name)])), "{key} = {name}");
            }
        }
        for other in ["Flax", "Flaxen Player", "flaxativeish", "Firefox"] {
            assert!(
                !me.matches(&node(&[("application.name", other)])),
                "{other}"
            );
        }
        // The running binary is recognised by its name (the packaged one is `flaxative`).
        let mut me = SelfIdentity::default();
        me.add_binary("flaxative");
        assert!(me.matches(&node(&[("application.process.binary", "flaxative")])));
    }

    #[test]
    fn capture_stream_announces_flaxative() {
        assert_eq!(CLIENT_APPLICATION_NAME, "Flaxative");
        assert_eq!(super::super::CAPTURE_STREAM_NAME, "flaxative-stream-audio");
        assert_eq!(super::super::SINK_DESCRIPTION, "Flaxative Stream Audio");
        let me = SelfIdentity::with_product_names();
        assert!(me.matches(&node(&[("application.name", CLIENT_APPLICATION_NAME)])));
    }
}
