//! Shared chronological placement for completed Pomodoro rows.
//!
//! Extracted from `gcal::plan::closed_insert_at` so `bob gcal sync` and
//! `bob capture x=` record share one rule: after the last completed row
//! whose start is <= the new start, otherwise before the first completed
//! row, otherwise before the first open row, otherwise at the section
//! start. Complete blocks stay before open ones.

use super::{
    capture::line_spans,
    capture_pomodoros::{self, PomodoroEntry, PomodoroState},
    pomodoro::pomodoros_section_range,
};

use std::{collections::BTreeMap, ops::Range};

/// Where to insert a completed block: before `index` (0-based) or after
/// `index` (0-based headline line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LedgerInsert {
    Before(usize),
    After(usize),
}

/// One completed Pomodoro row moved by [`sort_closed_pomodoros`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SortedPomodoro {
    pub(crate) name: String,
    pub(crate) span: String,
}

/// Result of sorting completed Pomodoro rows. `line_map` is a complete,
/// zero-based old-to-new permutation over every physical line in the note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClosedSort {
    pub(crate) contents: String,
    pub(crate) changed: bool,
    pub(crate) line_map: BTreeMap<usize, usize>,
    pub(crate) moved: Vec<SortedPomodoro>,
}

struct SortableBlock {
    entry: PomodoroEntry,
    lines: Range<usize>,
    start_minute: u16,
    slot: usize,
}

/// Sort only completed, timed Pomodoro blocks inside the real `## Pomodoros`
/// section of a note. Other lines keep their relative slots; each block moves
/// verbatim with its children and line endings.
pub(crate) fn sort_closed_pomodoros(contents: &str) -> ClosedSort {
    let spans = line_spans(contents);
    let line_text: Vec<&str> = spans.iter().map(|line| line.text).collect();
    let identity = || {
        (0..spans.len())
            .map(|line| (line, line))
            .collect::<BTreeMap<_, _>>()
    };
    let Some(section) = pomodoros_section_range(&line_text) else {
        return ClosedSort {
            contents: contents.to_string(),
            changed: false,
            line_map: identity(),
            moved: Vec::new(),
        };
    };

    let scan = capture_pomodoros::scan(contents);
    let mut blocks = Vec::new();
    for entry in scan.entries {
        if entry.state != PomodoroState::Completed {
            continue;
        }
        let Some(range) = entry.time_range.as_deref() else {
            continue;
        };
        let Some((start, _)) = range.split_once('-') else {
            continue;
        };
        let Some(start_minute) = parse_hhmm(start) else {
            continue;
        };
        let start_line = entry.line.saturating_sub(1);
        if start_line < section.start || start_line >= section.end {
            continue;
        }
        let end_line =
            crate::native::capture_task_toggle::child_block_end_line(
                &spans, start_line,
            )
            .saturating_add(1)
            .min(section.end);
        if end_line <= start_line {
            continue;
        }
        let slot = blocks.len();
        blocks.push(SortableBlock {
            entry,
            lines: start_line..end_line,
            start_minute,
            slot,
        });
    }
    if blocks.len() < 2 {
        return ClosedSort {
            contents: contents.to_string(),
            changed: false,
            line_map: identity(),
            moved: Vec::new(),
        };
    }

    let mut source_for_slot: Vec<usize> = (0..blocks.len()).collect();
    source_for_slot.sort_by_key(|index| {
        (blocks[*index].start_minute, blocks[*index].slot)
    });

    let segments = contents
        .split_inclusive('\n')
        .map(str::to_string)
        .collect::<Vec<_>>();
    if segments.len() != spans.len() {
        return ClosedSort {
            contents: contents.to_string(),
            changed: false,
            line_map: identity(),
            moved: Vec::new(),
        };
    }

    let mut output_segments = Vec::with_capacity(segments.len());
    let mut line_map = BTreeMap::new();
    let mut moved = Vec::new();
    let mut block_by_start = BTreeMap::new();
    for (index, block) in blocks.iter().enumerate() {
        block_by_start.insert(block.lines.start, index);
    }
    let mut old_line = 0;
    while old_line < segments.len() {
        if let Some(&slot) = block_by_start.get(&old_line) {
            let source_index = source_for_slot[slot];
            let source = &blocks[source_index];
            if source_index != slot {
                moved.push(SortedPomodoro {
                    name: source
                        .entry
                        .name
                        .clone()
                        .unwrap_or_else(|| "(unnamed)".to_string()),
                    span: source.entry.time_range.clone().unwrap_or_default(),
                });
            }
            for source_line in source.lines.clone() {
                let new_line = output_segments.len();
                line_map.insert(source_line, new_line);
                output_segments.push(segments[source_line].clone());
            }
            old_line = blocks[slot].lines.end;
        } else {
            let new_line = output_segments.len();
            line_map.insert(old_line, new_line);
            output_segments.push(segments[old_line].clone());
            old_line += 1;
        }
    }

    let separator = if contents.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let nonfinal_len = output_segments.len().saturating_sub(1);
    for segment in output_segments.iter_mut().take(nonfinal_len) {
        if !segment.ends_with('\n') {
            segment.push_str(separator);
        }
    }
    let mut updated = output_segments.concat();
    if contents.ends_with('\n') {
        if !updated.ends_with('\n') {
            if contents.ends_with("\r\n") {
                updated.push_str("\r\n");
            } else {
                updated.push('\n');
            }
        }
    } else if let Some(without_crlf) = updated.strip_suffix("\r\n") {
        updated = without_crlf.to_string();
    } else if let Some(without_lf) = updated.strip_suffix('\n') {
        updated = without_lf.to_string();
    }
    if updated == contents {
        return ClosedSort {
            contents: contents.to_string(),
            changed: false,
            line_map: identity(),
            moved: Vec::new(),
        };
    }
    ClosedSort {
        contents: updated,
        changed: true,
        line_map,
        moved,
    }
}

