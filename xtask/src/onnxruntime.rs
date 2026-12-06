//! The pinned ONNX Runtime (`tools/onnxruntime/onnxruntime.lock`, read aloud plan Task 4,
//! Decision 9): Microsoft's CPU library, mirrored unchanged on Forgejo, which `flaxative-speech`
//! loads at run time (`ort`'s `load-dynamic`) for the natural voice. Fetched like FFmpeg's
//! archives ([`crate::prebuilt`]).
//!
//! The archive holds `lib/libonnxruntime.so.1` (Linux) or `bin/onnxruntime.dll` with the
//! Visual C++ runtime DLLs it imports ([`VC_RUNTIME_DLLS`], Windows), `LICENSE`,
//! `ThirdPartyNotices.txt` and `buildinfo.txt`.
//!
//! The Visual C++ runtime (Charles, 2026-12-04) is Microsoft's app-local redistribution:
//! exactly the DLLs `onnxruntime.dll` imports, taken unchanged from the Visual C++ 2015–2022
//! Redistributable pinned in the lock's `[vc_runtime]` (version, installer SHA-256 and each
//! DLL's SHA-256), shipped next to `flaxative.exe` (`WINDOWS_BUNDLED`).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

use crate::package::{Target, cargo_target_dir};
use crate::prebuilt::{self, Artifact, artifact_name, check_sha256};

pub const LOCK_PATH: &str = "tools/onnxruntime/onnxruntime.lock";
/// Every archive has it; a fetched directory holding it is complete.
pub const BUILDINFO: &str = "buildinfo.txt";
/// The library's path, for `flaxative-speech`'s tests and `cargo run` (`ort::init_from`).
pub const DYLIB_ENV: &str = "FLUXER_ORT_DYLIB";
/// The Linux library, by soname.
pub const LINUX_LIBRARY: &str = "libonnxruntime.so.1";
/// The Windows DLL, next to `flaxative.exe`.
pub const WINDOWS_LIBRARY: &str = "onnxruntime.dll";
/// The Visual C++ runtime DLLs [`WINDOWS_LIBRARY`] imports, in the Windows archive's `bin/`
/// and next to `flaxative.exe`; the lock's `[vc_runtime.dlls]` pins each.
pub const VC_RUNTIME_DLLS: &[&str] = &[
    "msvcp140.dll",
    "msvcp140_1.dll",
    "vcruntime140.dll",
    "vcruntime140_1.dll",
];

/// `tools/onnxruntime/onnxruntime.lock`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lock {
    pub revision: u32,
    pub version: String,
    /// Microsoft's package the archives are cut from.
    pub upstream: Artifact,
    pub vc_runtime: VcRuntime,
    pub artifacts: BTreeMap<String, Artifact>,
}

/// The lock's `[vc_runtime]`: the Visual C++ Redistributable the DLLs come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VcRuntime {
    pub version: String,
    /// `VC_redist.x64.exe`.
    pub installer: Artifact,
    /// Each DLL's SHA-256, by file name.
    pub dlls: BTreeMap<String, String>,
}

impl Lock {
    /// `<version>-r<revision>`.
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
}

