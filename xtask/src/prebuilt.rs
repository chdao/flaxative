//! What every pinned prebuilt archive shares (read aloud plan Task 3, Decision 8): the
//! `[artifacts.<target>]` tables of a lock (`tools/<lib>/<lib>.lock`) and the verified
//! download and unpack. FFmpeg ([`crate::ffmpeg`]), eSpeak NG ([`crate::espeak_ng`]) and ONNX
//! Runtime ([`crate::onnxruntime`]) use it.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};

use crate::package::{Target, sha256_file};

/// One prebuilt archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Artifact {
    pub url: String,
    pub sha256: String,
}

/// The artifact key of `target` in a lock and in an install path.
pub fn artifact_name(target: Target) -> &'static str {
    match target {
        Target::Linux => "linux-x86_64",
        Target::Windows => "win-x64",
    }
}

/// The target of the machine xtask runs on, if the prebuilt libraries are shipped for it.
pub fn host_target() -> Option<Target> {
    match env::consts::OS {
        "linux" => Some(Target::Linux),
        "windows" => Some(Target::Windows),
        _ => None,
    }
}

/// Refuses anything but a lower-case hex SHA-256.
pub fn check_sha256(value: &str) -> Result<()> {
    ensure!(
        value.len() == 64
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "`{value}` is not a lower-case hex SHA-256"
    );
    Ok(())
}

/// The `[artifacts.<target>]` tables of the lock `text` (named `file` in errors), each pinned
/// by a SHA-256. A lock without any is valid (the archives are not built yet).
pub fn parse_artifacts(text: &str, file: &str) -> Result<BTreeMap<String, Artifact>> {
    let table: toml::Table = toml::from_str(text).with_context(|| format!("parse {file}"))?;
    let mut artifacts = BTreeMap::new();
    if let Some(section) = table.get("artifacts") {
        let section = section
            .as_table()
            .with_context(|| format!("{file}: `artifacts` is not a table"))?;
        for (name, value) in section {
            let field = |key: &str| -> Result<String> {
                value
                    .get(key)
                    .and_then(toml::Value::as_str)
                    .map(str::to_owned)
                    .with_context(|| format!("{file}: [artifacts.{name}] has no `{key}`"))
            };
            let artifact = Artifact {
                url: field("url")?,
                sha256: field("sha256")?,
            };
            check_sha256(&artifact.sha256)
                .with_context(|| format!("{file}: [artifacts.{name}]"))?;
            artifacts.insert(name.clone(), artifact);
        }
    }
    Ok(artifacts)
}

