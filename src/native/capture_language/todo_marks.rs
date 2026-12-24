//! Unfinished TODOs on the bytes of the draft itself.
//!
//! [`crate::native::task_todos`] decides what counts, and it reads a note.
//! This module lends it one: a small in-memory task block per capture item,
//! shaped like the block the item would write. Every row keeps a map of the
//! slices that were copied from the draft, so the detector's spans go back to
//! the typed bytes without searching for them. Two rows with the same text
//! therefore never trade marks.
//!
//! A mark is display only. A row whose bytes cannot be proven stays plain.

use std::{collections::BTreeMap, ops::Range, path::Path};

use super::{
    completion::has_sealed_project_note_marker,
    editor_model::{EditorItemParse, EditorMode, SpanKind},
    model::{AuthoredSubBullet, ListKind},
    project_tasks::{classify_project_row, split_leading_checkbox, ProjectRow},
    req_bullets::ReqHost,
    sase_block::SaseBlockSet,
    template::{
        field_bytes, TemplateAnalysis, TemplateInstance, TemplateSourceSegment,
    },
};
use crate::native::{
    capture_drawers::drawer_body_title,
    note_stamp::{classify_note_text, NoteLead},
    note_tasks::NoteTaskSettings,
    task_block_layout::render_sase_fence_lines,
    task_status_hooks,
    task_todos::{
        display::{NoteTodos, TodoMark},
        WORD,
    },
};

/// One run of a row's resolved text, copied byte for byte from the draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CopiedSlice {
    /// Where the run starts in the row's text.
    pub(crate) at: usize,
    /// The run's bytes in the draft.
    pub(crate) start: usize,
    pub(crate) end: usize,
}

impl CopiedSlice {
    fn text_end(&self) -> usize {
        self.at + (self.end - self.start)
    }
}

/// Where the text of one authored line came from. The parser keeps this only
/// for a line that holds the marker word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CopiedLine {
    /// The child's physical line start, or `None` for the item's own text.
    pub(crate) child: Option<usize>,
    pub(crate) slices: Vec<CopiedSlice>,
}

/// Whether `line` is worth a [`CopiedLine`].
pub(super) fn holds_marker_word(line: &str) -> bool {
    line.contains(WORD)
}

/// `slices` after `count` bytes left the front of the row's text.
pub(super) fn without_front(
    slices: &[CopiedSlice],
    count: usize,
) -> Vec<CopiedSlice> {
    slices
        .iter()
        .filter(|slice| slice.text_end() > count)
        .map(|slice| CopiedSlice {
            at: slice.at.saturating_sub(count),
            start: slice.start + count.saturating_sub(slice.at),
            end: slice.end,
        })
        .collect()
}

/// Every TODO typed in `items`, on the bytes of `input`, in order.
pub(crate) fn draft_marks(
    input: &str,
    items: &[EditorItemParse],
) -> Vec<TodoMark> {
    if !input.contains(WORD) {
        return Vec::new();
    }
    let settings = settings();
    in_order(
        items
            .iter()
            .flat_map(|item| item_marks(input, item, &settings))
            .collect(),
    )
}

