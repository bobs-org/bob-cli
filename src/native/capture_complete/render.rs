use serde_json::json;

use super::model::{
    BlockedTaskCandidate, Candidates, CaptureCompleteResult, CompleteError,
    DependencyCandidate, DraftAwareCandidate, NoteGotoCandidate, OutputFormat,
    PomodoroNameCandidate, ProjectTaskMoveCandidate, RelationCandidate,
    RelationLabelSuggestion, TaskCompleteCandidate, TaskGotoCandidate,
    TaskLinkCandidate, TaskParentCandidate, TaskTypeCandidate,
};
use super::COMMAND_NAME;
use crate::native::capture_task_wikilinks::WikilinkTaskCandidate;
use crate::native::{
    capture_block_ids,
    capture_completable_tasks::{group_label, role_label},
    capture_language::CompletionContext,
    capture_link_tasks,
    capture_pomodoros::PomodoroState,
    style::Styler,
};

pub(super) fn print_success(
    result: &CaptureCompleteResult,
    output_format: OutputFormat,
) {
    match output_format {
        OutputFormat::Human => print_human_success(result),
        OutputFormat::Json => println!("{}", success_json(result)),
    }
}

pub(super) fn print_human_success(result: &CaptureCompleteResult) {
    let styler = Styler::detect();
    print_human_success_with_styler(result, &styler);
}

pub(super) fn print_human_success_with_styler(
    result: &CaptureCompleteResult,
    styler: &Styler,
) {
    let context_label = result.context.map(context_label).unwrap_or("none");
    println!(
        "Capture complete {} {}",
        styler.separator(),
        styler.cyan(context_label)
    );
    println!();
    println!(
        "  {}  {}-{}",
        styler.dim("replacement"),
        result.replacement.start,
        result.replacement.end
    );
    if let Some(block_id) = &result.block_id {
        println!();
        println!("  {}", styler.dim(&block_id_summary(block_id)));
    }
    if let Some(query) = &result.query {
        println!("  {}  {:?}", styler.dim("query"), query);
    }
    if let Some(preview) = &result.relation_close_after {
        println!("  {}", styler.dim(&preview.message));
    }
    if let Some(successor) = &result.relation_successor {
        if let Some(message) = successor.message.as_deref() {
            println!("  {}", styler.yellow(message));
        } else if let Some(hint) = successor.hint.as_deref() {
            println!("  {}", styler.yellow(hint));
        }
    }

    if result.candidates.is_empty() {
        println!();
        println!("  No candidates found.");
        print_warnings(result, styler);
        println!();
        println!("0 candidates");
        return;
    }

    println!();
    println!("  Candidates");
    for line in candidate_lines(&result.candidates, result.context) {
        println!("    {} {}", styler.cyan(&line.0), styler.dim(&line.1));
    }
    print_warnings(result, styler);
    println!();
    println!("{} {}", result.candidates.len(), plural_candidates(result));
}

pub(super) fn block_id_summary(
    block_id: &capture_block_ids::BlockIdField,
) -> String {
    let intent = match block_id.intent {
        capture_block_ids::BlockIdIntent::Link => "link",
        capture_block_ids::BlockIdIntent::New => "new",
        capture_block_ids::BlockIdIntent::ProjectNote => "project_note",
    };
    let count = block_id.used.len();
    let ids = if count == 1 { "ID" } else { "IDs" };
    let mut summary =
        format!("{} {intent} {count} {ids} in use", block_id.relative_target);
    if !block_id.suggestions.is_empty() {
        summary.push_str("  suggestions: ");
        summary.push_str(&block_id.suggestions.join(", "));
    }
    summary
}

pub(super) fn print_warnings(result: &CaptureCompleteResult, styler: &Styler) {
    if result.warnings.is_empty() {
        return;
    }
    println!();
    println!("  Warnings");
    for warning in &result.warnings {
        println!("    {}", styler.yellow(warning));
    }
}

pub(super) fn plural_candidates(
    result: &CaptureCompleteResult,
) -> &'static str {
    if result.candidates.len() == 1 {
        "candidate"
    } else {
        "candidates"
    }
}

