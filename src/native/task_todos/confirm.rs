//! The question Bob asks before a write arms a task that still has TODOs.
//!
//! A command lists every task its write newly arms ([`newly_armed_tasks`]),
//! turns the list into one [`AgentTodoReport`], shows that report in a dry
//! run, and refuses the real write until the caller passes the report's
//! digest back ([`refusal`]). Nothing here knows which command asks: the
//! command supplies where each task came from and its own rerun line.
//! A command that knows where its few tasks land asks through
//! [`landed_report`] and [`Approval`].
//!
//! `docs/task-todos.md` is the contract.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use clap::Arg;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    card::{card_copy, ArmGesture, CardTask},
    is_armed, is_tagged, newly_arms, note_todos_in, TodoItem, TodoKind, WORD,
};
use crate::native::{
    agent_tags::AGENT_TAG,
    agents::{links, requests::snapshot_title},
    note_tasks::{self, NoteTask, NoteTaskScan, NoteTaskSettings},
    rerun_line::RerunLine,
    style::Styler,
};

/// The write needs a digest and none was given.
pub(crate) const CONFIRMATION_REQUIRED: &str =
    "agent_todo_confirmation_required";
/// A digest was given, but for different tasks or TODOs.
pub(crate) const CONFIRMATION_MISMATCH: &str =
    "agent_todo_confirmation_mismatch";

/// TODOs the human block lists per task. JSON always has them all.
const MAX_BLOCK_EXCERPTS: usize = 10;

/// What a task was before the write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TaskOrigin {
    /// It was already in the vault. `key` names it there, whatever note or
    /// block ID it ends up with. `tagged` without `armed` is a closed task
    /// that has the tag.
    Existing {
        key: String,
        armed: bool,
        tagged: bool,
    },
    /// The write creates it. `name` is what its author can point at: the
    /// block ID they chose, or the text it is split from. It is never an ID
    /// that Bob generated, which may differ on the next run.
    New { name: Option<String> },
}

/// One task that a write newly arms, TODOs or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArmedTask {
    pub(crate) gesture: ArmGesture,
    pub(crate) origin: TaskOrigin,
    /// Vault-relative path of the note the task ends up in.
    pub(crate) path: String,
    /// 0-based line in that note.
    pub(crate) line_index: usize,
    pub(crate) block_id: Option<String>,
    pub(crate) title: String,
    pub(crate) todos: Vec<TodoItem>,
}

/// Whether `contents` could hold an armed task at all. With
/// [`mentions_todo`], one text check that spares an ordinary write any more
/// work.
pub(crate) fn mentions_agent(contents: &str) -> bool {
    contents.match_indices('#').any(|(at, _)| {
        contents
            .as_bytes()
            .get(at..at + AGENT_TAG.len())
            .is_some_and(|tag| tag.eq_ignore_ascii_case(AGENT_TAG.as_bytes()))
    })
}

/// Whether `contents` could hold a TODO at all.
pub(crate) fn mentions_todo(contents: &str) -> bool {
    contents.contains(WORD)
}

/// The option that carries the digest back, on every command that asks.
pub(crate) fn digest_arg() -> Arg {
    Arg::new("agent-todos")
        .long("agent-todos")
        .short('A')
        .value_name("DIGEST")
        .help(
            "Confirm #agent on tasks that still have TODOs; DIGEST is the 12-hex value from a dry-run's agent_todo.digest",
        )
}

