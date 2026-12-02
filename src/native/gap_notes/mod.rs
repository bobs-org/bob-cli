//! Gap Notes: short annotations pinned to a day's Gap Time.
//!
//! The contract lives in `docs/gap-notes.md`. This module owns the row
//! grammar ([`parse`]), the row writer ([`write`]), and the shared
//! conformance-vector loader ([`vectors`]).
//!
//! The grammar phase wires nothing into readers: notes are parsed and
//! written here, and joined to the day's gaps by a later phase. Tests are
//! the only caller until then.

pub(crate) mod parse;
pub(crate) mod vectors;
pub(crate) mod write;
