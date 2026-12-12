//! The Rotten Log of one task, as `bob periods brief` reports it.
//!
//! The header is found with the shared child classifier, so a sibling log,
//! a subtask, or a note that only mentions the words never counts. The
//! entries are display-only history: nothing here feeds freshness or decay.

use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};

use chrono::{NaiveDate, NaiveTime};

use crate::native::{
    capture::{
        line_spans, list_item_body, nearest_shallower_list_item_parent,
        parse_managed_task_log_marker, ManagedTaskLogKind,
    },
    markdown,
    note_tasks::{self, NoteTaskSettings},
    task_children::{
        classify_direct_children_by_filter, ManagedLogKind, TaskChildKind,
    },
    task_log_stamp::parse_task_log_stamp,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RottenEntry {
    date: NaiveDate,
    /// Midnight for a legacy date-only entry, as Log Recall ranks it.
    time: NaiveTime,
    reason: String,
}

/// Rotten Logs by note. A closed period asks about every task that was open
/// then, so each note is parsed once, on its first lookup.
pub(super) struct RottenLogs<'a> {
    buffers: &'a HashMap<String, String>,
    settings: NoteTaskSettings,
    notes: HashMap<&'a str, BTreeMap<usize, Vec<RottenEntry>>>,
}

impl<'a> RottenLogs<'a> {
    pub(super) fn new(
        buffers: &'a HashMap<String, String>,
        vault: &Path,
    ) -> Self {
        Self {
            buffers,
            settings: note_tasks::read_settings(vault),
            notes: HashMap::new(),
        }
    }

    /// The entries of the task on 1-based `line_number` of the note at
    /// `path`, in file order. `end` drops entries written after that day.
    pub(super) fn entries(
        &mut self,
        path: &str,
        line_number: usize,
        end: Option<NaiveDate>,
    ) -> Vec<&RottenEntry> {
        let Some((path, contents)) = self.buffers.get_key_value(path) else {
            return Vec::new();
        };
        self.notes
            .entry(path)
            .or_insert_with(|| note_entries(contents, &self.settings))
            .get(&line_number)
            .into_iter()
            .flatten()
            .filter(|entry| end.is_none_or(|end| entry.date <= end))
            .collect()
    }
}

/// The reason of the newest entry, `""` when there is none. Entries that
/// share a stamp go to the first in the file: the log is newest first.
pub(super) fn newest_reason(entries: &[&RottenEntry]) -> String {
    entries
        .iter()
        .rev()
        .max_by_key(|entry| (entry.date, entry.time))
        .map(|entry| entry.reason.clone())
        .unwrap_or_default()
}

/// Every Rotten Log in one note, keyed by its task's 1-based line.
fn note_entries(
    contents: &str,
    settings: &NoteTaskSettings,
) -> BTreeMap<usize, Vec<RottenEntry>> {
    let spans = line_spans(contents);
    let markers: Vec<usize> = spans
        .iter()
        .enumerate()
        .filter(|(_, span)| {
            parse_managed_task_log_marker(span.text)
                == Some(ManagedTaskLogKind::Rotten)
        })
        .map(|(line_index, _)| line_index)
        .collect();
    let mut logs = BTreeMap::new();
    if markers.is_empty() {
        return logs;
    }
    let logical: Vec<&str> = spans
        .iter()
        .map(|span| list_item_body(span.text).unwrap_or(span.text))
        .collect();
    let fenced = markdown::fenced_lines(&logical, 0..logical.len());
    for task in note_tasks::scan(contents, settings).tasks() {
        // Only the classifier decides whose header a marker line is; this
        // just keeps it off the many tasks with no marker in their block.
        if !markers.iter().any(|marker| {
            *marker > task.line_index && spans[*marker].end <= task.block_end
        }) {
            continue;
        }
        let entries: Vec<RottenEntry> = classify_direct_children_by_filter(
            contents,
            task,
            &settings.global_filter,
            &settings.gmail_folder,
        )
        .into_iter()
        .filter(|child| {
            child.kind == TaskChildKind::ManagedLog(ManagedLogKind::Rotten)
        })
        .flat_map(|header| {
            let (spans, fenced) = (&spans, &fenced);
            (header.line_index + 1..spans.len())
                .take_while(|row| spans[*row].end <= task.block_end)
                .filter(move |row| {
                    !fenced.contains(row)
                        && nearest_shallower_list_item_parent(spans, *row)
                            == Some(header.line_index)
                })
                .filter_map(|row| parse_entry(spans[row].text))
        })
        .collect();
        logs.insert(task.line_index + 1, entries);
    }
    logs
}

