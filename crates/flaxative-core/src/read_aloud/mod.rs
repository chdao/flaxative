//! Read aloud (spec `docs/superpowers/specs/2026-12-04-fluxer-native-read-aloud-design.md`):
//! the pure half. What is said and how ([`format`], [`chunk`]), who hears it ([`rules`]), which
//! voice ([`voices`], [`locale`]), the speed rules ([`settings`]) and the machine-wide speaker
//! that turns triggers into speech commands ([`machine`]). No I/O: the speech runtime of
//! `apps/flaxative` carries the commands out and answers with events.
//!
//! No message text reaches a `Debug` output or a log from here (spec §9.3): the types that
//! carry text print their lengths.

pub mod chunk;
pub(crate) mod follow;
pub mod format;
pub mod locale;
pub mod machine;
pub mod rules;
pub mod settings;
pub mod voices;
