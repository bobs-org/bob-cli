//! Dependencies and relations of a new project's task rows.
//!
//! The batch planner resolves the `&`, `*`, `~`, and `~~` modifiers of a
//! project's rows and hands them over as a [`ProjectRowPlan`]. The project
//! writer gives an ID to every row an edge needs to name, stages the note
//! with its moves, and only then writes the edges, through the writers every
//! other task uses. An edge to a later item is not in the plan: Pass 2
//! writes it.
//!
//! Rows are keyed by [`AuthoredSubBullet::draft_row`], never by title or
//! line number.

use super::*;
use crate::native::capture_block_ids::{mint_block_id, mint_for_task_line};
use crate::native::capture_language::{
    split_leading_checkbox, ParsedDependency, ParsedRelation,
};
use std::collections::HashSet;

/// The task at the other end of a row's edge.
pub(super) enum RowTarget {
    /// Another row of the same project.
    Row { row: usize, raw: String },
    /// A typed vault locator, or the proven task of an earlier item.
    Task(ParsedDependency),
}

/// One `~` / `~~` of a row.
pub(super) struct RowRelation {
    pub(super) typed: ParsedRelation,
    pub(super) target: RowTarget,
}

/// The edges one row owns, in typed order.
pub(super) struct RowEdges {
    pub(super) row: usize,
    /// `&`: the row waits on these.
    pub(super) waits_on: Vec<RowTarget>,
    /// `*`: these wait on the row.
    pub(super) blocks: Vec<RowTarget>,
    /// `~` / `~~`: the row is related to these.
    pub(super) relations: Vec<RowRelation>,
}

impl RowEdges {
    pub(super) fn is_empty(&self) -> bool {
        self.waits_on.is_empty()
            && self.blocks.is_empty()
            && self.relations.is_empty()
    }

    fn targets_mut(&mut self) -> impl Iterator<Item = &mut RowTarget> {
        self.waits_on.iter_mut().chain(&mut self.blocks).chain(
            self.relations
                .iter_mut()
                .map(|relation| &mut relation.target),
        )
    }
}

/// What the draft says about one new project's rows. Empty for every other
/// item, and for a project without relationships.
#[derive(Default)]
pub(super) struct ProjectRowPlan {
    /// Rows an edge has to name, so they need a block ID. Includes rows
    /// that only a later item's edge names.
    pub(super) addressed: BTreeSet<usize>,
    /// Edges to write with the project, in row order.
    pub(super) edges: Vec<RowEdges>,
    /// Tasks these edges, or a later item's, leave blocked.
    pub(super) held: HeldLinks,
    /// Block ID of every task row that has one, in the staged note. The
    /// project writer fills this in; the batch planner reads it back.
    pub(super) staged_ids: BTreeMap<usize, String>,
}

/// Everything the edge writers report, for the owning project's result.
#[derive(Default)]
pub(super) struct ProjectRowWrites {
    pub(super) summaries: Vec<DependencyUpdateJson>,
    /// Pomodoros the row being written touched.
    pomodoro_refs: Vec<PomodoroBlockRef>,
    pub(super) blocks_line_updates: Vec<BlocksLineUpdateJson>,
    pub(super) absorbed_plain_links: Vec<AbsorbedPlainLinkJson>,
    pub(super) linked_from_line_updates: Vec<BlocksLineUpdateJson>,
    /// What each row's relations did, in row order.
    pub(super) relations: Vec<ItemRelationReports>,
    /// The tasks and merged lines all of these writes touched.
    pub(super) lines: StagedLines,
}

impl ProjectRowPlan {
    /// Give every addressed row without an ID one. It then renders exactly
    /// like a row the author named with ` ^id`.
    pub(super) fn mint_ids(
        &self,
        bullets: &mut [AuthoredSubBullet],
        ids: &mut ProjectRowIds,
        note: &Path,
        planner: &mut CaptureBatchPlanner,
        ctx: &mut DependencyContext,
    ) -> Result<(), CaptureError> {
        for bullet in bullets {
            let addressed = bullet
                .draft_row
                .is_some_and(|row| self.addressed.contains(&row));
            if !addressed
                || bullet.task_id.is_some()
                || bullet.move_task.is_some()
            {
                continue;
            }
            let (_, text) = split_leading_checkbox(bullet.body.trim());
            let block_id = ids.mint_task(text, note, planner)?;
            ctx.reserve_block_id(note.to_path_buf(), block_id.clone());
            bullet.task_id =
                Some(crate::native::capture_language::ProjectTaskId {
                    block_id,
                    link: false,
                });
        }
        Ok(())
    }

