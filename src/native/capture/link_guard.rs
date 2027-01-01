//! Link-guard assessment for gestures that would create or keep a live
//! Task Link (`docs/task-dependencies.md` §13.5 gesture rule, PDG1–PDG6).
//!
//! A gesture that would link a task which is Blocked after the gesture
//! follows one rule:
//!
//! - only the task's own future `scheduled` blocks it → pull forward as
//!   today (retire the schedule, link it; PDG2);
//! - only its own open prerequisites block it (and the §13.5.1 gate
//!   passes) → drop those links, then link (PDG18–PDG22);
//! - any other dependency or project-dependency reason → do not link;
//!   promote the open prerequisites (own plus inherited) and report it
//!   (PDG1, PDG23–PDG25);
//! - a `project_schedule` reason without a dependency reason → do not
//!   link; report the project date (PDG3);
//! - a `^prj` target whose only reason is its own date → refuse, with
//!   "move the project date from the `^prj` Schedule action": never a
//!   pull-forward, which would silently unblock the project and strand
//!   residents' copies (PDG6).
//! - a tagged `^prj` or a resident of a note whose `^prj` is tagged →
//!   do not link; the `project` reason names the owning ancestor and
//!   the seeds are that ancestor chain's open projected prerequisites
//!   (PDG15). PDG2/PDG6 never apply while the inherited reason exists.
//!
//! Reasons derive from the staged capture graph (line links plus
//! openness plus inline dates), never from the `[?]` cache (§13.3).
//! Reconcile stays the authority: a missed immediate write is repaired
//! within one reconcile interval.

use std::collections::BTreeMap;

use super::*;
use crate::native::capture_dependency_tasks::has_prj_is_blocked_tag;
use crate::native::project_dependencies::{
    project_ancestors, project_parent_target, resolve_project_parent,
    BlockReason, ProjectContext,
};
use crate::native::projects::edits::normalize_prj_is_blocked_tag;
use crate::native::task_status_hooks;
use crate::native::vault_links::NoteIndex;

/// One effective-blocking reason behind a guard verdict: its §13.9
/// kind for JSON plus a human label for terminal output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BlockedReason {
    pub(super) kind: &'static str,
    pub(super) label: String,
}

/// What a link gesture does about its target's effective reasons.
pub(super) enum LinkGuardVerdict {
    /// No reasons: link as today.
    Link,
    /// Only the target's own future `scheduled` (and not a `^prj`):
    /// the existing `plan_task_link` pull-forward retires it.
    PullForward,
    /// Blocked: skip the link, promote the seeds, report. Boxed: the
    /// plan carries the whole staged graph.
    Consume(Box<ConsumePlan>),
    /// A capture-only candidate drop. The staged writer checks the
    /// managed Depends-On line before applying it.
    DropDependencies(Box<DropPlan>),
}

/// A consumption decision: the reasons to report, the open
/// prerequisite identities (own plus inherited `^prj` links) to
/// promote, the lane to raise them to, and the staged graph to
/// promote along.
pub(super) struct ConsumePlan {
    pub(super) reasons: Vec<BlockedReason>,
    pub(super) seeds: Vec<(String, String)>,
    pub(super) lane: u8,
    pub(super) graph: DependencyGraph,
    pub(super) drop_refused: Option<&'static str>,
}

/// Candidate dependency drop plus the unchanged consumption fallback
/// used when the staged line fails the G5 shape check.
pub(super) struct DropPlan {
    pub(super) open_prerequisites: Vec<(String, String)>,
    pub(super) dependent_digest: String,
    pub(super) index: NoteIndex,
    pub(super) fallback: ConsumePlan,
}

/// Whether this task has any local dependency input that needs openness
/// resolution. A non-empty field or a managed Depends-On link makes the
/// full graph necessary; no such input proves the task has no local
/// dependency blocker.
fn has_dependency_inputs(
    contents: &str,
    task: &task_status_hooks::TaskLine,
) -> bool {
    let lines: Vec<&str> = contents.lines().collect();
    let Some(line) = lines.get(task.line_index).copied() else {
        return true;
    };
    let metadata =
        task_status_hooks::task_metadata(line, task.block_id.as_deref());
    if !metadata.depends_on.is_empty() {
        return true;
    }
    let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
    let Some(child) =
        crate::native::task_dependencies::parse::dependency_child_of(
            &lines,
            &fenced,
            task.line_index,
        )
    else {
        return false;
    };
    match &child.parsed {
        crate::native::task_dependencies::parse::DependencyLine::Accepted {
            links,
            ..
        } => !links.is_empty(),
        crate::native::task_dependencies::parse::DependencyLine::Empty => false,
        crate::native::task_dependencies::parse::DependencyLine::Malformed
        | crate::native::task_dependencies::parse::DependencyLine::NotALine => {
            true
        }
    }
}

/// The note whose `^prj` governs a task: the task's own note, or the owner
/// of the idea note it is parked in.
struct ProjectNote {
    relative: PathBuf,
    contents: String,
    context: ProjectContext,
    tasks: Vec<task_status_hooks::TaskLine>,
}