/// The marks of a template draft. `definition` is the parse of `masked`, and
/// `rows` pairs each expanded row with its own parse.
///
/// Literal template text is marked when every row agrees on it, and a row's
/// field when the marker sits wholly inside it. A header put together from
/// both has no one place in the draft, so it stays plain.
pub(crate) fn template_marks<'a>(
    input: &str,
    masked: &str,
    analysis: &TemplateAnalysis,
    definition: &[EditorItemParse],
    rows: impl Iterator<Item = (&'a TemplateInstance, &'a [EditorItemParse])>,
) -> Vec<TodoMark> {
    if !input.contains(WORD) {
        return Vec::new();
    }
    let mut row_count = 0;
    let mut literal: BTreeMap<[usize; 2], (usize, TodoMark)> = BTreeMap::new();
    let mut fields: BTreeMap<[usize; 2], TodoMark> = BTreeMap::new();
    for (instance, items) in rows {
        row_count += 1;
        let marks = draft_marks(&instance.text, items);
        if marks.is_empty() {
            continue;
        }
        let bytes = InstanceBytes::new(input, analysis, instance);
        for mark in marks {
            let Some((field, mark)) = bytes.mark(input, &mark) else {
                continue;
            };
            let header = mark.header_range;
            if field.is_some() {
                fields
                    .entry(header)
                    .and_modify(|kept| keep_shared_body(kept, &mark))
                    .or_insert(mark);
            } else {
                literal
                    .entry(header)
                    .and_modify(|(seen, kept)| {
                        *seen += 1;
                        keep_shared_body(kept, &mark);
                    })
                    .or_insert((1, mark));
            }
        }
    }
    let mut marks: Vec<TodoMark> = if row_count == 0 {
        // Nothing expanded yet, so the masked definition speaks for itself.
        draft_marks(masked, definition)
            .iter()
            .filter_map(|mark| without_placeholders(input, analysis, mark))
            .collect()
    } else {
        literal
            .into_values()
            .filter(|(seen, _)| *seen == row_count)
            .map(|(_, mark)| mark)
            .collect()
    };
    marks.extend(fields.into_values());
    in_order(marks)
}

/// The Tasks defaults with Bob's task filter. A draft says nothing about the
/// vault, so its marks never open one.
fn settings() -> NoteTaskSettings {
    task_status_hooks::parse_tasks_settings(Path::new(""), None)
}

/// Sort `marks` and drop any that would overlap an earlier one.
fn in_order(mut marks: Vec<TodoMark>) -> Vec<TodoMark> {
    marks.sort_by_key(|mark| mark.header_range);
    let mut end = 0;
    marks.retain(|mark| {
        let keep = mark.header_range[0] >= end;
        if keep {
            end = mark
                .body_ranges
                .last()
                .map_or(mark.header_range[1], |body| body[1]);
        }
        keep
    });
    marks
}

// ------------------------------------------------------------------ items

/// The task text an item writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Host {
    /// The item's text is a new task's title, and its bullets are the rows
    /// under it.
    NewTask,
    /// Everything typed lands under a task that already exists.
    ExistingTask,
    /// A new project: its own task, then one task per first-level row.
    Project,
}

/// `None` for text that is no task's: a section or standalone note, a move,
/// a log, or an action.
fn host(input: &str, item: &EditorItemParse) -> Option<Host> {
    if item
        .list
        .as_ref()
        .is_some_and(|list| list.kind == ListKind::Notes)
    {
        return None;
    }
    // A Pomodoro note, even where a global route leaves the mode a task.
    if item.spans.iter().any(|span| {
        span.kind == SpanKind::Directive
            && input.get(span.start..span.end) == Some("%n")
    }) {
        return None;
    }
    match item.mode {
        // The recipe edit has no requirement host, but its target is a task.
        EditorMode::TaskSaseBlock => return Some(Host::ExistingTask),
        // A close takes Work Log lines, not notes.
        EditorMode::PomodoroLink if item.pomodoro_close.is_some() => {
            return None
        }
        // A marker is still being typed. The rest of the item keeps the
        // shape its finished markers give it.
        EditorMode::Incomplete => {
            return Some(if has_sealed_project_note_marker(item) {
                Host::Project
            } else if item.has_plus_target() {
                Host::ExistingTask
            } else {
                Host::NewTask
            });
        }
        _ => {}
    }
    let section = item.section.as_deref();
    match ReqHost::from_mode(item.mode, &item.body, section) {
        ReqHost::NewTask => Some(Host::NewTask),
        ReqHost::ExistingTask
        | ReqHost::SameLineReq
        | ReqHost::SingleNote
        | ReqHost::Drawer => Some(Host::ExistingTask),
        ReqHost::ProjectNote => Some(Host::Project),
        ReqHost::Ineligible => None,
    }
}

