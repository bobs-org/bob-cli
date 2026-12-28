//! `bob agents accept`: settle the bound task and mark the note accepted.
//!
//! One vault-lock transaction: complete the bound task through the
//! task-complete engine (the same engine as `bob capture '!note:…'`),
//! finish tasks waiting on those closes, then write `state: accepted`
//! on the agent note. Capture's vault lock is
//! never taken, so the agents lock this command already holds cannot
//! deadlock. An already-done task skips the complete and only writes the
//! note. So does an open Gmail Task: it stays open, because Bryan usually
//! still has to reply, and closing it would stop the watch on its thread.
//!
//! A recurring task refuses like capture. A question whose answer is not
//! filed refuses, whether it is the bound task or a subtask that would close
//! with it. A subtask that is a Gmail Task refuses with the mail-close code,
//! because accept cannot show the Mail Close Card.

mod waiting;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use crate::native::{
    capture_pomodoro_close::CloseVault,
    gmail::close_guard::predicate::linked_mail_notes,
    note_tasks::{self, BlockIdLookup, TaskStatusType},
    plan_budget::off_clock::DiskCloseVault,
    questions::close::{
        same_note_origins, unfiled_closes, NoteChange, ANSWER_REQUIRED,
    },
    task_complete::{self, close_after, ClosedTask, RootPolicy},
    vault_links::{LinkResolution, VaultLinkResolver},
};

use super::{
    actor::{check_expect_state, refuse_logged, settle_error},
    bind::slash_path,
    model::AgentState,
    note::{apply_accept, parse_note, AgentNote, Clock},
    store::{
        atomic_write, fault_point, read_note, AgentsError, AgentsVault, Located,
    },
};

/// Debug-build crash point after the bound task lands, before the waiting
/// tasks and agent note. A retry sees the task already done.
pub(crate) const FAIL_AFTER_TASK_WRITE: &str =
    "BOB_AGENTS_TEST_FAIL_AFTER_TASK_WRITE";

/// What one accept reports.
#[derive(Debug)]
pub(crate) struct AcceptReport {
    pub(crate) changed: bool,
    pub(crate) state_before: AgentState,
    pub(crate) note: AgentNote,
    pub(crate) located: Located,
    pub(crate) task_changed: bool,
    /// Why this accept left an open bound task open: [`GMAIL_TASK`], or
    /// `None` when it did not.
    pub(crate) task_left_open: Option<&'static str>,
    pub(crate) close_after: Option<close_after::Plan>,
}

/// The `task_left_open` word for an open Gmail Task.
pub(crate) const GMAIL_TASK: &str = "gmail";

/// What settling did with the bound task.
#[derive(Debug)]
enum BoundTask {
    Closed(waiting::Waiting),
    AlreadyDone,
    /// An open Gmail Task. No task file changed.
    EmailLeftOpen,
}

/// Accept `stem` under the vault lock the caller already holds.
pub(crate) fn accept(
    vault: &AgentsVault,
    stem: &str,
    expect: Option<AgentState>,
    clock: &Clock,
) -> Result<AcceptReport, AgentsError> {
    let located = vault.locate(stem)?;
    let mut text = read_note(&located)?;
    let parsed = parse_note(&text).map_err(|damage| {
        AgentsError::refused(
            "agent_note_damaged",
            format!("{} is damaged: {}", located.relative, damage.reason),
        )
    })?;
    let state_before = parsed.note.facts.state;
    let already = state_before == AgentState::Accepted;
    if !already {
        refuse_logged("accept", &located, &parsed.note.facts)?;
    }
    check_expect_state(state_before, expect, already, &located.relative)?;
    if already {
        return Ok(AcceptReport {
            changed: false,
            state_before,
            note: parsed.note,
            located,
            task_changed: false,
            task_left_open: None,
            close_after: None,
        });
    }
    if !matches!(state_before, AgentState::Review | AgentState::ReviewThin) {
        return Err(AgentsError::refused(
            "state_conflict",
            format!(
                "{} is `{}`; accept is allowed from review or review_thin",
                located.relative,
                state_before.as_str()
            ),
        ));
    }
    let bound = settle_bound_task(vault, &located, &parsed.note)?;
    fault_point(FAIL_AFTER_TASK_WRITE)?;
    let (task_changed, task_left_open, close_after) = match bound {
        BoundTask::Closed(waiting::Waiting { plan, writes }) => {
            for (path, after) in writes {
                write_task_note(&path, &after)?;
                // A waiting task can live under this agent note's ## Notes.
                if path == located.absolute {
                    text = after;
                }
            }
            (true, None, (!plan.message.is_empty()).then_some(plan))
        }
        BoundTask::AlreadyDone => (false, None, None),
        BoundTask::EmailLeftOpen => (false, Some(GMAIL_TASK), None),
    };
    let outcome = apply_accept(&text, clock)
        .map_err(|error| settle_error("accept", &located, error))?;
    if outcome.changed {
        atomic_write(&located.absolute, &outcome.text).map_err(|error| {
            AgentsError::io(
                "io_error",
                format!("write {}: {error}", located.absolute.display()),
            )
        })?;
    }
    Ok(AcceptReport {
        changed: outcome.changed || task_changed,
        state_before,
        note: outcome.note,
        located,
        task_changed,
        task_left_open,
        close_after,
    })
}

