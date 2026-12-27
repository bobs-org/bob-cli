//! Successor-label authoring indication for `capture-complete`.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use super::{
    cancel::{self, ResolvedSource},
    model::{RelationSuccessor, RelationSuccessorTask},
};
use crate::native::{
    agents::{
        links::configured_folder,
        requests::{AgentWaitJson, DraftVault, End, LinkWait},
        waits::{Reason, State, WaitRule},
    },
    capture, capture_active_tasks, capture_language, config,
    config::relations::LabelEffect,
    note_tasks::TaskStatusType,
    pomodoro,
    relation_labels::relation_label_key,
    task_complete::relation_successors::{
        copy::{self, ReleaseState},
        RelationAgents,
    },
    task_relations::label::normalize_relation_label,
    walks::agents::AgentNotes,
};

pub(super) fn plan_relation_successor(
    bob_dir: &Path,
    raw_text: &str,
    separator: usize,
    editor_item: Option<&capture_language::EditorItemParse>,
    query: &str,
    policy: &config::RelationsConfig,
) -> Option<RelationSuccessor> {
    let typed = normalize_relation_label(query).ok()?;
    let key = relation_label_key(&typed);
    let offers = policy.is_successor_label(&key);
    let holds = policy.is_agent_wait_label(&key);
    let inverse = policy
        .label_for_inverse(&key)
        .filter(|(_, effect)| *effect == LabelEffect::Successor);
    if !offers && !holds && inverse.is_none() {
        return None;
    }
    let (_, direction, _) =
        capture_language::relation_label_token_at(raw_text, separator)?;
    let source = cancel::resolve_source(
        bob_dir,
        raw_text,
        separator,
        direction,
        editor_item,
    )?;
    let target =
        resolve_target(bob_dir, raw_text, separator, direction, editor_item)?;

    let link = holds
        .then(|| agent_wait(bob_dir, policy, &key, &source, &target))
        .flatten();
    let is_held = link.as_ref().is_some_and(|link| link.is_tagged);
    let is_loop = link
        .as_ref()
        .is_some_and(|link| link.wait.reason == Reason::Loop);
    let mut agent_wait_json = None;
    let (verdict, message, hint) = if !is_held
        && offers
        && has_agent(bob_dir, &source)
    {
        // Bob never offers a task that an agent has.
        let hint = copy::agent_has_source_hint(&source.text);
        (None, None, Some(hint))
    } else if let Some(link) = &link
        && (is_held
            || is_loop
            || !offers
            || release_state(bob_dir, &target).is_none())
    {
        // A parked task has not landed, so the label still has work to do.
        let has_landed = is_held && link.wait.state == State::Finished;
        let verdict = if has_landed || target.status_type.is_terminal() {
            "already_closed"
        } else {
            "offers"
        };
        let message = link.message(&source.text, offers);
        (offers.then_some(verdict), Some(message), None)
    } else if offers {
        let state = release_state(bob_dir, &target);
        let (verdict, message) = match state {
            Some(ReleaseState::Parked) => (
                "already_parked",
                copy::release_caveat(
                    ReleaseState::Parked,
                    &target.text,
                    Some(&source.text),
                ),
            ),
            Some(ReleaseState::Closed) => (
                "already_closed",
                copy::release_caveat(ReleaseState::Closed, &target.text, None),
            ),
            None => (
                "offers",
                copy::capture_complete_verdict(&source.text, &target.text),
            ),
        };
        (Some(verdict), Some(message), None)
    } else {
        let (label, _) = inverse?;
        (
            None,
            None,
            Some(copy::inverse_hint(&typed, &source.text, label)),
        )
    };

    if let Some(link) = link {
        agent_wait_json = Some(AgentWaitJson {
            tagged: link.is_tagged,
            wait: link.wait,
            message: None,
        });
    }
    Some(RelationSuccessor {
        source: endpoint(&source),
        target: endpoint(&target),
        verdict,
        message,
        hint,
        agent_wait: agent_wait_json,
    })
}

