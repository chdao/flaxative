A fixture tree for `xtask/tests/i18n.rs`: a tiny stand-in for the workspace (`crates/`,
`apps/`, `tools/i18n/`, the catalogues) and for the fork's catalogues (`fork/`), plus the
texts a pseudo-locale run of the screenshot suite would write (`pseudo/`). The tests copy it
to a temporary directory and run `cargo xtask i18n --root <copy> …` on it. None of the Rust
files here is compiled.
