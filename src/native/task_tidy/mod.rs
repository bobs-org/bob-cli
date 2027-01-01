//! `bob task tidy`: repair open task blocks into the canonical child order
//! (`docs/task-requirements.md` §3.4, "Tidying task blocks").
//!
//! [`tidy_note`] is the pure per-note pass. It walks a note's tasks top to
//! bottom and asks `task_block_layout::plan_tidy` for each **open** task:
//! whole child subtrees move into their zones, a req-owning task's loose
//! notes are filed into `NOTES` (the project `## Notes` section on a `^prj`
//! owner), and a valid owned SASE fence is rewritten into canonical bare
//! form. A repair rewrites that task's block, and on a `^prj` owner may
//! also write the note's `## Notes` section; every task above it keeps its
//! line. The pass rescans after each repair and resumes just below the
//! repaired task line, which keeps nested subtasks (moved with their parent)
//! in reach. Done and cancelled tasks are never touched: history is never
//! rewritten.
//!
//! The same pass repairs an open task line's birth and close minute
//! companions (`created_at` / `closed_at`, `docs/task-instants.md`) with
//! [`repair_open_instants`] before planning its block: a companion out of
//! canonical order or misplaced moves to its slot, and an invalid one is
//! dropped. On an open recurring line it also strips leaked per-occurrence
//! fields (`fresh` / `keeps` / `unblocked` / `created_at`) that the spawn
//! rules drop. It then repairs the invalid req birth minutes of that open
//! owner's requirements ([`repair_req_birth`], `docs/task-instants.md`
//! §Requirement repair) the same way. Those are the only lines a minute
//! or leaked-field repair rewrites.
//!
//! The command shell (scope, the dry-run report, and the one-commit apply)
//! lives in [`command`].

use std::collections::BTreeMap;

use super::{
    capture::line_spans,
    markdown::MarkdownIndex,
    note_tasks::{self, NoteTask, NoteTaskSettings},
    projects::edits::remove_all_inline_fields,
    req_instants::{repair_req_birth, ReqBirthFix},
    task_block_layout::{
        block_last_line, find_task, line_offset, plan_tidy, TidyPolicy,
        NOTES_SECTION_TITLE, NOTES_TITLE,
    },
    task_complete::is_recurring_task_line,
    task_fields::{present_fields, RECURRING_STALE_FIELDS},
    task_instants::{repair_open_instants, without_companions, InstantFix},
    task_reqs,
};

mod command;

#[cfg(test)]
mod tests;

pub(crate) use command::{build_cli, run, SettleDuration};

/// One repaired task block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskRepair {
    /// 0-based line of the task line after the repair. Tasks above a repair
    /// never move, so this is also its line in the tidied note.
    pub(crate) line_index: usize,
    /// The task's clean description.
    pub(crate) text: String,
    pub(crate) block_id: Option<String>,
    /// Whole child subtrees that changed place.
    pub(crate) moves: usize,
    /// Loose notes filed into `NOTES`.
    pub(crate) notes_filed: usize,
    /// `NOTES` was created to hold them.
    pub(crate) notes_created: bool,
    /// The task line's companion repair, when its minutes needed one.
    pub(crate) instants: Option<LineRepair>,
    /// Per-occurrence fields stripped from an open recurring line.
    pub(crate) stale_fields: Vec<String>,
    /// The owner's req lines whose birth minute needed a repair, in
    /// document order.
    pub(crate) req_minutes: Vec<ReqLineRepair>,
    /// The task block before the repair, without line endings.
    pub(crate) before: Vec<String>,
    /// The task block after the repair, without line endings.
    pub(crate) after: Vec<String>,
}

impl TaskRepair {
    /// Companions the repair moved or dropped on the task line.
    pub(crate) fn instant_fixes(&self) -> &[InstantFix] {
        self.instants
            .as_ref()
            .map_or(&[], |repair| repair.fixes.as_slice())
    }

    /// Minute fields this repair placed or dropped: the task line's
    /// companions plus its reqs' birth minutes.
    pub(crate) fn minutes_repaired(&self) -> usize {
        self.instant_fixes().len() + self.req_minutes.len()
    }
}

/// One req line whose birth minute ([`repair_req_birth`]) was placed again
/// or dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReqLineRepair {
    /// 0-based line of the req before the pass. A minute repair never moves
    /// a line, but the block repair that follows may.
    pub(crate) line_index: usize,
    /// The req's semantic text after the repair.
    pub(crate) text: String,
    /// The req line before, without its line ending.
    pub(crate) before: String,
    /// The req line after, without its line ending.
    pub(crate) after: String,
    pub(crate) fix: ReqBirthFix,
}

