//! What `bob gkeep sync` prints.

use chrono::SecondsFormat;
use serde_json::{json, Value};

use super::{
    batch::{self, WriteItem},
    imports::Handoff,
    marks::{self, Mark},
    model::note_ref,
    pull,
    render::display_title,
    stage::{AgentTask, Launch, Progress},
    sync::{Candidate, Outcome, Reason, Skipped, Standing},
    tags::TagProblem,
    ui, GkeepError, SyncArgs,
};
use crate::native::{
    note_tasks::{self, NoteTaskSettings},
    style::{self, Styler},
    task_todos::block_todo_count,
    vault_sync::hostname_slug,
};

const HEADLINE: &str = "Google Keep → agents";

/// How one note came out, once the run is over.
enum Verdict<'a> {
    HandedOver(&'a WriteItem),
    /// The run tried to write its task and could not.
    Failed {
        dest: String,
        detail: String,
    },
    /// An earlier run handed it over.
    WithAgent(&'a AgentTask),
    Waiting(Reason),
    Held(&'a Reason),
    Problem(&'a TagProblem),
}

impl Verdict<'_> {
    /// The `state` in JSON output.
    fn state(&self) -> &'static str {
        match self {
            Self::HandedOver(_) => "handed_over",
            Self::Failed { .. } => "failed",
            Self::WithAgent(task) => match task.progress {
                Progress::Queued => "queued",
                Progress::Launched(_) => "launched",
                Progress::Refused { .. } => "refused",
                Progress::Withdrawn(_) => "withdrawn",
            },
            Self::Waiting(_) => "waiting",
            Self::Held(_) => "held",
            Self::Problem(_) => "problem",
        }
    }
}

/// One note in the report.
struct Row<'a> {
    candidate: &'a Candidate,
    verdict: Verdict<'a>,
    /// Unfinished TODOs in a task this run wrote.
    todos: usize,
    /// The mark this run changed the title to, or `None` inside for a mark
    /// it took off.
    marked: Option<&'a Option<Mark>>,
}

struct Report<'a> {
    args: &'a SyncArgs,
    outcome: &'a Outcome,
    rows: Vec<Row<'a>>,
}

/// Report a run that stopped early on purpose.
pub(super) fn print_skipped(args: &SyncArgs, skipped: &Skipped) {
    if args.quiet {
        return;
    }
    if args.format.is_json() {
        let mut document = Report {
            args,
            outcome: &Outcome::default(),
            rows: Vec::new(),
        }
        .json(true);
        document["skipped"] = json!({
            "reason": skipped.reason,
            "message": skipped.message,
        });
        println!("{document}");
        return;
    }
    let line = format!("{HEADLINE} · {}", skipped.message);
    println!("{}", Styler::detect().dim(&line));
}

/// Report a finished run and return its exit code. A note Bryan has to fix is
/// not a failure; a task that could not be written is.
pub(super) fn print(args: &SyncArgs, outcome: &Outcome) -> i32 {
    let settings = note_tasks::read_settings(&args.bob_dir());
    let report = Report {
        args,
        outcome,
        rows: outcome
            .candidates
            .iter()
            .map(|candidate| Row::new(candidate, outcome, &settings))
            .collect(),
    };
    for error in outcome.failures.errors() {
        ui::report_error("sync", error, "human");
    }
    if let Some(error) = &outcome.title_error
        && !retries(error)
    {
        ui::report_error("sync", error, "human");
    }
    for id in &outcome.unverified {
        eprintln!("bob gkeep sync: verification failed for {id}");
    }
    let code = report.exit_code();
    if args.format.is_json() {
        if !args.quiet || code != 0 {
            println!("{}", report.json(code == 0));
        }
    } else if !args.quiet {
        report.print_human();
    }
    code
}

