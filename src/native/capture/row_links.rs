//! Task Links and offers of a new project's tasks, when the same draft
//! also says what those tasks wait on.
//!
//! A blocked task is never linked or offered (§13.5). The edges that block
//! a row are written after the project is staged, some of them only once
//! every item is, so the planner works out which tasks will wait before it
//! renders the note. Those tasks are *held*: they render as named Ready
//! tasks, take no link, and are not offered. [`settle_held_links`] then
//! reads the finished graph, raises what each one waits on, and reports
//! why it has no link. A new prerequisite is never dropped to make room
//! for a link.
//!
//! A row's `~~` can also close a task, through its label. Rows are written
//! in order, so a row below it that waits on that task is free. A task the
//! project closes itself takes no link and no offer either, and its close
//! report already says why.

use super::*;
use crate::native::{
    capture_language::{
        split_leading_checkbox, ParsedCaptureItem, ParsedDependency,
    },
    relation_labels::relation_label_key,
};

/// What the draft's own references hold in one new project.
#[derive(Default)]
pub(super) struct DraftHolds {
    /// Rows that wait on an edge written after the project.
    pub(super) rows: BTreeSet<usize>,
    /// The project's `^prj` waits on a later item, and so does every task
    /// in its note.
    pub(super) project: bool,
    /// Tasks of earlier items that this project or a later item stars.
    pub(super) starred: Vec<(PathBuf, String)>,
}

/// The tasks of one new project that this draft leaves blocked.
#[derive(Default)]
pub(super) struct HeldLinks {
    project: bool,
    rows: BTreeSet<usize>,
    /// Block IDs of held tasks the project moves in.
    moves: BTreeSet<String>,
    closed: ClosedTasks,
    /// The links that were asked for and not made.
    withheld: Vec<WithheldLink>,
}

/// Tasks that the labels of a new project's own rows close.
#[derive(Default)]
struct ClosedTasks {
    rows: BTreeSet<usize>,
    /// Block IDs of tasks the project moves in.
    moves: BTreeSet<String>,
    /// Tasks of any other note.
    vault: BTreeSet<(PathBuf, String)>,
}

/// One `:id` a new project asked for and did not get.
struct WithheldLink {
    block_id: String,
    /// The project closes this task itself, so there is nothing to add.
    closed: bool,
    moved: bool,
    /// The ID a move minted, which its report repeats.
    id_added: Option<String>,
}

/// One project's held links, kept until every edge is written.
pub(super) struct HeldProject {
    /// Index into the planned items.
    item: usize,
    note: PathBuf,
    project: bool,
    links: Vec<WithheldLink>,
}

impl HeldLinks {
    /// Which tasks of the project in `parsed` end up waiting. `edges` are
    /// the ones the project writes itself; `later` are the items after it.
    pub(super) fn find(
        ctx: &DependencyContext,
        planner: &mut CaptureBatchPlanner,
        bob_dir: &Path,
        parsed: &ParsedCaptureText,
        edges: &[RowEdges],
        draft: DraftHolds,
        later: &[ParsedCaptureItem],
    ) -> Self {
        let CaptureKind::ProjectNote { block_id, .. } = &parsed.kind else {
            return Self::default();
        };
        let Some(route) = parsed.route.as_deref() else {
            return Self::default();
        };
        let basename =
            capture_project_note::project_note_basename(route, block_id);
        let parent = PathBuf::from(format!("{route}.md"));
        let project = ProjectNames {
            stem: basename.strip_suffix(".md").unwrap_or(&basename),
            route,
            parent: &parent,
            bullets: &parsed.sub_bullets,
        };
        let mut held = Self {
            project: draft.project,
            rows: draft.rows,
            ..Self::default()
        };
        let closing = closing_labels(ctx, edges);
        held.moves.extend(
            draft
                .starred
                .into_iter()
                .filter(|(note, id)| *note == parent && project.moves(id))
                .map(|(_, id)| id),
        );
        for owner in edges {
            for target in &owner.waits_on {
                let waits = project
                    .find(ctx, planner, bob_dir, target)
                    .is_some_and(|task| {
                        !held.closed.contains(&task)
                            && project.is_open(ctx, planner, bob_dir, &task)
                    });
                if waits {
                    held.rows.insert(owner.row);
                }
            }
            for target in &owner.blocks {
                if let RowTarget::Task(task) = target {
                    held.star(task, &project);
                    // The project moves this task before the star is
                    // written, so its old note still names it here.
                    if task.note.eq_ignore_ascii_case(route)
                        && project.moves(&task.block_id)
                    {
                        held.moves.insert(task.block_id.clone());
                    }
                }
            }
            for relation in &owner.relations {
                if closes_source(&relation.typed, &closing)
                    && let Some(task) =
                        project.find(ctx, planner, bob_dir, &relation.target)
                {
                    held.closed.insert(task);
                }
            }
        }
        for item in later {
            let rows = item
                .parsed
                .sub_bullets
                .iter()
                .filter_map(|row| row.relationships.as_deref())
                .flat_map(|owned| &owned.blocked_tasks);
            for task in item.parsed.blocked_tasks.iter().chain(rows) {
                if task.draft_ref.is_none() {
                    held.star(task, &project);
                }
            }
        }
        held
    }

