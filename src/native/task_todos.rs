//! The one detector for unfinished TODOs in Bob tasks.
//!
//! `docs/task-todos.md` is the contract: what a marker is, which text of a
//! task counts, and when Bob asks before arming one. This module composes
//! the note's existing readers ([`super::note_tasks::scan`], the
//! [`task_reqs`] forest, and [`task_anatomy::anatomy_for_note`]) and returns
//! one record per task. Counts are derived from the text every time; nothing
//! is stored, and a TODO never changes a lane, status, or digest.
//!
//! This module is pure: no filesystem, no clock. The shared vectors live in
//! `tests/fixtures/task_todos/` and every plugin twin copies them byte for
//! byte.

pub(crate) mod card;
pub(crate) mod confirm;
pub(crate) mod display;
mod mask;

use std::{collections::HashMap, ops::Range};

use super::{
    agent_tags::{self, AGENT_TAG},
    agents::requests::{is_refusal_row, Lane},
    capture::{line_spans, list_item_body},
    gkeep::route::ROUTE_WARNING_MARKER as KEEP_ROUTE_MARKER,
    gmail::sync::health::ROUTE_WARNING_MARKER as GMAIL_ROUTE_MARKER,
    markdown::{strictly_closed_frontmatter_end, MarkdownIndex},
    note_stamp::strip_note_stamp,
    note_tasks::{
        sase_blocks::SaseBlock, NoteTask, NoteTaskScan, NoteTaskSettings,
    },
    task_anatomy::{self, AnatomyRole, AnatomyRow},
    task_reqs::{self, EffectiveReqState, ReqMark, ReqNode},
};
use mask::{Comment, MaskedLine};

/// The marker word. A note without it needs no marker work at all.
pub(crate) const WORD: &str = "TODO";

/// Longest [`TodoItem::excerpt`], in characters, `…` included.
pub(crate) const MAX_EXCERPT_CHARS: usize = 120;

/// The kind of row a marker sits on. A continuation line takes its row's
/// kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TodoKind {
    Title,
    Req,
    Note,
    Checklist,
    SaseBlock,
}

impl TodoKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Req => "req",
            Self::Note => "note",
            Self::Checklist => "checklist",
            Self::SaseBlock => "sase-block",
        }
    }
}

/// One marker. Spans are half-open UTF-8 byte ranges in the raw line,
/// without its line ending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TodoItem {
    pub(crate) kind: TodoKind,
    /// 0-based line index.
    pub(crate) line_index: usize,
    /// The marker's source text: `TODO:`, `TODO(owner):`, or a stub's
    /// `TODO` / `TODO(owner)`.
    pub(crate) header: String,
    pub(crate) header_span: Range<usize>,
    /// The text after the header, up to the next header or the line end,
    /// without surrounding whitespace, comments, fields, or a block ID.
    pub(crate) body_span: Range<usize>,
    /// The parts of the body a display surface warms: no code, links, URLs,
    /// fields, comments, or struck text.
    pub(crate) paint_spans: Vec<Range<usize>>,
    /// The body as written. Compare this, never the excerpt.
    pub(crate) body: String,
    /// The body as plain text, at most [`MAX_EXCERPT_CHARS`] characters.
    pub(crate) excerpt: String,
}

impl TodoItem {
    /// The marker and its excerpt, as a card or an error lists it.
    pub(crate) fn excerpt_line(&self) -> String {
        format!("{} {}", self.header, self.excerpt)
            .trim_end()
            .to_owned()
    }
}

/// The TODOs of one task, in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskTodos {
    /// 0-based line index of the task.
    pub(crate) line_index: usize,
    pub(crate) block_id: Option<String>,
    /// Markers that count. Always empty for a closed task.
    pub(crate) items: Vec<TodoItem>,
    /// Markers in a closed task: drawn faded, never counted.
    pub(crate) faded: Vec<TodoItem>,
}

