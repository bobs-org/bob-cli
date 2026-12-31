//! Human text rendering for `bob agents capacity`.
//!
//! Renders a colored table with each machine's hue, headline, small gauge bar,
//! and detail/note column. Keeps every column aligned and clear when `NO_COLOR`
//! is set or stdout is piped.

use crate::native::{
    config::AgentMachine,
    pomodoro_homes::Hue,
    style::{display_width, is_unsafe_to_print, pad_right, Styler},
};

use super::model::{CapacityReport, MachineCapacityRow, Tone};

const GAUGE_WIDTH: usize = 8;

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
