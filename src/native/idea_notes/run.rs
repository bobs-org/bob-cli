//! The guarded write of `bob ideas`: one lock, one plan on fresh text, one
//! commit.
//!
//! The run looks at the vault first and stops when there is nothing to do,
//! without a lock, a sync, or a write. Otherwise it takes the maintenance
//! lock, syncs, looks again, and writes everything in one commit. A crash in
//! between is undone by the next sync or rewrite, because every before-image
//! is recorded first (`vault_rewrite::commit_locked`).

use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime},
};

use super::{
    display,
    look::Look,
    machine,
    plan::{PairPlan, PairState},
    sync::Report,
};
use crate::native::{
    task_command_shell::TaskCommandShell,
    vault_rewrite::{
        commit_locked, has_pending, recover_pending, FileChange, TxnFailure,
    },
    vault_sync::{self, CycleReport},
};

/// Bounded wait for `bob_sync.lock`.
const LOCK_WAIT: Duration = Duration::from_secs(3);
/// How long a note must have been left alone before it is rewritten.
const QUIET_PERIOD: Duration = Duration::from_secs(2);

/// What one command plans and writes.
pub(super) struct Job<'a> {
    pub(super) look: &'a dyn Fn() -> Result<Look, TxnFailure>,
    /// Why the run must stop before it writes what it found.
    pub(super) stop: &'a dyn Fn(&Look) -> Option<TxnFailure>,
    /// The commit subject.
    pub(super) subject: &'a dyn Fn(&Look) -> String,
    pub(super) json: bool,
}

pub(super) fn apply(
    vault: &Path,
    job: &Job<'_>,
    report: &mut Report,
) -> Result<(), TxnFailure> {
    if let Some(detail) = vault_sync::vault_identity_problem(vault) {
        return Err(TxnFailure::new(
            "vault_mismatch",
            detail,
            Some("point BOB_DIR at the vault passed with -b"),
        ));
    }
    machine::may_move(vault)?;
    // An interrupted write may look finished, so it must be settled first.
    let is_interrupted = has_pending(vault)?;
    let first = (job.look)()?;
    let is_idle = first.plan.is_idle();
    report.adopt(first);
    if is_idle && !is_interrupted {
        return Ok(());
    }

    let shell = TaskCommandShell::start(vault, LOCK_WAIT, false, job.json)
        .map_err(|message| {
            TxnFailure::new(
                "lock_busy",
                message,
                Some(
                    "wait for the other maintenance run to finish, then retry",
                ),
            )
        })?;
    if !shell.worktree {
        return Err(TxnFailure::new(
            "not_a_worktree",
            format!(
                "moving tasks requires a Git worktree: {}",
                vault.display()
            ),
            Some("initialize or open the Bob vault as a Git worktree"),
        ));
    }
    if let Some(cycle) = &shell.pre_sync
        && let Some(detail) = sync_problem(cycle)
    {
        let mut failure = TxnFailure::new(
            "sync_failed",
            format!("pre-sync failed: {detail}"),
            Some("run bob vault-sync, resolve the problem, then retry"),
        );
        if let Some(kind) = cycle.error_kind {
            failure = failure.with_kind(kind);
        }
        return Err(failure);
    }
    report.sync = Some(("ok", "skipped"));
    report
        .warnings
        .extend(recover_pending(vault, &shell.child_env)?);
    // The sync may have brought the enrollment of another machine.
    machine::may_move(vault)?;

    let mut has_waited = false;
    let mut has_retried = false;
    let (sha, subject) = loop {
        let found = (job.look)()?;
        if found.plan.is_idle() {
            report.adopt(found);
            return Ok(());
        }
        if let Some(failure) = (job.stop)(&found) {
            report.adopt(found);
            return Err(failure);
        }
        if !has_waited
            && let Some(wait) = quiet_wait(vault, found.plan.notes_written())
        {
            has_waited = true;
            thread::sleep(wait);
            continue;
        }
        let subject = (job.subject)(&found);
        let written = found.check(vault).and_then(|()| {
            commit_locked(vault, &shell.child_env, &subject, changes(&found))
        });
        match written {
            Ok(sha) => {
                report.adopt(found);
                break (sha, subject);
            }
            Err(failure) if failure.code == "stale_note" && !has_retried => {
                has_retried = true;
            }
            Err(failure) => {
                report.adopt(found);
                return Err(failure);
            }
        }
    };
    report.commit = Some((sha, subject));
    let after = match sync_problem(&shell.post_sync()) {
        None => "ok",
        Some(detail) => {
            report.warnings.push(format!(
                "the change is committed locally; post-sync failed ({detail}); run bob vault-sync"
            ));
            "failed"
        }
    };
    report.sync = Some(("ok", after));
    Ok(())
}

fn sync_problem(cycle: &CycleReport) -> Option<String> {
    if !cycle.conflicts.is_empty() {
        return Some(format!(
            "vault sync conflict in {}",
            cycle.conflicts.join(", ")
        ));
    }
    (!cycle.ok).then(|| {
        cycle
            .error
            .clone()
            .unwrap_or_else(|| "vault sync reported failure".to_string())
    })
}

/// How long until every note to write has been left alone for
/// [`QUIET_PERIOD`]. `None` when they all have.
fn quiet_wait<'a>(
    vault: &Path,
    notes: impl Iterator<Item = &'a PathBuf>,
) -> Option<Duration> {
    notes
        .filter_map(|note| {
            let modified = fs::metadata(vault.join(note))
                .and_then(|metadata| metadata.modified())
                .ok()?;
            let age = SystemTime::now()
                .duration_since(modified)
                .unwrap_or_default();
            QUIET_PERIOD.checked_sub(age).filter(|wait| !wait.is_zero())
        })
        .max()
}

/// The files to write. The notes that receive tasks come first, then the
/// notes whose links follow, then the notes the tasks leave. Whoever reads
/// them in between sees a task twice, not gone. Only when tasks cross both
/// ways is one that goes home missing for a moment.
fn changes(found: &Look) -> Vec<FileChange> {
    let plan = &found.plan;
    let is_among = |note: &Path, side: fn(&PairPlan) -> &Option<PathBuf>| {
        plan.pairs
            .iter()
            .filter(|pair| pair.state == PairState::Planned)
            .any(|pair| side(pair).as_deref() == Some(note))
    };
    let (idea_rank, owner_rank) = if plan.closes { (2, 0) } else { (0, 2) };
    let rank = |note: &Path| {
        if is_among(note, |pair| &pair.idea_note) {
            idea_rank
        } else if is_among(note, |pair| &pair.owner) {
            owner_rank
        } else {
            1
        }
    };
    let mut notes: Vec<&PathBuf> = plan.notes_written().collect();
    notes.sort_by_key(|note| rank(note));
    notes
        .into_iter()
        .map(|note| FileChange {
            path: display(note),
            before: found.notes.get(note).map(|text| text.clone().into_bytes()),
            after: plan.files.get(note).map(|text| text.clone().into_bytes()),
            force_add: false,
        })
        .collect()
}