/// How the link would hold the source's agent. It reads the two notes and
/// the notes their links lead to, and never searches the vault for others.
fn agent_wait(
    bob_dir: &Path,
    policy: &config::RelationsConfig,
    key: &str,
    source: &ResolvedSource,
    target: &ResolvedSource,
) -> Option<LinkWait> {
    // A list with a mistake in it starts no agent, and its warning says so.
    let rule = WaitRule::from_config(policy).ok()?;
    let vault = DraftVault::new(bob_dir, [], &rule);
    vault
        .waits()
        .link(rule.name_of(key)?, end(source), end(target))
}

fn end(task: &ResolvedSource) -> End<'_> {
    match task.block_id.as_deref().filter(|_| !task.is_new) {
        Some(block_id) => End::Task {
            path: Path::new(&task.path),
            block_id,
        },
        None => End::New(&task.text),
    }
}

/// The source is tagged, or an agent it links is not over yet.
fn has_agent(bob_dir: &Path, source: &ResolvedSource) -> bool {
    let line = if source.is_new {
        &source.text
    } else {
        &source.raw_line
    };
    let folder = configured_folder();
    RelationAgents::read(
        std::iter::once(line.as_str()),
        &mut AgentNotes::new(bob_dir, folder),
        folder,
        BTreeSet::new(),
    )
    .has_agent(line)
}

fn resolve_target(
    bob_dir: &Path,
    raw_text: &str,
    separator: usize,
    direction: capture_language::RelationDirection,
    editor_item: Option<&capture_language::EditorItemParse>,
) -> Option<ResolvedSource> {
    let item = editor_item?;
    match direction {
        capture_language::RelationDirection::To => {
            let (_, note, block_id) =
                cancel::token_target(raw_text, separator)?;
            cancel::read_task_source(bob_dir, &note, &block_id, false)
        }
        capture_language::RelationDirection::From => {
            let owner = item.dependency_target.as_ref()?;
            match owner.kind {
                capture_language::DependencyTargetKind::NewTask => {
                    let route = owner
                        .route
                        .as_deref()
                        .unwrap_or_else(|| capture::inbox_route());
                    Some(ResolvedSource {
                        path: capture::route_label(route),
                        block_id: None,
                        text: item.body.clone(),
                        status_symbol: ' ',
                        status_name: cancel::status_name_for(bob_dir, ' '),
                        status_type: TaskStatusType::Todo,
                        project_open_tasks: None,
                        project_open_subprojects: None,
                        raw_line: String::new(),
                        is_new: true,
                        blocks_dependents: Vec::new(),
                    })
                }
                capture_language::DependencyTargetKind::ExistingTask => {
                    cancel::read_task_source(
                        bob_dir,
                        owner.route.as_deref()?,
                        owner.block_id.as_deref()?,
                        false,
                    )
                }
            }
        }
    }
}

/// `Some(Parked)` requires a readable current ledger so an unavailable
/// day file cannot turn an uncertain target into a false caveat.
fn release_state(
    bob_dir: &Path,
    target: &ResolvedSource,
) -> Option<ReleaseState> {
    if target.status_type.is_terminal()
        || crate::native::done_archive::is_archive_path(Path::new(&target.path))
    {
        return Some(ReleaseState::Closed);
    }
    if target.status_symbol != '/' {
        return None;
    }
    let mut warnings = Vec::new();
    let ledger = capture_active_tasks::read_ledger(
        &pomodoro::day_file_for(bob_dir),
        &mut warnings,
    );
    if !warnings.is_empty() {
        return None;
    }
    let block_id = target.block_id.as_deref()?;
    let route = task_route(&target.path);
    if ledger.position(&(route, block_id.to_string())).is_none() {
        Some(ReleaseState::Parked)
    } else {
        None
    }
}

fn endpoint(task: &ResolvedSource) -> RelationSuccessorTask {
    RelationSuccessorTask {
        path: task.path.clone(),
        block_id: task.block_id.clone(),
        text: task.text.clone(),
        status_symbol: task.status_symbol,
        status_name: task.status_name.clone(),
    }
}

fn task_route(path: &str) -> String {
    let mut route = PathBuf::from(path);
    route.set_extension("");
    route.to_string_lossy().replace('\\', "/")
}
