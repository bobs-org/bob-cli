//! What a draft means for the agents that wait (`docs/task-relations.md` §24).
//!
//! A new link with a label that holds agents says what it waits for, and a
//! completion says which agents nothing holds any more. An agent that cannot
//! start yet also gets no machine yet. All of them ask dispatch's own rule,
//! over the notes as the draft leaves them.

use std::cell::{LazyCell, RefCell};

use super::{
    agent_needs::tags_agent,
    machine::Held,
    plan::{existing_edit_target, relative_target},
    relation_sources::staged_markdown_overlay,
    todo_rows::FoundBy,
    *,
};
use crate::native::agents::{
    links::configured_folder,
    requests::{
        task_lane, AgentWaitJson, DraftVault, End, Lane, Tagged, TaskAt,
    },
    waits::{title_of, State, WaitRule},
};
use crate::native::capture_language::RelationDirection;
use crate::native::relation_labels::relation_label_key;
use crate::native::task_complete::relation_successors::copy;

/// A tagged task that this capture's completions leave with nothing to wait
/// for, so dispatch starts its agent next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct AgentStartJson {
    pub(super) note_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) block_id: Option<String>,
    /// One-based, in the note as this capture leaves it.
    pub(super) line: usize,
    pub(super) text: String,
    /// The tasks it waited for that this capture completed.
    pub(super) after: Vec<RelationTargetJson>,
}

/// Which of the items at `positions` cannot start yet, as far as the draft and
/// the notes before it show. [`judge`] has the last word: the draft can also
/// finish a task, block one, or move it.
pub(super) fn guess(
    ctx: &DependencyContext,
    bob_dir: &Path,
    items: &[ParsedCaptureItem],
    positions: &[usize],
) -> Held {
    // Most items link nothing, and need neither the setting nor a note.
    let vault =
        LazyCell::new(|| DraftVault::new(bob_dir, [], ctx.agent_waits()));
    let waits = LazyCell::new(|| RefCell::new(vault.waits()));
    let holds = |relation: &ParsedRelation| {
        let key = relation.label.as_deref().map(relation_label_key);
        let Some(label) = key
            .filter(|_| relation.direction == RelationDirection::To)
            .and_then(|key| ctx.agent_waits().name_of(&key))
        else {
            return false;
        };
        let target = End::Task {
            path: &relative_target(Some(&relation.note)),
            block_id: &relation.block_id,
        };
        relation.draft_ref.is_some()
            || waits
                .borrow_mut()
                .link(label, End::New(""), target)
                .is_none_or(|link| link.wait.state != State::Finished)
    };
    let is_held = |item: &ParsedCaptureItem| {
        let parsed = &item.parsed;
        let was_held = existing_edit_target(parsed).is_ok_and(|(route, id)| {
            let note = relative_target(Some(route));
            waits.borrow_mut().is_held(&note, TaskAt::BlockId(id))
        });
        was_held
            || tags_agent(item)
                && (!parsed.dependencies.is_empty()
                    || parsed.relations.iter().any(holds))
    };
    positions
        .iter()
        .copied()
        .filter(|at| is_held(&items[*at]))
        .collect()
}

/// The task of one drafted item, in the note that it ends up in.
pub(super) struct DraftedTask {
    /// Its item's place in the draft.
    pub(super) position: usize,
    /// Vault-relative.
    pub(super) note: PathBuf,
    pub(super) found_by: FoundBy,
}