fn item_marks(
    input: &str,
    item: &EditorItemParse,
    settings: &NoteTaskSettings,
) -> Vec<TodoMark> {
    let recipe = item.sase_block.set().filter(|set| {
        set.closed && set.opener_valid && set.machine_error.is_none()
    });
    if item.copied_lines.is_empty()
        && !recipe.is_some_and(|set| set.payload.contains(WORD))
    {
        return Vec::new();
    }
    let Some(host) = host(input, item) else {
        return Vec::new();
    };
    let mut block = Block::new(input);
    let body = item.body.as_str();
    match host {
        Host::NewTask => {
            block.task(' ', body, copied(item, None));
            block.recipe(recipe);
            for bullet in &item.sub_bullets {
                block.bullet(item, bullet, bullet.depth.indent_units());
            }
        }
        Host::ExistingTask => {
            block.task(' ', "existing task", &[]);
            block.recipe(recipe);
            let mut above = 0;
            // On a link, the section is the Pomodoro's name.
            if let Some(name) = item.section.as_deref().filter(|name| {
                !name.is_empty() && item.mode != EditorMode::PomodoroLink
            }) {
                block.drawer(1, name);
                above = 1;
            }
            // Notes at this depth are filed on their own, so each gets a
            // stamp. The ones below belong to the row above them.
            let mut filed_at = above + 1;
            if !body.trim().is_empty() {
                above += 1;
                block.filed_note(above, body, copied(item, None));
            }
            for bullet in &item.sub_bullets {
                let depth = above + bullet.depth.indent_units();
                let names_drawer = bullet.drawer.is_some()
                    || drawer_body_title(bullet.body.trim()).is_some();
                if depth == 1 {
                    filed_at = 1 + usize::from(names_drawer);
                }
                if depth == filed_at && !names_drawer && !bullet.slot {
                    let slices = bullet_slices(item, bullet);
                    block.filed_note(depth, &bullet.body, slices);
                } else {
                    block.bullet(item, bullet, depth);
                }
            }
        }
        Host::Project => {
            block.task(' ', body, copied(item, None));
            block.project_rows(item);
        }
    }
    block.marks(settings)
}

/// Where the item's own text, or the child on the line at `child`, came
/// from.
fn copied(item: &EditorItemParse, child: Option<usize>) -> &[CopiedSlice] {
    let lines = &item.copied_lines;
    lines
        .binary_search_by_key(&child, |line| line.child)
        .map_or(&[], |at| &lines[at].slices)
}

/// The start of a stamped note. The minute never matters here.
const FILED_LEAD: &str = "- *2000-01-01 00:00* — ";

/// The task block an item would write, with the draft bytes behind it.
struct Block<'a> {
    input: &'a str,
    lines: Vec<(String, Vec<CopiedSlice>)>,
}