impl TaskTodos {
    fn none(task: &NoteTask) -> Self {
        Self {
            line_index: task.line_index,
            block_id: task.block_id.clone(),
            items: Vec::new(),
            faded: Vec::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        self.items.len()
    }
}

/// Find the TODOs of every task in `contents`.
#[cfg(test)]
pub(crate) fn note_todos(
    contents: &str,
    settings: &NoteTaskSettings,
) -> Vec<TaskTodos> {
    let scan = super::note_tasks::scan(contents, settings);
    note_todos_in(contents, &scan, settings)
}

/// How many TODOs the task on the first line of `block` still has. `None`
/// when no task starts there. `block` is one unindented block of a note.
pub(crate) fn block_todo_count(
    block: &str,
    settings: &NoteTaskSettings,
) -> Option<usize> {
    let scan = super::note_tasks::scan(block, settings);
    scan.task_at(0)?;
    note_todos_in(block, &scan, settings)
        .into_iter()
        .find(|task| task.line_index == 0)
        .map(|task| task.items.len())
}

/// [`note_todos`] over a note's existing scan.
fn note_todos_in(
    contents: &str,
    scan: &NoteTaskScan,
    settings: &NoteTaskSettings,
) -> Vec<TaskTodos> {
    if !contents.contains(WORD) {
        return scan.tasks().iter().map(TaskTodos::none).collect();
    }
    let spans = line_spans(contents);
    let reqs = task_reqs::forest_for_note(&spans, scan, settings);
    let anatomy = task_anatomy::anatomy_for_note(&spans, scan, &reqs, settings);
    let lines: Vec<&str> = spans.iter().map(|line| line.text).collect();
    todos_for_note(&lines, scan, &reqs, &anatomy)
}

/// [`note_todos`] over a note's existing lines, scan, requirements, and
/// anatomy. Records keep the order of [`NoteTaskScan::tasks`].
pub(crate) fn todos_for_note(
    lines: &[&str],
    scan: &NoteTaskScan,
    reqs: &[ReqNode],
    anatomy: &[AnatomyRow],
) -> Vec<TaskTodos> {
    let mut found: Vec<TaskTodos> =
        scan.tasks().iter().map(TaskTodos::none).collect();
    if found.is_empty() || !lines.iter().any(|line| line.contains(WORD)) {
        return found;
    }
    let scopes = Scopes::new(lines, scan, reqs, anatomy);
    let mut comment = Comment::default();
    let start = strictly_closed_frontmatter_end(lines).map_or(0, |end| end + 1);
    let mut resolved: Vec<Option<Resolved>> = vec![None; lines.len()];
    for (index, line) in lines.iter().enumerate().skip(start) {
        let info = &scan.markdown.lines[index];
        if let Some(fence) = info.fence {
            // Only an opener has a parent. A fence neither opens nor closes
            // a comment around it.
            if let Some(owner) = info.parent
                && let SaseBlock::Present {
                    line: opener, text, ..
                } = scan.sase_block(owner)
                && *opener == index + 1
            {
                let end =
                    scan.markdown.fences[fence].close_line.unwrap_or(index + 1);
                add(
                    &mut found,
                    scan,
                    owner,
                    recipe_items(lines, index + 1..end, text),
                );
            }
            continue;
        }
        let row = scopes
            .resolve(index, info.parent.and_then(|parent| resolved[parent]));
        resolved[index] = row;
        let live = row.and_then(|row| Some((row, row.scope.kind()?)));
        let wanted = live.is_some() && line.contains(WORD);
        if !wanted && !comment.touches(line) {
            continue;
        }
        let masked = MaskedLine::new(line, &mut comment, true);
        if wanted && let Some((row, kind)) = live {
            add(
                &mut found,
                scan,
                row.owner,
                line_items(&masked, index, kind, row.stub_from),
            );
        }
    }
    found
}

fn add(
    found: &mut [TaskTodos],
    scan: &NoteTaskScan,
    owner: usize,
    items: Vec<TodoItem>,
) {
    let Ok(at) = scan
        .tasks()
        .binary_search_by_key(&owner, |task| task.line_index)
    else {
        return;
    };
    if is_closed(&scan.tasks()[at]) {
        found[at].faded.extend(items);
    } else {
        found[at].items.extend(items);
    }
}

/// The same open-task test as `bob agents requests`.
fn is_closed(task: &NoteTask) -> bool {
    Lane::of(task.status_symbol, task.status_type).is_closed()
}

// ----------------------------------------------------------------- arming

/// Whether `task` is an open task whose own `line` carries a live `#agent`
/// tag, so that it is a live agent request. Blocked tasks are included;
/// near misses and retired spellings are not.
pub(crate) fn is_armed(line: &str, task: &NoteTask) -> bool {
    !is_closed(task)
        && agent_tags::line_tags(line)
            .iter()
            .any(|entry| entry.tag == AGENT_TAG)
}

/// Whether a write newly arms a task: it is armed afterwards, and before
/// the write it was absent (`None`), closed, or untagged.
pub(crate) fn newly_arms(before: Option<bool>, after: bool) -> bool {
    after && before != Some(true)
}

// ------------------------------------------------------------ what counts

/// How a row's own text and the rows beneath it count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// The row counts, and so do its continuation lines.
    Live(TodoKind),
    /// A drawer's title: the drawer's rows count, its name does not.
    Drawer,
    /// A hand-ticked requirement: only a pending requirement beneath it
    /// counts again.
    Met,
    /// Nothing here counts, at any depth.
    Dead,
}