/// Human row for one `task_link` candidate: the `@route:id` (or
/// `@route:…` for ID-less tasks) plus `[status] text  · tail`, where the
/// tail is the queued Pomodoro name (`Planned` when unnamed), `In
/// Progress`, `Next`, or the note label, with `· needs ID
/// (^suggestion)` on ID-less rows and `· scheduled DATE` whenever the task
/// carries a scheduled date.
pub(super) fn task_link_line(item: &TaskLinkCandidate) -> (String, String) {
    let tail = match item.pomodoro.as_ref() {
        Some(pomodoro) => pomodoro
            .name
            .clone()
            .unwrap_or_else(|| "Planned".to_string()),
        None => match item.group {
            capture_link_tasks::LinkTaskGroup::Queued => "Planned".to_string(),
            capture_link_tasks::LinkTaskGroup::InProgress => {
                "In Progress".to_string()
            }
            capture_link_tasks::LinkTaskGroup::Next => "Next".to_string(),
            capture_link_tasks::LinkTaskGroup::Note => {
                format!("{}.md", item.route)
            }
            capture_link_tasks::LinkTaskGroup::Completed => {
                "Completed".to_string()
            }
        },
    };
    let mut detail =
        format!("[{}] {}  · {tail}", item.status_symbol, item.text);
    if item.requires_block_id {
        match item.block_id_suggestions.first() {
            Some(suggestion) => {
                detail.push_str(&format!(" · needs ID (^{suggestion})"))
            }
            None => detail.push_str(" · needs ID"),
        }
    }
    if let Some(scheduled) = &item.scheduled {
        detail.push_str(&format!("  · scheduled {scheduled}"));
    }
    let label = if item.requires_block_id {
        format!("@{}:…", item.route)
    } else {
        item.replacement.clone()
    };
    (label, detail)
}

/// Human row for one `task_goto` candidate: the `note_path:line`
/// opening location plus `[status] text  · note_path:line`, with
/// `· scheduled DATE` whenever the task carries a scheduled date and
/// `· closed DATE` for closed rows. Every row opens directly, so there
/// is never a needs-ID tail.
pub(super) fn task_goto_line(item: &TaskGotoCandidate) -> (String, String) {
    let location = format!("{}:{}", item.note_path, item.line);
    let mut detail =
        format!("[{}] {}  · {location}", item.status_symbol, item.text);
    if let Some(scheduled) = &item.scheduled {
        detail.push_str(&format!("  · scheduled {scheduled}"));
    }
    if let Some(closed) = &item.closed {
        detail.push_str(&format!("  · closed {closed}"));
    }
    (location, detail)
}

/// Human row for one `note_goto` candidate: `kind  title  · note_path`.
pub(super) fn note_goto_line(item: &NoteGotoCandidate) -> (String, String) {
    (
        item.kind.as_str().to_string(),
        format!("{}  · {}", item.title, item.note_path),
    )
}

/// Human row for a `task_parent` candidate, using the plus marker so the
/// rendered replacement matches the draft an accept will insert.
pub(super) fn task_parent_line(item: &TaskParentCandidate) -> (String, String) {
    let tail = match item.pomodoro.as_ref() {
        Some(pomodoro) => pomodoro
            .name
            .clone()
            .unwrap_or_else(|| "Planned".to_string()),
        None => match item.group {
            capture_link_tasks::LinkTaskGroup::Queued => "Planned".to_string(),
            capture_link_tasks::LinkTaskGroup::InProgress => {
                "In Progress".to_string()
            }
            capture_link_tasks::LinkTaskGroup::Next => "Next".to_string(),
            capture_link_tasks::LinkTaskGroup::Note => {
                format!("{}.md", item.route)
            }
            capture_link_tasks::LinkTaskGroup::Completed => {
                "Completed".to_string()
            }
        },
    };
    let mut detail =
        format!("[{}] {}  · {tail}", item.status_symbol, item.text);
    if item.requires_block_id {
        match item.block_id_suggestions.first() {
            Some(suggestion) => {
                detail.push_str(&format!(" · needs ID (^{suggestion})"))
            }
            None => detail.push_str(" · needs ID"),
        }
    }
    if let Some(consequence) = item.consequence.as_deref() {
        detail.push_str(&format!(" · {consequence}"));
    }
    if let Some(extra) = item.detail.as_deref() {
        detail.push_str(&format!(" · {extra}"));
    }
    let label = if item.requires_block_id {
        format!("@{}+…", item.route)
    } else {
        item.replacement.clone()
    };
    (label, detail)
}

