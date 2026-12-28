//! Task freshness: a rolling review lease for Ready tasks.
//!
//! The contract lives in `docs/freshness.md`. [`placement`] stamps
//! lines in canonical position; [`state`] evaluates them at read time.
//! Both sides (this crate and bob-ledger-tools) run that doc's
//! conformance vectors verbatim.

pub(crate) mod cli;
pub(crate) mod fresh_policy;
pub(crate) mod in_review;
pub(crate) mod mail;
pub(crate) mod placement;
mod reading;
pub(crate) mod scan;
pub(crate) mod seed;
pub(crate) mod state;
pub(crate) mod today_link;
#[cfg(test)]
mod vector_vault;

pub(crate) use placement::stamp_fresh;
pub(crate) use today_link::confirm_today_link;