impl Scope {
    fn kind(self) -> Option<TodoKind> {
        match self {
            Self::Live(kind) => Some(kind),
            Self::Drawer | Self::Met | Self::Dead => None,
        }
    }

    /// `kind` beneath this row. Only rows that can lie under a met
    /// requirement without being one use it.
    fn beneath(self, kind: TodoKind) -> Self {
        match self {
            Self::Met | Self::Dead => self,
            Self::Live(_) | Self::Drawer => Self::Live(kind),
        }
    }
}

/// One line's owning task and scope.
#[derive(Debug, Clone, Copy)]
struct Resolved {
    owner: usize,
    scope: Scope,
    /// Where the row's text starts when the row may be a stub.
    stub_from: Option<usize>,
}

struct Scopes<'a> {
    lines: &'a [&'a str],
    scan: &'a NoteTaskScan,
    roles: HashMap<usize, AnatomyRole>,
    reqs: HashMap<usize, &'a ReqNode>,
}

impl<'a> Scopes<'a> {
    fn new(
        lines: &'a [&'a str],
        scan: &'a NoteTaskScan,
        reqs: &'a [ReqNode],
        anatomy: &[AnatomyRow],
    ) -> Self {
        Self {
            lines,
            scan,
            roles: anatomy
                .iter()
                .map(|row| (row.line_index, row.role))
                .collect(),
            reqs: reqs.iter().map(|req| (req.line_index, req)).collect(),
        }
    }

    /// Resolve one unfenced line from its already resolved parent. `None`
    /// is a line outside every task.
    fn resolve(
        &self,
        index: usize,
        parent: Option<Resolved>,
    ) -> Option<Resolved> {
        // Every task starts over: a nested task never inherits its
        // parent's state.
        if self.scan.task_at(index).is_some() {
            return Some(Resolved {
                owner: index,
                scope: Scope::Live(TodoKind::Title),
                stub_from: None,
            });
        }
        let parent = parent?;
        let line = self.lines[index];
        let role = self.roles.get(&index).copied();
        let scope = match role {
            _ if parent.scope == Scope::Dead => Scope::Dead,
            Some(AnatomyRole::Req) => self.req_scope(index),
            Some(AnatomyRole::Drawer) => Scope::Drawer,
            Some(AnatomyRole::Note) if is_bob_warning(line) => Scope::Dead,
            Some(AnatomyRole::Note) => parent.scope.beneath(TodoKind::Note),
            Some(AnatomyRole::Checklist) => {
                if checkbox(line)
                    .is_some_and(|(mark, _)| matches!(mark, 'x' | 'X' | '-'))
                {
                    Scope::Dead
                } else {
                    parent.scope.beneath(TodoKind::Checklist)
                }
            }
            // Answers, managed links, wires, and logs, with everything under
            // them.
            Some(_) => Scope::Dead,
            // A quote is somebody else's words.
            None if !self.scan.markdown.lines[index].live => Scope::Dead,
            // A continuation line reads as part of its row.
            None => parent.scope,
        };
        let stub_from = (role.is_some() && scope.kind().is_some())
            .then(|| row_text_start(line));
        Some(Resolved {
            owner: parent.owner,
            scope,
            stub_from,
        })
    }

    fn req_scope(&self, index: usize) -> Scope {
        let Some(req) = self.reqs.get(&index) else {
            return Scope::Live(TodoKind::Req);
        };
        match req.state {
            EffectiveReqState::Dropped
            | EffectiveReqState::Carried
            | EffectiveReqState::Excluded { .. } => Scope::Dead,
            // Under a done owner every open requirement is met too; those
            // markers still draw faded. A tick is the requirement's own.
            EffectiveReqState::Met if req.mark == ReqMark::LegacyMet => {
                Scope::Met
            }
            EffectiveReqState::Met
            | EffectiveReqState::Moot
            | EffectiveReqState::Pending => Scope::Live(TodoKind::Req),
        }
    }
}

