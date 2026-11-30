//! WebExtensions (Firefox add-on) manifest reading and Tor-mode policy checks.
//!
//! **There is no extension runtime.** Rustium has no JavaScript engine, no
//! `browser.*` APIs and no content-script injector, so no extension can run.
//! This crate reads and checks `manifest.json`, reports everything it does not
//! support instead of ignoring it, and classifies permissions against the
//! Tor-mode rules in docs/PRIVACY.md. [`Report::runnable`] is always `false`
//! until a runtime exists.
//!
//! The lists of keys and permissions below are written from memory of the
//! WebExtensions documentation and have not been checked against a complete
//! reference.

mod manifest;
mod match_pattern;
mod store;
mod tor;

pub use manifest::{
    parse_manifest, Background, Diagnostic, Manifest, Report, Severity, NO_RUNTIME_REASON,
};
pub use match_pattern::{is_all_sites_pattern, is_valid_match_pattern};
pub use store::{Mode, Store, StoreError};
pub use tor::{tor_findings, tor_mode_allows, TorFinding, TorLevel, TOR_MODE_NOTE};
