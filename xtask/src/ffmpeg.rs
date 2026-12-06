//! `cargo xtask ffmpeg <fetch|build|env> [--target linux|windows]`: the LGPL FFmpeg that
//! Flaxative ships, pinned in `tools/ffmpeg/ffmpeg.lock`.
//!
//! - `fetch` downloads the prebuilt archive for the target (built by `tools/ffmpeg/build.sh`,
//!   attached to the release `ffmpeg-<version>-r<revision>`) into
//!   `<target dir>/ffmpeg/<version>-r<revision>/<artifact>/`, refuses a SHA-256 mismatch,
//!   unpacks it and checks that its `buildinfo.toml` says LGPL. A second fetch finds it there.
//! - `build` runs `tools/ffmpeg/build.sh` (for `.forgejo/workflows/ffmpeg.yaml`, and for
//!   developers without network access to the release).
//! - `env` prints the variables the Rust build (`rusty_ffmpeg`'s build script) and the tests
//!   need ([`env_vars`]).
//!
//! `cargo xtask ci` fetches for the host and applies [`env_vars`] to every cargo command it
//! runs; `cargo xtask package` bundles the fetched libraries.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use clap::ValueEnum;

use crate::package::{Target, cargo_target_dir};

/// The lock file, relative to the workspace root.
pub const LOCK_PATH: &str = "tools/ffmpeg/ffmpeg.lock";
/// The configure flags, relative to the workspace root.
pub const FLAGS_PATH: &str = "tools/ffmpeg/configure-flags.txt";
/// The build recipe, relative to the workspace root.
pub const BUILD_SCRIPT: &str = "tools/ffmpeg/build.sh";
/// What the archive records about the build.
pub const BUILDINFO: &str = "buildinfo.toml";

/// Committed pre-generated bindings, relative to the workspace root: one file per build and
/// artifact (`<version>-r<revision>-<artifact>.rs`), made by `tools/ffmpeg/gen-binding.sh`.
pub const BINDINGS_DIR: &str = "tools/ffmpeg/bindings";

/// Read by the build scripts of the crates that link FFmpeg (the dev `RUNPATH`).
pub const DIR_ENV: &str = "FLUXER_FFMPEG_DIR";

/// What to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Action {
    /// Download, verify and unpack the prebuilt archive.
    Fetch,
    /// Build the archive from source with `tools/ffmpeg/build.sh`.
    Build,
    /// Print the environment the Rust build, the tests and the built app need: FFmpeg, and
    /// on the host also eSpeak NG and ONNX Runtime (fetches first).
    Env,
}

/// One pinned source tarball.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub version: String,
    pub source_url: String,
    pub source_sha256: String,
}

pub use crate::prebuilt::{Artifact, artifact_name, check_sha256, host_target};

/// `tools/ffmpeg/ffmpeg.lock`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lock {
    pub revision: u32,
    pub ffmpeg: Source,
    pub dav1d: Source,
    pub nv_codec_headers: Source,
    /// By artifact name (`linux-x86_64`, `win-x64`).
    pub artifacts: BTreeMap<String, Artifact>,
}

impl Lock {
    /// `<version>-r<revision>`: the install directory's name and the release's suffix.
    pub fn build_name(&self) -> String {
        format!("{}-r{}", self.ffmpeg.version, self.revision)
    }

    /// The archive for `target`.
    pub fn artifact(&self, target: Target) -> Result<&Artifact> {
        let name = artifact_name(target);
        self.artifacts
            .get(name)
            .with_context(|| format!("{LOCK_PATH} has no [artifacts.{name}]"))
    }

    /// Where the release keeps a copy of `source`'s tarball: next to the archives.
    pub fn mirrored_source_url(&self, source: &Source) -> Result<String> {
        let archive = &self.artifact(Target::Linux)?.url;
        let (release, _) = archive
            .rsplit_once('/')
            .context("an artifact URL has no path")?;
        let (_, file) = source
            .source_url
            .rsplit_once('/')
            .context("a source URL has no path")?;
        Ok(format!("{release}/{file}"))
    }
}