/// A vault-relative path as reports and digests spell it.
pub(crate) fn slashes(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// The task at `line_index` of a note as it was before the write. `path` is
/// relative to the vault, and `scan` is the scan of `contents`.
pub(crate) fn existing_task(
    path: &Path,
    contents: &str,
    scan: &NoteTaskScan,
    line_index: usize,
    settings: &NoteTaskSettings,
) -> Option<TaskOrigin> {
    let task = scan.task_at(line_index)?;
    let key = |task: &NoteTask, ordinal| {
        note_tasks::stable_task_key(
            path,
            task.block_id.as_deref(),
            &task.description,
            &settings.global_filter,
            ordinal,
        )
    };
    // Tasks without a block ID share a key when they share a title.
    let ordinal = if task.block_id.is_some() {
        1
    } else {
        let first = key(task, 1);
        let same = scan
            .tasks()
            .iter()
            .take_while(|other| other.line_index < task.line_index)
            .filter(|other| other.block_id.is_none() && key(other, 1) == first);
        same.count() + 1
    };
    let line = contents.lines().nth(line_index)?;
    Some(TaskOrigin::Existing {
        key: key(task, ordinal),
        armed: is_armed(line, task),
        tagged: is_tagged(line),
    })
}

/// The tasks of one final note that the write newly arms, in line order.
/// `scan` is the scan of `contents`.
/// `origin` says what each armed task was before, or `None` for one that
/// this write does not answer for; it is asked only about armed tasks.
pub(crate) fn newly_armed_tasks(
    path: &str,
    contents: &str,
    scan: &NoteTaskScan,
    settings: &NoteTaskSettings,
    mut origin: impl FnMut(&NoteTask) -> Option<(ArmGesture, TaskOrigin)>,
) -> Vec<ArmedTask> {
    let lines: Vec<&str> = contents.lines().collect();
    let agent_prefix = format!("{}/", links::configured_folder());
    let mut armed: Vec<ArmedTask> = scan
        .tasks()
        .iter()
        .filter(|task| is_armed(lines[task.line_index], task))
        .filter_map(|task| {
            let (gesture, origin) = origin(task)?;
            let before = match &origin {
                TaskOrigin::Existing { armed, .. } => Some(*armed),
                TaskOrigin::New { .. } => None,
            };
            newly_arms(before, true).then(|| ArmedTask {
                gesture,
                origin,
                path: path.to_owned(),
                line_index: task.line_index,
                block_id: task.block_id.clone(),
                title: snapshot_title(&task.description, &agent_prefix),
                todos: Vec::new(),
            })
        })
        .collect();
    if !armed.is_empty() {
        let mut found = note_todos_in(contents, scan, settings).into_iter();
        for task in &mut armed {
            task.todos = found
                .find(|found| found.line_index == task.line_index)
                .map(|found| found.items)
                .unwrap_or_default();
        }
    }
    armed
}

/// One task that a command makes or reopens, where the write leaves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Landed {
    /// Vault-relative path of the final note.
    pub(crate) path: PathBuf,
    /// 0-based line in that note.
    pub(crate) line_index: usize,
    pub(crate) gesture: ArmGesture,
    pub(crate) origin: TaskOrigin,
}

/// The report for the tasks a command made or reopened. `text` is the final
/// text of a note. Every other task in those notes is left alone, whatever
/// else the write does to it.
pub(crate) fn landed_report<'a>(
    landed: Vec<Landed>,
    text: impl Fn(&Path) -> Option<&'a str>,
    settings: &NoteTaskSettings,
) -> Option<AgentTodoReport> {
    let mut notes: BTreeMap<PathBuf, BTreeMap<usize, _>> = BTreeMap::new();
    for task in landed {
        notes
            .entry(task.path)
            .or_default()
            .insert(task.line_index, (task.gesture, task.origin));
    }
    let notes: Vec<_> = notes
        .into_iter()
        .filter_map(|(path, tasks)| Some((text(&path)?, path, tasks)))
        .filter(|(contents, ..)| mentions_agent(contents))
        .collect();
    if !notes.iter().any(|(contents, ..)| mentions_todo(contents)) {
        return None;
    }
    let mut armed = Vec::new();
    for (contents, path, mut tasks) in notes {
        armed.extend(newly_armed_tasks(
            &slashes(&path),
            contents,
            &note_tasks::scan(contents, settings),
            settings,
            |task| tasks.remove(&task.line_index),
        ));
    }
    report(armed)
}

/// The `agent_todo` object of a dry run and of a refusal. Absent when there
/// is nothing to ask.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AgentTodoReport {
    /// 12 hex characters that stand for exactly these tasks and TODOs.
    pub(crate) digest: String,
    /// TODOs in all newly armed tasks.
    pub(crate) total: usize,
    /// Every task the write newly arms, including the ones without TODOs.
    pub(crate) armed_count: usize,
    pub(crate) title: String,
    pub(crate) subtitle: String,
    pub(crate) consequence: String,
    /// The command that repeats the write with this digest.
    pub(crate) confirm: String,
    /// The newly armed tasks that have TODOs.
    pub(crate) tasks: Vec<AgentTodoTask>,
    /// The refusal's first line, from which a reader that shows one line
    /// still learns what is wrong.
    #[serde(skip)]
    summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AgentTodoTask {
    pub(crate) path: String,
    /// One-based line in the note as the write leaves it.
    pub(crate) line: usize,
    pub(crate) block_id: Option<String>,
    pub(crate) title: String,
    pub(crate) count: usize,
    pub(crate) excerpts: Vec<String>,
}

