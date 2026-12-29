//! `bob agents drop --log`: file a run that is over in its task's Agent Log.
//!
//! One vault-lock transaction with two writes, the agent note first:
//!
//! 1. `logged_at` and `logged_state` on the agent note. They ask the run's
//!    owner to stop whatever is left of it.
//! 2. The task's note, once: the log entry, the task line without this run's
//!    link, and the task without its SASE block if that is the one that ran.
//!
//! A crash between the two leaves the link on the line, so the same command
//! still applies there. It finishes the second write with the first stamp.
//! With both done, repeating it changes nothing.
//!
//! The task's status, dates, tags, and every other line stay.

use std::path::PathBuf;

use chrono::{DateTime, NaiveDateTime};

use crate::native::{
    agent_log::{
        insert_entry, logged_runs, AgentLogEntry, LogEvidence, LogRecipe,
        RunResult,
    },
    note_tasks::{
        self, sase_blocks::SaseBlock, BlockIdLookup, NoteTaskSettings,
    },
    task_block_layout::clear_sase_block,
    task_log_stamp::parse_task_log_stamp,
};

use super::{
    actor::{check_expect_state, settle_error},
    bind::{logical_lines, remove_spans, replace_line, request_error},
    links::agent_link_spans,
    model::{AgentFacts, AgentMode, AgentOrigin, AgentOutcome, AgentState},
    note::{
        apply_log, minute_of, parse_note, AgentNote, Clock, Evidence,
        SavedRecipe,
    },
    ownership::MachineRouting,
    requests::{self, slash_path},
    store::{
        atomic_write, fault_point, read_note, AgentsError, AgentsVault, Located,
    },
};

/// Debug-build crash point between the agent note and the task's note.
pub(crate) const FAIL_AFTER_NOTE_WRITE: &str =
    "BOB_AGENTS_TEST_FAIL_AFTER_NOTE_WRITE";

/// What to file, and how.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LogInput<'a> {
    pub(crate) stem: &'a str,
    pub(crate) expect: Option<AgentState>,
    /// Leave the task's SASE block even if it is the one that ran.
    pub(crate) keep_recipe: bool,
}

/// What became of the entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryChange {
    Added,
    /// The log had this run already.
    Present,
    /// The run was logged before, and somebody deleted its entry since. It
    /// stays deleted.
    Deleted,
}

impl EntryChange {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Present => "present",
            Self::Deleted => "deleted",
        }
    }
}

/// Which recipe the entry shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecipeLogged {
    /// The block that the claim saved.
    Saved,
    /// A copy of the task's block, which is the best Bob knows.
    Copied,
    /// None, and the entry says so: the task's block is another one.
    NotSaved,
    /// The run had none.
    None,
}

impl RecipeLogged {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Saved => "saved",
            Self::Copied => "copied",
            Self::NotSaved => "not_saved",
            Self::None => "none",
        }
    }
}

/// What the task has now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskRecipe {
    /// This command removed its block.
    Removed,
    Kept,
    None,
}

impl TaskRecipe {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Removed => "removed",
            Self::Kept => "kept",
            Self::None => "none",
        }
    }
}

/// What one `drop --log` reports.
#[derive(Debug)]
pub(crate) struct LogReport {
    pub(crate) changed: bool,
    pub(crate) state_before: AgentState,
    pub(crate) note: AgentNote,
    pub(crate) located: Located,
    /// `path#^block-id` of the task.
    pub(crate) task: String,
    /// One-based task line.
    pub(crate) line: usize,
    pub(crate) stamp: String,
    pub(crate) result: RunResult,
    pub(crate) entry: EntryChange,
    pub(crate) recipe_logged: RecipeLogged,
    pub(crate) task_recipe: TaskRecipe,
    /// Whether something of the run may still be working.
    pub(crate) may_be_running: bool,
    /// The machine that settles the run, when one is configured.
    pub(crate) owner: Option<String>,
}

