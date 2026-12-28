//! Shared classification for direct task children.

use super::{
    capture::{
        line_spans, list_item_body, parse_managed_task_log_marker, LineSpan,
        ManagedTaskLogKind,
    },
    markdown,
    note_tasks::{self, NoteTask, NoteTaskSettings},
    sase_opener, task_answer, task_dependencies, task_relations, task_reqs,
    task_warning_row::{self, WarningKind},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ManagedLinkKind {
    DependsOn,
    Blocks,
    Moved,
    Links,
    LinkedFrom,
    SubProjects,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ManagedLogKind {
    Schedule,
    Work,
    Rotten,
    Cancel,
    Reopen,
    Agent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TaskChildKind {
    Authored,
    /// The `🅰️ **ANSWER:**` bullet ([`task_answer`]). This is a single-line
    /// check: only a direct child of a task is an answer, so a caller that
    /// classifies deeper lines treats this kind as [`Self::Authored`] there.
    Answer,
    /// One of Bob's warning rows ([`task_warning_row`]). It keeps its slot
    /// and is never filed. Like [`Self::Answer`], this is a single-line check:
    /// only a direct child of a task is one, and the same text deeper is a
    /// note.
    Warning(WarningKind),
    /// One direct SASE recipe fence opener. Body and closer lines belong to
    /// the fence and never appear as separate children; the opener carries
    /// the whole bounded extent through the layout module.
    SaseBlock,
    /// Gmail's direct link-only child wire. It is managed for transfer and
    /// scoop purposes, while its authored slot remains pinned by task tidy.
    Wire,
    Drawer {
        title: String,
    },
    ManagedLink(ManagedLinkKind),
    ManagedLog(ManagedLogKind),
    NestedTask {
        open: bool,
    },
    /// A checkbox child without the global filter: a requirement candidate.
    /// Structural position (parent chain, fences) is decided by
    /// [`task_reqs`][crate::native::task_reqs]; this single-line check only
    /// separates checkbox children from plain authored notes.
    Requirement {
        mark: task_reqs::ReqMark,
    },
}

impl TaskChildKind {
    /// Rows that stay with their task in every transfer. The answer and the
    /// SASE block have their own transfer rules, so neither is one.
    pub(crate) fn is_managed(&self) -> bool {
        matches!(
            self,
            Self::Wire
                | Self::Warning(_)
                | Self::ManagedLink(_)
                | Self::ManagedLog(_)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))] // Shared by the task merge phase.
pub(crate) struct ClassifiedTaskChild {
    pub(crate) line_index: usize,
    pub(crate) kind: TaskChildKind,
}

/// Classify one list-item line. `nested_task_open` comes from Bob's task
/// scanner when the caller has a note context; `None` means this caller only
/// needs the managed-line and drawer predicates. The default global filter
/// (`#task`) separates requirement checkboxes from nested tasks.
pub(crate) fn classify_task_child(
    line: &str,
    nested_task_open: Option<bool>,
) -> TaskChildKind {
    classify_task_child_with_filter(line, nested_task_open, "#task")
}

/// [`classify_task_child`] with an explicit global filter, so recursive
/// consumers can reuse the same whole-token match [`task_reqs`][crate::native::task_reqs]
/// uses for requirement recognition.
pub(crate) fn classify_task_child_with_filter(
    line: &str,
    nested_task_open: Option<bool>,
    global_filter: &str,
) -> TaskChildKind {
    classify_task_child_with_filter_and_gmail_folder(
        line,
        nested_task_open,
        global_filter,
        crate::native::gmail::config::DEFAULT_FOLDER,
    )
}

/// [`classify_task_child_with_filter`] with the configured Gmail mail-note
/// folder supplied by the caller's settings.
pub(crate) fn classify_task_child_with_filter_and_gmail_folder(
    line: &str,
    nested_task_open: Option<bool>,
    global_filter: &str,
    gmail_folder: &str,
) -> TaskChildKind {
    if task_relations::parse::is_subprojects_line(line) {
        return TaskChildKind::ManagedLink(ManagedLinkKind::SubProjects);
    }

    if task_dependencies::is_managed_link_line(line) {
        let kind = if task_dependencies::is_dependency_line(line) {
            ManagedLinkKind::DependsOn
        } else if task_dependencies::blocks::is_blocks_line(line) {
            ManagedLinkKind::Blocks
        } else if task_dependencies::moved::is_moved_line(line) {
            ManagedLinkKind::Moved
        } else if task_relations::is_links_line(line) {
            ManagedLinkKind::Links
        } else {
            ManagedLinkKind::LinkedFrom
        };
        return TaskChildKind::ManagedLink(kind);
    }

    if task_dependencies::blocks::is_cancel_log(line) {
        return TaskChildKind::ManagedLog(ManagedLogKind::Cancel);
    }

    if let Some(kind) = parse_managed_task_log_marker(line) {
        return TaskChildKind::ManagedLog(match kind {
            ManagedTaskLogKind::Schedule => ManagedLogKind::Schedule,
            ManagedTaskLogKind::Work => ManagedLogKind::Work,
            ManagedTaskLogKind::Rotten => ManagedLogKind::Rotten,
            ManagedTaskLogKind::Reopen => ManagedLogKind::Reopen,
            ManagedTaskLogKind::Agent => ManagedLogKind::Agent,
        });
    }

    if task_answer::is_answer_text(line) {
        return TaskChildKind::Answer;
    }

    if let Some(kind) = task_warning_row::warning_kind(line) {
        return TaskChildKind::Warning(kind);
    }

    if is_gmail_wire_bullet_in_folder(line, gmail_folder) {
        return TaskChildKind::Wire;
    }

    if is_sase_block_opener_text(line) {
        return TaskChildKind::SaseBlock;
    }

    if let Some(open) = nested_task_open {
        if carries_task_filter(line, global_filter) {
            return TaskChildKind::NestedTask { open };
        }
    } else if carries_task_filter(line, global_filter) {
        // Without a note context the caller cannot tell open from closed;
        // the line is still a task boundary, never a requirement.
        return TaskChildKind::Authored;
    }

    if let Some(mark) =
        task_reqs::checkbox_mark_without_filter(line, global_filter)
    {
        return TaskChildKind::Requirement { mark };
    }

    if let Some(body) = list_item_body(line)
        && let Some((title, _)) =
            super::capture_drawers::drawer_body_title(body)
        && !super::capture_drawers::is_reserved_drawer_key(
            &super::capture_drawers::drawer_key(title),
        )
        && !super::capture_drawers::is_structural_h2_key(
            &super::capture_drawers::drawer_key(title),
        )
    {
        return TaskChildKind::Drawer {
            title: title.to_string(),
        };
    }

    TaskChildKind::Authored
}

/// True for a Gmail watch bullet under `gmail_folder`. The pure classifier
/// has no vault or Gmail client context, so the folder comes from settings.
pub(crate) fn is_gmail_wire_bullet_in_folder(
    line: &str,
    gmail_folder: &str,
) -> bool {
    if gmail_folder.is_empty() {
        return false;
    }
    let Some(inner) = super::gmail::sync::scan::link_only_bullet(line) else {
        return false;
    };
    let Some(target) = super::gmail::sync::scan::link_target(inner) else {
        return false;
    };
    target
        .strip_prefix(gmail_folder)
        .is_some_and(|remainder| remainder.starts_with('/'))
}

/// True when `line` opens a `sase` fence: a bullet or bare opener whose
/// first info word is `sase` (ASCII case-insensitive), including a
/// following `@machine` or invalid trailing text. Depth and ownership are
/// decided by the caller through [`is_sase_block_line`]; this text check
/// alone only keeps single-line classifiers (split candidates, req toggles)
/// from mistaking a bullet opener for an authored note.
pub(crate) fn is_sase_block_opener_text(line: &str) -> bool {
    let Some(marker) = markdown::fence_marker(line) else {
        return false;
    };
    let info = &line[markdown::opener_info_start(line, &marker)..];
    sase_opener::is_sase_info(info)
}

/// True when `line_index` opens a direct `sase` child fence of `owner_line`:
/// the fence owner is the task, it is a direct child, and its info string
/// starts with `sase`. Covers bullet and bare openers, empty blocks, named
/// machines, and invalid (duplicate, unclosed, ambiguous-indent, extra info)
/// candidates alike; deeper examples and other languages stay inert.
pub(crate) fn is_sase_block_line(
    index: &markdown::MarkdownIndex,
    line_index: usize,
    owner_line: usize,
) -> bool {
    if !index.fences.iter().any(|fence| {
        fence.open_line == line_index && sase_opener::is_sase_info(&fence.info)
    }) {
        return false;
    }
    // The opener's list parent is the owning task for both scanned and
    // range-only indexes: `MarkdownIndex::parse` never assigns task owners,
    // so the owner fields stay empty there while the parent chain survives.
    index
        .lines
        .get(line_index)
        .is_some_and(|info| info.parent == Some(owner_line))
}

/// True when the checkbox body carries the task filter as a whole token.
fn carries_task_filter(line: &str, global_filter: &str) -> bool {
    list_item_body(line).is_some_and(|body| {
        !global_filter.is_empty()
            && body.split_whitespace().any(|token| token == global_filter)
    })
}

/// Classify list-item direct children of `parent`, preserving source order.
/// Nested task openness is derived using the same note settings as other Bob
/// task readers.
#[cfg_attr(not(test), allow(dead_code))] // Shared by the task merge phase.
pub(crate) fn classify_direct_children(
    contents: &str,
    parent: &NoteTask,
    settings: &NoteTaskSettings,
) -> Vec<ClassifiedTaskChild> {
    let scan = note_tasks::scan(contents, settings);
    classify_direct_children_with(
        &line_spans(contents),
        &scan.markdown,
        parent,
        &settings.global_filter,
        &settings.gmail_folder,
        |index| scan.task_at(index).map(|t| t.status_type.is_open()),
    )
}

/// [`classify_direct_children`] without the whole-note task scan: a direct
/// child that carries the global filter is a [`TaskChildKind::NestedTask`]
/// (reported open, since only its boundary matters to layout callers), every
/// other child classifies exactly as in the scanning form. The block-layout
/// module uses this so a drawer slot can be found with no vault settings.
pub(crate) fn classify_direct_children_by_filter(
    contents: &str,
    parent: &NoteTask,
    global_filter: &str,
    gmail_folder: &str,
) -> Vec<ClassifiedTaskChild> {
    classify_direct_children_with(
        &line_spans(contents),
        &markdown::MarkdownIndex::parse(contents),
        parent,
        global_filter,
        gmail_folder,
        |_| Some(true),
    )
}

pub(crate) fn classify_direct_children_with(
    lines: &[LineSpan<'_>],
    index: &markdown::MarkdownIndex,
    parent: &NoteTask,
    global_filter: &str,
    gmail_folder: &str,
    nested_task_open: impl Fn(usize) -> Option<bool>,
) -> Vec<ClassifiedTaskChild> {
    lines
        .iter()
        .enumerate()
        .skip(parent.line_index + 1)
        .take_while(|(_, line)| line.end <= parent.block_end)
        .filter_map(|(line_index, line)| {
            // A SASE fence opener comes before the normal fenced-line and
            // list-item skips: bare openers have no list body and no opener
            // is live, yet each direct candidate is one child. Body and
            // closer lines never match: they sit inside the fence range.
            if is_sase_block_line(index, line_index, parent.line_index) {
                return Some(ClassifiedTaskChild {
                    line_index,
                    kind: TaskChildKind::SaseBlock,
                });
            }
            if !index.is_child_of(line_index, parent.line_index)
                || list_item_body(line.text).is_none()
            {
                return None;
            }
            let kind = classify_task_child_with_filter_and_gmail_folder(
                line.text,
                nested_task_open(line_index),
                global_filter,
                gmail_folder,
            );
            Some(ClassifiedTaskChild { line_index, kind })
        })
        .collect()
}

#[cfg(test)]
mod tests;
