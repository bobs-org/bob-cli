//! `bob ideas sync`: move each task of a pair to the note it belongs in.
//!
//! [`run`](super::run) does the writing. The report here is also the one of
//! `bob ideas enable` and `disable`, which move tasks the same way.

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use super::{
    display,
    look::Look,
    place::Half,
    plan::{LeftTask, PairPlan, PairState, Plan, TaskMove},
    run::{self, Job},
    switch::Switch,
};
use crate::native::{
    style::Styler, task_tidy::SettleDuration, vault_rewrite::TxnFailure,
};

const SCHEMA_VERSION: u32 = 1;
/// More moves than this stop a run before it writes anything.
pub(super) const DEFAULT_MAX: usize = 25;

pub(super) struct Options {
    pub(super) dry_run: bool,
    pub(super) max: usize,
    pub(super) settle: Option<SettleDuration>,
    pub(super) json: bool,
}

#[derive(Default)]
pub(super) struct Report {
    command: &'static str,
    dry_run: bool,
    /// Only `sync` has these two.
    max: Option<usize>,
    settle: Option<String>,
    plan: Plan,
    labels: Vec<String>,
    switch: Option<Switch>,
    /// Why a real run would stop on this machine. Only previews ask.
    pub(super) cannot_apply: Option<TxnFailure>,
    pub(super) commit: Option<(String, String)>,
    pub(super) sync: Option<(&'static str, &'static str)>,
    pub(super) warnings: Vec<String>,
    pub(super) failure: Option<TxnFailure>,
}

pub(super) fn run(vault: &Path, options: &Options) -> Report {
    let mut report = Report {
        max: Some(options.max),
        settle: options.settle.as_ref().map(|settle| settle.value.clone()),
        ..Report::new("sync", options.dry_run)
    };
    let result = if options.dry_run {
        preview(vault, options, &mut report)
    } else {
        let job = Job {
            look: &|| look(vault, options),
            stop: &|found| too_many(&found.plan, options.max),
            subject: &|found| subject(&found.plan),
            json: options.json,
        };
        run::apply(vault, &job, &mut report)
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

fn too_many(plan: &Plan, max: usize) -> Option<TxnFailure> {
    let moves = plan.moves();
    (moves > max).then(|| {
        TxnFailure::new(
            "too_many_moves",
            format!(
                "{moves} tasks would move, which is more than {max}; nothing was written"
            ),
            Some(format!(
                "look at them with --dry-run, then pass --max {moves}"
            )),
        )
    })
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
    pub(super) fn new(command: &'static str, dry_run: bool) -> Self {
        Self {
            command,
            dry_run,
            ..Self::default()
        }
    }

    pub(super) fn adopt(&mut self, found: Look) {
        self.switch = found.switch;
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
            "command": self.command,
            "dry_run": self.dry_run,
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
                "files": self.plan.notes_written().count(),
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
        if let Some(max) = self.max {
            payload["max"] = json!(max);
            payload["settle"] = json!(self.settle);
        } else {
            payload["switch"] =
                self.switch.as_ref().map_or(Value::Null, Switch::to_json);
            payload["cannot_apply"] =
                self.cannot_apply.as_ref().map_or(Value::Null, failure_json);
        }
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
        if let Some(switch) = &self.switch {
            let sha = self.commit.as_ref().map(|(sha, _)| sha.as_str());
            switch.print(&self.plan, self.dry_run, sha, &styler);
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
