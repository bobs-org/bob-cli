//! Pure writer for stamped Pomodoro Work Log groups.

use chrono::NaiveDateTime;

use super::capture::{
    dominant_indent_unit, first_direct_managed_log_line,
    leading_spaces_or_tabs_len, line_spans, list_marker_len,
    parse_managed_task_log_marker, ManagedTaskLogKind,
};
use super::markdown::MarkdownIndex;

const WORK_LOG_EMOJI: &str = "🛠️";
const INDENT_UNIT: &str = "\t";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkLogNode {
    pub(crate) marker: String,
    pub(crate) body_text: String,
    pub(crate) children: Vec<WorkLogNode>,
    /// 1-based day-note line this root was collected from, when known.
    /// Typed close entries use it to claim the stamped strings they produced.
    pub(crate) source_line: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkLogCursor {
    insert_line: usize,
    entry_indent: String,
    entry_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkLogWrite {
    pub(crate) contents: String,
    /// Stamped depth-one entry bodies, without their list prefix.
    pub(crate) entries: Vec<String>,
    /// Source line per entry, parallel to `entries`.
    pub(crate) entry_sources: Vec<Option<usize>>,
    pub(crate) next_cursor: WorkLogCursor,
}

pub(crate) fn work_log_stamp(now: NaiveDateTime) -> String {
    super::task_log_stamp::task_log_stamp(now)
}

pub(crate) fn write_work_log_group(
    contents: &str,
    task_line: usize,
    note_roots: &[WorkLogNode],
    stamp: &str,
    prior: Option<&WorkLogCursor>,
) -> Option<WorkLogWrite> {
    let spans = line_spans(contents);
    let lines = spans.iter().map(|line| line.text).collect::<Vec<_>>();
    let task_text = *lines.get(task_line)?;
    let task_indent = indentation(task_text);
    let markdown = MarkdownIndex::parse(contents);
    let task_end = child_block_end(&lines, &markdown, task_line);
    // One nesting step in this note's own style: two spaces or a tab, and a
    // tab only when the note has no indented line to infer from.
    let unit = dominant_indent_unit(&spans).unwrap_or(INDENT_UNIT);

    let (insert_line, entry_indent, entry_marker, marker_line) =
        if let Some(prior) = prior {
            (
                prior.insert_line,
                prior.entry_indent.clone(),
                prior.entry_marker.clone(),
                None,
            )
        } else if let Some(marker_index) =
            find_work_marker(&spans, &markdown, task_line, task_end)
        {
            let marker_indent = indentation(lines[marker_index]);
            let first_entry =
                first_direct_child(&spans, &markdown, marker_index, task_end);
            let (entry_indent, entry_marker) = first_entry
                .map(|index| {
                    (indentation(lines[index]), item_marker(lines[index]))
                })
                .unwrap_or_else(|| {
                    (format!("{marker_indent}{unit}"), "-".to_string())
                });
            (marker_index + 1, entry_indent, entry_marker, None)
        } else {
            let first_child =
                first_direct_child(&spans, &markdown, task_line, task_end);
            let (parent_indent, parent_marker) = first_child
                .map(|index| {
                    (indentation(lines[index]), item_marker(lines[index]))
                })
                .unwrap_or_else(|| {
                    (format!("{task_indent}{unit}"), "-".to_string())
                });
            // Keep an unclosed trailing fence intact by inserting the new
            // log group immediately before its opening marker.
            // An Agent Log stays the task's last child.
            let insert_at = first_direct_managed_log_line(
                &spans,
                &markdown,
                task_line,
                spans[task_end].end,
                Some(ManagedTaskLogKind::Agent),
            )
            .unwrap_or_else(|| {
                markdown
                    .lines
                    .get(task_end)
                    .and_then(|info| info.fence)
                    .filter(|&fi| markdown.fences[fi].close_line.is_none())
                    .map_or(task_end + 1, |fi| markdown.fences[fi].open_line)
            });
            (
                insert_at,
                format!("{parent_indent}{unit}"),
                "-".to_string(),
                Some(format!(
                "{parent_indent}{parent_marker} {WORK_LOG_EMOJI} **WORK LOG**"
            )),
            )
        };

    let mut entries = Vec::new();
    let mut entry_sources = Vec::new();
    let mut inserted = Vec::new();
    if let Some(marker) = marker_line {
        inserted.push(marker);
    }
    let style = EntryStyle {
        indent: &entry_indent,
        marker: &entry_marker,
        unit,
    };
    for node in note_roots {
        append_entry_node(
            node,
            &style,
            stamp,
            &mut entries,
            &mut entry_sources,
            &mut inserted,
        );
    }
    if entries.is_empty() {
        return None;
    }

    let next_cursor = WorkLogCursor {
        insert_line: insert_line + inserted.len(),
        entry_indent,
        entry_marker,
    };
    Some(WorkLogWrite {
        contents: insert_lines(contents, insert_line, &inserted),
        entries,
        entry_sources,
        next_cursor,
    })
}

/// How a group's depth-one entries are written: their indent and list
/// marker, plus the note's indent unit for each nested descendant.
struct EntryStyle<'a> {
    indent: &'a str,
    marker: &'a str,
    unit: &'a str,
}

fn append_entry_node(
    node: &WorkLogNode,
    style: &EntryStyle<'_>,
    stamp: &str,
    entries: &mut Vec<String>,
    entry_sources: &mut Vec<Option<usize>>,
    output: &mut Vec<String>,
) {
    let body = node.body_text.trim();
    if body.is_empty() {
        return;
    }
    let stamped = format!("*{stamp}* — {body}");
    output.push(format!("{}{} {stamped}", style.indent, style.marker));
    entries.push(stamped);
    entry_sources.push(node.source_line);
    append_descendants(&node.children, style.indent, style.unit, output);
}

fn append_descendants(
    nodes: &[WorkLogNode],
    parent_indent: &str,
    unit: &str,
    output: &mut Vec<String>,
) {
    if nodes.is_empty() {
        return;
    }
    let indent = format!("{parent_indent}{unit}");
    for node in nodes {
        let body = node.body_text.trim();
        if body.is_empty() {
            continue;
        }
        output.push(format!("{indent}{} {body}", node.marker));
        append_descendants(&node.children, &indent, unit, output);
    }
}

fn find_work_marker(
    spans: &[super::capture::LineSpan<'_>],
    markdown: &MarkdownIndex,
    task_line: usize,
    task_end: usize,
) -> Option<usize> {
    (task_line + 1..=task_end).find(|&index| {
        markdown
            .lines
            .get(index)
            .is_none_or(|info| info.fence.is_none())
            && parse_managed_task_log_marker(spans[index].text)
                == Some(ManagedTaskLogKind::Work)
            && nearest_shallower_list_item_outside_fences(
                spans, markdown, index,
            ) == Some(task_line)
    })
}

fn first_direct_child(
    spans: &[super::capture::LineSpan<'_>],
    markdown: &MarkdownIndex,
    parent: usize,
    block_end: usize,
) -> Option<usize> {
    (parent + 1..=block_end).find(|&index| {
        markdown
            .lines
            .get(index)
            .is_none_or(|info| info.fence.is_none())
            && !spans[index].text.trim().is_empty()
            && list_marker_len(
                &spans[index].text
                    [leading_spaces_or_tabs_len(spans[index].text)..],
            )
            .is_some()
            && nearest_shallower_list_item_outside_fences(
                spans, markdown, index,
            ) == Some(parent)
    })
}

fn nearest_shallower_list_item_outside_fences(
    lines: &[super::capture::LineSpan<'_>],
    markdown: &MarkdownIndex,
    child_index: usize,
) -> Option<usize> {
    if child_index == 0 {
        return None;
    }
    let child_indent = leading_spaces_or_tabs_len(lines[child_index].text);
    for index in (0..child_index).rev() {
        if markdown
            .lines
            .get(index)
            .is_some_and(|info| info.fence.is_some())
        {
            continue;
        }
        let text = lines[index].text;
        if text.trim().is_empty()
            || leading_spaces_or_tabs_len(text) >= child_indent
        {
            continue;
        }
        if list_marker_len(&text[leading_spaces_or_tabs_len(text)..]).is_some()
        {
            return Some(index);
        }
    }
    None
}

fn child_block_end(
    lines: &[&str],
    markdown: &MarkdownIndex,
    parent: usize,
) -> usize {
    let parent_indent = leading_spaces_or_tabs_len(lines[parent]);
    let mut end = parent;
    for index in parent + 1..lines.len() {
        if markdown
            .lines
            .get(index)
            .is_some_and(|info| info.fence.is_some())
        {
            end = index;
            continue;
        }
        let line = lines[index];
        if line.trim().is_empty() {
            let next_child = (index + 1..lines.len())
                .find(|&next| !lines[next].trim().is_empty())
                .is_some_and(|next| {
                    markdown
                        .lines
                        .get(next)
                        .is_some_and(|info| info.fence.is_some())
                        || leading_spaces_or_tabs_len(lines[next])
                            > parent_indent
                });
            if next_child {
                end = index;
                continue;
            }
            break;
        }
        if leading_spaces_or_tabs_len(line) <= parent_indent {
            break;
        }
        end = index;
    }
    end
}

fn indentation(line: &str) -> String {
    line[..leading_spaces_or_tabs_len(line)].to_string()
}

fn item_marker(line: &str) -> String {
    let start = leading_spaces_or_tabs_len(line);
    let rest = &line[start..];
    list_marker_len(rest)
        .map(|length| rest[..length].to_string())
        .unwrap_or_else(|| "-".to_string())
}

fn insert_lines(contents: &str, index: usize, added: &[String]) -> String {
    let mut lines = split_lines(contents);
    let index = index.min(lines.len());
    let final_newline = contents.ends_with('\n');
    let ending = if contents.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };

    let inserted = added
        .iter()
        .enumerate()
        .map(|(offset, line)| {
            let is_last_at_eof =
                index == lines.len() && offset + 1 == added.len();
            let line_ending = if is_last_at_eof && !final_newline {
                String::new()
            } else {
                ending.to_string()
            };
            (line.clone(), line_ending)
        })
        .collect::<Vec<_>>();

    if index == lines.len()
        && !final_newline
        && let Some((_, previous_ending)) = lines.last_mut()
    {
        *previous_ending = ending.to_string();
    }
    lines.splice(index..index, inserted);
    lines
        .into_iter()
        .map(|(line, ending)| format!("{line}{ending}"))
        .collect()
}

fn split_lines(contents: &str) -> Vec<(String, String)> {
    let mut lines = Vec::new();
    for segment in contents.split_inclusive('\n') {
        if let Some(line) = segment.strip_suffix("\r\n") {
            lines.push((line.to_string(), "\r\n".to_string()));
        } else if let Some(line) = segment.strip_suffix('\n') {
            lines.push((line.to_string(), "\n".to_string()));
        } else {
            lines.push((segment.to_string(), String::new()));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_log_stamp_uses_iso_minute_precision() {
        let cases = [
            ((2026, 11, 1, 14, 32, 59), "2026-11-01 14:32"),
            ((2026, 11, 1, 9, 5, 0), "2026-11-01 09:05"),
            ((2026, 12, 31, 23, 59, 59), "2026-12-31 23:59"),
            ((2027, 1, 1, 0, 0, 0), "2027-01-01 00:00"),
        ];

        for ((year, month, day, hour, minute, second), expected) in cases {
            let now = chrono::NaiveDate::from_ymd_opt(year, month, day)
                .expect("valid date")
                .and_hms_opt(hour, minute, second)
                .expect("valid time");
            assert_eq!(work_log_stamp(now), expected);
        }
    }

    fn node(body: &str) -> WorkLogNode {
        WorkLogNode {
            marker: "-".to_string(),
            body_text: body.to_string(),
            children: Vec::new(),
            source_line: None,
        }
    }

    #[test]
    fn appends_work_log_after_schedule_log_and_uses_task_indent_style() {
        let source = concat!(
            "- [/] #task Work ^work\n",
            "  * 🗓️ **SCHEDULE LOG**\n",
            "    * scheduled note\n",
        );
        let result = write_work_log_group(
            source,
            0,
            &[node("Did work")],
            "2026-09-28 09:37",
            None,
        )
        .expect("log write");
        assert_eq!(
            result.contents,
            concat!(
                "- [/] #task Work ^work\n",
                "  * 🗓️ **SCHEDULE LOG**\n",
                "    * scheduled note\n",
                "  * 🛠️ **WORK LOG**\n",
                "    - *2026-09-28 09:37* — Did work\n",
            )
        );
    }

    #[test]
    fn creates_work_log_after_rotten_log_and_leaves_rotten_untouched() {
        let source = concat!(
            "- [/] #task Work ^work\n",
            "\t- 🥀 **ROTTEN LOG**\n",
            "\t\t- *2026-10-16* — old reason · kept 2×\n",
        );
        let result = write_work_log_group(
            source,
            0,
            &[node("Did work")],
            "2026-09-28 09:37",
            None,
        )
        .expect("log write");
        assert_eq!(
            result.contents,
            concat!(
                "- [/] #task Work ^work\n",
                "\t- 🥀 **ROTTEN LOG**\n",
                "\t\t- *2026-10-16* — old reason · kept 2×\n",
                "\t- 🛠️ **WORK LOG**\n",
                "\t\t- *2026-09-28 09:37* — Did work\n",
            )
        );
    }

    #[test]
    fn prepends_under_existing_work_marker_and_inherits_entry_prefix() {
        let source = concat!(
            "- [/] #task Work ^work\n",
            "\t- 🛠️ **WORK LOG**\n",
            "\t\t* _2026-09-27_ — Previous\n",
        );
        let result = write_work_log_group(
            source,
            0,
            &[node("Current")],
            "2026-09-28 09:37",
            None,
        )
        .expect("log write");
        assert_eq!(
            result.contents,
            concat!(
                "- [/] #task Work ^work\n",
                "\t- 🛠️ **WORK LOG**\n",
                "\t\t* *2026-09-28 09:37* — Current\n",
                "\t\t* _2026-09-27_ — Previous\n",
            )
        );
    }

    #[test]
    fn empty_existing_marker_derives_child_indent_and_marker() {
        let source = "- [/] #task Work ^work\n\t- **WORK LOG:**\n";
        let result = write_work_log_group(
            source,
            0,
            &[node("Current")],
            "2026-09-28 09:37",
            None,
        )
        .expect("log write");
        assert!(result.contents.ends_with(
            "\t- **WORK LOG:**\n\t\t- *2026-09-28 09:37* — Current\n"
        ));
    }

    #[test]
    fn writes_same_target_groups_in_source_order_with_prior_cursor() {
        let source = "- [ ] #task Work ^work\n";
        let first = write_work_log_group(
            source,
            0,
            &[node("First")],
            "2026-09-28 09:37",
            None,
        )
        .expect("first group");
        let second = write_work_log_group(
            &first.contents,
            0,
            &[node("Second")],
            "2026-09-28 09:37",
            Some(&first.next_cursor),
        )
        .expect("second group");
        assert!(
            second.contents.find("First").unwrap()
                < second.contents.find("Second").unwrap()
        );
    }

    #[test]
    fn nested_space_tasks_step_one_note_unit_per_level() {
        let source = concat!(
            "- [ ] #task Parent ^parent\n",
            "  - [/] #task Childless ^childless\n",
            "  - [/] #task With child ^with-child\n",
            "    - a note\n",
        );
        let mut root = node("Did work");
        root.children = vec![node("detail")];
        let childless = write_work_log_group(
            source,
            1,
            std::slice::from_ref(&root),
            "2026-09-28 09:37",
            None,
        )
        .expect("childless write");
        assert!(childless.contents.contains(concat!(
            "  - [/] #task Childless ^childless\n",
            "    - 🛠️ **WORK LOG**\n",
            "      - *2026-09-28 09:37* — Did work\n",
            "        - detail\n",
        )));
        let with_child = write_work_log_group(
            source,
            2,
            std::slice::from_ref(&root),
            "2026-09-28 09:37",
            None,
        )
        .expect("with-child write");
        assert!(with_child.contents.ends_with(concat!(
            "    - a note\n",
            "    - 🛠️ **WORK LOG**\n",
            "      - *2026-09-28 09:37* — Did work\n",
            "        - detail\n",
        )));
    }

    #[test]
    fn preserves_crlf_and_missing_final_newline() {
        let source = "- [ ] #task Work ^work\r\n";
        let result = write_work_log_group(
            source,
            0,
            &[node("Did work")],
            "2026-09-28 09:37",
            None,
        )
        .expect("log write");
        assert!(result.contents.contains("\r\n\t- 🛠️ **WORK LOG**\r\n"));
        assert!(result
            .contents
            .ends_with("*2026-09-28 09:37* — Did work\r\n"));

        let source = "- [ ] #task Work ^work";
        let result = write_work_log_group(
            source,
            0,
            &[node("Did work")],
            "2026-09-28 09:37",
            None,
        )
        .expect("log write");
        assert!(!result.contents.ends_with('\n'));
    }

    #[test]
    fn work_log_ignores_fake_markers_and_skips_fenced_blocks() {
        let source = concat!(
            "- [/] #task Deploy ^dep\n",
            "  ```sase\n",
            "  - 🛠️ **WORK LOG**\n",
            "    - *2026-09-01 00:00* — decoy inside recipe\n",
            "echo unindented body inside indented fence\n",
            "  ```\n",
        );
        let result = write_work_log_group(
            source,
            0,
            &[node("Real update")],
            "2026-09-28 09:37",
            None,
        )
        .expect("log write");
        assert_eq!(
            result.contents,
            concat!(
                "- [/] #task Deploy ^dep\n",
                "  ```sase\n",
                "  - 🛠️ **WORK LOG**\n",
                "    - *2026-09-01 00:00* — decoy inside recipe\n",
                "echo unindented body inside indented fence\n",
                "  ```\n",
                "  - 🛠️ **WORK LOG**\n",
                "    - *2026-09-28 09:37* — Real update\n",
            )
        );
    }

    #[test]
    fn a_new_work_log_goes_above_the_agent_log() {
        let agent_log = concat!(
            "\t- 🤖 **AGENT LOG**\n",
            "\t\t- *2026-12-28 13:08* — ✓ Done · [[agents/2026/demo-1|demo-1]]\n",
            "\t\t\t```sase\n",
            "\t\t\t#plan\n",
            "\t\t\t```\n",
        );
        let result = write_work_log_group(
            &format!("- [/] #task Deploy ^dep\n\t- a note\n{agent_log}"),
            0,
            &[node("Real update")],
            "2026-12-28 14:00",
            None,
        )
        .expect("log write");
        assert_eq!(
            result.contents,
            format!(
                "- [/] #task Deploy ^dep\n\t- a note\n\
                 \t- 🛠️ **WORK LOG**\n\t\t- *2026-12-28 14:00* — Real update\n\
                 {agent_log}"
            )
        );
    }
}