/// Shared chronological insertion point for a completed row starting at
/// `cluster_start` (minutes since midnight, unwrapped, e.g. 1440 for a
/// midnight end).
pub(crate) fn closed_insert_at(
    contents: &str,
    cluster_start: i32,
) -> LedgerInsert {
    let scan = capture_pomodoros::scan(contents);
    let lines = line_spans(contents);
    let line_text: Vec<&str> = lines.iter().map(|line| line.text).collect();
    let section =
        pomodoros_section_range(&line_text).expect("Pomodoros section exists");
    let completed: Vec<&PomodoroEntry> = scan
        .entries
        .iter()
        .filter(|entry| entry.state == PomodoroState::Completed)
        .collect();
    if let Some(last) = completed
        .iter()
        .rev()
        .find(|entry| entry_start_min(entry) <= cluster_start)
    {
        let end = crate::native::capture_task_toggle::child_block_end_line(
            &lines,
            last.line - 1,
        );
        return LedgerInsert::After(end);
    }
    if let Some(first) = completed.first() {
        return LedgerInsert::Before(first.line - 1);
    }
    if let Some(first_open) = scan
        .entries
        .iter()
        .find(|entry| entry.state == PomodoroState::Open)
    {
        return LedgerInsert::Before(first_open.line - 1);
    }
    LedgerInsert::Before(section.start)
}

fn entry_start_min(entry: &PomodoroEntry) -> i32 {
    entry
        .time_range
        .as_deref()
        .and_then(|range| range.split_once('-'))
        .and_then(|(start, _)| parse_hhmm(start).map(i32::from))
        .unwrap_or(0)
}