    /// This project moved `moved` out of `source`, so an edge to one of
    /// them follows it into `note`.
    pub(super) fn follow_moves(
        &mut self,
        source: &Path,
        note: &Path,
        moved: &BTreeSet<&str>,
    ) {
        let source_route = route_without_extension(source);
        for target in self.edges.iter_mut().flat_map(RowEdges::targets_mut) {
            let RowTarget::Task(task) = target else {
                continue;
            };
            let from_source = match &task.home {
                Some(home) => home == source,
                None => task.note == source_route,
            };
            if from_source && moved.contains(task.block_id.as_str()) {
                task.note = route_without_extension(note);
                task.home = Some(note.to_path_buf());
            }
        }
    }

    /// Match each authored row to its task in the staged note. Only rows
    /// this project rendered qualify: a moved task already existed.
    pub(super) fn bind(
        &mut self,
        bullets: &[AuthoredSubBullet],
        rendered: &[capture_project_note::RenderedTask],
        staged: &str,
        settings: &note_tasks::NoteTaskSettings,
    ) {
        let scan = note_tasks::scan(staged, settings);
        for task in rendered {
            let row = task
                .source_index
                .and_then(|index| bullets.get(index))
                .and_then(|bullet| bullet.draft_row);
            if let (Some(row), Some(block_id)) = (row, &task.block_id)
                && matches!(scan.by_block_id(block_id), BlockIdLookup::Found(_))
            {
                self.staged_ids.insert(row, block_id.clone());
            }
        }
    }