/// Parses the lock and checks that every source and artifact is pinned by a SHA-256.
pub fn parse_lock(text: &str) -> Result<Lock> {
    let table: toml::Table = toml::from_str(text).context("parse ffmpeg.lock")?;
    let revision = table
        .get("revision")
        .and_then(toml::Value::as_integer)
        .context("ffmpeg.lock: no integer `revision`")?;
    let revision = u32::try_from(revision).context("ffmpeg.lock: `revision` out of range")?;
    let source = |name: &str| -> Result<Source> {
        let section = table
            .get(name)
            .and_then(toml::Value::as_table)
            .with_context(|| format!("ffmpeg.lock: no [{name}]"))?;
        let field = |key: &str| -> Result<String> {
            section
                .get(key)
                .and_then(toml::Value::as_str)
                .map(str::to_owned)
                .with_context(|| format!("ffmpeg.lock: [{name}] has no `{key}`"))
        };
        let source = Source {
            version: field("version")?,
            source_url: field("source_url")?,
            source_sha256: field("source_sha256")?,
        };
        check_sha256(&source.source_sha256).with_context(|| format!("ffmpeg.lock: [{name}]"))?;
        ensure!(
            source.source_url.starts_with("https://"),
            "ffmpeg.lock: [{name}] source_url must be https"
        );
        Ok(source)
    };
    let artifacts = crate::prebuilt::parse_artifacts(text, "ffmpeg.lock")?;
    Ok(Lock {
        revision,
        ffmpeg: source("ffmpeg")?,
        dav1d: source("dav1d")?,
        nv_codec_headers: source("nv_codec_headers")?,
        artifacts,
    })
}

/// Reads the lock of the workspace at `root`.
pub fn read_lock(root: &Path) -> Result<Lock> {
    let path = root.join(LOCK_PATH);
    let text = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    parse_lock(&text)
}

/// Flags and libraries that would make the build GPL, nonfree or (L)GPL version 3.
const FORBIDDEN_FLAGS: &[&str] = &["--enable-gpl", "--enable-nonfree", "--enable-version3"];
/// External libraries FFmpeg may only use under the GPL, a nonfree licence or version 3
/// (configure's `EXTERNAL_LIBRARY_GPL_LIST`, `_NONFREE_LIST` and `_VERSION3_LIST`, the ones
/// a playback build could be tempted by).
const FORBIDDEN_LIBRARIES: &[&str] = &[
    "libx264",
    "libx265",
    "libxvid",
    "libxavs",
    "libxavs2",
    "libdavs2",
    "libvidstab",
    "librubberband",
    "frei0r",
    "libcdio",
    "avisynth",
    "libfdk-aac",
    "libnpp",
    "cuda-nvcc",
    "cuda-sdk",
    "decklink",
    "libtls",
    "openssl",
    "libsmbclient",
    "libopencore-amrnb",
    "libopencore-amrwb",
    "libvo-amrwbenc",
    "liblensfun",
    "gmp",
    "libaribb24",
    "libuavs3d",
];

/// Checks `configure-flags.txt`: no line enables GPL, nonfree or version 3 code.
pub fn check_configure_flags(text: &str) -> Result<()> {
    let mut problems = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        if FORBIDDEN_FLAGS.contains(&line) {
            problems.push(line.to_owned());
        }
        if let Some(library) = line.strip_prefix("--enable-")
            && FORBIDDEN_LIBRARIES.contains(&library)
        {
            problems.push(line.to_owned());
        }
    }
    ensure!(
        problems.is_empty(),
        "{FLAGS_PATH} enables code that is not LGPL v2.1+: {}",
        problems.join(", ")
    );
    ensure!(
        text.lines()
            .any(|line| line.trim() == "--disable-everything"),
        "{FLAGS_PATH} must start from --disable-everything"
    );
    Ok(())
}

/// What `buildinfo.toml` of an archive says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildInfo {
    pub version: String,
    pub revision: u32,
    /// `avutil_license()` of the built library.
    pub license: String,
    /// The full configure line.
    pub configure: String,
}