/// Log the run of `input.stem` under the vault lock the caller already holds.
pub(crate) fn log_run(
    vault: &AgentsVault,
    routing: &MachineRouting,
    input: LogInput<'_>,
    clock: &Clock,
) -> Result<LogReport, AgentsError> {
    if !vault.run_log {
        return Err(AgentsError::refused(
            "run_log_off",
            "the Agent Log is switched off; set `run_log: true` in the \
             `agents:` block of the Bob config to log runs"
                .to_owned(),
        ));
    }
    let located = vault.locate(input.stem)?;
    let text = read_note(&located)?;
    let parsed = parse_note(&text)
        .map_err(|damage| settle_error("drop", &located, damage.into()))?;
    let facts = &parsed.note.facts;
    let was_logged = facts.logged_at.is_some();
    check_expect_state(
        facts.state,
        input.expect,
        was_logged,
        &located.relative,
    )?;
    if !was_logged {
        refuse_run(&located, facts)?;
    }
    let target = Target::find(vault, &located, facts)?;
    let logged = apply_log(&text, clock)
        .map_err(|error| settle_error("drop", &located, error))?;
    // A task can live in the agent note itself. Then one write does it all.
    let is_own_note = target.path == located.absolute;
    let before = if is_own_note {
        logged.text.clone()
    } else {
        target.contents.clone()
    };
    let run = Run {
        located: &located,
        note: &logged.note,
        stamp: stamp_of(&logged.note.facts, clock),
        was_logged,
        keep_recipe: input.keep_recipe,
    };
    let filed = file_run(vault, &target, &before, &run)?;

    if is_own_note {
        if filed.contents != text {
            write(&located.absolute, &filed.contents)?;
        }
    } else {
        if logged.changed {
            write(&located.absolute, &logged.text)?;
        }
        fault_point(FAIL_AFTER_NOTE_WRITE)?;
        if filed.contents != before {
            write_task(&target, &filed.contents)?;
        }
    }
    fault_point(super::accept::FAIL_AFTER_TASK_WRITE)?;

    let facts = &logged.note.facts;
    Ok(LogReport {
        changed: logged.changed || filed.contents != before,
        state_before: logged.state_before,
        task: format!("{}#^{}", target.residence, target.block_id),
        line: filed.line,
        stamp: run.stamp,
        result: run_result(facts),
        entry: filed.entry,
        recipe_logged: filed.recipe_logged,
        task_recipe: filed.task_recipe,
        may_be_running: may_be_running(facts),
        owner: routing.note_owner(facts.dispatch_host.as_deref()),
        note: logged.note,
        located,
    })
}

/// Refuse a run that is not over, that a person settles in another way, or
/// that left nothing to record.
fn refuse_run(
    located: &Located,
    facts: &AgentFacts,
) -> Result<(), AgentsError> {
    let path = &located.relative;
    let refuse = |code, message| Err(AgentsError::refused(code, message));
    if facts.origin.as_deref() != Some(AgentOrigin::Dispatch.as_str()) {
        return refuse(
            "run_manual",
            format!(
                "{path} was bound by hand, so no machine could stop it; only \
                 runs that started from the task are logged"
            ),
        );
    }
    match facts.state {
        AgentState::Claimed | AgentState::Running => {
            return refuse(
                "state_conflict",
                format!(
                    "{path} is `{}`; a run can be logged once it is over",
                    facts.state.as_str()
                ),
            );
        }
        AgentState::Accepted => {
            return refuse(
                "state_conflict",
                format!("{path} is `accepted`, so it is already settled"),
            );
        }
        _ => {}
    }
    if let Some(id) = &facts.change_request {
        return refuse(
            "redo_pending",
            format!(
                "{path} has change request `{id}`, which starts the next run; \
                 wait for that run instead"
            ),
        );
    }
    if !has_started(facts) {
        return refuse(
            "run_not_started",
            format!(
                "{path} never started, so there is nothing to log; drop it \
                 without --log"
            ),
        );
    }
    Ok(())
}

