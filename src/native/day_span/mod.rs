//! Pure day-span engine for Gap Time.
//!
//! One engine computes every Gap Time fact from the ledger at read time.
//! It shares normalized half-open intervals and union/gap subtraction
//! between the reporting view (`compute`) and the legacy capture catalog
//! (`catalog`), so the gap a surface shows is always a gap `x=` can fill.

// The span-engine phase (bob-cli-s8.1) ships the pure engine, vectors,
// and contract; clock-pin-fills (s8.3) adds clock pins and executable fill
// tokens. Later bob-cli-s8 phases consume it: stats-gap-time and
// agenda-gap-time.
pub(crate) mod adapter;
pub(crate) mod catalog;
pub(crate) mod compute;
pub(crate) mod interval;
pub(crate) mod schema;
pub(crate) mod start_now;
pub(crate) mod stretch;
#[cfg(test)]
mod vector_tests;