impl<'a> Block<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input,
            lines: Vec::new(),
        }
    }

    /// Add one line: `depth` tabs, `lead`, then `body`. Its slices count only
    /// when each of them still reads the same in the draft; a slice past the
    /// end of `body` belongs to a marker that left the text later.
    fn row(
        &mut self,
        depth: usize,
        lead: &str,
        body: &str,
        slices: &[CopiedSlice],
    ) {
        let mut line = "\t".repeat(depth);
        line.push_str(lead);
        let base = line.len();
        line.push_str(body);
        let kept: Vec<_> = slices
            .iter()
            .filter(|slice| slice.at < body.len())
            .collect();
        let proven = kept.iter().all(|slice| {
            body.get(slice.at..slice.text_end())
                .is_some_and(|text| self.typed(slice) == Some(text))
        });
        let slices = if proven {
            kept.into_iter()
                .map(|slice| CopiedSlice {
                    at: base + slice.at,
                    ..*slice
                })
                .collect()
        } else {
            Vec::new()
        };
        self.lines.push((line, slices));
    }

    fn typed(&self, slice: &CopiedSlice) -> Option<&'a str> {
        self.input.get(slice.start..slice.end)
    }

    fn task(&mut self, status: char, title: &str, slices: &[CopiedSlice]) {
        // A task needs text before its bullets can belong to it.
        let title = if title.trim().is_empty() {
            "untitled"
        } else {
            title
        };
        self.row(0, &format!("- [{status}] #task "), title, slices);
    }

    fn drawer(&mut self, depth: usize, name: &str) {
        self.row(depth, "- ", &format!("**{name}**"), &[]);
    }

    fn bullet(
        &mut self,
        item: &EditorItemParse,
        bullet: &AuthoredSubBullet,
        depth: usize,
    ) {
        if let Some(drawer) = &bullet.drawer {
            self.drawer(depth, &drawer.text);
        } else if bullet.slot {
            // The clipboard rows are not in the draft yet.
            self.row(depth, "- ", "clipboard", &[]);
        } else {
            self.row(depth, "- ", &bullet.body, bullet_slices(item, bullet));
        }
    }

    /// A note Bob files on an existing task. It leads with a stamp, which
    /// changes how the text after it reads: a `>` no longer quotes the line,
    /// and a typed date gives way to the stamp.
    fn filed_note(&mut self, depth: usize, text: &str, slices: &[CopiedSlice]) {
        let written = match classify_note_text(text) {
            Some(NoteLead::Canonical { .. }) => None,
            Some(NoteLead::DateColon { body, .. }) => {
                text.strip_suffix(body.as_str()).map(str::len)
            }
            None => split_leading_checkbox(text).0.is_none().then_some(0),
        };
        match written {
            Some(front) => {
                let slices = without_front(slices, front);
                self.row(depth, FILED_LEAD, &text[front..], &slices);
            }
            None => self.row(depth, "- ", text, slices),
        }
    }

    /// The task rows of a new project. Sections hold standalone notes, and a
    /// moved task is not typed here.
    fn project_rows(&mut self, item: &EditorItemParse) {
        let bullets = &item.sub_bullets;
        let mut in_task = false;
        for (index, bullet) in bullets.iter().enumerate() {
            if bullet.depth.is_nested() {
                if in_task {
                    self.bullet(item, bullet, bullet.depth.indent_units() - 1);
                }
                continue;
            }
            let has_notes = bullet.clip.is_some()
                || bullets
                    .get(index + 1)
                    .is_some_and(|next| next.depth.is_nested());
            // A row without text of its own writes no task.
            in_task = bullet.drawer.is_none()
                && !bullet.body.trim().is_empty()
                && classify_project_row(bullet, has_notes) == ProjectRow::Task;
            if in_task {
                let (status, title) =
                    split_leading_checkbox(bullet.body.trim());
                let front = bullet.body.trim_end().len() - title.len();
                let slices = without_front(bullet_slices(item, bullet), front);
                self.task(status.unwrap_or(' '), title, &slices);
            }
        }
    }

    /// The task's one recipe. It sits right under the title, so no bullet
    /// can swallow its fence.
    fn recipe(&mut self, set: Option<&SaseBlockSet>) {
        let Some(set) = set else {
            return;
        };
        let typed: Vec<_> = set
            .payload_lines
            .iter()
            .map(|line| {
                let text = self.input.get(line.start..line.end)?;
                Some((text, line.start))
            })
            .collect::<Option<_>>()
            .unwrap_or_default();
        let payload = typed.iter().map(|(text, _)| *text).collect::<Vec<_>>();
        let fence = render_sase_fence_lines("\t", None, &payload.join("\n"));
        let last = fence.len().saturating_sub(1);
        for (index, line) in fence.into_iter().enumerate() {
            let slices = (index > 0 && index < last)
                .then(|| typed.get(index - 1))
                .flatten()
                .filter(|(text, _)| line.ends_with(text))
                .map(|(text, start)| CopiedSlice {
                    at: line.len() - text.len(),
                    start: *start,
                    end: start + text.len(),
                });
            self.lines.push((line, slices.into_iter().collect()));
        }
    }

    /// Read the block once and carry each mark back to the draft.
    fn marks(&self, settings: &NoteTaskSettings) -> Vec<TodoMark> {
        let mut text = String::new();
        for (line, _) in &self.lines {
            text.push_str(line);
            text.push('\n');
        }
        let todos = NoteTodos::read(&text, None, settings);
        self.lines
            .iter()
            .enumerate()
            .filter(|(_, (_, slices))| !slices.is_empty())
            .flat_map(|(index, (line, slices))| {
                todos.marks(index, line).into_iter().filter_map(|mark| {
                    carry(&mark, |range| {
                        typed_ranges(self.input, slices, range)
                    })
                })
            })
            .collect()
    }
}

