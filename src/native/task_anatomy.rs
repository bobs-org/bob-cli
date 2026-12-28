//! Pure task-anatomy role model.
//!
//! Every list line inside a `#task` block (outside fences, quotes, and
//! frontmatter) gets exactly one role. The classifier composes existing
//! authorities: [`task_children`][crate::native::task_children] for direct
//! children, the [`task_reqs`][crate::native::task_reqs] forest for
//! requirements, the indexed parent for drawer context, and log-marker
//! recognition for log headers and their subtrees. Unrecognized rows are notes.
//!
//! This module is pure: no filesystem, no clock. Shared TA vectors live in `tests/fixtures/task_anatomy/`.

use std::{collections::BTreeSet, path::Path};

use super::{
    capture::{line_spans, list_item_body, LineSpan},
    note_tasks::{self, NoteTask, NoteTaskScan, NoteTaskSettings},
    task_children::{
        self, classify_task_child_with_filter_and_gmail_folder,
        ManagedLinkKind, ManagedLogKind, TaskChildKind,
    },
    task_reqs, task_status_hooks,
};

/// Owner lifecycle as seen by anatomy rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnerState {
    Open,
    Done,
    Cancelled,
}

impl OwnerState {
    fn of(task: &NoteTask) -> Self {
        use super::task_status_hooks::TaskStatusType;
        match task.status_type {
            TaskStatusType::Done => Self::Done,
            TaskStatusType::Cancelled => Self::Cancelled,
            _ => Self::Open,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Done => "done",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Closed set of task-block roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnatomyRole {
    Subtask,
    Req,
    SaseBlock,
    Drawer,
    Answer,
    Note,
    Checklist,
    Link,
    Wire,
    Warning,
    LogHeader,
    LogEntry,
}

impl AnatomyRole {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Subtask => "subtask",
            Self::Req => "req",
            Self::SaseBlock => "sase-block",
            Self::Drawer => "drawer",
            Self::Answer => "answer",
            Self::Note => "note",
            Self::Checklist => "checklist",
            Self::Link => "link",
            Self::Wire => "wire",
            Self::Warning => "warning",
            Self::LogHeader => "log-header",
            Self::LogEntry => "log-entry",
        }
    }
}

/// Origin of a managed link line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkOrigin {
    Authored,
    Generated,
    Frozen,
    Legacy,
}

impl LinkOrigin {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Authored => "authored",
            Self::Generated => "generated",
            Self::Frozen => "frozen",
            Self::Legacy => "legacy",
        }
    }
}

/// One classified list line inside a task block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AnatomyRow {
    /// 0-based line index of the list item.
    pub(crate) line_index: usize,
    /// 0-based line index of the nearest enclosing `#task`.
    pub(crate) owner_line: usize,
    pub(crate) owner_state: OwnerState,
    pub(crate) role: AnatomyRole,
    /// Kind string for `link`, `warning`, `log-header`, and `log-entry` rows.
    pub(crate) kind: Option<&'static str>,
    pub(crate) origin: Option<LinkOrigin>,
    /// 1 for a direct child of the owner; plus 1 per list-item ancestor.
    pub(crate) depth: usize,
}

/// Classify every list line inside any task block in `contents`.
///
/// `global_filter` is the whole-token task marker (default `#task`).
/// `gmail_folder` is the configured mail-note folder (default `mail`).
pub(crate) fn task_anatomy(
    contents: &str,
    global_filter: &str,
    gmail_folder: &str,
) -> Vec<AnatomyRow> {
    let settings = settings_for(global_filter, gmail_folder);
    let lines = line_spans(contents);
    let scan = note_tasks::scan(contents, &settings);
    let reqs = task_reqs::forest_for_note(&lines, &scan, &settings);
    anatomy_for_note(&lines, &scan, &reqs, &settings)
}

