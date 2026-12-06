//! The release side of the auto-update (auto-update spec §3.2–§3.5): `tools/release/manifest.jq`
//! builds the channel manifest from the two asset fragments `cargo xtask package` writes, and
//! `tools/release/feed-swap.sh` moves a channel feed of the `update-feed` release, here in its
//! dry-run mode (`FEED_DRY_RUN=<dir>`) against a scratch directory, never the API.
//!
//! The jq and shell tests need `jq` and `bash` (with coreutils); the Linux CI job installs `jq`.
//! They do not run on Windows, whose runner has neither; the workflow scans run everywhere.

use std::fs;
use std::path::PathBuf;
#[cfg(not(windows))]
use std::process::{Command, Output};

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

#[cfg(not(windows))]
fn fixtures() -> PathBuf {
    workspace_root().join("xtask/tests/fixtures/release")
}

#[cfg(not(windows))]
/// The release versions of Text chat 69's ordering test (`ORDER_TABLE` in
/// `crates/fluxer-proto/tests/update.rs`), read from that file so both tests use one table.
fn order_table() -> Vec<String> {
    let path = workspace_root().join("crates/fluxer-proto/tests/update.rs");
    let source = fs::read_to_string(&path).expect("read fluxer-proto's update test");
    let start = source
        .find("pub const ORDER_TABLE: &[&str] = &[")
        .expect("fluxer-proto's update test defines ORDER_TABLE");
    let body = &source[start..];
    let body = &body[..body.find("];").expect("ORDER_TABLE ends")];
    let table: Vec<String> = body
        .split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect();
    assert!(table.len() >= 5, "ORDER_TABLE has entries: {table:?}");
    table
}

/// The steps of the workflow `text` (`- name:` blocks of its jobs) whose name contains one of
/// `words`, as (name, block) pairs.
fn steps_named<'a>(text: &'a str, words: &[&str]) -> Vec<(String, String)> {
    let lines: Vec<&'a str> = text.lines().collect();
    let mut steps = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        let Some(name) = line.trim_start().strip_prefix("- name:") else {
            at += 1;
            continue;
        };
        let indent = line.len() - line.trim_start().len();
        let mut end = at + 1;
        while end < lines.len() {
            let next = lines[end];
            let next_indent = next.len() - next.trim_start().len();
            if !next.trim().is_empty() && next_indent <= indent {
                break;
            }
            end += 1;
        }
        let name = name.trim().to_owned();
        if words.iter().any(|word| name.contains(word)) {
            steps.push((name, lines[at..end].join("\n")));
        }
        at = end;
    }
    steps
}

/// The lines of `text` that are not comments.
fn code_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim_start().starts_with('#'))
}

#[test]
fn release_workflow_never_names_a_package_file_in_the_feed_steps() {
    let path = workspace_root().join(".forgejo/workflows/release.yaml");
    let text = fs::read_to_string(&path).expect("read release.yaml");
    let steps = steps_named(&text, &["latest.json", "update feed"]);
    assert!(
        steps.len() >= 2,
        "release.yaml should have a step building latest.json and one moving the update feed: {:?}",
        steps.iter().map(|(name, _)| name).collect::<Vec<_>>()
    );
    for (name, block) in steps {
        for (number, line) in code_lines(&block) {
            for product in ["Fluxer-Native", "Flaxative"] {
                assert!(
                    !line.contains(product),
                    "release.yaml step `{name}`, line {}: the feed steps take every file name \
                     from the fragments and the feed file, never `{product}`: {line}",
                    number + 1
                );
            }
        }
    }
}

#[test]
fn no_ci_workflow_writes_the_stable_feed() {
    for file in ["ci.yaml", "release.yaml"] {
        let path = workspace_root().join(".forgejo/workflows").join(file);
        let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {file}: {e}"));
        for (number, line) in text.lines().enumerate() {
            for forbidden in ["stable.json", "releases.stable.json", "feed-swap.sh stable"] {
                assert!(
                    !line.contains(forbidden),
                    "{file}:{}: only promote-stable.yaml moves the stable feed (update §0, \
                     decision 1): {line}",
                    number + 1
                );
            }
        }
    }
}

#[cfg(not(windows))]
mod jq {
    //! `manifest.jq`, `changelog.jq`, `changelog-history.sh` and `feed-swap.sh`, run with the system's `jq` and `bash`.

    use std::collections::BTreeMap;

    use fluxer_proto::update::{AssetKind, Channel, PlatformKey, ReleaseVersion, parse_manifest};
    use url::Url;

    use super::*;

    const SERVER: &str = "https://git.forked.io";
    const REPO: &str = "charles/fluxer-native";
    const COMMIT: &str = "5817ae6c0d4b2f9a1e3c7d8b6a5f4e3d2c1b0a99";
    /// The version of the Windows fixture's Velopack package.
    const VERSION: &str = "2026.1113.412";
    const NUPKG: &str = "Flaxative-2026.1113.412-nightly-full.nupkg";