impl ReqLineRepair {
    fn line_repair(&self) -> LineRepair {
        LineRepair {
            before: self.before.clone(),
            after: self.after.clone(),
            fixes: Vec::new(),
        }
    }
}

/// One task line rewritten in place by a companion repair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LineRepair {
    /// The task line before, without its line ending.
    pub(crate) before: String,
    /// The task line after, without its line ending.
    pub(crate) after: String,
    pub(crate) fixes: Vec<InstantFix>,
}

/// One note's tidy outcome. `updated` is `None` when nothing changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoteTidy {
    /// Open tasks the pass looked at.
    pub(crate) open_tasks: usize,
    pub(crate) updated: Option<String>,
    pub(crate) repairs: Vec<TaskRepair>,
}

impl NoteTidy {
    pub(crate) fn drawers_created(&self) -> usize {
        self.repairs
            .iter()
            .filter(|repair| repair.notes_created)
            .count()
    }

    /// Every task and req line the pass rewrote in place, for
    /// [`content_preserved`].
    pub(crate) fn line_repairs(&self) -> Vec<LineRepair> {
        self.repairs
            .iter()
            .flat_map(|repair| {
                repair.instants.iter().cloned().chain(
                    repair.req_minutes.iter().map(ReqLineRepair::line_repair),
                )
            })
            .collect()
    }
}

/// Plan every open task block in one note. Returns the note after all
/// repairs, or `None` when every open block is already canonical, so a
/// second pass over a tidied note reports nothing.
pub(crate) fn tidy_note(
    contents: &str,
    settings: &NoteTaskSettings,
) -> NoteTidy {
    let open_tasks = note_tasks::scan(contents, settings)
        .tasks()
        .iter()
        .filter(|task| task.status_type.is_open())
        .count();
    let policy = TidyPolicy { settings };
    let mut current = contents.to_string();
    let mut repairs = Vec::new();
    // Tasks above `cursor` are settled: either canonical or already
    // repaired, and no later repair can move them.
    let mut cursor = 0;
    'rescan: loop {
        let scan = note_tasks::scan(&current, settings);
        for task in scan.tasks() {
            if task.line_index < cursor || !task.status_type.is_open() {
                continue;
            }
            // Repair the task line's companions first; the block plan
            // then runs on the repaired note.
            let instants = repair_task_line(&current, task, settings);
            let (base, base_task) = match &instants {
                Some((text, repaired, _, _)) => (text.as_str(), repaired),
                None => (current.as_str(), task),
            };
            // Then the open owner's req birth minutes, still before the
            // block plan, which may move the req lines.
            let reqs = repair_req_lines(base, base_task, settings);
            let (base, base_task) = match &reqs {
                Some((text, repaired, _)) => (text.as_str(), repaired),
                None => (base, base_task),
            };
            let plan = plan_tidy(base, base_task, &policy);
            if plan.is_none() && instants.is_none() && reqs.is_none() {
                continue;
            }
            let (updated, moves, notes_filed, notes_created) = match plan {
                Some(plan) => (
                    plan.updated,
                    plan.moves,
                    plan.notes_filed,
                    plan.notes_created,
                ),
                None => (base.to_string(), 0, 0, false),
            };
            let after = find_task(&updated, task.line_index, settings)
                .map(|repaired| block_excerpt(&updated, &repaired))
                .unwrap_or_default();
            repairs.push(TaskRepair {
                line_index: task.line_index,
                text: task.description.clone(),
                block_id: task.block_id.clone(),
                moves,
                notes_filed,
                notes_created,
                instants: instants
                    .as_ref()
                    .map(|(_, _, repair, _)| repair.clone()),
                stale_fields: instants
                    .as_ref()
                    .map(|(_, _, _, keys)| keys.clone())
                    .unwrap_or_default(),
                req_minutes: reqs
                    .map(|(_, _, repairs)| repairs)
                    .unwrap_or_default(),
                before: block_excerpt(&current, task),
                after,
            });
            current = updated;
            cursor = task.line_index + 1;
            continue 'rescan;
        }
        break;
    }
    NoteTidy {
        open_tasks,
        updated: (current != contents).then_some(current),
        repairs,
    }
}

