//! Pure preparation for a one-day forced sync reset.

use std::collections::BTreeMap;

use chrono::NaiveDate;

use super::{
    journal::{occurrence_key, OccurrenceState},
    lifecycle::{line_root, split_row_spans},
    plan::{self, PlannedOccurrence},
};
use crate::native::event_task;

type Journal = BTreeMap<(String, String), OccurrenceState>;

/// The journal state before and after resetting one day. `previous` lets the
/// planner restore missing rows under their old block IDs; `journal` contains
/// present snapshot rows plus departed rows still in the note, with span and
/// root baselines rebased to the current note so the ordinary three-way update
/// applies Google's values and the lifecycle pass sees departed rows.
#[derive(Debug, Clone)]
pub(crate) struct DayReset {
    pub day: String,
    pub previous: Journal,
    pub journal: Journal,
    pub had_state: bool,
}

/// Forget one day's links, tombstones, and once-only flags while retaining
/// journaled rows that are still present in the note. Present snapshot rows
/// are kept for the ordinary three-way update; departed rows (no occurrence
/// in this run's snapshot) are kept too so `resolve_absent` and the lifecycle
/// pass see them. Rows whose line is gone stay dropped, as today.
pub(crate) fn prepare(
    contents: &str,
    day: &str,
    original: &Journal,
    occurrences: &[PlannedOccurrence],
) -> DayReset {
    let previous: Journal = original
        .iter()
        .filter(|((_, row_day), _)| row_day == day)
        .map(|(key, state)| (key.clone(), state.clone()))
        .collect();
    let had_state = !previous.is_empty();
    let mut journal = original.clone();
    journal.retain(|(_, row_day), _| row_day != day);

    let lines: Vec<String> = contents.lines().map(str::to_string).collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let events = event_task::events_section_range(&refs);
    let note_day = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok();

    for (key, state) in &previous {
        let Some(old_row) = state.row.as_ref() else {
            continue;
        };
        let occurrence = occurrences.iter().find(|occurrence| {
            occurrence_key(&occurrence.calendar_id, &occurrence.event_id)
                == key.0
        });
        let (is_task, url, text_match) = match occurrence {
            Some(occurrence) => {
                let text_match = (!occurrence.task
                    && occurrence.html_link.is_none())
                .then(|| {
                    plan::render_occurrence(
                        occurrence,
                        "",
                        note_day.unwrap_or(NaiveDate::MIN),
                    )
                });
                (occurrence.task, occurrence.html_link.as_deref(), text_match)
            }
            None => {
                // Departed row: no occurrence in this run's snapshot.
                // Match like the ordinary lifecycle does: journaled block
                // ID, journaled URL, and task flag. URL-less context rows
                // stay unmatched, the same limit the lifecycle has today.
                (old_row.row_kind == "task", old_row.url.as_deref(), None)
            }
        };
        let Some(line_index) = plan::find_row_line(
            &lines,
            events.clone(),
            &old_row.block_id,
            url,
            is_task,
            text_match.as_deref(),
        ) else {
            continue;
        };

        let line = &lines[line_index];
        let mut row = old_row.clone();
        let current_id = plan::trailing_block_id(line);
        if !current_id.is_empty() {
            row.block_id = current_id;
        }
        if let Some(spans) = split_row_spans(line) {
            row.spans = spans.hashes();
            row.root = line_root(line);
        }
        journal.insert(
            key.clone(),
            OccurrenceState {
                row: Some(row),
                ..OccurrenceState::default()
            },
        );
    }

    DayReset {
        day: day.to_string(),
        previous,
        journal,
        had_state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, HashSet};

    use chrono::{FixedOffset, TimeZone};

    use super::super::journal::{DescriptionState, RowRecord};

    fn row_record(block_id: &str, url: Option<&str>, kind: &str) -> RowRecord {
        let ts = FixedOffset::east_opt(0)
            .expect("offset")
            .with_ymd_and_hms(2026, 10, 30, 12, 0, 0)
            .single()
            .expect("ts");
        RowRecord {
            block_id: block_id.to_string(),
            row_kind: kind.to_string(),
            spans: BTreeMap::new(),
            root: None,
            source: None,
            series_id: None,
            url: url.map(str::to_string),
            description: DescriptionState::Absent,
            note: None,
            unacked: false,
            ts,
            host: "test".to_string(),
            path: "2026/20261030.md".to_string(),
        }
    }

    fn state_with_row(row: RowRecord) -> OccurrenceState {
        OccurrenceState {
            row: Some(row),
            link: false,
            gone: false,
            gone_at: None,
            gone_reason: None,
            flags: HashSet::new(),
        }
    }

    #[test]
    fn departed_but_present_row_is_kept() {
        let contents = "# Day\n\n## Events\n\n- [*] #task **1830-1900** Dentist [📅](https://cal.example/dentist) [root:: body] ^dentist\n\n## Pomodoros\n";
        let key = (
            occurrence_key("primary", "dentist"),
            "2026-10-30".to_string(),
        );
        let mut original = Journal::new();
        original.insert(
            key.clone(),
            state_with_row(row_record(
                "dentist",
                Some("https://cal.example/dentist"),
                "task",
            )),
        );
        let reset = prepare(contents, "2026-10-30", &original, &[]);
        assert!(reset.had_state);
        let kept = reset.journal.get(&key).expect("departed row kept");
        let row = kept.row.as_ref().expect("row");
        assert_eq!(row.block_id, "dentist");
        // Rebased to the live line.
        assert!(!row.spans.is_empty());
    }

    #[test]
    fn departed_and_gone_row_stays_dropped() {
        let contents = "# Day\n\n## Events\n\n## Pomodoros\n";
        let key = (
            occurrence_key("primary", "dentist"),
            "2026-10-30".to_string(),
        );
        let mut original = Journal::new();
        original.insert(
            key.clone(),
            state_with_row(row_record(
                "dentist",
                Some("https://cal.example/dentist"),
                "task",
            )),
        );
        let reset = prepare(contents, "2026-10-30", &original, &[]);
        assert!(reset.had_state);
        assert!(!reset.journal.contains_key(&key), "gone line stays dropped");
    }
}
