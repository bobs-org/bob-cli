//! Cascade Cancel Log entry grammar and note-link spelling.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use chrono::NaiveDate;

use crate::native::{
    idea_notes,
    project_dependencies::project_parent_target,
    task_dependencies::blocks::{
        direct_child_lines, is_cancel_log, subtree_end,
    },
    task_log_stamp::parse_task_log_stamp,
    vault_links::NoteIndex,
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

/// A newest Cancel Log child that is still Bob's untouched cascade row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PristineCascade {
    pub(crate) header_line_index: usize,
    pub(crate) entry_line_index: usize,
    pub(crate) entry: CascadeEntry,
    /// The project whose cancel took the task.
    pub(crate) expected_project: PathBuf,
}

/// Recognize the newest Cancel Log entry of one task when it is still a
/// pristine cascade row. Archive, Gmail reopen, and restore all share this.
#[allow(clippy::too_many_arguments)]
pub(crate) fn newest_pristine_cascade(
    lines: &[&str],
    fenced: &BTreeSet<usize>,
    task_line_index: usize,
    status: char,
    block_id: Option<&str>,
    note_path: &Path,
    note_contents: &str,
    note_index: &NoteIndex,
) -> Option<PristineCascade> {
    if fenced.contains(&task_line_index) {
        return None;
    }
    let headers = direct_child_lines(lines, fenced, task_line_index)
        .into_iter()
        .filter(|line| is_cancel_log(lines[*line]))
        .collect::<Vec<_>>();
    let [header_line_index] = headers.as_slice() else {
        return None;
    };
    let entries = direct_child_lines(lines, fenced, *header_line_index);
    let entry_line_index = entries.first().copied()?;
    if subtree_end(lines, entry_line_index) > entry_line_index + 1 {
        return None;
    }
    let entry = parse_cascade_entry(lines[entry_line_index])?;
    let linked_path = note_index.resolve(Some(note_path), &entry.target)?;
    let alias = linked_path.file_stem().and_then(|stem| stem.to_str())?;
    if alias != entry.alias {
        return None;
    }
    let expected_project = match entry.kind {
        // A parked task belongs to its idea note's owner.
        CascadeKind::Resident => {
            idea_notes::claimed_owner(note_path, note_contents, note_index)
                .unwrap_or_else(|| note_path.to_path_buf())
        }
        CascadeKind::Parent => {
            if block_id != Some("prj") {
                return None;
            }
            let target = project_parent_target(note_contents)?;
            note_index.resolve(Some(note_path), &target)?
        }
    };
    if entry.kind == CascadeKind::Resident && block_id == Some("prj") {
        return None;
    }
    if linked_path != expected_project {
        return None;
    }
    if status == '-'
        && (lines[task_line_index].matches("[cancelled::").count() != 1
            || cancelled_date(lines[task_line_index]) != Some(entry.date))
    {
        return None;
    }
    Some(PristineCascade {
        header_line_index: *header_line_index,
        entry_line_index,
        entry,
        expected_project,
    })
}

pub(crate) fn cancelled_date(line: &str) -> Option<NaiveDate> {
    let start = line.find("[cancelled::")?;
    let end = start + line[start..].find(']')?;
    NaiveDate::parse_from_str(
        line[start..end].split_once("::")?.1.trim(),
        "%Y-%m-%d",
    )
    .ok()
}