/// Repair `task`'s own line: minute companions via
/// [`repair_open_instants`], then leaked per-occurrence fields on an
/// open recurring row. `None` when the line needs nothing or the rescan
/// cannot find the task again.
fn repair_task_line(
    contents: &str,
    task: &NoteTask,
    settings: &NoteTaskSettings,
) -> Option<(String, NoteTask, LineRepair, Vec<String>)> {
    let lines = line_spans(contents);
    let line = lines.get(task.line_index)?.text;
    let (after_stale, stale_fields) = strip_recurring_stale_fields(line);
    let instants = repair_open_instants(&after_stale);
    if instants.is_none() && stale_fields.is_empty() {
        return None;
    }
    let after = instants
        .as_ref()
        .map(|repair| repair.line.clone())
        .unwrap_or(after_stale);
    let start = line_offset(&lines, task.line_index);
    let mut updated = String::with_capacity(contents.len() + 32);
    updated.push_str(&contents[..start]);
    updated.push_str(&after);
    updated.push_str(&contents[start + line.len()..]);
    let repaired = find_task(&updated, task.line_index, settings)?;
    Some((
        updated,
        repaired,
        LineRepair {
            before: line.to_string(),
            after,
            fixes: instants.map(|repair| repair.fixes).unwrap_or_default(),
        },
        stale_fields,
    ))
}

/// Strip spawn-leaked per-occurrence fields from an open recurring line.
/// Non-recurring lines come back unchanged.
fn strip_recurring_stale_fields(line: &str) -> (String, Vec<String>) {
    if !is_recurring_task_line(line) {
        return (line.to_string(), Vec::new());
    }
    let keys = present_fields(line, RECURRING_STALE_FIELDS);
    if keys.is_empty() {
        return (line.to_string(), Vec::new());
    }
    let mut current = line.to_string();
    for key in &keys {
        current = remove_all_inline_fields(&current, key);
    }
    (current, keys.into_iter().map(str::to_string).collect())
}

/// Repair the req birth minutes under the open owner `task` with
/// [`repair_req_birth`]: the repaired note, the task rescanned there, and
/// each req line repair in document order. `None` when no req line needs
/// one or the rescan cannot find the task again. Every req of the owner is
/// repaired, whatever its own mark; nested tasks own their own reqs.
fn repair_req_lines(
    contents: &str,
    task: &NoteTask,
    settings: &NoteTaskSettings,
) -> Option<(String, NoteTask, Vec<ReqLineRepair>)> {
    let lines = line_spans(contents);
    let mut updated = contents.to_string();
    let mut repairs = Vec::new();
    // Bottom-up, so each in-place rewrite leaves the offsets above it valid.
    for node in task_reqs::req_forest(contents, task, settings).iter().rev() {
        let Some(line) = lines.get(node.line_index).map(|line| line.text)
        else {
            continue;
        };
        let Some(repair) = repair_req_birth(line) else {
            continue;
        };
        let start = line_offset(&lines, node.line_index);
        updated.replace_range(start..start + line.len(), &repair.line);
        let text =
            task_reqs::req_head_rest(&repair.line, &settings.global_filter)
                .map_or_else(
                    || node.semantic_text().to_string(),
                    task_reqs::req_semantic_text_of_rest,
                );
        repairs.push(ReqLineRepair {
            line_index: node.line_index,
            text,
            before: line.to_string(),
            after: repair.line,
            fix: repair.fix,
        });
    }
    if repairs.is_empty() {
        return None;
    }
    repairs.reverse();
    let repaired = find_task(&updated, task.line_index, settings)?;
    Some((updated, repaired, repairs))
}

/// The task block's lines without endings, trailing blank lines dropped.
fn block_excerpt(contents: &str, task: &NoteTask) -> Vec<String> {
    let lines = line_spans(contents);
    let last = block_last_line(&lines, task);
    let mut excerpt: Vec<String> = lines[task.line_index..=last]
        .iter()
        .map(|line| line.text.trim_end_matches('\r').to_string())
        .collect();
    while excerpt.len() > 1
        && excerpt.last().is_some_and(|line| line.trim().is_empty())
    {
        excerpt.pop();
    }
    excerpt
}

/// The created task-child notes header line, trimmed: `- **Notes**`.
fn notes_header() -> String {
    format!("- **{NOTES_TITLE}**")
}

