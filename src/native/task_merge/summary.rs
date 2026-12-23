//! Bob's wording for a whole merge line, shared by `bob task merge` and
//! capture.

use super::types::{MergeOutcome, MergeRecord};

/// What the merge did or would do, up to the destination's name: `merged 2
/// tasks into`, `would link 1 reading in`.
pub(crate) fn headline(records: &[MergeRecord], dry_run: bool) -> String {
    let (tasks, readings) = counts(records);
    let (merge, link) = if dry_run {
        ("would merge", "would link")
    } else {
        ("merged", "linked")
    };
    if readings == 0 {
        return format!("{merge} {} into", noun(tasks, "task"));
    }
    let linked = noun(readings, "reading");
    if tasks > 0 {
        let link = link.strip_prefix("would ").unwrap_or(link);
        return format!(
            "{merge} {} and {link} {linked} into",
            noun(tasks, "task")
        );
    }
    let nothing_to_write = records
        .iter()
        .all(|record| record.outcome == MergeOutcome::Unchanged);
    if nothing_to_write {
        "already linked in".to_string()
    } else {
        format!("{link} {linked} in")
    }
}

/// The sources by kind: `2 tasks`, `1 reading`, or `1 task, 1 reading`.
pub(crate) fn source_counts(records: &[MergeRecord]) -> String {
    match counts(records) {
        (tasks, 0) => noun(tasks, "task"),
        (0, readings) => noun(readings, "reading"),
        (tasks, readings) => {
            format!("{}, {}", noun(tasks, "task"), noun(readings, "reading"))
        }
    }
}

fn counts(records: &[MergeRecord]) -> (usize, usize) {
    let readings = records.iter().filter(|record| record.is_reading).count();
    (records.len() - readings, readings)
}

fn noun(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}