/// Parses `buildinfo.toml` and refuses a build whose licence is not LGPL v2.1 or later.
pub fn check_buildinfo(text: &str) -> Result<BuildInfo> {
    let table: toml::Table = toml::from_str(text).context("parse buildinfo.toml")?;
    let field = |key: &str| -> Result<String> {
        table
            .get(key)
            .and_then(toml::Value::as_str)
            .map(str::to_owned)
            .with_context(|| format!("buildinfo.toml has no `{key}`"))
    };
    let revision = table
        .get("revision")
        .and_then(toml::Value::as_integer)
        .and_then(|value| u32::try_from(value).ok())
        .context("buildinfo.toml has no `revision`")?;
    let info = BuildInfo {
        version: field("version")?,
        revision,
        license: field("license")?,
        configure: plain_command_line(&field("configure")?),
    };
    // FFmpeg's strings: "LGPL version 2.1 or later", "LGPL version 3 or later",
    // "GPL version 2 or later", "GPL version 3 or later", "nonfree and unredistributable".
    ensure!(
        info.license.starts_with("LGPL version 2.1"),
        "the FFmpeg build says its licence is `{}`, not `LGPL version 2.1 or later`; \
         Flaxative may only ship LGPL v2.1+ FFmpeg",
        info.license
    );
    for forbidden in FORBIDDEN_FLAGS {
        ensure!(
            !info
                .configure
                .split_whitespace()
                .any(|arg| arg == *forbidden),
            "the FFmpeg build was configured with {forbidden}"
        );
    }
    Ok(info)
}

/// A command line written with `printf %q` (`abuffer\,abuffersink`), as a plain line: every
/// backslash escape becomes the character it escapes. The flags hold no spaces or quotes, so
/// the plain line runs the same configure.
fn plain_command_line(line: &str) -> String {
    let mut plain = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => plain.extend(chars.next()),
            c => plain.push(c),
        }
    }
    plain
}

/// Where the archive for `target` is unpacked.
pub fn install_dir(target_dir: &Path, lock: &Lock, target: Target) -> PathBuf {
    target_dir
        .join("ffmpeg")
        .join(lock.build_name())
        .join(artifact_name(target))
}

/// The committed bindings for `target`'s archive of the locked build, if the repository has
/// them (Windows: the runners have no libclang for `rusty_ffmpeg`'s bindgen).
pub fn committed_binding(root: &Path, lock: &Lock, target: Target) -> Option<PathBuf> {
    let path = root.join(BINDINGS_DIR).join(format!(
        "{}-{}.rs",
        lock.build_name(),
        artifact_name(target)
    ));
    path.is_file().then_some(path)
}

/// The unpacked, verified FFmpeg for `target`: fetched when it is not there yet. The committed
/// bindings for it, if any, are installed as its `binding.rs` ([`install_binding`]), which
/// [`env_vars`] then names in `FFMPEG_BINDING_PATH`.
pub fn fetch(root: &Path, target: Target) -> Result<PathBuf> {
    let lock = read_lock(root)?;
    let target_dir = cargo_target_dir(root)?;
    let dir = install_dir(&target_dir, &lock, target);
    let artifact = lock.artifact(target)?;
    fetch_into(artifact, &target_dir.join("ffmpeg").join("downloads"), &dir)?;
    if let Some(binding) = committed_binding(root, &lock, target) {
        install_binding(&binding, &dir)?;
    }
    Ok(dir)
}

/// Copies `binding` to `<dir>/binding.rs` unless that already holds the same bytes (an
/// unchanged file keeps its timestamp, so nothing is rebuilt).
pub fn install_binding(binding: &Path, dir: &Path) -> Result<()> {
    let text = fs::read(binding).with_context(|| format!("read {}", binding.display()))?;
    let installed = dir.join("binding.rs");
    if fs::read(&installed).ok().as_deref() == Some(text.as_slice()) {
        return Ok(());
    }
    fs::write(&installed, text).with_context(|| format!("write {}", installed.display()))
}

/// Downloads `artifact` into `downloads` (unless a verified copy is there), unpacks it into
/// `dir` and checks its `buildinfo.toml`. A complete `dir` is reused as it is.
pub fn fetch_into(artifact: &Artifact, downloads: &Path, dir: &Path) -> Result<BuildInfo> {
    let read = |dir: &Path| -> Result<BuildInfo> {
        let text = fs::read_to_string(dir.join(BUILDINFO))
            .with_context(|| format!("{} has no {BUILDINFO}", dir.display()))?;
        check_buildinfo(&text)
    };
    crate::prebuilt::fetch_into(artifact, downloads, dir, BUILDINFO, |staging| {
        read(staging).map(|_| ())
    })?;
    read(dir)
}