impl ProjectNote {
    fn read(
        ctx: &DependencyContext,
        relative: PathBuf,
        contents: String,
    ) -> Self {
        let file = task_status_hooks::FileScan {
            path: relative.clone(),
            tasks: task_status_hooks::parse_tasks(&contents, ctx.settings()),
            relative_path: relative,
            contents,
        };
        Self {
            context: ProjectContext::for_note(&file),
            relative: file.relative_path,
            contents: file.contents,
            tasks: file.tasks,
        }
    }

    /// The owner of `note` when `note` is an idea note.
    fn owner_of(
        ctx: &DependencyContext,
        planner: &mut CaptureBatchPlanner,
        bob_dir: &Path,
        note: &Self,
    ) -> Option<Self> {
        let owner = super::idea_pairs::owner(
            planner,
            bob_dir,
            &note.relative,
            &note.contents,
        )?;
        let contents = optional_note_text(planner, bob_dir, &owner)?;
        Some(Self::read(ctx, owner, contents))
    }

    fn project_task(&self) -> Option<&task_status_hooks::TaskLine> {
        self.tasks.get(self.context.project_task_index()?)
    }

    /// Tag proxy: `#prj_is_blocked` on `^prj` means this project inherits.
    fn is_tagged(&self) -> bool {
        self.project_task()
            .and_then(|task| self.contents.lines().nth(task.line_index))
            .is_some_and(has_prj_is_blocked_tag)
    }
}

fn optional_note_text(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    relative: &Path,
) -> Option<String> {
    let absolute = absolute_note(bob_dir, relative);
    planner
        .current_contents(&absolute)
        .ok()
        .flatten()
        .or_else(|| std::fs::read_to_string(absolute).ok())
}

/// Inherited cascade block for a tagged `^prj` (PDG15, PDG16): walk
/// recognised ancestors, stop after the first untagged one, and collect
/// that chain's open projected prerequisites plus the nearest owning
/// ancestor.
struct InheritedProjectBlock {
    owner: PathBuf,
    open: Vec<(String, String)>,
    scheduled: Option<NaiveDate>,
}

fn collect_inherited_project_block(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    index: &NoteIndex,
    child_rel: &Path,
    contents: &str,
    graph: &DependencyGraph,
) -> InheritedProjectBlock {
    let today = ctx.today;
    let ancestors = project_ancestors(
        child_rel,
        contents,
        index,
        |relative| optional_note_text(planner, bob_dir, relative),
        |relative, ancestor_contents| {
            ProjectNote::read(
                ctx,
                relative.to_path_buf(),
                ancestor_contents.to_string(),
            )
            .context
            .recognised
        },
    );
    let fallback = resolve_project_parent(child_rel, contents, index)
        .or_else(|| project_parent_target(contents).map(PathBuf::from))
        .or_else(|| ancestors.first().cloned())
        .unwrap_or_else(|| child_rel.to_path_buf());
    let mut owner: Option<PathBuf> = None;
    let mut open = Vec::new();
    let mut scheduled: Option<NaiveDate> = None;
    for ancestor in &ancestors {
        let identity = (display_relative(ancestor), "prj".to_string());
        let mut ancestor_open: Vec<(String, String)> = graph
            .edges
            .get(&identity)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|id| graph.open.get(id).copied().unwrap_or(false))
            .collect();
        ancestor_open.sort();
        ancestor_open.dedup();
        let ancestor_scheduled = graph
            .scheduled
            .get(&identity)
            .copied()
            .flatten()
            .filter(|date| *date > today);
        if owner.is_none()
            && (!ancestor_open.is_empty() || ancestor_scheduled.is_some())
        {
            owner = Some(ancestor.clone());
        }
        open.extend(ancestor_open);
        if scheduled.is_none() {
            scheduled = ancestor_scheduled;
        }
        let tagged = optional_note_text(planner, bob_dir, ancestor)
            .is_some_and(|ancestor_contents| {
                ProjectNote::read(ctx, ancestor.clone(), ancestor_contents)
                    .is_tagged()
            });
        if !tagged {
            break;
        }
    }
    open.sort();
    open.dedup();
    InheritedProjectBlock {
        owner: owner.unwrap_or(fallback),
        open,
        scheduled,
    }
}