/// Whether the run got to work. `needs_you` alone does not say so: a launch
/// approval has that state too.
fn has_started(facts: &AgentFacts) -> bool {
    facts.launched_at.is_some()
        || facts.outcome.is_some()
        || facts.host_outcome.is_some()
        || facts.host_commits.is_some()
        || facts.host_artifacts.is_some()
        || matches!(
            facts.state,
            AgentState::Review
                | AgentState::ReviewThin
                | AgentState::Failed
                | AgentState::Declined
        )
}

/// The run's task as its file has it.
struct Target {
    path: PathBuf,
    residence: String,
    block_id: String,
    contents: String,
    settings: NoteTaskSettings,
}

impl Target {
    fn find(
        vault: &AgentsVault,
        located: &Located,
        facts: &AgentFacts,
    ) -> Result<Self, AgentsError> {
        let link = facts.task.as_deref().ok_or_else(|| {
            AgentsError::refused(
                "task_not_found",
                format!("{} names no task", located.relative),
            )
        })?;
        let settings = note_tasks::read_settings(&vault.root);
        let found = requests::resolve_task(vault.notes(), &settings, link)
            .map_err(request_error)?;
        let residence = slash_path(&found.relative);
        let block_id = found.task.block_id.clone().ok_or_else(|| {
            AgentsError::refused(
                "task_not_found",
                format!("{} task {link} has no block ID", located.relative),
            )
        })?;
        vault.check_nothing_queued(&residence, &block_id)?;
        // Changes queued for other tasks must not end up in the file.
        let in_file = vault.in_its_file(&found, &settings)?;
        let lane = in_file.lane();
        if lane.is_closed() {
            return Err(AgentsError::refused(
                "task_closed",
                format!(
                    "`^{block_id}` in {residence} is {}; only the run of a \
                     live task is logged",
                    lane.as_str()
                ),
            ));
        }
        Ok(Self {
            path: vault.root.join(&found.relative),
            residence,
            block_id,
            contents: in_file.contents,
            settings,
        })
    }
}

/// The run about to be filed. `note` already has its log stamps.
struct Run<'a> {
    located: &'a Located,
    note: &'a AgentNote,
    stamp: String,
    was_logged: bool,
    keep_recipe: bool,
}

/// The task's note with the run in its log.
struct Filed {
    contents: String,
    /// One-based task line.
    line: usize,
    entry: EntryChange,
    recipe_logged: RecipeLogged,
    task_recipe: TaskRecipe,
}