    /// Hold the task a typed `*note:id` names, if this project owns it.
    fn star(&mut self, task: &ParsedDependency, project: &ProjectNames<'_>) {
        if !task.note.eq_ignore_ascii_case(project.stem) {
            return;
        }
        if task.block_id == "prj" {
            self.project = true;
        } else if let Some(row) = project.row_of(task) {
            self.rows.insert(row);
        } else if project.moves(&task.block_id) {
            self.moves.insert(task.block_id.clone());
        }
    }

    /// Whether the project itself waits, so nothing in it can be offered.
    pub(super) fn whole_project(&self) -> bool {
        self.project
    }

    /// Whether this first-level bullet's task must stay unlinked.
    pub(super) fn holds(&self, bullet: &AuthoredSubBullet) -> bool {
        if let Some(movement) = &bullet.move_task {
            return self.project
                || movement.block_id.as_deref().is_some_and(|id| {
                    self.moves.contains(id) || self.closed.moves.contains(id)
                });
        }
        self.project
            || bullet.draft_row.is_some_and(|row| {
                self.rows.contains(&row) || self.closed.rows.contains(&row)
            })
    }

    /// Whether any `:id` was held back.
    pub(super) fn withheld_any(&self) -> bool {
        !self.withheld.is_empty()
    }

    /// Take the link request off every held row. The row keeps its ID and
    /// renders Ready, so nothing downstream can mistake it for a linked
    /// task, whichever render writes the note.
    pub(super) fn withhold_rows(&mut self, bullets: &mut [AuthoredSubBullet]) {
        for bullet in bullets {
            if !self.holds(bullet) {
                continue;
            }
            let Some(task) = bullet.task_id.as_mut().filter(|task| task.link)
            else {
                continue;
            };
            task.link = false;
            let block_id = task.block_id.clone();
            // A link sets the status itself, so a typed checkbox never
            // counted here and must not start to.
            bullet.body =
                split_leading_checkbox(bullet.body.trim()).1.to_string();
            self.withheld.push(WithheldLink {
                block_id,
                closed: bullet
                    .draft_row
                    .is_some_and(|row| self.closed.rows.contains(&row)),
                moved: false,
                id_added: None,
            });
        }
    }

    /// Note that a held `- :id` move gets no link.
    pub(super) fn withhold_move(
        &mut self,
        block_id: &str,
        id_added: Option<String>,
    ) {
        self.withheld.push(WithheldLink {
            block_id: block_id.to_string(),
            closed: self.closed.moves.contains(block_id),
            moved: true,
            id_added,
        });
    }