/// Reuse the same physical lines, ownership and requirements for every row
/// of a note, including nested tasks and their own direct children.
pub(crate) fn anatomy_for_note(
    lines: &[LineSpan<'_>],
    scan: &NoteTaskScan,
    reqs: &[task_reqs::ReqNode],
    settings: &NoteTaskSettings,
) -> Vec<AnatomyRow> {
    let req_lines: BTreeSet<_> =
        reqs.iter().map(|node| node.line_index).collect();
    let mut rows = Vec::new();
    for (line_index, line) in lines.iter().enumerate() {
        let info = &scan.markdown.lines[line_index];
        let Some((owner, depth)) = parent_owner(scan, line_index) else {
            continue;
        };
        // A SASE fence opener comes before the fenced-line and list-item
        // skips: bare openers have no list body and no opener is live, yet
        // each direct candidate is one `sase-block` row at depth 1. Body
        // and closer lines have no rows.
        if depth == 1
            && task_children::is_sase_block_line(
                &scan.markdown,
                line_index,
                owner.line_index,
            )
        {
            rows.push(AnatomyRow {
                line_index,
                owner_line: owner.line_index,
                owner_state: OwnerState::of(owner),
                role: AnatomyRole::SaseBlock,
                kind: None,
                origin: None,
                depth,
            });
            continue;
        }
        if !info.live || list_item_body(line.text).is_none() {
            continue;
        }
        let role = classify_line(
            lines,
            scan,
            settings,
            line_index,
            owner,
            depth,
            req_lines.contains(&line_index),
        );
        rows.push(role);
    }
    rows
}

fn settings_for(global_filter: &str, gmail_folder: &str) -> NoteTaskSettings {
    let mut settings = task_status_hooks::parse_tasks_settings(
        Path::new("/no-bob-vault"),
        None,
    );
    settings.global_filter = global_filter.to_string();
    settings.gmail_folder = gmail_folder.to_string();
    settings
}

/// Nearest enclosing `#task` whose block contains `line_index`, excluding
/// the line itself when it is a nested task.
fn parent_owner(
    scan: &NoteTaskScan,
    mut line: usize,
) -> Option<(&NoteTask, usize)> {
    let mut depth = 0;
    while let Some(parent) = scan.markdown.lines[line].parent {
        depth += 1;
        if let Some(owner) = scan.task_at(parent) {
            return Some((owner, depth));
        }
        line = parent;
    }
    None
}

fn classify_line(
    lines: &[LineSpan<'_>],
    scan: &NoteTaskScan,
    settings: &NoteTaskSettings,
    line_index: usize,
    owner: &NoteTask,
    depth: usize,
    is_req: bool,
) -> AnatomyRow {
    let text = lines[line_index].text;
    let owner_state = OwnerState::of(owner);
    let make = |role: AnatomyRole,
                kind: Option<&'static str>,
                origin: Option<LinkOrigin>| {
        AnatomyRow {
            line_index,
            owner_line: owner.line_index,
            owner_state,
            role,
            kind,
            origin,
            depth,
        }
    };

    if scan.task_at(line_index).is_some() {
        return make(AnatomyRole::Subtask, None, None);
    }

    if depth == 1 {
        let kind = classify_task_child_with_filter_and_gmail_folder(
            text,
            None,
            &settings.global_filter,
            &settings.gmail_folder,
        );
        return row_from_direct_child(make, &kind);
    }

    if is_req {
        return make(AnatomyRole::Req, None, None);
    }

    if let Some((header_line, log_kind)) = enclosing_log_header(
        lines,
        scan,
        line_index,
        owner.line_index,
        &settings.global_filter,
        &settings.gmail_folder,
    ) {
        let kind = log_kind_name(log_kind);
        if header_line == line_index {
            return make(AnatomyRole::LogHeader, Some(kind), None);
        }
        return make(AnatomyRole::LogEntry, Some(kind), None);
    }

    if task_reqs::checkbox_mark_without_filter(text, &settings.global_filter)
        .is_some()
    {
        return make(AnatomyRole::Checklist, None, None);
    }

    make(AnatomyRole::Note, None, None)
}

fn row_from_direct_child(
    make: impl Fn(
        AnatomyRole,
        Option<&'static str>,
        Option<LinkOrigin>,
    ) -> AnatomyRow,
    kind: &TaskChildKind,
) -> AnatomyRow {
    match kind {
        TaskChildKind::NestedTask { .. } => {
            make(AnatomyRole::Subtask, None, None)
        }
        TaskChildKind::Requirement { .. } => make(AnatomyRole::Req, None, None),
        TaskChildKind::SaseBlock => make(AnatomyRole::SaseBlock, None, None),
        TaskChildKind::Drawer { .. } => make(AnatomyRole::Drawer, None, None),
        TaskChildKind::Answer => make(AnatomyRole::Answer, None, None),
        TaskChildKind::Wire => make(AnatomyRole::Wire, None, None),
        TaskChildKind::Warning(kind) => {
            make(AnatomyRole::Warning, Some(kind.name()), None)
        }
        TaskChildKind::ManagedLink(link) => make(
            AnatomyRole::Link,
            Some(link_kind_name(*link)),
            Some(link_origin(*link)),
        ),
        TaskChildKind::ManagedLog(log) => {
            make(AnatomyRole::LogHeader, Some(log_kind_name(*log)), None)
        }
        TaskChildKind::Authored => make(AnatomyRole::Note, None, None),
    }
}

fn enclosing_log_header(
    lines: &[super::capture::LineSpan<'_>],
    scan: &NoteTaskScan,
    line_index: usize,
    owner_line: usize,
    global_filter: &str,
    gmail_folder: &str,
) -> Option<(usize, ManagedLogKind)> {
    let mut cursor = Some(line_index);
    while let Some(index) = cursor {
        if index == owner_line {
            return None;
        }
        if let Some(kind) =
            log_kind(lines[index].text, global_filter, gmail_folder)
        {
            return Some((index, kind));
        }
        cursor = scan.markdown.lines[index].parent;
    }
    None
}

fn log_kind(
    line: &str,
    global_filter: &str,
    gmail_folder: &str,
) -> Option<ManagedLogKind> {
    match classify_task_child_with_filter_and_gmail_folder(
        line,
        None,
        global_filter,
        gmail_folder,
    ) {
        TaskChildKind::ManagedLog(kind) => Some(kind),
        _ => None,
    }
}

fn link_kind_name(kind: ManagedLinkKind) -> &'static str {
    match kind {
        ManagedLinkKind::DependsOn => "depends-on",
        ManagedLinkKind::Links => "links",
        ManagedLinkKind::Blocks => "blocks",
        ManagedLinkKind::LinkedFrom => "linked-from",
        ManagedLinkKind::Moved => "moved",
        ManagedLinkKind::SubProjects => "subprojects",
    }
}

fn log_kind_name(kind: ManagedLogKind) -> &'static str {
    match kind {
        ManagedLogKind::Cancel => "cancel",
        ManagedLogKind::Schedule => "schedule",
        ManagedLogKind::Work => "work",
        ManagedLogKind::Rotten => "rotten",
        ManagedLogKind::Reopen => "reopen",
        ManagedLogKind::Agent => "agent",
    }
}

fn link_origin(kind: ManagedLinkKind) -> LinkOrigin {
    match kind {
        ManagedLinkKind::DependsOn | ManagedLinkKind::Links => {
            LinkOrigin::Authored
        }
        ManagedLinkKind::Blocks | ManagedLinkKind::LinkedFrom => {
            LinkOrigin::Generated
        }
        ManagedLinkKind::Moved => LinkOrigin::Frozen,
        ManagedLinkKind::SubProjects => LinkOrigin::Legacy,
    }
}

#[cfg(test)]
mod tests;