/// Plan the one write of the task's note. Reads only.
fn file_run(
    vault: &AgentsVault,
    target: &Target,
    before: &str,
    run: &Run<'_>,
) -> Result<Filed, AgentsError> {
    let stem = run.located.stem.as_str();
    let scan = note_tasks::scan(before, &target.settings);
    let BlockIdLookup::Found(task) = scan.by_block_id(&target.block_id) else {
        return Err(AgentsError::refused(
            "task_not_found",
            format!("no task `^{}` in {}", target.block_id, target.residence),
        ));
    };
    let at = task.line_index;
    let has_entry = |contents: &str| {
        logged_runs(contents, at, &vault.folder)
            .iter()
            .any(|logged| logged.stem() == stem)
    };
    let line = logical_lines(before).get(at).copied().unwrap_or_default();
    let links: Vec<_> = agent_link_spans(line, &vault.folder)
        .into_iter()
        .filter(|link| link.stem() == stem)
        .collect();
    let block = scan.sase_block(at);
    let recipe = Recipe::of(run.note, block);
    let mut filed = Filed {
        contents: before.to_owned(),
        line: at + 1,
        entry: EntryChange::Present,
        recipe_logged: recipe.logged,
        task_recipe: match block {
            SaseBlock::Absent => TaskRecipe::None,
            SaseBlock::Present { .. } | SaseBlock::Invalid { .. } => {
                TaskRecipe::Kept
            }
        },
    };
    let is_filed = has_entry(before);
    let Some(link) = links.first() else {
        if is_filed {
            return Ok(filed);
        }
        if run.was_logged {
            filed.entry = EntryChange::Deleted;
            return Ok(filed);
        }
        return Err(AgentsError::refused(
            "agent_not_linked",
            format!(
                "`^{}` in {} has no link to {stem}, so that run is not its \
                 current one",
                target.block_id, target.residence
            ),
        ));
    };
    // With the entry there already, the block may be the next run's.
    if !is_filed {
        if recipe.is_on_task && !run.keep_recipe {
            filed.contents =
                clear_sase_block(&filed.contents, task, &target.settings)
                    .map_err(|refusal| {
                        AgentsError::refused(refusal.code, refusal.message)
                    })?
                    .updated;
            filed.task_recipe = TaskRecipe::Removed;
        }
        let entry = log_entry(run, link.display_name(), recipe.entry);
        filed.contents =
            insert_entry(&filed.contents, at, &entry, &vault.folder);
        filed.entry = EntryChange::Added;
    }
    let spans: Vec<_> =
        links.iter().map(|link| (link.start, link.end)).collect();
    filed.contents =
        replace_line(&filed.contents, at, &remove_spans(line, &spans));
    if !has_entry(&filed.contents) {
        // Without its entry, a run must not lose its place on the line.
        return Err(AgentsError::io(
            "io_error",
            format!(
                "log invariant failed: {} would not show the entry of {stem}",
                target.residence
            ),
        ));
    }
    Ok(filed)
}

/// The recipe an entry gets, and whether the task still has it.
struct Recipe {
    entry: LogRecipe,
    logged: RecipeLogged,
    /// The task's block is known to be the one that ran.
    is_on_task: bool,
}

impl Recipe {
    fn of(note: &AgentNote, block: &SaseBlock) -> Self {
        if note.had_no_recipe() {
            return Self {
                entry: LogRecipe::None,
                logged: RecipeLogged::None,
                is_on_task: false,
            };
        }
        let own = SavedRecipe::of(block);
        let entry = |recipe: SavedRecipe| LogRecipe::Block {
            machine: recipe.machine,
            text: recipe.text,
        };
        if let Some(saved) = note.saved_recipe() {
            return Self {
                is_on_task: own.as_ref() == Some(saved),
                entry: entry(saved.clone()),
                logged: RecipeLogged::Saved,
            };
        }
        let facts = &note.facts;
        // An older Bob can lose the saved block and keep its revision.
        let is_another = facts.task_block_changed == Some(true)
            || facts.recipe.as_ref().is_some_and(|recipe| {
                own.as_ref().map(SavedRecipe::revision).as_ref() != Some(recipe)
            });
        let (entry, logged) = match (own, block) {
            (Some(own), _) if !is_another => (entry(own), RecipeLogged::Copied),
            (None, SaseBlock::Absent) if !is_another => {
                (LogRecipe::None, RecipeLogged::None)
            }
            _ => (LogRecipe::NotSaved, RecipeLogged::NotSaved),
        };
        // The task's block could be the next draft, so it stays.
        Self {
            entry,
            logged,
            is_on_task: false,
        }
    }
}

fn log_entry(run: &Run<'_>, name: &str, recipe: LogRecipe) -> AgentLogEntry {
    let facts = &run.note.facts;
    let relative = run.located.relative.as_str();
    let evidence = match &run.note.evidence {
        Evidence::Items(items) => items
            .iter()
            .map(|item| LogEvidence {
                text: item.text.clone(),
                url: item.link.as_ref().and_then(|link| link.url.clone()),
            })
            .collect(),
        Evidence::Unreported | Evidence::Waived(_) => Vec::new(),
    };
    AgentLogEntry {
        stamp: run.stamp.clone(),
        result: run_result(facts),
        note: relative.strip_suffix(".md").unwrap_or(relative).to_owned(),
        name: name.to_owned(),
        summary: facts.summary.clone().or_else(|| facts.reason.clone()),
        check: facts.verify.clone(),
        evidence,
        mode: facts.mode.as_deref().and_then(AgentMode::parse),
        minutes: run_minutes(facts),
        progress: facts.progress.clone(),
        missed: facts.task_changes_missed.unwrap_or(0),
        recipe,
    }
}