/// The variables for building and testing against the FFmpeg unpacked in `dir`, for
/// `target`: what `rusty_ffmpeg`'s build script reads, [`DIR_ENV`], and the library search
/// path of test binaries (`path` is the current `LD_LIBRARY_PATH` or `PATH`).
pub fn env_vars(dir: &Path, target: Target, path: Option<&str>) -> Vec<(String, String)> {
    let show = |path: PathBuf| path.display().to_string();
    let mut vars = vec![(DIR_ENV.to_owned(), show(dir.to_path_buf()))];
    let (search, separator, libs) = match target {
        Target::Linux => {
            vars.push((
                "FFMPEG_PKG_CONFIG_PATH".to_owned(),
                show(dir.join("lib").join("pkgconfig")),
            ));
            ("LD_LIBRARY_PATH", ':', dir.join("lib"))
        }
        Target::Windows => {
            vars.push(("FFMPEG_INCLUDE_DIR".to_owned(), show(dir.join("include"))));
            // A directory: rusty_ffmpeg links the import libraries in it dynamically.
            vars.push(("FFMPEG_DLL_PATH".to_owned(), show(dir.join("lib"))));
            ("PATH", ';', dir.join("bin"))
        }
    };
    let binding = dir.join("binding.rs");
    if binding.is_file() {
        vars.push(("FFMPEG_BINDING_PATH".to_owned(), show(binding)));
    }
    let libs = show(libs);
    let value = match path.filter(|path| !path.is_empty()) {
        Some(path) => format!("{libs}{separator}{path}"),
        None => libs,
    };
    vars.push((search.to_owned(), value));
    vars
}

/// The variables for building and testing on this machine, after fetching (used by `ci`).
pub fn host_env(root: &Path) -> Result<Vec<(String, String)>> {
    let Some(target) = host_target() else {
        return Ok(Vec::new());
    };
    let dir = fetch(root, target)?;
    let search = match target {
        Target::Linux => "LD_LIBRARY_PATH",
        Target::Windows => "PATH",
    };
    let current = env::var(search).ok();
    Ok(env_vars(&dir, target, current.as_deref()))
}

