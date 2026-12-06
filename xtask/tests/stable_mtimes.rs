//! `tools/ci/stable_mtimes.rs`, the CI's content-tied file times (#1532), on a scratch git
//! repository: unchanged files keep the time of the run that first saw their content, a changed
//! file gets the new run's time (also when it changes back to older content), a directory follows
//! its git tree, files with uncommitted changes get the run's time and no stamp, and stamps
//! recorded under another source path are dropped.
//!
//! The program is compiled with plain `rustc`, as the workflows do. Needs `git` (both runners
//! have it). Each run's time is in whole seconds; rather than wait a second between runs, the
//! test gives each run its time (`STABLE_MTIMES_NOW`), ten seconds after the last.

use std::fs::{self, File, FileTimes};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn workspace_root() -> PathBuf {
    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    manifest_dir
        .parent()
        .expect("xtask lives directly under the workspace root")
        .to_path_buf()
}

fn git(repo: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(["-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"])
        .args(args)
        .status()
        .expect("run git");
    assert!(status.success(), "git {args:?} failed");
}

fn mtime(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .expect("read a modification time")
        .duration_since(UNIX_EPOCH)
        .expect("after 1970")
        .as_secs()
}

/// The time the next run is given: ten seconds after the last one's, starting from now.
fn next_run_time() -> u64 {
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after 1970")
        .as_secs();
    let previous = LAST
        .fetch_update(
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
            |last| Some(now.max(last + 10)),
        )
        .expect("the closure always gives a time");
    now.max(previous + 10)
}

/// Runs the stamper at the next run time and returns that time (whole seconds) and its report.
fn stamp(bin: &Path, repo: &Path, stamps: &Path) -> (u64, String) {
    let before = next_run_time();
    let output = Command::new(bin)
        .env("STABLE_MTIMES_NOW", before.to_string())
        .arg(repo)
        .arg(stamps)
        .output()
        .expect("run the stamper");
    let report = String::from_utf8_lossy(&output.stdout).into_owned()
        + &String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "the stamper failed:\n{report}");
    (before, report)
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("create a directory");
    fs::write(path, text).expect("write a file");
}

#[test]
fn file_times_follow_content_not_checkout() {
    let tmp = tempfile::tempdir().expect("a temporary directory");
    let bin = tmp
        .path()
        .join(format!("stable-mtimes{}", std::env::consts::EXE_SUFFIX));
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let status = Command::new(rustc)
        .args(["--edition", "2021", "-O"])
        .arg(workspace_root().join("tools/ci/stable_mtimes.rs"))
        .arg("-o")
        .arg(&bin)
        .status()
        .expect("run rustc");
    assert!(
        status.success(),
        "tools/ci/stable_mtimes.rs does not compile"
    );

    let repo = tmp.path().join("repo");
    let stamps = tmp.path().join("target").join("ci-mtimes.stamps");
    let (x, y, z) = (
        repo.join("a/x.txt"),
        repo.join("a/y.txt"),
        repo.join("b/z.txt"),
    );
    fs::create_dir_all(&repo).expect("create the repository");
    git(&repo, &["init", "-q"]);
    write(&x, "x1\n");
    write(&y, "y1\n");
    write(&z, "z1\n");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "one"]);

    // No stamps yet: everything is new, at this run's time.
    let (t1, report) = stamp(&bin, &repo, &stamps);
    assert!(report.contains("no stamps from an earlier run"), "{report}");
    let first = mtime(&x);
    assert!(first >= t1, "{first} < {t1}");
    for path in [&y, &z, &repo.join("a"), &repo.join("b")] {
        assert_eq!(mtime(path), first, "{}", path.display());
    }

    // A fresh checkout of the same content (every file touched now) gets the old times back.
    let later = FileTimes::new().set_modified(SystemTime::now() + Duration::from_secs(3600));
    for path in [&x, &y, &z] {
        File::options()
            .write(true)
            .open(path)
            .and_then(|f| f.set_times(later))
            .expect("touch a file");
    }
    let (_, report) = stamp(&bin, &repo, &stamps);
    assert!(report.contains(" 0 new or changed"), "{report}");
    for path in [&x, &y, &z, &repo.join("a"), &repo.join("b")] {
        assert_eq!(mtime(path), first, "{}", path.display());
    }

    // One file changes: it and its directory get the new run's time, nothing else moves.
    write(&x, "x2\n");
    git(&repo, &["commit", "-q", "-am", "two"]);
    let (t3, report) = stamp(&bin, &repo, &stamps);
    assert!(report.contains("changed: a (1 files)"), "{report}");
    assert!(mtime(&x) >= t3 && t3 > first, "{} {t3} {first}", mtime(&x));
    assert_eq!(mtime(&repo.join("a")), mtime(&x));
    assert_eq!(mtime(&y), first);
    assert_eq!(mtime(&z), first);
    assert_eq!(mtime(&repo.join("b")), first);

    // Back to the first content: still new (an artifact of the second content may be cached).
    let second = mtime(&x);
    write(&x, "x1\n");
    git(&repo, &["commit", "-q", "-am", "three"]);
    let (t4, _) = stamp(&bin, &repo, &stamps);
    assert!(
        mtime(&x) >= t4 && t4 > second,
        "{} {t4} {second}",
        mtime(&x)
    );

    // An uncommitted change: the run's time and no stamp, so that it counts as new once more
    // after it is undone.
    write(&z, "z-local\n");
    let (t5, _) = stamp(&bin, &repo, &stamps);
    assert!(mtime(&z) >= t5 && mtime(&repo.join("b")) >= t5);
    git(&repo, &["checkout", "--", "b/z.txt"]);
    let (t6, _) = stamp(&bin, &repo, &stamps);
    assert!(mtime(&z) >= t6 && t6 > t5, "{} {t6} {t5}", mtime(&z));
    assert_eq!(mtime(&y), first);

    // A directory gains a file: the directory and the new file are new.
    write(&repo.join("a/w.txt"), "w\n");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "four"]);
    let (t7, _) = stamp(&bin, &repo, &stamps);
    assert!(
        mtime(&repo.join("a")) >= t7,
        "the directory keeps an old time"
    );
    assert_eq!(mtime(&y), first);

    // The same checkout under another path: artifacts bake the path in, so the stamps are
    // dropped and everything counts as new; back under the first path, the same again.
    let (t8, report) = stamp(&bin, &repo.join("."), &stamps);
    assert!(report.contains("the source path was"), "{report}");
    assert!(mtime(&y) >= t8);
    let (t9, report) = stamp(&bin, &repo, &stamps);
    assert!(report.contains("the source path was"), "{report}");
    assert!(mtime(&y) >= t9 && t9 > t8);
    let (_, report) = stamp(&bin, &repo, &stamps);
    assert!(report.contains(" 0 new or changed"), "{report}");
    assert_eq!(mtime(&y), mtime(&z));

    // A damaged stamp file is read as none: everything counts as new.
    fs::write(&stamps, b"something else").expect("damage the stamps");
    let (t10, report) = stamp(&bin, &repo, &stamps);
    assert!(report.contains("no stamps from an earlier run"), "{report}");
    assert!(mtime(&y) >= t10);
}
