//! Content-tied modification times for a fresh CI checkout (#1532).
//!
//!     rustc --edition 2021 -O tools/ci/stable_mtimes.rs -o <dir>/stable-mtimes
//!     <dir>/stable-mtimes <repo> <stamp file inside CARGO_TARGET_DIR>
//!
//! Cargo decides whether a path crate (a workspace member, a vendored `third_party/` patch) is
//! fresh by comparing the modification times of its source files (from rustc's dep-info, a
//! build script's `rerun-if-changed` paths, or every file of the package) with the time the
//! cached artifact was built. A fresh checkout gives every file the time of the checkout, so
//! every path crate and everything above it is rebuilt on every run, in every cargo command.
//!
//! This program gives every tracked file and directory a time that depends on its content
//! instead: the start time of the first run, on this target dir, since which the file has had
//! its current git blob (a directory: its git tree) without interruption. The stamp file keeps,
//! for each path, the object id, the size in the working tree and that time.
//!
//! Why this cannot reuse a stale artifact: an artifact built from other content than the
//! file's current one was built in an earlier run than the one in which the current content
//! was first seen (only the latest content of each path is kept, and any change resets its
//! time to the run's start), so the file is newer than the artifact and cargo rebuilds it.
//! An artifact built from the current content was built after that run started, so the file
//! is older and cargo reuses it. A blanket old date (the server fork's bug: every file at
//! 2000-01-01, and a stale binary shipped under a new tag) would make both look fresh.
//!
//! The argument holds only if every build into the target dir runs this first, inside the
//! same hold of the target dir's lock as the build: ci.yaml, release.yaml and preview.yaml
//! all do. A build that skips it would leave artifacts this program cannot know about.
//! Deleting the stamp file is always safe (everything then counts as new, as before).
//!
//! The stamps also record the source path as given (the workspace root as cargo sees it). Paths
//! inside them are relative to it, but compiled artifacts are not: test binaries bake
//! `CARGO_MANIFEST_DIR` in and read fixtures from it at run time, and cargo does not count the
//! workspace path in a crate's freshness. So when the path differs from the recorded one the
//! stamps are dropped and everything counts as new (every path crate is rebuilt with the new
//! path); the Windows jobs run cargo from one fixed path (tools/ci/windows-build.ps1) so that
//! this does not happen there (runs 577 and 578 reused test binaries that looked for their
//! fixtures in the previous job's checkout).
//!
//! Files with uncommitted changes (and the directories above them) get the run's start time
//! and no stamp, so they count as new again next time. The size check catches a working-tree
//! file whose bytes differ from what the blob id suggests (eol conversion, an LFS pointer).
//!
//! Plain `std` only, so it compiles with `rustc` alone before any cargo command runs.
//!
//! `STABLE_MTIMES_NOW=<Unix seconds>` replaces the run's start time; only its test
//! (`xtask/tests/stable_mtimes.rs`) sets it, so that it need not wait a second between runs.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, FileTimes};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const HEADER: &str = "fluxer-native stable-mtimes v2";

#[derive(Clone, PartialEq, Eq)]
struct Key {
    kind: char,
    id: String,
    size: u64,
}

struct Stamp {
    key: Key,
    since: u64,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {
        eprintln!("usage: stable-mtimes <repo> <stamp-file>");
        return ExitCode::from(64);
    }
    let repo = PathBuf::from(&args[1]);
    let stamp_file = PathBuf::from(&args[2]);
    match run(&repo, &stamp_file) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            // Whatever happened, no stamp file may outlive a run that did not finish writing
            // it: without one, everything counts as new next time (safe, only slower).
            eprintln!("stable-mtimes: {err}; every file keeps its checkout time");
            match fs::remove_file(&stamp_file) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("stable-mtimes: cannot remove {}: {e}", stamp_file.display());
                    ExitCode::FAILURE
                }
            }
        }
    }
}

