//! Cutting the tasks that exist out of a template's draft.
//!
//! The draft stays the text its author wrote. Whole lines of existing tasks
//! go, links to them are rewritten in place, and the result is parsed again to
//! prove that the tasks which are left still say the same.

use std::ops::Range;

use super::{
    grammar::{Grammar, Link, LinkTarget},
    item_named, Problem, TaskState, TemplatePlan,
};

/// What happens to one link of a task that is added.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Fate {
    Keep,
    /// The other task exists and is open: name it where it is.
    PointAt {
        note: String,
        block_id: String,
    },
    /// The other task is finished, so there is nothing to wait for.
    Drop,
}

/// A link of an added task to one that is finished. The draft leaves it out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DroppedLink {
    /// The added task, by its place in the plan.
    pub(super) task: usize,
    /// The finished task, by its place in the plan.
    pub(super) target: usize,
    /// The marker as the template has it.
    pub(super) marker: String,
}

/// One change inside a line that stays.
struct Edit {
    range: Range<usize>,
    text: String,
}

/// `plan`'s draft without the tasks that exist.
pub(super) fn remaining(
    grammar: &Grammar<'_>,
    plan: &TemplatePlan,
) -> Result<String, Problem> {
    if plan.missing() == 0 {
        return Ok(String::new());
    }
    let is_whole = plan.missing() == plan.tasks.len();
    if is_whole && plan.into.is_none() {
        return Ok(plan.text.clone());
    }
    let cuts = cut_lines(plan);
    let mut text = apply(&plan.text, &cuts, &link_edits(plan));
    if let Some(route) = missing_declaration(plan, &cuts) {
        text.push_str(&format!("\n\n@@{route}"));
    }
    if says_the_same(grammar, plan, &text) {
        return Ok(text);
    }
    Err(Problem::new(
        "draft_not_separable",
        None,
        "the tasks that exist can't be cut out of this draft; start each \
         task on its own line, with a blank line between tasks",
    ))
}

/// The links that [`remaining`] leaves out because their task is finished.
pub(super) fn dropped_links(plan: &TemplatePlan) -> Vec<DroppedLink> {
    let items = &plan.draft.items;
    let mut dropped = Vec::new();
    for (task, item) in items.iter().enumerate() {
        if !is_added(plan, task) {
            continue;
        }
        for link in &item.links {
            if let LinkTarget::InDraft(id) = &link.target
                && let Some(target) = item_named(items, id)
                && fate(plan, link) == Fate::Drop
            {
                dropped.push(DroppedLink {
                    task,
                    target,
                    marker: plan.text[link.span.clone()].to_owned(),
                });
            }
        }
    }
    dropped
}

fn is_added(plan: &TemplatePlan, item: usize) -> bool {
    plan.tasks[item].state.is_added()
}

/// The lines of every task that exists, and of a list that loses all of its
/// tasks. Alone, its header would pull in the note's other tasks.
fn cut_lines(plan: &TemplatePlan) -> Vec<Range<usize>> {
    let items = &plan.draft.items;
    let mut cuts = Vec::new();
    for (index, item) in items.iter().enumerate() {
        if is_added(plan, index) {
            continue;
        }
        cuts.push(item.lines.clone());
        let Some(header) = &item.header else {
            continue;
        };
        let is_empty = items
            .iter()
            .enumerate()
            .filter(|(_, other)| other.header.as_ref() == Some(header))
            .all(|(other, _)| !is_added(plan, other));
        if is_empty {
            cuts.push(header.clone());
        }
    }
    cuts
}

fn fate(plan: &TemplatePlan, link: &Link) -> Fate {
    let LinkTarget::InDraft(id) = &link.target else {
        return Fate::Keep;
    };
    let Some(target) = item_named(&plan.draft.items, id) else {
        return Fate::Keep;
    };
    let task = &plan.tasks[target];
    match (task.state, &task.existing) {
        (TaskState::Open, Some(found)) => Fate::PointAt {
            note: found.path.with_extension("").display().to_string(),
            block_id: found.block_id.clone(),
        },
        (TaskState::Closed | TaskState::Archived, _) => Fate::Drop,
        _ => Fate::Keep,
    }
}