fn bullet_slices<'a>(
    item: &'a EditorItemParse,
    bullet: &AuthoredSubBullet,
) -> &'a [CopiedSlice] {
    bullet
        .source
        .as_ref()
        .map_or(&[], |source| copied(item, Some(source.start)))
}

// ----------------------------------------------------------------- ranges

/// `mark` with its ranges moved by `place`. The header must stay in one
/// piece. A body range that has no place is left out.
fn carry(
    mark: &TodoMark,
    place: impl Fn([usize; 2]) -> Option<Vec<[usize; 2]>>,
) -> Option<TodoMark> {
    let [header_range] = place(mark.header_range)?[..] else {
        return None;
    };
    Some(TodoMark {
        header_range,
        body_ranges: mark
            .body_ranges
            .iter()
            .filter_map(|range| place(*range))
            .flatten()
            .collect(),
        faded: mark.faded,
    })
}

/// The draft ranges behind `range` of a row's text, in order. The parser puts
/// one space between two tokens. Tokens that only whitespace parts in the
/// draft too are one range; a marker that left the text splits them.
fn typed_ranges(
    input: &str,
    slices: &[CopiedSlice],
    [from, to]: [usize; 2],
) -> Option<Vec<[usize; 2]>> {
    let mut found: Vec<[usize; 2]> = Vec::new();
    let mut reached = from;
    for slice in slices {
        let (start, end) = (from.max(slice.at), to.min(slice.text_end()));
        if start >= end {
            continue;
        }
        // Only the joining space may go without a slice of its own.
        if start > reached + usize::from(!found.is_empty()) {
            return None;
        }
        reached = end;
        let moved =
            [slice.start + start - slice.at, slice.start + end - slice.at];
        match found.last_mut() {
            Some(last) if only_space(input, last[1]..moved[0]) => {
                last[1] = moved[1];
            }
            _ => found.push(moved),
        }
    }
    (reached == to).then_some(found)
}

fn only_space(input: &str, range: Range<usize>) -> bool {
    input.get(range).is_some_and(|gap| {
        !gap.is_empty() && gap.chars().all(|c| c != '\n' && c.is_whitespace())
    })
}

/// `range` without the whitespace around it, or `None` when that is all.
fn trimmed(input: &str, [start, end]: [usize; 2]) -> Option<[usize; 2]> {
    let text = input.get(start..end)?;
    let from = end - text.trim_start().len();
    let to = start + text.trim_end().len();
    (from < to).then_some([from, to])
}

// -------------------------------------------------------------- templates

/// A verbatim run of an expanded row and the typed bytes it came from.
struct InstanceRun {
    expanded: Range<usize>,
    typed: Range<usize>,
    /// The row field it was copied from, or `None` for template text.
    field: Option<usize>,
}

struct InstanceBytes(Vec<InstanceRun>);

impl InstanceBytes {
    fn new(
        input: &str,
        analysis: &TemplateAnalysis,
        instance: &TemplateInstance,
    ) -> Self {
        let fields = analysis
            .rows
            .iter()
            .find(|row| row.row == instance.row)
            .map_or(&[][..], |row| &row.fields);
        let mut runs = Vec::new();
        for segment in &instance.source_map {
            let Some(id) = segment.field else {
                literal_runs(&mut runs, analysis, segment);
                continue;
            };
            // A quoted field's bytes are inside its quotes, past its
            // escapes. One that does not decode to its value stays unmapped.
            let decoded = fields
                .iter()
                .find(|field| field.field == id)
                .and_then(|field| field_bytes(input, field))
                .unwrap_or_default();
            let base = segment.expanded.start;
            runs.extend(decoded.into_iter().map(|(value, typed)| {
                InstanceRun {
                    expanded: base + value.start..base + value.end,
                    typed,
                    field: Some(id),
                }
            }));
        }
        Self(runs)
    }

