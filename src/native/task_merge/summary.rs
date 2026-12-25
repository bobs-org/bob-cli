//! Bob's wording for a whole merge line, shared by `bob task merge` and
//! capture.

use serde::Serialize;

use super::{
    plan::target_display,
    types::{MergeOutcome, MergeRecord},
};

/// What a `>` line does, in words a client shows as they are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TransferCopy {
    /// The button: `Merge` or `Link`.
    pub(crate) action: &'static str,
    /// The headline before the capture: `Merge 1 task into 📓 Lab › Ideas`.
    pub(crate) preview: String,
    /// The headline after it: `Merged 1 task into 📓 Lab › Ideas`.
    pub(crate) committed: String,
    /// The headline when an earlier run already did all of it.
    pub(crate) unchanged: String,
}

/// The copy for a merge that `Merge N tasks into “T”` would not describe: the
/// destination holds no tasks, or a source is a reading. `None` for the rest.
pub(crate) fn transfer_copy(records: &[MergeRecord]) -> Option<TransferCopy> {
    let target = &records.first()?.target;
    let (_, readings) = counts(records);
    (target.note_kind.is_some() || readings > 0)
        .then(|| merge_copy(records))
        .flatten()
}

/// One sentence for what a merge did, or would do, into any destination.
/// Sources that an earlier run already merged count only when there is
/// nothing else to say. `None` without sources.
pub(super) fn merge_summary(
    records: &[MergeRecord],
    dry_run: bool,
) -> Option<String> {
    let written = records
        .iter()
        .filter(|record| record.outcome != MergeOutcome::Unchanged)
        .cloned()
        .collect::<Vec<_>>();
    match merge_copy(&written) {
        Some(copy) if dry_run => Some(copy.preview),
        Some(copy) => Some(copy.committed),
        None => merge_copy(records).map(|copy| copy.unchanged),
    }
}

/// The copy for any merge. A task is named by its title in quotes, and a
/// section of an area or project by its note.
fn merge_copy(records: &[MergeRecord]) -> Option<TransferCopy> {
    let target = &records.first()?.target;
    let (tasks, readings) = counts(records);
    let place = if target.note_kind.is_some() {
        target_display(target)
    } else if target.kind == "section" {
        let note = target.path.file_stem().unwrap_or_default();
        format!("{} › {}", note.to_string_lossy(), target_display(target))
    } else {
        let title = target_display(target);
        match &target.drawer {
            Some(drawer) => format!("“{title}” › {drawer}"),
            None => format!("“{title}”"),
        }
    };
    let headline = |merge: &str, link: &str| {
        let merged = format!("{merge} {}", noun(tasks, "task"));
        let linked = format!("{link} {}", noun(readings, "reading"));
        match (tasks, readings) {
            (_, 0) => format!("{merged} into {place}"),
            (0, _) => capitalize_first(&format!("{linked} in {place}")),
            _ => format!("{merged} and {linked} into {place}"),
        }
    };
    let done = match (tasks, readings) {
        (_, 0) => "merged into",
        (0, _) => "linked in",
        _ => "merged and linked in",
    };
    Some(TransferCopy {
        action: if tasks > 0 { "Merge" } else { "Link" },
        preview: headline("Merge", "link"),
        committed: headline("Merged", "linked"),
        unchanged: format!("Already {done} {place}"),
    })
}

/// Where a source is and what becomes of it:
/// `dev.md:8 · Ready → Cancelled · 2 notes copied`.
pub(crate) fn source_detail(record: &MergeRecord) -> String {
    let source = &record.source;
    let fate = match record.outcome {
        MergeOutcome::Merged => {
            let notes = match record.moved_notes {
                0 => "title only".to_string(),
                count => format!("{} copied", noun(count, "note")),
            };
            let was = record.previous_status_name.as_deref().unwrap_or("Open");
            format!("{was} → Cancelled · {notes}")
        }
        MergeOutcome::Linked => {
            format!("stays {}", record.status_name.as_deref().unwrap_or("open"))
        }
        MergeOutcome::Unchanged if record.is_reading => {
            "already linked".to_string()
        }
        MergeOutcome::Unchanged => "already merged".to_string(),
        MergeOutcome::AlreadyClosed => "already closed".to_string(),
    };
    format!("{}:{} · {fate}", source.path.display(), source.line)
}

pub(super) fn capitalize_first(text: &str) -> String {
    let mut characters = text.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}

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