/// Fill in `agent_wait` on every new link whose label holds agents, and
/// return which of `tasks` ask for an agent that cannot start yet. Runs once
/// every write of the draft is staged.
pub(super) fn judge(
    ctx: &DependencyContext,
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    items: &mut [PlannedCaptureItem],
    tasks: &[DraftedTask],
) -> Held {
    let mut updates = items
        .iter_mut()
        .flat_map(|item| &mut item.result.relation_updates)
        .filter(|update| {
            update.label.is_some()
                && matches!(
                    update.action,
                    RelationAction::Added | RelationAction::Relabeled
                )
        })
        .peekable();
    // A draft with neither never reads the setting. A Blocked task is held
    // whatever the setting says.
    if tasks.is_empty()
        && (updates.peek().is_none() || ctx.agent_waits().is_empty())
    {
        return Held::new();
    }
    let rule = ctx.agent_waits();
    let staged = staged_markdown_overlay(bob_dir, planner)
        .into_iter()
        .filter_map(|(path, text)| Some((path, text?)));
    let vault = DraftVault::new(bob_dir, staged, rule);
    let mut waits = vault.waits();
    for update in updates {
        let key = relation_label_key(update.label.as_deref().unwrap_or(""));
        let Some(label) = rule.name_of(&key) else {
            continue;
        };
        let target = End::Task {
            path: Path::new(&update.target.path),
            block_id: &update.target.block_id,
        };
        let Some(link) = waits.link(label, source_end(update), target) else {
            continue;
        };
        let offers =
            ctx.successor_labels().iter().any(|label| label.key == key);
        // The warning about a target that is parked or closed already says
        // what an untagged source has to expect.
        let is_released = matches!(
            update.offer_effect,
            Some(
                RelationOfferEffect::AlreadyParked
                    | RelationOfferEffect::AlreadyClosed
            )
        );
        let message = (link.is_tagged || !is_released)
            .then(|| link.message(&update.source.text, offers));
        update.agent_wait = Some(AgentWaitJson {
            tagged: link.is_tagged,
            wait: link.wait,
            message,
        });
    }
    tasks
        .iter()
        .filter(|task| {
            let at = match &task.found_by {
                FoundBy::BlockId(id) => TaskAt::BlockId(id),
                FoundBy::Line(line) => TaskAt::Line(*line),
            };
            waits.is_held(&task.note, at)
        })
        .map(|task| task.position)
        .collect()
}

/// The source of a link, also when this capture creates it.
pub(super) fn source_end(update: &RelationUpdateJson) -> End<'_> {
    let block_id = match &update.new_source {
        Some(NewSource::Unnamed(line)) => return End::New(line),
        Some(NewSource::Named(block_id)) => block_id,
        None => &update.source.block_id,
    };
    End::Task {
        path: Path::new(&update.source.path),
        block_id,
    }
}

/// Every agent that nothing holds once this batch is written, because the
/// batch completes what it waited for. It also marks the completed tasks, so
/// that their own lines can say so.
pub(super) fn find_agent_starts(
    request: &CaptureRequest,
    batch: &mut PlannedCaptureBatch,
) -> Vec<AgentStartJson> {
    let bob_dir = request.bob_dir.as_path();
    // A list with a mistake in it starts no agent.
    let rule = WaitRule::load().unwrap_or_default();
    if rule.is_empty() {
        return Vec::new();
    }
    let changes = note_changes(bob_dir, batch);
    let settings = note_tasks::read_settings(bob_dir);
    let done = completed_tasks(bob_dir, batch, &changes, &settings);
    if done.is_empty() {
        return Vec::new();
    }
    let staged = changes
        .iter()
        .map(|change| (change.relative.to_path_buf(), change.after.to_owned()));
    let vault = DraftVault::new(bob_dir, staged, &rule);
    let mut waits = vault.waits();
    let mut starts = Vec::new();
    for task in waits.startable() {
        let holds = waits.waits_for(&task.path, task.line);
        if holds.iter().any(|wait| wait.state != State::Finished) {
            continue;
        }
        let mut seen = BTreeSet::new();
        let after: Vec<_> = holds
            .iter()
            .flat_map(|wait| {
                wait.through
                    .iter()
                    .map(String::as_str)
                    .chain(wait.locator.as_deref())
            })
            .filter(|locator| seen.insert(*locator))
            .filter_map(|locator| done.get(locator))
            .cloned()
            .collect();
        if !after.is_empty() {
            starts.push(agent_start(task, after));
        }
    }
    for start in &starts {
        // One agent counts once, on the last task it waited for.
        if let Some(last) = start.after.last() {
            mark_start(&mut batch.items, last);
        }
    }
    starts
}

fn agent_start(task: Tagged, after: Vec<RelationTargetJson>) -> AgentStartJson {
    AgentStartJson {
        note_path: display_relative(&task.path),
        block_id: task.block_id,
        line: task.line + 1,
        text: title_of(&task.description, configured_folder()),
        after,
    }
}

