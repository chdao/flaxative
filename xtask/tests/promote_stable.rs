//! Promoting a release to the stable channel (auto-update spec §3.4, decision 1):
//! `.forgejo/workflows/promote-stable.yaml` runs `tools/release/promote-stable.sh`, which
//! re-publishes an existing `native-<version>` release's manifest and Velopack feed file as the
//! stable feed of `update-feed`. Here the script runs in its dry-run mode
//! (`PROMOTE_DRY_RUN=<dir>`) against a copy of `xtask/tests/fixtures/release/promote/`, never
//! the API, with this build's `xtask` as the `check-manifest` it calls.
//!
//! The script tests need `bash` and `jq` (with coreutils) and do not run on Windows; the
//! workflow scan runs everywhere.

use std::fs;
use std::path::PathBuf;

/// The workspace root of the checkout the tests run in (see `ci_smoke.rs`).
fn workspace_root() -> PathBuf {
    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    manifest_dir
        .parent()
        .expect("xtask lives directly under the workspace root")
        .to_path_buf()
}

/// The keys one level below the line `header` (e.g. `on:`) of a YAML document, as written at
/// `indent` spaces, until the block ends. Comments and blank lines are skipped. A line scan,
/// not a YAML parser: enough for a workflow written in block style.
fn child_keys(lines: &[&str], header_at: usize) -> Vec<String> {
    let indent_of = |line: &str| line.len() - line.trim_start().len();
    let header_indent = indent_of(lines[header_at]);
    let mut keys = Vec::new();
    let mut child_indent = None;
    for line in &lines[header_at + 1..] {
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = indent_of(line);
        if indent <= header_indent {
            break;
        }
        let child = *child_indent.get_or_insert(indent);
        if indent == child {
            let key = trimmed.split(':').next().unwrap_or_default().trim();
            keys.push(key.to_owned());
        }
    }
    keys
}

#[test]
fn promote_workflow_is_dispatch_only() {
    let workflows = workspace_root().join(".forgejo/workflows");
    let text = fs::read_to_string(workflows.join("promote-stable.yaml"))
        .expect("read promote-stable.yaml");
    let lines: Vec<&str> = text.lines().collect();

    let top_level: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.trim_end() == "on:" || line.starts_with("on:"))
        .map(|(at, _)| at)
        .collect();
    assert_eq!(top_level.len(), 1, "one top-level `on:`");
    let on = top_level[0];
    assert_eq!(
        lines[on].trim_end(),
        "on:",
        "`on:` is a block, not an inline list"
    );
    assert_eq!(
        child_keys(&lines, on),
        vec!["workflow_dispatch"],
        "promote-stable.yaml is started by hand only (update §3.4)"
    );
    let dispatch = (on + 1..lines.len())
        .find(|&at| lines[at].trim_start().starts_with("workflow_dispatch:"))
        .expect("workflow_dispatch block");
    assert_eq!(child_keys(&lines, dispatch), vec!["inputs"]);
    let inputs = (dispatch + 1..lines.len())
        .find(|&at| lines[at].trim_start().starts_with("inputs:"))
        .expect("inputs block");
    assert_eq!(child_keys(&lines, inputs), vec!["version", "force"]);
    for (at, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            continue;
        }
        for trigger in ["push:", "schedule:", "workflow_call:", "pull_request"] {
            assert!(
                !trimmed.starts_with(trigger),
                "promote-stable.yaml:{}: no `{trigger}` trigger: {line}",
                at + 1
            );
        }
    }
    // `force` is a string input, "false" by default.
    let force = (inputs + 1..lines.len())
        .find(|&at| lines[at].trim_start() == "force:")
        .expect("force input");
    let force_block: Vec<&str> = lines[force + 1..]
        .iter()
        .take_while(|line| line.trim().is_empty() || line.len() - line.trim_start().len() > 6)
        .copied()
        .collect();
    assert!(
        force_block
            .iter()
            .any(|line| line.trim() == "default: \"false\""),
        "{force_block:?}"
    );

    // No other workflow calls it or runs the script.
    for entry in fs::read_dir(&workflows).expect("list workflows") {
        let path = entry.expect("entry").path();
        if path
            .file_name()
            .is_some_and(|name| name == "promote-stable.yaml")
        {
            continue;
        }
        let other = fs::read_to_string(&path).expect("read a workflow");
        for (at, line) in other.lines().enumerate() {
            if line.trim_start().starts_with('#') {
                continue;
            }
            for name in ["promote-stable.yaml", "promote-stable.sh"] {
                assert!(
                    !line.contains(name),
                    "{}:{}: only a hand dispatch runs {name}: {line}",
                    path.display(),
                    at + 1
                );
            }
        }
    }
}

