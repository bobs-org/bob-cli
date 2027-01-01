//! Human text rendering for `bob agents capacity` and its `--day` report.
//!
//! Renders a colored table with each machine's hue, headline, small gauge bar,
//! and detail/note column. Keeps every column aligned and clear when `NO_COLOR`
//! is set or stdout is piped.

use crate::native::{
    config::AgentMachine,
    pomodoro_homes::Hue,
    stats::series::format_minutes,
    style::{display_width, is_unsafe_to_print, pad_right, Styler},
};

use super::{
    day::{DayMachineRow, DayMachineStatus, DayOutcome, DayStatus},
    gauge::{self, Step},
    model::{CapacityReport, MachineCapacityRow, Tone},
};

const GAUGE_WIDTH: usize = 8;

/// The nearest 256-color codes to Mac Capture's ten free-share steps, from
/// nearly full (red) to nearly all free (blue).
const STEP_COLORS: [u8; 10] = [203, 209, 215, 179, 185, 149, 114, 79, 80, 75];

/// Render `report` as a human-readable table.
pub(crate) fn render_text(
    report: &CapacityReport<'_>,
    pacing: &[AgentMachine],
    styler: &Styler,
) -> String {
    if report.machines.is_empty() {
        return "No machines configured in agents.machines.\n".to_owned();
    }

    let name_width = report
        .machines
        .iter()
        .map(|row| display_width(&row.name))
        .max()
        .unwrap_or(0);
    let headline_width = report
        .machines
        .iter()
        .map(|row| display_width(&row.headline))
        .max()
        .unwrap_or(0);

    let mut out = String::new();
    for (index, row) in report.machines.iter().enumerate() {
        let dot = paint_dot(row, styler);
        let name = pad_right(&row.name, name_width);
        let name_styled = if row.tone == Tone::Unknown {
            styler.dim(&name)
        } else {
            styler.bold(&name)
        };
        let headline_padded = pad_right(&row.headline, headline_width);
        let headline_styled = paint_headline(row, &headline_padded, styler);
        let gauge = render_gauge(row, styler);
        let trailing = render_trailing(row, styler);

        out.push_str(&dot);
        out.push(' ');
        out.push_str(&name_styled);
        out.push_str("  ");
        out.push_str(&headline_styled);
        out.push_str("  ");
        if trailing.is_empty() {
            out.push_str(gauge.trim_end());
        } else {
            out.push_str(&gauge);
            out.push_str("  ");
            out.push_str(&trailing);
        }
        if pacing
            .get(index)
            .is_some_and(|machine| !machine.capacity_pacing)
        {
            out.push_str(&styler.dim(" · not automatic"));
        }
        out.push('\n');
    }
    if let Some(pick) = &report.auto {
        out.push_str(&format!(
            "auto → {} · {}\n",
            pick.machine.name,
            pick.detail(false)
        ));
    }
    out
}

/// Render a `--day` report: one line for the fleet, then one per machine.
pub(crate) fn render_day_text(
    outcome: &DayOutcome,
    machines: &[AgentMachine],
    styler: &Styler,
) -> String {
    let report = &outcome.report;
    let mut out = format!("{}  ", styler.bold(&report.day));
    let gauge = report
        .percent
        .and_then(|_| gauge::gauge(outcome.used, outcome.limit));
    match gauge {
        Some(gauge) => {
            out.push_str(&paint_step(
                gauge.step,
                &format!("{} in use", gauge::display(report.percent)),
                styler,
            ));
            let filled = (gauge.fill * GAUGE_WIDTH as f64).round() as usize;
            out.push_str("  ");
            out.push_str(&paint_step(
                gauge.step,
                &"\u{2588}".repeat(filled),
                styler,
            ));
            out.push_str(&styler.dim(&"\u{2500}".repeat(GAUGE_WIDTH - filled)));
        }
        None => out.push_str(&styler.dim("\u{2013} in use")),
    }
    if let (Some(queued), Some(minutes)) = (report.queued, report.queue_minutes)
    {
        out.push_str("  ");
        out.push_str(&queue_words(queued, minutes));
    }
    if report.status == DayStatus::Partial {
        out.push_str("  ");
        out.push_str(&styler.orange(&format!(
            "\u{26a0} partial day: {}",
            partial_reason(outcome, machines)
        )));
    }
    out.push('\n');

    if report.machines.is_empty() {
        out.push_str("No machines configured in agents.machines.\n");
        return out;
    }
    let name_width = report
        .machines
        .iter()
        .map(|row| display_width(&row.name))
        .max()
        .unwrap_or(0);
    for (row, machine) in report.machines.iter().zip(machines) {
        out.push_str(&render_day_row(row, machine, name_width, styler));
        out.push('\n');
    }
    out
}