/// Parses the lock and checks that the upstream and every artifact are pinned by a SHA-256.
pub fn parse_lock(text: &str) -> Result<Lock> {
    let table: toml::Table = toml::from_str(text).context("parse onnxruntime.lock")?;
    let revision = table
        .get("revision")
        .and_then(toml::Value::as_integer)
        .context("onnxruntime.lock: no integer `revision`")?;
    let revision = u32::try_from(revision).context("onnxruntime.lock: `revision` out of range")?;
    let field = |section: &str, key: &str| -> Result<String> {
        table
            .get(section)
            .and_then(toml::Value::as_table)
            .and_then(|table| table.get(key))
            .and_then(toml::Value::as_str)
            .map(str::to_owned)
            .with_context(|| format!("onnxruntime.lock: [{section}] has no `{key}`"))
    };
    let upstream = Artifact {
        url: field("upstream", "url")?,
        sha256: field("upstream", "sha256")?,
    };
    check_sha256(&upstream.sha256).context("onnxruntime.lock: [upstream]")?;
    ensure!(
        upstream.url.starts_with("https://"),
        "onnxruntime.lock: the upstream URL must be https"
    );
    let vc = table
        .get("vc_runtime")
        .and_then(toml::Value::as_table)
        .context("onnxruntime.lock: no [vc_runtime]")?;
    let vc_field = |key: &str| -> Result<String> {
        vc.get(key)
            .and_then(toml::Value::as_str)
            .map(str::to_owned)
            .with_context(|| format!("onnxruntime.lock: [vc_runtime] has no `{key}`"))
    };
    let installer = Artifact {
        url: vc_field("url")?,
        sha256: vc_field("sha256")?,
    };
    check_sha256(&installer.sha256).context("onnxruntime.lock: [vc_runtime]")?;
    ensure!(
        installer
            .url
            .starts_with("https://download.visualstudio.microsoft.com/"),
        "onnxruntime.lock: the Visual C++ Redistributable must come from Microsoft"
    );
    let mut dlls = BTreeMap::new();
    for (name, sha) in vc
        .get("dlls")
        .and_then(toml::Value::as_table)
        .context("onnxruntime.lock: no [vc_runtime.dlls]")?
    {
        let sha = sha
            .as_str()
            .with_context(|| format!("onnxruntime.lock: {name} has no SHA-256"))?;
        check_sha256(sha).with_context(|| format!("onnxruntime.lock: [vc_runtime.dlls] {name}"))?;
        dlls.insert(name.clone(), sha.to_owned());
    }
    let mut names: Vec<&str> = dlls.keys().map(String::as_str).collect();
    let mut expected = VC_RUNTIME_DLLS.to_vec();
    names.sort_unstable();
    expected.sort_unstable();
    ensure!(
        names == expected,
        "onnxruntime.lock: [vc_runtime.dlls] lists {}, expected {} (VC_RUNTIME_DLLS)",
        names.join(", "),
        expected.join(", ")
    );
    Ok(Lock {
        revision,
        version: field("onnxruntime", "version")?,
        upstream,
        vc_runtime: VcRuntime {
            version: vc_field("version")?,
            installer,
            dlls,
        },
        artifacts: prebuilt::parse_artifacts(text, "onnxruntime.lock")?,
    })
}

/// Reads the lock of the workspace at `root`.
pub fn read_lock(root: &Path) -> Result<Lock> {
    let path = root.join(LOCK_PATH);
    let text = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    parse_lock(&text)
}

/// The library inside an unpacked archive for `target`.
pub fn library(dir: &Path, target: Target) -> PathBuf {
    match target {
        Target::Linux => dir.join("lib").join(LINUX_LIBRARY),
        Target::Windows => dir.join("bin").join(WINDOWS_LIBRARY),
    }
}

/// The unpacked, verified ONNX Runtime for `target` (fetched when it is not there yet);
/// returns the directory.
pub fn fetch(root: &Path, target: Target) -> Result<PathBuf> {
    let lock = read_lock(root)?;
    let target_dir = cargo_target_dir(root)?;
    let dir = target_dir
        .join("onnxruntime")
        .join(lock.build_name())
        .join(artifact_name(target));
    prebuilt::fetch_into(
        lock.artifact(target)?,
        &target_dir.join("onnxruntime").join("downloads"),
        &dir,
        BUILDINFO,
        |staging| {
            for file in [library(staging, target), staging.join("LICENSE")] {
                ensure!(
                    file.is_file(),
                    "the ONNX Runtime archive lacks {}",
                    file.display()
                );
            }
            if target == Target::Windows {
                for (dll, sha) in &lock.vc_runtime.dlls {
                    let file = staging.join("bin").join(dll);
                    let actual = crate::package::sha256_file(&file)
                        .with_context(|| format!("the ONNX Runtime archive lacks bin/{dll}"))?;
                    ensure!(
                        actual == *sha,
                        "bin/{dll} of the ONNX Runtime archive does not match onnxruntime.lock"
                    );
                }
            }
            Ok(())
        },
    )?;
    Ok(dir)
}