impl<'a> Row<'a> {
    fn new(
        candidate: &'a Candidate,
        outcome: &'a Outcome,
        settings: &NoteTaskSettings,
    ) -> Self {
        let id = &candidate.planned.note.id;
        let written = outcome.written_for(id);
        let verdict = if let Some((dest, error)) = outcome.failures.of(id) {
            Verdict::Failed {
                dest: dest.clone(),
                detail: error.message().to_string(),
            }
        } else if let Some(item) = written {
            Verdict::HandedOver(item)
        } else {
            match &candidate.standing {
                Standing::HandOver => Verdict::Failed {
                    dest: outcome
                        .routes
                        .of(id)
                        .destination()
                        .unwrap_or_default(),
                    detail: "its task could not be read back".to_string(),
                },
                Standing::Unsettled => Verdict::Waiting(Reason {
                    code: "unfinished",
                    text: "an interrupted run has to be settled first"
                        .to_string(),
                }),
                Standing::WithAgent(task) => Verdict::WithAgent(task),
                Standing::Waiting(reason) => Verdict::Waiting(reason.clone()),
                Standing::Held(reason) => Verdict::Held(reason),
                Standing::Problem(problem) => Verdict::Problem(problem),
            }
        };
        let todos = match &verdict {
            Verdict::HandedOver(item) => {
                block_todo_count(&item.markdown, settings).unwrap_or(0)
            }
            _ => 0,
        };
        Self {
            candidate,
            verdict,
            todos,
            marked: outcome.marked.get(id),
        }
    }

    /// Bob's mark on the title when the run is over.
    fn mark(&self) -> Option<&Mark> {
        match self.marked {
            Some(mark) => mark.as_ref(),
            None => self.candidate.planned.note.mark(),
        }
    }

    /// Whether the row says nothing new. A note that is with its agent is old
    /// news once its title says so.
    fn is_old_news(&self) -> bool {
        let Verdict::WithAgent(task) = &self.verdict else {
            return false;
        };
        self.marked.is_none()
            && !matches!(task.progress, Progress::Refused { .. })
    }
}

