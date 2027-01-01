//! `bob ideas sync`: move each task of a pair to the note it belongs in.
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

use serde_json::{json, Value};

use super::{
    display,
    look::Look,
    machine,
    place::Half,
    plan::{LeftTask, PairPlan, PairState, Plan, TaskMove},
};
use crate::native::{
    style::Styler,
    task_command_shell::TaskCommandShell,
    task_tidy::SettleDuration,
    vault_rewrite::{
        commit_locked, has_pending, recover_pending, FileChange, TxnFailure,
    },
    vault_sync::{self, CycleReport},
};

const SCHEMA_VERSION: u32 = 1;
/// More moves than this stop a run before it writes anything.
pub(super) const DEFAULT_MAX: usize = 25;
/// Bounded wait for `bob_sync.lock`.
const LOCK_WAIT: Duration = Duration::from_secs(3);
/// How long a note must have been left alone before it is rewritten.
const QUIET_PERIOD: Duration = Duration::from_secs(2);

pub(super) struct Options {
    pub(super) dry_run: bool,
    pub(super) max: usize,
    pub(super) settle: Option<SettleDuration>,
    pub(super) json: bool,
}

pub(super) struct Report {
    dry_run: bool,
    max: usize,
    settle: Option<String>,
    plan: Plan,
    labels: Vec<String>,
    commit: Option<(String, String)>,
    sync: Option<(&'static str, &'static str)>,
    warnings: Vec<String>,
    failure: Option<TxnFailure>,
}

pub(super) fn run(vault: &Path, options: &Options) -> Report {
    let mut report = Report {
        dry_run: options.dry_run,
        max: options.max,
        settle: options.settle.as_ref().map(|settle| settle.value.clone()),
        plan: Plan::default(),
        labels: Vec::new(),
        commit: None,
        sync: None,
        warnings: Vec::new(),
        failure: None,
    };
    let result = if options.dry_run {
        preview(vault, options, &mut report)
    } else {
        apply(vault, options, &mut report)
    };
    report.failure = result.err();
    report
}

fn look(vault: &Path, options: &Options) -> Result<Look, TxnFailure> {
    Look::take(vault, &|note| {
        options.settle.as_ref().is_some_and(|settle| {
            fs::metadata(vault.join(note))
                .and_then(|metadata| metadata.modified())
                .map_or(true, |modified| settle.is_recent(modified))
        })
    })
}

fn preview(
    vault: &Path,
    options: &Options,
    report: &mut Report,
) -> Result<(), TxnFailure> {
    report.adopt(look(vault, options)?);
    let moves = report.plan.moves();
    if moves > options.max {
        report.warnings.push(format!(
            "{moves} moves are more than {}, so a real run would stop; pass --max {moves} to allow them",
            options.max
        ));
    }
    Ok(())
}

