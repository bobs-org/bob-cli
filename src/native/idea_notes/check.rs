//! `bob ideas check`: what is broken, and what the next sync will move.

use std::path::Path;

use serde_json::{json, Value};

use super::{
    look::Look,
    place::Half,
    plan::{PairState, IN_BOTH_NOTES},
    sync::counted,
    PairProblem,
};
use crate::native::{style::Styler, vault_rewrite::TxnFailure};

const SCHEMA_VERSION: u32 = 1;
const WRONG_NOTE: &str = "wrong_note";

struct Finding {
    path: String,
    line: Option<usize>,
    code: &'static str,
    is_error: bool,
    message: String,
}

pub(super) struct Report {
    pairs: usize,
    findings: Vec<Finding>,
    warnings: Vec<String>,
}

/// `owner` and `idea` are paths, empty when the pair has no such note.
pub(super) fn explain(problem: PairProblem, owner: &str, idea: &str) -> String {
    match problem {
        PairProblem::LinkInvalid => "idea_note: must be one wikilink".into(),
        PairProblem::NoteMissing => "idea_note: names no note".into(),
        PairProblem::NoteAmbiguous => {
            "idea_note: matches more than one note".into()
        }
        PairProblem::WrongType => {
            format!("idea_note: names {idea}, whose only type must be idea_note")
        }
        PairProblem::TwoOwners => {
            format!("another note names {idea} as its idea note too")
        }
        PairProblem::OneWay if owner.is_empty() => {
            "only one of the two links is there".into()
        }
        PairProblem::OneWay => format!(
            "only one of the two links is there: {owner} needs idea_note: and {idea} needs parent:"
        ),
        PairProblem::OwnerMissing => "parent: is missing or names no note".into(),
        PairProblem::OwnerAmbiguous => {
            "parent: matches more than one note".into()
        }
        PairProblem::OwnerKind => {
            "only an area or a project can have an idea note".into()
        }
    }
}

pub(super) fn read(vault: &Path) -> Result<Report, TxnFailure> {
    let look = Look::take(vault, &|_| false)?;
    let mut findings = Vec::new();
    for pair in &look.plan.pairs {
        if let PairState::Unsound(problem) = pair.state {
            let named = |half: Half| pair.note(half).unwrap_or_default();
            findings.push(Finding {
                path: pair
                    .note(Half::Main)
                    .or_else(|| pair.note(Half::Idea))
                    .unwrap_or_default(),
                line: None,
                code: problem.code(),
                is_error: true,
                message: explain(
                    problem,
                    &named(Half::Main),
                    &named(Half::Idea),
                ),
            });
        }
        for left in &pair.left {
            findings.push(Finding {
                path: pair.note(left.task.half).unwrap_or_default(),
                line: Some(left.task.line),
                code: left.code,
                is_error: left.code == IN_BOTH_NOTES,
                message: format!("{}: {}", left.task.title, left.message),
            });
        }
        for moved in &pair.moves {
            let message = match moved.level {
                Some(_) => "parked, so the next sync moves it to the idea note",
                None => "not parked, so the next sync moves it home",
            };
            findings.push(Finding {
                path: pair.note(moved.task.half).unwrap_or_default(),
                line: Some(moved.task.line),
                code: WRONG_NOTE,
                is_error: false,
                message: format!("{}: {message}", moved.task.title),
            });
        }
    }
    findings.sort_by(|one, other| {
        (&one.path, one.line, one.code).cmp(&(
            &other.path,
            other.line,
            other.code,
        ))
    });
    Ok(Report {
        pairs: look.plan.pairs.len(),
        findings,
        warnings: look.plan.warnings,
    })
}

impl Report {
    fn errors(&self) -> usize {
        self.findings.iter().filter(|it| it.is_error).count()
    }

    pub(super) fn exit_code(&self) -> i32 {
        i32::from(self.errors() > 0)
    }

    pub(super) fn to_json(&self) -> Value {
        let errors = self.errors();
        json!({
            "schema_version": SCHEMA_VERSION,
            "ok": errors == 0,
            "command": "check",
            "counts": {
                "pairs": self.pairs,
                "errors": errors,
                "warnings": self.findings.len() - errors,
            },
            "findings": self.findings.iter().map(|finding| json!({
                "path": finding.path,
                "line": finding.line,
                "code": finding.code,
                "severity": if finding.is_error { "error" } else { "warning" },
                "message": finding.message,
            })).collect::<Vec<_>>(),
            "warnings": self.warnings,
        })
    }

    pub(super) fn print(&self) {
        let styler = Styler::detect();
        for finding in &self.findings {
            let mark = if finding.is_error {
                styler.red("✗")
            } else {
                styler.yellow("!")
            };
            let line = finding
                .line
                .map(|line| format!(":{line}"))
                .unwrap_or_default();
            println!(
                "{mark} {}{line} {} {}",
                styler.bold(&finding.path),
                styler.dim(&format!("[{}]", finding.code)),
                finding.message
            );
        }
        for warning in &self.warnings {
            println!("{} {warning}", styler.yellow("!"));
        }
        let errors = self.errors();
        println!(
            "{} {}: {}, {}",
            if errors == 0 {
                styler.green("✓")
            } else {
                styler.red("✗")
            },
            counted(self.pairs, "pair", "pairs"),
            counted(errors, "error", "errors"),
            counted(self.findings.len() - errors, "warning", "warnings")
        );
    }
}