impl Report<'_> {
    fn count(&self, state: &str) -> usize {
        self.rows
            .iter()
            .filter(|row| row.verdict.state() == state)
            .count()
    }

    /// The rows to print. Asking for a note with `-i` shows it either way.
    fn shown(&self) -> impl Iterator<Item = &Row<'_>> {
        self.rows
            .iter()
            .filter(|row| !self.args.id.is_empty() || !row.is_old_news())
    }

    fn exit_code(&self) -> i32 {
        let failures = self.outcome.failures.errors();
        let unread = i32::from(!self.outcome.unverified.is_empty());
        failures
            .map(|error| error.exit_code().max(1))
            .max()
            .unwrap_or(0)
            .max(unread)
            .max(i32::from(
                self.outcome
                    .title_error
                    .as_ref()
                    .is_some_and(|error| !retries(error)),
            ))
    }

    /// `1 handed over · 1 launched · 1 needs a fix`.
    fn headline(&self) -> String {
        let handed = if self.args.dry_run {
            "to hand over"
        } else {
            "handed over"
        };
        let problems = self.count("problem");
        let fix = if problems == 1 {
            "needs a fix"
        } else {
            "need a fix"
        };
        let shown = |state: &str| {
            self.shown()
                .filter(|row| row.verdict.state() == state)
                .count()
        };
        let parts: Vec<String> = [
            (self.count("handed_over"), handed),
            (self.count("failed"), "failed"),
            (shown("queued"), "queued"),
            (shown("launched"), "launched"),
            (self.count("refused"), "not launched"),
            (problems, fix),
            (self.count("waiting"), "waiting"),
            (self.count("held"), "left alone"),
            (self.count("withdrawn"), "withdrawn"),
            (
                self.count("queued") + self.count("launched")
                    - shown("queued")
                    - shown("launched"),
                "already with an agent",
            ),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, label)| format!("{count} {label}"))
        .collect();
        if parts.is_empty() {
            "nothing to hand over".to_string()
        } else {
            parts.join(" · ")
        }
    }

    fn print_human(&self) {
        let styler = Styler::detect();
        let prefix = if self.args.dry_run { "[dry-run] " } else { "" };
        println!("{prefix}{HEADLINE} · {}", self.headline());
        let shown: Vec<(&Row, String)> = self
            .shown()
            .map(|row| (row, pull::truncate_title(&self.title(row))))
            .collect();
        let width = shown
            .iter()
            .map(|(_, title)| style::display_width(title))
            .max()
            .unwrap_or(0);
        if !shown.is_empty() {
            println!();
        }
        for (row, title) in shown {
            let title = style::pad_right(&title, width);
            let detail = self.detail(row, &styler);
            // An emoji is two columns wide, so the other glyphs get a space.
            let quiet = || format!("{} ", styler.dim("·"));
            let glyph = match &row.verdict {
                Verdict::HandedOver(_) => "⏳".to_string(),
                Verdict::Problem(_) => "⚠️".to_string(),
                Verdict::WithAgent(task) => match task.progress {
                    Progress::Queued => "⏳".to_string(),
                    Progress::Launched(_) => "🤖".to_string(),
                    Progress::Refused { .. } => "⚠️".to_string(),
                    Progress::Withdrawn(_) => quiet(),
                },
                Verdict::Failed { .. } => format!("{} ", styler.red("✗")),
                Verdict::Waiting(_) | Verdict::Held(_) => quiet(),
            };
            println!("  {glyph} {title}   {detail}");
        }
        if let Some(error) = &self.outcome.title_error
            && retries(error)
        {
            let line = format!(
                "Titles in Keep are not up to date: {} · the next sync \
                 retries",
                error.message()
            );
            println!("\n{}", styler.dim(&line));
        }
        if !self.args.dry_run {
            return;
        }
        // The items come grouped by destination.
        for items in self.outcome.written.chunk_by(|a, b| a.dest == b.dest) {
            println!(
                "\nMarkdown to insert under ## Tasks in {}:",
                items[0].dest
            );
            for line in batch::joined_markdown(items).lines() {
                println!("{}", styler.dim(&format!("│ {line}")));
            }
        }
    }

    /// The note's title, without tags that were followed.
    fn title(&self, row: &Row) -> String {
        let note = &row.candidate.planned.note;
        display_title(&self.outcome.routes.of(&note.id).task_note(note))
    }

    fn detail(&self, row: &Row, styler: &Styler) -> String {
        let mut detail = match &row.verdict {
            Verdict::HandedOver(item) => {
                let mut detail =
                    item.handoff.as_ref().map_or_else(String::new, |handoff| {
                        place(&item.dest, handoff, styler)
                    });
                detail.push_str(&self.outcome.pictures.row_suffix(&item.note));
                if row.todos > 0 {
                    let plural = if row.todos == 1 { "" } else { "s" };
                    let todos = format!("{} TODO{plural}", row.todos);
                    detail.push_str(&format!(" · {}", styler.yellow(&todos)));
                }
                detail
            }
            Verdict::Failed { dest, .. } => {
                format!("NOT written to {dest} · the next sync retries")
            }
            Verdict::WithAgent(task) => match &task.progress {
                Progress::Queued => place(&task.note, &task.handoff, styler),
                Progress::Launched(launch) => started(launch),
                Progress::Refused { reason, fix } => {
                    let fix = fix.iter().map(String::as_str);
                    let parts: Vec<&str> =
                        [reason.as_str()].into_iter().chain(fix).collect();
                    format!("Not launched: {}", parts.join(" · "))
                }
                Progress::Withdrawn(withdrawal) => {
                    styler.dim(withdrawal.describe().1)
                }
            },
            Verdict::Waiting(reason) => styler.dim(&reason.text),
            Verdict::Held(reason) => styler.dim(&reason.text),
            Verdict::Problem(problem) => {
                format!("{} · {}", problem.title, problem.hint)
            }
        };
        if row.marked == Some(&None) {
            detail.push_str(&styler.dim(" · mark taken off"));
        }
        detail
    }

    fn json(&self, ok: bool) -> Value {
        let mut document = json!({
            "schema_version": 1,
            "ok": ok,
            "dry_run": self.args.dry_run,
            "skipped": null,
            "commit": self.outcome.commit,
            "notes": self
                .rows
                .iter()
                .map(|row| self.note_json(row))
                .collect::<Vec<_>>(),
            "title_error": self.outcome.title_error.as_ref().map(error_json),
            "markdown": (!self.outcome.written.is_empty())
                .then(|| batch::joined_markdown(&self.outcome.written)),
            "summary": {
                "handed_over": self.count("handed_over"),
                "queued": self.count("queued"),
                "launched": self.count("launched"),
                "refused": self.count("refused"),
                "withdrawn": self.count("withdrawn"),
                "waiting": self.count("waiting"),
                "held": self.count("held"),
                "problems": self.count("problem"),
                "failed": self.count("failed"),
            },
        });
        if let Some(error) = self.outcome.failures.errors().next() {
            document["error"] = error_json(error);
        }
        document
    }

    fn note_json(&self, row: &Row) -> Value {
        let note = &row.candidate.planned.note;
        let mut value = json!({
            "id": note.id,
            "ref": note_ref(&note.id),
            "title": self.title(row),
            "state": row.verdict.state(),
            "mark": row.mark().map(Mark::text),
            "mark_changed": row.marked.is_some(),
        });
        match &row.verdict {
            Verdict::HandedOver(item) => {
                add_task(&mut value, &item.dest, item.handoff.as_ref());
                value["todos"] = json!(row.todos);
                value["images"] = self
                    .outcome
                    .pictures
                    .json(&row.candidate.planned, self.args.dry_run);
            }
            Verdict::WithAgent(task) => {
                add_task(&mut value, &task.note, Some(&task.handoff));
                match &task.progress {
                    Progress::Queued => {}
                    Progress::Launched(launch) => {
                        value["agent"] = json!(launch.agent);
                        value["launched_at"] = json!(launch
                            .at
                            .to_rfc3339_opts(SecondsFormat::Secs, true));
                        value["launched_on"] = json!(launch.machine);
                    }
                    Progress::Refused { reason, fix } => {
                        value["detail"] = json!(reason);
                        value["hint"] = json!(fix);
                    }
                    Progress::Withdrawn(withdrawal) => {
                        let (code, text) = withdrawal.describe();
                        value["reason"] = json!(code);
                        value["detail"] = json!(text);
                    }
                }
            }
            Verdict::Failed { dest, detail } => {
                value["destination"] = json!(dest);
                value["detail"] = json!(detail);
            }
            Verdict::Waiting(reason) => add_reason(&mut value, reason),
            Verdict::Held(reason) => add_reason(&mut value, reason),
            Verdict::Problem(problem) => value["problem"] = problem.json(),
        }
        value
    }
}