/// Downloads `artifact` into `downloads` (unless a verified copy is there) and unpacks it
/// into `dir`. `marker` is a file every complete unpack has: a `dir` holding it is reused as
/// it is. `check` sees the unpacked staging directory before it moves into place; an error
/// leaves nothing behind. Nothing unverified is ever unpacked.
pub fn fetch_into(
    artifact: &Artifact,
    downloads: &Path,
    dir: &Path,
    marker: &str,
    check: impl Fn(&Path) -> Result<()>,
) -> Result<()> {
    if dir.join(marker).is_file() {
        return Ok(());
    }
    fs::create_dir_all(downloads).with_context(|| format!("create {}", downloads.display()))?;
    let file = artifact
        .url
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .context("the artifact URL has no file name")?;
    let archive = downloads.join(file);
    let verified = archive.is_file() && sha256_file(&archive)? == artifact.sha256;
    if !verified {
        eprintln!("==> xtask: downloading {}", artifact.url);
        let partial = downloads.join(format!("{file}.partial"));
        let output = Command::new(curl())
            .args(["--fail", "--silent", "--show-error", "--location"])
            .args(["--retry", "3", "--output"])
            .arg(&partial)
            .arg(&artifact.url)
            .output()
            .context("spawn `curl` (it must be on PATH to download the prebuilt libraries)")?;
        ensure!(
            output.status.success(),
            "curl {} failed with {}: {}",
            artifact.url,
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
        let actual = sha256_file(&partial)?;
        if actual != artifact.sha256 {
            let _ = fs::remove_file(&partial);
            bail!(
                "{} has SHA-256 {actual}, expected {}; refusing to use it",
                artifact.url,
                artifact.sha256
            );
        }
        fs::rename(&partial, &archive).with_context(|| format!("move to {}", archive.display()))?;
    }

    // Unpack beside the final directory, check, then move into place: a partial unpack is
    // never mistaken for a complete one.
    let staging = dir.with_extension("partial");
    if staging.exists() {
        fs::remove_dir_all(&staging).with_context(|| format!("clear {}", staging.display()))?;
    }
    fs::create_dir_all(&staging).with_context(|| format!("create {}", staging.display()))?;
    let output = Command::new(tar())
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(&staging)
        .output()
        .context("spawn `tar`")?;
    ensure!(
        output.status.success(),
        "tar -xzf {} failed with {}: {}",
        archive.display(),
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let checked = if staging.join(marker).is_file() {
        check(&staging)
    } else {
        Err(anyhow::anyhow!("{} has no {marker}", archive.display()))
    };
    if let Err(error) = checked {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    if dir.exists() {
        fs::remove_dir_all(dir).with_context(|| format!("clear {}", dir.display()))?;
    }
    fs::rename(&staging, dir).with_context(|| format!("move to {}", dir.display()))?;
    Ok(())
}

/// `curl` (Windows 10 and later ship `curl.exe` in `System32`).
fn curl() -> PathBuf {
    PathBuf::from("curl")
}

/// `tar`: on Windows the system's bsdtar, never a Git or MSYS GNU tar that reads `C:` as a
/// remote host.
pub fn tar() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
            .join("System32")
            .join("tar.exe")
    } else {
        PathBuf::from("tar")
    }
}

/// Puts `dir` in front of the library search variable (`LD_LIBRARY_PATH` / `PATH`) in `vars`,
/// adding it from `current` when `vars` has none yet, so several prebuilt libraries share it.
pub fn prepend_search(
    vars: &mut Vec<(String, String)>,
    target: Target,
    dir: &Path,
    current: Option<&str>,
) {
    let (name, separator) = match target {
        Target::Linux => ("LD_LIBRARY_PATH", ':'),
        Target::Windows => ("PATH", ';'),
    };
    let dir = dir.display().to_string();
    if let Some((_, value)) = vars.iter_mut().find(|(var, _)| var == name) {
        *value = format!("{dir}{separator}{value}");
        return;
    }
    let value = match current.filter(|path| !path.is_empty()) {
        Some(path) => format!("{dir}{separator}{path}"),
        None => dir,
    };
    vars.push((name.to_owned(), value));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifacts_parse_and_refuse_bad_checksums() {
        let good = format!(
            "revision = 1\n[artifacts.linux-x86_64]\nurl = \"https://x/a.tar.gz\"\nsha256 = \"{}\"\n",
            "a".repeat(64)
        );
        let artifacts = parse_artifacts(&good, "x.lock").unwrap();
        assert_eq!(artifacts["linux-x86_64"].url, "https://x/a.tar.gz");
        assert!(
            parse_artifacts("revision = 1\n", "x.lock")
                .unwrap()
                .is_empty()
        );
        let bad = good.replace(&"a".repeat(64), "abc");
        let error = format!("{:#}", parse_artifacts(&bad, "x.lock").unwrap_err());
        assert!(
            error.contains("x.lock: [artifacts.linux-x86_64]"),
            "{error}"
        );
    }

    #[test]
    fn search_paths_are_shared() {
        let mut vars = vec![(
            "LD_LIBRARY_PATH".to_owned(),
            "/ffmpeg/lib:/usr/x".to_owned(),
        )];
        prepend_search(
            &mut vars,
            Target::Linux,
            Path::new("/espeak/lib"),
            Some("/ignored"),
        );
        assert_eq!(vars[0].1, "/espeak/lib:/ffmpeg/lib:/usr/x");
        let mut fresh = Vec::new();
        prepend_search(
            &mut fresh,
            Target::Windows,
            Path::new("C:\\e\\bin"),
            Some("C:\\w"),
        );
        assert_eq!(
            fresh,
            vec![("PATH".to_owned(), "C:\\e\\bin;C:\\w".to_owned())]
        );
    }
}