fn apply(
    vault: &Path,
    options: &Options,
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
    let first = look(vault, options)?;
    let is_idle = first.plan.files.is_empty();
    report.adopt(first);
    if is_idle && !is_interrupted {
        return Ok(());
    }

    let shell = TaskCommandShell::start(vault, LOCK_WAIT, false, options.json)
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
        let found = look(vault, options)?;
        let moves = found.plan.moves();
        if found.plan.files.is_empty() {
            report.adopt(found);
            return Ok(());
        }
        if moves > options.max {
            report.adopt(found);
            return Err(TxnFailure::new(
                "too_many_moves",
                format!(
                    "{moves} tasks would move, which is more than {}; nothing was written",
                    options.max
                ),
                Some(format!(
                    "look at them with --dry-run, then pass --max {moves}"
                )),
            ));
        }
        if !has_waited
            && let Some(wait) = quiet_wait(vault, found.plan.files.keys())
        {
            has_waited = true;
            thread::sleep(wait);
            continue;
        }
        let subject = subject(&found.plan);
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

/// The files to write: idea notes, then notes whose links follow, then the
/// owners. Whoever reads them in between sees parked tasks twice, not gone.
fn changes(found: &Look) -> Vec<FileChange> {
    let is_among = |note: &Path, side: fn(&PairPlan) -> &Option<PathBuf>| {
        found
            .plan
            .pairs
            .iter()
            .filter(|pair| pair.state == PairState::Planned)
            .any(|pair| side(pair).as_deref() == Some(note))
    };
    let rank = |note: &Path| {
        if is_among(note, |pair| &pair.idea_note) {
            0
        } else if is_among(note, |pair| &pair.owner) {
            2
        } else {
            1
        }
    };
    let mut files: Vec<_> = found.plan.files.iter().collect();
    files.sort_by_key(|(note, _)| rank(note));
    files
        .into_iter()
        .map(|(note, text)| FileChange {
            path: display(note),
            before: found.notes.get(note).map(|text| text.clone().into_bytes()),
            after: Some(text.clone().into_bytes()),
            force_add: false,
        })
        .collect()
}

fn subject(plan: &Plan) -> String {
    format!("bob ideas sync ({})", extent(plan))
}

pub(super) fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// `3 tasks in 2 pairs`, or which pairs only changed their groups.
fn extent(plan: &Plan) -> String {
    let moved = plan
        .pairs
        .iter()
        .filter(|pair| !pair.moves.is_empty())
        .count();
    if moved == 0 {
        let regrouped = plan.pairs.iter().filter(|pair| pair.regrouped).count();
        return format!("groups in {}", counted(regrouped, "pair", "pairs"));
    }
    format!(
        "{} in {}",
        counted(plan.moves(), "task", "tasks"),
        counted(moved, "pair", "pairs")
    )
}

impl Report {
    fn adopt(&mut self, found: Look) {
        self.plan = found.plan;
        self.labels = found.labels;
    }

    pub(super) fn exit_code(&self) -> i32 {
        i32::from(self.failure.is_some())
    }

    fn warnings(&self) -> impl Iterator<Item = &String> {
        self.plan.warnings.iter().chain(&self.warnings)
    }

    fn label(&self, level: usize) -> &str {
        self.labels.get(level).map_or("", String::as_str)
    }

    pub(super) fn to_json(&self) -> Value {
        let pairs = &self.plan.pairs;
        let all = || pairs.iter().flat_map(|pair| &pair.moves);
        let in_state = |wanted: fn(PairState) -> bool| {
            pairs.iter().filter(|pair| wanted(pair.state)).count()
        };
        let mut payload = json!({
            "schema_version": SCHEMA_VERSION,
            "ok": self.failure.is_none(),
            "command": "sync",
            "dry_run": self.dry_run,
            "max": self.max,
            "settle": self.settle,
            "pairs": pairs.iter().map(|pair| self.pair_json(pair)).collect::<Vec<_>>(),
            "counts": {
                "pairs": pairs.len(),
                "unsound": in_state(|state| matches!(state, PairState::Unsound(_))),
                "too_fresh": in_state(|state| state == PairState::TooFresh),
                "regrouped": pairs.iter().filter(|pair| pair.regrouped).count(),
                "moves": self.plan.moves(),
                "to_idea_note": all().filter(|moved| moved.level.is_some()).count(),
                "home": all().filter(|moved| moved.level.is_none()).count(),
                "finished": all().filter(|moved| moved.finished).count(),
                "left": pairs.iter().map(|pair| pair.left.len()).sum::<usize>(),
            },
            "repaired_files": self.plan.repaired.iter().map(|(path, (links, fields))| json!({
                "path": display(path),
                "links": links,
                "dependencies": fields,
            })).collect::<Vec<_>>(),
            "commit": self.commit.as_ref().map(|(sha, subject)| json!({
                "sha": sha,
                "subject": subject,
            })),
            "sync": self.sync.map(|(pre, post)| json!({"pre": pre, "post": post})),
            "warnings": self.warnings().collect::<Vec<_>>(),
        });
        if let Some(failure) = &self.failure {
            payload["error"] = failure_json(failure);
        }
        payload
    }

    fn pair_json(&self, pair: &PairPlan) -> Value {
        let (state, problem) = match pair.state {
            PairState::Unsound(problem) => ("unsound", Some(problem.code())),
            PairState::TooFresh => ("too_fresh", None),
            PairState::Planned if pair.moves.is_empty() && !pair.regrouped => {
                ("current", None)
            }
            PairState::Planned => ("changed", None),
        };
        json!({
            "owner": pair.owner.as_deref().map(display),
            "idea_note": pair.idea_note.as_deref().map(display),
            "state": state,
            "problem": problem,
            "moves": pair.moves.iter().map(|moved| self.move_json(pair, moved)).collect::<Vec<_>>(),
            "left": pair.left.iter().map(|left| left_json(pair, left)).collect::<Vec<_>>(),
            "regrouped": pair.regrouped,
        })
    }

    fn move_json(&self, pair: &PairPlan, moved: &TaskMove) -> Value {
        let other = match moved.task.half {
            Half::Main => Half::Idea,
            Half::Idea => Half::Main,
        };
        json!({
            "title": moved.task.title,
            "block_id": moved.task.block_id,
            "from": pair.note(moved.task.half),
            "line": moved.task.line,
            "to": pair.note(other),
            "level": moved.level.map(|level| self.label(level)),
            "finished": moved.finished,
        })
    }

    pub(super) fn print(&self) {
        let styler = Styler::detect();
        for pair in &self.plan.pairs {
            self.print_pair(pair, &styler);
        }
        for warning in self.warnings() {
            println!("{} {warning}", styler.yellow("!"));
        }
        if let Some(failure) = &self.failure {
            print_failure(failure);
            return;
        }
        let has_changes = self
            .plan
            .pairs
            .iter()
            .any(|pair| pair.regrouped || !pair.moves.is_empty());
        if let Some((sha, _)) = &self.commit {
            println!(
                "{} moved {} ({})",
                styler.green("✓"),
                extent(&self.plan),
                styler.dim(&sha[..sha.len().min(9)])
            );
        } else if has_changes {
            println!(
                "{} dry run: would move {}; nothing was written",
                styler.yellow("!"),
                extent(&self.plan)
            );
        } else if self.plan.pairs.is_empty() {
            println!("{} no note has an idea note yet", styler.green("✓"));
        } else {
            println!("{} nothing to move", styler.green("✓"));
        }
    }

    fn print_pair(&self, pair: &PairPlan, styler: &Styler) {
        let note = match pair.state {
            PairState::Unsound(problem) => {
                Some(styler.red(&format!("skipped: {}", problem.code())))
            }
            PairState::TooFresh => {
                Some(styler.dim("edited a moment ago, left for a later run"))
            }
            PairState::Planned => None,
        };
        if note.is_none()
            && pair.moves.is_empty()
            && pair.left.is_empty()
            && !pair.regrouped
        {
            return;
        }
        println!(
            "{}{}",
            styler.bold(&pair.name()),
            note.map(|note| format!("  {note}")).unwrap_or_default()
        );
        let width = self
            .labels
            .iter()
            .map(String::len)
            .max()
            .unwrap_or(0)
            .max(4);
        for moved in &pair.moves {
            let (arrow, place) = match moved.level {
                Some(level) => (styler.cyan("→"), self.label(level)),
                None => (styler.green("←"), "home"),
            };
            let finished = if moved.finished {
                styler.dim("  (already there; the old copy goes)")
            } else {
                String::new()
            };
            println!(
                "  {arrow} {} {}{finished}",
                styler.bold(&format!("{place:<width$}")),
                moved.task.title
            );
        }
        for left in &pair.left {
            println!(
                "  {} {} {}",
                styler.yellow("·"),
                left.task.title,
                styler.dim(&format!("stays: {}", left.message))
            );
        }
        if pair.regrouped && pair.moves.is_empty() {
            println!("  {}", styler.dim("groups put in order"));
        }
    }
}

fn left_json(pair: &PairPlan, left: &LeftTask) -> Value {
    json!({
        "title": left.task.title,
        "block_id": left.task.block_id,
        "note": pair.note(left.task.half),
        "line": left.task.line,
        "code": left.code,
        "message": left.message,
    })
}

impl PairPlan {
    /// The path of one of the two notes, as reports spell it.
    pub(super) fn note(&self, half: Half) -> Option<String> {
        let note = match half {
            Half::Main => &self.owner,
            Half::Idea => &self.idea_note,
        };
        note.as_deref().map(display)
    }

    /// `sase › sase_ideas`.
    pub(super) fn name(&self) -> String {
        let route = |note: &Option<PathBuf>| {
            note.as_deref()
                .map_or_else(|| "?".to_string(), super::route_of)
        };
        format!("{} › {}", route(&self.owner), route(&self.idea_note))
    }
}

pub(super) fn failure_json(failure: &TxnFailure) -> Value {
    let mut error = json!({
        "code": failure.code,
        "message": failure.message,
        "hint": failure.hint,
    });
    if let Some(kind) = failure.kind {
        error["kind"] = Value::String(kind.to_string());
    }
    error
}

pub(super) fn print_failure(failure: &TxnFailure) {
    let styler = Styler::detect_stderr();
    eprintln!("{} {}", styler.red("✗"), failure.message);
    if let Some(hint) = &failure.hint {
        eprintln!("  {}", styler.dim(hint));
    }
}
