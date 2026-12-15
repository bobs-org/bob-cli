//! Task-tag capture policy: which new-task shapes may take a task-tag
//! directive (`%o` writes `#off`, `%a` writes `#agent`), and how a typed tag
//! clashes with the tags its owning line already carries.
//!
//! Owned here so capture, `capture-parse` diagnostics, and completion share
//! one decision and one message table. Every refusal is parameterized by
//! the typed directive token and the catalog entry it writes. The lexer
//! stays in `capture_language::directive`; shape mapping lives in the
//! directive-neutral `capture_shape` helper alongside the `%f` policy.

use crate::native::capture_language::{
    EditorItemParse, ParsedCaptureText, TaskTagIntent,
};
use crate::native::capture_shape::{
    shape_of_editor, shape_of_kind, CaptureShape,
};
use crate::native::task_tags::{
    TaskTagCatalog, TaskTagEntry, TaskTagGroup, OFF,
};
use crate::native::{agent_tags, clock_tags};

/// Pure shape refusal: reject every writer that does not create exactly one
/// ordinary new task on the owning line, plus the new-project refusal.
/// Returns the refusal message, naming what the item actually writes. Has
/// no scope check: recurring, PRE/POST, hidden, and daily-note
/// destinations all accept task tags, because a tag is valid on any task
/// line.
pub(crate) fn reject_shape(
    parsed: &ParsedCaptureText,
    token: &str,
    tag: &TaskTagEntry,
) -> Option<String> {
    let shape = shape_of_kind(&parsed.kind, parsed.body.trim().is_empty());
    refuse_shape(shape, token, tag)
}

/// The completion probe has editor semantics rather than a strict capture
/// value. Keep its shape copy in this shared policy so it cannot drift from
/// the writer's refusal wording.
pub(crate) fn reject_editor_shape(
    item: &EditorItemParse,
    token: &str,
    tag: &TaskTagEntry,
) -> Option<String> {
    let Some(shape) = shape_of_editor(item.mode, item.body.trim().is_empty())
    else {
        return Some(format!(
            "complete the task marker before choosing an {} directive",
            directive_name(token)
        ));
    };
    refuse_shape(shape, token, tag)
}

/// Existing-task refusal copy: a task-tag directive creates, never edits.
pub(crate) fn existing_task_error(token: &str, tag: &TaskTagEntry) -> String {
    format!(
        "`{token}` {}; this item edits an existing task — edit the task line to add {}",
        tags_a_new_task(tag),
        tag.tag
    )
}

/// The existing-task refusal for the first of `tags` in grammar 49's fixed
/// order (clock before agent), or `None` when no tag was typed.
pub(crate) fn first_existing_task_error(
    tags: &[TaskTagIntent],
    catalog: &TaskTagCatalog,
) -> Option<String> {
    crate::native::capture_language::task_tags_in_group_order(tags, catalog)
        .into_iter()
        .find_map(|intent| {
            intent
                .entry(catalog)
                .map(|tag| existing_task_error(&intent.token(), tag))
        })
}

/// Child-line refusal copy: a task-tag directive tags the task its own
/// line writes.
pub(crate) fn child_line_error(token: &str) -> String {
    format!(
        "`{token}` tags the task its own line writes — put it on the task's line"
    )
}

/// A typed tag clashing with a tag the owning line already carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TagLineConflict {
    pub(crate) message: String,
    pub(crate) code: &'static str,
}

/// Duplicate and conflict check against the owning line's writable text,
/// read the way the vault reads it: `clock_tags::line_clock_tag` for the
/// clock group and `agent_tags::line_tags` for the agent group (code spans
/// and Markdown links ignored). Ungrouped entries have no line check.
pub(crate) fn line_conflict(
    token: &str,
    tag: &TaskTagEntry,
    body: &str,
) -> Option<TagLineConflict> {
    match tag.group? {
        TaskTagGroup::Clock => {
            let writes_off = tag.name == OFF;
            match clock_tags::line_clock_tag(body) {
                clock_tags::ClockTag::None => None,
                clock_tags::ClockTag::Off { deprecated } if writes_off => {
                    let found = deprecated
                        .first()
                        .map_or(clock_tags::OFF_TAG, |tag| tag.as_str());
                    Some(duplicate(token, tag, found))
                }
                clock_tags::ClockTag::On if !writes_off => {
                    Some(duplicate(token, tag, clock_tags::ON_TAG))
                }
                // The other clock tag, or both (`#on` wins the vault read).
                _ => Some(TagLineConflict {
                    message: clock_conflict_error(token, tag),
                    code: "off_clock_conflict",
                }),
            }
        }
        TaskTagGroup::Agent => {
            existing_agent_tag(body).map(|found| duplicate(token, tag, &found))
        }
    }
}