    /// Write every planned edge against the staged note: each row's `&`,
    /// then its `*`, then its relations with their label effects, in row
    /// order, as for ordinary items.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn write_edges(
        &self,
        note: &Path,
        kind: &CaptureKind,
        request: &CaptureRequest,
        ctx: &mut DependencyContext,
        planner: &mut CaptureBatchPlanner,
        now: chrono::NaiveDateTime,
        warnings: &mut Vec<CaptureWarning>,
        preview_marks: &mut PreviewMarks,
    ) -> Result<ProjectRowWrites, CaptureError> {
        let bob_dir = request.bob_dir.as_path();
        let day_file = pomodoro::day_file_for(bob_dir);
        let mut writes = ProjectRowWrites::default();
        for edges in &self.edges {
            let waits_on = self.locate_all(&edges.waits_on, note)?;
            let blocks = self.locate_all(&edges.blocks, note)?;
            let relations = edges
                .relations
                .iter()
                .map(|relation| {
                    self.locate(&relation.target, note)
                        .map(|task| relation_to(&relation.typed, task))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let first = waits_on
                .iter()
                .chain(&blocks)
                .map(|task| &task.raw)
                .chain(relations.iter().map(|relation| &relation.raw))
                .next();
            let Some(first) = first else {
                continue;
            };
            let owner = DependentRef {
                relative: note.to_path_buf(),
                block_id: self
                    .staged_ids
                    .get(&edges.row)
                    .cloned()
                    .ok_or_else(|| draft_identity_missing(first))?,
            };
            planner.begin_day_step(&day_file);
            if !waits_on.is_empty() {
                let mut update = plan_existing_task_dependencies(
                    ctx,
                    planner,
                    bob_dir,
                    now,
                    &owner,
                    &waits_on,
                    warnings,
                    ExistingDependencyOptions::ampersand(),
                )?;
                // The row reports like any other task its item creates.
                update.summary.new_task = true;
                writes.absorb(update, planner, bob_dir);
            }
            if !blocks.is_empty() {
                for update in plan_blocked_task_writes(
                    ctx,
                    planner,
                    bob_dir,
                    now,
                    &owner,
                    &blocks,
                    warnings,
                    ExistingDependencyOptions::star_new_blocker(),
                )? {
                    writes.absorb(update, planner, bob_dir);
                }
            }
            if !relations.is_empty() {
                let owner = RelationOwner::from_dependent(
                    ctx, planner, bob_dir, &owner,
                )?;
                let mut reports = plan_item_relations(
                    ctx,
                    planner,
                    request,
                    TypedModifiers {
                        kind,
                        dependencies: &waits_on,
                        blocked_tasks: &blocks,
                        relations: &relations,
                    },
                    &owner,
                    RelationOwnerKind::Staged,
                    now,
                    warnings,
                    preview_marks,
                )?;
                reports.settle_offers(planner, bob_dir);
                reports.hand_over_lines(planner, bob_dir, &mut writes.lines);
                writes
                    .pomodoro_refs
                    .append(&mut reports.close.pomodoro_refs);
                writes.relations.push(reports);
            }
            planner.end_day_step(
                &day_file,
                std::mem::take(&mut writes.pomodoro_refs),
            );
        }
        Ok(writes)
    }

    fn locate_all(
        &self,
        targets: &[RowTarget],
        note: &Path,
    ) -> Result<Vec<ParsedDependency>, CaptureError> {
        targets
            .iter()
            .map(|target| self.locate(target, note))
            .collect()
    }

    fn locate(
        &self,
        target: &RowTarget,
        note: &Path,
    ) -> Result<ParsedDependency, CaptureError> {
        match target {
            RowTarget::Task(task) => Ok(task.clone()),
            RowTarget::Row { row, raw } => self
                .staged_ids
                .get(row)
                .map(|block_id| proven_dependency(raw, note, block_id))
                .ok_or_else(|| draft_identity_missing(raw)),
        }
    }
}

impl ProjectRowWrites {
    fn absorb(
        &mut self,
        update: PlannedDependencyUpdate,
        planner: &CaptureBatchPlanner,
        bob_dir: &Path,
    ) {
        let mut refs = Vec::new();
        absorb_dependency_write(
            update,
            &mut self.summaries,
            &mut refs,
            &mut self.pomodoro_refs,
            &mut self.blocks_line_updates,
            &mut self.absorbed_plain_links,
            &mut self.linked_from_line_updates,
        );
        self.lines.record(planner, bob_dir, refs, Vec::new());
    }
}

/// A modifier whose task this capture has staged at a known path and ID.
pub(super) fn proven_dependency(
    raw: &str,
    home: &Path,
    block_id: &str,
) -> ParsedDependency {
    ParsedDependency {
        raw: raw.to_string(),
        note: route_without_extension(home),
        block_id: block_id.to_string(),
        quoted: false,
        draft_ref: None,
        home: Some(home.to_path_buf()),
        span: None,
    }
}

/// The task a relation names, in the shape `&` and `*` name theirs.
pub(super) fn related_task(relation: &ParsedRelation) -> ParsedDependency {
    ParsedDependency {
        raw: relation.raw.clone(),
        note: relation.note.clone(),
        block_id: relation.block_id.clone(),
        quoted: relation.quoted,
        draft_ref: relation.draft_ref.clone(),
        home: relation.home.clone(),
        span: relation.span,
    }
}

/// The same relation, with `task` as its related task.
pub(super) fn relation_to(
    typed: &ParsedRelation,
    task: ParsedDependency,
) -> ParsedRelation {
    ParsedRelation {
        note: task.note,
        block_id: task.block_id,
        home: task.home,
        draft_ref: None,
        ..typed.clone()
    }
}

/// A draft reference whose task Bob staged but cannot name for certain.
/// Every valid draft proves its tasks, so this only stops a wrong write.
pub(super) fn draft_identity_missing(raw: &str) -> CaptureError {
    CaptureError::io_code(
        format!(
            "`{raw}` names a task in this capture whose staged \
             identity cannot be proven; capture the tasks first, \
             then add the link"
        ),
        "local_ref_unproven",
    )
}

/// The block IDs one new project note may not mint. Rows that a reference
/// names and rows that an offer selects draw from the same set.
pub(super) struct ProjectRowIds {
    taken: BTreeSet<String>,
}

impl ProjectRowIds {
    /// Start from the rows' authored IDs, the project's own `^prj`, and
    /// `reserved`: IDs the rest of the draft claims in this note, moved
    /// IDs, and the IDs a moved block carries with it.
    pub(super) fn new(
        bullets: &[AuthoredSubBullet],
        reserved: impl IntoIterator<Item = String>,
    ) -> Self {
        let authored = bullets
            .iter()
            .filter_map(|bullet| bullet.task_id.as_ref())
            .map(|task| task.block_id.clone());
        Self {
            taken: authored
                .chain(["prj".to_string()])
                .chain(reserved)
                .collect(),
        }
    }

    /// Mint an ID from a row's text.
    pub(super) fn mint(&mut self, text: &str) -> String {
        let minted = mint_block_id(text, &self.used());
        self.taken.insert(minted.clone());
        minted
    }

    /// Mint an ID for a row a reference names. A recurring task gets an
    /// occurrence ID, as it does everywhere else.
    fn mint_task(
        &mut self,
        text: &str,
        note: &Path,
        planner: &mut CaptureBatchPlanner,
    ) -> Result<String, CaptureError> {
        let minted = mint_for_task_line(
            text,
            text,
            &self.used(),
            note,
            "",
            &mut planner.id_reservations,
        )
        .map_err(CaptureError::io)?;
        self.taken.insert(minted.clone());
        Ok(minted)
    }

    fn used(&self) -> HashSet<&str> {
        self.taken.iter().map(String::as_str).collect()
    }
}