/// The created `^prj` `## Notes` heading, trimmed.
fn notes_section_header() -> String {
    format!("## {NOTES_SECTION_TITLE}")
}

fn is_created_notes_header(line: &str) -> bool {
    line == notes_header() || line == notes_section_header()
}

/// Tokens that a task-line repair must leave unchanged: companions and,
/// on an open recurring line, leaked per-occurrence fields may go.
fn tidy_line_tokens(line: &str) -> Vec<String> {
    let stripped = if is_recurring_task_line(line) {
        strip_recurring_stale_fields(line).0
    } else {
        line.to_string()
    };
    without_companions(&stripped)
}

/// Check that a tidy only moved, re-indented, and filed lines, and
/// rewrote task lines' companions, leaked recurring fields, and req
/// lines' birth minutes: every nonblank line of `before` survives
/// exactly once (indentation aside) except each `line_repairs` line,
/// which becomes its repaired twin; and the only new lines are those
/// twins and the `drawers_created` notes headers (`- **Notes**` or, on
/// a `^prj` owner, `## Notes`). A repaired twin may differ from its
/// line only in `created_at` / `closed_at` fields, leaked recurring
/// `fresh` / `keeps` / `unblocked` / `created_at` fields, and the
/// spacing around them. Direct `sase` opener and closer lines may
/// canonicalize (bare lowercase backticks) or an empty well-formed
/// fence may disappear. Blank separator lines are ignored.
pub(crate) fn content_preserved(
    before: &str,
    after: &str,
    drawers_created: usize,
    line_repairs: &[LineRepair],
) -> Result<(), String> {
    let mut balance: BTreeMap<&str, isize> = BTreeMap::new();
    for line in before
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        *balance.entry(line).or_default() += 1;
    }
    for line in after.lines().map(str::trim).filter(|line| !line.is_empty()) {
        *balance.entry(line).or_default() -= 1;
    }
    for repair in line_repairs {
        if tidy_line_tokens(&repair.before) != tidy_line_tokens(&repair.after) {
            return Err(format!(
                "it would change more than the minute or leaked recurring fields of {:?}",
                repair.before.trim()
            ));
        }
        *balance.entry(repair.before.trim()).or_default() -= 1;
        *balance.entry(repair.after.trim()).or_default() += 1;
    }
    for marker in sase_fence_markers(before) {
        *balance.entry(marker).or_default() -= 1;
    }
    for marker in sase_fence_markers(after) {
        *balance.entry(marker).or_default() += 1;
    }
    let mut headers_added = 0isize;
    for (line, count) in balance {
        if is_created_notes_header(line) {
            headers_added += -count;
            continue;
        }
        if count > 0 {
            return Err(format!("it would drop the line {line:?}"));
        }
        if count < 0 {
            return Err(format!("it would add the line {line:?}"));
        }
    }
    if headers_added != drawers_created as isize {
        return Err(format!(
            "it would add {headers_added} notes headers, not {drawers_created}"
        ));
    }
    if drawers_created > 0
        && !after
            .lines()
            .any(|line| is_created_notes_header(line.trim()))
    {
        return Err("it reports a NOTES drawer it never wrote".to_string());
    }
    Ok(())
}

fn sase_fence_markers(contents: &str) -> Vec<&str> {
    let index = MarkdownIndex::parse(contents);
    let lines: Vec<&str> = contents.split_inclusive('\n').collect();
    let mut markers = Vec::new();
    for fence in &index.fences {
        if !crate::native::sase_opener::is_sase_info(&fence.info) {
            continue;
        }
        let Some(close) = fence.close_line else {
            continue;
        };
        let trim = |index: usize| {
            lines.get(index).map_or("", |line| {
                line.strip_suffix('\n')
                    .unwrap_or(line)
                    .strip_suffix('\r')
                    .unwrap_or(line)
                    .trim()
            })
        };
        let open = trim(fence.open_line);
        let close = trim(close);
        if !open.is_empty() {
            markers.push(open);
        }
        if !close.is_empty() {
            markers.push(close);
        }
    }
    markers
}

/// Whether `text` is a settled tidy result: no open block plans a repair.
pub(crate) fn settled(
    text: &str,
    settings: &NoteTaskSettings,
) -> Result<(), String> {
    match tidy_note(text, settings).repairs.first() {
        None => Ok(()),
        Some(repair) => Err(format!(
            "a second pass would still repair line {}",
            repair.line_index + 1
        )),
    }
}