fn link_edits(plan: &TemplatePlan) -> Vec<Edit> {
    let text = &plan.text;
    let links = plan
        .draft
        .items
        .iter()
        .enumerate()
        .filter(|(index, _)| is_added(plan, *index))
        .flat_map(|(_, item)| &item.links);
    links
        .filter_map(|link| match fate(plan, link) {
            Fate::Keep => None,
            Fate::PointAt { note, block_id } => {
                let LinkTarget::InDraft(id) = &link.target else {
                    return None;
                };
                // Only the sigil stands before the `^` of `~^id`.
                let caret =
                    link.span.start + text[link.span.clone()].find('^')?;
                Some(Edit {
                    range: caret..caret + 1 + id.len(),
                    text: format!("{note}:{block_id}"),
                })
            }
            Fate::Drop => Some(Edit {
                range: with_one_space(text, &link.span),
                text: String::new(),
            }),
        })
        .collect()
}

/// `span` with one of the spaces around it, so that none is left double.
fn with_one_space(text: &str, span: &Range<usize>) -> Range<usize> {
    if text[..span.start].ends_with(' ') {
        span.start - 1..span.end
    } else if text[span.end..].starts_with(' ') {
        span.start..span.end + 1
    } else {
        span.clone()
    }
}

/// `text` without the lines in `cuts`, with `edits` made in the others.
fn apply(text: &str, cuts: &[Range<usize>], edits: &[Edit]) -> String {
    let mut kept: Vec<String> = Vec::new();
    let mut follows_cut = false;
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let range = start..start + line.len();
        start = range.end;
        if cuts.iter().any(|cut| cut.contains(&range.start)) {
            follows_cut = true;
            continue;
        }
        let is_blank = line.trim().is_empty();
        let after_blank = kept.last().is_none_or(|line| line.trim().is_empty());
        if is_blank && follows_cut && after_blank {
            continue;
        }
        follows_cut = follows_cut && is_blank;
        let edited = edit_line(line, range, edits);
        // A line that held only a dropped link would split the task.
        if is_blank || !edited.trim().is_empty() {
            kept.push(edited);
        }
    }
    kept.concat().trim_end().to_owned()
}

fn edit_line(line: &str, range: Range<usize>, edits: &[Edit]) -> String {
    let mut own: Vec<&Edit> = edits
        .iter()
        .filter(|edit| range.contains(&edit.range.start))
        .collect();
    own.sort_by_key(|edit| std::cmp::Reverse(edit.range.start));
    let mut line = line.to_owned();
    for edit in own {
        let start = edit.range.start - range.start;
        let end = edit.range.end - range.start;
        line.replace_range(start..end, &edit.text);
    }
    line
}

/// The `@@note` line the rest of the draft needs: the author's own, when it
/// was cut with a task, or the note the caller chose.
fn missing_declaration<'p>(
    plan: &'p TemplatePlan,
    cuts: &[Range<usize>],
) -> Option<&'p str> {
    let Some(global) = &plan.draft.global else {
        return plan.into.as_deref();
    };
    let is_cut = cuts.iter().any(|cut| cut.contains(&global.span.start));
    is_cut.then_some(&*global.route)
}

/// Whether `text` creates exactly the added tasks of `plan`, in the notes and
/// with the links they should have.
fn says_the_same(
    grammar: &Grammar<'_>,
    plan: &TemplatePlan,
    text: &str,
) -> bool {
    let Ok(draft) = grammar.read(text) else {
        return false;
    };
    let expected = (0..plan.tasks.len()).filter(|item| is_added(plan, *item));
    let found = draft.items.iter().zip(&draft.meaning);
    draft.items.len() == plan.missing()
        && expected.zip(found).all(|(index, (item, meaning))| {
            let links =
                plan.draft.items[index].links.iter().filter_map(|link| {
                    match fate(plan, link) {
                        Fate::Keep => Some(link.target.clone()),
                        Fate::PointAt { note, block_id } => {
                            Some(LinkTarget::InVault { note, block_id })
                        }
                        Fate::Drop => None,
                    }
                });
            *meaning == plan.draft.meaning[index]
                && item.route == plan.tasks[index].route
                && item
                    .links
                    .iter()
                    .map(|link| &link.target)
                    .eq(links.collect::<Vec<_>>().iter())
        })
}