/// `dev#^rotate-relay · @apollo`.
fn place(dest: &str, handoff: &Handoff, styler: &Styler) -> String {
    let note = dest.strip_suffix(".md").unwrap_or(dest);
    format!(
        "{} · @{}",
        styler.cyan(&format!("{note}#^{}", handoff.block_id)),
        handoff.machine
    )
}

/// `tailnet-3p @apollo · Dec 23 20:14`. The machine is left out here at home.
fn started(launch: &Launch) -> String {
    let machine = launch
        .elsewhere(&hostname_slug())
        .map(|machine| format!(" @{machine}"))
        .unwrap_or_default();
    format!("{}{machine} · {}", launch.agent, marks::clock(launch.at))
}

/// Whether the next sync can do better on its own. A title is only
/// decoration, so an outage is no failure.
fn retries(error: &GkeepError) -> bool {
    matches!(error.kind(), "network" | "timeout" | "rate_limit")
}

fn add_task(value: &mut Value, dest: &str, handoff: Option<&Handoff>) {
    value["destination"] = json!(dest);
    if let Some(handoff) = handoff {
        value["block_id"] = json!(handoff.block_id);
        value["machine"] = json!(handoff.machine);
        value["handed_over_at"] = json!(handoff.at);
    }
}

fn add_reason(value: &mut Value, reason: &Reason) {
    value["reason"] = json!(reason.code);
    value["detail"] = json!(reason.text);
}

fn error_json(error: &GkeepError) -> Value {
    json!({
        "kind": error.kind(),
        "message": error.message(),
        "hint": error.hint(),
    })
}