/// `cargo xtask ffmpeg <action> [--target …]`.
pub fn run(
    root: &Path,
    action: Action,
    target: Option<Target>,
    out_dir: Option<&Path>,
) -> Result<()> {
    let target = match target.or_else(host_target) {
        Some(target) => target,
        None => bail!("FFmpeg is shipped for linux and windows only; pass --target"),
    };
    match action {
        Action::Fetch => {
            let dir = fetch(root, target)?;
            eprintln!("==> xtask ffmpeg: {}", dir.display());
            Ok(())
        }
        Action::Env => {
            let dir = fetch(root, target)?;
            let search = match target {
                Target::Linux => "LD_LIBRARY_PATH",
                Target::Windows => "PATH",
            };
            let current = env::var(search).ok();
            let mut vars = env_vars(&dir, target, current.as_deref());
            // The other pinned prebuilt libraries (read aloud), as `cargo xtask ci` sets them:
            // the app links eSpeak NG, and Windows has no RUNPATH, so without its DLL on PATH
            // the built app does not start (run 621's stale-build guard).
            if host_target() == Some(target) {
                crate::espeak_ng::add_host_env(root, &mut vars)?;
                crate::onnxruntime::add_host_env(root, &mut vars)?;
            }
            for (name, value) in vars {
                if cfg!(windows) {
                    println!("$env:{name} = '{}'", value.replace('\'', "''"));
                } else {
                    println!("export {name}='{}'", value.replace('\'', "'\\''"));
                }
            }
            Ok(())
        }
        Action::Build => {
            // Before the long build, not after it (build.sh checks config.h as well).
            let flags = root.join(FLAGS_PATH);
            check_configure_flags(
                &fs::read_to_string(&flags).with_context(|| format!("read {}", flags.display()))?,
            )?;
            let out = match out_dir {
                Some(dir) => dir.to_path_buf(),
                None => cargo_target_dir(root)?.join("ffmpeg").join("build"),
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
    use crate::package::sha256_file;
    use crate::prebuilt::tar;

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask lives under the workspace root")
            .to_path_buf()
    }

    fn sha(c: char) -> String {
        std::iter::repeat_n(c, 64).collect()
    }

    fn lock_text(artifacts: &str) -> String {
        format!(
            "revision = 2\n\
             [ffmpeg]\nversion = \"8.0.3\"\nsource_url = \"https://ffmpeg.org/releases/ffmpeg-8.0.3.tar.xz\"\nsource_sha256 = \"{a}\"\n\
             [dav1d]\nversion = \"1.5.4\"\nsource_url = \"https://example.org/dav1d-1.5.4.tar.xz\"\nsource_sha256 = \"{b}\"\n\
             [nv_codec_headers]\nversion = \"13.0.19.0\"\nsource_url = \"https://example.org/nv.tar.gz\"\nsource_sha256 = \"{c}\"\n\
             {artifacts}",
            a = sha('a'),
            b = sha('b'),
            c = sha('c'),
        )
    }

    #[test]
    fn ffmpeg_lock_parses_and_pins_every_sha256() {
        let lock = read_lock(&workspace_root()).expect("the committed lock parses");
        assert!(lock.revision >= 1);
        assert!(
            lock.ffmpeg.version.starts_with("8.0."),
            "rsmpeg 0.18 binds FFmpeg 8.0: {}",
            lock.ffmpeg.version
        );
        for target in [Target::Linux, Target::Windows] {
            let artifact = lock.artifact(target).expect("both archives are pinned");
            check_sha256(&artifact.sha256).unwrap();
            assert!(
                artifact
                    .url
                    .contains(&format!("/releases/download/ffmpeg-{}/", lock.build_name())),
                "{}",
                artifact.url
            );
        }
        // The release keeps the sources the archives were built from.
        let mirrored = lock.mirrored_source_url(&lock.ffmpeg).unwrap();
        assert!(
            mirrored.ends_with(&format!(
                "/ffmpeg-{}/ffmpeg-{}.tar.xz",
                lock.build_name(),
                lock.ffmpeg.version
            )),
            "{mirrored}"
        );

        // A missing or malformed checksum is refused.
        let artifacts = format!(
            "[artifacts.linux-x86_64]\nurl = \"https://x/y.tar.gz\"\nsha256 = \"{}\"\n",
            sha('d')
        );
        assert!(parse_lock(&lock_text(&artifacts)).is_ok());
        let short = "[artifacts.linux-x86_64]\nurl = \"https://x/y.tar.gz\"\nsha256 = \"abc\"\n";
        assert!(parse_lock(&lock_text(short)).is_err());
        let upper = format!(
            "[artifacts.win-x64]\nurl = \"https://x/y.tar.gz\"\nsha256 = \"{}\"\n",
            sha('D')
        );
        assert!(parse_lock(&lock_text(&upper)).is_err());
        let missing = lock_text("").replace(&format!("source_sha256 = \"{}\"\n", sha('b')), "");
        assert!(parse_lock(&missing).is_err());
    }

    #[test]
    fn configure_flags_have_no_gpl_nonfree_or_version3() {
        let path = workspace_root().join(FLAGS_PATH);
        let text = fs::read_to_string(&path).unwrap();
        check_configure_flags(&text).unwrap();
        for line in ["--enable-libdav1d", "--enable-vaapi", "--enable-nvdec"] {
            assert!(text.lines().any(|l| l.trim() == line), "{line}");
        }
        for bad in [
            "--enable-gpl",
            "--enable-nonfree",
            "--enable-version3",
            "--enable-libx264",
        ] {
            let error = check_configure_flags(&format!("--disable-everything\n{bad}\n"))
                .unwrap_err()
                .to_string();
            assert!(error.contains(bad), "{error}");
        }
        // Comments may name them.
        check_configure_flags("--disable-everything\n# never --enable-gpl\n").unwrap();
    }

    fn buildinfo(license: &str, configure: &str) -> String {
        format!(
            "version = \"8.0.3\"\nrevision = 1\ntarget = \"linux-x86_64\"\nlicense = \"{license}\"\nconfigure = '''{configure}'''\n"
        )
    }

    #[test]
    fn buildinfo_must_say_lgpl() {
        let info = check_buildinfo(&buildinfo(
            "LGPL version 2.1 or later",
            "./configure --disable-everything",
        ))
        .unwrap();
        assert_eq!(info.version, "8.0.3");
        assert_eq!(info.revision, 1);
        for license in [
            "GPL version 2 or later",
            "GPL version 3 or later",
            "LGPL version 3 or later",
            "nonfree and unredistributable",
        ] {
            let error = check_buildinfo(&buildinfo(license, "./configure"))
                .unwrap_err()
                .to_string();
            assert!(error.contains(license), "{error}");
        }
        assert!(
            check_buildinfo(&buildinfo(
                "LGPL version 2.1 or later",
                "./configure --enable-gpl"
            ))
            .is_err()
        );
        assert!(check_buildinfo("version = \"8.0.3\"\n").is_err());
    }

    /// Archives up to r1 wrote the line with `printf %q` (`abuffer\,abuffersink`); the
    /// notice shows it as a plain command a person can paste.
    #[test]
    fn buildinfo_configure_line_is_plain() {
        let info = check_buildinfo(&buildinfo(
            "LGPL version 2.1 or later",
            r"./configure --disable-everything --enable-filter=abuffer\,abuffersink\,atempo",
        ))
        .unwrap();
        assert_eq!(
            info.configure,
            "./configure --disable-everything --enable-filter=abuffer,abuffersink,atempo"
        );
        let plain = "./configure --enable-decoder=h264,hevc";
        let info = check_buildinfo(&buildinfo("LGPL version 2.1 or later", plain)).unwrap();
        assert_eq!(info.configure, plain);
    }

    /// An archive holding `buildinfo` as `buildinfo.toml`, made with the same `tar` fetch uses.
    fn archive(dir: &Path, buildinfo: &str) -> PathBuf {
        let content = dir.join("content");
        fs::create_dir_all(content.join("lib")).unwrap();
        fs::write(content.join(BUILDINFO), buildinfo).unwrap();
        fs::write(content.join("lib").join("libavutil.so.60"), b"not really").unwrap();
        let file = dir.join("ffmpeg-test.tar.gz");
        let status = Command::new(tar())
            .arg("-czf")
            .arg(&file)
            .arg("-C")
            .arg(&content)
            .args([BUILDINFO, "lib"])
            .status()
            .unwrap();
        assert!(status.success());
        file
    }

    fn file_url(path: &Path) -> String {
        let path = path.display().to_string().replace('\\', "/");
        if path.starts_with('/') {
            format!("file://{path}")
        } else {
            format!("file:///{path}")
        }
    }

    #[test]
    fn fetch_refuses_a_wrong_checksum() {
        let scratch = tempfile::tempdir().unwrap();
        let file = archive(
            scratch.path(),
            &buildinfo("LGPL version 2.1 or later", "./configure"),
        );
        let downloads = scratch.path().join("downloads");
        let dir = scratch.path().join("install");

        let wrong = Artifact {
            url: file_url(&file),
            sha256: sha('0'),
        };
        let error = fetch_into(&wrong, &downloads, &dir)
            .unwrap_err()
            .to_string();
        assert!(error.contains("SHA-256"), "{error}");
        assert!(!dir.exists(), "nothing is unpacked");
        assert!(
            fs::read_dir(&downloads).unwrap().next().is_none(),
            "no unverified file is left behind"
        );

        let right = Artifact {
            url: file_url(&file),
            sha256: sha256_file(&file).unwrap(),
        };
        let info = fetch_into(&right, &downloads, &dir).unwrap();
        assert_eq!(info.license, "LGPL version 2.1 or later");
        assert!(dir.join("lib").join("libavutil.so.60").is_file());
        // Fetched once: the second call finds it.
        fs::remove_file(&file).unwrap();
        fetch_into(&right, &downloads, &dir).unwrap();

        // A correctly downloaded GPL build is refused too.
        let gpl_dir = scratch.path().join("gpl");
        fs::create_dir_all(&gpl_dir).unwrap();
        let gpl = archive(
            &gpl_dir,
            &buildinfo("GPL version 2 or later", "./configure"),
        );
        let artifact = Artifact {
            url: file_url(&gpl),
            sha256: sha256_file(&gpl).unwrap(),
        };
        let install = scratch.path().join("gpl-install");
        assert!(fetch_into(&artifact, &scratch.path().join("dl2"), &install).is_err());
        assert!(!install.exists());
    }

    #[test]
    fn env_names_the_variables_for_each_target() {
        let dir = Path::new("/t/ffmpeg/8.0.3-r1/x");
        let names = |vars: &[(String, String)]| -> Vec<String> {
            vars.iter().map(|(name, _)| name.clone()).collect()
        };
        let value = |vars: &[(String, String)], name: &str| -> String {
            vars.iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| panic!("no {name}"))
        };

        let linux = env_vars(dir, Target::Linux, Some("/usr/lib"));
        assert_eq!(
            names(&linux),
            [
                "FLUXER_FFMPEG_DIR",
                "FFMPEG_PKG_CONFIG_PATH",
                "LD_LIBRARY_PATH"
            ]
        );
        assert_eq!(
            value(&linux, "FLUXER_FFMPEG_DIR"),
            dir.display().to_string()
        );
        assert!(value(&linux, "FFMPEG_PKG_CONFIG_PATH").ends_with("pkgconfig"));
        assert_eq!(
            value(&linux, "LD_LIBRARY_PATH"),
            format!("{}:/usr/lib", dir.join("lib").display())
        );

        let windows = env_vars(dir, Target::Windows, None);
        assert_eq!(
            names(&windows),
            [
                "FLUXER_FFMPEG_DIR",
                "FFMPEG_INCLUDE_DIR",
                "FFMPEG_DLL_PATH",
                "PATH"
            ]
        );
        assert_eq!(
            value(&windows, "PATH"),
            dir.join("bin").display().to_string()
        );

        // Pre-generated bindings are used when the archive has them.
        let scratch = tempfile::tempdir().unwrap();
        fs::write(scratch.path().join("binding.rs"), "").unwrap();
        let with_binding = env_vars(scratch.path(), Target::Windows, Some("C:\\x"));
        assert!(names(&with_binding).contains(&"FFMPEG_BINDING_PATH".to_owned()));
        assert!(value(&with_binding, "PATH").ends_with(";C:\\x"));
    }

    #[test]
    fn install_binding_copies_only_when_it_changed() {
        let scratch = tempfile::tempdir().unwrap();
        let source = scratch.path().join("committed.rs");
        let dir = scratch.path().join("win-x64");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&source, "pub const A: u32 = 1;").unwrap();

        install_binding(&source, &dir).unwrap();
        let installed = dir.join("binding.rs");
        assert_eq!(
            fs::read_to_string(&installed).unwrap(),
            "pub const A: u32 = 1;"
        );
        let first = fs::metadata(&installed).unwrap().modified().unwrap();

        // Same bytes: left alone.
        std::thread::sleep(std::time::Duration::from_millis(20));
        install_binding(&source, &dir).unwrap();
        assert_eq!(fs::metadata(&installed).unwrap().modified().unwrap(), first);

        // A regenerated binding replaces the installed one.
        fs::write(&source, "pub const A: u32 = 2;").unwrap();
        install_binding(&source, &dir).unwrap();
        assert_eq!(
            fs::read_to_string(&installed).unwrap(),
            "pub const A: u32 = 2;"
        );
    }

    /// The Windows jobs have no libclang: `rusty_ffmpeg` builds there only from the committed
    /// bindings, so they must exist for the locked build and be Windows x64 ones.
    #[test]
    fn committed_windows_binding_matches_the_lock() {
        let root = workspace_root();
        let lock = read_lock(&root).unwrap();
        let path = committed_binding(&root, &lock, Target::Windows).unwrap_or_else(|| {
            panic!(
                "no {BINDINGS_DIR}/{}-win-x64.rs: run tools/ffmpeg/gen-binding.sh",
                lock.build_name()
            )
        });
        let text = fs::read_to_string(path).unwrap();
        let header = text.lines().next().unwrap();
        assert!(
            header.contains(&format!("FFmpeg {} win-x64", lock.build_name())),
            "{header}"
        );
        // LLP64 and the Windows `va_list`, not the Linux (`__va_list_tag`) one.
        assert!(text.contains("pub type __builtin_va_list = *mut ::std::os::raw::c_char;"));
        assert!(!text.contains("__va_list_tag"));
        // MSVC enums are `int` (rsmpeg relies on it: `av_parser_init`), GNU ones `unsigned`.
        assert!(text.contains("pub type AVCodecID = ::std::os::raw::c_int;"));
        // No committed bindings for Linux: its job generates them with libclang.
        assert!(committed_binding(&root, &lock, Target::Linux).is_none());
    }
}
