//! `cargo xtask vendor-spec --from <path-or-url>`: copy the fork's generated OpenAPI document
//! into `crates/fluxer-proto/spec/openapi.json` and record where it came from in `SOURCE`.
//!
//! The document is `fluxer_api/src/api/openapi/openapi.json` in the fork (written by
//! `pnpm openapi:generate`) and is also served at `{instance}/api/openapi.json`. It is copied
//! byte for byte, so a re-vendor diffs cleanly. `SOURCE` is one line:
//!
//! - `fork commit <sha>` — copied from a file in a git checkout at that commit (`-dirty` is
//!   appended when the file differs from the commit);
//! - `url <url> <date>` — downloaded on that UTC date;
//! - `file <path> <date>` — copied from a file outside any git checkout.
//!
//! Downloads go through the `curl` binary (shipped with Windows 10+ and every Linux CI
//! image), which keeps an HTTP client and a TLS stack out of xtask's dependency tree.

use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

/// Where the vendored document lives, relative to the workspace root.
const SPEC_DIR: &str = "crates/fluxer-proto/spec";

/// Vendor the document at `from` (a path or an `http(s)://` URL) into the workspace at `root`.
pub(crate) fn run(root: &Path, from: &str) -> Result<()> {
    let (document, source) = if is_url(from) {
        (download(from)?, format!("url {from} {}", today()))
    } else {
        let path = Path::new(from);
        let document = fs::read(path).with_context(|| format!("read {}", path.display()))?;
        (document, file_source(path))
    };
    let schemas = validate(&document).with_context(|| format!("{from} is not usable"))?;

    let dir = root.join(SPEC_DIR);
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    fs::write(dir.join("openapi.json"), &document).context("write openapi.json")?;
    fs::write(dir.join("SOURCE"), format!("{source}\n")).context("write SOURCE")?;
    eprintln!(
        "vendored {} bytes, {schemas} schemas into {SPEC_DIR} ({source}); \
         now run `cargo xtask spec-check`",
        document.len()
    );
    Ok(())
}

fn is_url(from: &str) -> bool {
    from.starts_with("http://") || from.starts_with("https://")
}

/// Check that `document` is an OpenAPI 3.x document with component schemas; returns how many.
fn validate(document: &[u8]) -> Result<usize> {
    let json: Value = serde_json::from_slice(document).context("not JSON")?;
    let version = json["openapi"].as_str().unwrap_or_default();
    ensure!(
        version.starts_with("3."),
        "not an OpenAPI 3 document (`openapi` is {:?})",
        json["openapi"]
    );
    let schemas = json["components"]["schemas"]
        .as_object()
        .map_or(0, serde_json::Map::len);
    ensure!(schemas > 0, "the document has no `components.schemas`");
    Ok(schemas)
}

fn download(url: &str) -> Result<Vec<u8>> {
    let output = Command::new("curl")
        .args(["--fail", "--silent", "--show-error", "--location"])
        .args(["--max-time", "120", "--"])
        .arg(url)
        .output()
        .context("spawn `curl` (it must be on PATH to vendor from a URL)")?;
    if !output.status.success() {
        bail!(
            "curl {url} failed with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}

/// The `SOURCE` line for a document copied from `path`.
fn file_source(path: &Path) -> String {
    match git_commit(path) {
        Some(commit) => format!("fork commit {commit}"),
        None => format!("file {} {}", path.display(), today()),
    }
}

/// The commit of the git checkout `path` is in, with `-dirty` appended when the file is
/// untracked or modified. `None` when `path` is not in a checkout or git is unavailable.
fn git_commit(path: &Path) -> Option<String> {
    let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty())?;
    let name = path.file_name()?;
    let git = |args: &[&str]| -> Option<String> {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .arg(name)
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    };
    // `rev-parse HEAD -- <file>` prints the commit, then `--` and the path; keep the commit.
    let head = git(&["rev-parse", "HEAD", "--"])?;
    let commit = head.lines().next()?.to_owned();
    let dirty = git(&["status", "--porcelain", "--"]).is_none_or(|status| !status.is_empty());
    Some(if dirty {
        format!("{commit}-dirty")
    } else {
        commit
    })
}

/// Today's UTC date as `YYYY-MM-DD`.
fn today() -> String {
    time::OffsetDateTime::now_utc().date().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"{"openapi":"3.1.0","components":{"schemas":{"A":{"type":"object"}}}}"#;

    /// A fresh directory under the system temp dir, outside any git checkout.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("xtask-vendor-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    #[test]
    fn validate_accepts_openapi_3_with_schemas() {
        assert_eq!(validate(MINIMAL.as_bytes()).expect("valid"), 1);
    }

    #[test]
    fn validate_rejects_other_documents() {
        assert!(validate(b"<html>login</html>").is_err());
        assert!(validate(br#"{"swagger":"2.0"}"#).is_err());
        assert!(validate(br#"{"openapi":"3.1.0","components":{}}"#).is_err());
    }

    #[test]
    fn urls_are_told_apart_from_paths() {
        assert!(is_url("https://fluxer.forked.io/api/openapi.json"));
        assert!(is_url("http://127.0.0.1:8080/api/openapi.json"));
        assert!(!is_url("/home/me/src/fork/openapi.json"));
        assert!(!is_url("openapi.json"));
    }

    #[test]
    fn vendoring_a_file_copies_it_verbatim_and_writes_source() {
        let dir = scratch("copy");
        let from = dir.join("generated.json");
        fs::write(&from, MINIMAL).expect("write input");
        let root = dir.join("workspace");

        run(&root, from.to_str().expect("utf-8 path")).expect("vendor");

        let spec = root.join(SPEC_DIR);
        assert_eq!(
            fs::read_to_string(spec.join("openapi.json")).expect("spec"),
            MINIMAL
        );
        let source = fs::read_to_string(spec.join("SOURCE")).expect("SOURCE");
        let words: Vec<&str> = source.split_whitespace().collect();
        // The temp dir is normally outside any checkout (`file`), but may sit in one.
        match words.as_slice() {
            ["file", path, date] => {
                assert_eq!(*path, from.to_str().expect("utf-8 path"));
                assert_eq!(*date, today());
            }
            ["fork", "commit", commit] => assert!(commit.ends_with("-dirty"), "{source}"),
            _ => panic!("unexpected SOURCE {source:?}"),
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unusable_document_is_not_vendored() {
        let dir = scratch("reject");
        let from = dir.join("not-a-spec.json");
        fs::write(&from, "{}").expect("write input");
        let root = dir.join("workspace");

        assert!(run(&root, from.to_str().expect("utf-8 path")).is_err());
        assert!(!root.join(SPEC_DIR).join("openapi.json").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