/// The state the run had when it was logged. Its owner may have settled it
/// since.
fn logged_state(facts: &AgentFacts) -> AgentState {
    facts
        .logged_state
        .as_deref()
        .and_then(AgentState::parse)
        .unwrap_or(facts.state)
}

fn run_result(facts: &AgentFacts) -> RunResult {
    let outcome = facts.outcome.as_deref().and_then(AgentOutcome::parse);
    let returned = outcome.map(|outcome| match outcome {
        AgentOutcome::Done => RunResult::Done,
        AgentOutcome::Partial => RunResult::Partial,
        AgentOutcome::Declined => RunResult::Declined,
    });
    match logged_state(facts) {
        AgentState::Failed => RunResult::Failed,
        AgentState::Declined => RunResult::Declined,
        AgentState::Review | AgentState::ReviewThin | AgentState::Accepted => {
            returned.unwrap_or(RunResult::Done)
        }
        AgentState::Unknown | AgentState::Dropped => {
            returned.unwrap_or(match facts.host_outcome.as_deref() {
                Some("failed") => RunResult::Failed,
                _ => RunResult::Stopped,
            })
        }
        AgentState::Claimed
        | AgentState::Queued
        | AgentState::Held
        | AgentState::Running
        | AgentState::NeedsYou => RunResult::Stopped,
    }
}

/// A run that came back has nothing left to stop. Any other may, until its
/// owner says otherwise.
fn may_be_running(facts: &AgentFacts) -> bool {
    facts.log_settled_at.is_none()
        && !matches!(
            logged_state(facts),
            AgentState::Review | AgentState::ReviewThin | AgentState::Declined
        )
}

/// Whole minutes from launch to end, at least one. `None` unless both
/// instants are known.
fn run_minutes(facts: &AgentFacts) -> Option<u32> {
    let launched = facts.launched_at.as_deref()?;
    let ended = facts.ended_at.as_deref()?;
    let instant = |text: &str| DateTime::parse_from_rfc3339(text).ok();
    let local = |text: &str| text.parse::<NaiveDateTime>().ok();
    let took = match (instant(launched), instant(ended)) {
        (Some(launched), Some(ended)) => ended - launched,
        _ => local(ended)? - local(launched)?,
    };
    let seconds = took.num_seconds();
    (seconds >= 0)
        .then(|| u32::try_from((seconds + 30) / 60).ok())?
        .map(|minutes| minutes.max(1))
}

/// The minute the run was logged first, which a repeat uses again.
fn stamp_of(facts: &AgentFacts, clock: &Clock) -> String {
    facts
        .logged_at
        .as_deref()
        .and_then(minute_of)
        .filter(|minute| parse_task_log_stamp(minute).is_some())
        .unwrap_or_else(|| clock.minute.clone())
}

/// Write the task's note, unless somebody changed it since it was read.
fn write_task(target: &Target, contents: &str) -> Result<(), AgentsError> {
    let live = std::fs::read_to_string(&target.path).map_err(|error| {
        AgentsError::io(
            "io_error",
            format!("read {}: {error}", target.path.display()),
        )
    })?;
    if live != target.contents {
        return Err(AgentsError::io(
            "stale_note",
            format!(
                "{} changed while the run was being logged; run the same \
                 command again to finish",
                target.residence
            ),
        ));
    }
    write(&target.path, contents)
}

fn write(path: &std::path::Path, contents: &str) -> Result<(), AgentsError> {
    atomic_write(path, contents).map_err(|error| {
        AgentsError::io(
            "io_error",
            format!("write {}: {error}", path.display()),
        )
    })
}