    fn tool(program: &str) -> Command {
        let found = Command::new(program)
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success());
        assert!(
            found,
            "`{program}` must be on PATH for the release manifest tests \
             (Debian/Ubuntu: `apt-get install {program}`)"
        );
        Command::new(program)
    }

    fn release_tool(name: &str) -> PathBuf {
        workspace_root().join("tools/release").join(name)
    }

    fn fixture(name: &str) -> String {
        fs::read_to_string(fixtures().join(name))
            .unwrap_or_else(|e| panic!("read fixture {name}: {e}"))
    }

    fn success(what: &str, output: Output) -> String {
        assert!(
            output.status.success(),
            "{what} failed ({}):\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("UTF-8 output")
    }

    /// `jq -n -f manifest.jq` with the fixture fragments, for `version` on `channel`.
    fn manifest(version: &str, channel: &str) -> String {
        let output = tool("jq")
            .arg("-n")
            .arg("-f")
            .arg(release_tool("manifest.jq"))
            .args(["--argjson", "linux", fixture("linux.asset.json").trim()])
            .args(["--argjson", "windows", fixture("windows.asset.json").trim()])
            .args(["--arg", "version", version])
            .args(["--arg", "channel", channel])
            .args(["--arg", "commit", COMMIT])
            .args(["--arg", "branch", "textchat"])
            .args(["--arg", "server", SERVER])
            .args(["--arg", "repo", REPO])
            .args(["--arg", "now", "2026-11-13T18:02:11Z"])
            .output()
            .expect("run jq");
        success("manifest.jq", output)
    }

    fn feed_url(channel: &str) -> Url {
        Url::parse(&format!(
            "{SERVER}/{REPO}/releases/download/update-feed/{channel}.json"
        ))
        .expect("feed URL")
    }

    fn json(text: &str) -> serde_json::Value {
        serde_json::from_str(text).expect("JSON")
    }

    #[test]
    fn manifest_jq_output_parses_with_fluxer_proto() {
        let text = manifest(VERSION, "nightly");
        let parsed = parse_manifest(text.as_bytes(), &feed_url("nightly"), Channel::Nightly)
            .expect("the manifest manifest.jq writes is valid");
        assert_eq!(parsed.schema, 1);
        assert_eq!(parsed.channel, Channel::Nightly);
        assert_eq!(parsed.version, VERSION.parse::<ReleaseVersion>().unwrap());
        assert_eq!(parsed.commit, COMMIT);
        assert_eq!(parsed.branch.as_deref(), Some("textchat"));
        assert_eq!(parsed.published_at, "2026-11-13T18:02:11Z");
        assert_eq!(parsed.minimum_version, None);
        let linux = parsed
            .asset_for(&PlatformKey::LinuxX86_64)
            .expect("a Linux asset");
        assert_eq!(linux.kind, AssetKind::AppImage);
        assert_eq!(linux.size, 187_654_321);
        assert_eq!(linux.name, "Flaxative-2026.1113.412-linux-x86_64.AppImage");
        let windows = parsed
            .asset_for(&PlatformKey::WindowsX86_64)
            .expect("a Windows asset");
        assert_eq!(windows.kind, AssetKind::Velopack);
        assert_eq!(windows.name, "Flaxative-2026.1113.412-win-x64-Setup.exe");

        // The stable channel (a future dedicated stable build) parses for the stable feed.
        let stable = manifest(VERSION, "stable");
        parse_manifest(stable.as_bytes(), &feed_url("stable"), Channel::Stable)
            .expect("a stable manifest");
        assert!(
            parse_manifest(stable.as_bytes(), &feed_url("nightly"), Channel::Nightly).is_err(),
            "a stable manifest is not a nightly feed"
        );
    }

    #[test]
    fn manifest_urls_point_at_the_versioned_release() {
        let value = json(&manifest(VERSION, "nightly"));
        let release = format!("{SERVER}/{REPO}/releases/download/native-{VERSION}/");
        for platform in ["linux-x86_64", "windows-x86_64"] {
            let asset = &value["assets"][platform];
            let url = asset["url"].as_str().expect("an asset URL");
            assert_eq!(
                url,
                format!("{release}{}", asset["name"].as_str().unwrap()),
                "{platform}"
            );
            assert!(!url.contains("/download/nightly/"), "{url}");
        }
        assert_eq!(
            value["notes_url"],
            format!("{SERVER}/{REPO}/releases/tag/native-{VERSION}")
        );
        // A trailing slash on the server URL does not double the separator.
        let output = tool("jq")
            .arg("-n")
            .arg("-f")
            .arg(release_tool("manifest.jq"))
            .args(["--argjson", "linux", fixture("linux.asset.json").trim()])
            .args(["--argjson", "windows", fixture("windows.asset.json").trim()])
            .args(["--arg", "version", VERSION, "--arg", "channel", "nightly"])
            .args(["--arg", "commit", COMMIT, "--arg", "branch", ""])
            .args(["--arg", "server", "https://git.forked.io/"])
            .args([
                "--arg",
                "repo",
                REPO,
                "--arg",
                "now",
                "2026-11-13T18:02:11Z",
            ])
            .output()
            .expect("run jq");
        let value = json(&success("manifest.jq", output));
        assert!(
            value["assets"]["linux-x86_64"]["url"]
                .as_str()
                .unwrap()
                .starts_with(&release)
        );
        assert_eq!(value["branch"], serde_json::Value::Null, "empty branch");
    }

    /// The Flaxative Preview's manifest (preview.yaml, `--arg release_prefix preview-`) points
    /// at its own release `preview-<version>`; no other prefix is accepted.
    #[test]
    fn manifest_urls_point_at_the_preview_release() {
        let run = |prefix: &str| {
            tool("jq")
                .arg("-n")
                .arg("-f")
                .arg(release_tool("manifest.jq"))
                .args(["--argjson", "linux", fixture("linux.asset.json").trim()])
                .args(["--argjson", "windows", fixture("windows.asset.json").trim()])
                .args(["--arg", "version", VERSION, "--arg", "channel", "nightly"])
                .args([
                    "--arg",
                    "commit",
                    COMMIT,
                    "--arg",
                    "branch",
                    "multi-instance",
                ])
                .args(["--arg", "server", SERVER, "--arg", "repo", REPO])
                .args(["--arg", "now", "2026-11-24T18:02:11Z"])
                .args(["--arg", "release_prefix", prefix])
                .output()
                .expect("run jq")
        };
        let value = json(&success("manifest.jq", run("preview-")));
        let release = format!("{SERVER}/{REPO}/releases/download/preview-{VERSION}/");
        for platform in ["linux-x86_64", "windows-x86_64"] {
            let url = value["assets"][platform]["url"].as_str().expect("a URL");
            assert!(url.starts_with(&release), "{url}");
        }
        assert_eq!(
            value["notes_url"],
            format!("{SERVER}/{REPO}/releases/tag/preview-{VERSION}")
        );
        let preview_feed = Url::parse(&format!(
            "{SERVER}/{REPO}/releases/download/update-feed-preview/nightly.json"
        ))
        .expect("feed URL");
        parse_manifest(
            serde_json::to_string(&value).unwrap().as_bytes(),
            &preview_feed,
            Channel::Nightly,
        )
        .expect("the Preview's manifest is valid for its own feed");
        for bad in ["nightly", "update-feed", ""] {
            assert!(!run(bad).status.success(), "prefix {bad:?} must be refused");
        }
    }

    #[test]
    fn manifest_keeps_the_velopack_object() {
        let value = json(&manifest(VERSION, "nightly"));
        let fragment = json(&fixture("windows.asset.json"));
        assert_eq!(
            value["assets"]["windows-x86_64"]["velopack"],
            fragment["velopack"]
        );
        assert_eq!(
            value["assets"]["linux-x86_64"].get("velopack"),
            None,
            "only the Velopack asset has the object"
        );
        assert_eq!(
            value["assets"]["windows-x86_64"]["sha256"],
            fragment["sha256"]
        );
    }

    #[test]
    fn manifest_jq_refuses_a_bad_version_or_fragment() {
        let run = |version: &str, linux: &str| {
            tool("jq")
                .arg("-n")
                .arg("-f")
                .arg(release_tool("manifest.jq"))
                .args(["--argjson", "linux", linux])
                .args(["--argjson", "windows", fixture("windows.asset.json").trim()])
                .args(["--arg", "version", version, "--arg", "channel", "nightly"])
                .args(["--arg", "commit", COMMIT, "--arg", "branch", "main"])
                .args(["--arg", "server", SERVER, "--arg", "repo", REPO])
                .args(["--arg", "now", "2026-11-13T18:02:11Z"])
                .output()
                .expect("run jq")
        };
        let linux = fixture("linux.asset.json");
        assert!(!run("0.0.0-dev+abc", linux.trim()).status.success());
        assert!(!run("2026.1113", linux.trim()).status.success());
        assert!(
            !run(VERSION, r#"{"platform":"linux-x86_64"}"#)
                .status
                .success()
        );
        assert!(
            !run(
                VERSION,
                &linux.replace("Flaxative-2026", "../Flaxative-2026")
            )
            .status
            .success(),
            "a name with a path is refused"
        );
    }

    #[test]
    fn version_key_orders_like_release_version() {
        let script = fs::read_to_string(release_tool("manifest.jq")).expect("read manifest.jq");
        let def = script
            .lines()
            .find(|line| line.starts_with("def version_key:"))
            .expect("manifest.jq defines version_key");
        let table = order_table();
        for a in &table {
            for b in &table {
                let output = tool("jq")
                    .arg("-n")
                    .args(["--arg", "a", a, "--arg", "b", b])
                    .arg(format!(
                        "{def} ($a | version_key) as $x | ($b | version_key) as $y | \
                         if $x < $y then -1 elif $x == $y then 0 else 1 end"
                    ))
                    .output()
                    .expect("run jq");
                let jq: i32 = success("jq", output).trim().parse().expect("a number");
                let (x, y): (ReleaseVersion, ReleaseVersion) =
                    (a.parse().unwrap(), b.parse().unwrap());
                assert_eq!(jq, x.cmp(&y) as i32, "{a} vs {b}");
            }
        }
    }

    /// A scratch feed directory (the dry-run "release") and a package directory holding the
    /// fixture `.nupkg` and Velopack feed files.
    struct Feed {
        _scratch: tempfile::TempDir,
        dir: PathBuf,
        packages: PathBuf,
        work: PathBuf,
    }

    impl Feed {
        fn new() -> Self {
            let scratch = tempfile::tempdir().expect("scratch directory");
            let dir = scratch.path().join("update-feed");
            let packages = scratch.path().join("packages");
            let work = scratch.path().join("work");
            for d in [&packages, &work] {
                fs::create_dir_all(d).expect("create a scratch directory");
            }
            fs::copy(
                workspace_root().join("xtask/tests/fixtures/velopack/fake-full.nupkg"),
                packages.join(NUPKG),
            )
            .expect("copy the package fixture");
            for name in [
                "releases.nightly.json",
                "releases.mismatch.json",
                "releases.path-in-name.json",
            ] {
                fs::copy(fixtures().join(name), packages.join(name)).expect("copy a feed fixture");
            }
            Self {
                _scratch: scratch,
                dir,
                packages,
                work,
            }
        }

        /// Seeds the feed directory with `<channel>.json` of `version`.
        fn seed(&self, channel: &str, version: &str) {
            fs::create_dir_all(&self.dir).expect("create the feed directory");
            fs::write(
                self.dir.join(format!("{channel}.json")),
                manifest(version, channel),
            )
            .expect("seed the feed");
        }

        fn put(&self, name: &str, bytes: &[u8]) {
            fs::create_dir_all(&self.dir).expect("create the feed directory");
            fs::write(self.dir.join(name), bytes).expect("write a feed file");
        }

        fn served_version(&self, channel: &str) -> Option<String> {
            let text = fs::read_to_string(self.dir.join(format!("{channel}.json"))).ok()?;
            json(&text)["version"].as_str().map(str::to_owned)
        }

        /// The files of the feed directory and their contents.
        fn snapshot(&self) -> BTreeMap<String, Vec<u8>> {
            let Ok(entries) = fs::read_dir(&self.dir) else {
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

        /// `feed-swap.sh <channel> <manifest of version> [--velopack <feed file> <packages>]`
        /// in dry-run mode.
        fn swap(
            &self,
            channel: &str,
            version: &str,
            velopack: Option<&str>,
            force: bool,
        ) -> Output {
            self.swap_cmd(channel, version, velopack, force)
                .output()
                .expect("run feed-swap.sh")
        }

        /// The command [`Feed::swap`] runs, for a test that adds environment.
        fn swap_cmd(
            &self,
            channel: &str,
            version: &str,
            velopack: Option<&str>,
            force: bool,
        ) -> Command {
            let manifest_path = self.work.join(format!("{channel}-{version}.json"));
            fs::write(&manifest_path, manifest(version, channel)).expect("write the manifest");
            let mut cmd = tool("bash");
            cmd.arg(release_tool("feed-swap.sh"))
                .arg(channel)
                .arg(&manifest_path)
                .env("FEED_DRY_RUN", &self.dir)
                .env_remove("FEED_FORCE")
                .env_remove("FEED_REQUIRE_NEWER")
                .env_remove("FEED_DRY_RUN_FAIL_FETCH")
                .env_remove("FEED_RELEASE")
                .env_remove("GITHUB_TOKEN")
                .current_dir(&self.work);
            if let Some(feed) = velopack {
                cmd.arg("--velopack")
                    .arg(self.packages.join(feed))
                    .arg(&self.packages);
            }
            if force {
                cmd.env("FEED_FORCE", "1");
            }
            cmd
        }
    }

    fn stdout(output: &Output) -> String {
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    /// The Flaxative Preview's feed (`FEED_RELEASE=update-feed-preview`, preview.yaml) is the
    /// only other release feed-swap.sh moves; any other name is refused before anything changes.
    #[test]
    fn feed_swap_moves_only_a_known_feed_release() {
        let feed = Feed::new();
        let output = feed
            .swap_cmd("nightly", VERSION, Some("releases.nightly.json"), false)
            .env("FEED_RELEASE", "nightly")
            .output()
            .expect("run feed-swap.sh");
        assert!(!output.status.success(), "{}", stdout(&output));
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("FEED_RELEASE"),
            "{output:?}"
        );
        assert!(!feed.dir.exists() || feed.snapshot().is_empty());

        let output = feed
            .swap_cmd("nightly", VERSION, Some("releases.nightly.json"), false)
            .env("FEED_RELEASE", "update-feed-preview")
            .output()
            .expect("run feed-swap.sh");
        let log = success("feed-swap.sh with FEED_RELEASE=update-feed-preview", output);
        assert!(log.contains("create release update-feed-preview"), "{log}");
        assert_eq!(feed.served_version("nightly").as_deref(), Some(VERSION));
    }

    #[test]
    fn feed_swap_dry_run_moves_a_newer_manifest() {
        let feed = Feed::new();
        // First run: the release is created and the feed published.
        let first = feed.swap(
            "nightly",
            "2026.1113.411",
            Some("releases.nightly.json"),
            false,
        );
        success("feed-swap.sh (first)", first);
        assert_eq!(
            feed.served_version("nightly").as_deref(),
            Some("2026.1113.411")
        );

        let output = feed.swap("nightly", VERSION, Some("releases.nightly.json"), false);
        let log = success("feed-swap.sh", output);
        assert_eq!(feed.served_version("nightly").as_deref(), Some(VERSION));
        let files = feed.snapshot();
        assert_eq!(
            files.keys().map(String::as_str).collect::<Vec<_>>(),
            vec![NUPKG, "nightly.json", "releases.nightly.json"],
            "{log}"
        );
        assert_eq!(
            files["releases.nightly.json"],
            fs::read(fixtures().join("releases.nightly.json")).unwrap()
        );
        assert!(
            log.contains("rename nightly.json.next -> nightly.json"),
            "{log}"
        );
        // The stable channel is untouched by a nightly swap.
        assert!(!files.contains_key("stable.json"));
    }

    #[test]
    fn feed_swap_dry_run_keeps_an_equal_or_newer_feed() {
        for served in [VERSION, "2026.1114.1", "2027.0101.0"] {
            let feed = Feed::new();
            feed.seed("nightly", served);
            let before = feed.snapshot();
            let output = feed.swap("nightly", VERSION, Some("releases.nightly.json"), false);
            let log = success("feed-swap.sh", output);
            assert_eq!(feed.snapshot(), before, "{served}: nothing changes\n{log}");
            assert!(log.contains("already serves"), "{log}");
        }
    }

    #[test]
    fn feed_swap_dry_run_dies_when_the_current_feed_cannot_be_downloaded() {
        // A transient download error must not read as "no release version": an out-of-order
        // older run would then move the feed backwards.
        let feed = Feed::new();
        feed.seed("nightly", "2026.1114.1");
        let before = feed.snapshot();
        let output = feed
            .swap_cmd("nightly", VERSION, Some("releases.nightly.json"), false)
            .env("FEED_DRY_RUN_FAIL_FETCH", "nightly.json")
            .output()
            .expect("run feed-swap.sh");
        assert!(!output.status.success(), "{}", stdout(&output));
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(feed.snapshot(), before, "nothing changes");
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(err.contains("cannot download nightly.json"), "{err}");
    }

    #[test]
    fn feed_swap_dry_run_replaces_a_feed_without_a_release_version() {
        let feed = Feed::new();
        feed.put("nightly.json", b"{\"not\": \"a manifest\"}");
        let output = feed.swap("nightly", VERSION, Some("releases.nightly.json"), false);
        let log = success("feed-swap.sh", output);
        assert!(log.contains("has no release version"), "{log}");
        assert_eq!(feed.served_version("nightly").as_deref(), Some(VERSION));
    }

    #[test]
    fn feed_swap_dry_run_require_newer_exits_3_on_an_equal_or_newer_feed() {
        for served in [VERSION, "2026.1114.1"] {
            let feed = Feed::new();
            feed.seed("stable", served);
            let before = feed.snapshot();
            let output = feed
                .swap_cmd("stable", VERSION, Some("releases.nightly.json"), false)
                .env("FEED_REQUIRE_NEWER", "1")
                .output()
                .expect("run feed-swap.sh");
            assert_eq!(
                output.status.code(),
                Some(3),
                "{served}: {}",
                stdout(&output)
            );
            assert_eq!(feed.snapshot(), before, "{served}: nothing changes");
        }
        // An older feed still moves, with exit 0.
        let feed = Feed::new();
        feed.seed("stable", "2026.1113.411");
        let output = feed
            .swap_cmd("stable", VERSION, Some("releases.nightly.json"), false)
            .env("FEED_REQUIRE_NEWER", "1")
            .output()
            .expect("run feed-swap.sh");
        success("feed-swap.sh with FEED_REQUIRE_NEWER=1", output);
        assert_eq!(feed.served_version("stable").as_deref(), Some(VERSION));
    }

    #[test]
    fn feed_swap_dry_run_force_moves_back() {
        let feed = Feed::new();
        feed.seed("stable", "2026.1114.1");
        let output = feed.swap("stable", VERSION, Some("releases.nightly.json"), true);
        success("feed-swap.sh with FEED_FORCE=1", output);
        assert_eq!(feed.served_version("stable").as_deref(), Some(VERSION));
        assert!(feed.dir.join("releases.stable.json").is_file());
    }

    #[test]
    fn feed_swap_dry_run_removes_a_stale_next() {
        let feed = Feed::new();
        feed.seed("nightly", "2026.1113.411");
        feed.put("nightly.json.next", b"{\"half\": \"uploaded\"}");
        feed.put("releases.nightly.json.next", b"{}");
        let output = feed.swap("nightly", VERSION, Some("releases.nightly.json"), false);
        let log = success("feed-swap.sh", output);
        let files = feed.snapshot();
        assert!(!files.contains_key("nightly.json.next"), "{log}");
        assert!(!files.contains_key("releases.nightly.json.next"), "{log}");
        assert!(log.contains("delete nightly.json.next"), "{log}");
        assert_eq!(feed.served_version("nightly").as_deref(), Some(VERSION));
    }

    #[test]
    fn feed_swap_uploads_the_package_before_the_velopack_feed() {
        let feed = Feed::new();
        let output = feed.swap("nightly", VERSION, Some("releases.nightly.json"), false);
        let log = success("feed-swap.sh", output);
        let position = |needle: &str| {
            log.find(needle)
                .unwrap_or_else(|| panic!("`{needle}` not in the log:\n{log}"))
        };
        let package = position(&format!("upload {NUPKG}"));
        let velopack_feed = position("upload releases.nightly.json.next");
        let velopack_rename =
            position("rename releases.nightly.json.next -> releases.nightly.json");
        let manifest = position("upload nightly.json.next");
        assert!(package < velopack_feed, "{log}");
        assert!(velopack_feed < velopack_rename, "{log}");
        assert!(velopack_rename < manifest, "{log}");

        // A second run of a newer version on the other channel reuses the uploaded package.
        let output = feed.swap("stable", VERSION, Some("releases.nightly.json"), false);
        let log = success("feed-swap.sh stable", output);
        assert!(!log.contains(&format!("upload {NUPKG}")), "{log}");
        assert!(log.contains("already there"), "{log}");
    }

    #[test]
    fn feed_swap_refuses_a_velopack_feed_that_disagrees_with_the_manifest() {
        let feed = Feed::new();
        feed.seed("nightly", "2026.1113.411");
        let before = feed.snapshot();
        let output = feed.swap("nightly", VERSION, Some("releases.mismatch.json"), false);
        assert!(!output.status.success(), "{}", stdout(&output));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("disagrees"), "{stderr}");
        assert_eq!(feed.snapshot(), before, "nothing is changed");

        // A Velopack manifest without its feed file would leave the Windows installs behind.
        let output = feed.swap("nightly", VERSION, None, false);
        assert!(!output.status.success());
        assert_eq!(feed.snapshot(), before);
    }

    #[test]
    fn feed_swap_refuses_a_path_in_file_name() {
        let feed = Feed::new();
        let output = feed.swap(
            "nightly",
            VERSION,
            Some("releases.path-in-name.json"),
            false,
        );
        assert!(!output.status.success(), "{}", stdout(&output));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("plain"), "{stderr}");
        assert!(feed.snapshot().is_empty(), "nothing is created");
    }

    #[test]
    fn feed_swap_refuses_bad_arguments() {
        let feed = Feed::new();
        let manifest_path = feed.work.join("m.json");
        fs::write(&manifest_path, manifest(VERSION, "nightly")).unwrap();
        for args in [
            vec!["beta", manifest_path.to_str().unwrap()],
            // The manifest is for nightly, not stable.
            vec!["stable", manifest_path.to_str().unwrap()],
            vec!["nightly"],
        ] {
            let output = tool("bash")
                .arg(release_tool("feed-swap.sh"))
                .args(&args)
                .env("FEED_DRY_RUN", &feed.dir)
                .output()
                .expect("run feed-swap.sh");
            assert!(!output.status.success(), "{args:?}");
        }
        assert!(feed.snapshot().is_empty());
    }

    #[test]
    fn feed_swap_prunes_unreferenced_packages_only() {
        let feed = Feed::new();
        // The stable feed references an older package that must stay.
        let stable_package = "Flaxative-2026.1101.7-nightly-full.nupkg";
        let stable_feed = fixture("releases.nightly.json")
            .replace(NUPKG, stable_package)
            .replace("\"2026.1113.412\"", "\"2026.1101.7\"");
        feed.put("releases.stable.json", stable_feed.as_bytes());
        feed.put(stable_package, b"stable package");
        // Two packages nothing references any more, and an unrelated file.
        feed.put("Flaxative-2026.1112.3-nightly-full.nupkg", b"old");
        feed.put("Flaxative-2026.1112.9-nightly-full.nupkg", b"older");
        feed.put("README.txt", b"not a package");
        feed.seed("nightly", "2026.1112.9");

        let output = feed.swap("nightly", VERSION, Some("releases.nightly.json"), false);
        let log = success("feed-swap.sh", output);
        let files = feed.snapshot();
        assert!(files.contains_key(NUPKG), "{log}");
        assert!(files.contains_key(stable_package), "{log}");
        assert!(files.contains_key("README.txt"), "{log}");
        assert!(
            !files.contains_key("Flaxative-2026.1112.3-nightly-full.nupkg"),
            "{log}"
        );
        assert!(
            !files.contains_key("Flaxative-2026.1112.9-nightly-full.nupkg"),
            "{log}"
        );
        assert!(log.contains("prune"), "{log}");
    }

    #[test]
    fn feed_swap_never_prints_the_token() {
        let feed = Feed::new();
        let manifest_path = feed.work.join("m.json");
        fs::write(&manifest_path, manifest(VERSION, "nightly")).unwrap();
        let output = tool("bash")
            .arg(release_tool("feed-swap.sh"))
            .arg("nightly")
            .arg(&manifest_path)
            .arg("--velopack")
            .arg(feed.packages.join("releases.nightly.json"))
            .arg(&feed.packages)
            .env("FEED_DRY_RUN", &feed.dir)
            .env("GITHUB_TOKEN", "secret-token-value-123")
            .output()
            .expect("run feed-swap.sh");
        let all = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{all}");
        assert!(!all.contains("secret-token-value-123"), "{all}");
    }

    // --- changelog.jq (CHANGELOG.md's header) ----------------------------------------------

    fn scratch(what: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "{what}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// `changelog.jq` on `md` for `version`, with `history` as changelog-history.sh writes it
    /// (`""`: none). jq's output.
    fn changelog_jq(md: &str, version: &str, history: &str) -> Output {
        let dir = scratch("changelog-jq");
        fs::write(dir.join("CHANGELOG.md"), md).unwrap();
        fs::write(dir.join("history.json"), history).unwrap();
        let output = tool("jq")
            .arg("-n")
            .arg("-f")
            .arg(release_tool("changelog.jq"))
            .arg("--rawfile")
            .arg("md")
            .arg(dir.join("CHANGELOG.md"))
            .args(["--arg", "version", version])
            .arg("--slurpfile")
            .arg("history")
            .arg(dir.join("history.json"))
            .output()
            .expect("run jq");
        let _ = fs::remove_dir_all(&dir);
        output
    }

    fn changelog_ok(md: &str, version: &str, history: &str) -> serde_json::Value {
        json(&success("changelog.jq", changelog_jq(md, version, history)))
    }

    /// The versions of `out`'s changelog with their lines' texts.
    fn dated(out: &serde_json::Value) -> Vec<(String, Vec<String>)> {
        out["changelog"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| {
                (
                    v["version"].as_str().unwrap().to_owned(),
                    v["entries"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|e| e["text"].as_str().unwrap().to_owned())
                        .collect(),
                )
            })
            .collect()
    }

    fn owned(pairs: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
        pairs
            .iter()
            .map(|(v, lines)| (v.to_string(), lines.iter().map(|l| l.to_string()).collect()))
            .collect()
    }

    const MD: &str = "# Changelog\n\n- not a line: before any section\n  nor this one\n\n\
        ## Unreleased\n\n### Fixes\n\n- Old fix (#7)\n- New fix\n\n### Highlights\n\n\
        - Big thing (#12)\n\n## 2026.1201.5\n\n- Plain other line\n\n### Fixes\n\n\
        - A shipped fix (#3)\n";

    #[test]
    fn changelog_jq_stamps_unreleased_with_the_version_built() {
        let out = changelog_ok(MD, "2026.1202.9", "");
        assert_eq!(
            out["changelog"],
            serde_json::json!([
                {"version": "2026.1202.9", "entries": [
                    {"kind": "fix", "text": "Old fix", "issue": 7},
                    {"kind": "fix", "text": "New fix"},
                    {"kind": "highlight", "text": "Big thing", "issue": 12},
                ]},
                {"version": "2026.1201.5", "entries": [
                    {"kind": "other", "text": "Plain other line"},
                    {"kind": "fix", "text": "A shipped fix", "issue": 3},
                ]},
            ])
        );
        // The release page: highlights first, then fixes, then the rest.
        assert_eq!(
            out["notes"],
            "## What's new\n\n- Big thing (#12)\n- Old fix (#7)\n- New fix\n"
        );
    }

    #[test]
    fn changelog_jq_dates_a_line_by_the_oldest_tag_that_has_it() {
        // Tags 2026.1202.6 and 2026.1202.4 already had "Old fix (#7)" (the oldest counts);
        // 1202.4 had "A shipped fix" in Unreleased, later than its section says. Junk in the
        // history is ignored.
        let history = serde_json::json!([
            {"version": "2026.1202.6", "keys": ["Old fix\u{0}7"]},
            {"version": "2026.1202.4", "keys": ["Old fix\u{0}7", "A shipped fix\u{0}3", 5]},
            {"version": "junk", "keys": ["New fix\u{0}"]},
            {"version": "2026.1202.2"},
            {"version": "2026.1202.1", "keys": "Big thing\u{0}12"},
            "junk"
        ])
        .to_string();
        let out = changelog_ok(MD, "2026.1202.9", &history);
        assert_eq!(
            dated(&out),
            owned(&[
                ("2026.1202.9", &["New fix", "Big thing"]),
                ("2026.1202.4", &["Old fix"]),
                // Its own section is older than the tag: the earliest wins.
                ("2026.1201.5", &["Plain other line", "A shipped fix"]),
            ])
        );
        assert_eq!(
            out["notes"],
            "## What's new\n\n- Big thing (#12)\n- New fix\n"
        );
        // Never later than the build itself.
        let late = serde_json::json!([{"version": "2026.1203.1", "keys": ["New fix\u{0}"]}]);
        let out = changelog_ok(MD, "2026.1202.9", &late.to_string());
        assert_eq!(dated(&out)[0].0, "2026.1202.9");
    }

    fn history_cmd(dir: &std::path::Path, version: &str, md: &std::path::Path) -> Command {
        let mut command = tool("bash");
        command
            .arg(release_tool("changelog-history.sh"))
            .arg(version)
            .arg(md)
            .env("CHANGELOG_HISTORY_DRY_RUN", dir)
            .env_remove("GITHUB_TOKEN");
        command
    }

    fn tag(dir: &std::path::Path, version: &str, md: Option<&str>) {
        let tag = dir.join(format!("native-{version}"));
        fs::create_dir_all(&tag).unwrap();
        if let Some(md) = md {
            fs::write(tag.join("CHANGELOG.md"), md).unwrap();
        }
    }

    fn history_versions(history: &str) -> Vec<String> {
        json(history)
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["version"].as_str().unwrap().to_owned())
            .collect()
    }

    /// changelog-history.sh reads every older tag, newest first, and skips (does not stop at)
    /// one without CHANGELOG.md or without the lines: another branch's tag in between (#review
    /// B: a line in tags 1-10 and 12, tag 11 without CHANGELOG.md, is 1's). Tags newer than the
    /// build are not read.
    #[test]
    fn changelog_history_skips_tags_of_other_branches() {
        let dir = scratch("changelog-history");
        let tags = dir.join("tags");
        for n in 1..=12 {
            let md = match n {
                11 => None,
                7 => Some("## Unreleased\n- other branch\n"),
                _ => Some("## Unreleased\n- A (#1)\n"),
            };
            tag(&tags, &format!("2026.1201.{n}"), md);
        }
        tag(
            &tags,
            "2026.1202.20",
            Some("## Unreleased\n- A (#1)\n- B\n"),
        );
        tag(&tags, "2026.1203.1", Some("## Unreleased\n- C\n"));
        let md = dir.join("CHANGELOG.md");
        fs::write(&md, "## Unreleased\n### Fixes\n- A (#1)\n- B\n- C\n").unwrap();
        let history = success(
            "changelog-history.sh",
            history_cmd(&tags, "2026.1202.30", &md).output().unwrap(),
        );
        let versions = history_versions(&history);
        assert_eq!(versions.first().map(String::as_str), Some("2026.1202.20"));
        assert_eq!(versions.last().map(String::as_str), Some("2026.1201.1"));
        assert!(
            !versions
                .iter()
                .any(|v| v == "2026.1201.11" || v == "2026.1201.7" || v == "2026.1203.1")
        );
        let out = changelog_ok(&fs::read_to_string(&md).unwrap(), "2026.1202.30", &history);
        assert_eq!(
            dated(&out),
            owned(&[
                ("2026.1202.30", &["C"]),
                ("2026.1202.20", &["B"]),
                ("2026.1201.1", &["A"]),
            ])
        );
        assert_eq!(out["notes"], "## What's new\n\n- C\n");

        // A file it cannot read is skipped with a warning and exit 3 (the history is
        // incomplete), never a failure: the JSON is still valid.
        let output = history_cmd(&tags, "2026.1202.30", &md)
            .env("CHANGELOG_HISTORY_DRY_RUN_FAIL", "native-2026.1201.1")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(3));
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(stderr.contains("warning"), "{stderr}");
        let partial = history_versions(&String::from_utf8(output.stdout).unwrap());
        assert_eq!(partial.last().map(String::as_str), Some("2026.1201.2"));

        // At most CHANGELOG_HISTORY_MAX_TAGS tags read, the newest.
        let output = history_cmd(&tags, "2026.1202.30", &md)
            .env("CHANGELOG_HISTORY_MAX_TAGS", "3")
            .output()
            .unwrap();
        let capped = history_versions(&success("changelog-history.sh", output));
        // (1202.20, 1201.12 and 1201.11, which has no CHANGELOG.md.)
        assert_eq!(capped, ["2026.1202.20", "2026.1201.12"]);

        // Anything else going wrong (here: an unreadable CHANGELOG.md) is exit 3 with [].
        let output = history_cmd(&tags, "2026.1202.30", &dir.join("missing.md"))
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(
            json(&String::from_utf8(output.stdout).unwrap()),
            serde_json::json!([])
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// #review A: the walk passes files, not arguments, so many large files (50 tags of about
    /// 15 KB, far past the 128 KiB argument limit together) work.
    #[test]
    fn changelog_history_reads_many_large_files() {
        let dir = scratch("changelog-large");
        let tags = dir.join("tags");
        let mut filler = String::from("## 2026.1101.1\n");
        while filler.len() < 15_000 {
            filler.push_str(&format!(
                "- filler line {} with enough words to take some room\n",
                filler.len()
            ));
        }
        for n in 1..=50 {
            tag(
                &tags,
                &format!("2026.1201.{n}"),
                Some(&format!("## Unreleased\n- Old (#9)\n{filler}")),
            );
        }
        let md = dir.join("CHANGELOG.md");
        let text = format!("## Unreleased\n- Old (#9)\n- New\n{filler}");
        fs::write(&md, &text).unwrap();
        let output = history_cmd(&tags, "2026.1202.1", &md).output().unwrap();
        let history = success("changelog-history.sh", output);
        assert_eq!(history_versions(&history).len(), 50);
        assert!(
            history.len() < 10_000,
            "only the keys are kept: {} bytes",
            history.len()
        );
        let out = changelog_ok(&text, "2026.1202.1", &history);
        let dated = dated(&out);
        assert_eq!(dated[0], ("2026.1202.1".to_owned(), vec!["New".to_owned()]));
        assert!(dated.contains(&("2026.1201.1".to_owned(), vec!["Old".to_owned()])));
        let _ = fs::remove_dir_all(&dir);
    }

    /// The review's case: an untidied line keeps the version it first shipped in however many
    /// releases follow (a feed-based record capped at 60 versions lost it after 61).
    #[test]
    fn an_untidied_line_keeps_its_version_after_many_releases() {
        let dir = scratch("changelog-many");
        let tags = dir.join("tags");
        let mut md = String::from("## Unreleased\n- First (#1)\n");
        for n in 1..=80 {
            tag(&tags, &format!("2026.1201.{n}"), Some(&md));
            md.push_str(&format!("- Line {n}\n"));
        }
        let file = dir.join("CHANGELOG.md");
        fs::write(&file, &md).unwrap();
        let history = success(
            "changelog-history.sh",
            history_cmd(&tags, "2026.1202.1", &file).output().unwrap(),
        );
        let out = changelog_ok(&md, "2026.1202.1", &history);
        let dated = dated(&out);
        // 81 versions with lines, the newest 60 kept: "First" (2026.1201.1) is too old to be
        // listed, and it is not re-announced as new either.
        assert_eq!(dated.len(), 60);
        assert_eq!(
            dated[0],
            ("2026.1202.1".to_owned(), vec!["Line 80".to_owned()])
        );
        assert_eq!(
            dated[1],
            ("2026.1201.80".to_owned(), vec!["Line 79".to_owned()])
        );
        assert!(
            !dated
                .iter()
                .any(|(_, lines)| lines.contains(&"First".to_owned()))
        );
        assert_eq!(out["notes"], "## What's new\n\n- Line 80\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn changelog_jq_refuses_a_bad_file_and_cleans_text() {
        for (md, version) in [
            ("## Next\n- x\n", "2026.1202.9"),
            (
                &*format!("## Unreleased\n- {}\n", "x".repeat(301)),
                "2026.1202.9",
            ),
            ("## Unreleased\n- x\n", "dev"),
            ("## Unreleased\n- x\n", "2026.1302.9"),
            ("## Unreleased\n- x\n", "2026.1232.9"),
            ("## Unreleased\n- x\n", "2026.1202.09"),
            ("## 2026.0001.1\n- x\n", "2026.1202.9"),
            ("## Unreleased\n* a star bullet\n", "2026.1202.9"),
            ("## Unreleased\n- a wrapped\n  line\n", "2026.1202.9"),
            ("## Unreleased\nprose\n", "2026.1202.9"),
        ] {
            let output = changelog_jq(md, version, "");
            assert_eq!(output.status.code(), Some(5), "{md:?} {version}");
        }
        let out = changelog_ok(
            "## Unreleased\n- \u{feff}a\u{7}b\u{202e}c\u{200b}\u{61c}\u{200d} (#0)\n- \n\
             - d\tand  e (#12345678)\n",
            "2026.1202.9",
            "",
        );
        assert_eq!(
            out["changelog"][0]["entries"],
            serde_json::json!([{"kind": "other", "text": "a bc (#0)"}, {"kind": "other", "text": "d and e (#12345678)"}])
        );
    }

    #[test]
    fn changelog_jq_caps_versions_and_utf8_bytes() {
        let mut md = String::from("## Unreleased\n");
        for n in (1..=80).rev() {
            md.push_str(&format!(
                "## 2026.1201.{n}\n- line of version {n} {}\n",
                "y".repeat(250)
            ));
        }
        let out = changelog_ok(&md, "2026.1202.9", "");
        let list = out["changelog"].as_array().unwrap();
        assert_eq!(list.len(), 60);
        assert_eq!(list[0]["version"], "2026.1201.80");
        // Two bytes per character: the cap counts bytes, not characters.
        let mut md = String::from("## Unreleased\n");
        for n in (1..=60).rev() {
            md.push_str(&format!("## 2026.1201.{n}\n"));
            for i in 0..10 {
                md.push_str(&format!("- line {n}.{i} {}\n", "é".repeat(200)));
            }
        }
        let out = changelog_ok(&md, "2026.1202.9", "");
        let bytes = serde_json::to_string(&out["changelog"]).unwrap().len();
        assert!(bytes <= 96_000, "{bytes}");
        assert!(bytes > 80_000, "{bytes}");
        assert!(out["changelog"].as_array().unwrap().len() < 30);
    }

    /// The repository's own CHANGELOG.md goes through changelog.jq and manifest.jq into a
    /// manifest the client reads, with its changelog.
    #[test]
    fn repository_changelog_reaches_the_client() {
        let md = fs::read_to_string(workspace_root().join("CHANGELOG.md")).expect("CHANGELOG.md");
        let out = changelog_ok(&md, "2099.1231.1", "");
        let dir = scratch("changelog-manifest");
        let list = dir.join("changelog.json");
        fs::write(&list, out["changelog"].to_string()).unwrap();
        let output = tool("jq")
            .arg("-n")
            .arg("-f")
            .arg(release_tool("manifest.jq"))
            .args(["--argjson", "linux", fixture("linux.asset.json").trim()])
            .args(["--argjson", "windows", fixture("windows.asset.json").trim()])
            .args(["--arg", "version", "2099.1231.1"])
            .args(["--arg", "channel", "nightly"])
            .args(["--arg", "commit", COMMIT])
            .args(["--arg", "branch", "textchat"])
            .args(["--arg", "server", SERVER])
            .args(["--arg", "repo", REPO])
            .args(["--arg", "now", "2026-11-13T18:02:11Z"])
            .arg("--slurpfile")
            .arg("changelog")
            .arg(&list)
            .output()
            .expect("run jq");
        let _ = fs::remove_dir_all(&dir);
        let text = success("manifest.jq", output);
        let parsed = parse_manifest(text.as_bytes(), &feed_url("nightly"), Channel::Nightly)
            .expect("valid manifest");
        assert!(!parsed.changelog.is_empty());
        let file_lines = md.lines().filter(|line| line.starts_with("- ")).count();
        let shown: usize = parsed.changelog.iter().map(|v| v.entries.len()).sum();
        assert!(shown > 10 && shown <= file_lines, "{shown} of {file_lines}");
        // Without --slurpfile there is no changelog key at all.
        assert!(
            json(&manifest(VERSION, "nightly"))
                .get("changelog")
                .is_none()
        );
    }

    #[test]
    fn order_table_is_read_from_fluxer_proto() {
        let table = order_table();
        let parsed: Vec<ReleaseVersion> = table.iter().map(|s| s.parse().unwrap()).collect();
        assert!(parsed.windows(2).all(|pair| pair[0] < pair[1]));
    }
}
