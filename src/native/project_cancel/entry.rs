//! Cascade Cancel Log entry grammar and note-link spelling.

use std::path::Path;

use chrono::NaiveDate;

use crate::native::{
    task_log_stamp::parse_task_log_stamp, vault_links::NoteIndex,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CascadeKind {
    Resident,
    Parent,
}

impl CascadeKind {
    fn phrase(self) -> &'static str {
        match self {
            Self::Resident => "project canceled",
            Self::Parent => "parent project canceled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CascadeLane {
    Next,
    InProgress,
}

impl CascadeLane {
    fn tail(self) -> &'static str {
        match self {
            Self::Next => " · was Next",
            Self::InProgress => " · was In Progress",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CascadeEntry {
    pub(crate) stamp: String,
    pub(crate) date: NaiveDate,
    pub(crate) kind: CascadeKind,
    /// Link target before `#^prj`.
    pub(crate) target: String,
    pub(crate) alias: String,
    pub(crate) lane: Option<CascadeLane>,
}

/// Format the shared `📁` row. The project link uses its basename when that
/// spelling is unique, otherwise its vault-relative path.
pub(crate) fn format_cascade_entry(
    stamp: &str,
    kind: CascadeKind,
    project: &Path,
    lane: Option<CascadeLane>,
    index: &NoteIndex,
) -> String {
    let stem = project
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("project");
    let target = if index.basename_candidates(stem).len() == 1 {
        stem.to_string()
    } else {
        project
            .with_extension("")
            .to_string_lossy()
            .replace('\\', "/")
    };
    let tail = lane.map(CascadeLane::tail).unwrap_or_default();
    format!(
        "*{stamp}* — 📁 {} · [[{target}#^prj|{stem}]]{tail}",
        kind.phrase()
    )
}

/// Parse only the exact machine-owned row shape. Indentation is owned by
/// the enclosing Cancel Log; the list marker and body are strict.
pub(crate) fn parse_cascade_entry(line: &str) -> Option<CascadeEntry> {
    let body = line.trim_start_matches([' ', '\t']);
    let body = body.strip_prefix("- ")?;
    let body = body.strip_prefix('*')?;
    let stamp_end = body.find("* — ")?;
    let stamp = &body[..stamp_end];
    let (date, time) = parse_task_log_stamp(stamp)?;
    time?;
    let mut reason = &body[stamp_end + "* — ".len()..];

    let (kind, phrase) =
        if let Some(rest) = reason.strip_prefix("📁 project canceled · ") {
            (CascadeKind::Resident, rest)
        } else if let Some(rest) =
            reason.strip_prefix("📁 parent project canceled · ")
        {
            (CascadeKind::Parent, rest)
        } else {
            return None;
        };
    reason = phrase;

    let lane = if let Some(rest) = reason.strip_suffix(" · was Next") {
        reason = rest;
        Some(CascadeLane::Next)
    } else if let Some(rest) = reason.strip_suffix(" · was In Progress") {
        reason = rest;
        Some(CascadeLane::InProgress)
    } else {
        None
    };

    // The writer emits no trailing whitespace. Keep the exact spelling
    // check here rather than accepting a fuzzy suffix.
    let link = reason.strip_prefix("[[")?.strip_suffix("]]")?;
    let (target_and_block, alias) = link.split_once('|')?;
    let (target, block) = target_and_block.rsplit_once('#')?;
    if target.is_empty() || block != "^prj" || alias.is_empty() {
        return None;
    }
    if alias.chars().any(|ch| matches!(ch, '[' | ']' | '|'))
        || target.chars().any(|ch| matches!(ch, '[' | ']' | '|'))
    {
        return None;
    }
    Some(CascadeEntry {
        stamp: stamp.to_string(),
        date,
        kind,
        target: target.to_string(),
        alias: alias.to_string(),
        lane,
    })
}
