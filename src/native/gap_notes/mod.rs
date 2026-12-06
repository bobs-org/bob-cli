//! Gap Notes: short annotations pinned to a day's Gap Time.
//!
//! The contract lives in `docs/gap-notes.md`. This module owns the row
//! grammar ([`parse`]), the row writer ([`write`]), the read-time join
//! ([`join`]), the follow engine ([`follow`]), the empty-bullet planner
//! ([`sync`]), the offer engine ([`offer`]), and the shared
//! conformance-vector loaders ([`vectors`] and the follow fixture).

pub(crate) mod follow;
#[cfg(test)]
pub(crate) mod follow_vectors;
pub(crate) mod insight;
pub(crate) mod join;
pub(crate) mod offer;
pub(crate) mod parse;
pub(crate) mod sync;
// Shared fixture loader stays test-only until the JavaScript twin wires
// the join group.
pub(crate) mod cli;
#[cfg(test)]
pub(crate) mod vectors;
pub(crate) mod write;

use join::Join;
use parse::{parse_all_sections, GapNoteRow, GapRowKind};
use serde::{Deserialize, Serialize};

use crate::native::config::NotePrompt;
use crate::native::day_span::compute::DaySpan;

/// Cached `## Gaps` facts for Stats. A note-only edit must change this
/// value so the stats cache schema invalidates.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GapNotesInputs {
    pub(crate) has_section: bool,
    #[serde(default)]
    pub(crate) duplicate_headers: Vec<usize>,
    #[serde(default)]
    pub(crate) rows: Vec<GapNoteFact>,
}

/// One parsed row, owned so the stats cache can round-trip it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GapNoteFact {
    pub(crate) line: usize,
    pub(crate) minutes: Option<u16>,
    pub(crate) hhmm: Option<String>,
    pub(crate) text: Option<String>,
    pub(crate) kind: String,
    pub(crate) malformed_reason: Option<String>,
    pub(crate) duplicate_pin: bool,
    pub(crate) too_long: bool,
    /// Child-row count below the bullet, so the join can recover
    /// `has_children` without the source lines.
    #[serde(default)]
    pub(crate) children: usize,
}

impl GapNotesInputs {
    pub(crate) fn from_contents(contents: &str) -> Self {
        let lines: Vec<&str> = contents.lines().collect();
        if parse::first_gaps_header(&lines).is_none() {
            return Self::default();
        }
        let sections = parse_all_sections(&lines);
        if sections.is_empty() {
            return Self::default();
        }
        let duplicate_headers = sections
            .iter()
            .skip(1)
            .map(|section| section.header_number)
            .collect();
        let rows = sections
            .iter()
            .flat_map(|section| section.rows.iter())
            .map(GapNoteFact::from_row)
            .collect();
        Self {
            has_section: true,
            duplicate_headers,
            rows,
        }
    }

    pub(crate) fn join(&self, day: &DaySpan, threshold: i64) -> Option<Join> {
        if !self.has_section {
            return None;
        }
        let rows: Vec<GapNoteRow> =
            self.rows.iter().map(GapNoteFact::to_row).collect();
        let mut result = join::join(day, &rows, threshold);
        for line in &self.duplicate_headers {
            result.warnings.push(join::JoinWarning {
                code: "duplicate_section",
                line: *line,
                message: "another ## Gaps section; writers use the first"
                    .to_string(),
            });
        }
        Some(result)
    }
}

impl GapNoteFact {
    fn from_row(row: &GapNoteRow) -> Self {
        Self {
            line: row.line,
            minutes: row.minutes,
            hhmm: row.hhmm.clone(),
            text: row.text.clone(),
            kind: match row.kind {
                GapRowKind::Note => "note".to_string(),
                GapRowKind::Empty => "empty".to_string(),
                GapRowKind::Malformed => "malformed".to_string(),
            },
            malformed_reason: row.malformed_reason.map(str::to_string),
            duplicate_pin: row.duplicate_pin,
            too_long: row.too_long,
            children: row.children_end.saturating_sub(row.line_index + 1),
        }
    }

    fn to_row(&self) -> GapNoteRow {
        let kind = if self.kind == "note" {
            GapRowKind::Note
        } else if self.kind == "empty" {
            GapRowKind::Empty
        } else {
            GapRowKind::Malformed
        };
        let line_index = self.line.saturating_sub(1);
        GapNoteRow {
            line_index,
            line: self.line,
            kind,
            minutes: self.minutes,
            hhmm: self.hhmm.clone(),
            text: self.text.clone(),
            children_end: line_index + 1 + self.children,
            malformed_reason: intern_reason(self.malformed_reason.as_deref()),
            duplicate_pin: self.duplicate_pin,
            too_long: self.too_long,
        }
    }
}

fn intern_reason(reason: Option<&str>) -> Option<&'static str> {
    match reason {
        Some("indented") => Some("indented"),
        Some("malformed") => Some("malformed"),
        Some(_) => Some("malformed"),
        None => None,
    }
}

/// Resolved noteworthy / offer floor. `off` falls back to the five-minute
/// numbering rule.
pub(crate) fn threshold_minutes(prompt: NotePrompt) -> i64 {
    i64::from(
        prompt
            .minutes()
            .unwrap_or(join::NUMBERING_THRESHOLD_MINUTES as u16),
    )
}

/// Parse `contents` and join when a real `## Gaps` section exists.
pub(crate) fn join_contents(
    day: &DaySpan,
    contents: &str,
    threshold: i64,
) -> Option<Join> {
    let lines: Vec<&str> = contents.lines().collect();
    let sections = parse_all_sections(&lines);
    if sections.is_empty() {
        return None;
    }
    Some(join::join_sections(day, &sections, threshold))
}