/// Human row for a project-note move picker. Guarded and ID-less rows stay
/// visible with the server-authored reason/consequence that explains their
/// next step.
pub(super) fn project_task_move_line(
    item: &ProjectTaskMoveCandidate,
) -> (String, String) {
    let label = if let Some(id) = item.block_id.as_deref() {
        format!("{}{id}", item.sigil)
    } else {
        match item.block_id_suggestions.first() {
            Some(suggestion) => format!("⊕ {}{suggestion}", item.sigil),
            None => format!("{}…", item.sigil),
        }
    };
    let mut detail = format!(
        "[{}] {}  · {}",
        item.status_symbol, item.text, item.consequence
    );
    if let Some(pomodoro) = item.pomodoro.as_ref() {
        detail.push_str(&format!(
            "  · today {}",
            pomodoro.name.as_deref().unwrap_or("Planned")
        ));
    }
    if let Some(scheduled) = item.scheduled.as_deref() {
        detail.push_str(&format!("  · scheduled {scheduled}"));
    }
    if item.hidden {
        detail.push_str("  · hidden");
    }
    if let Some(reason) = item.disabled_reason.as_deref() {
        detail.push_str(&format!("  · {reason}"));
    }
    (label, detail)
}

/// One human line for a `task_complete` candidate: the insertable
/// `!note:block-id` (or a needs-ID marker for rows the Add block ID
/// flow must resolve first) plus task text, locator, picker group or
/// today placement, and any guard reason.
pub(super) fn task_complete_line(
    item: &TaskCompleteCandidate,
) -> (String, String) {
    let mut detail =
        format!("[{}] {}  · {}", item.status_symbol, item.text, item.locator);
    match item.today.as_ref() {
        Some(today) => {
            detail.push_str(&format!("  · today {}", role_label(today.role)));
            if let Some(name) = today
                .pomodoro
                .as_ref()
                .and_then(|pomodoro| pomodoro.name.as_ref())
            {
                detail.push_str(&format!(" ({name})"));
            }
            if today.sessions >= 2 {
                detail.push_str(&format!(" · {} sessions", today.sessions));
            }
        }
        None => {
            detail.push_str(&format!("  · {}", group_label(item.group)));
        }
    }
    if let Some(reason) = item.disabled_reason.as_deref() {
        detail.push_str(&format!("  · {reason}"));
    } else if item.requires_block_id {
        match item.block_id_suggestions.first() {
            Some(suggestion) => {
                detail.push_str(&format!(" · needs ID (^{suggestion})"))
            }
            None => detail.push_str(" · needs ID"),
        }
    } else if item.already_selected {
        detail.push_str(" · already in this draft");
    }
    if let Some(scheduled) = &item.scheduled {
        detail.push_str(&format!("  · scheduled {scheduled}"));
    }
    let label = if item.replacement.is_empty() {
        "…".to_string()
    } else {
        item.replacement.clone()
    };
    (label, detail)
}

/// One human line for a `task_type` candidate, with the history or
/// inheritance annotation Bob already computed for the row, plus the
/// editor-only title lead when one applies.
pub(super) fn task_type_line(item: &TaskTypeCandidate) -> (String, String) {
    let mut detail = match (item.last_used.as_deref(), item.days_used) {
        (Some(date), Some(days)) => format!("your type · {date} · {days} days"),
        _ => "your type · never used".to_string(),
    };
    if item.current {
        detail.push_str(" · current · this task");
    } else if item.inherited
        && let Some(label) = item.suggestion_label.as_deref()
    {
        detail.push_str(&format!(" · {label}"));
    }
    if item.origin == "typed" {
        detail = "new · not one of your types".to_string();
    }
    if let Some(lead) = item.lead.as_ref() {
        detail.push_str(&format!(" · types \"{}\"", lead.text));
    }
    (item.replacement.clone(), detail)
}

/// One human line for a `task_dependency` candidate: the insertable
/// replacement (or a needs-ID marker for rows the Add block ID flow must
/// resolve first) plus task text, locator, and any guard reason.
pub(super) fn dependency_line(item: &DependencyCandidate) -> (String, String) {
    let mut detail =
        format!("[{}] {}  · {}", item.status_symbol, item.text, item.locator);
    if let Some(reason) = item.disabled_reason.as_deref() {
        detail.push_str(&format!("  · {reason}"));
    } else if item.requires_block_id {
        match item.block_id_suggestions.first() {
            Some(suggestion) => {
                detail.push_str(&format!(" · needs ID (^{suggestion})"))
            }
            None => detail.push_str(" · needs ID"),
        }
    } else if item.already_dependency {
        detail.push_str(" · already added");
    }
    if item.plain_link.is_some() {
        detail.push_str(" · linked");
    }
    let label = if item.replacement.is_empty() {
        "…".to_string()
    } else {
        item.replacement.clone()
    };
    (label, detail)
}

