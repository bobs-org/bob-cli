//! The task line as the words of a requirement or a note.

use std::ops::Range;

use super::types::{DroppedKind, DroppedPart};
use crate::native::{
    capture::list_item_body,
    collect_done::trailing_block_id_in_line,
    daily_headline::markdown_link_span,
    note_tasks::NoteTask,
    task_dependencies::{inline_code_spans, opened_wikilink_spans},
    task_fields::{all_inline_fields, InlineField},
};

/// Fields a task may also carry in parentheses. Any other `(key:: value)` is
/// prose, because Dataview shows its value inline.
const TASK_FIELDS: &[&str] = &[
    "priority",
    "scheduled",
    "due",
    "start",
    "type",
    "theme",
    "fresh",
    "keeps",
    "unblocked",
    "created",
    "created_at",
    "completion",
    "cancelled",
    "closed_at",
    "id",
];

/// What is left of a task line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TaskWords {
    pub(super) title: String,
    pub(super) dropped: Vec<DroppedPart>,
}

/// The words of `line`: everything after the checkbox but the task tag, the
/// inline fields, and the trailing `^id`. Inline code keeps its bytes.
pub(super) fn task_words(
    line: &str,
    task: &NoteTask,
    global_filter: &str,
) -> TaskWords {
    let body = list_item_body(line).map_or(line, after_checkbox);
    let body = without_trailing_id(body);
    let mut protected = inline_code_spans(body);
    protected.extend(
        opened_wikilink_spans(body)
            .into_iter()
            .map(|s| s.open..s.end),
    );
    protected.extend(body.match_indices('[').filter_map(|(start, _)| {
        markdown_link_span(body, start).map(|(_, end)| start..end)
    }));
    let fields: Vec<InlineField> = all_inline_fields(body)
        .into_iter()
        .filter(|field| is_task_field(body, field, &protected))
        .collect();
    let mut dropped: Vec<DroppedPart> =
        fields.iter().filter_map(dropped_field).collect();
    if task.status_symbol != ' ' {
        dropped.push(DroppedPart {
            kind: DroppedKind::Lane,
            name: "status".to_string(),
            value: task.status_name.clone(),
        });
    }
    dropped.sort_by_key(|part| part.kind);

    let mut cuts: Vec<Range<usize>> = fields
        .iter()
        .map(|field| spaces_before(body, field.start)..field.end)
        .chain(filter_cuts(body, global_filter, &protected))
        .collect();
    cuts.sort_by_key(|cut| cut.start);
    let mut title = String::with_capacity(body.len());
    let mut kept_to = 0;
    for cut in cuts {
        title.push_str(&body[kept_to..cut.start.max(kept_to)]);
        kept_to = kept_to.max(cut.end);
    }
    title.push_str(&body[kept_to..]);
    TaskWords {
        title: title.trim().to_string(),
        dropped,
    }
}

/// `[ ] text` without its checkbox.
fn after_checkbox(body: &str) -> &str {
    let mut rest = body.chars();
    match (rest.next(), rest.next(), rest.next()) {
        (Some('['), Some(_), Some(']')) => rest.as_str(),
        _ => body,
    }
}

fn without_trailing_id(body: &str) -> &str {
    let body = body.trim_end();
    trailing_block_id_in_line(body)
        .and_then(|id| body.strip_suffix(&format!("^{id}")))
        .unwrap_or(body)
}

fn is_task_field(
    body: &str,
    field: &InlineField,
    code: &[Range<usize>],
) -> bool {
    if code.iter().any(|span| span.contains(&field.start)) {
        return false;
    }
    if body[field.start..].starts_with('(') {
        return TASK_FIELDS.contains(&field.key.as_str());
    }
    // `[[a:: b]]` is a link to a note with an odd name.
    !body[..field.start].ends_with('[')
}