/// Complete the bound task, unless it is Done already or an open Gmail Task.
fn settle_bound_task(
    vault: &AgentsVault,
    located: &Located,
    note: &AgentNote,
) -> Result<BoundTask, AgentsError> {
    let task = note.facts.task.as_deref().ok_or_else(|| {
        AgentsError::refused(
            "invalid_value",
            format!(
                "{} has no task link; accept settles the bound task",
                located.relative
            ),
        )
    })?;
    let (target, block_id) = parse_task_wikilink(task).ok_or_else(|| {
        AgentsError::refused(
            "invalid_value",
            format!(
                "{} task {task} is not a `[[note#^block-id]]` link",
                located.relative
            ),
        )
    })?;
    let close_vault = DiskCloseVault::new(vault.root.clone());
    let absolute = match close_vault.resolve_target(&located.absolute, &target)
    {
        LinkResolution::Found(path) => path,
        LinkResolution::Ambiguous => {
            return Err(AgentsError::refused(
                "invalid_value",
                format!("task note `{target}` is ambiguous in the vault"),
            ));
        }
        LinkResolution::Missing => {
            return Err(AgentsError::refused(
                "invalid_value",
                format!("task note `{target}` was not found in the vault"),
            ));
        }
    };
    let contents = std::fs::read_to_string(&absolute).map_err(|error| {
        AgentsError::io(
            "io_error",
            format!("read {}: {error}", absolute.display()),
        )
    })?;
    let relative = absolute
        .strip_prefix(&vault.root)
        .unwrap_or(absolute.as_path());
    let residence = slash_path(relative);
    // A claim that comes after the task is closed would only be held.
    vault.check_nothing_queued(&residence, &block_id)?;
    let settings = note_tasks::read_settings(&vault.root);
    let scan = note_tasks::scan(&contents, &settings);
    let task_row = match scan.by_block_id(&block_id) {
        BlockIdLookup::Found(task) => task,
        BlockIdLookup::Missing => {
            return Err(AgentsError::refused(
                "invalid_value",
                format!("no task `^{block_id}` in {target}"),
            ));
        }
        BlockIdLookup::Duplicate(_) => {
            return Err(AgentsError::refused(
                "invalid_value",
                format!("task `^{block_id}` is duplicated in {target}"),
            ));
        }
        BlockIdLookup::NotATask { .. } => {
            return Err(AgentsError::refused(
                "invalid_value",
                format!("`^{block_id}` in {target} is not a task"),
            ));
        }
    };
    let line = contents
        .lines()
        .nth(task_row.line_index)
        .unwrap_or_default();
    if task_complete::is_recurring_task_line(line) {
        return Err(AgentsError::refused(
            "invalid_value",
            format!(
                "`^{block_id}` in {residence} repeats; close recurring \
                 tasks with `!` so Bob writes the next occurrence"
            ),
        ));
    }
    if task_row.status_type == TaskStatusType::Cancelled {
        return Err(AgentsError::refused(
            "invalid_value",
            format!(
                "`^{block_id}` in {residence} is Canceled; reopen it before \
                 accepting it"
            ),
        ));
    }
    if task_row.status_type == TaskStatusType::Done {
        return Ok(BoundTask::AlreadyDone);
    }
    let resolver = VaultLinkResolver::new(vault.root.clone());
    if links_mail(vault, relative, &contents, task_row.line_index, &resolver) {
        return Ok(BoundTask::EmailLeftOpen);
    }
    if !task_complete::is_completable_status(task_row.status_symbol) {
        return Err(AgentsError::refused(
            "invalid_value",
            format!(
                "`^{block_id}` in {residence} has status `[{}]`; only Ready, \
                 Blocked, Next, and In Progress tasks can be accepted",
                task_row.status_symbol
            ),
        ));
    }
    let close_minute = crate::native::env::current_datetime();
    let date = close_minute.date().to_string();
    let outcome = task_complete::complete_task_tree(
        &close_vault,
        &absolute,
        &block_id,
        &date,
        Some(close_minute),
        RootPolicy::Explicit,
    )
    .map_err(|error| AgentsError::io("io_error", error))?;
    if outcome.root.is_none() {
        return Err(AgentsError::io(
            "io_error",
            "accept invariant failed: the bound task did not close".to_owned(),
        ));
    }
    let mut befores = BTreeMap::new();
    for path in outcome.changed_files.keys() {
        let before = close_vault
            .read_latest(path)
            .map_err(|error| AgentsError::io("io_error", error))?
            .unwrap_or_default();
        befores.insert(path.clone(), before);
    }
    refuse_email_subtasks(
        vault,
        &block_id,
        &outcome.closed_subtasks,
        &befores,
        &resolver,
    )?;
    let waiting =
        waiting::stage(vault, &outcome, &settings, close_minute, &mut befores)?;
    // Check each note's final version, including any waiting tasks in a
    // note that also holds the bound task or one of its subtasks.
    let mut afters: BTreeMap<_, _> = outcome.changed_files.iter().collect();
    for (path, text) in &waiting.writes {
        afters.insert(path, text);
    }
    let changes: Vec<NoteChange<'_>> = afters
        .into_iter()
        .map(|(path, after)| NoteChange {
            relative: path.strip_prefix(&vault.root).unwrap_or(path),
            before: &befores[path],
            after,
        })
        .collect();
    if let Err(message) =
        crate::native::agent_tags::check_sase_block_preservation(
            changes.iter().map(|change| (change.before, change.after)),
            &settings,
        )
    {
        return Err(AgentsError::refused(
            crate::native::agent_tags::AGENT_REQUEST_REFUSED,
            message,
        ));
    }
    if let Some(report) =
        unfiled_closes(&vault.root, &changes, close_minute, same_note_origins)?
    {
        return Err(AgentsError::refused(ANSWER_REQUIRED, report.message()));
    }
    for (path, text) in &outcome.changed_files {
        write_task_note(path, text)?;
    }
    Ok(BoundTask::Closed(waiting))
}

