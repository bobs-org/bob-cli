//! Human rendering for whole-item Pomodoro starts: the numbered queued
//! lineup, inline dropped rows, and the drop summary.
use super::*;

pub(super) fn print_human_pomodoro_start_success(
    result: &CaptureItemResult,
    start: &PomodoroStartSummary,
    styler: &Styler,
    prefix: &str,
    ordinal: &str,
    target_label: &str,
) {
    let action = start.r#override.as_ref().map(|item| item.action);
    let is_restart = matches!(action, Some("restart"));
    let is_swap = matches!(action, Some("swap"));
    let verb = if is_restart {
        if result.dry_run {
            "would restart"
        } else {
            "restarted"
        }
    } else if is_swap {
        if result.dry_run {
            "would swap"
        } else {
            "swapped"
        }
    } else if result.dry_run {
        "would start"
    } else {
        "started"
    };
    println!("{prefix} {verb}  {ordinal}{target_label}");
    if let Some(warning) = override_warning_line(start, result.dry_run, styler)
    {
        println!("  {warning}");
    }
    let name = start
        .pomodoro_name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or("next session");
    let created = if start.created_pomodoro {
        " (created)"
    } else {
        ""
    };
    if is_swap {
        let outcome = start.r#override.as_ref();
        let kept = matches!(outcome.map(|item| item.ledger), Some("kept"));
        let previous = outcome.and_then(|item| item.previous.as_ref());
        let demoted = outcome.and_then(|item| item.demoted.as_ref());
        if kept {
            let range = previous
                .map(|item| item.time_range.clone())
                .unwrap_or_default();
            println!(
                "  {}",
                styler.dim(&format!(
                    "{name} takes over {range} ({}m{}) at line {}{}",
                    start.duration_minutes,
                    off_clock_label(start),
                    start.pomodoro_line,
                    calendar_label(start),
                ))
            );
        } else {
            println!(
                "  {}",
                styler.dim(&format!(
                    "{name} {}-{} ({}m{}){created} at line {}{}",
                    start.start,
                    start.end,
                    start.duration_minutes,
                    off_clock_label(start),
                    start.pomodoro_line,
                    calendar_label(start),
                ))
            );
        }
        if let Some(demoted) = demoted {
            let demoted_name = demoted
                .pomodoro_name
                .as_deref()
                .filter(|name| !name.is_empty())
                .unwrap_or("session");
            // A kept ledger prints no before range (`CAPTURE → …`); a
            // fresh one names what it left (`CAPTURE 0920-0945 → …`).
            let before = match (kept, previous) {
                (false, Some(item)) => format!("{} ", item.time_range),
                _ => String::new(),
            };
            // An unnamed demoted session names its derived homes after
            // the range (`session 0920-0945 ○ sase → …`); unlinked and
            // named sessions print exactly as before.
            let chip = demoted
                .homes
                .as_ref()
                .map(|homes| {
                    capture_pomodoros::homes_chip_suffix(Some(homes), styler)
                })
                .unwrap_or_default();
            let head = {
                let range = before.trim_end();
                if range.is_empty() {
                    format!("{demoted_name}{chip} →")
                } else {
                    format!("{demoted_name} {range}{chip} →")
                }
            };
            let links = if demoted.task_links == 1 {
                "keeps 1 Task Link".to_string()
            } else {
                format!("keeps {} Task Links", demoted.task_links)
            };
            let notes = if demoted.has_notes {
                " and its notes"
            } else {
                ""
            };
            println!(
                "  {}",
                styler.dim(&format!(
                    "{head} first future at line {} · {links}{notes}",
                    demoted.pomodoro_line,
                ))
            );
        }
    } else if is_restart {
        let before = start
            .r#override
            .as_ref()
            .and_then(|item| item.previous.as_ref())
            .map(|previous| previous.time_range.clone())
            .unwrap_or_default();
        println!(
            "  {}",
            styler.dim(&format!(
                "{name} {before} → {}-{} ({}m{}) at line {}{}",
                start.start,
                start.end,
                start.duration_minutes,
                off_clock_label(start),
                start.pomodoro_line,
                calendar_label(start),
            ))
        );
    } else {
        println!(
            "  {}",
            styler.dim(&format!(
                "{} {}-{} ({}m{}){created} at line {}{}",
                name,
                start.start,
                start.end,
                start.duration_minutes,
                off_clock_label(start),
                start.pomodoro_line,
                calendar_label(start),
            ))
        );
    }
    if let Some(fit) = start.default_fit.as_ref() {
        println!(
            "  {}",
            styler.cyan(&default_fit_message(
                start.pomodoro_name.as_deref(),
                &start.start,
                &start.end,
                fit,
            ))
        );
    }
    if let Some(conflict) = start.event_conflict.as_ref() {
        println!(
            "  {}",
            styler.yellow(&event_conflict_message(
                start.pomodoro_name.as_deref(),
                &start.start,
                &start.end,
                conflict,
            ))
        );
    }
    if let Some(in_progress) = start.event_in_progress.as_ref() {
        println!(
            "  {}",
            styler.yellow(&event_in_progress_message(
                start.pomodoro_name.as_deref(),
                &start.start,
                &start.end,
                in_progress,
            ))
        );
    }
    println!("  {}", styler.dim(&result.task_line));
    // Queued-task lineup in the close's row style, with the unchanged
    // status marker instead of a transition. Link and task starts carry no
    // rows and print nothing here.
    let Some(tasks) = start.tasks.as_ref() else {
        return;
    };
    // Dropped rows print inline in index order, in the close's exact
    // wording, with the lane caption and then the nested-line caption.
    let mut dropped: Vec<&PomodoroStartTaskJson> =
        start.dropped.iter().collect();
    dropped.sort_by_key(|row| row.index);
    let width = tasks
        .iter()
        .chain(start.dropped.iter())
        .map(|row| row.index.to_string().len())
        .max()
        .unwrap_or(0);
    // Bold index with no outcome color; unnumbered output below stays
    // byte-identical to before when no row is numbered.
    let numbered = width > 0;
    let row_prefix = |index: u32| -> String {
        if !numbered {
            return "  ".to_string();
        }
        let digits = index.to_string().len();
        format!(
            "  {}{} ",
            " ".repeat(width.saturating_sub(digits)),
            styler.paint("1", &index.to_string())
        )
    };
    let mut kept = tasks.iter().peekable();
    let mut dropped = dropped.into_iter().peekable();
    loop {
        let next_kept = kept.peek().map(|row| row.index);
        let next_dropped = dropped.peek().map(|row| row.index);
        match (next_kept, next_dropped) {
            (Some(keep_at), Some(drop_at)) if drop_at < keep_at => {
                print_human_start_dropped_row(dropped.next().expect("peeked"));
            }
            (Some(_), Some(_)) => {
                print_human_start_kept_row(
                    kept.next().expect("peeked"),
                    &row_prefix,
                    styler,
                );
            }
            (Some(_), None) => {
                print_human_start_kept_row(
                    kept.next().expect("peeked"),
                    &row_prefix,
                    styler,
                );
            }
            (None, Some(_)) => {
                print_human_start_dropped_row(dropped.next().expect("peeked"));
            }
            (None, None) => break,
        }
    }
    if !start.dropped.is_empty() {
        let mut numbers: Vec<u32> =
            start.dropped.iter().map(|row| row.index).collect();
        numbers.sort_unstable();
        let summary = numbers
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        println!("  {}", styler.dim(&format!("Dropped {summary}")));
    }
    if tasks.is_empty() {
        println!("  {}", styler.dim("nothing queued"));
    }
}