    /// What is left to report once the draft is written, if anything.
    pub(super) fn into_project(
        mut self,
        item: usize,
        note: &str,
    ) -> Option<HeldProject> {
        self.withheld.retain(|link| !link.closed);
        (self.project || !self.withheld.is_empty()).then(|| HeldProject {
            item,
            note: PathBuf::from(note),
            project: self.project,
            links: self.withheld,
        })
    }
}

impl ClosedTasks {
    fn insert(&mut self, task: NamedTask) {
        match task {
            NamedTask::Row(row) => {
                self.rows.insert(row);
            }
            NamedTask::Moved(id) => {
                self.moves.insert(id);
            }
            NamedTask::Vault(home, id) => {
                self.vault.insert((home, id));
            }
        }
    }

    fn contains(&self, task: &NamedTask) -> bool {
        match task {
            NamedTask::Row(row) => self.rows.contains(row),
            NamedTask::Moved(id) => self.moves.contains(id),
            NamedTask::Vault(home, id) => {
                self.vault.contains(&(home.clone(), id.clone()))
            }
        }
    }
}

/// Every configured label that closes the source it sits on. Empty, and
/// the policy unread, unless a row types a label that could be one.
fn closing_labels(
    ctx: &DependencyContext,
    edges: &[RowEdges],
) -> BTreeSet<String> {
    let could_close =
        edges
            .iter()
            .flat_map(|owner| &owner.relations)
            .any(|relation| {
                relation.typed.direction == RelationDirection::From
                    && relation.typed.label.is_some()
            });
    if !could_close {
        return BTreeSet::new();
    }
    let cancels = ctx.cancel_labels().iter().map(|label| &label.key);
    let completes = ctx.complete_labels().iter().map(|label| &label.key);
    let merges = ctx.merge_labels().iter().map(|label| &label.key);
    cancels.chain(completes).chain(merges).cloned().collect()
}

/// Whether writing this relation of a new row closes its related task. A
/// `~` with such a label acts on the row itself, which is refused.
fn closes_source(
    relation: &ParsedRelation,
    closing: &BTreeSet<String>,
) -> bool {
    relation.direction == RelationDirection::From
        && relation
            .label
            .as_deref()
            .is_some_and(|label| closing.contains(&relation_label_key(label)))
}

/// How the rest of the draft can name a new project's tasks.
struct ProjectNames<'a> {
    stem: &'a str,
    /// The parent's route, whose note the project moves its tasks out of.
    route: &'a str,
    parent: &'a Path,
    bullets: &'a [AuthoredSubBullet],
}

/// The task a row's edge names, as the project sees it.
enum NamedTask {
    /// Another row.
    Row(usize),
    /// The block ID of a task the project moves in.
    Moved(String),
    Vault(PathBuf, String),
}