/// The tasks that this batch turns Done, by locator. A task that starts out
/// Done held nobody.
fn completed_tasks(
    bob_dir: &Path,
    batch: &PlannedCaptureBatch,
    changes: &[NoteChange<'_>],
    settings: &note_tasks::NoteTaskSettings,
) -> BTreeMap<String, RelationTargetJson> {
    let mut done = BTreeMap::new();
    newly_closed(
        bob_dir,
        &batch.task_lineage,
        changes,
        settings,
        |relative, task, block_id| {
            if task_lane(task) == Lane::Done {
                let path = display_relative(relative);
                done.insert(
                    format!("{path}#^{block_id}"),
                    RelationTargetJson {
                        note_path: path.clone(),
                        block_id: block_id.to_owned(),
                        text: title_of(&task.description, configured_folder()),
                    },
                );
            }
        },
    );
    done
}

/// Newly terminal, addressable tasks. Moving, reordering or editing a
/// previously closed task does not count as another close.
pub(super) fn newly_closed(
    bob_dir: &Path,
    lineage: &TaskLineage,
    changes: &[NoteChange<'_>],
    settings: &note_tasks::NoteTaskSettings,
    mut visit: impl FnMut(&Path, &note_tasks::NoteTask, &str),
) {
    let mut scans = super::agent_todos::Scans::new(settings);
    let before: HashMap<PathBuf, _> = changes
        .iter()
        .map(|change| (bob_dir.join(change.relative), scans.of(change.before)))
        .collect();
    for change in changes {
        let scan = scans.of(change.after);
        // Only a task with a block ID can be waited for.
        let mut closed = scan
            .tasks()
            .iter()
            .filter(|task| {
                matches!(task_lane(task), Lane::Done | Lane::Cancelled)
            })
            .filter_map(|task| Some((task, task.block_id.as_deref()?)))
            .peekable();
        if closed.peek().is_none() {
            continue;
        }
        let origins = lineage.origins_with_scans(
            &bob_dir.join(change.relative),
            change.before,
            change.after,
            &mut scans,
        );
        for (task, block_id) in closed {
            let was_open = origins
                .get(&task.line_index)
                .and_then(|(note, line)| before.get(note)?.task_at(*line))
                .is_some_and(|task| !task_lane(task).is_closed());
            if was_open {
                visit(change.relative, task, block_id);
            }
        }
    }
}

/// Count one agent on the line that reports `task` as completed. A task that
/// no line reports keeps its agent for the summary at the end.
fn mark_start(items: &mut [PlannedCaptureItem], task: &RelationTargetJson) {
    let summaries = |item: &mut CaptureItemResult| -> Option<()> {
        let own = item.task_complete.iter_mut();
        let related = item
            .relation_completes
            .iter_mut()
            .map(|complete| &mut complete.task_complete);
        if let Some(summary) = own.chain(related).find(|summary| {
            summary.note_path == task.note_path
                && summary.block_id == task.block_id
        }) {
            summary.starts_agents += 1;
            return Some(());
        }
        let past = item.pomodoro_past.as_mut().map(|past| &mut *past.close);
        let row = item
            .pomodoro_close
            .iter_mut()
            .chain(past)
            .flat_map(|close| &mut close.tasks)
            .find(|row| {
                row.relative_target.as_deref() == Some(&task.note_path)
                    && row.block_id == task.block_id
            })?;
        row.starts_agents += 1;
        Some(())
    };
    let _ = items
        .iter_mut()
        .map(|item| &mut item.result)
        .find_map(summaries);
}

/// How many agents the lines of `item` already name.
fn starts_on_lines(item: &CaptureItemResult) -> usize {
    let own = item
        .task_complete
        .iter()
        .map(|summary| summary.starts_agents);
    let related = item
        .relation_completes
        .iter()
        .map(|complete| complete.task_complete.starts_agents);
    let past = item.pomodoro_past.as_ref().map(|past| &*past.close);
    let closed = item
        .pomodoro_close
        .iter()
        .chain(past)
        .flat_map(|close| &close.tasks)
        .map(|row| row.starts_agents);
    own.chain(related).chain(closed).sum()
}

/// The separate `⧗ starts ...` line for agents that no completion line
/// named, such as those behind a subtask that closed with its parent.
pub(super) fn unnamed_starts_line<'a>(
    total: usize,
    items: impl IntoIterator<Item = &'a CaptureItemResult>,
) -> Option<String> {
    let named: usize = items.into_iter().map(starts_on_lines).sum();
    let count = total.saturating_sub(named);
    (count > 0).then(|| {
        format!("  ⧗{}", copy::starts_agents(count).replacen(" ·", "", 1))
    })
}
