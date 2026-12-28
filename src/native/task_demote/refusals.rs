//! The tasks that must stay tasks (`docs/task-demote.md` §3).
//!
//! A requirement has no lane, schedule, recipe, dependency, relation, or
//! recorded time. Demoting a task that has one would lose it or leave a link
//! that means something else, so demote refuses and says whether a merge,
//! which keeps the task as a cancelled record, would still take it.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use super::{
    source::{spells_id, Source},
    types::{DemoteContext, DemoteError},
};
use crate::native::{
    agent_tags,
    agents::links::{agent_link_spans, configured_folder},
    block_ids_in_use::{duplicate_message, BlockIdsInUse},
    event_task::parse_event_span,
    gmail::{
        close_guard::predicate::{
            direct_link_only_children, is_mail_note_frontmatter,
            linked_mail_notes_in_block, OwnLinks,
        },
        note::parse::parse_frontmatter_only,
        sync::scan::indent_width,
    },
    note_tasks::{self, sase_blocks::SaseBlock, NoteTask},
    pomodoro::pomodoros_section_range,
    pomodoro_homes::{HomeResolver, IndexedHomeSource},
    pomodoro_themes::suggest::is_reading_task,
    project_dependencies::is_project_task_id,
    projects::contains_tag,
    questions::is_question_task,
    task_children::{ManagedLinkKind, ManagedLogKind, TaskChildKind},
    task_complete::is_recurring_task_line,
    task_dependencies::{
        dependency_id,
        parse::{dependency_child_of, parse_dependency_line, DependencyLine},
    },
    task_fields::inline_fields,
    task_merge,
    task_move::VaultSnapshot,
    task_relations::{
        parse::{links_children_of, parse_linked_from_line, parse_links_line},
        LinkedFromLine, LinksLine, RelationEntryKind,
    },
    task_status_hooks::{canonical_daily_date, fenced_lines},
    task_warning_row::WarningKind,
};

const MERGE_WORKS: &str = "merging it still works";

/// Refuse a task that cannot become a requirement or a note, whatever its
/// new home is.
pub(super) fn refuse_source(
    snapshot: &VaultSnapshot,
    source: &Source<'_>,
    context: &DemoteContext<'_>,
) -> Result<(), DemoteError> {
    let refusal = lifecycle(source)
        .or_else(|| kind(snapshot, source, context))
        .or_else(|| open_subtasks(source))
        .or_else(|| agent_work(source))
        .or_else(|| dependency(snapshot, source, context))
        .or_else(|| relation(snapshot, source, context))
        .or_else(|| pomodoro(snapshot, source, context))
        .or_else(|| duplicate_id(source));
    let Some((code, reason, advice)) = refusal else {
        return Ok(());
    };
    // A reason that stops a merge as well has its own advice.
    let merge_works = task_merge::source_can_merge(
        snapshot,
        &source.located,
        context.settings,
        context.note_index,
    );
    let advice = if merge_works { MERGE_WORKS } else { advice };
    Err(DemoteError {
        code,
        message: if advice.is_empty() {
            reason
        } else {
            format!("{reason} — {advice}")
        },
        merge_works,
    })
}

/// A code, the reason, and what to do when a merge does not work either.
type Refusal = (&'static str, String, &'static str);

fn lifecycle(source: &Source<'_>) -> Option<Refusal> {
    (!source.located.task.status_type.is_open()).then(|| {
        (
            "demote_closed",
            format!("^{} is closed", source.id),
            "only an open task can be demoted",
        )
    })
}

/// Tasks that Bob treats as something more than a task.
fn kind(
    snapshot: &VaultSnapshot,
    source: &Source<'_>,
    context: &DemoteContext<'_>,
) -> Option<Refusal> {
    let line = source.line();
    let id = &source.id;
    let children = || source.block.children.iter().map(|child| &child.kind);
    let refusal = |code, what: &str, advice| {
        Some((code, format!("^{id} is {what}"), advice))
    };
    if is_project_task_id(Some(id)) {
        return refusal("demote_project", "a project", "");
    }
    if is_recurring_task_line(line) {
        return refusal(
            "demote_recurring",
            "recurring",
            "a requirement cannot repeat",
        );
    }
    if source.located.task.task_kind == Some("ref")
        || is_reading_task(line)
        || task_merge::is_reading(snapshot, &source.located)
    {
        return refusal("demote_reading", "a reading", "");
    }
    if canonical_daily_date(source.path()).is_some()
        && parse_event_span(line).is_some()
    {
        return refusal("demote_event", "an event", "");
    }
    if children().any(|kind| {
        matches!(
            kind,
            TaskChildKind::Wire
                | TaskChildKind::Warning(WarningKind::GmailRoute)
        )
    }) || links_mail(snapshot, source, context)
    {
        return refusal("demote_email", "wired to an email", "");
    }
    let mut homes = HomeResolver::new(IndexedHomeSource::from_notes(
        context.note_index,
        &snapshot.notes,
    ));
    if children().any(|kind| *kind == TaskChildKind::Answer)
        || is_question_task(&mut homes, context.config, source.path(), line)
    {
        return refusal("demote_question", "a question", "");
    }
    if contains_tag(line, "#gtd") {
        return refusal("demote_gtd", "a #gtd row", "");
    }
    None
}