/// One human line for a `blocked_task` (`*`) candidate.
pub(super) fn blocked_task_line(
    item: &BlockedTaskCandidate,
) -> (String, String) {
    let mut detail = format!(
        "[{}] {}  · {}  · {}",
        item.status_symbol, item.text, item.locator, item.group
    );
    if let Some(reason) = item.disabled_reason.as_deref() {
        detail.push_str(&format!("  · {reason}"));
    } else if item.requires_block_id {
        match item.block_id_suggestions.first() {
            Some(suggestion) => {
                detail.push_str(&format!(" · needs ID (^{suggestion})"))
            }
            None => detail.push_str(" · needs ID"),
        }
    } else if item.already_blocked {
        detail.push_str(" · already blocked");
    }
    if item.plain_link.is_some() {
        detail.push_str(" · linked");
    }
    let label = if item.replacement.is_empty() {
        "…".to_string()
    } else {
        item.replacement.clone()
    };
    (label, detail)
}

pub(super) fn relation_line(item: &RelationCandidate) -> (String, String) {
    let mut detail = format!(
        "[{}] {}  · {}  · {}",
        item.status_symbol, item.text, item.locator, item.group
    );
    if let Some(closed) = &item.closed {
        detail.push_str(&format!("  · closed {closed}"));
    }
    if item.requires_block_id {
        if let Some(suggestion) = item.block_id_suggestions.first() {
            detail.push_str(&format!(" · needs ID (^{suggestion})"));
        } else {
            detail.push_str(" · needs ID");
        }
    }
    if item.already_linked {
        detail.push_str(" · already linked");
    }
    if let Some(label) = &item.existing_label {
        detail.push_str(&format!(" · ‹{label}›"));
    }
    match item.dependency_tie {
        Some("prerequisite") => detail.push_str(" · prerequisite"),
        Some("dependent") => detail.push_str(" · dependent"),
        _ => {}
    }
    if let Some(reason) = &item.disabled_reason {
        detail.push_str(&format!(" · {reason}"));
    }
    let label = if item.replacement.is_empty() {
        if item.requires_block_id {
            format!("{}:…", item.locator)
        } else {
            "…".to_string()
        }
    } else {
        item.replacement.clone()
    };
    (label, detail)
}

pub(super) fn relation_label_line(
    item: &RelationLabelSuggestion,
) -> (String, String) {
    let cancels_suffix = if item.cancels_source {
        " · ⊘ cancels"
    } else {
        ""
    };
    let completes_suffix = if item.completes_source {
        " · ✓ completes"
    } else {
        ""
    };
    let moves_dependents_suffix = if item.moves_dependents {
        " · ⛓ moves dependents"
    } else {
        ""
    };
    let merges_suffix = if item.merges_source {
        " · ⤵ merges"
    } else {
        ""
    };
    let offers_suffix = if item.offers_source {
        " · 🪢 offers"
    } else {
        ""
    };
    let holds_suffix = if item.holds_agent {
        " · ⧗ holds agents"
    } else {
        ""
    };
    let mut detail = if let Some(reason) = &item.disabled_reason {
        format!("typed label · {reason}{cancels_suffix}{completes_suffix}{moves_dependents_suffix}{merges_suffix}{offers_suffix}{holds_suffix}")
    } else if item.typed {
        format!("typed label · canonical spelling{cancels_suffix}{completes_suffix}{moves_dependents_suffix}{merges_suffix}{offers_suffix}{holds_suffix}")
    } else {
        format!(
            "{} use{}{cancels_suffix}{completes_suffix}{moves_dependents_suffix}{merges_suffix}{offers_suffix}{holds_suffix}",
            item.count.unwrap_or_default(),
            if item.count == Some(1) { "" } else { "s" }
        )
    };
    if item.closes_after {
        detail.push_str(" · ");
        detail
            .push_str(crate::native::task_complete::close_after::words::BADGE);
    }
    let missing = item.undescribed || item.needs_description;
    if let Some(meaning) = item
        .description
        .as_deref()
        .or(missing.then_some("no description yet"))
    {
        detail.push_str(&format!(" · {meaning}"));
    }
    if let Some(closest) = &item.did_you_mean {
        detail.push_str(&format!(" · did you mean “{}”?", closest.label));
    }
    (item.replacement.clone(), detail)
}