fn parse_hhmm(value: &str) -> Option<u16> {
    if value.len() != 4 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let hour: u16 = value[..2].parse().ok()?;
    let minute: u16 = value[2..].parse().ok()?;
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_complete_blocks_and_maps_every_line() {
        let before = concat!(
            "## Pomodoros\n",
            "- [x] (**0830-0845** [off:: 15m]) — MEET\n",
            "  - 🍅 ~~[[#^meet]]~~\n",
            "- [x] (**0755-0820** [t:: 25m]) — READ\n",
            "  - note\n",
            "    - nested\n",
            "- [ ] (**0900-0915** [t:: 15m]) — WRITE\n",
        );
        let sorted = sort_closed_pomodoros(before);
        assert_eq!(
            sorted.contents,
            concat!(
                "## Pomodoros\n",
                "- [x] (**0755-0820** [t:: 25m]) — READ\n",
                "  - note\n",
                "    - nested\n",
                "- [x] (**0830-0845** [off:: 15m]) — MEET\n",
                "  - 🍅 ~~[[#^meet]]~~\n",
                "- [ ] (**0900-0915** [t:: 15m]) — WRITE\n",
            )
        );
        assert_eq!(sorted.moved.len(), 2);
        assert_eq!(sorted.moved[0].name, "READ");
        assert_eq!(sorted.moved[0].span, "0755-0820");
        assert_eq!(sorted.moved[1].name, "MEET");
        assert_eq!(sorted.line_map.len(), before.lines().count());
        assert_eq!(sorted.line_map[&3], 1);
        assert_eq!(sorted.line_map[&4], 2);
        assert_eq!(sorted.line_map[&5], 3);
        assert_eq!(sorted.line_map[&1], 4);
        assert_eq!(sorted.line_map[&2], 5);
        assert_eq!(sorted.line_map[&6], 6);
        assert!(sorted.changed);
    }

    #[test]
    fn sorted_rows_and_equal_start_ties_are_stable() {
        let sorted = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0810** [t:: 10m]) — FIRST\n",
            "- [x] (**0800-0820** [t:: 20m]) — SECOND\n",
        );
        let unchanged = sort_closed_pomodoros(sorted);
        assert!(!unchanged.changed);
        assert_eq!(unchanged.contents, sorted);
        assert!(unchanged.moved.is_empty());
        assert_eq!(
            unchanged.line_map,
            BTreeMap::from([(0, 0), (1, 1), (2, 2)])
        );

        let tie = concat!(
            "## Pomodoros\n",
            "- [x] (**0900-0910** [t:: 10m]) — FIRST\n",
            "- [x] (**0800-0810** [t:: 10m]) — EARLY\n",
            "- [x] (**0900-0920** [t:: 20m]) — SECOND\n",
        );
        let result = sort_closed_pomodoros(tie);
        assert!(result
            .contents
            .contains("FIRST\n- [x] (**0900-0920** [t:: 20m]) — SECOND"));
    }

    #[test]
    fn other_rows_keep_their_slots_and_interstitial_lines_keep_order() {
        let before = concat!(
            "## Pomodoros\n",
            "- [x] (**1000-1010** [t:: 10m]) — LATE\n",
            "prose stays in its slot\n",
            "- [ ] (**0900-0910** [t:: 10m]) — OPEN\n",
            "\n",
            "- [x] untimed — UNTYPED\n",
            "- [-] (**0900-0910** [t:: 10m]) — CANCELED\n",
            "- [ ] () — WRITE\n",
            "- [x] (**0800-0810** [t:: 10m]) — EARLY\n",
            "after last slot\n",
        );
        let result = sort_closed_pomodoros(before);
        assert!(result.changed);
        let lines = result.contents.lines().collect::<Vec<_>>();
        assert_eq!(lines[1], "- [x] (**0800-0810** [t:: 10m]) — EARLY");
        assert_eq!(lines[3], "- [ ] (**0900-0910** [t:: 10m]) — OPEN");
        assert_eq!(lines[5], "- [x] untimed — UNTYPED");
        assert_eq!(lines[6], "- [-] (**0900-0910** [t:: 10m]) — CANCELED");
        assert_eq!(lines[7], "- [ ] () — WRITE");
        assert_eq!(lines.last(), Some(&"after last slot"));
    }

    #[test]
    fn blank_lines_stay_as_slots_and_crlf_and_eof_bytes_are_preserved() {
        let before = "## Pomodoros\r\n- [x] (**1000-1010** [t:: 10m]) — LATE\r\n\r\n- [x] (**0800-0810** [t:: 10m]) — EARLY";
        let result = sort_closed_pomodoros(before);
        assert_eq!(
            result.contents,
            "## Pomodoros\r\n- [x] (**0800-0810** [t:: 10m]) — EARLY\r\n\r\n- [x] (**1000-1010** [t:: 10m]) — LATE"
        );
        assert!(!result.contents.ends_with('\n'));
        assert_eq!(result.line_map.len(), 4);
    }

    #[test]
    fn fenced_examples_and_notes_without_the_section_are_unchanged() {
        let fenced = concat!(
            "## Pomodoros\n",
            "```md\n",
            "- [x] (**1000-1010** [t:: 10m]) — LATE\n",
            "- [x] (**0800-0810** [t:: 10m]) — EARLY\n",
            "```\n",
        );
        assert!(!sort_closed_pomodoros(fenced).changed);
        let other = "# Note\n- [x] (**1000-1010** [t:: 10m]) — LATE\n";
        let result = sort_closed_pomodoros(other);
        assert!(!result.changed);
        assert_eq!(result.contents, other);
    }
}