/// Build the report for every task a write newly arms, or `None` when none
/// of them has a TODO. The caller fills [`AgentTodoReport::confirm`].
pub(crate) fn report(mut armed: Vec<ArmedTask>) -> Option<AgentTodoReport> {
    armed.sort_by(|left, right| {
        (&left.path, left.line_index).cmp(&(&right.path, right.line_index))
    });
    let asked: Vec<&ArmedTask> =
        armed.iter().filter(|task| !task.todos.is_empty()).collect();
    let cards: Vec<CardTask<'_>> = asked
        .iter()
        .map(|task| CardTask {
            path: &task.path,
            title: &task.title,
            count: task.todos.len(),
        })
        .collect();
    // A batch that mixes gestures is described by what they have in common.
    let gesture = match armed.split_first() {
        Some((first, rest))
            if rest.iter().all(|task| task.gesture == first.gesture) =>
        {
            first.gesture
        }
        _ => ArmGesture::Arm,
    };
    let copy = card_copy(gesture, armed.len(), &cards)?;
    let total = cards.iter().map(|card| card.count).sum();
    Some(AgentTodoReport {
        digest: digest(&armed),
        total,
        armed_count: armed.len(),
        title: copy.title,
        subtitle: copy.subtitle,
        consequence: copy.consequence,
        confirm: String::new(),
        summary: summary(gesture, armed.len(), total),
        tasks: asked
            .iter()
            .map(|task| AgentTodoTask {
                path: task.path.clone(),
                line: task.line_index + 1,
                block_id: task.block_id.clone(),
                title: task.title.clone(),
                count: task.todos.len(),
                excerpts: task
                    .todos
                    .iter()
                    .map(TodoItem::excerpt_line)
                    .collect(),
            })
            .collect(),
    })
}

/// 12 hex characters of SHA-256 over what the approval covers, as canonical
/// JSON: every newly armed task in order, with or without TODOs. Lines,
/// minutes, generated block IDs, and rolled dates or priorities are left
/// out, so the same write a minute later has the same digest.
fn digest(armed: &[ArmedTask]) -> String {
    #[derive(Serialize)]
    struct Row<'a> {
        gesture: &'static str,
        path: &'a str,
        /// The existing task, or the name of a new one.
        task: Option<&'a str>,
        new: bool,
        title: &'a str,
        todos: Vec<(&'static str, &'a str, String)>,
    }
    // Rows keep their order, so equal rows are told apart by position.
    let rows: Vec<Row<'_>> = armed
        .iter()
        .map(|task| {
            let (name, new) = match &task.origin {
                TaskOrigin::Existing { key, .. } => (Some(key.as_str()), false),
                TaskOrigin::New { name } => (name.as_deref(), true),
            };
            Row {
                gesture: task.gesture.name(),
                path: &task.path,
                task: name,
                new,
                title: &task.title,
                todos: task
                    .todos
                    .iter()
                    .map(|item| {
                        (item.kind.name(), item.header.as_str(), bound(item))
                    })
                    .collect(),
            }
        })
        .collect();
    let canonical =
        serde_json::to_vec(&rows).expect("serialize armed task rows");
    hex::encode(Sha256::digest(canonical))[..12].to_owned()
}

/// The whole body of a marker, as the digest binds it. Fields on a task's
/// own line are metadata that Bob stamps and rolls, wherever they sit.
fn bound(item: &TodoItem) -> String {
    if item.kind == TodoKind::Title {
        note_tasks::clean_description(&item.body, "", None)
    } else {
        item.body.clone()
    }
}