/// Bob's own warning rows: an agent refusal, or a Gmail or Keep route
/// warning.
fn is_bob_warning(line: &str) -> bool {
    is_refusal_row(line)
        || list_item_body(line).is_some_and(|body| {
            body.starts_with(GMAIL_ROUTE_MARKER)
                || body.starts_with(KEEP_ROUTE_MARKER)
        })
}

/// A list row's checkbox mark and the text after the box.
fn checkbox(line: &str) -> Option<(char, &str)> {
    checkbox_lead(list_item_body(line)?)
}

/// [`checkbox`] of a row's text, without its bullet.
fn checkbox_lead(body: &str) -> Option<(char, &str)> {
    let rest = body.strip_prefix('[')?;
    let mark = rest.chars().next()?;
    let rest = rest[mark.len_utf8()..].strip_prefix(']')?;
    (rest.is_empty() || rest.starts_with([' ', '\t']))
        .then(|| (mark, rest.trim_start_matches([' ', '\t'])))
}

/// Byte offset of a row's text: past its bullet, checkbox, and note stamp.
fn row_text_start(line: &str) -> usize {
    let text = match checkbox(line) {
        Some((_, rest)) => rest,
        None => list_item_body(line).unwrap_or(line),
    };
    line.len() - strip_note_stamp(text).len()
}

// ---------------------------------------------------------------- markers

/// Every marker on one masked line. `stub_from` is the start of the row's
/// text when the whole row may be a stub.
fn line_items(
    masked: &MaskedLine<'_>,
    line_index: usize,
    kind: TodoKind,
    stub_from: Option<usize>,
) -> Vec<TodoItem> {
    let headers = masked.headers();
    if headers.is_empty() {
        return stub_from
            .and_then(|from| masked.stub(from))
            .map(|header| {
                item(masked, line_index, kind, header.clone(), header.end)
            })
            .into_iter()
            .collect();
    }
    headers
        .iter()
        .enumerate()
        .map(|(at, header)| {
            let end = headers
                .get(at + 1)
                .map_or(masked.line.len(), |next| next.start);
            item(masked, line_index, kind, header.clone(), end)
        })
        .collect()
}

fn item(
    masked: &MaskedLine<'_>,
    line_index: usize,
    kind: TodoKind,
    header_span: Range<usize>,
    end: usize,
) -> TodoItem {
    let body_span = masked.trim(header_span.end..end);
    TodoItem {
        kind,
        line_index,
        header: masked.line[header_span.clone()].to_owned(),
        paint_spans: masked.paint(body_span.clone()),
        body: masked.line[body_span.clone()].to_owned(),
        excerpt: clip(&masked.plain_text(body_span.clone()), MAX_EXCERPT_CHARS),
        header_span,
        body_span,
    }
}

/// Markers in a valid recipe's payload lines. The payload is opaque text
/// with its own comments; a code fence inside it is still a code sample.
fn recipe_items(
    lines: &[&str],
    payload: Range<usize>,
    text: &str,
) -> Vec<TodoItem> {
    if !text.contains(WORD) {
        return Vec::new();
    }
    let nested = MarkdownIndex::parse(text).fenced_lines();
    let mut comment = Comment::default();
    let mut items = Vec::new();
    for (at, index) in payload.enumerate() {
        if nested.contains(&at) {
            continue;
        }
        // The raw line keeps its indentation, so spans need no mapping back.
        let masked = MaskedLine::new(lines[index], &mut comment, false);
        items.extend(line_items(&masked, index, TodoKind::SaseBlock, None));
    }
    items
}

/// Cut `text` to `max` characters, ending in `…` when anything was cut.
fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let kept: String = text.chars().take(max - 1).collect();
    format!("{}…", kept.trim_end())
}

#[cfg(test)]
mod tests;