fn render_day_row(
    row: &DayMachineRow,
    machine: &AgentMachine,
    name_width: usize,
    styler: &Styler,
) -> String {
    let dot = styler.xterm256(machine.color.xterm(), "\u{25cf}");
    let name = pad_right(&row.name, name_width);
    let name = if row.percent.is_some() {
        styler.bold(&name)
    } else {
        styler.dim(&name)
    };
    let percent = format!("{:>4}", gauge::display(row.percent));
    let percent = match row.step {
        Some(step) => paint_step(step, &percent, styler),
        None => styler.dim(&percent),
    };

    let mut parts = Vec::new();
    if let Some(share) = row.measured_share {
        parts.push(format!("{:.0}% measured", share * 100.0));
    }
    if let (Some(queued), Some(minutes)) = (row.queued, row.queue_minutes) {
        parts.push(queue_words(queued, minutes));
    }
    if let Some(note) = &row.note {
        let note = sanitize(note);
        parts.push(if machine.sleeps {
            styler.dim(&note)
        } else {
            styler.orange(&note)
        });
    }
    if machine.sleeps {
        parts.push(styler.dim("sleeps"));
    }
    let separator = format!(" {} ", styler.dim("\u{b7}"));
    format!("{dot} {name}  {percent}  {}", parts.join(&separator))
}

/// `44 queued · 2h 55m avg wait`, or just `0 queued`.
fn queue_words(queued: u64, minutes: u64) -> String {
    if queued == 0 {
        return "0 queued".to_owned();
    }
    // Ties up, without overflowing on an absurd total.
    let average =
        minutes / queued + u64::from(minutes % queued >= queued - queued / 2);
    let average = i64::try_from(average).unwrap_or(i64::MAX);
    format!(
        "{queued} queued \u{b7} {} avg wait",
        format_minutes(average)
    )
}

/// Why a day is partial, naming the machines that are needed and not `ok`.
fn partial_reason(outcome: &DayOutcome, machines: &[AgentMachine]) -> String {
    if !outcome.finished {
        return "the day is not finished".to_owned();
    }
    let needed: Vec<String> = outcome
        .report
        .machines
        .iter()
        .zip(machines)
        .filter(|(row, machine)| {
            !machine.sleeps && row.status != DayMachineStatus::Ok
        })
        .map(|(row, _)| format!("{} {}", row.name, row.status.as_str()))
        .collect();
    if needed.is_empty() {
        "nothing was measured".to_owned()
    } else {
        needed.join(", ")
    }
}

fn paint_step(step: Step, text: &str, styler: &Styler) -> String {
    if text.is_empty() {
        return String::new();
    }
    match step {
        Step::Free(step) => {
            let color = STEP_COLORS[usize::from(step).min(9)];
            styler.xterm256(color, text)
        }
        Step::Full => styler.paint("38;5;160;1", text),
    }
}

fn paint_dot(row: &MachineCapacityRow, styler: &Styler) -> String {
    styler.xterm256(row.hue.xterm(), "\u{25cf}")
}

fn paint_headline(
    row: &MachineCapacityRow,
    padded: &str,
    styler: &Styler,
) -> String {
    match row.tone {
        Tone::Room => styler.bold(padded),
        Tone::None | Tone::Unknown => styler.dim(padded),
        Tone::Blocked => styler.orange(padded),
    }
}

fn render_gauge(row: &MachineCapacityRow, styler: &Styler) -> String {
    match row.fill {
        Some(fill) => render_fill_bar(fill, row.hue, row.tone, styler),
        None => match row.tone {
            Tone::Blocked => {
                let mark = styler.orange("!");
                format!("{mark}{}", " ".repeat(GAUGE_WIDTH - 1))
            }
            _ => {
                let mark = styler.dim("\u{2013}");
                format!("{mark}{}", " ".repeat(GAUGE_WIDTH - 1))
            }
        },
    }
}

fn render_fill_bar(fill: f64, hue: Hue, tone: Tone, styler: &Styler) -> String {
    let clamped = fill.clamp(0.0, 1.0);
    let filled_count = (clamped * GAUGE_WIDTH as f64).round() as usize;
    let (filled_text, empty_count) = if clamped > 0.0 && filled_count == 0 {
        ("\u{258f}".to_owned(), GAUGE_WIDTH - 1)
    } else {
        (
            "\u{2588}".repeat(filled_count),
            GAUGE_WIDTH.saturating_sub(filled_count),
        )
    };
    let empty_text = "\u{2500}".repeat(empty_count);
    let styled_filled = if filled_text.is_empty() {
        String::new()
    } else if tone == Tone::None {
        styler.paint(&format!("2;38;5;{}", hue.xterm()), &filled_text)
    } else {
        styler.xterm256(hue.xterm(), &filled_text)
    };
    let styled_empty = if empty_text.is_empty() {
        String::new()
    } else {
        styler.dim(&empty_text)
    };
    format!("{styled_filled}{styled_empty}")
}

fn render_trailing(row: &MachineCapacityRow, styler: &Styler) -> String {
    let detail = row.detail.as_deref().map(sanitize);
    let note = row.note.as_deref().map(sanitize);
    match (detail, note) {
        (Some(detail), Some(note)) => {
            let styled_note = paint_note(row.tone, &note, styler);
            let sep = styler.dim("\u{b7}");
            format!("{detail} {sep} {styled_note}")
        }
        (Some(detail), None) => {
            if row.tone == Tone::Unknown {
                styler.dim(&detail)
            } else {
                detail
            }
        }
        (None, Some(note)) => paint_note(row.tone, &note, styler),
        (None, None) => String::new(),
    }
}

fn paint_note(tone: Tone, note: &str, styler: &Styler) -> String {
    match tone {
        Tone::Blocked => styler.orange(note),
        Tone::None | Tone::Unknown => styler.dim(note),
        Tone::Room => note.to_owned(),
    }
}

fn sanitize(text: &str) -> String {
    text.chars()
        .filter(|character| !is_unsafe_to_print(*character))
        .collect()
}
