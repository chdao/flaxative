//! The pinned eSpeak NG (`tools/espeak-ng/espeak-ng.lock`, read aloud plan Task 3): the
//! prebuilt archive (library and its compiled data) that `flaxative-speech` links
//! and the packages ship, fetched and checked like FFmpeg's ([`crate::prebuilt`]).
//!
//! The archive holds `lib/libespeak-ng.so.1` (Linux) or `bin/libespeak-ng.dll` with the MSVC
//! import library `lib/espeak-ng.lib` (Windows), `espeak-ng-data/` and `buildinfo.txt`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use clap::ValueEnum;

use crate::package::{Target, cargo_target_dir};
use crate::prebuilt::{self, Artifact, artifact_name, check_sha256};

pub const LOCK_PATH: &str = "tools/espeak-ng/espeak-ng.lock";
pub const BUILD_SCRIPT: &str = "tools/espeak-ng/build.sh";
/// Every archive has it; a fetched directory holding it is complete.
pub const BUILDINFO: &str = "buildinfo.txt";
/// The fetched directory, read by `flaxative-speech`'s build script (link search path, dev
/// RUNPATH) and by its tests (the data).
pub const DIR_ENV: &str = "FLUXER_ESPEAK_NG_DIR";
/// The data directory inside the archive and the packages.
pub const DATA_DIR: &str = "espeak-ng-data";
/// The Linux library, by soname.
pub const LINUX_LIBRARY: &str = "libespeak-ng.so.1";
/// The Windows DLL, next to `flaxative.exe`.
pub const WINDOWS_LIBRARY: &str = "libespeak-ng.dll";

/// The data files the packages must carry at least: the shared phoneme files, then one
/// dictionary per voice of Fluxer's locales (spike §4.3). The archive holds all of eSpeak NG's
/// data (revision 2).
pub const DATA_REQUIRED: &[&str] = &[
    "phontab",
    "phonindex",
    "phondata",
    "intonations",
    "ar_dict",
    "bg_dict",
    "cs_dict",
    "cmn_dict",
    "da_dict",
    "de_dict",
    "el_dict",
    "en_dict",
    "es_dict",
    "fi_dict",
    "fr_dict",
    "he_dict",
    "hi_dict",
    "hr_dict",
    "hu_dict",
    "id_dict",
    "it_dict",
    "ja_dict",
    "ko_dict",
    "lt_dict",
    "nl_dict",
    "no_dict",
    "pl_dict",
    "pt_dict",
    "ro_dict",
    "ru_dict",
    "sv_dict",
    "th_dict",
    "tr_dict",
    "uk_dict",
    "vi_dict",
];

/// What to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Action {
    /// Download, verify and unpack the prebuilt archive.
    Fetch,
    /// Build the archive from source with `tools/espeak-ng/build.sh`.
    Build,
    /// Print the environment the Rust build and the tests need (fetches first).
    Env,
}

/// `tools/espeak-ng/espeak-ng.lock`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lock {
    pub revision: u32,
    pub version: String,
    pub commit: String,
    pub source_url: String,
    pub source_sha256: String,
    pub artifacts: std::collections::BTreeMap<String, Artifact>,
}

impl Lock {
    /// `<version>-r<revision>`: the install directory's name and the release's suffix.
    pub fn build_name(&self) -> String {
        format!("{}-r{}", self.version, self.revision)
    }

    /// The archive for `target`.
    pub fn artifact(&self, target: Target) -> Result<&Artifact> {
        let name = artifact_name(target);
        self.artifacts
            .get(name)
            .with_context(|| format!("{LOCK_PATH} has no [artifacts.{name}]"))
    }

    /// The release's copy of the source tarball, next to the archives.
    pub fn mirrored_source_url(&self) -> Result<String> {
        let archive = &self.artifact(Target::Linux)?.url;
        let (release, _) = archive
            .rsplit_once('/')
            .context("an artifact URL has no path")?;
        Ok(format!("{release}/espeak-ng-{}.tar.gz", self.version))
    }
}

