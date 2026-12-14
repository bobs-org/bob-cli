//! Formatted-prose result: hunks, counts, findings, and sections.

use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProseContext<'a> {
    pub(crate) path: &'a Path,
    pub(crate) require_marker: bool,
}

impl<'a> ProseContext<'a> {
    pub(crate) fn new(path: &'a Path) -> Self {
        Self {
            path,
            require_marker: true,
        }
    }

    #[cfg(test)]
    pub(crate) fn bypass_marker(path: &'a Path) -> Self {
        Self {
            path,
            require_marker: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProseStatus {
    Changed,
    Unchanged,
    Skipped,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Refusal {
    pub(crate) code: String,
    pub(crate) message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct LineEdit {
    pub(crate) line: usize,
    pub(crate) delete: usize,
    pub(crate) insert: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub(crate) struct ChangeCounts {
    pub(crate) numbered: usize,
    pub(crate) renumbered: usize,
    pub(crate) unnumbered: usize,
    pub(crate) promoted: usize,
    pub(crate) setext: usize,
    pub(crate) links: usize,
    pub(crate) layout: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ReplacedToken {
    pub(crate) line: usize,
    pub(crate) token: String,
    pub(crate) number: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ProsePlan {
    pub(crate) path: PathBuf,
    pub(crate) status: ProseStatus,
    pub(crate) reason: Option<Refusal>,
    pub(crate) sha256: String,
    #[serde(skip_serializing)]
    pub(crate) formatted: Option<String>,
    pub(crate) edits: Vec<LineEdit>,
    pub(crate) changes: ChangeCounts,
    pub(crate) replaced: Vec<ReplacedToken>,
    pub(crate) notice: String,
    pub(crate) findings: Vec<super::findings::Finding>,
    pub(crate) outline: super::outline::ProseOutline,
    pub(crate) inbound: Vec<InboundLink>,
    #[serde(skip_serializing)]
    pub(crate) headings: Vec<super::sections::PlannedHeading>,
    #[serde(skip_serializing)]
    pub(crate) numbering: bool,
}

impl ProsePlan {
    pub(crate) fn skipped(
        path: &Path,
        sha256: String,
        reason: Refusal,
    ) -> Self {
        let notice = format!("Prose note skipped · {}", reason.message);
        Self {
            path: path.to_path_buf(),
            status: ProseStatus::Skipped,
            reason: Some(reason),
            sha256,
            formatted: None,
            edits: Vec::new(),
            changes: ChangeCounts::default(),
            replaced: Vec::new(),
            findings: Vec::new(),
            notice,
            outline: super::outline::empty_outline(path, true),
            inbound: Vec::new(),
            headings: Vec::new(),
            numbering: true,
        }
    }

    pub(crate) fn error(
        path: &Path,
        sha256: String,
        reason: Refusal,
        findings: Vec<super::findings::Finding>,
        outline: super::outline::ProseOutline,
    ) -> Self {
        let notice =
            format!("Prose note formatting failed · {}", reason.message);
        Self {
            path: path.to_path_buf(),
            status: ProseStatus::Error,
            reason: Some(reason),
            sha256,
            formatted: None,
            edits: Vec::new(),
            changes: ChangeCounts::default(),
            replaced: Vec::new(),
            findings,
            notice,
            outline,
            inbound: Vec::new(),
            headings: Vec::new(),
            numbering: true,
        }
    }

    /// True when this run would change any heading line (numbers, promotion,
    /// or Setext conversion). Layout-only edits do not count.
    pub(crate) fn headings_text_changed(&self) -> bool {
        self.changes.promoted > 0
            || self.changes.setext > 0
            || self.changes.renumbered > 0
            || self.changes.unnumbered > 0
            || self.outline.sections.iter().any(|section| section.stale)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct InboundLink {
    pub(crate) path: PathBuf,
    pub(crate) line: usize,
    pub(crate) sha256: String,
    pub(crate) before: String,
    pub(crate) after: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ProsePlanResponse {
    pub(crate) schema_version: u8,
    pub(crate) capabilities: Vec<&'static str>,
    pub(crate) notes: Vec<ProsePlan>,
    pub(crate) summary: PlanSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PlanSummary {
    // Legacy wire name: the JSON contract keeps `summary.articles`.
    pub(crate) articles: usize,
    pub(crate) changed: usize,
    pub(crate) unchanged: usize,
    pub(crate) skipped: usize,
    pub(crate) errors: usize,
}

impl ProsePlanResponse {
    pub(crate) fn new(notes: Vec<ProsePlan>) -> Self {
        let mut summary = PlanSummary {
            articles: notes.len(),
            changed: 0,
            unchanged: 0,
            skipped: 0,
            errors: 0,
        };
        for note in &notes {
            match note.status {
                ProseStatus::Changed => summary.changed += 1,
                ProseStatus::Unchanged => summary.unchanged += 1,
                ProseStatus::Skipped => summary.skipped += 1,
                ProseStatus::Error => summary.errors += 1,
            }
        }
        Self {
            schema_version: 1,
            capabilities: vec![
                "prose_diff_v1",
                "prose_snapshots_v1",
                "prose_snapshot_write_v1",
            ],
            notes,
            summary,
        }
    }
}

pub(crate) fn sha256_hex(text: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(text.as_bytes()))
}

pub(crate) fn line_edits(old: &[&str], new: &[&str]) -> Vec<LineEdit> {
    let mut edits = Vec::new();
    for op in similar::capture_diff_slices(similar::Algorithm::Myers, old, new)
    {
        match op {
            similar::DiffOp::Equal { .. } => {}
            similar::DiffOp::Delete {
                old_index, old_len, ..
            } => edits.push(LineEdit {
                line: old_index + 1,
                delete: old_len,
                insert: Vec::new(),
            }),
            similar::DiffOp::Insert {
                old_index,
                new_index,
                new_len,
                ..
            } => edits.push(LineEdit {
                line: old_index + 1,
                delete: 0,
                insert: new[new_index..new_index + new_len]
                    .iter()
                    .map(|line| (*line).to_string())
                    .collect(),
            }),
            similar::DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => edits.push(LineEdit {
                line: old_index + 1,
                delete: old_len,
                insert: new[new_index..new_index + new_len]
                    .iter()
                    .map(|line| (*line).to_string())
                    .collect(),
            }),
        }
    }
    edits
}
