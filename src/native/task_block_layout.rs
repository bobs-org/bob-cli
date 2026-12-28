//! Task block layout: the one place that answers "where does a new child of
//! kind K go?" (`docs/task-requirements.md` §3).
//!
//! A task's direct children sit in eight zones, in order:
//!
//! 1. **Cancel Log** — first wherever a Cancel Log exists.
//! 2. **Answer** — the one `🅰️ **ANSWER:**` bullet, if any, with its details.
//! 3. **Managed links** — DEPENDS ON, BLOCKS, SUB-PROJECTS, LINKS, LINKED FROM.
//! 4. **SASE block** — the single direct `sase` recipe fence, if any.
//! 5. **Reqs** — each req moves with its whole subtree.
//! 6. **Authored** — loose notes and nested `#task` subtasks, authored order.
//! 7. **Drawers** — `NOTES` first, then the others in authored order.
//! 8. **Logs** — SCHEDULE, WORK, ROTTEN, REOPEN, in their existing relative
//!    order, then the Agent Log, which is always last.
//!
//! The answer is never a loose note: the first-req scoop leaves it in place.
//!
//! Gmail's direct link-only wire is a managed child pinned to its authored
//! slot. Tidy and first-req scoops leave it in place; merge keeps it with the
//! source task so its watch remains intact. Bob's own warning rows
//! ([`task_warning_row`][crate::native::task_warning_row]) are pinned the
//! same way. The SASE block keeps its exact
//! fence extent (not the generic through-next-sibling extent) and never
//! counts as authored prose, a note home, or scoopable content.
//! `set_sase_block` and `clear_sase_block` write that zone.
//!
//! Order inside a zone is authored order and is never re-sorted. Order is a
//! writer rule plus `bob task tidy`, which runs on request and from bob tick's
//! `tidy` step; it is never a validity rule. Tick leaves notes changed in the
//! last 10 minutes for a later run.
//!
//! **The NOTES rule.** A task that owns at least one req (any state, any
//! depth) keeps its notes in a `NOTES` drawer. The gesture that gives a task
//! its first req files the task's loose direct notes into `NOTES` in the same
//! write (the "first-req scoop"); later Bob-written notes file there too.
//! `NOTES` is created only when a note lands in it (`notes_drawer_birth =
//! with_first_note`), so a drawer is nonempty by construction. On a `^prj`
//! owner the home is the project note's `## Notes` section (Title Case when
//! created; an existing `## NOTES` spelling is kept), with column-zero
//! bullets.
//!
//! **Zero-req tasks keep loose notes.** A task with no reqs files an implicit
//! note after the leading children through the authored zone, before the
//! first drawer or trailing log. Tidy repairs authored children that drift
//! below drawers and keeps `NOTES` first on every task. Handwritten drift
//! remains valid until tidy runs.
//!
//! This module is pure: no filesystem, no clock. The shared RL and RW vectors
//! live in `tests/fixtures/task_reqs/` and are copied byte for byte by the
//! Obsidian twin.

use super::{
    capture::{
        dominant_indent_unit, first_child_indentation, line_spans, LineSpan,
    },
    capture_drawers::{self, Drawer, DrawerResolveOutcome, DrawerResolved},
    markdown::MarkdownIndex,
    note_tasks::{self, NoteTask, NoteTaskSettings},
    task_answer::DUPLICATE_ANSWER,
    task_children::{self, ManagedLogKind, TaskChildKind},
};

mod answer;
mod edit;
mod sase;
mod tidy;
mod writers;

#[cfg(test)]
mod tests;

pub(crate) use answer::{insert_answer, replace_answer};
pub(crate) use edit::{insert_lines, restore_final_newline};
// The public surface later epic phases import; nothing outside the module
// names every type yet.
#[allow(unused_imports)]
pub(crate) use sase::render_sase_fence_lines;
#[allow(unused_imports)]
pub(crate) use tidy::{
    canonicalize_new_task_block, plan_tidy, CanonicalReqBlock,
    CanonicalTaskBlock, TidyPlan, TidyPolicy,
};
#[allow(unused_imports)]
pub(crate) use writers::{
    clear_sase_block, drop_req, insert_reqs, restore_req, set_sase_block,
    toggle_note_req, InsertWrite, ReqTarget, ReqWrite, SaseWrite,
    ToggleDirection, ToggleWrite, WriteRefusal,
};