fn duplicate(token: &str, tag: &TaskTagEntry, found: &str) -> TagLineConflict {
    TagLineConflict {
        message: format!(
            "`{token}` writes `{}`, but this line already has `{found}` — keep one",
            tag.tag
        ),
        code: "duplicate_capture_marker",
    }
}

fn clock_conflict_error(token: &str, tag: &TaskTagEntry) -> String {
    if tag.name == OFF {
        format!(
            "`{token}` makes this task off-clock, but `{}` keeps it on the clock — keep one",
            clock_tags::ON_TAG
        )
    } else {
        format!(
            "`{token}` keeps this task on the clock, but `{}` makes it off-clock — keep one",
            clock_tags::OFF_TAG
        )
    }
}

/// The first agent-family tag already on a line's writable text, in the
/// spelling the line uses, as the vault reads it.
fn existing_agent_tag(body: &str) -> Option<String> {
    agent_tags::line_tags(body).first().map(|entry| {
        let lower = entry.tag;
        body.split_whitespace()
            .map(|token| {
                token.trim_end_matches([
                    ']', ')', '}', ':', '.', ',', ';', '!', '?',
                ])
            })
            .find(|token| token.eq_ignore_ascii_case(lower))
            .unwrap_or(lower)
            .to_string()
    })
}

fn refuse_shape(
    shape: CaptureShape,
    token: &str,
    tag: &TaskTagEntry,
) -> Option<String> {
    let writes = match shape {
        CaptureShape::NewTask => return None,
        CaptureShape::ExistingTask => {
            return Some(existing_task_error(token, tag));
        }
        CaptureShape::Project => project_hint(tag),
        CaptureShape::SubBullet => format!(
            "files under an existing task — edit the task line to add {}",
            tag.tag
        ),
        CaptureShape::Bullet => "files a note bullet, not a task".to_string(),
        CaptureShape::Transfer => {
            "moves tasks, it does not create one".to_string()
        }
        CaptureShape::Reference => "files a reference, not a task".to_string(),
        CaptureShape::Record => "writes a record, not a task".to_string(),
        CaptureShape::Note => "writes a note, not a task".to_string(),
        CaptureShape::NotePull => {
            "pulls tasks, it does not create one".to_string()
        }
    };
    Some(format!(
        "`{token}` {}; this item {writes}",
        tags_a_new_task(tag)
    ))
}

/// What a task-tag directive does, for refusal copy.
fn tags_a_new_task(tag: &TaskTagEntry) -> String {
    if tag.name == OFF {
        "tags a new task off-clock".to_string()
    } else {
        format!("tags a new task {}", tag.tag)
    }
}

/// The new-project refusal tail: where the tag belongs instead.
fn project_hint(tag: &TaskTagEntry) -> String {
    if tag.name == OFF {
        "creates a project — set `offclock: true` in the new project note to default its tasks off-clock".to_string()
    } else {
        format!(
            "creates a project — add {} to a task in the new project note",
            tag.tag
        )
    }
}

