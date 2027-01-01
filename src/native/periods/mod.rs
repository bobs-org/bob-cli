//! Period notes that add up: ISO weeks, quarters, years, and all time.
//!
//! Core owns the calendar, labels, deterministic scaffolds, the
//! note-anatomy parser, create-only `ensure`, and basic `list`. Migrate
//! adopts the vault; later phases add the report, brief/draft, and the
//! strips.

pub(crate) mod brief;
pub(crate) mod calendar;
pub(crate) mod charts;
pub(crate) mod children;
pub(crate) mod cli;
pub(crate) mod draft;
pub(crate) mod eligibility;
pub(crate) mod ensure;
pub(crate) mod instructions;
pub(crate) mod labels;
pub(crate) mod list;
pub(crate) mod migrate;
pub(crate) mod migrate_intentions;
pub(crate) mod note;
mod numbers;
pub(crate) mod problems;
pub(crate) mod report;
mod rotten_log;
pub(crate) mod scaffold;
pub(crate) mod update;
pub(crate) mod when;