/// Parses the lock and checks that the source and every artifact are pinned by a SHA-256.
pub fn parse_lock(text: &str) -> Result<Lock> {
    let table: toml::Table = toml::from_str(text).context("parse espeak-ng.lock")?;
    let revision = table
        .get("revision")
        .and_then(toml::Value::as_integer)
        .context("espeak-ng.lock: no integer `revision`")?;
    let revision = u32::try_from(revision).context("espeak-ng.lock: `revision` out of range")?;
    let section = table
        .get("espeak_ng")
        .and_then(toml::Value::as_table)
        .context("espeak-ng.lock: no [espeak_ng]")?;
    let field = |key: &str| -> Result<String> {
        section
            .get(key)
            .and_then(toml::Value::as_str)
            .map(str::to_owned)
            .with_context(|| format!("espeak-ng.lock: [espeak_ng] has no `{key}`"))
    };
    let lock = Lock {
        revision,
        version: field("version")?,
        commit: field("commit")?,
        source_url: field("source_url")?,
        source_sha256: field("source_sha256")?,
        artifacts: prebuilt::parse_artifacts(text, "espeak-ng.lock")?,
    };
    check_sha256(&lock.source_sha256).context("espeak-ng.lock: [espeak_ng]")?;
    ensure!(
        lock.source_url.starts_with("https://"),
        "espeak-ng.lock: source_url must be https"
    );
    Ok(lock)
}

/// Reads the lock of the workspace at `root`.
pub fn read_lock(root: &Path) -> Result<Lock> {
    let path = root.join(LOCK_PATH);
    let text = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    parse_lock(&text)
}

/// Refuses a data directory that lacks any of [`DATA_REQUIRED`], naming each missing file.
pub fn check_data(data: &Path) -> Result<()> {
    let missing: Vec<&str> = DATA_REQUIRED
        .iter()
        .copied()
        .filter(|file| !data.join(file).is_file())
        .collect();
    ensure!(
        missing.is_empty(),
        "{} lacks the eSpeak NG data files {}",
        data.display(),
        missing.join(", ")
    );
    Ok(())
}

/// Where the archive for `target` is unpacked.
pub fn install_dir(target_dir: &Path, lock: &Lock, target: Target) -> PathBuf {
    target_dir
        .join("espeak-ng")
        .join(lock.build_name())
        .join(artifact_name(target))
}

/// The unpacked, verified eSpeak NG for `target`: fetched when it is not there yet.
pub fn fetch(root: &Path, target: Target) -> Result<PathBuf> {
    let lock = read_lock(root)?;
    let target_dir = cargo_target_dir(root)?;
    let dir = install_dir(&target_dir, &lock, target);
    let artifact = lock.artifact(target)?;
    prebuilt::fetch_into(
        artifact,
        &target_dir.join("espeak-ng").join("downloads"),
        &dir,
        BUILDINFO,
        |staging| {
            check_data(&staging.join(DATA_DIR))?;
            let library = match target {
                Target::Linux => staging.join("lib").join(LINUX_LIBRARY),
                Target::Windows => staging.join("bin").join(WINDOWS_LIBRARY),
            };
            ensure!(
                library.is_file(),
                "the eSpeak NG archive lacks {}",
                library.display()
            );
            Ok(())
        },
    )?;
    Ok(dir)
}

/// The variables for building and testing against the eSpeak NG unpacked in `dir`: [`DIR_ENV`]
/// and the library search path of test binaries (`path`: the current `LD_LIBRARY_PATH` /
/// `PATH`, or the value other prebuilt libraries already put in `vars`).
pub fn env_vars(dir: &Path, target: Target, path: Option<&str>) -> Vec<(String, String)> {
    let mut vars = vec![(DIR_ENV.to_owned(), dir.display().to_string())];
    let libs = match target {
        Target::Linux => dir.join("lib"),
        Target::Windows => dir.join("bin"),
    };
    prebuilt::prepend_search(&mut vars, target, &libs, path);
    vars
}

/// Adds this machine's eSpeak NG (fetched) to `vars`, the environment `ci` builds and tests
/// with; its search path goes in front of the one already there.
pub fn add_host_env(root: &Path, vars: &mut Vec<(String, String)>) -> Result<()> {
    let Some(target) = prebuilt::host_target() else {
        return Ok(());
    };
    let dir = fetch(root, target)?;
    vars.push((DIR_ENV.to_owned(), dir.display().to_string()));
    let libs = match target {
        Target::Linux => dir.join("lib"),
        Target::Windows => dir.join("bin"),
    };
    let search = match target {
        Target::Linux => "LD_LIBRARY_PATH",
        Target::Windows => "PATH",
    };
    let current = env::var(search).ok();
    prebuilt::prepend_search(vars, target, &libs, current.as_deref());
    Ok(())
}