/// ` · off-clock` or ` · off-clock via love` inside the duration parentheses.
pub(super) fn off_clock_label(start: &PomodoroStartSummary) -> String {
    crate::native::pomodoro_homes::off_clock_via_label(
        start.off_clock,
        start.clock_note.as_deref(),
    )
}

/// ` · from your calendar: A, B` when the span follows an event run; a
/// buffered event adds its meeting span and label, `A (1200-1300 −30m +15m)`.
pub(super) fn calendar_label(start: &PomodoroStartSummary) -> String {
    let Some(run) = start
        .event_run
        .as_ref()
        .filter(|run| run.source == "calendar")
    else {
        return String::new();
    };
    let titles = run
        .events
        .iter()
        .map(|event| match event.buffer.as_ref() {
            Some(buffer) => event_with_buffer_label(
                &event.title,
                &event.time_range,
                Some(buffer),
            ),
            None => event.title.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(" · from your calendar: {titles}")
}

fn override_warning_line(
    start: &PomodoroStartSummary,
    dry_run: bool,
    styler: &Styler,
) -> Option<String> {
    let outcome = start.r#override.as_ref()?;
    if !matches!(outcome.action, "restart" | "swap") {
        return None;
    }
    let previous = outcome.previous.as_ref();
    let overdue = previous.is_some_and(|item| item.overdue);
    let range = previous.map(|item| item.time_range.as_str()).unwrap_or("");
    let named = previous
        .and_then(|item| item.pomodoro_name.as_deref())
        .filter(|name| !name.is_empty());
    let verb = if dry_run { "overrides" } else { "overrode" };
    let subject = match (named, overdue) {
        (Some(name), false) => format!("the running {name} {range}"),
        (Some(name), true) => {
            format!("{name} {range}, still open past its end")
        }
        (None, false) => format!("the running session {range}"),
        (None, true) => {
            format!("the session {range}, still open past its end")
        }
    };
    // An unnamed running session names its derived homes after the range
    // (`… session 0920-0945 ○ sase`); unlinked and named sessions print
    // exactly as before.
    let chip = previous
        .and_then(|item| item.homes.as_ref())
        .map(|homes| capture_pomodoros::homes_chip_suffix(Some(homes), styler))
        .unwrap_or_default();
    let mut line =
        format!("{}{chip}", styler.yellow(&format!("⚠ {verb} {subject}")));
    if dry_run {
        line.push_str(&styler.yellow(&format!(
            " · capture `{}` to close it first",
            outcome.close_first
        )));
    }
    Some(line)
}

fn print_human_start_kept_row(
    task: &PomodoroStartTaskJson,
    row_prefix: &dyn Fn(u32) -> String,
    styler: &Styler,
) {
    let prefix = row_prefix(task.index);
    if !task.resolved {
        let warning = task.warning.as_deref().unwrap_or("unresolved target");
        println!("{prefix}{}", styler.dim(&format!("warning: {warning}")));
        return;
    }
    let marker = task
        .status_symbol
        .map(|symbol| style_task_status_marker(styler, symbol))
        .unwrap_or_else(|| "?".to_string());
    let text = task.text.as_deref().unwrap_or("");
    let locator = match &task.relative_target {
        Some(target) => format!("{target} ^{}", task.block_id),
        None => format!("^{}", task.block_id),
    };
    if text.is_empty() {
        println!("{prefix}{marker} {locator}");
    } else {
        println!("{prefix}{marker} {text} {locator}");
    }
}

fn print_human_start_dropped_row(task: &PomodoroStartTaskJson) {
    // The close's exact dropped wording: a dropped task keeps its lane, so
    // the row says which status it stays in. Unresolved dropped rows still
    // name their number and link (the `warning` lives in JSON).
    let mut line = format!("dropped {} {}", task.index, task.block_link);
    if let Some(status) = task.status_name.as_deref() {
        line.push_str(&format!(" · stays {status}"));
    }
    if task.nested_lines == 1 {
        line.push_str(" · +1 nested line");
    } else if task.nested_lines > 1 {
        line.push_str(&format!(" · +{} nested lines", task.nested_lines));
    }
    println!("  {line}");
}
