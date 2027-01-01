//! `bob ideas list`: the pairs, and the notes big enough to want one.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{
    display,
    look::{priorities, Look},
    place::{top_tasks, Half, Place, Rules},
    plan::PairState,
    route_of,
    sync::counted,
    PairFacts, Side,
};
use crate::native::{
    config::PriorityProperty,
    done_archive::is_archive_path,
    note_tasks::{self, NoteTaskSettings},
    style::{display_width, pad_right, Styler},
    task_fields::inline_fields,
    task_settle::SettleContext,
    vault_rewrite::TxnFailure,
};

const SCHEMA_VERSION: u32 = 1;
/// A note with this many parked tasks is worth an idea note.
const WORTH_A_PAIR: usize = 20;

struct PairRow {
    owner: Option<String>,
    idea_note: Option<String>,
    name: String,
    problem: Option<&'static str>,
    /// Open tasks in the idea note by priority level.
    levels: Vec<usize>,
    due_today: usize,
    /// Tasks the next sync moves, either way.
    waiting: usize,
}

struct Candidate {
    note: PathBuf,
    parked: usize,
}

pub(super) struct Report {
    labels: Vec<String>,
    pairs: Vec<PairRow>,
    candidates: Vec<Candidate>,
    warnings: Vec<String>,
}

/// How many open tasks of a note have each priority, nested ones included.
/// The card counts the same way.
fn open_by_level(
    text: &str,
    priority: &PriorityProperty,
    settings: &NoteTaskSettings,
) -> Vec<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let mut counts = vec![0; priority.levels().len()];
    for task in note_tasks::scan(text, settings).open_tasks() {
        let found = lines
            .get(task.line_index)
            .and_then(|line| {
                inline_fields(line, priority.name()).into_iter().next()
            })
            .and_then(|field| {
                let level = priority.level_for_value(&field.value)?;
                priority.levels().iter().position(|other| other == level)
            });
        if let Some(level) = found {
            counts[level] += 1;
        }
    }
    counts
}

pub(super) fn read(vault: &Path) -> Result<Report, TxnFailure> {
    let look = Look::take(vault, &|_| false)?;
    let priority = priorities()?;
    let context = SettleContext::for_vault(vault);
    let rules = Rules {
        today: context.today(),
        priority: &priority,
    };
    let settings = note_tasks::read_settings(vault);
    let count = |half: Half, text: &str, wanted: fn(Place) -> bool| {
        top_tasks(&context.settle_schedules(text))
            .iter()
            .filter(|task| wanted(rules.place(half, &task.text)))
            .count()
    };
    let pairs = look
        .plan
        .pairs
        .iter()
        .map(|pair| {
            let text = pair
                .idea_note
                .as_ref()
                .and_then(|note| look.notes.get(note))
                .map_or("", String::as_str);
            PairRow {
                owner: pair.note(Half::Main),
                idea_note: pair.note(Half::Idea),
                name: pair.name(),
                problem: match pair.state {
                    PairState::Unsound(problem) => Some(problem.code()),
                    _ => None,
                },
                levels: open_by_level(text, &priority, &settings),
                due_today: count(Half::Idea, text, |place| {
                    place == Place::DueToday
                }),
                waiting: pair.moves.len(),
            }
        })
        .collect();
    let mut candidates: Vec<Candidate> = look
        .notes
        .iter()
        .filter(|(note, _)| {
            !is_archive_path(note)
                && !look
                    .plan
                    .pairs
                    .iter()
                    .any(|pair| pair.owner.as_ref() == Some(note))
        })
        .filter_map(|(note, text)| {
            // Cheaper than reading the frontmatter of every note.
            if text.matches("- [").count() < WORTH_A_PAIR
                || PairFacts::parse(text).side != Side::Owner
            {
                return None;
            }
            let parked = count(Half::Main, text, |place| {
                matches!(place, Place::IdeaNote(_))
            });
            (parked >= WORTH_A_PAIR).then(|| Candidate {
                note: note.clone(),
                parked,
            })
        })
        .collect();
    candidates.sort_by(|one, other| {
        (other.parked, &one.note).cmp(&(one.parked, &other.note))
    });
    Ok(Report {
        labels: priority
            .levels()
            .iter()
            .map(|level| level.label().to_string())
            .collect(),
        pairs,
        candidates,
        warnings: look.plan.warnings,
    })
}

impl Report {
    pub(super) fn to_json(&self) -> Value {
        json!({
            "schema_version": SCHEMA_VERSION,
            "ok": true,
            "command": "list",
            "pairs": self.pairs.iter().map(|pair| json!({
                "owner": pair.owner,
                "idea_note": pair.idea_note,
                "problem": pair.problem,
                "levels": self.labels.iter().zip(&pair.levels).map(|(label, count)| json!({
                    "label": label,
                    "count": count,
                })).collect::<Vec<_>>(),
                "due_today": pair.due_today,
                "waiting": pair.waiting,
            })).collect::<Vec<_>>(),
            "candidates": self.candidates.iter().map(|candidate| json!({
                "note": display(&candidate.note),
                "parked": candidate.parked,
            })).collect::<Vec<_>>(),
            "warnings": self.warnings,
        })
    }

    pub(super) fn print(&self) {
        let styler = Styler::detect();
        if self.pairs.is_empty() {
            println!("No note has an idea note yet.");
        }
        let width = self
            .pairs
            .iter()
            .map(|pair| display_width(&pair.name))
            .max()
            .unwrap_or(0);
        for pair in &self.pairs {
            let mut facts: Vec<String> = self
                .labels
                .iter()
                .zip(&pair.levels)
                .filter(|(_, count)| **count > 0)
                .map(|(label, count)| format!("{} {count}", styler.cyan(label)))
                .collect();
            if pair.due_today > 0 {
                facts.push(styler.yellow(&format!("{} due", pair.due_today)));
            }
            if pair.waiting > 0 {
                facts.push(
                    styler.dim(&format!("{} waiting to move", pair.waiting)),
                );
            }
            if let Some(problem) = pair.problem {
                facts.push(styler.red(problem));
            }
            if facts.is_empty() {
                facts.push(styler.dim("no parked tasks"));
            }
            println!(
                "{}  {}",
                styler.bold(&pad_right(&pair.name, width)),
                facts.join("  ")
            );
        }
        if !self.candidates.is_empty() {
            println!();
            println!(
                "{}",
                styler.dim(&format!(
                    "Without an idea note, {WORTH_A_PAIR} or more parked tasks:"
                ))
            );
            for candidate in &self.candidates {
                println!(
                    "  {}  {}",
                    styler.bold(&route_of(&candidate.note)),
                    counted(candidate.parked, "parked task", "parked tasks")
                );
            }
        }
        for warning in &self.warnings {
            println!("{} {warning}", styler.yellow("!"));
        }
    }
}