/// The notice of the bundled eSpeak NG: `packaging/licenses/espeak-ng/NOTICE.txt` with its
/// `{{placeholders}}` filled from the lock.
pub fn fill_notice(template: &str, lock: &Lock) -> Result<String> {
    let values = [
        ("version", lock.version.clone()),
        ("revision", lock.revision.to_string()),
        ("commit", lock.commit.clone()),
        ("source_url", lock.mirrored_source_url()?),
        ("upstream_source_url", lock.source_url.clone()),
        ("source_sha256", lock.source_sha256.clone()),
    ];
    let mut text = template.to_owned();
    for (key, value) in values {
        text = text.replace(&format!("{{{{{key}}}}}"), &value);
    }
    ensure!(
        !text.contains("{{"),
        "packaging/licenses/espeak-ng/NOTICE.txt has an unknown placeholder"
    );
    Ok(text)
}

/// Writes `espeak-ng/COPYING` and the filled `espeak-ng/NOTICE.txt` into the packages'
/// licences folder `dest`.
pub fn stage_licenses(root: &Path, dest: &Path) -> Result<()> {
    let lock = read_lock(root)?;
    let licenses = root.join("packaging/licenses/espeak-ng");
    let template = fs::read_to_string(licenses.join("NOTICE.txt"))
        .with_context(|| format!("read {}", licenses.join("NOTICE.txt").display()))?;
    let out = dest.join("espeak-ng");
    fs::create_dir_all(&out).with_context(|| format!("create {}", out.display()))?;
    fs::copy(licenses.join("COPYING"), out.join("COPYING"))
        .with_context(|| format!("copy {}", licenses.join("COPYING").display()))?;
    fs::write(out.join("NOTICE.txt"), fill_notice(&template, &lock)?)
        .with_context(|| format!("write {}", out.join("NOTICE.txt").display()))?;
    // The natural voice's model and the kokoro-js port (read aloud Task 16).
    let kokoro = root.join("packaging/licenses/kokoro/NOTICE.txt");
    let dest_kokoro = dest.join("kokoro");
    fs::create_dir_all(&dest_kokoro)
        .with_context(|| format!("create {}", dest_kokoro.display()))?;
    fs::copy(&kokoro, dest_kokoro.join("NOTICE.txt"))
        .map(|_| ())
        .with_context(|| format!("copy {}", kokoro.display()))
}

/// Copies the fetched data (`<dir>/espeak-ng-data`) to `to`, then checks it.
pub fn stage_data(dir: &Path, to: &Path) -> Result<()> {
    copy_tree(&dir.join(DATA_DIR), to)?;
    check_data(to)
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to).with_context(|| format!("create {}", to.display()))?;
    for entry in fs::read_dir(from).with_context(|| format!("read {}", from.display()))? {
        let entry = entry?;
        let path = entry.path();
        let dest = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&path, &dest)?;
        } else {
            fs::copy(&path, &dest).with_context(|| format!("copy {}", path.display()))?;
        }
    }
    Ok(())
}

