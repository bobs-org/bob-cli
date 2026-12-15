//! `bob snapshots`: a note's kept versions and the reading copies printed
//! from them.
//!
//! The bytes live in the write-once version store
//! ([`crate::native::kept_versions`]); this module decides which notes
//! keep snapshots ([`eligibility`]), derives each subject's history on read
//! ([`history`]), measures versions in their kind's unit ([`measure`]), and
//! compares the live note with its latest version ([`drift`]). Nothing here
//! writes. See docs/snapshots.md for the contract.

mod cli;
pub(crate) mod drift;
pub(crate) mod eligibility;
pub(crate) mod history;
pub(crate) mod measure;
pub(crate) mod readings;
#[cfg(test)]
mod tests;

pub(crate) use cli::{
    build_cli_check, build_cli_list, build_cli_show, run_check, run_list,
    run_show,
};

/// The JSON capabilities this bob's `bob snapshots` advertises. Each later
/// command adds its own (`snapshot_write_v1`, `snapshot_diff_v1`); a client
/// gates every feature on the capability that names it.
pub(crate) const CAPABILITIES: &[&str] = &["snapshots_v1"];
