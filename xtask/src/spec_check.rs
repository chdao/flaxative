//! `cargo xtask spec-check`: run the contract test of the hand-written `fluxer-proto` models
//! against the vendored OpenAPI document (`crates/fluxer-proto/tests/spec_contract.rs`).
//!
//! `cargo xtask ci` runs the same test as part of `cargo test --workspace`; this subcommand is
//! the quick loop after `cargo xtask vendor-spec`.

use std::path::Path;

use anyhow::Result;

/// Run the contract test from the workspace at `root`.
pub(crate) fn run(root: &Path) -> Result<()> {
    crate::cargo(
        root,
        ["test", "-p", "fluxer-proto", "--test", "spec_contract"],
    )
}