/// `cargo xtask espeak-ng <action> [--target …]`.
pub fn run(
    root: &Path,
    action: Action,
    target: Option<Target>,
    out_dir: Option<&Path>,
) -> Result<()> {
    let target = match target.or_else(prebuilt::host_target) {
        Some(target) => target,
        None => bail!("eSpeak NG is shipped for linux and windows only; pass --target"),
    };
    match action {
        Action::Fetch => {
            let dir = fetch(root, target)?;
            eprintln!("==> xtask espeak-ng: {}", dir.display());
            Ok(())
        }
        Action::Env => {
            let dir = fetch(root, target)?;
            let search = match target {
                Target::Linux => "LD_LIBRARY_PATH",
                Target::Windows => "PATH",
            };
            let current = env::var(search).ok();
            for (name, value) in env_vars(&dir, target, current.as_deref()) {
                if cfg!(windows) {
                    println!("$env:{name} = '{}'", value.replace('\'', "''"));
                } else {
                    println!("export {name}='{}'", value.replace('\'', "'\\''"));
                }
            }
            Ok(())
        }
        Action::Build => {
            let out = match out_dir {
                Some(dir) => dir.to_path_buf(),
                None => cargo_target_dir(root)?.join("espeak-ng").join("build"),
            };
            let target_arg = match target {
                Target::Linux => "linux",
                Target::Windows => "windows",
            };
            let mut cmd = Command::new("bash");
            cmd.arg(root.join(BUILD_SCRIPT)).arg(target_arg).arg(&out);
            let display = format!("{cmd:?}");
            let status = cmd.status().with_context(|| format!("spawn {display}"))?;
            ensure!(status.success(), "{display} exited with {status}");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask lives under the workspace root")
            .to_path_buf()
    }

    #[test]
    fn espeak_lock_parses() {
        let lock = read_lock(&workspace_root()).expect("the committed lock parses");
        assert!(lock.revision >= 1);
        assert!(lock.version.starts_with("1.52-dev"), "{}", lock.version);
        assert_eq!(lock.commit.len(), 40);
        assert!(lock.source_url.contains(&lock.commit));
        check_sha256(&lock.source_sha256).unwrap();
        assert_eq!(lock.artifacts.len(), 2, "linux-x86_64 and win-x64");
        for target in [Target::Linux, Target::Windows] {
            let artifact = lock.artifact(target).unwrap();
            check_sha256(&artifact.sha256).unwrap();
            assert!(
                artifact.url.contains(&format!(
                    "/releases/download/espeak-ng-{}/",
                    lock.build_name()
                )),
                "{}",
                artifact.url
            );
        }
        let bad = fs::read_to_string(workspace_root().join(LOCK_PATH))
            .unwrap()
            .replace(&lock.source_sha256, "abc");
        assert!(parse_lock(&bad).is_err());
    }

    #[test]
    fn package_check_refuses_missing_dict() {
        let scratch = tempfile::tempdir().unwrap();
        for file in DATA_REQUIRED {
            fs::write(scratch.path().join(file), b"x").unwrap();
        }
        check_data(scratch.path()).unwrap();
        fs::remove_file(scratch.path().join("fr_dict")).unwrap();
        let error = check_data(scratch.path()).unwrap_err().to_string();
        assert!(error.contains("fr_dict"), "{error}");
        assert!(!error.contains("en_dict"), "{error}");
    }

    #[test]
    fn notice_lists_espeak_ng() {
        let root = workspace_root();
        let lock = read_lock(&root).unwrap();
        let template =
            fs::read_to_string(root.join("packaging/licenses/espeak-ng/NOTICE.txt")).unwrap();
        let notice = fill_notice(&template, &lock).unwrap();
        assert!(notice.contains("eSpeak NG"));
        assert!(notice.contains("GPL-3.0-or-later"));
        assert!(notice.contains(&lock.source_url), "the upstream tarball");
        assert!(notice.contains(&lock.mirrored_source_url().unwrap()));
        assert!(notice.contains(&lock.source_sha256));
        let copying =
            fs::read_to_string(root.join("packaging/licenses/espeak-ng/COPYING")).unwrap();
        assert!(copying.contains("GNU GENERAL PUBLIC LICENSE"));
        assert!(copying.contains("Version 3"));
    }

    #[test]
    fn env_names_the_variables_for_each_target() {
        let dir = Path::new("/t/espeak-ng/x");
        let linux = env_vars(dir, Target::Linux, Some("/a"));
        assert_eq!(linux[0], (DIR_ENV.to_owned(), "/t/espeak-ng/x".to_owned()));
        assert_eq!(
            linux[1],
            (
                "LD_LIBRARY_PATH".to_owned(),
                // `Path::join` writes the host's separator (`\` when this runs on Windows).
                format!("{}:/a", dir.join("lib").display())
            )
        );
        let windows = env_vars(dir, Target::Windows, None);
        assert_eq!(windows[1].0, "PATH");
        assert!(windows[1].1.ends_with("bin"), "{}", windows[1].1);
    }
}
