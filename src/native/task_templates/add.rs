//! `bob templates add`: capture what a template misses, once.
//!
//! The draft is the one that `show` prints, and capture plans and writes it in
//! this process. So all of it lands or none does, with every check and link
//! of a normal capture.

#[cfg(test)]
mod tests;

use std::{
    fs::File,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use chrono::NaiveDate;
use fs2::FileExt;

use super::{
    cli::Failure,
    draft::{self, DroppedLink},
    PlannedTask, Planner, TaskPlace, TemplatePlan,
};
use crate::native::{
    capture::{
        capture_draft, CaptureError, CaptureFailureKind, CapturedDraft,
        INBOX_FILE,
    },
    config::TaskTemplate,
    env as bob_env,
    task_todos::confirm,
};

const LOCK_FILE: &str = "add.lock";
/// How long a second press waits for the first one to finish writing.
const LOCK_WAIT: Duration = Duration::from_secs(10);
const LOCK_POLL: Duration = Duration::from_millis(10);

/// What adding a template did, or would do. `plan` is how things were before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Addition {
    pub(super) plan: TemplatePlan,
    pub(super) is_dry_run: bool,
    pub(super) dropped_links: Vec<DroppedLink>,
    /// What today's note says about the tasks that start an agent.
    pub(super) day_links: Vec<String>,
    /// What capture warned about.
    pub(super) warnings: Vec<String>,
}

/// Add what `template` misses. When a note changed after it was read, or
/// another writer added a task first, plan once more.
pub(super) fn add(
    bob_dir: &Path,
    today: NaiveDate,
    template: &TaskTemplate,
    into: Option<&str>,
    is_dry_run: bool,
) -> Result<Addition, Failure> {
    let _lock = if is_dry_run { None } else { Some(lock()?) };
    let plan_now = || Planner::new(bob_dir, today).ready_draft(template, into);
    let capture = |plan: TemplatePlan, draft: &str| {
        let captured = if draft.is_empty() {
            CapturedDraft::default()
        } else {
            capture_draft(bob_dir, draft, is_dry_run)?
        };
        Ok(Addition::new(plan, captured, is_dry_run))
    };
    let (plan, draft) = plan_now()?;
    let error = match capture(plan, &draft) {
        Ok(addition) => return Ok(addition),
        Err(error) => error,
    };
    let (plan, next_draft) = plan_now()?;
    if !is_note_changed(&error) && next_draft == draft {
        return Err(not_captured(&error));
    }
    capture(plan, &next_draft).map_err(|error| not_captured(&error))
}

/// Two presses at the same moment take turns, so that the second one finds
/// the tasks of the first. The system frees the lock of a process that dies.
fn lock() -> Result<File, Failure> {
    let failed = |error: std::io::Error| {
        Failure::new("io_error", format!("lock the templates: {error}"), 1)
    };
    let directory = bob_env::bob_cli_state_dir().join("task-templates");
    let file = bob_env::create_state_lock_file(&directory, LOCK_FILE)
        .map_err(failed)?;
    let start = Instant::now();
    loop {
        match file.try_lock_exclusive() {
            Ok(()) => return Ok(file),
            Err(error) if error.kind() != std::io::ErrorKind::WouldBlock => {
                return Err(failed(error));
            }
            Err(_) if start.elapsed() >= LOCK_WAIT => {
                return Err(Failure::new(
                    "lock_busy",
                    "another `bob templates add` is still writing; try again",
                    1,
                ));
            }
            Err(_) => std::thread::sleep(LOCK_POLL),
        }
    }
}

fn is_note_changed(error: &CaptureError) -> bool {
    error.typed == Some(CaptureFailureKind::NoteChanged)
}

/// Why capture wrote nothing, for someone who can only edit the template.
fn not_captured(error: &CaptureError) -> Failure {
    let code = error.code().unwrap_or(if is_note_changed(error) {
        "note_changed"
    } else {
        "capture_failed"
    });
    let message = if code == confirm::CONFIRMATION_REQUIRED {
        "a task that starts an agent has an unfinished TODO; finish it in the \
         template"
    } else {
        &error.message
    };
    Failure::new(code, format!("nothing was added: {message}"), 1)
}

impl Addition {
    fn new(
        mut plan: TemplatePlan,
        captured: CapturedDraft,
        is_dry_run: bool,
    ) -> Self {
        let mut notes = captured.notes.into_iter();
        for task in &mut plan.tasks {
            let note = if task.state.is_added() {
                notes.next()
            } else {
                None
            };
            // A draft that names no note leaves the task to the inbox.
            task.path = note
                .or(task.path.take())
                .or_else(|| Some(PathBuf::from(INBOX_FILE)));
        }
        let dropped_links = draft::dropped_links(&plan);
        for link in &dropped_links {
            stop_waiting(&mut plan.tasks, link.task, link.target);
            stop_waiting(&mut plan.tasks, link.target, link.task);
        }
        Self {
            plan,
            is_dry_run,
            dropped_links,
            day_links: captured.day_links,
            warnings: captured.warnings,
        }
    }

    /// The last task of the template that exists by now.
    pub(super) fn open(&self) -> Option<TaskPlace> {
        if self.is_dry_run {
            return self.plan.last_existing();
        }
        self.plan.tasks.iter().rev().find_map(|task| {
            if !task.state.is_added() {
                return task.existing_place();
            }
            Some(TaskPlace {
                path: task.path.clone()?,
                block_id: task.block_id.clone()?,
            })
        })
    }

    /// How many of the added tasks start an agent.
    pub(super) fn agents(&self) -> usize {
        let items = self.plan.draft.items.iter();
        items
            .zip(&self.plan.tasks)
            .filter(|(item, task)| item.agent && task.state.is_added())
            .count()
    }
}

/// `tasks[waiting]` has no link to `tasks[first]` after all.
fn stop_waiting(tasks: &mut [PlannedTask], waiting: usize, first: usize) {
    let route = tasks[first].route.clone();
    let block_id = tasks[first].block_id.clone();
    tasks[waiting]
        .waits_for
        .retain(|wait| wait.route != route || wait.block_id != block_id);
}