    /// The typed ranges behind `range`, each with the field it lies in.
    fn typed_ranges(
        &self,
        [from, to]: [usize; 2],
    ) -> Option<Vec<(Option<usize>, [usize; 2])>> {
        let mut found: Vec<(Option<usize>, [usize; 2])> = Vec::new();
        let mut reached = from;
        for run in &self.0 {
            let start = from.max(run.expanded.start);
            let end = to.min(run.expanded.end);
            if start >= end {
                continue;
            }
            if start != reached {
                return None;
            }
            reached = end;
            // An escape is one character that was typed as two.
            let moved = if run.expanded.len() == run.typed.len() {
                let shift = run.typed.start;
                [
                    shift + start - run.expanded.start,
                    shift + end - run.expanded.start,
                ]
            } else {
                [run.typed.start, run.typed.end]
            };
            match found.last_mut() {
                Some((field, last))
                    if *field == run.field && last[1] == moved[0] =>
                {
                    last[1] = moved[1];
                }
                _ => found.push((run.field, moved)),
            }
        }
        (reached == to).then_some(found)
    }

    /// `mark` on the typed bytes, with the field its header lies in. Only
    /// the body text beside the header, in the same template text or the
    /// same field, is kept.
    fn mark(
        &self,
        input: &str,
        mark: &TodoMark,
    ) -> Option<(Option<usize>, TodoMark)> {
        let [(field, _)] = self.typed_ranges(mark.header_range)?[..] else {
            return None;
        };
        let mark = carry(mark, |range| {
            Some(
                self.typed_ranges(range)?
                    .into_iter()
                    .filter(|(of, _)| *of == field)
                    .filter_map(|(_, range)| trimmed(input, range))
                    .collect(),
            )
        })?;
        Some((field, mark))
    }
}

/// Template text, split at its `{{` and `}}`. A segment can hold several, and
/// each is one character that was typed as two.
fn literal_runs(
    runs: &mut Vec<InstanceRun>,
    analysis: &TemplateAnalysis,
    segment: &TemplateSourceSegment,
) {
    let Range { start, end } = segment.source;
    let mut at = segment.expanded.start;
    let mut push = |typed: Range<usize>, len: usize| {
        if len > 0 {
            runs.push(InstanceRun {
                expanded: at..at + len,
                typed,
                field: None,
            });
            at += len;
        }
    };
    let mut reached = start;
    for escape in &analysis.escapes {
        if escape.start < reached || escape.end > end {
            continue;
        }
        push(reached..escape.start, escape.start - reached);
        push(escape.clone(), 1);
        reached = escape.end;
    }
    push(reached..end, end - reached);
}

/// `mark` of the masked definition without its placeholders. The masked copy
/// has the draft's length, so the ranges already fit.
fn without_placeholders(
    input: &str,
    analysis: &TemplateAnalysis,
    mark: &TodoMark,
) -> Option<TodoMark> {
    let [header_start, header_end] = mark.header_range;
    let mut kept = mark.clone();
    for placeholder in &analysis.placeholders {
        let Range { start, end } = placeholder.range;
        if start < header_end && header_start < end {
            return None;
        }
        kept.body_ranges = kept
            .body_ranges
            .into_iter()
            .flat_map(|[from, to]| [[from, to.min(start)], [from.max(end), to]])
            .filter(|[from, to]| from < to)
            .filter_map(|range| trimmed(input, range))
            .collect();
    }
    Some(kept)
}

/// Keep only the body text that both marks warm.
fn keep_shared_body(kept: &mut TodoMark, other: &TodoMark) {
    let shared = kept
        .body_ranges
        .iter()
        .flat_map(|[from, to]| {
            other.body_ranges.iter().filter_map(move |[start, end]| {
                let range = [*from.max(start), *to.min(end)];
                (range[0] < range[1]).then_some(range)
            })
        })
        .collect();
    kept.body_ranges = shared;
    kept.faded &= other.faded;
}