/// How a field is reported. When and as what the task was made says nothing
/// the reader has to weigh, so those fields go without a line of their own.
fn dropped_field(field: &InlineField) -> Option<DroppedPart> {
    let kind = match field.key.as_str() {
        "created" | "created_at" | "id" => return None,
        "priority" => DroppedKind::Priority,
        "scheduled" | "due" | "start" => DroppedKind::Schedule,
        "type" | "theme" => DroppedKind::Type,
        "fresh" | "keeps" | "unblocked" => DroppedKind::Freshness,
        _ => DroppedKind::Field,
    };
    Some(DroppedPart {
        kind,
        name: field.key.clone(),
        value: field.value.clone(),
    })
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t')
}

fn spaces_before(body: &str, at: usize) -> usize {
    at - body.as_bytes()[..at]
        .iter()
        .rev()
        .take_while(|byte| is_space(**byte))
        .count()
}

/// Each whole `#task` token with the space after it.
fn filter_cuts(
    body: &str,
    global_filter: &str,
    code: &[Range<usize>],
) -> Vec<Range<usize>> {
    if global_filter.is_empty() {
        return Vec::new();
    }
    let bytes = body.as_bytes();
    body.match_indices(global_filter)
        .map(|(start, token)| start..start + token.len())
        .filter(|token| !code.iter().any(|span| span.contains(&token.start)))
        .filter(|token| token.start == 0 || is_space(bytes[token.start - 1]))
        .filter(|token| bytes.get(token.end).is_none_or(|byte| is_space(*byte)))
        .map(|token| {
            let spaces = bytes[token.end..]
                .iter()
                .take_while(|byte| is_space(**byte))
                .count();
            token.start..token.end + spaces
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{note_tasks, task_demote::tests::settings};

    fn words(line: &str) -> TaskWords {
        let settings = settings();
        let scan = note_tasks::scan(line, &settings);
        task_words(line, &scan.tasks()[0], &settings.global_filter)
    }

    fn dropped(line: &str) -> Vec<String> {
        words(line)
            .dropped
            .into_iter()
            .map(|part| format!("{:?} {}={}", part.kind, part.name, part.value))
            .collect()
    }

    #[test]
    fn a_promoted_line_gives_its_words_back() {
        for (title, line) in [
            (
                "Draw  the *empty* `x` box",
                "- [ ] #task Draw  the *empty* `x` box [created_at:: 2026-12-26T14:12] [created:: 2026-12-26] ^empty",
            ),
            ("Tagged #hide word", "- [ ] #task Tagged #hide word ^t"),
            ("#task", "- [ ] #task `#task` ^t"),
        ] {
            let found = words(line);
            assert_eq!(found.title.trim_matches('`'), title, "{line}");
            assert_eq!(found.dropped, [], "{line}");
        }
    }

    #[test]
    fn every_other_field_is_named_in_report_order() {
        assert_eq!(
            dropped(
                "- [/] #task Draw [fresh:: 2026-12-20] [priority:: high] (scheduled:: 2026-12-28) [type:: BUILD] [keeps:: 2] [by:: sam] [created:: 2026-12-01] ^a"
            ),
            [
                "Priority priority=high",
                "Schedule scheduled=2026-12-28",
                "Type type=BUILD",
                "Lane status=In Progress",
                "Freshness fresh=2026-12-20",
                "Freshness keeps=2",
                "Field by=sam",
            ]
        );
    }

    #[test]
    fn code_links_and_prose_in_parentheses_are_words() {
        for title in [
            "Write `[priority:: high]` down",
            "Google Keep (ID:: gkeep) sync",
            "Read [[a:: b]] first",
        ] {
            let line = format!("- [ ] #task {title} [priority:: low] ^a");
            let found = words(&line);
            assert_eq!(found.title, title);
            assert_eq!(found.dropped.len(), 1, "{line}");
        }
    }

    #[test]
    fn a_line_of_fields_has_no_words() {
        assert_eq!(words("- [ ] #task [priority:: high] ^a").title, "");
    }
}