/// `arms #agent on a task with 2 TODOs`.
fn summary(gesture: ArmGesture, armed: usize, total: usize) -> String {
    let what = match (gesture, armed) {
        (ArmGesture::Arm, 1) => "arms #agent on a task".to_owned(),
        (ArmGesture::Arm, _) => format!("arms #agent on {armed} tasks"),
        (ArmGesture::Reopen, 1) => "reopens an #agent task".to_owned(),
        (ArmGesture::Reopen, _) => format!("reopens {armed} #agent tasks"),
        (ArmGesture::Split, 1) => "splits into an #agent task".to_owned(),
        (ArmGesture::Split, _) => format!("splits into {armed} #agent tasks"),
        (ArmGesture::Carry, 1) => "carries into an #agent task".to_owned(),
        (ArmGesture::Carry, _) => format!("carries into {armed} #agent tasks"),
        (ArmGesture::Promote, 1) => "promotes to an #agent task".to_owned(),
        (ArmGesture::Promote, _) => {
            format!("promotes to {armed} #agent tasks")
        }
    };
    let todos = if total == 1 { "TODO" } else { "TODOs" };
    format!("{what} with {total} {todos}")
}

/// Why a write may not go ahead yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) code: &'static str,
    /// One line that leads with the warning and its count.
    pub(crate) message: String,
}

/// Check the digest a caller passed back. `actor` is what the caller runs,
/// such as `this capture`. `None` lets the write go ahead.
pub(crate) fn refusal(
    report: &AgentTodoReport,
    given: Option<&str>,
    actor: &str,
) -> Option<Refusal> {
    let summary = &report.summary;
    let them = if report.total == 1 { "it" } else { "them" };
    match given {
        Some(digest) if digest == report.digest => None,
        Some(_) => Some(Refusal {
            code: CONFIRMATION_MISMATCH,
            message: format!(
                "{actor} {summary}, and the --agent-todos digest is for \
                 something else; review {them} again"
            ),
        }),
        None => Some(Refusal {
            code: CONFIRMATION_REQUIRED,
            message: format!(
                "{actor} {summary}; finish {them}, or pass --agent-todos with \
                 the preview digest"
            ),
        }),
    }
}

/// What one run of a command brings to the question: the digest it was
/// given, and the line that runs it again.
#[derive(Debug, Clone)]
pub(crate) struct Approval {
    given: Option<String>,
    rerun: RerunLine,
}

impl Approval {
    pub(crate) fn new(given: Option<String>, rerun: RerunLine) -> Self {
        Self { given, rerun }
    }

    /// The report with its rerun line, as a dry run shows it.
    pub(crate) fn preview(
        &self,
        mut report: AgentTodoReport,
    ) -> AgentTodoReport {
        report.confirm = self.rerun.approving("--agent-todos", &report.digest);
        report
    }

    /// Refuse a real run that was not given this report's digest.
    pub(crate) fn refuse(
        &self,
        report: AgentTodoReport,
    ) -> Option<(AgentTodoReport, Refusal)> {
        let refusal = refusal(&report, self.given.as_deref(), "this command")?;
        Some((self.preview(report), refusal))
    }
}

/// Print the card for a human dry run or refusal.
pub(crate) fn print_block(report: &AgentTodoReport, nothing_written: bool) {
    for line in block_lines(report, nothing_written, &Styler::detect()) {
        println!("{line}");
    }
}

fn block_lines(
    report: &AgentTodoReport,
    nothing_written: bool,
    styler: &Styler,
) -> Vec<String> {
    let indented = |text: &str| format!("      {text}");
    let dim = |text: &str| indented(&styler.dim(text));
    let mut lines = vec![
        String::new(),
        format!("{}  {}", styler.orange("⚠"), styler.bold(&report.title)),
        dim(&report.subtitle),
    ];
    for task in &report.tasks {
        lines.push(String::new());
        // One armed task is already named by the subtitle.
        if report.armed_count > 1 {
            lines.push(indented(&task.title));
            lines.push(dim(&format!("{}:{}", task.path, task.line)));
        }
        for excerpt in task.excerpts.iter().take(MAX_BLOCK_EXCERPTS) {
            lines.push(indented(&styler.yellow(excerpt)));
        }
        let more = task.excerpts.len().saturating_sub(MAX_BLOCK_EXCERPTS);
        if more > 0 {
            lines.push(dim(&format!("+{more} more")));
        }
    }
    lines.push(String::new());
    lines.push(dim(&report.consequence));
    if nothing_written {
        lines.push(String::new());
        lines.push(dim("Nothing was written."));
    }
    lines.push(String::new());
    lines.push(dim(&format!("Confirm with: {}", report.confirm)));
    lines
}

#[cfg(test)]
mod tests;