/// Drawer key of the notes drawer a req-owning task keeps.
/// Identity key shared by every spelling of the notes home.
pub(crate) const NOTES_KEY: &str = "NOTES";
/// Title every writer uses when it creates the notes drawer.
pub(crate) const NOTES_TITLE: &str = "Notes";

/// Title Case heading created for a `^prj` task's `## Notes` section.
pub(crate) const NOTES_SECTION_TITLE: &str = "Notes";

/// The global filter default; zone detection only needs it to tell a nested
/// `#task` from a requirement, and drawer slots need neither.
const DEFAULT_FILTER: &str = "#task";

/// A child zone, in canonical order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Zone {
    CancelLog,
    Answer,
    ManagedLinks,
    SaseBlock,
    Reqs,
    Authored,
    Drawers,
    Logs,
}

/// The kind of child a writer wants to add.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChildKind {
    /// The `❌ **CANCEL LOG**` marker: the task's first child.
    CancelLog,
    /// The answer bullet: after an existing answer, else after the Cancel
    /// Log, else before the first child.
    Answer,
    /// A managed link line: the end of the managed-link zone (the per-kind
    /// writers keep their finer order inside the zone).
    ManagedLink,
    /// The task's SASE recipe fence: after the last SASE block, else the
    /// managed-link slot. Later writers set, replace, and clear this zone.
    SaseBlock,
    /// A requirement: the end of the reqs zone.
    Req,
    /// A loose authored child (a note or a nested `#task`). It lands after
    /// the leading children through the authored zone, before any drawer.
    Authored,
    /// A new drawer header other than `NOTES`: before the first managed log.
    Drawer,
    /// A new `NOTES` header: first among the drawers.
    NotesDrawer,
    /// A new managed log: before an Agent Log, else the end of the block.
    Log,
    /// A new Agent Log: the end of the block.
    AgentLog,
}

impl ChildKind {
    /// Short stable name used by vectors.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::CancelLog => "cancel-log",
            Self::Answer => "answer",
            Self::ManagedLink => "managed-link",
            Self::SaseBlock => "sase-block",
            Self::Req => "req",
            Self::Authored => "authored",
            Self::Drawer => "drawer",
            Self::NotesDrawer => "notes-drawer",
            Self::Log => "log",
            Self::AgentLog => "agent-log",
        }
    }

    /// Parse a vector's kind name.
    #[cfg(test)]
    pub(crate) fn parse(name: &str) -> Option<Self> {
        [
            Self::CancelLog,
            Self::Answer,
            Self::ManagedLink,
            Self::SaseBlock,
            Self::Req,
            Self::Authored,
            Self::Drawer,
            Self::NotesDrawer,
            Self::Log,
            Self::AgentLog,
        ]
        .into_iter()
        .find(|kind| kind.name() == name)
    }
}

/// An insertion point: insert new lines before `line_index`
/// (`line_index == line count` appends), at the given child indentation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Slot {
    pub(crate) line_index: usize,
    pub(crate) offset: usize,
    pub(crate) indent: String,
}

/// One direct child of a task, with its extent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BlockChild {
    /// 0-based head line.
    pub(crate) line: usize,
    /// 0-based last line of the child's extent, inclusive: everything up to
    /// the next sibling, so trailing blank lines travel with their child.
    pub(crate) end: usize,
    pub(crate) kind: TaskChildKind,
    pub(crate) zone: Zone,
}

impl BlockChild {
    /// The last nonblank line of the child's extent.
    pub(crate) fn content_end(&self, lines: &[LineSpan<'_>]) -> usize {
        let mut end = self.end;
        while end > self.line && lines[end].text.trim().is_empty() {
            end -= 1;
        }
        end
    }

    /// A plain authored note: not a nested `#task`.
    pub(crate) fn is_loose_note(&self) -> bool {
        matches!(self.kind, TaskChildKind::Authored)
    }

    /// A Bob-managed child that stays in whatever slot it has: a Gmail wire
    /// or a warning row.
    fn keeps_its_slot(&self) -> bool {
        matches!(self.kind, TaskChildKind::Wire | TaskChildKind::Warning(_))
    }

    fn is_agent_log(&self) -> bool {
        self.kind == TaskChildKind::ManagedLog(ManagedLogKind::Agent)
    }

    pub(crate) fn is_notes_drawer(&self) -> bool {
        matches!(
            &self.kind,
            TaskChildKind::Drawer { title }
                if capture_drawers::drawer_key(title) == NOTES_KEY
        )
    }
}

/// A task's direct children in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskBlock {
    pub(crate) task_line: usize,
    /// 0-based last line of the task block, inclusive.
    pub(crate) last_line: usize,
    pub(crate) children: Vec<BlockChild>,
}

