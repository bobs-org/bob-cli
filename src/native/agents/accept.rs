//! `bob agents accept`: settle the bound task and mark the note accepted.
//!
//! One vault-lock transaction: complete the bound task through the
//! task-complete engine (the same engine as `bob capture '!note:…'`), then
//! write `state: accepted` on the agent note. Capture's vault lock is
//! never taken, so the agents lock this command already holds cannot
//! deadlock. A Gmail-bound task refuses with the existing mail-close
//! code; a recurring task refuses like capture; and a question whose answer
//! is not filed refuses, whether it is the bound task or a subtask that would
//! close with it. An already-done task skips the complete and only writes the
//! note.

use crate::native::{
    capture_pomodoro_close::CloseVault,
    gmail::close_guard::predicate::linked_mail_notes,
    note_tasks::{self, BlockIdLookup, TaskStatusType},
    plan_budget::off_clock::DiskCloseVault,
    questions::close::{
        same_note_origins, unfiled_closes, NoteChange, ANSWER_REQUIRED,
    },
    task_complete::{self, RootPolicy},
    vault_links::{LinkResolution, VaultLinkResolver},
};

use super::{
    actor::{check_expect_state, settle_error},
    bind::slash_path,
    model::AgentState,
    note::{apply_accept, parse_note, AgentNote, Clock},
    store::{
        atomic_write, fault_point, read_note, AgentsError, AgentsVault, Located,
    },
};

/// Debug-build crash point after the task files land and before the note
/// write. A retry sees the task already done and finishes the note.
pub(crate) const FAIL_AFTER_TASK_WRITE: &str =
    "BOB_AGENTS_TEST_FAIL_AFTER_TASK_WRITE";

/// What one accept reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AcceptReport {
    pub(crate) changed: bool,
    pub(crate) state_before: AgentState,
    pub(crate) note: AgentNote,
    pub(crate) located: Located,
    pub(crate) task_changed: bool,
}

/// Accept `stem` under the vault lock the caller already holds.
pub(crate) fn accept(
    vault: &AgentsVault,
    stem: &str,
    expect: Option<AgentState>,
    clock: &Clock,
) -> Result<AcceptReport, AgentsError> {
    let located = vault.locate(stem)?;
    let text = read_note(&located)?;
    let parsed = parse_note(&text).map_err(|damage| {
        AgentsError::refused(
            "agent_note_damaged",
            format!("{} is damaged: {}", located.relative, damage.reason),
        )
    })?;
    let state_before = parsed.note.facts.state;
    let already = state_before == AgentState::Accepted;
    check_expect_state(state_before, expect, already, &located.relative)?;
    if already {
        return Ok(AcceptReport {
            changed: false,
            state_before,
            note: parsed.note,
            located,
            task_changed: false,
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
    let task_changed = settle_bound_task(vault, &located, &parsed.note)?;
    fault_point(FAIL_AFTER_TASK_WRITE)?;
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
    })
}

/// Complete the bound task. Returns whether any task file changed.
fn settle_bound_task(
    vault: &AgentsVault,
    located: &Located,
    note: &AgentNote,
) -> Result<bool, AgentsError> {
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
    let lines: Vec<&str> = contents.lines().collect();
    let resolver = VaultLinkResolver::new(vault.root.clone());
    if !linked_mail_notes(
        &vault.root,
        relative,
        &lines,
        task_row.line_index,
        &resolver,
    )
    .is_empty()
    {
        return Err(AgentsError::refused(
            "mail_close_confirmation_required",
            format!(
                "`^{block_id}` in {residence} is bound to Gmail; dispatch \
                 never binds a mail task, so accept refuses it"
            ),
        ));
    }
    if task_row.status_type == TaskStatusType::Done {
        return Ok(false);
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
    let date = clock_date();
    let close_minute = crate::native::env::current_datetime();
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
    if !outcome.changed_files.is_empty() {
        let mut befores = Vec::with_capacity(outcome.changed_files.len());
        for path in outcome.changed_files.keys() {
            let before = close_vault
                .read_latest(path)
                .map_err(|error| AgentsError::io("io_error", error))?
                .unwrap_or_default();
            befores.push(before);
        }
        let changes: Vec<NoteChange<'_>> = befores
            .iter()
            .zip(&outcome.changed_files)
            .map(|(before, (path, after))| NoteChange {
                relative: path.strip_prefix(&vault.root).unwrap_or(path),
                before,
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
        if let Some(report) = unfiled_closes(
            &vault.root,
            &changes,
            close_minute,
            same_note_origins,
        )? {
            return Err(AgentsError::refused(
                ANSWER_REQUIRED,
                report.message(),
            ));
        }
    }
    let mut changed = false;
    for (path, text) in &outcome.changed_files {
        atomic_write(path, text).map_err(|error| {
            AgentsError::io(
                "io_error",
                format!("write {}: {error}", path.display()),
            )
        })?;
        changed = true;
    }
    Ok(changed)
}

fn clock_date() -> String {
    crate::native::env::current_datetime()
        .format("%Y-%m-%d")
        .to_string()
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