impl ProjectNames<'_> {
    /// The task at the other end of an edge. The edge writer refuses a task
    /// it cannot find, so a failed lookup needs no answer here.
    fn find(
        &self,
        ctx: &DependencyContext,
        planner: &mut CaptureBatchPlanner,
        bob_dir: &Path,
        target: &RowTarget,
    ) -> Option<NamedTask> {
        let task = match target {
            RowTarget::Row { row, .. } => return Some(NamedTask::Row(*row)),
            RowTarget::Task(task) => task,
        };
        if let Some(row) = self.row_of(task) {
            return Some(NamedTask::Row(row));
        }
        let id = task.block_id.clone();
        let here = task.note.eq_ignore_ascii_case(self.route)
            || task.note.eq_ignore_ascii_case(self.stem);
        if here && self.moves(&id) {
            return Some(NamedTask::Moved(id));
        }
        let home = resolve_dependency_home(ctx, planner, bob_dir, task).ok()?;
        Some(NamedTask::Vault(home, id))
    }

    /// Whether a task is open before any row edge is written.
    fn is_open(
        &self,
        ctx: &DependencyContext,
        planner: &mut CaptureBatchPlanner,
        bob_dir: &Path,
        task: &NamedTask,
    ) -> bool {
        let (home, id) = match task {
            NamedTask::Row(row) => {
                return self.born_open(*row, ctx.settings());
            }
            NamedTask::Moved(id) => (self.parent, id),
            NamedTask::Vault(home, id) => (home.as_path(), id),
        };
        !crate::native::task_dependencies::is_archive_path(home)
            && staged_task_open(ctx, planner, bob_dir, home, id)
    }

    /// The row a typed `note:id` names in the new note.
    fn row_of(&self, task: &ParsedDependency) -> Option<usize> {
        if !task.note.eq_ignore_ascii_case(self.stem) {
            return None;
        }
        self.bullets
            .iter()
            .find(|bullet| {
                bullet
                    .task_id
                    .as_ref()
                    .is_some_and(|own| own.block_id == task.block_id)
            })
            .and_then(|bullet| bullet.draft_row)
    }

    fn moves(&self, block_id: &str) -> bool {
        self.bullets
            .iter()
            .filter_map(|bullet| bullet.move_task.as_ref())
            .any(|movement| movement.block_id.as_deref() == Some(block_id))
    }

    fn born_open(
        &self,
        row: usize,
        settings: &note_tasks::NoteTaskSettings,
    ) -> bool {
        self.bullets
            .iter()
            .find(|bullet| bullet.draft_row == Some(row))
            .is_none_or(|bullet| row_born_open(bullet, settings))
    }
}

/// Whether a new project's task starts open, so that waiting on it blocks.
/// Only a typed checkbox can say otherwise, and `:id` overrides one.
pub(crate) fn row_born_open(
    bullet: &AuthoredSubBullet,
    settings: &note_tasks::NoteTaskSettings,
) -> bool {
    if bullet.task_id.as_ref().is_some_and(|task| task.link) {
        return true;
    }
    split_leading_checkbox(bullet.body.trim())
        .0
        .and_then(|symbol| settings.status_types.get(&symbol))
        .is_none_or(|status| status.is_open())
}

/// Every edge is written, so say why each held link was not made and raise
/// what it waits on. `^prj` tasks are walked through, never raised (§13.4).
pub(super) fn settle_held_links(
    projects: &[HeldProject],
    items: &mut [PlannedCaptureItem],
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
) -> Result<(), CaptureError> {
    if projects.is_empty() {
        return Ok(());
    }
    // A moved task brings edges of its own, and a tagged `^prj` inherits
    // its parent's. Otherwise only an edge to the vault leaves the draft.
    let mut whole_vault = draft_vault_touched(ctx);
    for project in projects {
        whole_vault = whole_vault
            || project.links.iter().any(|link| link.moved)
            || project_is_tagged(ctx, planner, bob_dir, &project.note)?;
    }
    let mut guard = HeldLinkGuard::build(ctx, planner, bob_dir, whole_vault)?;
    for project in projects {
        let result = &mut items[project.item].result;
        if project.project {
            let held =
                guard.reasons(ctx, planner, bob_dir, &project.note, None)?;
            let promoted = if project.links.is_empty() {
                Vec::new()
            } else {
                let name = display_relative(&project.note);
                guard.promote(ctx, planner, bob_dir, &held, &name)?
            };
            result.link_guard =
                Some(LinkGuardJson::not_linked(&held.reasons, promoted, None));
        }
        let project_says_why = result.link_guard.is_some();
        for link in &project.links {
            let id = link.block_id.as_str();
            let mut held = guard.reasons(
                ctx,
                planner,
                bob_dir,
                &project.note,
                Some(id),
            )?;
            if held.reasons.is_empty() {
                // A later row or item closed what this waited on. Its
                // successor offer covers the task now, as for any other
                // item.
                let waited_on = guard.prerequisites(&project.note, id);
                if waited_on.is_empty() {
                    continue;
                }
                held.own = true;
                held.reasons.push(BlockedReason {
                    kind: "local_dependency",
                    label: format!("waits on {}", waited_on.join(", ")),
                });
            }
            let promoted = guard.promote(
                ctx,
                planner,
                bob_dir,
                &held,
                &format!("new task ^{id}"),
            )?;
            let not_linked =
                LinkGuardJson::not_linked(&held.reasons, promoted, None);
            let Some(note) = result.project_note.as_mut() else {
                continue;
            };
            if link.moved {
                report_held_move(note, link, &not_linked);
            }
            // The one project guard already covers a task that has no
            // reason of its own.
            if held.own || !project_says_why {
                note.task_link_guards.push(ProjectTaskLinkGuardJson {
                    block_id: link.block_id.clone(),
                    guard: not_linked,
                });
            }
        }
    }
    Ok(())
}

