//! The Flaxative Preview workflow (multi-instance plan, Task 0; spec §13):
//! `.forgejo/workflows/preview.yaml` builds the Preview packages on demand and moves only the
//! Preview's own feed, the release `update-feed-preview`. It never touches the nightly feed
//! (the release `update-feed`, its `releases.nightly.json`), the rolling `nightly` release or a
//! `native-<version>` release. A line scan of the workflow, as `promote_stable.rs` does.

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

fn workflow(name: &str) -> String {
    fs::read_to_string(workspace_root().join(".forgejo/workflows").join(name))
        .unwrap_or_else(|error| panic!("read {name}: {error}"))
}

/// The keys one level below the line at `header_at` of a YAML document written in block
/// style. Comments and blank lines are skipped.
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

/// Each text that follows `needle` on `line`, up to the next character that cannot be part of
/// a tag, a release name or a shell variable.
fn after<'a>(line: &'a str, needle: &str) -> Vec<&'a str> {
    line.match_indices(needle)
        .map(|(at, _)| {
            let rest = &line[at + needle.len()..];
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || "-_.$\"{}".contains(c)))
                .unwrap_or(rest.len());
            // A sentence's full stop is not part of the name.
            rest[..end].trim_end_matches('.')
        })
        .collect()
}

/// A tag or release the workflow may name: the Preview's own (`preview-…`), its feed, or the
/// shell variable that holds `preview-<version>`.
fn is_preview_name(name: &str) -> bool {
    let name = name.trim_matches('"');
    name.starts_with("preview-")
        || name.starts_with("update-feed-preview")
        || matches!(
            name,
            "$TAG" | "${TAG}" | "$tag" | "$FEED_RELEASE" | "${FEED_RELEASE}"
        )
}

#[test]
fn preview_workflow_never_touches_the_nightly_feed() {
    let text = workflow("preview.yaml");
    let lines: Vec<&str> = text.lines().collect();

    for (at, line) in lines.iter().enumerate() {
        let place = format!("preview.yaml:{}: {line}", at + 1);
        // The nightly feed's release, its Velopack feed file, and the client's feed URL.
        for needle in ["update-feed/", "update-feed\"", "releases.nightly.json"] {
            assert!(!line.contains(needle), "{place}: names `{needle}`");
        }
        for (found, _) in line.match_indices("update-feed") {
            assert!(
                line[found..].starts_with("update-feed-preview"),
                "{place}: only `update-feed-preview` may be named"
            );
        }
        // No release or tag but the Preview's own: no `native-<version>` release (the
        // repository's and the cache volumes' `fluxer-native-…` names are not tags), no CI log
        // or disk release.
        for (found, _) in line.match_indices("native-") {
            assert!(
                line[..found].ends_with("fluxer-"),
                "{place}: names a `native-` release"
            );
        }
        for needle in ["ci-log-", "ci-disk-"] {
            assert!(!line.contains(needle), "{place}: names `{needle}`");
        }
        for needle in [
            "tag_name: ",
            "tag_name = ",
            "--arg tag ",
            "releases/tags/",
            "releases/download/",
            "/tags/",
            "TAG=",
        ] {
            // Tools downloaded from GitHub's releases (MinGit) are not this repository's.
            if line.contains("https://github.com/") {
                continue;
            }
            for name in after(line, needle) {
                assert!(
                    is_preview_name(name),
                    "{place}: `{needle}{name}` is not a Preview tag or release"
                );
            }
        }
        for needle in ["FEED_RELEASE: ", "FEED_RELEASE="] {
            for name in after(line, needle) {
                assert_eq!(name.trim_matches('"'), "update-feed-preview", "{place}");
            }
        }
        if !line.trim_start().starts_with('#') {
            // Every package is a Preview package.
            if line.contains("package --target") {
                assert!(line.contains("--variant preview"), "{place}");
            }
            // The release workflows are never started from here.
            for name in ["release.yaml", "promote-stable", "ci.yaml", "/dispatches"] {
                assert!(!line.contains(name), "{place}: names `{name}`");
            }
        }
    }
    assert!(
        text.contains("FEED_RELEASE: update-feed-preview"),
        "feed-swap.sh is pointed at the Preview's feed"
    );
    assert!(text.contains("tools/release/feed-swap.sh"));

    // Started by hand (or by the orchestrator through the API) only, with one input.
    let on: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.starts_with("on:"))
        .map(|(at, _)| at)
        .collect();
    assert_eq!(on.len(), 1, "one top-level `on:`");
    assert_eq!(lines[on[0]].trim_end(), "on:", "`on:` is a block");
    assert_eq!(child_keys(&lines, on[0]), ["workflow_dispatch"]);
    let dispatch = (on[0] + 1..lines.len())
        .find(|&at| lines[at].trim_start().starts_with("workflow_dispatch:"))
        .expect("workflow_dispatch block");
    assert_eq!(child_keys(&lines, dispatch), ["inputs"]);
    let inputs = (dispatch + 1..lines.len())
        .find(|&at| lines[at].trim_start().starts_with("inputs:"))
        .expect("inputs block");
    assert_eq!(child_keys(&lines, inputs), ["ref"]);
    let default = lines[inputs..]
        .iter()
        .find(|line| line.trim_start().starts_with("default:"))
        .expect("the ref input's default");
    assert_eq!(default.trim(), "default: multi-instance");
    for (at, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            continue;
        }
        for trigger in ["push:", "schedule:", "workflow_call:", "pull_request"] {
            assert!(
                !trimmed.starts_with(trigger),
                "preview.yaml:{}: no `{trigger}` trigger",
                at + 1
            );
        }
    }
}

/// `multi-instance` is built by CI on dispatch only (a push to it starts no run: two runs of
/// different branches share the runner's target dir, see `ci.yaml`), CI never starts a release
/// from it, and nothing on the nightly path starts or names the Preview workflow.
#[test]
fn nightly_workflows_never_start_the_preview() {
    let ci = workflow("ci.yaml");
    let branches = ci
        .lines()
        .find(|line| line.trim_start().starts_with("branches:"))
        .expect("ci.yaml's push branches");
    assert!(!branches.contains("multi-instance"), "{branches}");
    assert!(
        ci.lines().any(|line| line.trim() == "workflow_dispatch:"),
        "ci.yaml can be dispatched by hand"
    );
    let release_if = ci
        .lines()
        .skip_while(|line| line.trim_end() != "  release:")
        .find(|line| line.trim_start().starts_with("if:"))
        .expect("ci.yaml's release job condition");
    assert!(!release_if.contains("multi-instance"), "{release_if}");

    for name in ["ci.yaml", "release.yaml", "promote-stable.yaml"] {
        let text = workflow(name);
        for (at, line) in text.lines().enumerate() {
            for needle in ["preview.yaml", "update-feed-preview", "--variant"] {
                assert!(
                    !line.contains(needle),
                    "{name}:{}: names `{needle}`: {line}",
                    at + 1
                );
            }
        }
    }
}