/// Adds this machine's ONNX Runtime (fetched) to `vars` as [`DYLIB_ENV`].
pub fn add_host_env(root: &Path, vars: &mut Vec<(String, String)>) -> Result<()> {
    let Some(target) = prebuilt::host_target() else {
        return Ok(());
    };
    let dir = fetch(root, target)?;
    vars.push((
        DYLIB_ENV.to_owned(),
        library(&dir, target).display().to_string(),
    ));
    Ok(())
}

/// Writes `onnxruntime/{LICENSE,ThirdPartyNotices.txt}` into the packages' licences folder.
pub fn stage_licenses(root: &Path, dest: &Path) -> Result<()> {
    let licenses = root.join("packaging/licenses/onnxruntime");
    let out = dest.join("onnxruntime");
    fs::create_dir_all(&out).with_context(|| format!("create {}", out.display()))?;
    for file in ["LICENSE", "ThirdPartyNotices.txt"] {
        fs::copy(licenses.join(file), out.join(file))
            .with_context(|| format!("copy {}", licenses.join(file).display()))?;
    }
    Ok(())
}

/// Writes `vc-runtime/LICENSE.txt` (Microsoft's licence terms for the Visual C++ runtime, as
/// its Redistributable shows them) into the Windows package's licences folder.
pub fn stage_windows_licenses(root: &Path, dest: &Path) -> Result<()> {
    let from = root.join("packaging/licenses/vc-runtime/LICENSE.txt");
    let out = dest.join("vc-runtime");
    fs::create_dir_all(&out).with_context(|| format!("create {}", out.display()))?;
    fs::copy(&from, out.join("LICENSE.txt")).with_context(|| format!("copy {}", from.display()))?;
    Ok(())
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
    fn ort_lock_parses() {
        let lock = read_lock(&workspace_root()).expect("the committed lock parses");
        assert!(lock.version.starts_with("1."), "{}", lock.version);
        assert!(
            lock.upstream.url.contains("nuget.org"),
            "{}",
            lock.upstream.url
        );
        assert!(lock.upstream.url.contains(&lock.version));
        for target in [Target::Linux, Target::Windows] {
            let artifact = lock.artifact(target).unwrap();
            check_sha256(&artifact.sha256).unwrap();
            assert!(artifact.url.contains(&format!(
                "/releases/download/onnxruntime-{}/",
                lock.build_name()
            )));
        }
        let text = fs::read_to_string(workspace_root().join(LOCK_PATH)).unwrap();
        assert!(parse_lock(&text.replace(&lock.upstream.sha256, "abc")).is_err());
        // The Visual C++ runtime: Microsoft's installer, every DLL pinned, no other DLL.
        assert!(lock.vc_runtime.version.starts_with("14."));
        assert!(
            lock.vc_runtime
                .installer
                .url
                .ends_with("/VC_redist.x64.exe")
        );
        assert_eq!(lock.vc_runtime.dlls.len(), VC_RUNTIME_DLLS.len());
        let sha = &lock.vc_runtime.dlls["vcruntime140.dll"];
        assert!(parse_lock(&text.replace(sha, "abc")).is_err());
        assert!(parse_lock(&text.replace("\"msvcp140_1.dll\"", "\"concrt140.dll\"")).is_err());
    }

    #[test]
    fn vc_runtime_licence_is_microsofts() {
        let scratch = tempfile::tempdir().unwrap();
        stage_windows_licenses(&workspace_root(), scratch.path()).unwrap();
        let license =
            fs::read_to_string(scratch.path().join("vc-runtime").join("LICENSE.txt")).unwrap();
        assert!(
            license.contains("MICROSOFT VISUAL C++ 2015 - 2022 RUNTIME"),
            "{license}"
        );
        assert!(license.contains("vcruntime140.dll"), "{license}");
        assert!(license.contains("14.44.35211.0"), "{license}");
    }

    #[test]
    fn notice_lists_onnxruntime_mit() {
        let root = workspace_root();
        let scratch = tempfile::tempdir().unwrap();
        stage_licenses(&root, scratch.path()).unwrap();
        let license =
            fs::read_to_string(scratch.path().join("onnxruntime").join("LICENSE")).unwrap();
        assert!(license.starts_with("MIT License"), "{license}");
        assert!(license.contains("Microsoft Corporation"));
        assert!(
            scratch
                .path()
                .join("onnxruntime/ThirdPartyNotices.txt")
                .is_file()
        );
    }

    /// `repack.sh` on a fake package: each archive holds exactly the library (on Windows with
    /// the pinned Visual C++ DLLs, nothing else of the folder), the two notices and
    /// buildinfo.txt (bash, tar and sha256sum: Linux only).
    #[cfg(target_os = "linux")]
    #[test]
    fn repack_keeps_only_lib_and_notices() {
        use std::process::Command;
        let scratch = tempfile::tempdir().unwrap();
        let package = scratch.path().join("pkg");
        for (path, body) in [
            ("runtimes/linux-x64/native/libonnxruntime.so", "elf"),
            (
                "runtimes/linux-x64/native/libonnxruntime_providers_shared.so",
                "x",
            ),
            ("runtimes/win-x64/native/onnxruntime.dll", "pe"),
            ("runtimes/win-x64/native/onnxruntime.lib", "x"),
            ("runtimes/osx-arm64/native/libonnxruntime.dylib", "x"),
            ("build/native/include/onnxruntime_c_api.h", "x"),
            ("LICENSE", "MIT License"),
            ("ThirdPartyNotices.txt", "notices"),
        ] {
            let file = package.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, body).unwrap();
        }
        // Fake Visual C++ DLLs, pinned in a copy of the lock.
        let vc = scratch.path().join("vc");
        fs::create_dir_all(&vc).unwrap();
        let mut lock_text = fs::read_to_string(workspace_root().join(LOCK_PATH)).unwrap();
        let committed = read_lock(&workspace_root()).unwrap();
        for (dll, sha) in &committed.vc_runtime.dlls {
            fs::write(vc.join(dll), dll.as_bytes()).unwrap();
            let fake = crate::package::sha256_file(&vc.join(dll)).unwrap();
            lock_text = lock_text.replace(sha.as_str(), &fake);
        }
        fs::write(vc.join("concrt140.dll"), "not shipped").unwrap();
        let lock_copy = scratch.path().join("onnxruntime.lock");
        fs::write(&lock_copy, &lock_text).unwrap();
        let out = scratch.path().join("out");
        let output = Command::new("bash")
            .arg(workspace_root().join("tools/onnxruntime/repack.sh"))
            .arg(&package)
            .arg(&vc)
            .arg(&out)
            .env("ORT_LOCK", &lock_copy)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let lines = String::from_utf8(output.stdout).unwrap();
        assert!(
            lines.contains("[artifacts.linux-x86_64]") && lines.contains("[artifacts.win-x64]")
        );
        let lock = read_lock(&workspace_root()).unwrap();
        for (artifact, lib) in [
            ("linux-x86_64", "lib/libonnxruntime.so.1"),
            ("win-x64", "bin/onnxruntime.dll"),
        ] {
            let archive = out.join(format!(
                "onnxruntime-{}-{artifact}.tar.gz",
                lock.build_name()
            ));
            let list = Command::new("tar")
                .arg("-tzf")
                .arg(&archive)
                .output()
                .unwrap();
            let mut files: Vec<String> = String::from_utf8(list.stdout)
                .unwrap()
                .lines()
                .filter(|line| !line.ends_with('/'))
                .map(str::to_owned)
                .collect();
            files.sort();
            let mut expected = vec![
                "LICENSE".to_owned(),
                "ThirdPartyNotices.txt".to_owned(),
                "buildinfo.txt".to_owned(),
                lib.to_owned(),
            ];
            if artifact == "win-x64" {
                expected.extend(VC_RUNTIME_DLLS.iter().map(|dll| format!("bin/{dll}")));
            }
            expected.sort();
            assert_eq!(files, expected, "{artifact}");
        }
    }
}