/// A listing's detail, then what choosing the row does.
fn with_consequence(detail: String, consequence: Option<&str>) -> String {
    match consequence {
        Some(consequence) => format!("{detail}  · {consequence}"),
        None => detail,
    }
}

/// A section row's consequence, listed only after a `>`. Other notebook menus
/// carry one that this listing leaves out.
fn transfer_consequence(consequence: Option<&str>) -> Option<&str> {
    consequence.filter(|text| super::transfer_assist::names_filing(text))
}

pub(super) fn candidate_lines(
    candidates: &Candidates,
    context: Option<CompletionContext>,
) -> Vec<(String, String)> {
    match candidates {
        Candidates::Route(items) => items
            .iter()
            .map(|item| {
                if item.kind == super::model::RouteCandidateKind::Notebook {
                    let title = item.title.as_deref().unwrap_or(&item.route);
                    let trail = item
                        .breadcrumb
                        .as_deref()
                        .map(|crumbs| crumbs.join(" › "))
                        .filter(|trail| !trail.is_empty());
                    let mut detail = match trail {
                        Some(trail) => {
                            format!("📓 {title} · {trail}  {:?}", item.kind)
                        }
                        None => {
                            format!("📓 {title}  {:?}", item.kind)
                        }
                    };
                    if let Some(summary) = item.summary.as_deref()
                        && !summary.is_empty()
                    {
                        detail.push_str(&format!(" · {summary}"));
                    }
                    return (
                        item.replacement.clone(),
                        with_consequence(
                            format!("{}  {detail}", item.label),
                            item.consequence.as_deref(),
                        ),
                    );
                }
                (
                    item.replacement.clone(),
                    with_consequence(
                        format!("{}  {:?}", item.label, item.kind),
                        item.consequence.as_deref(),
                    ),
                )
            })
            .collect(),
        Candidates::Section(items) => items
            .iter()
            .map(|item| match item {
                super::model::SectionMenuRow::Create(row) => {
                    (row.label.clone(), "new record".to_string())
                }
                super::model::SectionMenuRow::NotebookCreate(row) => (
                    row.label.clone(),
                    with_consequence(
                        "new section".to_string(),
                        transfer_consequence(row.consequence.as_deref()),
                    ),
                ),
                super::model::SectionMenuRow::Section(row) => (
                    item.replacement().to_string(),
                    with_consequence(
                        format!("H{}", row.level),
                        transfer_consequence(row.consequence.as_deref()),
                    ),
                ),
            })
            .collect(),
        Candidates::RecordTarget(items) => items
            .iter()
            .map(|item| {
                let mut details = vec![item.title.clone()];
                if let Some(status) = item.status.as_deref() {
                    details.push(status.to_string());
                }
                details.extend(
                    item.fields.iter().map(|field| field.value.clone()),
                );
                (
                    item.replacement.clone(),
                    with_consequence(
                        details.join(" · "),
                        item.consequence.as_deref(),
                    ),
                )
            })
            .collect(),
        Candidates::RecordRef(items) => items
            .iter()
            .map(|item| {
                let mut details = vec![item.title.clone()];
                if let Some(status) = item.status.as_deref() {
                    details.push(status.to_string());
                }
                if let Some(detail) = item.detail.as_deref() {
                    details.push(detail.to_string());
                }
                if item.already_linked {
                    details.push("linked".to_string());
                }
                details.push(format!("{} · {}", item.group, item.group_key));
                (item.replacement.clone(), details.join(" · "))
            })
            .collect(),
        Candidates::RecordTag(items) => items
            .iter()
            .map(|item| (item.replacement.clone(), item.title.clone()))
            .collect(),
        Candidates::RecordField(items) => items
            .iter()
            .map(|item| {
                let detail = if item.required {
                    format!("{}  required", item.label)
                } else if item.defaulted {
                    format!("{}  default", item.label)
                } else {
                    format!("{}  optional", item.label)
                };
                let detail = match item.current.as_deref() {
                    Some(current) => format!("{detail}  · current: {current}"),
                    None => detail,
                };
                (item.key.clone(), detail)
            })
            .collect(),
        Candidates::RecordValue(items) => items
            .iter()
            .map(|item| {
                let mut detail = match item.count {
                    Some(count) => format!("{}  · {count}", item.kind),
                    None => item.kind.to_string(),
                };
                if let Some(extra) = item.detail.as_deref() {
                    detail.push_str(&format!("  · {extra}"));
                }
                (item.display.clone(), detail)
            })
            .collect(),
        Candidates::Task(items) => items
            .iter()
            .map(|item| {
                let label = if item.requires_block_id {
                    "needs id".to_string()
                } else {
                    item.replacement.clone()
                };
                let detail = match item.pomodoro.as_ref() {
                    Some(pomodoro) => pomodoro.name.clone().map_or_else(
                        || format!("{}  · Planned", item.text),
                        |name| format!("{}  · {name}", item.text),
                    ),
                    None => item.text.clone(),
                };
                let detail =
                    with_consequence(detail, item.consequence.as_deref());
                let detail = match item.detail.as_deref() {
                    Some(extra) => format!("{detail}  · {extra}"),
                    None => detail,
                };
                (label, detail)
            })
            .collect(),
        Candidates::Drawer(items) => items
            .iter()
            .map(|item| {
                let note = match item.refused.as_deref() {
                    Some(reason) => format!("refused: {reason}"),
                    None if item.detail.is_empty() => item.group.clone(),
                    None => format!("{}  · {}", item.detail, item.group),
                };
                // A bullet row may carry its `\n  - ` continuation; the
                // listing shows only the title line.
                let label = item.replacement.lines().next().unwrap_or_default();
                (label.to_string(), format!("{}  {note}", item.title))
            })
            .collect(),
        Candidates::ActiveTask(items) => items
            .iter()
            .map(|item| {
                let queue = match item.pomodoro.as_ref() {
                    Some(pomodoro) => pomodoro
                        .name
                        .clone()
                        .unwrap_or_else(|| "Planned".to_string()),
                    None => "Not queued".to_string(),
                };
                (
                    item.replacement.clone(),
                    format!(
                        "[{}] {}  · {}",
                        item.status_symbol, item.text, queue
                    ),
                )
            })
            .collect(),
        Candidates::TaskLink(items) => {
            items.iter().map(task_link_line).collect()
        }
        Candidates::TaskGoto(items) => {
            items.iter().map(task_goto_line).collect()
        }
        Candidates::NoteGoto(items) => {
            items.iter().map(note_goto_line).collect()
        }
        Candidates::TaskParent(items) => {
            items.iter().map(task_parent_line).collect()
        }
        Candidates::ProjectTaskMove(items) => {
            items.iter().map(project_task_move_line).collect()
        }
        Candidates::Dependency(items) => {
            items.iter().map(dependency_line).collect()
        }
        Candidates::BlockedTask(items) => {
            items.iter().map(blocked_task_line).collect()
        }
        Candidates::Relation(items) => {
            items.iter().map(relation_line).collect()
        }
        Candidates::DraftAware(items) => items
            .iter()
            .map(|item| match item {
                DraftAwareCandidate::Draft(item) => {
                    let detail = item
                        .disabled_reason
                        .as_deref()
                        .or(item.action_summary.as_deref())
                        .unwrap_or("task from this capture");
                    (
                        item.replacement.clone(),
                        format!("{} · {detail}", item.text),
                    )
                }
                DraftAwareCandidate::Dependency(item) => dependency_line(item),
                DraftAwareCandidate::BlockedTask(item) => {
                    blocked_task_line(item)
                }
                DraftAwareCandidate::Relation(item) => relation_line(item),
                DraftAwareCandidate::WikilinkTask(item) => {
                    wikilink_task_line(item)
                }
            })
            .collect(),
        Candidates::RelationLabel(items) => {
            items.iter().map(relation_label_line).collect()
        }
        Candidates::TaskComplete(items) => {
            items.iter().map(task_complete_line).collect()
        }
        Candidates::TaskType(items) => {
            items.iter().map(task_type_line).collect()
        }
        Candidates::Directive(items) => items
            .iter()
            .map(|item| {
                let detail = item
                    .disabled_reason
                    .as_deref()
                    .or(item.detail.as_deref())
                    .unwrap_or(item.summary.as_str());
                (item.token.clone(), format!("{} · {detail}", item.summary))
            })
            .collect(),
        Candidates::Snooze(items) => items
            .iter()
            .map(|item| {
                (
                    item.replacement.clone(),
                    item.disabled_reason
                        .clone()
                        .unwrap_or_else(|| item.label.clone()),
                )
            })
            .collect(),
        Candidates::TaskTag(items) => items
            .iter()
            .map(|item| {
                let detail = item
                    .disabled_reason
                    .as_deref()
                    .unwrap_or(item.description.as_str());
                (item.tag.clone(), format!("{} · {detail}", item.summary))
            })
            .collect(),
        Candidates::Machine(items) => items
            .iter()
            .map(|item| (item.name.clone(), item.detail.clone()))
            .collect(),
        Candidates::PomodoroName(items) => items
            .iter()
            .map(|item| {
                if matches!(
                    context,
                    Some(
                        CompletionContext::PomodoroStartName
                            | CompletionContext::PomodoroPastName
                    )
                ) {
                    return pomodoro_start_name_line(item);
                }
                let name =
                    item.name.clone().unwrap_or_else(|| "unnamed".to_string());
                let slug = if item.replacement.is_empty() {
                    "-"
                } else {
                    &item.replacement
                };
                let time = item.time_range.as_deref().unwrap_or("planned");
                let badges = pomodoro_name_badges(item).join(" ");
                let detail = if badges.is_empty() {
                    format!("{slug}  {time}")
                } else {
                    format!("{slug}  {time}  {badges}")
                };
                (name, detail)
            })
            .collect(),
        Candidates::WikilinkNote(items) => items
            .iter()
            .map(|item| {
                (
                    item.replacement.clone(),
                    item.alias.as_ref().map_or_else(
                        || item.path.clone(),
                        |alias| format!("{}  alias {alias}", item.path),
                    ),
                )
            })
            .collect(),
        Candidates::WikilinkHeading(items) => items
            .iter()
            .map(|item| {
                (
                    item.replacement.clone(),
                    format!("{}  H{}", item.path, item.level),
                )
            })
            .collect(),
        Candidates::WikilinkBlock(items) => items
            .iter()
            .map(|item| {
                (
                    item.replacement.clone(),
                    item.preview.as_ref().map_or_else(
                        || item.path.clone(),
                        |preview| format!("{}  {}", item.path, preview),
                    ),
                )
            })
            .collect(),
        Candidates::WikilinkTask(items) => {
            items.iter().map(wikilink_task_line).collect()
        }
        Candidates::PastSegment(items) => items
            .iter()
            .map(|item| {
                let mut detail = format!("{} · {}m", item.label, item.minutes);
                if item.needs_repair {
                    detail.push_str(" · needs !");
                }
                (item.replacement.clone(), detail)
            })
            .collect(),
        Candidates::WorkLog(items) => items
            .iter()
            .map(|item| {
                (
                    item.replacement.clone(),
                    format!(
                        "{} use{} · last {}",
                        item.uses,
                        if item.uses == 1 { "" } else { "s" },
                        item.last_used
                    ),
                )
            })
            .collect(),
    }
}