impl TaskBlock {
    pub(crate) fn read(
        contents: &str,
        task: &NoteTask,
        global_filter: &str,
        gmail_folder: &str,
    ) -> Self {
        Self::read_indexed(
            &line_spans(contents),
            &MarkdownIndex::parse(contents),
            task,
            global_filter,
            gmail_folder,
        )
    }

    pub(crate) fn read_indexed(
        lines: &[LineSpan<'_>],
        index: &MarkdownIndex,
        task: &NoteTask,
        global_filter: &str,
        gmail_folder: &str,
    ) -> Self {
        let last_line = block_last_line(lines, task);
        let classified = task_children::classify_direct_children_with(
            lines,
            index,
            task,
            global_filter,
            gmail_folder,
            |_| Some(true),
        );
        let children = classified
            .iter()
            .enumerate()
            .map(|(position, child)| {
                // A SASE child keeps its exact fence extent (bounded end),
                // not the generic through-next-sibling extent: separators
                // and unclassified text around it stay unowned so guards
                // and writers copy byte-preserving ranges.
                let end = if matches!(child.kind, TaskChildKind::SaseBlock) {
                    index
                        .fences
                        .iter()
                        .find(|fence| fence.open_line == child.line_index)
                        .map_or(
                            classified
                                .get(position + 1)
                                .map_or(last_line, |next| next.line_index - 1),
                            |fence| {
                                fence.end_line.saturating_sub(1).min(last_line)
                            },
                        )
                } else {
                    classified
                        .get(position + 1)
                        .map_or(last_line, |next| next.line_index - 1)
                };
                BlockChild {
                    line: child.line_index,
                    end,
                    zone: zone_of(&child.kind),
                    kind: child.kind.clone(),
                }
            })
            .collect();
        Self {
            task_line: task.line_index,
            last_line,
            children,
        }
    }

    /// True when the task owns at least one req (any state, any depth: a
    /// deeper req always hangs off a depth-1 req).
    pub(crate) fn owns_reqs(&self) -> bool {
        self.children.iter().any(|child| child.zone == Zone::Reqs)
    }

    fn last_in(&self, accept: impl Fn(Zone) -> bool) -> Option<&BlockChild> {
        self.children.iter().rev().find(|child| accept(child.zone))
    }

    fn first_in(&self, zone: Zone) -> Option<&BlockChild> {
        self.children.iter().find(|child| child.zone == zone)
    }
}

/// The zone a classified child belongs to.
pub(crate) fn zone_of(kind: &TaskChildKind) -> Zone {
    match kind {
        TaskChildKind::ManagedLog(ManagedLogKind::Cancel) => Zone::CancelLog,
        TaskChildKind::Answer => Zone::Answer,
        TaskChildKind::ManagedLink(_) => Zone::ManagedLinks,
        TaskChildKind::SaseBlock => Zone::SaseBlock,
        TaskChildKind::Requirement { .. } => Zone::Reqs,
        TaskChildKind::Authored
        | TaskChildKind::Wire
        | TaskChildKind::Warning(_)
        | TaskChildKind::NestedTask { .. } => Zone::Authored,
        TaskChildKind::Drawer { .. } => Zone::Drawers,
        TaskChildKind::ManagedLog(_) => Zone::Logs,
    }
}

/// Last line index inside `task`'s block (`block_end` is a byte offset).
pub(crate) fn block_last_line(
    lines: &[LineSpan<'_>],
    task: &NoteTask,
) -> usize {
    lines
        .partition_point(|line| line.end < task.block_end)
        .min(lines.len().saturating_sub(1))
        .max(task.line_index)
}

/// Byte offset of the start of `line_index`; the line count maps to the end
/// of the note.
pub(crate) fn line_offset(lines: &[LineSpan<'_>], line_index: usize) -> usize {
    match line_index {
        0 => 0,
        index => lines
            .get(index - 1)
            .or_else(|| lines.last())
            .map_or(0, |line| line.end),
    }
}

/// The indentation a new direct child of `task` takes: the first existing
/// child's, else the note's dominant indent unit, else a tab.
pub(crate) fn child_indent(lines: &[LineSpan<'_>], task: &NoteTask) -> String {
    first_child_indentation(
        lines,
        task.line_index,
        task.block_end,
        &task.indentation,
    )
    .or_else(|| {
        dominant_indent_unit(lines)
            .map(|unit| format!("{}{}", task.indentation, unit))
    })
    .unwrap_or_else(|| format!("{}\t", task.indentation))
}

/// Where a new child of `kind` goes under `task`.
pub(crate) fn insertion_offset(
    contents: &str,
    task: &NoteTask,
    kind: ChildKind,
    settings: &NoteTaskSettings,
) -> Slot {
    let lines = line_spans(contents);
    let block = TaskBlock::read(
        contents,
        task,
        &settings.global_filter,
        &settings.gmail_folder,
    );
    let line_index = slot_line(&lines, &block, kind);
    Slot {
        line_index,
        offset: line_offset(&lines, line_index),
        indent: child_indent(&lines, task),
    }
}

fn slot_line(
    lines: &[LineSpan<'_>],
    block: &TaskBlock,
    kind: ChildKind,
) -> usize {
    // A SASE child ends at its exact fence extent, so `after` uses the raw
    // end (its closer is never blank) instead of trimming payload blanks
    // that are significant recipe bytes.
    let after = |child: &BlockChild| {
        if matches!(child.kind, TaskChildKind::SaseBlock) {
            child.end + 1
        } else {
            child.content_end(lines) + 1
        }
    };
    let end_through = |last: Zone| {
        block
            .last_in(|zone| zone <= last)
            .map(after)
            .or_else(|| block.children.first().map(|child| child.line))
            .unwrap_or(block.last_line + 1)
    };
    let sase_end = || {
        block
            .last_in(|zone| zone == Zone::SaseBlock)
            .map(after)
            .unwrap_or_else(|| end_through(Zone::ManagedLinks))
    };
    let tail = || {
        block
            .first_in(Zone::Logs)
            .map_or(block.last_line + 1, |log| log.line)
    };
    match kind {
        ChildKind::CancelLog => block.task_line + 1,
        ChildKind::Answer => end_through(Zone::Answer),
        ChildKind::ManagedLink => end_through(Zone::ManagedLinks),
        ChildKind::SaseBlock => sase_end(),
        ChildKind::Req => block
            .last_in(|zone| zone == Zone::Reqs)
            .map(after)
            .unwrap_or_else(sase_end),
        ChildKind::Authored => {
            let last = block
                .children
                .iter()
                .take_while(|child| child.zone <= Zone::Authored)
                .last();
            last.map(after).unwrap_or_else(|| {
                block
                    .children
                    .first()
                    .map_or(block.last_line + 1, |child| child.line)
            })
        }
        ChildKind::Drawer => tail(),
        ChildKind::NotesDrawer => block
            .first_in(Zone::Drawers)
            .map_or_else(tail, |drawer| drawer.line),
        ChildKind::Log => block
            .children
            .iter()
            .find(|child| child.is_agent_log())
            .map_or(block.last_line + 1, |log| log.line),
        ChildKind::AgentLog => block.last_line + 1,
    }
}

/// Byte offset where a new drawer header lands: a created `NOTES` lands
/// first among the drawers, every other drawer keeps today's position
/// (before the first managed log, else the end of the block). It needs no
/// vault settings, so `capture_drawers::ensure_drawer` routes through it.
pub(crate) fn drawer_header_offset(
    contents: &str,
    task: &NoteTask,
    notes_first: bool,
) -> usize {
    let lines = line_spans(contents);
    let block = TaskBlock::read(
        contents,
        task,
        DEFAULT_FILTER,
        crate::native::gmail::config::DEFAULT_FOLDER,
    );
    let kind = if notes_first {
        ChildKind::NotesDrawer
    } else {
        ChildKind::Drawer
    };
    line_offset(&lines, slot_line(&lines, &block, kind))
}

/// The resolution that creates a task-child `NOTES` drawer.
fn create_notes() -> DrawerResolved {
    DrawerResolved {
        outcome: DrawerResolveOutcome::Create {
            title: NOTES_TITLE.to_string(),
            key: NOTES_KEY.to_string(),
            slug: "notes".to_string(),
            marker: capture_drawers::DrawerMarker::Bold,
        },
        created: true,
        warning: None,
    }
}

/// The resolution that creates a project note's Title Case `## Notes` section.
fn create_prj_notes() -> DrawerResolved {
    DrawerResolved {
        outcome: DrawerResolveOutcome::Create {
            title: NOTES_SECTION_TITLE.to_string(),
            key: NOTES_KEY.to_string(),
            slug: "notes".to_string(),
            marker: capture_drawers::DrawerMarker::Section,
        },
        created: true,
        warning: None,
    }
}

/// Create the task's `NOTES` drawer (first among the drawers) and return the
/// note with it, the drawer, and `true`. Callers use this only when
/// [`note_home`] answered [`NoteHome::NewNotes`]. On a `^prj` owner this is
/// the note's Title Case `## Notes` section, not a task-child bullet.
pub(crate) fn ensure_notes_drawer(
    contents: &str,
    task: &NoteTask,
) -> Result<(String, Drawer, bool), String> {
    let resolved = if capture_drawers::is_prj_parent(contents, task) {
        create_prj_notes()
    } else {
        create_notes()
    };
    capture_drawers::ensure_drawer(contents, task, &resolved)
}

/// The project note's `## Notes` (or `## NOTES`) H2 section, if any.
/// Mirrors `taskBlockProjectNotesDrawer`.
pub(crate) fn project_notes_drawer(contents: &str) -> Option<Drawer> {
    capture_drawers::project_h2_drawers(contents)
        .into_iter()
        .find(|drawer| drawer.key == NOTES_KEY)
}

/// The NOTES home of `task`: the project `## Notes` section on a `^prj`
/// owner, else the task-child `NOTES` drawer.
pub(crate) fn notes_drawer(contents: &str, task: &NoteTask) -> Option<Drawer> {
    if capture_drawers::is_prj_parent(contents, task) {
        project_notes_drawer(contents)
    } else {
        capture_drawers::drawers(contents, task)
            .into_iter()
            .find(|drawer| drawer.key == NOTES_KEY)
    }
}

/// Title written when NOTES is created for `task`: Title Case `Notes` on a
/// `^prj` owner, else the bold drawer title `Notes`.
pub(crate) fn notes_create_title(
    contents: &str,
    task: &NoteTask,
) -> &'static str {
    if capture_drawers::is_prj_parent(contents, task) {
        NOTES_SECTION_TITLE
    } else {
        NOTES_TITLE
    }
}

/// Where a Bob-written loose note on `task` files, following the NOTES rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoteHome {
    /// A non-project task with no reqs: a loose child in the authored slot.
    Loose(Slot),
    /// A req-owning task that already keeps a `NOTES` drawer.
    Notes(Drawer),
    /// A req-owning task with no `NOTES` drawer: create it, then file in it.
    NewNotes,
}

pub(crate) fn note_home(
    contents: &str,
    task: &NoteTask,
    settings: &NoteTaskSettings,
) -> NoteHome {
    // A project's `^prj` task always owns the project note's `## Notes`
    // section, even before its first requirement. Unlike an ordinary
    // zero-req task, it never gets loose task-child notes.
    if capture_drawers::is_prj_parent(contents, task) {
        return notes_drawer(contents, task)
            .map_or(NoteHome::NewNotes, NoteHome::Notes);
    }
    let block = TaskBlock::read(
        contents,
        task,
        &settings.global_filter,
        &settings.gmail_folder,
    );
    if !block.owns_reqs() {
        return NoteHome::Loose(insertion_offset(
            contents,
            task,
            ChildKind::Authored,
            settings,
        ));
    }
    notes_drawer(contents, task).map_or(NoteHome::NewNotes, NoteHome::Notes)
}

/// Why a child is out of place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ViolationKind {
    /// The child sits after a child of a later zone.
    OutOfZone { zone: Zone },
    /// `NOTES` is not the first drawer.
    NotesNotFirst,
    /// A req-owning task keeps a loose note outside `NOTES`.
    NoteOutsideNotes,
    /// The task already has an answer above this one.
    DuplicateAnswer,
}

impl ViolationKind {
    /// Short stable name used by vectors.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::OutOfZone { .. } => "out-of-zone",
            Self::NotesNotFirst => "notes-not-first",
            Self::NoteOutsideNotes => "note-outside-notes",
            Self::DuplicateAnswer => DUPLICATE_ANSWER,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Violation {
    /// 0-based head line of the displaced child.
    pub(crate) line_index: usize,
    pub(crate) kind: ViolationKind,
}

/// Sort key of a child: its zone rank, plus a sub-rank that puts `NOTES`
/// first among drawers on every task and the Agent Log last among logs.
fn sort_key(child: &BlockChild) -> (u8, u8) {
    let rank = match child.zone {
        Zone::CancelLog => 0,
        Zone::Answer => 1,
        Zone::ManagedLinks => 2,
        Zone::SaseBlock => 3,
        Zone::Reqs => 4,
        Zone::Authored => 5,
        Zone::Drawers => 6,
        Zone::Logs => 7,
    };
    let sub = u8::from(match child.zone {
        Zone::Drawers => !child.is_notes_drawer(),
        _ => child.is_agent_log(),
    });
    (rank, sub)
}

/// Child positions (into [`TaskBlock::children`]) in canonical order: a
/// stable sort, so authored order survives inside each zone. Gmail wires,
/// warning rows, and unclosed SASE fences keep their slot.
pub(crate) fn desired_order(
    block: &TaskBlock,
    index: &MarkdownIndex,
) -> Vec<usize> {
    desired_order_with(block, |child| {
        child.keeps_its_slot()
            || (matches!(child.kind, TaskChildKind::SaseBlock)
                && index.fences.iter().any(|fence| {
                    fence.open_line == child.line && fence.close_line.is_none()
                }))
    })
}

/// [`desired_order`] with extra pinned children, which keep their authored
/// slot the way a Gmail wire does.
pub(crate) fn desired_order_with(
    block: &TaskBlock,
    pinned: impl Fn(&BlockChild) -> bool,
) -> Vec<usize> {
    let mut movable: Vec<usize> = (0..block.children.len())
        .filter(|&index| !pinned(&block.children[index]))
        .collect();
    movable.sort_by_key(|&index| sort_key(&block.children[index]));
    let mut movable = movable.into_iter();
    block
        .children
        .iter()
        .enumerate()
        .map(|(index, child)| {
            if pinned(child) {
                index
            } else {
                movable.next().expect("one movable child per open slot")
            }
        })
        .collect()
}

/// Every way the block drifts from the canonical layout.
pub(crate) fn layout_violations(
    contents: &str,
    task: &NoteTask,
    settings: &NoteTaskSettings,
) -> Vec<Violation> {
    let block = TaskBlock::read(
        contents,
        task,
        &settings.global_filter,
        &settings.gmail_folder,
    );
    let owns_reqs = block.owns_reqs();
    let mut violations = Vec::new();
    let mut highest: Option<(u8, u8)> = None;
    let mut answered = false;
    for child in &block.children {
        // Wires and warning rows are Bob-managed, but their direct-child slot
        // is pinned. They do not participate in ordering violations.
        if child.keeps_its_slot() {
            continue;
        }
        let key = sort_key(child);
        if highest.is_some_and(|highest| key < highest) {
            let kind = if child.zone == Zone::Drawers && child.is_notes_drawer()
            {
                ViolationKind::NotesNotFirst
            } else {
                ViolationKind::OutOfZone { zone: child.zone }
            };
            violations.push(Violation {
                line_index: child.line,
                kind,
            });
        }
        highest = Some(highest.map_or(key, |highest| highest.max(key)));
        if child.zone == Zone::Answer && std::mem::replace(&mut answered, true)
        {
            violations.push(Violation {
                line_index: child.line,
                kind: ViolationKind::DuplicateAnswer,
            });
        }
        if owns_reqs && child.zone == Zone::Authored && child.is_loose_note() {
            violations.push(Violation {
                line_index: child.line,
                kind: ViolationKind::NoteOutsideNotes,
            });
        }
    }
    violations
}

/// The scanned task at `line_index`, for callers that rescan after a write.
pub(crate) fn find_task(
    contents: &str,
    line_index: usize,
    settings: &NoteTaskSettings,
) -> Option<NoteTask> {
    note_tasks::scan(contents, settings)
        .tasks()
        .iter()
        .find(|task| task.line_index == line_index)
        .cloned()
}
