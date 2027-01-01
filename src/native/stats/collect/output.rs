//! Human and JSON output shared by `bob stats collect` and `bob nightly`.

use serde_json::{json, Value};

use super::{DayOutcome, NumberOutcome, Report, Status};
use crate::native::{config::stats_numbers::NumberKind, style::Styler};

const SCHEMA_VERSION: u32 = 1;
const EMPTY: &str = "–";

/// One line per day, then each reason a tally was not collected.
pub(super) fn day_lines(
    day: &DayOutcome,
    dry_run: bool,
    styler: &Styler,
) -> String {
    let mark = if day.has(Status::Blank) || day.has(Status::TooLate) {
        styler.yellow("!")
    } else if day.has(Status::NoNote) {
        styler.dim("·")
    } else {
        styler.green("✓")
    };
    let date = styler.bold(&day.date.format("%Y-%m-%d %a").to_string());
    if day.has(Status::NoNote) {
        return format!("{mark} {date}  {}\n", styler.dim("no daily note"));
    }
    let numbers: Vec<String> = day
        .numbers
        .iter()
        .map(|number| number_text(number, dry_run, styler))
        .collect();
    let mut out = format!("{mark} {date}  {}\n", numbers.join(" · "));
    let mut shown = Vec::new();
    for number in &day.numbers {
        let Some(reason) = &number.reason else {
            continue;
        };
        let line = format!("{}: {reason}", number.source);
        if !shown.contains(&line) {
            out.push_str(&format!("    {}\n", styler.dim(&line)));
            shown.push(line);
        }
    }
    out
}

fn number_text(
    number: &NumberOutcome,
    dry_run: bool,
    styler: &Styler,
) -> String {
    let shown = |value: Option<i64>| {
        let unit = match number.kind {
            NumberKind::Percent => "%",
            _ => "",
        };
        value.map_or(EMPTY.to_string(), |value| format!("{value}{unit}"))
    };
    let value = match number.status {
        Status::Filled if !dry_run => shown(number.after),
        Status::Filled | Status::Replaced => {
            format!("{} → {}", shown(number.before), shown(number.after))
        }
        Status::Unchanged => {
            format!("{} {}", shown(number.after), styler.dim("(same)"))
        }
        Status::Kept => {
            format!("{} {}", shown(number.after), styler.dim("(kept)"))
        }
        Status::Blank | Status::NoNote | Status::TooLate => EMPTY.to_string(),
    };
    format!("{} {value}", number.label)
}

/// The closing lines of a standalone run.
pub(super) fn summary_lines(report: &Report, styler: &Styler) -> String {
    let mut out = String::new();
    for commit in &report.commits {
        let sha = &commit.sha[..commit.sha.len().min(9)];
        out.push_str(&format!(
            "{} {} ({sha})\n",
            styler.green("✓"),
            commit.subject
        ));
    }
    let blank = report.blank();
    if blank > 0 {
        let noun = if blank == 1 { "value is" } else { "values are" };
        out.push_str(&format!(
            "{} {blank} {noun} still blank\n",
            styler.yellow("!")
        ));
    }
    if report.dry_run {
        out.push_str(&format!(
            "{}\n",
            styler.yellow("dry run: nothing was written")
        ));
    } else if report.failure.is_none()
        && report.commits.is_empty()
        && blank == 0
    {
        out.push_str(&format!(
            "{} daily tallies are current\n",
            styler.green("✓")
        ));
    }
    out
}

pub(super) fn report_json(report: &Report, host: &str) -> Value {
    let mut payload = json!({
        "schema_version": SCHEMA_VERSION,
        "ok": report.exit_code() == 0,
        "command": "collect",
        "dry_run": report.dry_run,
        "host": host,
        "days": report.days.iter().map(day_json).collect::<Vec<_>>(),
        "sources": report.runs.iter().map(|run| json!({
            "source": run.source,
            "date": run.date.to_string(),
            "ok": run.error.is_none(),
            "reason": run.error,
        })).collect::<Vec<_>>(),
        "blank": report.blank(),
        "commits": report.commits.iter().map(|commit| json!({
            "sha": commit.sha,
            "subject": commit.subject,
        })).collect::<Vec<_>>(),
        "warnings": report.warnings,
    });
    if let Some(failure) = &report.failure {
        payload["error"] = json!({
            "code": failure.code,
            "message": failure.message,
            "hint": failure.hint,
        });
    }
    payload
}

fn day_json(day: &DayOutcome) -> Value {
    json!({
        "date": day.date.to_string(),
        "path": day.path,
        "numbers": day.numbers.iter().map(|number| json!({
            "id": number.id,
            "source": number.source,
            "before": number.before,
            "after": number.after,
            "status": number.status.as_str(),
            "reason": number.reason,
        })).collect::<Vec<_>>(),
    })
}