#[cfg(not(windows))]
mod dry_run {
    //! `promote-stable.sh` in dry-run mode, with the system's `bash` and `jq`.

    use std::collections::BTreeMap;
    use std::path::Path;
    use std::process::{Command, Output};

    use fluxer_proto::update::{Channel, ReleaseVersion, parse_manifest};
    use url::Url;

    use super::*;

    const SERVER: &str = "https://git.forked.io";
    const REPO: &str = "charles/fluxer-native";
    /// The published fixture release.
    const VERSION: &str = "2026.1113.412";
    const NUPKG: &str = "Flaxative-2026.1113.412-nightly-full.nupkg";
    const NEWER: &str = "2026.1114.1";

    fn tool(program: &str) -> Command {
        let found = Command::new(program)
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success());
        assert!(
            found,
            "`{program}` must be on PATH for the promote-stable tests \
             (Debian/Ubuntu: `apt-get install {program}`)"
        );
        Command::new(program)
    }

    fn json(bytes: &[u8]) -> serde_json::Value {
        serde_json::from_slice(bytes).expect("JSON")
    }

    fn copy_tree(from: &Path, to: &Path) {
        fs::create_dir_all(to).expect("create a directory");
        for entry in fs::read_dir(from).expect("read a fixture directory") {
            let entry = entry.expect("entry");
            let target = to.join(entry.file_name());
            if entry.file_type().expect("file type").is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), &target).expect("copy a fixture");
            }
        }
    }

    /// A scratch copy of the fake releases; `update-feed/` in it is the dry-run feed release.
    struct Releases {
        _scratch: tempfile::TempDir,
        root: PathBuf,
    }

    impl Releases {
        fn new() -> Self {
            let scratch = tempfile::tempdir().expect("scratch directory");
            let root = scratch.path().join("releases");
            copy_tree(
                &workspace_root().join("xtask/tests/fixtures/release/promote"),
                &root,
            );
            Self {
                _scratch: scratch,
                root,
            }
        }

        fn release(&self, version: &str) -> PathBuf {
            self.root.join(format!("native-{version}"))
        }

        fn feed(&self) -> PathBuf {
            self.root.join("update-feed")
        }

        /// The release's `latest.json` as `channel` at `version` (only `.channel` and
        /// `.version` differ), as a feed file.
        fn manifest_bytes(&self, channel: &str, version: &str) -> Vec<u8> {
            let mut value = json(&fs::read(self.release(VERSION).join("latest.json")).unwrap());
            value["channel"] = channel.into();
            value["version"] = version.into();
            serde_json::to_vec_pretty(&value).unwrap()
        }

        fn put(&self, name: &str, bytes: &[u8]) {
            fs::create_dir_all(self.feed()).expect("create the feed");
            fs::write(self.feed().join(name), bytes).expect("write a feed file");
        }

        /// Seeds the feed with `<channel>.json` serving `version`.
        fn seed(&self, channel: &str, version: &str) {
            self.put(
                &format!("{channel}.json"),
                &self.manifest_bytes(channel, version),
            );
        }

        fn served_version(&self, channel: &str) -> Option<String> {
            let bytes = fs::read(self.feed().join(format!("{channel}.json"))).ok()?;
            json(&bytes)["version"].as_str().map(str::to_owned)
        }

        fn snapshot(&self) -> BTreeMap<String, Vec<u8>> {
            let Ok(entries) = fs::read_dir(self.feed()) else {
                return BTreeMap::new();
            };
            entries
                .map(|entry| {
                    let entry = entry.expect("entry");
                    (
                        entry.file_name().to_string_lossy().into_owned(),
                        fs::read(entry.path()).expect("read a feed file"),
                    )
                })
                .collect()
        }

        fn body(&self, version: &str) -> String {
            fs::read_to_string(self.release(version).join(".body")).unwrap_or_default()
        }

        /// `promote-stable.sh <version> [--force]` in dry-run mode.
        fn command(&self, version: &str, force: bool) -> Command {
            let mut cmd = tool("bash");
            cmd.arg(workspace_root().join("tools/release/promote-stable.sh"))
                .arg(version);
            if force {
                cmd.arg("--force");
            }
            cmd.env("PROMOTE_DRY_RUN", &self.root)
                .env("XTASK_BIN", env!("CARGO_BIN_EXE_xtask"))
                .env("GITHUB_SERVER_URL", SERVER)
                .env("GITHUB_REPOSITORY", REPO)
                .env_remove("GITHUB_TOKEN")
                .env_remove("FEED_DRY_RUN")
                .env_remove("FEED_FORCE")
                .env_remove("FEED_REQUIRE_NEWER")
                .env_remove("FEED_DRY_RUN_FAIL_FETCH")
                .current_dir(self._scratch.path());
            cmd
        }

        fn promote(&self, version: &str, force: bool) -> Output {
            self.command(version, force)
                .output()
                .expect("run promote-stable.sh")
        }
    }

    fn log(output: &Output) -> String {
        format!(
            "status {}\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    }

    fn success(output: &Output) -> String {
        assert!(output.status.success(), "{}", log(output));
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn feed_url(channel: &str) -> Url {
        Url::parse(&format!(
            "{SERVER}/{REPO}/releases/download/update-feed/{channel}.json"
        ))
        .unwrap()
    }

    #[test]
    fn check_manifest_cli_prints_the_version_or_the_error() {
        let releases = Releases::new();
        let file = releases.root.join("stable.json");
        fs::write(&file, releases.manifest_bytes("stable", VERSION)).unwrap();
        let base = format!("{SERVER}/{REPO}/releases/download/update-feed");
        let run = |channel: &str| {
            Command::new(env!("CARGO_BIN_EXE_xtask"))
                .arg("check-manifest")
                .arg(&file)
                .args(["--channel", channel, "--feed-base", &base])
                .output()
                .expect("run xtask check-manifest")
        };
        let ok = run("stable");
        assert_eq!(success(&ok).trim(), VERSION);
        let mismatch = run("nightly");
        assert!(!mismatch.status.success(), "{}", log(&mismatch));
        assert!(
            String::from_utf8_lossy(&mismatch.stderr).contains("another channel"),
            "{}",
            log(&mismatch)
        );
    }

    #[test]
    fn promote_publishes_the_releases_manifest_as_stable() {
        let releases = Releases::new();
        let output = releases.promote(VERSION, false);
        let out = success(&output);
        let published = fs::read(releases.feed().join("stable.json")).expect("stable.json");
        let original = fs::read(releases.release(VERSION).join("latest.json")).unwrap();
        let (mut published_value, original_value) = (json(&published), json(&original));
        assert_eq!(published_value["channel"], "stable");
        assert_eq!(original_value["channel"], "nightly");
        published_value["channel"] = "nightly".into();
        assert_eq!(
            published_value, original_value,
            ".channel is the only changed field"
        );
        let manifest = parse_manifest(&published, &feed_url("stable"), Channel::Stable)
            .expect("the client reads the stable feed");
        assert_eq!(manifest.version, VERSION.parse::<ReleaseVersion>().unwrap());
        for asset in manifest.assets.values() {
            assert!(
                asset.url.as_str().starts_with(&format!(
                    "{SERVER}/{REPO}/releases/download/native-{VERSION}/"
                )),
                "{}",
                asset.url
            );
        }
        assert!(
            out.contains(&format!("stable now serves {VERSION}")),
            "{out}"
        );
        // The release's body records the promotion; nothing else of the release changes.
        let body = releases.body(VERSION);
        let last = body.lines().last().unwrap_or_default();
        let date = last
            .strip_prefix("Promoted to stable on ")
            .and_then(|rest| rest.strip_suffix('.'))
            .unwrap_or_else(|| panic!("{body:?}"));
        let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
        let parts: Vec<&str> = date.split('-').collect();
        assert!(
            parts.len() == 3 && parts.iter().all(|p| digits(p)) && parts[0].len() == 4,
            "a UTC date YYYY-MM-DD: {body:?}"
        );
        assert!(
            body.starts_with("Built by CI from textchat (run 412)."),
            "{body:?}"
        );
        assert_eq!(
            fs::read(releases.release(VERSION).join("latest.json")).unwrap(),
            original,
            "the release's own latest.json is untouched"
        );
    }

    #[test]
    fn promote_publishes_the_velopack_feed_as_releases_stable_json() {
        let releases = Releases::new();
        let output = releases.promote(VERSION, false);
        let out = success(&output);
        let files = releases.snapshot();
        assert_eq!(
            files.keys().map(String::as_str).collect::<Vec<_>>(),
            vec![NUPKG, "releases.stable.json", "stable.json"],
            "{out}"
        );
        assert_eq!(
            files["releases.stable.json"],
            fs::read(releases.release(VERSION).join("releases.nightly.json")).unwrap(),
            "the release's Velopack feed file, as the stable one"
        );
        assert_eq!(
            files[NUPKG],
            fs::read(releases.release(VERSION).join(NUPKG)).unwrap()
        );
        let position = |needle: &str| {
            out.find(needle)
                .unwrap_or_else(|| panic!("`{needle}` not in the log:\n{out}"))
        };
        assert!(
            position(&format!("upload {NUPKG}")) < position("upload releases.stable.json.next")
        );
        assert!(position("rename releases.stable.json.next") < position("upload stable.json.next"));
    }

    #[test]
    fn promote_refuses_an_older_or_equal_version_without_force() {
        for served in [VERSION, NEWER, "2027.0101.0"] {
            let releases = Releases::new();
            releases.seed("stable", served);
            let before = releases.snapshot();
            let body = releases.body(VERSION);
            let output = releases.promote(VERSION, false);
            assert!(!output.status.success(), "{served}: {}", log(&output));
            let err = String::from_utf8_lossy(&output.stderr);
            assert!(
                err.contains(&format!(
                    "stable already serves {served}; dispatch with force=true to move it back"
                )),
                "{served}: {}",
                log(&output)
            );
            assert_eq!(
                releases.snapshot(),
                before,
                "{served}: the feed is unchanged"
            );
            assert_eq!(
                releases.body(VERSION),
                body,
                "{served}: not marked promoted"
            );
        }
        // An older stable moves forward without force.
        let releases = Releases::new();
        releases.seed("stable", "2026.1101.7");
        success(&releases.promote(VERSION, false));
        assert_eq!(releases.served_version("stable").as_deref(), Some(VERSION));
    }

    #[test]
    fn promote_with_force_moves_stable_back() {
        let releases = Releases::new();
        releases.seed("stable", NEWER);
        let out = success(&releases.promote(VERSION, true));
        assert_eq!(releases.served_version("stable").as_deref(), Some(VERSION));
        assert!(releases.feed().join("releases.stable.json").is_file());
        assert!(out.contains("FEED_FORCE=1"), "{out}");
    }

    #[test]
    fn promote_refuses_a_missing_or_draft_release() {
        for (version, why) in [
            ("2026.1113.499", "no release native-2026.1113.499"),
            ("2026.1113.413", "is a draft"),
            ("2026.1113", "YYYY.MMDD.N"),
            ("0.0.0-dev+abc", "YYYY.MMDD.N"),
            ("2026.1113.412/../x", "YYYY.MMDD.N"),
        ] {
            let releases = Releases::new();
            let output = releases.promote(version, false);
            assert!(!output.status.success(), "{version}: {}", log(&output));
            assert!(
                String::from_utf8_lossy(&output.stderr).contains(why),
                "{version}: {}",
                log(&output)
            );
            assert!(!releases.feed().exists(), "{version}: no feed is created");
        }
        // Bad arguments.
        let releases = Releases::new();
        let mut cmd = releases.command(VERSION, false);
        cmd.arg("--forcefully");
        assert!(!cmd.output().unwrap().status.success());
        assert!(!releases.feed().exists());
    }

    #[test]
    fn promote_refuses_a_release_without_latest_json() {
        let releases = Releases::new();
        let output = releases.promote("2026.1113.411", false);
        assert!(!output.status.success(), "{}", log(&output));
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("has no latest.json"),
            "{}",
            log(&output)
        );
        assert!(!releases.feed().exists());

        // A latest.json of another version is refused too.
        let releases = Releases::new();
        fs::write(
            releases.release(VERSION).join("latest.json"),
            releases.manifest_bytes("nightly", NEWER),
        )
        .unwrap();
        let output = releases.promote(VERSION, false);
        assert!(!output.status.success(), "{}", log(&output));
        assert!(!releases.feed().exists());

        // So is one the client would refuse (here: a channel jq cannot set on a non-object).
        let releases = Releases::new();
        fs::write(releases.release(VERSION).join("latest.json"), b"[1, 2]").unwrap();
        let output = releases.promote(VERSION, false);
        assert!(!output.status.success(), "{}", log(&output));
        assert!(!releases.feed().exists());
    }

    #[test]
    fn promote_refuses_a_manifest_the_client_would_refuse() {
        // An asset URL on another origin passes jq but not `check-manifest`.
        let releases = Releases::new();
        let mut value = json(&fs::read(releases.release(VERSION).join("latest.json")).unwrap());
        value["assets"]["linux-x86_64"]["url"] = "https://example.com/x.AppImage".into();
        fs::write(
            releases.release(VERSION).join("latest.json"),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        let output = releases.promote(VERSION, false);
        assert!(!output.status.success(), "{}", log(&output));
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("check-manifest"),
            "{}",
            log(&output)
        );
        assert!(!releases.feed().exists());
    }

    #[test]
    fn promote_stops_before_any_swap_when_the_nupkg_is_missing() {
        for missing in [NUPKG, "releases.nightly.json"] {
            let releases = Releases::new();
            releases.seed("stable", "2026.1101.7");
            let before = releases.snapshot();
            fs::remove_file(releases.release(VERSION).join(missing)).unwrap();
            let output = releases.promote(VERSION, false);
            assert!(!output.status.success(), "{missing}: {}", log(&output));
            assert!(
                String::from_utf8_lossy(&output.stderr).contains(missing),
                "{missing}: {}",
                log(&output)
            );
            assert_eq!(
                releases.snapshot(),
                before,
                "{missing}: no feed file changes"
            );
            assert!(!releases.body(VERSION).contains("Promoted"));
        }
    }

    #[test]
    fn promote_says_stable_moved_when_only_the_body_note_fails() {
        // Step 5 runs after the feed swap: if the body PATCH fails, stable has already moved and
        // a rerun without force would refuse ("stable already serves"). The error says so.
        let releases = Releases::new();
        let body = releases.release(VERSION).join(".body");
        fs::remove_file(&body).unwrap();
        fs::create_dir(&body).unwrap();
        let output = releases.promote(VERSION, false);
        assert!(!output.status.success(), "{}", log(&output));
        assert_eq!(releases.served_version("stable").as_deref(), Some(VERSION));
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            err.contains(&format!("stable now serves {VERSION}"))
                && err.contains("add the line by hand")
                && err.contains("do not rerun"),
            "{}",
            log(&output)
        );
    }

    #[test]
    fn promote_never_touches_the_nightly_feed() {
        let releases = Releases::new();
        let nightly_package = "Flaxative-2026.1114.2-nightly-full.nupkg";
        let nightly_feed =
            fs::read_to_string(releases.release(VERSION).join("releases.nightly.json"))
                .unwrap()
                .replace(NUPKG, nightly_package)
                .replace("\"2026.1113.412\"", "\"2026.1114.2\"");
        releases.seed("nightly", "2026.1114.2");
        releases.put("releases.nightly.json", nightly_feed.as_bytes());
        releases.put(nightly_package, b"nightly package");
        let before = releases.snapshot();
        success(&releases.promote(VERSION, false));
        let after = releases.snapshot();
        for name in ["nightly.json", "releases.nightly.json", nightly_package] {
            assert_eq!(after.get(name), before.get(name), "{name} is untouched");
        }
        assert_eq!(releases.served_version("stable").as_deref(), Some(VERSION));
    }

    #[test]
    fn promote_keeps_packages_referenced_by_nightly_when_pruning() {
        let releases = Releases::new();
        // Nightly serves a newer package; stable an older one, about to be replaced.
        let nightly_package = "Flaxative-2026.1114.2-nightly-full.nupkg";
        let old_stable_package = "Flaxative-2026.1101.7-nightly-full.nupkg";
        let feed_file = |package: &str, version: &str| {
            fs::read_to_string(releases.release(VERSION).join("releases.nightly.json"))
                .unwrap()
                .replace(NUPKG, package)
                .replace("\"2026.1113.412\"", &format!("\"{version}\""))
        };
        releases.seed("nightly", "2026.1114.2");
        releases.put(
            "releases.nightly.json",
            feed_file(nightly_package, "2026.1114.2").as_bytes(),
        );
        releases.put(nightly_package, b"nightly package");
        releases.seed("stable", "2026.1101.7");
        releases.put(
            "releases.stable.json",
            feed_file(old_stable_package, "2026.1101.7").as_bytes(),
        );
        releases.put(old_stable_package, b"old stable package");
        releases.put("Flaxative-2026.1112.3-nightly-full.nupkg", b"orphan");

        let out = success(&releases.promote(VERSION, false));
        let files = releases.snapshot();
        assert!(files.contains_key(nightly_package), "{out}");
        assert!(files.contains_key(NUPKG), "{out}");
        assert!(!files.contains_key(old_stable_package), "{out}");
        assert!(
            !files.contains_key("Flaxative-2026.1112.3-nightly-full.nupkg"),
            "{out}"
        );
    }

    #[test]
    fn token_is_never_echoed() {
        const SENTINEL: &str = "sentinel-token-5f2c9e";
        // Dry run, traced line by line.
        let releases = Releases::new();
        let cmd = releases.command(VERSION, false);
        let script = workspace_root().join("tools/release/promote-stable.sh");
        let mut traced = tool("bash");
        traced.arg("-x").arg(&script).arg(VERSION);
        for (key, value) in cmd.get_envs() {
            match value {
                Some(value) => traced.env(key, value),
                None => traced.env_remove(key),
            };
        }
        traced.env("GITHUB_TOKEN", SENTINEL);
        let output = traced.output().expect("run promote-stable.sh");
        let all = log(&output);
        assert!(output.status.success(), "{all}");
        assert!(!all.contains(SENTINEL), "{all}");

        // Against the API (a closed loopback port: nothing answers), traced, failing early.
        let mut api = tool("bash");
        api.arg("-x")
            .arg(&script)
            .arg(VERSION)
            .env_remove("PROMOTE_DRY_RUN")
            .env_remove("FEED_DRY_RUN")
            .env("XTASK_BIN", env!("CARGO_BIN_EXE_xtask"))
            .env("GITHUB_SERVER_URL", "http://127.0.0.1:9")
            .env("GITHUB_REPOSITORY", REPO)
            .env("GITHUB_TOKEN", SENTINEL);
        let output = api.output().expect("run promote-stable.sh");
        let all = log(&output);
        assert!(!output.status.success(), "{all}");
        assert!(!all.contains(SENTINEL), "{all}");
    }
}