/// The registry's display name for a directive token (`Off-clock`).
fn directive_name(token: &str) -> &'static str {
    crate::native::capture_language::directive_registry()
        .iter()
        .find(|spec| spec.token == token)
        .map_or("task-tag", |spec| spec.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::task_tags::AGENT;

    fn entry(name: &str) -> &'static TaskTagEntry {
        TaskTagCatalog::builtin_ref()
            .lookup(name)
            .expect("built-in")
    }

    const SHAPES: [CaptureShape; 9] = [
        CaptureShape::ExistingTask,
        CaptureShape::Project,
        CaptureShape::SubBullet,
        CaptureShape::Bullet,
        CaptureShape::Transfer,
        CaptureShape::Reference,
        CaptureShape::Record,
        CaptureShape::Note,
        CaptureShape::NotePull,
    ];

    /// Grammar 49's exact `%o` copy, one entry per shape in [`SHAPES`].
    const PERCENT_O: [&str; 9] = [
        "`%o` tags a new task off-clock; this item edits an existing task — edit the task line to add #off",
        "`%o` tags a new task off-clock; this item creates a project — set `offclock: true` in the new project note to default its tasks off-clock",
        "`%o` tags a new task off-clock; this item files under an existing task — edit the task line to add #off",
        "`%o` tags a new task off-clock; this item files a note bullet, not a task",
        "`%o` tags a new task off-clock; this item moves tasks, it does not create one",
        "`%o` tags a new task off-clock; this item files a reference, not a task",
        "`%o` tags a new task off-clock; this item writes a record, not a task",
        "`%o` tags a new task off-clock; this item writes a note, not a task",
        "`%o` tags a new task off-clock; this item pulls tasks, it does not create one",
    ];

    /// Grammar 49's exact `%a` copy, one entry per shape in [`SHAPES`].
    const PERCENT_A: [&str; 9] = [
        "`%a` tags a new task #agent; this item edits an existing task — edit the task line to add #agent",
        "`%a` tags a new task #agent; this item creates a project — add #agent to a task in the new project note",
        "`%a` tags a new task #agent; this item files under an existing task — edit the task line to add #agent",
        "`%a` tags a new task #agent; this item files a note bullet, not a task",
        "`%a` tags a new task #agent; this item moves tasks, it does not create one",
        "`%a` tags a new task #agent; this item files a reference, not a task",
        "`%a` tags a new task #agent; this item writes a record, not a task",
        "`%a` tags a new task #agent; this item writes a note, not a task",
        "`%a` tags a new task #agent; this item pulls tasks, it does not create one",
    ];

    #[test]
    fn only_new_tasks_take_task_tags_with_grammar_49_copy() {
        let off = entry(OFF);
        let agent = entry(AGENT);
        assert_eq!(refuse_shape(CaptureShape::NewTask, "%o", off), None);
        assert_eq!(refuse_shape(CaptureShape::NewTask, "%a", agent), None);
        for (index, shape) in SHAPES.into_iter().enumerate() {
            assert_eq!(
                refuse_shape(shape, "%o", off).as_deref(),
                Some(PERCENT_O[index])
            );
            assert_eq!(
                refuse_shape(shape, "%a", agent).as_deref(),
                Some(PERCENT_A[index])
            );
        }
        assert_eq!(existing_task_error("%o", off), PERCENT_O[0]);
        assert_eq!(existing_task_error("%a", agent), PERCENT_A[0]);
        assert_eq!(
            directive_name("%o"),
            "Off-clock",
            "the incomplete-item copy names the registry directive"
        );
        assert_eq!(directive_name("%a"), "Agent");
    }

    #[test]
    fn refusal_precedence_puts_clock_before_agent() {
        use crate::native::capture_language::TaskTagIntent;
        let intent = |name: &str| {
            TaskTagIntent::new(
                crate::native::capture_language::TaskTagName::new(name),
                None,
            )
        };
        let catalog = TaskTagCatalog::builtin_ref();
        assert_eq!(first_existing_task_error(&[], catalog), None);
        assert_eq!(
            first_existing_task_error(&[intent(AGENT), intent(OFF)], catalog)
                .as_deref(),
            Some(PERCENT_O[0])
        );
        assert_eq!(
            first_existing_task_error(&[intent(AGENT)], catalog).as_deref(),
            Some(PERCENT_A[0])
        );
        let typed = [intent("hide"), intent(AGENT), intent(OFF)];
        let ordered =
            crate::native::capture_language::task_tags_in_group_order(
                &typed, catalog,
            )
            .into_iter()
            .map(|intent| intent.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ordered, [OFF, AGENT, "hide"]);
    }

    #[test]
    fn line_conflicts_keep_grammar_49_copy() {
        let off = entry(OFF);
        let agent = entry(AGENT);
        assert_eq!(
            child_line_error("%o"),
            "`%o` tags the task its own line writes — put it on the task's line"
        );
        let conflict = |tag, body| line_conflict("%o", tag, body);
        assert_eq!(conflict(off, "Fix it"), None);
        assert_eq!(
            conflict(off, "Fix it #off"),
            Some(TagLineConflict {
                message: "`%o` writes `#off`, but this line already has `#off` — keep one".to_string(),
                code: "duplicate_capture_marker",
            })
        );
        assert_eq!(
            conflict(off, "Fix it #offclock").map(|found| found.message),
            Some(
                "`%o` writes `#off`, but this line already has `#offclock` — keep one"
                    .to_string()
            )
        );
        let on_conflict = Some(TagLineConflict {
            message: "`%o` makes this task off-clock, but `#on` keeps it on the clock — keep one".to_string(),
            code: "off_clock_conflict",
        });
        assert_eq!(conflict(off, "Fix it #on"), on_conflict);
        assert_eq!(conflict(off, "Fix it #on #off"), on_conflict);
        assert_eq!(conflict(off, "Fix it `#on`"), None);
        assert_eq!(line_conflict("%a", agent, "Fix it #off"), None);
        assert_eq!(
            line_conflict("%a", agent, "Fix it #Agent_Plan."),
            Some(TagLineConflict {
                message: "`%a` writes `#agent`, but this line already has `#Agent_Plan` — keep one".to_string(),
                code: "duplicate_capture_marker",
            })
        );
        assert_eq!(line_conflict("%a", agent, "Fix it `#agent`"), None);
    }
}