fn report_held_move(
    note: &mut ProjectNoteSummary,
    link: &WithheldLink,
    guard: &LinkGuardJson,
) {
    let Some(task) = note
        .moved_tasks
        .iter_mut()
        .find(|task| task.block_id == link.block_id)
    else {
        return;
    };
    task.not_linked = guard.reasons.first().cloned();
    let reason = guard.detail.as_deref().map(move_guard_reason);
    task.detail =
        super::move_consequence::describe(&super::move_consequence::Outcome {
            sigil: task.sigil,
            previous_status: task.previous_status_symbol,
            status: task.status_symbol,
            existing_today_link: None,
            added_today_link: None,
            own_scheduled: None,
            project_starts: None,
            guard: super::move_consequence::LinkGuard::Consume {
                reason: reason.unwrap_or_else(|| "blocked".to_string()),
            },
            id_added: link.id_added.clone(),
        });
}

/// Bring what each new project reports about its links in step with the
/// staged notes: later edges and items can shift a task's line, change its
/// status, or take its link back.
pub(super) fn refresh_project_links(
    items: &mut [PlannedCaptureItem],
    ctx: &DependencyContext,
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
) {
    let day = planner.peek_text(&pomodoro::day_file_for(bob_dir));
    for item in items {
        let result = &mut item.result;
        let Some(note) = result.project_note.as_mut() else {
            continue;
        };
        if note.task_links.is_empty() && note.moved_tasks.is_empty() {
            continue;
        }
        let path = bob_dir.join(&note.basename);
        let Some(contents) = planner.peek_text(&path) else {
            continue;
        };
        let scan = note_tasks::scan(&contents, ctx.settings());
        let lines: Vec<&str> = contents.lines().collect();
        let find = |id: &str| match scan.by_block_id(id) {
            BlockIdLookup::Found(task) => {
                Some((task, *lines.get(task.line_index)?))
            }
            _ => None,
        };
        // A task that left this note took its link along; one that is
        // still here was unlinked if the day no longer names it.
        let refresh = |link: &mut ProjectTaskLinkJson| {
            let Some((_, line)) = find(&link.block_id) else {
                return true;
            };
            link.task_line = line.to_string();
            day.as_ref()
                .is_none_or(|day| day.contains(&link.block_link))
        };
        let had_links = !note.task_links.is_empty();
        note.task_links.retain_mut(refresh);
        for moved in &mut note.moved_tasks {
            let Some((task, _)) = find(&moved.block_id) else {
                continue;
            };
            moved.line = task.line_index + 1;
            if moved.status_symbol != task.status_symbol {
                moved.status_symbol = task.status_symbol;
                moved.status_name =
                    task_complete::status_name_for(bob_dir, task.status_symbol);
            }
            if moved.link.as_mut().is_some_and(|link| !refresh(link)) {
                moved.link = None;
                moved.detail = None;
            }
        }
        if had_links && note.task_links.is_empty() {
            result.day_file = None;
            result.pomodoro_link_placement = None;
            result.pomodoro_link_destination = None;
            // An offer names its Pomodoro with or without a link.
            if note.form.is_none() {
                result.pomodoro_name = None;
            }
            result.creates_pomodoro = None;
        }
    }
}