fn links_mail(
    snapshot: &VaultSnapshot,
    source: &Source<'_>,
    context: &DemoteContext<'_>,
) -> bool {
    let lines: Vec<&str> = source.lines.iter().map(|line| line.text).collect();
    let children = direct_link_only_children(
        &lines,
        source.block.task_line,
        indent_width(source.line()),
        &|line| !source.scan.markdown.lines[line].live,
    );
    let children: Vec<&str> = children.iter().map(String::as_str).collect();
    let resolve = |target: &str| {
        context
            .note_index
            .resolve(Some(source.path()), target)
            .map(|path| path.to_string_lossy().into_owned())
    };
    let is_mail = |note: &str| {
        snapshot
            .notes
            .get(Path::new(note))
            .and_then(|contents| parse_frontmatter_only(contents))
            .is_some_and(|frontmatter| is_mail_note_frontmatter(&frontmatter))
    };
    !linked_mail_notes_in_block(
        source.line(),
        &children,
        OwnLinks::Every,
        &resolve,
        &is_mail,
    )
    .is_empty()
}

fn open_subtasks(source: &Source<'_>) -> Option<Refusal> {
    let open = task_merge::open_subtask_count(
        source.scan.tasks(),
        &source.lines,
        &source.located.task,
    );
    (open > 0).then(|| {
        (
            "demote_open_subtasks",
            format!(
                "^{} holds {open} open {}",
                source.id,
                if open == 1 { "task" } else { "tasks" }
            ),
            "move or close what it holds first",
        )
    })
}

/// Anything an agent works from, or recorded work.
fn agent_work(source: &Source<'_>) -> Option<Refusal> {
    let line = source.line();
    let id = &source.id;
    let refusal = |code, reason: String| Some((code, reason, ""));
    if !agent_link_spans(line, configured_folder()).is_empty() {
        return refusal("demote_agent", format!("^{id} has an agent link"));
    }
    if let Some(tag) = agent_tags::line_tags(line).first() {
        return refusal(
            "demote_agent",
            format!("^{id} asks for an agent with {}", tag.tag),
        );
    }
    if *source.scan.sase_block(source.block.task_line) != SaseBlock::Absent
        || has_child(source, |kind| *kind == TaskChildKind::SaseBlock)
    {
        return refusal("demote_agent", format!("^{id} has a SASE recipe"));
    }
    if has_child(source, |kind| {
        *kind == TaskChildKind::ManagedLog(ManagedLogKind::Work)
    }) {
        return refusal("demote_work_log", format!("^{id} has a Work Log"));
    }
    if has_child(source, |kind| {
        *kind == TaskChildKind::ManagedLog(ManagedLogKind::Agent)
    }) {
        return refusal("demote_agent_log", format!("^{id} has an Agent Log"));
    }
    None
}

fn has_child(
    source: &Source<'_>,
    accept: impl Fn(&TaskChildKind) -> bool,
) -> bool {
    source
        .block
        .children
        .iter()
        .any(|child| accept(&child.kind))
}

fn dependency(
    snapshot: &VaultSnapshot,
    source: &Source<'_>,
    context: &DemoteContext<'_>,
) -> Option<Refusal> {
    let refusal = |reason: String| Some(("demote_dependency", reason, ""));
    let id = &source.id;
    let own = source.block.children.iter().any(|child| match child.kind {
        TaskChildKind::ManagedLink(ManagedLinkKind::DependsOn) => {
            parse_dependency_line(source.lines[child.line].text)
                != DependencyLine::Empty
        }
        TaskChildKind::ManagedLink(
            ManagedLinkKind::Blocks | ManagedLinkKind::Moved,
        ) => true,
        _ => false,
    });
    if own || !inline_fields(source.line(), "dependsOn").is_empty() {
        return refusal(format!("^{id} has a dependency"));
    }
    let mut tokens: Vec<String> = inline_fields(source.line(), "id")
        .into_iter()
        .map(|field| field.value)
        .collect();
    tokens.extend(dependency_id(source.path(), id));
    let waits = |note: &OtherNote<'_>, task: &NoteTask| {
        dependency_child_of(&note.lines, &note.fenced, task.line_index)
            .is_some_and(|child| {
                source.may_be_linked_on(
                    note.path,
                    note.lines[child.line_index],
                    context,
                )
            })
            || inline_fields(note.lines[task.line_index], "dependsOn")
                .iter()
                .flat_map(|field| field.value.split(','))
                .any(|token| tokens.iter().any(|id| id == token.trim()))
    };
    let notes = snapshot
        .notes
        .iter()
        .filter(|(_, contents)| {
            spells_id(contents, id)
                || tokens.iter().any(|token| contents.contains(token.as_str()))
        })
        .map(|(path, contents)| (path.as_path(), contents.as_str()));
    let waiting = find_task(source, notes, context, waits)?;
    refusal(format!("{waiting} depends on ^{id}"))
}