fn run(repo: &Path, stamp_file: &Path) -> Result<(), String> {
    // Whole seconds, rounded down: never later than the run's start.
    let now = match std::env::var("STABLE_MTIMES_NOW") {
        Ok(given) => given
            .trim()
            .parse()
            .map_err(|e| format!("STABLE_MTIMES_NOW={given}: {e}"))?,
        Err(_) => SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs(),
    };

    let dirty = dirty_paths(repo)?;
    let mut current: BTreeMap<String, Key> = BTreeMap::new();

    // Tracked files: `<mode> <blob> <stage>\t<path>`.
    for record in git(repo, &["ls-files", "-s", "-z"])?.split('\0') {
        let Some((meta, path)) = record.split_once('\t') else {
            continue;
        };
        let mut parts = meta.split(' ');
        let (Some(mode), Some(id)) = (parts.next(), parts.next()) else {
            continue;
        };
        // Submodules and symbolic links are left alone.
        if mode == "160000" || mode == "120000" {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(repo.join(path)) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        current.insert(
            path.to_owned(),
            Key {
                kind: 'f',
                id: format!("{mode}:{id}"),
                size: meta.len(),
            },
        );
    }
    // Tracked directories, with the id of their tree (it changes with anything below them):
    // cargo reads a directory's own time when a build script names it in `rerun-if-changed`.
    for record in git(repo, &["ls-tree", "-r", "-d", "-z", "HEAD"])?.split('\0') {
        let Some((meta, path)) = record.split_once('\t') else {
            continue;
        };
        let Some(id) = meta.split(' ').nth(2) else {
            continue;
        };
        if repo.join(path).is_dir() {
            current.insert(
                path.to_owned(),
                Key {
                    kind: 'd',
                    id: id.to_owned(),
                    size: 0,
                },
            );
        }
    }

    let source = repo.to_string_lossy().into_owned();
    let (recorded, previous) = load(stamp_file);
    let previous = match recorded {
        Some(old) if old != source => {
            println!(
                "stable-mtimes: the source path was {old}, now {source}: the stamps are dropped \
                 and every file counts as new (artifacts bake the old path in)"
            );
            HashMap::new()
        }
        _ => previous,
    };
    let mut since: BTreeMap<String, u64> = BTreeMap::new();
    let mut changed: BTreeMap<String, usize> = BTreeMap::new();
    let mut kept = 0usize;
    for (path, key) in &current {
        let reuse = !dirty.contains(path)
            && previous
                .get(path)
                .is_some_and(|old| old.key == *key && old.since <= now);
        let t = if reuse {
            kept += 1;
            previous[path].since
        } else {
            if key.kind == 'f' {
                *changed.entry(group(path)).or_default() += 1;
            }
            now
        };
        since.insert(path.clone(), t);
    }

    // The stamps first, then the times: a run killed in between leaves stamps that describe
    // what it saw, which is all the next run needs.
    let mut out = String::new();
    out.push_str(HEADER);
    out.push('\0');
    out.push_str(&source);
    out.push('\0');
    for (path, key) in &current {
        if dirty.contains(path) {
            continue;
        }
        out.push_str(&format!(
            "{} {} {} {} {}\0",
            key.kind, key.id, key.size, since[path], path
        ));
    }
    if let Some(dir) = stamp_file.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    }
    let tmp = stamp_file.with_extension("partial");
    {
        let mut f = File::create(&tmp).map_err(|e| format!("create {}: {e}", tmp.display()))?;
        f.write_all(out.as_bytes())
            .map_err(|e| format!("write {}: {e}", tmp.display()))?;
        f.sync_all()
            .map_err(|e| format!("sync {}: {e}", tmp.display()))?;
    }
    fs::rename(&tmp, stamp_file).map_err(|e| format!("rename to {}: {e}", stamp_file.display()))?;

    // Files first, then directories (setting a file's time leaves its directory's alone).
    let mut failed = 0usize;
    for kind in ['f', 'd'] {
        for (path, _) in current.iter().filter(|(_, k)| k.kind == kind) {
            let t = UNIX_EPOCH + Duration::from_secs(since[path]);
            if let Err(e) = set_mtime(&repo.join(path), kind == 'd', t) {
                failed += 1;
                if failed <= 5 {
                    eprintln!("stable-mtimes: {path}: {e} (keeps its checkout time)");
                }
            }
        }
    }

    let files = current.values().filter(|k| k.kind == 'f').count();
    println!(
        "stable-mtimes: {files} files and {} directories; {kept} unchanged since an earlier run \
         (time kept), {} new or changed (time of this run){}",
        current.len() - files,
        current.len() - kept,
        if failed > 0 {
            format!(", {failed} could not be set")
        } else {
            String::new()
        }
    );
    if previous.is_empty() {
        println!("stable-mtimes: no stamps from an earlier run: everything counts as new");
    } else {
        for (group, n) in &changed {
            println!("stable-mtimes: changed: {group} ({n} files)");
        }
    }
    Ok(())
}

