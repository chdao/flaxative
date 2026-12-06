//! Smoke tests for the `xtask` binary.
//!
//! `cargo xtask ci` itself runs `cargo test --workspace`, which would run this file again and
//! recurse forever. `run_ci` therefore sets `FLUXER_XTASK_NESTED=1` on the test process it spawns,
//! and the full-pipeline test is a no-op when that variable is present.

use std::path::PathBuf;
use std::process::Command;

/// The workspace root of the checkout the tests run in. `cargo test` sets `CARGO_MANIFEST_DIR`
/// at runtime; following it (rather than the compile-time value) keeps the tests correct when
/// several worktrees share one `CARGO_TARGET_DIR`.
fn workspace_root() -> PathBuf {
    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    manifest_dir
        .parent()
        .expect("xtask lives directly under the workspace root")
        .to_path_buf()
}

fn cargo() -> Command {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.current_dir(workspace_root());
    cmd
}

#[test]
fn ci_passes_on_empty_workspace() {
    if std::env::var_os("FLUXER_XTASK_NESTED").is_some() {
        eprintln!("ci_passes_on_empty_workspace: already inside `cargo xtask ci`, skipping");
        return;
    }
    let status = cargo()
        .args(["run", "-q", "-p", "xtask", "--", "ci"])
        .status()
        .expect("spawn `cargo run -p xtask -- ci`");
    assert!(status.success(), "`cargo xtask ci` failed: {status}");
}

#[test]
fn package_needs_a_target() {
    let output = cargo()
        .args(["run", "-q", "-p", "xtask", "--", "package"])
        .output()
        .expect("spawn `cargo xtask package`");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(2),
        "`cargo xtask package` without a target is a usage error; stderr:\n{stderr}"
    );
    assert!(
        stderr.contains("--target"),
        "`cargo xtask package` should ask for --target; stderr:\n{stderr}"
    );
}

#[test]
fn vendor_spec_needs_a_source() {
    let output = cargo()
        .args(["run", "-q", "-p", "xtask", "--", "vendor-spec"])
        .output()
        .expect("spawn `cargo xtask vendor-spec`");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "must not vendor from nowhere");
    assert!(
        stderr.contains("--from"),
        "`cargo xtask vendor-spec` should ask for --from; stderr:\n{stderr}"
    );
}
