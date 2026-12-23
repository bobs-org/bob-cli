//! Whether a merge's target may adopt an answer: only a question task does.

use super::{
    super::{
        config::PlanConfig,
        note_tasks::NoteTaskSettings,
        pomodoro_homes::{HomeResolver, IndexedHomeSource},
        questions::is_question_task,
        task_answer::may_hold_answer,
        task_children::{classify_direct_children, TaskChildKind},
        task_locator::{self, LocatedTask, TaskLocator},
        task_move::VaultSnapshot,
        vault_links::NoteIndex,
    },
    types::{locator_text, MergeContainer},
};

/// [`super::MergeContext::target_is_question`] for these sources and target,
/// read from `snapshot`: a target the same draft typed or created counts as
/// it is staged there. Drawers and sections never adopt.
///
/// `config` is asked for only when a source holds an answer, because the
/// flag changes nothing in any other merge.
pub(crate) fn target_is_question<'c>(
    snapshot: &VaultSnapshot,
    note_index: &NoteIndex,
    settings: &NoteTaskSettings,
    sources: &[TaskLocator],
    target: &MergeContainer,
    config: impl FnOnce() -> &'c PlanConfig,
) -> bool {
    let MergeContainer::Task(target) = target else {
        return false;
    };
    // A locator that names no task is the planner's to refuse.
    let find = |locator: &TaskLocator| -> Option<(LocatedTask, &str)> {
        let found = task_locator::resolve_task(
            &snapshot.notes,
            &locator_text(locator),
            settings,
        )
        .ok()?;
        let contents = snapshot.notes.get(&found.path)?;
        Some((found, contents))
    };
    let holds_answer = |source: &TaskLocator| {
        find(source).is_some_and(|(found, contents)| {
            may_hold_answer(contents)
                && classify_direct_children(contents, &found.task, settings)
                    .iter()
                    .any(|child| child.kind == TaskChildKind::Answer)
        })
    };
    if !sources.iter().any(holds_answer) {
        return false;
    }
    let cfg = config();
    if cfg.question_type().is_none() {
        return false;
    }
    let Some((found, contents)) = find(target) else {
        return false;
    };
    let line = contents.lines().nth(found.task.line_index);
    let mut resolver = HomeResolver::new(IndexedHomeSource::from_notes(
        note_index,
        &snapshot.notes,
    ));
    line.is_some_and(|line| {
        is_question_task(&mut resolver, cfg, &found.path, line)
    })
}
