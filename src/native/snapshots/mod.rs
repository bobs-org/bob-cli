//! `bob snapshots`: a note's kept versions and the reading copies printed
//! from them.
//!
//! The bytes live in the write-once version store
//! ([`crate::native::kept_versions`]); this module decides which notes
//! keep snapshots ([`eligibility`]), derives each subject's history on read
//! ([`history`]), measures versions in their kind's unit ([`measure`]),
//! compares the live note with its latest version ([`drift`]), and
//! compares any two texts of a subject ([`diff`]). Three parts write:
//! [`keep`] keeps a note's exact source set as a version and prints from
//! it, [`reading_copy`] prints a kept version's reading copy, at most one
//! per (version, target, options), and [`recover`] keeps the text of old
//! reading copies from exact vault Git matches ([`git_blobs`]). See
//! docs/snapshots.md for the contract.

mod cli;
mod diff;
pub(crate) mod drift;
pub(crate) mod eligibility;
pub(crate) mod git_blobs;
pub(crate) mod history;
mod keep;
pub(crate) mod measure;
pub(crate) mod reading_copy;
pub(crate) mod readings;
mod recover;
#[cfg(test)]
mod tests;

pub(crate) use cli::{
    build_cli_check, build_cli_list, build_cli_show, run_check, run_list,
    run_show,
};
pub(crate) use diff::{build_cli_diff, run_diff};
pub(crate) use keep::{build_cli_keep, keep_printed, run_keep};
pub(crate) use recover::{build_cli_recover, run_recover};

/// The JSON capabilities this bob's `bob snapshots` advertises. Each
/// command adds its own (`snapshot_diff_v1` with `diff`, `snapshot_write_v1`
/// with `keep`); a client gates every feature on the capability that names
/// it.
pub(crate) const CAPABILITIES: &[&str] =
    &["snapshots_v1", "snapshot_write_v1", "snapshot_diff_v1"];