fn write_task_note(path: &Path, text: &str) -> Result<(), AgentsError> {
    atomic_write(path, text).map_err(|error| {
        AgentsError::io(
            "io_error",
            format!("write {}: {error}", path.display()),
        )
    })
}

/// Whether the task at `line_index` of `contents` is a Gmail Task.
fn links_mail(
    vault: &AgentsVault,
    relative: &Path,
    contents: &str,
    line_index: usize,
    resolver: &VaultLinkResolver,
) -> bool {
    let lines: Vec<&str> = contents.lines().collect();
    !linked_mail_notes(&vault.root, relative, &lines, line_index, resolver)
        .is_empty()
}

/// Refuse when the close would also finish an email task embedded under the
/// bound task. `befores` holds each changed file as it is on disk; a close
/// never moves a line, so the line numbers of `closed` apply to it.
fn refuse_email_subtasks(
    vault: &AgentsVault,
    block_id: &str,
    closed: &[ClosedTask],
    befores: &BTreeMap<PathBuf, String>,
    resolver: &VaultLinkResolver,
) -> Result<(), AgentsError> {
    let emails: Vec<String> = closed
        .iter()
        .filter(|subtask| {
            befores.get(&subtask.absolute_path).is_some_and(|before| {
                links_mail(
                    vault,
                    Path::new(&subtask.relative_path),
                    before,
                    subtask.line - 1,
                    resolver,
                )
            })
        })
        .map(|subtask| {
            format!("`^{}` in {}", subtask.block_id, subtask.relative_path)
        })
        .collect();
    let (tasks, them) = match emails.len() {
        0 => return Ok(()),
        1 => ("an email task", "it"),
        _ => ("email tasks", "them"),
    };
    Err(AgentsError::refused(
        "mail_close_confirmation_required",
        format!(
            "accepting `^{block_id}` would also close {tasks} under it: {}; \
             close {them} first, then accept again",
            emails.join(", ")
        ),
    ))
}

/// `[[note#^block-id]]` → `(note, block-id)`.
fn parse_task_wikilink(task: &str) -> Option<(String, String)> {
    let inner = task.trim().strip_prefix("[[")?.strip_suffix("]]")?;
    let inner = inner.split_once('|').map_or(inner, |(target, _)| target);
    let (note, id) = inner.split_once("#^")?;
    let note = note.trim();
    let id = id.trim();
    if note.is_empty() || id.is_empty() {
        return None;
    }
    Some((note.to_owned(), id.to_owned()))
}