/// The top two path components, for the log: `crates/flaxative-ui`, `third_party/livekit`.
fn group(path: &str) -> String {
    let mut parts = path.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(a), Some(b), Some(_)) => format!("{a}/{b}"),
        (Some(a), Some(_), None) => a.to_owned(),
        _ => ".".to_owned(),
    }
}

/// Paths with uncommitted changes (staged or not), and every directory above them.
fn dirty_paths(repo: &Path) -> Result<HashSet<String>, String> {
    let status = git(
        repo,
        &[
            // Without the LFS filters: files that a .gitattributes marks for LFS but that were
            // committed as plain blobs (third_party/cosmic-text's fonts) would otherwise look
            // modified on a machine with git-lfs installed, on every run.
            "-c",
            "filter.lfs.process=",
            "-c",
            "filter.lfs.clean=",
            "-c",
            "filter.lfs.required=false",
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=no",
        ],
    )?;
    let mut dirty = HashSet::new();
    let mut records = status.split('\0');
    while let Some(record) = records.next() {
        if record.len() < 4 {
            continue;
        }
        let (code, path) = record.split_at(3);
        let mut paths = vec![path.to_owned()];
        // A rename or copy is followed by its source path.
        if code.starts_with('R') || code.starts_with('C') {
            if let Some(from) = records.next() {
                paths.push(from.to_owned());
            }
        }
        for path in paths {
            let mut p = path.trim_end_matches('/').to_owned();
            dirty.insert(p.clone());
            while let Some(i) = p.rfind('/') {
                p.truncate(i);
                dirty.insert(p.clone());
            }
        }
    }
    Ok(dirty)
}

/// The recorded source path and the stamps; none of either for a missing or unknown file.
fn load(stamp_file: &Path) -> (Option<String>, HashMap<String, Stamp>) {
    let mut stamps = HashMap::new();
    let Ok(bytes) = fs::read(stamp_file) else {
        return (None, stamps);
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return (None, stamps);
    };
    let mut records = text.split('\0');
    if records.next() != Some(HEADER) {
        return (None, stamps);
    }
    let Some(source) = records.next() else {
        return (None, stamps);
    };
    for record in records {
        let mut parts = record.splitn(5, ' ');
        let (Some(kind), Some(id), Some(size), Some(since), Some(path)) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            continue;
        };
        let (Some(kind), Ok(size), Ok(since)) = (
            kind.chars().next(),
            size.parse::<u64>(),
            since.parse::<u64>(),
        ) else {
            continue;
        };
        stamps.insert(
            path.to_owned(),
            Stamp {
                key: Key {
                    kind,
                    id: id.to_owned(),
                    size,
                },
                since,
            },
        );
    }
    (Some(source.to_owned()), stamps)
}

fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .map_err(|e| format!("run git {}: {e}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout)
        .map_err(|_| format!("git {}: output is not UTF-8", args.join(" ")))
}

fn set_mtime(path: &Path, dir: bool, t: SystemTime) -> std::io::Result<()> {
    let times = FileTimes::new().set_modified(t).set_accessed(t);
    open_for_times(path, dir)?.set_times(times)
}

#[cfg(unix)]
fn open_for_times(path: &Path, dir: bool) -> std::io::Result<File> {
    // futimens with explicit times needs ownership, not write access: a read-only open
    // works for files and directories alike.
    let _ = dir;
    File::open(path)
}

#[cfg(windows)]
fn open_for_times(path: &Path, dir: bool) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let mut options = fs::OpenOptions::new();
    options.access_mode(FILE_WRITE_ATTRIBUTES);
    if dir {
        options.custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    }
    options.open(path)
}