/// One human line for a `wikilink_task` candidate: the insertable
/// `[[target#^id]]` (or a needs-ID marker) plus task text, locator,
/// group, `· closed DATE` on `--closed-tasks` rows, and any guard reason.
pub(super) fn wikilink_task_line(
    item: &WikilinkTaskCandidate,
) -> (String, String) {
    let mut detail = format!(
        "[{}] {}  · {}  · {}",
        item.status_symbol, item.text, item.locator, item.group
    );
    if let Some(closed) = &item.closed {
        detail.push_str(&format!("  · closed {closed}"));
    }
    if let Some(reason) = item.disabled_reason.as_deref() {
        detail.push_str(&format!("  · {reason}"));
    } else if item.requires_block_id {
        match item.block_id_suggestions.first() {
            Some(suggestion) => {
                detail.push_str(&format!(" · needs ID (^{suggestion})"))
            }
            None => detail.push_str(" · needs ID"),
        }
    }
    let label = if item.replacement.is_empty() {
        "…".to_string()
    } else {
        item.replacement.clone()
    };
    (label, detail)
}

/// Human row for one `pomodoro_start_name` candidate: the visible name
/// plus the row-kind label (start/next-up, new, again, name-it, running)
/// with its link count or time range.
pub(super) fn pomodoro_start_name_line(
    item: &PomodoroNameCandidate,
) -> (String, String) {
    let name = item.name.clone().unwrap_or_else(|| "unnamed".to_string());
    let links = match item.child_count {
        0 => "Empty".to_string(),
        1 => "1 link".to_string(),
        count => format!("{count} links"),
    };
    let detail = if item.requires_name {
        format!("name it · {links}")
    } else if item.creates_pomodoro && item.state == PomodoroState::Completed {
        match item.time_range.as_deref() {
            Some(range) => format!("again · last {range}"),
            None => "again".to_string(),
        }
    } else if item.creates_pomodoro {
        "new session".to_string()
    } else if item.time_range.is_some() {
        format!("running {}", item.time_range.as_deref().unwrap_or(""))
    } else if item.next_up {
        format!("next up · {links}")
    } else {
        format!("planned · {links}")
    };
    (name, detail)
}

