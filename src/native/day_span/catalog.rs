//! Legacy capture catalog over the shared union/gap primitives.
//!
//! The timeline keeps its placement-specific pins, walls, head/tail, and
//! errors. Gap eligibility and catalog numbering live here so capture and
//! reporting cannot diverge.

use super::adapter::SpanRow;
use super::compute::{subtract_gaps, union_intervals};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CatalogKind {
    Pomodoro,
    Gap,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CatalogEntry {
    pub(crate) kind: CatalogKind,
    pub(crate) start: i64,
    pub(crate) end: i64,
    pub(crate) name: Option<String>,
    pub(crate) line: Option<usize>,
    pub(crate) index: u32,
}

impl CatalogEntry {
    /// Byte-identical label with the capture timeline.
    pub(crate) fn label(&self) -> String {
        let span =
            format!("{}-{}", format_hhmm(self.start), format_hhmm(self.end));
        match self.kind {
            CatalogKind::Pomodoro => format!(
                "~{} {} {span}",
                self.index,
                self.name
                    .as_deref()
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or("session"),
            ),
            CatalogKind::Gap => format!("~{} gap {span}", self.index),
        }
    }
}

/// Legacy numbered catalog (closed rows plus eligible gaps).
///
/// `t` is the open-wall cutoff already clamped by the caller to 0..1440.
/// Closed rows are kept even when they overlap.
pub(crate) fn legacy_catalog(rows: &[SpanRow], t: i64) -> Vec<CatalogEntry> {
    let t = t.clamp(0, 1440);
    let filtered: Vec<&SpanRow> = rows
        .iter()
        .filter(|row| {
            !row.malformed
                && !row.canceled
                && row.start != row.end
                && row.start < t
        })
        .collect();

    let mut numbered: Vec<CatalogEntry> = Vec::new();
    for row in filtered.iter().filter(|row| !row.open) {
        let end = row.end.min(1440);
        if end > row.start {
            numbered.push(CatalogEntry {
                kind: CatalogKind::Pomodoro,
                start: row.start,
                end,
                name: row.name.clone(),
                line: Some(row.line),
                index: 0,
            });
        }
    }

    if let (Some(first), Some(last_closed_end)) = (
        filtered.iter().map(|row| row.start).min(),
        filtered
            .iter()
            .filter(|row| !row.open)
            .map(|row| row.end.min(1440))
            .max(),
    ) && last_closed_end > first
    {
        let mut covered: Vec<(i64, i64)> = filtered
            .iter()
            .filter_map(|row| {
                let start = row.start.max(first);
                let end = if row.open { t } else { row.end.min(1440) }
                    .min(last_closed_end);
                (start < end).then_some((start, end))
            })
            .collect();
        let merged = union_intervals(&mut covered);
        for (start, end) in subtract_gaps(first, last_closed_end, &merged) {
            if end - start >= 5 {
                numbered.push(CatalogEntry {
                    kind: CatalogKind::Gap,
                    start,
                    end,
                    name: None,
                    line: None,
                    index: 0,
                });
            }
        }
    }

    numbered.sort_by(|a, b| {
        b.end
            .cmp(&a.end)
            .then_with(|| b.start.cmp(&a.start))
            .then_with(|| b.line.unwrap_or(0).cmp(&a.line.unwrap_or(0)))
    });
    for (index, entry) in numbered.iter_mut().enumerate() {
        entry.index = (index + 1) as u32;
    }
    numbered
}

fn format_hhmm(minutes: i64) -> String {
    let minutes = minutes.clamp(0, 1440);
    if minutes == 1440 {
        "0000".to_string()
    } else {
        format!("{:02}{:02}", minutes / 60, minutes % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::day_span::adapter::{RowClock, SpanRow};

    fn timed(
        line: usize,
        start: i64,
        end: i64,
        open: bool,
        name: &str,
    ) -> SpanRow {
        SpanRow::timed(
            line,
            start,
            end,
            open,
            RowClock::Worked,
            Some(name.to_string()),
        )
    }

    #[test]
    fn catalog_numbers_pomodoros_and_gaps_newest_first() {
        let rows = [
            timed(2, 450, 480, false, "PLAN"),
            timed(3, 510, 540, false, "BUILD"),
        ];
        let catalog = legacy_catalog(&rows, 555);
        assert_eq!(
            catalog
                .iter()
                .map(|entry| entry.label())
                .collect::<Vec<_>>(),
            [
                "~1 BUILD 0830-0900",
                "~2 gap 0800-0830",
                "~3 PLAN 0730-0800",
            ]
        );
    }
}
