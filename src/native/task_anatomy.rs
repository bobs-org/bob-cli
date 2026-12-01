//! Pure task-anatomy role model.
//!
//! Every list line inside a `#task` block (outside fences, quotes, and
//! frontmatter) gets exactly one role. The classifier composes existing
//! authorities: [`task_children`][crate::native::task_children] for direct
//! children, the [`task_reqs`][crate::native::task_reqs] forest for
//! requirements, [`recognize_drawer_header`][crate::native::capture_drawers::recognize_drawer_header]
//! for drawers, and log-marker recognition for log headers and their
//! subtrees. Unrecognized rows are notes.
//!
//! This module is pure: no filesystem, no clock. Nothing consumes it in
//! production yet. Shared TA vectors live in `tests/fixtures/task_anatomy/`.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use super::{
    capture::{line_spans, list_item_body, nearest_shallower_list_item_parent},
    markdown,
    note_tasks::{self, NoteTask, NoteTaskSettings},
    task_children::{
        classify_direct_children_by_filter,
        classify_task_child_with_filter_and_gmail_folder, ManagedLinkKind,
        ManagedLogKind, TaskChildKind,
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
    Drawer,
    Note,
    Checklist,
    Link,
    Wire,
    LogHeader,
    LogEntry,
}

impl AnatomyRole {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Subtask => "subtask",
            Self::Req => "req",
            Self::Drawer => "drawer",
            Self::Note => "note",
            Self::Checklist => "checklist",
            Self::Link => "link",
            Self::Wire => "wire",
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
    /// Kind string for `link`, `log-header`, and `log-entry` rows.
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
    if lines.is_empty() {
        return Vec::new();
    }
    let logical: Vec<&str> = lines
        .iter()
        .map(|line| list_item_body(line.text).unwrap_or(line.text))
        .collect();
    let fenced = markdown::fenced_lines(&logical, 0..logical.len());
    let frontmatter_end = markdown::strictly_closed_frontmatter_end(&logical);
    let scan = note_tasks::scan(contents, &settings);
    let tasks: BTreeMap<usize, &NoteTask> = scan
        .tasks()
        .iter()
        .map(|task| (task.line_index, task))
        .collect();
    let req_lines: BTreeSet<usize> =
        task_reqs::note_req_forest(contents, &settings)
            .into_iter()
            .map(|node| node.line_index)
            .collect();

    let mut direct_by_owner: BTreeMap<usize, BTreeMap<usize, TaskChildKind>> =
        BTreeMap::new();
    for task in scan.tasks() {
        let children = classify_direct_children_by_filter(
            contents,
            task,
            global_filter,
            gmail_folder,
        );
        direct_by_owner.insert(
            task.line_index,
            children
                .into_iter()
                .map(|child| (child.line_index, child.kind))
                .collect(),
        );
    }

    let mut rows = Vec::new();
    for (line_index, line) in lines.iter().enumerate() {
        if frontmatter_end.is_some_and(|end| line_index <= end)
            || fenced.contains(&line_index)
            || line.text.trim().is_empty()
            || list_item_body(line.text).is_none()
            || markdown::is_blockquote_line(line.text)
            || list_item_body(line.text)
                .is_some_and(markdown::is_blockquote_line)
        {
            continue;
        }
        let Some(owner) = parent_owner(&tasks, &lines, line_index) else {
            continue;
        };
        let Some(row) = classify_line(
            line_index,
            line.text,
            owner,
            ClassifyCtx {
                tasks: &tasks,
                lines: &lines,
                direct_by_owner: &direct_by_owner,
                req_lines: &req_lines,
                global_filter,
                gmail_folder,
            },
        ) else {
            continue;
        };
        rows.push(row);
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
fn parent_owner<'a>(
    tasks: &BTreeMap<usize, &'a NoteTask>,
    lines: &[super::capture::LineSpan<'_>],
    line_index: usize,
) -> Option<&'a NoteTask> {
    tasks
        .values()
        .copied()
        .filter(|task| {
            let end = block_last_line(lines, task);
            task.line_index < line_index && line_index <= end
        })
        .max_by_key(|task| task.line_index)
}

fn block_last_line(
    lines: &[super::capture::LineSpan<'_>],
    task: &NoteTask,
) -> usize {
    lines
        .iter()
        .position(|line| line.end > task.block_end)
        .map(|index| index.saturating_sub(1))
        .unwrap_or_else(|| lines.len().saturating_sub(1))
}

struct ClassifyCtx<'a> {
    tasks: &'a BTreeMap<usize, &'a NoteTask>,
    lines: &'a [super::capture::LineSpan<'a>],
    direct_by_owner: &'a BTreeMap<usize, BTreeMap<usize, TaskChildKind>>,
    req_lines: &'a BTreeSet<usize>,
    global_filter: &'a str,
    gmail_folder: &'a str,
}

fn classify_line(
    line_index: usize,
    text: &str,
    owner: &NoteTask,
    ctx: ClassifyCtx<'_>,
) -> Option<AnatomyRow> {
    let depth = depth_from_owner(ctx.lines, line_index, owner.line_index);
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

    if ctx.tasks.contains_key(&line_index) {
        return Some(make(AnatomyRole::Subtask, None, None));
    }

    if let Some(kind) = ctx
        .direct_by_owner
        .get(&owner.line_index)
        .and_then(|map| map.get(&line_index))
    {
        return Some(row_from_direct_child(make, kind));
    }

    if ctx.req_lines.contains(&line_index) {
        return Some(make(AnatomyRole::Req, None, None));
    }

    if let Some((header_line, log_kind)) = enclosing_log_header(
        ctx.lines,
        ctx.tasks,
        line_index,
        owner.line_index,
        ctx.global_filter,
        ctx.gmail_folder,
    ) {
        let kind = log_kind_name(log_kind);
        if header_line == line_index {
            return Some(make(AnatomyRole::LogHeader, Some(kind), None));
        }
        return Some(make(AnatomyRole::LogEntry, Some(kind), None));
    }

    if task_reqs::checkbox_mark_without_filter(text, ctx.global_filter)
        .is_some()
    {
        return Some(make(AnatomyRole::Checklist, None, None));
    }

    Some(make(AnatomyRole::Note, None, None))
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
        TaskChildKind::Drawer { .. } => make(AnatomyRole::Drawer, None, None),
        TaskChildKind::Wire => make(AnatomyRole::Wire, None, None),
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
    tasks: &BTreeMap<usize, &NoteTask>,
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
        if index != line_index && tasks.contains_key(&index) {
            return None;
        }
        if let Some(kind) =
            log_kind(lines[index].text, global_filter, gmail_folder)
        {
            return Some((index, kind));
        }
        cursor = nearest_shallower_list_item_parent(lines, index);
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

fn depth_from_owner(
    lines: &[super::capture::LineSpan<'_>],
    mut line_index: usize,
    owner_line: usize,
) -> usize {
    let mut depth = 0;
    while line_index != owner_line {
        depth += 1;
        match nearest_shallower_list_item_parent(lines, line_index) {
            Some(parent) => line_index = parent,
            None => break,
        }
        if depth > 64 {
            break;
        }
    }
    depth.max(1)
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