/// A `*YYYY-MM-DD[ HH:MM]* — reason` row. Any other stamp is not an entry.
fn parse_entry(line: &str) -> Option<RottenEntry> {
    let body = list_item_body(line)?;
    let (stamp, _) = body.strip_prefix('*')?.split_once('*')?;
    let (date, time) = parse_task_log_stamp(stamp)?;
    Some(RottenEntry {
        date,
        time: time.unwrap_or_default(),
        reason: super::brief::dated_entry_text(body)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(contents: &str, end: Option<&str>) -> Vec<RottenEntry> {
        let line_number = contents
            .lines()
            .position(|line| line.contains("^t1"))
            .expect("task line")
            + 1;
        let buffers =
            HashMap::from([("note.md".to_string(), contents.to_string())]);
        let end = end.map(|end| end.parse().expect("ISO date"));
        RottenLogs::new(&buffers, Path::new("/no-bob-vault"))
            .entries("note.md", line_number, end)
            .into_iter()
            .cloned()
            .collect()
    }

    fn newest(contents: &str, end: Option<&str>) -> String {
        newest_reason(&read(contents, end).iter().collect::<Vec<_>>())
    }

    fn reasons(entries: &[RottenEntry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.reason.as_str()).collect()
    }

    const TWO_KEEPS: &str = "\
- [ ] #task Fix it ^t1
\t- 🥀 **ROTTEN LOG**
\t\t- *2026-11-27 08:05* — newest · kept 2× in Next
\t\t- *2026-11-20* — oldest · kept 1× in Next
";

    #[test]
    fn newest_first_entries_report_the_newest_reason() {
        assert_eq!(reasons(&read(TWO_KEEPS, None)), ["newest", "oldest"]);
        assert_eq!(newest(TWO_KEEPS, None), "newest");
        assert_eq!(newest_reason(&[]), "");
    }

    #[test]
    fn sibling_logs_never_count() {
        for (header, entry) in [
            (
                "🗓️ **SCHEDULE LOG**",
                "*2026-11-28 09:00 · 2026-11-28 → 2026-12-01* — x",
            ),
            ("🗓️ **SCHEDULE LOG**", "*2026-11-28* — x"),
            ("🛠️ **WORK LOG**", "*2026-11-28 09:00* — x"),
            ("❌ **CANCEL LOG**", "*2026-11-28 09:00* — x"),
            ("📬 **REOPEN LOG**", "*2026-11-28 09:00* — x"),
        ] {
            let after = format!("{TWO_KEEPS}\t- {header}\n\t\t- {entry}\n");
            assert_eq!(
                reasons(&read(&after, None)),
                ["newest", "oldest"],
                "{header} after"
            );
            let before = TWO_KEEPS.replacen(
                '\n',
                &format!("\n\t- {header}\n\t\t- {entry}\n"),
                1,
            );
            assert_eq!(
                reasons(&read(&before, None)),
                ["newest", "oldest"],
                "{header} before"
            );
        }
    }

    #[test]
    fn other_tasks_and_authored_lines_never_count() {
        for rest in [
            // The next task, with its own log.
            "- [ ] #task Next ^t2\n\t- 🥀 **ROTTEN LOG**\n\t\t- *2026-11-28* — x\n",
            // A subtask, with its own log.
            "\t- [ ] #task Sub ^t2\n\t\t- 🥀 **ROTTEN LOG**\n\t\t\t- *2026-11-28* — x\n",
            // Notes that only mention the log, or hold a nested copy of it.
            "\t- copied from the ROTTEN LOG\n\t\t- *2026-11-28* — x\n",
            "\t- an old copy\n\t\t- 🥀 **ROTTEN LOG**\n\t\t\t- *2026-11-28* — x\n",
            // Detail under an entry, and an undated row.
            "\t\t\t- *2026-11-28* — x\n\t\t- no stamp here\n",
            // An example in a code fence.
            "\t- ```markdown\n\t- 🥀 **ROTTEN LOG**\n\t\t- *2026-11-28* — x\n\t- ```\n",
            "\t\t- ```markdown\n\t\t- *2026-11-28* — x\n\t\t- ```\n",
        ] {
            let contents = format!("{TWO_KEEPS}{rest}");
            assert_eq!(
                reasons(&read(&contents, None)),
                ["newest", "oldest"],
                "{rest}"
            );
        }
        let mention = "- [ ] #task Fix it ^t1\n\
                       \t- see the ROTTEN LOG\n\
                       \t\t- *2026-11-28* — x\n\
                       - [ ] #task Next ^t2\n\
                       \t- 🥀 **ROTTEN LOG**\n\
                       \t\t- *2026-11-28* — x\n";
        assert!(read(mention, None).is_empty());
    }

    #[test]
    fn the_end_drops_later_entries() {
        assert_eq!(reasons(&read(TWO_KEEPS, Some("2026-11-26"))), ["oldest"]);
        assert_eq!(newest(TWO_KEEPS, Some("2026-11-26")), "oldest");
        // The end day itself is inside the period, to its last minute.
        assert_eq!(read(TWO_KEEPS, Some("2026-11-27")).len(), 2);
        assert!(read(TWO_KEEPS, Some("2026-11-19")).is_empty());
    }

    #[test]
    fn the_newest_stamp_wins_whatever_the_file_order() {
        for (rows, expected) in [
            // Minutes decide within a day, and beat a date-only row.
            (["2026-11-27 08:05", "2026-11-27 21:40", "2026-11-27"], "b"),
            (["2026-11-27", "2026-11-26 23:59", "2026-11-27 08:05"], "c"),
            // Same stamp: the first in the file.
            (["2026-11-27", "2026-11-27", "2026-11-26"], "a"),
            (["2026-11-26", "2026-11-27 08:05", "2026-11-27 08:05"], "b"),
            // Stamps outside the two accepted forms are not entries.
            (["2026-11-28 9:05", "2026-11-28T09:05", "2026-11-27"], "c"),
        ] {
            let [a, b, c] = rows;
            let contents = format!(
                "- [ ] #task Fix it ^t1\n\
                 \t- 🥀 **ROTTEN LOG**\n\
                 \t\t- *{a}* — a\n\
                 \t\t- *{b}* — b\n\
                 \t\t- *{c}* — c\n"
            );
            assert_eq!(newest(&contents, None), expected);
        }
    }

    #[test]
    fn legacy_headers_and_indented_tasks_read_the_same() {
        let contents = TWO_KEEPS.replace("🥀 **ROTTEN LOG**", "**Rotten log**");
        assert_eq!(reasons(&read(&contents, None)), ["newest", "oldest"]);

        let nested = format!(
            "- [ ] #task Parent ^t0\n\t{}",
            TWO_KEEPS.trim_end().replace('\n', "\n\t")
        );
        assert_eq!(reasons(&read(&nested, None)), ["newest", "oldest"]);
    }
}