pub(super) fn pomodoro_name_badges(
    item: &PomodoroNameCandidate,
) -> Vec<String> {
    let mut badges = Vec::new();
    if item.is_current {
        badges.push("current".to_string());
    }
    if item.match_count > 1 {
        badges.push(format!("{} matches", item.match_count));
    }
    if item.requires_name {
        badges.push("name it".to_string());
    }
    if item.creates_pomodoro {
        badges.push("create".to_string());
    }
    if item.suggested
        && let Some(label) = item.suggestion_label.as_deref()
    {
        badges.push(format!("suggested · {label}"));
    }
    badges
}

pub(super) fn context_label(context: CompletionContext) -> &'static str {
    match context {
        CompletionContext::Route => "route",
        CompletionContext::Section => "section",
        CompletionContext::Snooze => "snooze",
        CompletionContext::PomodoroBlockId => "pomodoro_block_id",
        CompletionContext::TaskBlockId => "task_block_id",
        CompletionContext::ProjectTaskBlockId => "project_task_block_id",
        CompletionContext::ProjectTaskMove => "project_task_move",
        CompletionContext::PomodoroName => "pomodoro_name",
        CompletionContext::PomodoroStartName => "pomodoro_start_name",
        CompletionContext::PomodoroPastName => "pomodoro_past_name",
        CompletionContext::PomodoroPastSegment => "pomodoro_past_segment",
        CompletionContext::WorkLog => "work_log",
        CompletionContext::Task => "task",
        CompletionContext::Drawer => "drawer",
        CompletionContext::NotebookSectionBullet => "notebook_section_bullet",
        CompletionContext::RecordSection => "record_section",
        CompletionContext::ActiveTask => "active_task",
        CompletionContext::TaskLink => "task_link",
        CompletionContext::TaskGoto => "task_goto",
        CompletionContext::NoteGoto => "note_goto",
        CompletionContext::TaskParent => "task_parent",
        CompletionContext::TaskDependency => "task_dependency",
        CompletionContext::BlockedTask => "blocked_task",
        CompletionContext::RelationTo => "relation_to",
        CompletionContext::RelationFrom => "relation_from",
        CompletionContext::RelationLabel => "relation_label",
        CompletionContext::TaskComplete => "task_complete",
        CompletionContext::PomodoroSplitBase => "pomodoro_split_base",
        CompletionContext::PomodoroSplitType => "pomodoro_split_type",
        CompletionContext::PomodoroMergeSrc => "pomodoro_merge_src",
        CompletionContext::PomodoroMergeDest => "pomodoro_merge_dest",
        CompletionContext::TaskType => "task_type",
        CompletionContext::Directive => "directive",
        CompletionContext::TaskTag => "task_tag",
        CompletionContext::SaseMachine => "sase_machine",
        CompletionContext::WikilinkNote => "wikilink_note",
        CompletionContext::WikilinkHeading => "wikilink_heading",
        CompletionContext::WikilinkBlock => "wikilink_block",
        CompletionContext::WikilinkTask => "wikilink_task",
        CompletionContext::RecordField => "record_field",
        CompletionContext::RecordValue => "record_value",
        CompletionContext::RecordTarget => "record_target",
        CompletionContext::RecordRef => "record_ref",
        CompletionContext::RecordTag => "record_tag",
    }
}

pub(super) fn success_json(result: &CaptureCompleteResult) -> String {
    serde_json::to_string(result).expect("serialize capture complete result")
}

pub(super) fn print_error(
    error: &CompleteError,
    output_format: OutputFormat,
) -> i32 {
    match output_format {
        OutputFormat::Human => eprintln!("{COMMAND_NAME}: {}", error.message),
        OutputFormat::Json => {
            println!("{}", json!({ "ok": false, "error": error.message }))
        }
    }
    error.kind.exit_code()
}