fn relation(
    snapshot: &VaultSnapshot,
    source: &Source<'_>,
    context: &DemoteContext<'_>,
) -> Option<Refusal> {
    let refusal = |reason: String| Some(("demote_relation", reason, ""));
    let id = &source.id;
    let own = source.block.children.iter().any(|child| {
        let line = source.lines[child.line].text;
        match child.kind {
            TaskChildKind::ManagedLink(ManagedLinkKind::Links) => {
                parse_links_line(line) != LinksLine::Empty
            }
            TaskChildKind::ManagedLink(ManagedLinkKind::LinkedFrom) => {
                match parse_linked_from_line(line) {
                    LinkedFromLine::Accepted { entries, .. } => entries
                        .iter()
                        .any(|entry| entry.kind == RelationEntryKind::Relation),
                    LinkedFromLine::Malformed => true,
                    LinkedFromLine::Empty | LinkedFromLine::NotALine => false,
                }
            }
            _ => false,
        }
    });
    if own {
        return refusal(format!("^{id} is related to another task"));
    }
    let relates = |note: &OtherNote<'_>, task: &NoteTask| {
        links_children_of(&note.lines, &note.fenced, task.line_index)
            .iter()
            .any(|child| {
                source.may_be_linked_on(
                    note.path,
                    note.lines[child.line_index],
                    context,
                )
            })
    };
    let related =
        find_task(source, source.notes_naming_it(snapshot), context, relates)?;
    refusal(format!("{related} is related to ^{id}"))
}

struct OtherNote<'a> {
    path: &'a Path,
    lines: Vec<&'a str>,
    fenced: BTreeSet<usize>,
}

/// The first other task `accept` takes, as `“Title” (note.md:12)`.
fn find_task<'a>(
    source: &Source<'_>,
    notes: impl Iterator<Item = (&'a Path, &'a str)>,
    context: &DemoteContext<'_>,
    accept: impl Fn(&OtherNote<'_>, &NoteTask) -> bool,
) -> Option<String> {
    for (path, contents) in notes {
        let lines: Vec<&str> = contents.lines().collect();
        let fenced = fenced_lines(&lines, 0..lines.len());
        let note = OtherNote {
            path,
            lines,
            fenced,
        };
        let scan = note_tasks::scan(contents, context.settings);
        let found = scan.tasks().iter().find(|task| {
            !(path == source.path()
                && task.line_index == source.block.task_line)
                && accept(&note, task)
        });
        if let Some(task) = found {
            return Some(format!(
                "“{}” ({}:{})",
                task.description,
                path.display(),
                task.line_index + 1
            ));
        }
    }
    None
}

/// Recorded or planned time belongs to a task, on whatever day.
fn pomodoro(
    snapshot: &VaultSnapshot,
    source: &Source<'_>,
    context: &DemoteContext<'_>,
) -> Option<Refusal> {
    let mut links: Vec<(PathBuf, usize)> = Vec::new();
    for (path, contents) in source.notes_naming_it(snapshot) {
        if canonical_daily_date(path).is_none() {
            continue;
        }
        let lines: Vec<&str> = contents.lines().collect();
        let Some(ledger) = pomodoros_section_range(&lines) else {
            continue;
        };
        let fenced = fenced_lines(&lines, 0..lines.len());
        links.extend(
            ledger
                .filter(|line| !fenced.contains(line))
                .filter(|line| {
                    source.may_be_linked_on(path, lines[*line], context)
                })
                .map(|line| (path.to_path_buf(), line + 1)),
        );
    }
    // Daily notes sort by date, so the last one is the latest day.
    let (path, line) = links.last()?;
    let others = match links.len() {
        1 => String::new(),
        count => format!(", and {} more", count - 1),
    };
    Some((
        "demote_pomodoro",
        format!(
            "A Pomodoro links to ^{} ({}:{line}{others})",
            source.id,
            path.display()
        ),
        "",
    ))
}

/// A link to an ID that two rows share could mean either row.
fn duplicate_id(source: &Source<'_>) -> Option<Refusal> {
    let in_use = BlockIdsInUse::in_note(source.contents);
    let (row, other) = in_use.duplicate_in(&source.range())?;
    Some(("demote_duplicate_id", duplicate_message(row, other), ""))
}