fn push_inherited_reasons(
    reasons: &mut Vec<BlockedReason>,
    inherited: &InheritedProjectBlock,
) {
    if !inherited.open.is_empty() {
        reasons.push(BlockedReason {
            kind: BlockReason::ProjectDependency {
                project: inherited.owner.clone(),
                open_ids: Vec::new(),
            }
            .kind(),
            label: format!(
                "project {} waits on {}",
                display_relative(&inherited.owner),
                inherited
                    .open
                    .iter()
                    .map(|id| format!("[[{}#^{}]]", id.0, id.1))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        });
    }
    if let Some(date) = inherited.scheduled {
        reasons.push(BlockedReason {
            kind: BlockReason::ProjectSchedule {
                project: inherited.owner.clone(),
                date,
            }
            .kind(),
            label: format!(
                "project {} scheduled {date}",
                display_relative(&inherited.owner)
            ),
        });
    }
    if inherited.open.is_empty() && inherited.scheduled.is_none() {
        reasons.push(BlockedReason {
            kind: BlockReason::ProjectDependency {
                project: inherited.owner.clone(),
                open_ids: Vec::new(),
            }
            .kind(),
            label: format!("project {}", display_relative(&inherited.owner)),
        });
    }
}

/// The task a link gesture names, read from its staged note.
struct LinkTarget {
    note: ProjectNote,
    /// The owner, when the task is parked in an idea note.
    owner: Option<ProjectNote>,
    is_prj: bool,
    is_resident: bool,
    /// PDG15: a tagged `^prj` or a resident of a tagged project inherits
    /// an ancestor reason. Untagged targets stay on the graph-free path.
    inherit_blocks: bool,
}

impl LinkTarget {
    fn read(
        ctx: &DependencyContext,
        planner: &mut CaptureBatchPlanner,
        bob_dir: &Path,
        target_rel: &Path,
        block_id: &str,
    ) -> Result<Self, CaptureError> {
        let contents = current_note_text(planner, &bob_dir.join(target_rel))?;
        let note = ProjectNote::read(ctx, target_rel.to_path_buf(), contents);
        let owner = ProjectNote::owner_of(ctx, planner, bob_dir, &note);
        let project = owner.as_ref().unwrap_or(&note);
        let recognised = project.context.recognised;
        let is_prj = block_id == "prj" && owner.is_none() && recognised;
        let is_resident = recognised
            && note
                .tasks
                .iter()
                .find(|task| task.block_id.as_deref() == Some(block_id))
                .is_some_and(|task| note.context.may_reside(task));
        let inherit_blocks = (is_prj || is_resident) && project.is_tagged();
        Ok(Self {
            note,
            owner,
            is_prj,
            is_resident,
            inherit_blocks,
        })
    }

    /// The note that holds the `^prj` over this task.
    fn project(&self) -> &ProjectNote {
        self.owner.as_ref().unwrap_or(&self.note)
    }
}

/// What blocks one task, read from a built graph.
struct TargetBlock {
    own_open: Vec<(String, String)>,
    inherited_open: Vec<(String, String)>,
    ancestor_open: Vec<(String, String)>,
    own_scheduled: Option<NaiveDate>,
    prj_scheduled: Option<NaiveDate>,
    reasons: Vec<BlockedReason>,
}

impl TargetBlock {
    #[allow(clippy::too_many_arguments)]
    fn read(
        ctx: &DependencyContext,
        planner: &mut CaptureBatchPlanner,
        bob_dir: &Path,
        target_rel: &Path,
        block_id: &str,
        target: &LinkTarget,
        index: &NoteIndex,
        graph: &DependencyGraph,
        today: NaiveDate,
    ) -> Self {
        let identity = (display_relative(target_rel), block_id.to_string());
        let project = target.project();
        let is_resident = target.is_resident;
        let inherit_blocks = target.inherit_blocks;
        // Own open prerequisites: the target's staged line links. A
        // resident inherits `^prj`'s projected links as implicit edges in
        // the graph, so subtract those to keep own reasons own.
        let edges: Vec<(String, String)> = graph
            .edges
            .get(&identity)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .collect();
        let prj_identity =
            (display_relative(&project.relative), "prj".to_string());
        let prj_targets: Vec<(String, String)> = graph
            .edges
            .get(&prj_identity)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .collect();
        let is_open = |id: &(String, String)| {
            graph.open.get(id).copied().unwrap_or(false)
        };
        let mut own_open: Vec<(String, String)> = edges
            .iter()
            .filter(|id| {
                is_open(id) && !(is_resident && prj_targets.contains(id))
            })
            .cloned()
            .collect();
        own_open.sort();
        own_open.dedup();
        let mut inherited_open: Vec<(String, String)> = if is_resident {
            prj_targets
                .iter()
                .filter(|id| is_open(id))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        inherited_open.sort();
        inherited_open.dedup();

        let own_scheduled: Option<NaiveDate> = graph
            .scheduled
            .get(&identity)
            .copied()
            .flatten()
            .filter(|date| *date > today);
        let prj_scheduled: Option<NaiveDate> = if is_resident {
            graph
                .scheduled
                .get(&prj_identity)
                .copied()
                .flatten()
                .filter(|date| *date > today)
        } else {
            None
        };

        let mut reasons = Vec::new();
        if !own_open.is_empty() {
            reasons.push(BlockedReason {
                kind: BlockReason::LocalDependency {
                    open_ids: Vec::new(),
                }
                .kind(),
                label: format!(
                    "waits on {}",
                    own_open
                        .iter()
                        .map(|id| format!("[[{}#^{}]]", id.0, id.1))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            });
        }
        if let Some(date) = own_scheduled {
            reasons.push(BlockedReason {
                kind: BlockReason::LocalSchedule { date }.kind(),
                label: format!("scheduled {date}"),
            });
        }
        if !inherited_open.is_empty() {
            reasons.push(BlockedReason {
                kind: BlockReason::ProjectDependency {
                    project: project.relative.clone(),
                    open_ids: Vec::new(),
                }
                .kind(),
                label: format!(
                    "project waits on {}",
                    inherited_open
                        .iter()
                        .map(|id| format!("[[{}#^{}]]", id.0, id.1))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            });
        }
        if let Some(date) = prj_scheduled {
            reasons.push(BlockedReason {
                kind: BlockReason::ProjectSchedule {
                    project: project.relative.clone(),
                    date,
                }
                .kind(),
                label: format!("project scheduled {date}"),
            });
        }

        let mut ancestor_open: Vec<(String, String)> = Vec::new();
        if inherit_blocks {
            let inherited = collect_inherited_project_block(
                ctx,
                planner,
                bob_dir,
                index,
                &project.relative,
                &project.contents,
                graph,
            );
            ancestor_open = inherited.open.clone();
            push_inherited_reasons(&mut reasons, &inherited);
        }
        Self {
            own_open,
            inherited_open,
            ancestor_open,
            own_scheduled,
            prj_scheduled,
            reasons,
        }
    }

    /// Every open prerequisite behind the block, own and inherited.
    fn seeds(&self) -> Vec<(String, String)> {
        let mut seeds = self.own_open.clone();
        seeds.extend(self.inherited_open.iter().cloned());
        seeds.extend(self.ancestor_open.iter().cloned());
        seeds.sort();
        seeds.dedup();
        seeds
    }
}

/// Assess one link target's effective reasons against the staged
/// capture graph. Returns `Link` when nothing blocks the target,
/// `PullForward` when only its own future schedule does (and the
/// caller runs the retiring `plan_task_link`), `Consume` otherwise,
/// and a usage refusal for a date-only `^prj` (PDG6).
pub(super) fn assess_link_target(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    target_rel: &Path,
    block_id: &str,
    today: NaiveDate,
) -> Result<LinkGuardVerdict, CaptureError> {
    let target = LinkTarget::read(ctx, planner, bob_dir, target_rel, block_id)?;
    let (is_prj, is_resident, inherit_blocks) =
        (target.is_prj, target.is_resident, target.inherit_blocks);
    let contents = &target.note.contents;
    let target_task = target
        .note
        .tasks
        .iter()
        .find(|task| task.block_id.as_deref() == Some(block_id));

    // Most link gestures target an ordinary, unblocked task. Check its
    // own note first so those previews do not build a vault-wide graph.
    // A resident also inherits the local inputs on its project's ^prj line.
    let task_has_local_inputs = target_task.is_none_or(|task| {
        task.status == '?'
            || has_dependency_inputs(contents, task)
            || task.scheduled.is_some_and(|date| date > today)
    });
    let project = target.project();
    let project_has_local_inputs = is_resident
        && project.project_task().is_none_or(|task| {
            task.status == '?'
                || has_dependency_inputs(&project.contents, task)
                || task.scheduled.is_some_and(|date| date > today)
        });
    if !task_has_local_inputs && !project_has_local_inputs && !inherit_blocks {
        return Ok(LinkGuardVerdict::Link);
    }

    let index = super::dependencies::staged_note_index(ctx, planner, bob_dir);
    let graph = DependencyGraph::build(ctx, planner, bob_dir, &index)?;

    let block = TargetBlock::read(
        ctx, planner, bob_dir, target_rel, block_id, &target, &index, &graph,
        today,
    );
    let seeds = block.seeds();
    let TargetBlock {
        own_open,
        inherited_open,
        own_scheduled,
        prj_scheduled,
        reasons,
        ..
    } = block;

    if reasons.is_empty() {
        return Ok(LinkGuardVerdict::Link);
    }

    // PDG2: only the task's own future schedule blocks it, and it is
    // not a `^prj`: the pull-forward retires that single field. The
    // single-field shape gates it: with several `scheduled` fields
    // the toggle retires nothing, so that stays a consumption.
    // PDG2/PDG6 never apply while an inherited reason exists (PDG15).
    let only_own_date = own_scheduled.is_some()
        && own_open.is_empty()
        && inherited_open.is_empty()
        && prj_scheduled.is_none()
        && !inherit_blocks;
    if only_own_date {
        if is_prj {
            // PDG6: refusing a date-only `^prj` is never a
            // pull-forward, which would silently unblock the project
            // and strand residents' copies.
            return Err(CaptureError::usage(format!(
                "cannot link ^{block_id} in {}: its own [scheduled:: {}] blocks the project; move the project date from the `^prj` Schedule action",
                display_relative(target_rel),
                own_scheduled.expect("gated above"),
            )));
        }
        let lines: Vec<&str> = contents.lines().collect();
        let single = target_task
            .and_then(|task| lines.get(task.line_index).copied())
            .is_some_and(|line| {
                capture_task_toggle::task_update_has_single_future_scheduled(
                    line, today,
                )
            });
        if single {
            return Ok(LinkGuardVerdict::PullForward);
        }
    }

    let identity = (display_relative(target_rel), block_id.to_string());
    let status = graph.status.get(&identity).copied().unwrap_or(' ');
    let lane = lane_for_status(status).unwrap_or(0).max(1);
    let mut fallback = ConsumePlan {
        reasons,
        seeds,
        lane,
        graph,
        drop_refused: None,
    };
    if !own_open.is_empty() {
        // Refusal codes follow the gate order in §13.5.1.
        let drop_refused = if !inherited_open.is_empty()
            || prj_scheduled.is_some()
            || inherit_blocks
        {
            Some("project_blocked")
        } else if is_prj {
            Some("project_task")
        } else if own_scheduled.is_some()
            && !target_task
                .and_then(|task| contents.lines().nth(task.line_index))
                .is_some_and(|line| {
                    capture_task_toggle::task_update_has_single_future_scheduled(
                        line, today,
                    )
                })
        {
            Some("schedule")
        } else {
            None
        };
        if let Some(code) = drop_refused {
            fallback.drop_refused = Some(code);
            return Ok(LinkGuardVerdict::Consume(Box::new(fallback)));
        }
        let dependent_digest = target_task
            .and_then(|task| contents.lines().nth(task.line_index))
            .map(note_tasks::line_digest)
            .ok_or_else(|| {
                CaptureError::io(format!(
                    "dependency-drop invariant failed: ^{block_id} is missing from {}",
                    display_relative(target_rel)
                ))
            })?;
        return Ok(LinkGuardVerdict::DropDependencies(Box::new(DropPlan {
            open_prerequisites: own_open,
            dependent_digest,
            index,
            fallback,
        })));
    }
    Ok(LinkGuardVerdict::Consume(Box::new(fallback)))
}

/// Assess a destination note for a task capture creates: `Some` plan
/// with the project's reasons and `^prj`'s open seeds when the note
/// is a recognised project that is blocked after the gesture, `None`
/// otherwise. An idea note takes no captures, so it never comes here. The new task is not in the graph yet; the caller flips
/// its line to `[?]` plus the tag and promotes the returned seeds.
pub(super) fn assess_destination_project(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    target_rel: &Path,
    today: NaiveDate,
) -> Result<Option<ConsumePlan>, CaptureError> {
    let absolute = bob_dir.join(target_rel);
    let contents = match planner.current_contents(&absolute)? {
        Some(staged) => staged,
        None => match std::fs::read_to_string(&absolute) {
            Ok(disk) => disk,
            Err(_) => return Ok(None),
        },
    };
    let project = ProjectNote::read(ctx, target_rel.to_path_buf(), contents);
    if !project.context.recognised {
        return Ok(None);
    }
    let Some(prj_task) = project.project_task() else {
        return Ok(None);
    };
    let prj_tagged = project.is_tagged();
    if prj_task.status != '?'
        && !has_dependency_inputs(&project.contents, prj_task)
        && prj_task.scheduled.is_none_or(|date| date <= today)
        && !prj_tagged
    {
        return Ok(None);
    }
    let index = super::dependencies::staged_note_index(ctx, planner, bob_dir);
    let graph = DependencyGraph::build(ctx, planner, bob_dir, &index)?;
    let prj_identity = (display_relative(&project.relative), "prj".to_string());
    let mut open: Vec<(String, String)> = graph
        .edges
        .get(&prj_identity)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|id| graph.open.get(id).copied().unwrap_or(false))
        .collect();
    open.sort();
    open.dedup();
    let scheduled: Option<NaiveDate> = graph
        .scheduled
        .get(&prj_identity)
        .copied()
        .flatten()
        .filter(|date| *date > today);
    if open.is_empty() && scheduled.is_none() && !prj_tagged {
        return Ok(None);
    }
    let mut reasons = Vec::new();
    if !open.is_empty() {
        reasons.push(BlockedReason {
            kind: BlockReason::ProjectDependency {
                project: project.relative.clone(),
                open_ids: Vec::new(),
            }
            .kind(),
            label: format!(
                "project waits on {}",
                open.iter()
                    .map(|id| format!("[[{}#^{}]]", id.0, id.1))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        });
    }
    if let Some(date) = scheduled {
        reasons.push(BlockedReason {
            kind: BlockReason::ProjectSchedule {
                project: project.relative.clone(),
                date,
            }
            .kind(),
            label: format!("project scheduled {date}"),
        });
    }
    if prj_tagged {
        let inherited = collect_inherited_project_block(
            ctx,
            planner,
            bob_dir,
            &index,
            &project.relative,
            &project.contents,
            &graph,
        );
        open.extend(inherited.open.iter().cloned());
        open.sort();
        open.dedup();
        push_inherited_reasons(&mut reasons, &inherited);
    }
    if reasons.is_empty() {
        return Ok(None);
    }
    Ok(Some(ConsumePlan {
        reasons,
        seeds: open,
        lane: 1,
        graph,
        drop_refused: None,
    }))
}

/// Promote a consumption plan's seeds along the staged graph and
/// report the touched identities as `route#^block` labels.
pub(super) fn promote_consume_plan(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    mut plan: ConsumePlan,
    dependent_desc: &str,
) -> Result<Vec<String>, CaptureError> {
    promote_seeds(
        ctx,
        planner,
        bob_dir,
        &mut plan.graph,
        plan.lane,
        &plan.seeds,
        dependent_desc,
    )
}

/// Raise `seeds` and what they wait on to `lane`, report the touched
/// identities as `route#^block` labels, and keep `graph` in step so the
/// next task can promote along it.
fn promote_seeds(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    graph: &mut DependencyGraph,
    lane: u8,
    seeds: &[(String, String)],
    dependent_desc: &str,
) -> Result<Vec<String>, CaptureError> {
    if seeds.is_empty() {
        return Ok(Vec::new());
    }
    let touches = plan_promotions(
        ctx,
        planner,
        bob_dir,
        graph,
        &BTreeMap::new(),
        lane,
        seeds,
        dependent_desc,
    )?;
    for touch in &touches {
        graph.status.insert(
            (display_relative(&touch.relative), touch.block_id.clone()),
            lane_checkbox(lane),
        );
    }
    Ok(touches
        .iter()
        .map(|touch| {
            format!("{}#^{}", touch.relative.display(), touch.block_id)
        })
        .collect())
}

/// Whether this note's `^prj` is tagged, so its tasks inherit an
/// ancestor's reasons.
pub(super) fn project_is_tagged(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    note: &Path,
) -> Result<bool, CaptureError> {
    LinkTarget::read(ctx, planner, bob_dir, note, "prj")
        .map(|target| target.inherit_blocks)
}

/// One staged graph for every link a batch held back: each task's reasons
/// are read from it, and each promotion is recorded in it.
pub(super) struct HeldLinkGuard {
    index: NoteIndex,
    graph: DependencyGraph,
}

/// Why a held task stays unlinked.
pub(super) struct HeldReasons {
    pub(super) reasons: Vec<BlockedReason>,
    /// Whether the task has a reason besides its project's.
    pub(super) own: bool,
    seeds: Vec<(String, String)>,
}

impl HeldLinkGuard {
    /// `whole_vault` is needed as soon as one reason can come from a task
    /// this batch did not create.
    pub(super) fn build(
        ctx: &DependencyContext,
        planner: &mut CaptureBatchPlanner,
        bob_dir: &Path,
        whole_vault: bool,
    ) -> Result<Self, CaptureError> {
        let index =
            super::dependencies::staged_note_index(ctx, planner, bob_dir);
        let graph = if whole_vault {
            DependencyGraph::build(ctx, planner, bob_dir, &index)?
        } else {
            DependencyGraph::build_staged(ctx, planner, bob_dir, &index)
        };
        Ok(Self { index, graph })
    }

    /// What blocks task `block_id` of `note`, or with `None`, what the
    /// project alone imposes on every task in its note.
    pub(super) fn reasons(
        &self,
        ctx: &DependencyContext,
        planner: &mut CaptureBatchPlanner,
        bob_dir: &Path,
        note: &Path,
        block_id: Option<&str>,
    ) -> Result<HeldReasons, CaptureError> {
        let mut target = LinkTarget::read(
            ctx,
            planner,
            bob_dir,
            note,
            block_id.unwrap_or("prj"),
        )?;
        if block_id.is_none() {
            target.is_resident = true;
        }
        let block = TargetBlock::read(
            ctx,
            planner,
            bob_dir,
            note,
            block_id.unwrap_or_default(),
            &target,
            &self.index,
            &self.graph,
            ctx.today,
        );
        Ok(HeldReasons {
            own: !block.own_open.is_empty() || block.own_scheduled.is_some(),
            seeds: block.seeds(),
            reasons: block.reasons,
        })
    }

    /// Links to everything a task depends on, whether still open or not.
    pub(super) fn prerequisites(
        &self,
        note: &Path,
        block_id: &str,
    ) -> Vec<String> {
        self.graph
            .edges
            .get(&(display_relative(note), block_id.to_string()))
            .into_iter()
            .flatten()
            .map(|(note, block_id)| format!("[[{note}#^{block_id}]]"))
            .collect()
    }

    /// Raise what a held task waits on to Next, as a link would have.
    pub(super) fn promote(
        &mut self,
        ctx: &DependencyContext,
        planner: &mut CaptureBatchPlanner,
        bob_dir: &Path,
        held: &HeldReasons,
        dependent_desc: &str,
    ) -> Result<Vec<String>, CaptureError> {
        promote_seeds(
            ctx,
            planner,
            bob_dir,
            &mut self.graph,
            1,
            &held.seeds,
            dependent_desc,
        )
    }
}

/// Flip a new task's first line to Blocked plus the machine-owned tag
/// (PDG5): open Ready/Next/In Progress lines become `[?]`, an existing
/// `[?]` only gains the tag, and closed or custom-status lines come
/// back untouched. Returns `None` when the line is not a task line.
pub(super) fn apply_new_task_project_block(
    line: &str,
    status_types: &BTreeMap<char, task_status_hooks::TaskStatusType>,
) -> Option<String> {
    let indent_len = line
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    let rest = line.get(indent_len..)?;
    let symbol = rest.strip_prefix("- [")?.chars().next()?;
    if !rest[3 + symbol.len_utf8()..].starts_with(']') {
        return None;
    }
    match symbol {
        '?' => Some(normalize_prj_is_blocked_tag(line, true)),
        _ if status_types
            .get(&symbol)
            .is_some_and(|status| status.is_open()) =>
        {
            let blocked = replace_status_char(line, '?')?;
            Some(normalize_prj_is_blocked_tag(&blocked, true))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn assess_simple_target(contents: &str, block_id: &str) -> usize {
        let vault = tempfile::tempdir().expect("temporary vault");
        fs::write(vault.path().join("cash.md"), contents)
            .expect("write target note");
        let today = NaiveDate::from_ymd_opt(2026, 10, 12).unwrap();
        let context = DependencyContext::new(vault.path(), today);
        let mut planner = CaptureBatchPlanner::default();
        let verdict = assess_link_target(
            &context,
            &mut planner,
            vault.path(),
            Path::new("cash.md"),
            block_id,
            today,
        )
        .expect("assess link target");
        assert!(matches!(verdict, LinkGuardVerdict::Link));
        context.graph_build_count()
    }

    #[test]
    fn ordinary_unblocked_target_skips_the_vault_graph() {
        assert_eq!(
            assess_simple_target("- [ ] #task Work ^work\n", "work"),
            0,
            "the target note is sufficient for an unblocked task"
        );
    }

    #[test]
    fn unblocked_project_resident_skips_the_vault_graph() {
        let contents = concat!(
            "---\n",
            "type: \"[[project]]\"\n",
            "status: wip\n",
            "---\n\n",
            "- [ ] #task Ship project #prj #hide ^prj\n",
            "- [ ] #task Work ^work\n",
        );
        assert_eq!(
            assess_simple_target(contents, "work"),
            0,
            "the local ^prj line proves this resident is not inherited-Blocked"
        );
    }

    #[test]
    fn capture_into_unblocked_project_skips_the_vault_graph() {
        let vault = tempfile::tempdir().expect("temporary vault");
        let contents = concat!(
            "---\n",
            "type: \"[[project]]\"\n",
            "status: wip\n",
            "---\n\n",
            "- [ ] #task Ship project #prj #hide ^prj\n",
            "- [ ] #task Work ^work\n",
        );
        fs::write(vault.path().join("cash.md"), contents)
            .expect("write project note");
        let today = NaiveDate::from_ymd_opt(2026, 10, 12).unwrap();
        let context = DependencyContext::new(vault.path(), today);
        let mut planner = CaptureBatchPlanner::default();
        let blocked = assess_destination_project(
            &context,
            &mut planner,
            vault.path(),
            Path::new("cash.md"),
            today,
        )
        .expect("assess project destination");
        assert!(blocked.is_none());
        assert_eq!(context.graph_build_count(), 0);
    }

    fn write_tagged_child_vault(vault: &Path) {
        fs::create_dir_all(
            vault.join(".obsidian/plugins/obsidian-tasks-plugin"),
        )
        .expect("create tasks settings dir");
        fs::write(
            vault.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
            r##"{
              "globalFilter": "#task",
              "statusSettings": {
                "coreStatuses": [
                  {"symbol":" ","name":"Ready","type":"TODO"},
                  {"symbol":"x","name":"Done","type":"DONE"}
                ],
                "customStatuses": [
                  {"symbol":"*","name":"Next","type":"ON_HOLD"},
                  {"symbol":"?","name":"Blocked","type":"TODO"},
                  {"symbol":"/","name":"In Progress","type":"IN_PROGRESS"},
                  {"symbol":"-","name":"Canceled","type":"CANCELLED"}
                ]
              }
            }"##,
        )
        .expect("write tasks settings");
        fs::write(
            vault.join("job.md"),
            "- [ ] #task Prep work [id:: job__prep] ^prep\n",
        )
        .expect("write job");
        fs::write(
            vault.join("parent.md"),
            concat!(
                "---\n",
                "type: \"[[project]]\"\n",
                "status: wip\n",
                "---\n\n",
                "- [ ] #task Parent #prj #hide [dependsOn:: job__prep] ^prj\n",
                "\t- ⛓️ **DEPENDS ON:** [[job#^prep]]\n",
            ),
        )
        .expect("write parent");
        fs::write(
            vault.join("child.md"),
            concat!(
                "---\n",
                "type: \"[[project]]\"\n",
                "status: wip\n",
                "parent: \"[[parent]]\"\n",
                "---\n\n",
                "- [?] #task Child #prj #hide #prj_is_blocked ^prj\n",
                "- [?] #task Work #prj_is_blocked ^work\n",
            ),
        )
        .expect("write child");
    }

    fn assess_child(block_id: &str) -> (LinkGuardVerdict, usize) {
        let vault = tempfile::tempdir().expect("temporary vault");
        write_tagged_child_vault(vault.path());
        let today = NaiveDate::from_ymd_opt(2026, 10, 12).unwrap();
        let context = DependencyContext::new(vault.path(), today);
        let mut planner = CaptureBatchPlanner::default();
        let verdict = assess_link_target(
            &context,
            &mut planner,
            vault.path(),
            Path::new("child.md"),
            block_id,
            today,
        )
        .expect("assess tagged child");
        (verdict, context.graph_build_count())
    }

    fn consume_plan(verdict: LinkGuardVerdict) -> ConsumePlan {
        match verdict {
            LinkGuardVerdict::Consume(plan) => *plan,
            LinkGuardVerdict::Link => panic!("expected Consume, got Link"),
            LinkGuardVerdict::PullForward => {
                panic!("expected Consume, got PullForward")
            }
            LinkGuardVerdict::DropDependencies(_) => {
                panic!("expected a Consume or a successful drop, got DropDependencies")
            }
        }
    }

    #[test]
    fn tagged_prj_forces_the_vault_graph() {
        // PDG15: a tagged ^prj is never graph-free.
        let (verdict, builds) = assess_child("prj");
        assert_eq!(builds, 1);
        let plan = consume_plan(verdict);
        assert_eq!(
            plan.reasons
                .iter()
                .map(|reason| reason.kind)
                .collect::<Vec<_>>(),
            ["project_dependency"]
        );
        assert!(
            plan.reasons
                .iter()
                .any(|reason| reason.label.contains("parent.md")),
            "{:?}",
            plan.reasons
        );
        assert_eq!(plan.seeds, vec![("job.md".into(), "prep".into())]);
    }

    #[test]
    fn tagged_project_resident_forces_the_vault_graph() {
        // PDG15: a resident of a tagged project is never graph-free.
        let (verdict, builds) = assess_child("work");
        assert_eq!(builds, 1);
        let plan = consume_plan(verdict);
        assert!(
            plan.reasons
                .iter()
                .any(|reason| reason.kind == "project_dependency"
                    && reason.label.contains("parent.md")),
            "{:?}",
            plan.reasons
        );
        assert_eq!(plan.seeds, vec![("job.md".into(), "prep".into())]);
    }

    #[test]
    fn tagged_destination_blocks_a_new_task() {
        // PDG16: a tagged destination ^prj blocks a newly captured task.
        let vault = tempfile::tempdir().expect("temporary vault");
        write_tagged_child_vault(vault.path());
        let today = NaiveDate::from_ymd_opt(2026, 10, 12).unwrap();
        let context = DependencyContext::new(vault.path(), today);
        let mut planner = CaptureBatchPlanner::default();
        let blocked = assess_destination_project(
            &context,
            &mut planner,
            vault.path(),
            Path::new("child.md"),
            today,
        )
        .expect("assess tagged destination")
        .expect("tagged destination is blocked");
        assert_eq!(context.graph_build_count(), 1);
        assert!(
            blocked
                .reasons
                .iter()
                .any(|reason| reason.kind == "project_dependency"
                    && reason.label.contains("parent.md")),
            "{:?}",
            blocked.reasons
        );
        assert_eq!(blocked.seeds, vec![("job.md".into(), "prep".into())]);
    }

    #[test]
    fn inherited_reason_blocks_pull_forward() {
        // PDG2 never applies while an inherited reason exists.
        let vault = tempfile::tempdir().expect("temporary vault");
        write_tagged_child_vault(vault.path());
        fs::write(
            vault.path().join("child.md"),
            concat!(
                "---\n",
                "type: \"[[project]]\"\n",
                "status: wip\n",
                "parent: \"[[parent]]\"\n",
                "---\n\n",
                "- [?] #task Child #prj #hide #prj_is_blocked ^prj\n",
                "- [?] #task Work [scheduled:: 2026-10-20] #prj_is_blocked ^work\n",
            ),
        )
        .expect("write scheduled tagged resident");
        let today = NaiveDate::from_ymd_opt(2026, 10, 12).unwrap();
        let context = DependencyContext::new(vault.path(), today);
        let mut planner = CaptureBatchPlanner::default();
        let verdict = assess_link_target(
            &context,
            &mut planner,
            vault.path(),
            Path::new("child.md"),
            "work",
            today,
        )
        .expect("assess scheduled tagged resident");
        assert!(
            matches!(verdict, LinkGuardVerdict::Consume(_)),
            "tagged inherited block is never a pull-forward"
        );
    }

    #[test]
    fn new_task_flip_blocks_open_lines_tags_blocked_and_skips_closed() {
        let status_types = BTreeMap::from([
            (' ', task_status_hooks::TaskStatusType::Todo),
            ('*', task_status_hooks::TaskStatusType::OnHold),
            ('/', task_status_hooks::TaskStatusType::InProgress),
            ('x', task_status_hooks::TaskStatusType::Done),
        ]);
        // PDG5: every open resident lands `[?]` plus exactly one tag.
        assert_eq!(
            apply_new_task_project_block(
                "- [ ] #task Work [created::2026-07-10] ^work",
                &status_types,
            )
            .as_deref(),
            Some(
                "- [?] #task Work [created::2026-07-10] #prj_is_blocked ^work"
            )
        );
        assert_eq!(
            apply_new_task_project_block(
                "- [*] #task Work [created::2026-07-10] ^work",
                &status_types,
            )
            .as_deref(),
            Some(
                "- [?] #task Work [created::2026-07-10] #prj_is_blocked ^work"
            )
        );
        // An existing `[?]` only gains the tag, once.
        assert_eq!(
            apply_new_task_project_block(
                "- [?] #task Work [created::2026-07-10] #prj_is_blocked ^work",
                &status_types,
            )
            .as_deref(),
            Some(
                "- [?] #task Work [created::2026-07-10] #prj_is_blocked ^work"
            )
        );
        // Closed lines and unconfigured statuses are never edited;
        // non-task lines return `None`. The unconfigured `[>]` case
        // fails if unknown statuses are treated as open.
        assert_eq!(
            apply_new_task_project_block(
                "- [x] #task Done [created::2026-07-10] ^done",
                &status_types,
            ),
            None
        );
        assert_eq!(
            apply_new_task_project_block(
                "- [>] #task Unknown status ^unknown",
                &status_types,
            ),
            None
        );
        assert_eq!(
            apply_new_task_project_block("ordinary prose", &status_types),
            None
        );
    }
}
