use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use super::report::{
    FollowUpView, NoteView, ParentView, ReferenceResult, TaskView, UndoView,
};
use crate::native::{
    freshness::placement::stamp_fresh,
    highlights_ref::{split_frontmatter, Config},
    note_queue::reading::READING_TASK_QUEUED,
    parent_notes::{
        parent_candidates, resolve_parent, ParentCandidate, ParentError,
        ParentMatchKind, ResolvedParent,
    },
    projects::{plan_parent_catalog_for_child, ParentCatalogFailure},
    ref_library::{
        build_index,
        output::ErrorCandidate,
        show::{resolve_show, ShowFailure},
        LibraryConfig, RefIndex, RefRow,
    },
    ref_residence::{
        apply_residence_projection, apply_residence_projection_routes,
        edit_parent_only, ResidenceOutcome,
    },
    ref_tasks::{
        find_managed_embed, find_trackers, has_ref_token, is_open_mark,
        LocatedRefTask, Selected,
    },
    task_dependencies::{self, is_archive_path},
    task_locator,
    task_move::{
        compute_move_relocation, plan_task_move, IdCollisionPolicy,
        MovePlacement, MovePlan, MoveRecord, MoveRequest, MoveSelector,
        SnapshotScan, VaultSnapshot,
    },
    task_settle,
    task_status_hooks_write::{
        capture_optional, planned_write, push_new_inputs, CaptureError,
        InputKind, InputSnapshot, WritePlan,
    },
    vault_links::NoteIndex,
};

#[derive(Debug, Clone)]
pub(super) struct Failure {
    pub code: String,
    pub message: String,
    pub hint: Option<String>,
    pub candidates: Vec<ErrorCandidate>,
    pub exit: i32,
}

impl Failure {
    pub fn new(
        code: impl Into<String>,
        message: impl Into<String>,
        hint: Option<impl Into<String>>,
    ) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            hint: hint.map(Into::into),
            candidates: Vec::new(),
            exit: 1,
        }
    }

    fn with_candidates(mut self, candidates: Vec<ErrorCandidate>) -> Self {
        self.candidates = candidates;
        self
    }
}

#[derive(Debug, Clone)]
pub(super) struct Request {
    pub refs: Vec<String>,
    pub parent: String,
    pub follow_ups: bool,
}

pub(super) struct Prepared {
    pub results: Vec<ReferenceResult>,
    pub write_plan: WritePlan,
    pub warnings: Vec<String>,
}

pub(super) fn build(
    config: &Config,
    scan: &SnapshotScan,
    request: &Request,
    bob_dir_override: Option<&Path>,
    ref_dir_override: Option<&Path>,
    offline: bool,
) -> Result<Prepared, Failure> {
    let ref_index = build_index(&LibraryConfig {
        bob_dir: config.bob_dir.clone(),
        ref_dir: config.ref_dir.clone(),
        xlib_dir: config.xlib_dir.clone(),
    })
    .map_err(|error| {
        Failure::new(
            "reference_index_failed",
            error.to_string(),
            None::<String>,
        )
    })?;
    let parents = parent_candidates(&config.bob_dir);
    for candidate in &parents {
        verify_disk_matches_snapshot(
            &config.bob_dir,
            scan,
            &PathBuf::from(format!("{}.md", candidate.route)),
        )?;
    }
    let parent = resolve_parent(&config.bob_dir, &request.parent)
        .map_err(parent_failure)?;
    let parent_path = PathBuf::from(format!("{}.md", parent.route));
    verify_disk_matches_snapshot(&config.bob_dir, scan, &parent_path)?;

    let mut resolved = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in &request.refs {
        let show = resolve_show(&ref_index, raw)
            .map_err(|failure| show_failure(raw, failure))?;
        let row = &ref_index.rows[show.row];
        let path = PathBuf::from(&row.path);
        verify_disk_matches_snapshot(&config.bob_dir, scan, &path)?;
        if seen.insert(path.clone()) {
            resolved.push((raw.clone(), show, row.clone()));
        }
    }
    if resolved.is_empty() {
        return Err(Failure::new(
            "unknown_reference",
            "no reference locators were supplied",
            None::<String>,
        ));
    }

    let original = scan.snapshot.clone();
    let mut staged = original.clone();
    let mut postimages = BTreeMap::new();
    let mut moves = Vec::new();
    let mut repaired_files = BTreeMap::<String, BTreeSet<String>>::new();
    let mut results = Vec::new();
    let mut warnings = Vec::new();
    let mut needs_reconcile = false;

    for (raw, show, row) in resolved {
        let ref_path = PathBuf::from(&row.path);
        let reference_text = staged
            .notes
            .get(&ref_path)
            .ok_or_else(|| stale_failure(&row.path))?
            .clone();
        let current_embed = managed_embed(&reference_text);
        let body = note_body(&reference_text);
        let v1 = find_trackers(&body);
        let selection =
            ref_index
                .ref_tasks
                .select(&row.path, &v1, row.parent.as_deref());
        if let Some(diagnostic) = selection
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "open_v1_tracker")
        {
            return Err(Failure::new(
                "open_v1_tracker",
                diagnostic.detail.clone(),
                Some("run bob ref migrate-tasks first"),
            ));
        }
        if let Some(diagnostic) = selection
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "multiple_open_ref_tasks")
        {
            return Err(Failure::new(
                "multiple_open_ref_tasks",
                diagnostic.detail.clone(),
                Some("resolve the duplicate reading tasks, then retry"),
            ));
        }

        let candidates = ref_index.ref_tasks.candidates(&row.path);
        if let Some(queued) =
            candidates.iter().find_map(|task| task.queued.as_ref())
        {
            return Err(Failure::new(
                READING_TASK_QUEUED,
                queued.message(&row.path),
                Some(queued.hint()),
            ));
        }
        for candidate in candidates {
            verify_disk_matches_snapshot(
                &config.bob_dir,
                scan,
                Path::new(&candidate.path),
            )?;
        }
        for follow_up in ref_index.ref_tasks.follow_ups(&row.path) {
            verify_disk_matches_snapshot(
                &config.bob_dir,
                scan,
                Path::new(&follow_up.path),
            )?;
        }
        let selected = selection.task.map(|Selected::V2(task)| task);
        if selected
            .as_ref()
            .is_some_and(|task| task.archived && is_open_mark(task.mark))
            || (selected.is_none()
                && candidates
                    .iter()
                    .any(|task| task.archived && is_open_mark(task.mark)))
        {
            return Err(Failure::new(
                "open_archived_task",
                format!(
                    "the reading task for {} is open under done/",
                    row.path
                ),
                Some("close the task, or restore it with bob task restore, before reparenting"),
            ));
        }

        let has_v2_shape =
            row.v2 || !candidates.is_empty() || current_embed.is_some();
        if selected.is_none() && has_v2_shape {
            return Err(Failure::new(
                "unresolved_ref_task",
                format!("{} has a v2 reference shape, but no reading task can be selected safely", row.path),
                Some("repair the reference/task projection before reparenting"),
            ));
        }

        let from_route = selected
            .as_ref()
            .and_then(|task| task.residence.clone())
            .or_else(|| row.parent.clone());
        let mut from = from_route.as_deref().and_then(|route| {
            parent_view_for_route(route, &parents, "task_residence")
        });
        let to = parent_view(&parent);
        let destination = parent_path.clone();
        let parent_before = parent_scalar(&reference_text);
        let mut note_parent_after = parent.route.clone();
        let mut follow_view = FollowUpView::default();
        let mut task_view = None;
        let mut marker = None;
        let mut outcome = String::from("frontmatter_updated");
        let ownership;
        let mut ref_postimage = reference_text.clone();
        let mut embed_route = parent.route.clone();

        if let Some(selected) = selected {
            let source_path = PathBuf::from(&selected.path);
            let block_id = selected.block_id.clone().ok_or_else(|| {
                Failure::new(
                    "unresolved_ref_task",
                    format!(
                        "reading task in {} has no stable block ID",
                        selected.path
                    ),
                    Some("repair its ^ref-… block ID before reparenting"),
                )
            })?;
            verify_disk_matches_snapshot(&config.bob_dir, scan, &source_path)?;
            let source_contents = staged
                .notes
                .get(&source_path)
                .ok_or_else(|| stale_failure(&selected.path))?
                .clone();
            let from_line =
                line_number_for_block_id(&source_contents, &block_id)
                    .ok_or_else(|| stale_failure(&selected.path))?;
            stay_follow_ups(
                &mut follow_view,
                &staged,
                ref_index.ref_tasks.follow_ups(&row.path).iter().map(
                    |follow| {
                        (
                            follow.path.as_str(),
                            follow.line_index,
                            follow.block_id.as_str(),
                        )
                    },
                ),
            );

            if is_book_project_reading_task(
                &row,
                &selected,
                &source_contents,
                &block_id,
            ) {
                let book = apply_book_reparent(
                    &mut staged,
                    &mut postimages,
                    &mut repaired_files,
                    &selected,
                    &parent,
                    &parents,
                    &source_contents,
                    from_line,
                    &block_id,
                    &row.path,
                )?;
                ownership = "book_project".to_string();
                outcome = book.outcome;
                from = book.from;
                note_parent_after = book.book_stem.clone();
                embed_route = book.book_stem;
                task_view = Some(book.task);
            } else if selected.archived {
                ownership = "archived_task".to_string();
                let archive_plan = super::archive::plan_archive_transplant(
                    &staged,
                    &source_path,
                    &block_id,
                    &destination,
                )
                .map_err(|error| archive_failure(&row.path, error))?;
                embed_route = archive_plan.embed_route.clone();
                if archive_plan.same_archive {
                    match apply_residence_projection_routes(
                        &reference_text,
                        &parent.route,
                        &embed_route,
                        &block_id,
                        None,
                    ) {
                        ResidenceOutcome::Updated { contents, .. } => {
                            ref_postimage = contents;
                            outcome = "repaired".to_string();
                        }
                        ResidenceOutcome::Unchanged => {
                            outcome = "unchanged".to_string()
                        }
                        ResidenceOutcome::Skipped { reason } => {
                            return Err(projection_failure(&row.path, reason))
                        }
                    }
                    task_view = Some(TaskView {
                        from: Some(selected.path.clone()),
                        to: Some(display_relative(&archive_plan.dest_archive)),
                        block_id,
                        from_line: Some(from_line),
                        to_line: Some(from_line),
                    });
                } else {
                    for (path, contents) in &archive_plan.postimages {
                        staged.notes.insert(path.clone(), contents.clone());
                        postimages.insert(path.clone(), contents.clone());
                        repaired_files
                            .entry(row.path.clone())
                            .or_default()
                            .insert(path.display().to_string());
                    }
                    let moved_id = archive_plan.block_id.clone();
                    match apply_residence_projection_routes(
                        staged
                            .notes
                            .get(&ref_path)
                            .map(String::as_str)
                            .unwrap_or(&reference_text),
                        &parent.route,
                        &embed_route,
                        &moved_id,
                        Some(block_id.as_str()),
                    ) {
                        ResidenceOutcome::Updated { contents, .. } => {
                            ref_postimage = contents
                        }
                        ResidenceOutcome::Unchanged => {
                            ref_postimage = staged
                                .notes
                                .get(&ref_path)
                                .cloned()
                                .unwrap_or(reference_text.clone())
                        }
                        ResidenceOutcome::Skipped { reason } => {
                            return Err(projection_failure(&row.path, reason))
                        }
                    }
                    staged
                        .notes
                        .insert(ref_path.clone(), ref_postimage.clone());
                    postimages.insert(ref_path.clone(), ref_postimage.clone());
                    moves.extend(archive_plan.moves.iter().cloned());
                    outcome = "moved".to_string();
                    task_view = Some(TaskView {
                        from: Some(selected.path.clone()),
                        to: Some(display_relative(&archive_plan.dest_archive)),
                        block_id: moved_id,
                        from_line: Some(from_line),
                        to_line: Some(archive_plan.dest_line),
                    });
                }
            } else {
                ownership = "live_task".to_string();
                let same_parent = source_path == destination;
                let mut follow_ids = Vec::new();
                follow_view = FollowUpView::default();
                let follow_refs = ref_index.ref_tasks.follow_ups(&row.path);
                for follow in follow_refs {
                    let is_open = is_open_mark(follow.mark);
                    let follow_path = PathBuf::from(&follow.path);
                    let line =
                        staged.notes.get(&follow_path).and_then(|contents| {
                            follow_up_source_line(
                                contents,
                                follow.line_index,
                                &follow.block_id,
                            )
                        });
                    let own_id = line.and_then(trailing_task_block_id);
                    let locator = own_id
                        .as_ref()
                        .map(|id| format!("{}#^{id}", follow.path));
                    let eligible = request.follow_ups
                        && is_open
                        && line.is_some_and(has_task_tag)
                        && follow_path == source_path
                        && !same_parent;
                    if eligible {
                        let id = own_id.ok_or_else(|| {
                            Failure::new(
                                "follow_up_unaddressable",
                                format!("open follow-up at {}:{} has no task block ID", follow.path, follow.line_index + 1),
                                Some("add a stable block ID before moving follow-ups"),
                            )
                        })?;
                        follow_ids.push(id.clone());
                        follow_view
                            .moved
                            .push(format!("{}#^{id}", follow.path));
                    } else {
                        follow_view.stayed.push(locator.unwrap_or_else(|| {
                            format!("{}:{}", follow.path, follow.line_index + 1)
                        }));
                    }
                }

                if same_parent {
                    match apply_residence_projection(
                        &reference_text,
                        &parent.route,
                        &block_id,
                        None,
                    ) {
                        ResidenceOutcome::Updated { contents, .. } => {
                            ref_postimage = contents;
                            outcome = "repaired".to_string();
                        }
                        ResidenceOutcome::Unchanged => {
                            outcome = "unchanged".to_string()
                        }
                        ResidenceOutcome::Skipped { reason } => {
                            return Err(projection_failure(&row.path, reason))
                        }
                    }
                } else {
                    let mut selectors =
                        vec![MoveSelector::Block(block_id.clone())];
                    selectors.extend(
                        follow_ids.iter().cloned().map(MoveSelector::Block),
                    );
                    let request_move = MoveRequest {
                        source: selected.path.clone(),
                        dest: parent.route.clone(),
                        selectors,
                        allow_closed: true,
                        placement: MovePlacement::Append,
                        id_collision: IdCollisionPolicy::Refuse,
                        restore: false,
                        reopen: false,
                    };
                    let move_plan = plan_task_move(&staged, &request_move)
                        .map_err(|error| move_failure(&row.path, error))?;
                    needs_reconcile |= move_plan.needs_reconcile;
                    warnings.extend(move_plan.warnings.iter().cloned());
                    for (path, contents) in &move_plan.postimages {
                        staged.notes.insert(path.clone(), contents.clone());
                        postimages.insert(path.clone(), contents.clone());
                        repaired_files
                            .entry(row.path.clone())
                            .or_default()
                            .insert(path.display().to_string());
                    }
                    let reading_move = move_plan
                        .moves
                        .iter()
                        .find(|movement| {
                            movement.old_block_id.as_deref()
                                == Some(block_id.as_str())
                        })
                        .ok_or_else(|| {
                            Failure::new(
                                "move_plan_incomplete",
                                format!("task move plan lost ^{block_id}"),
                                None::<String>,
                            )
                        })?;
                    let moved_id = reading_move
                        .new_block_id
                        .as_deref()
                        .or(reading_move.old_block_id.as_deref())
                        .unwrap_or(&block_id)
                        .to_string();
                    match apply_residence_projection(
                        staged
                            .notes
                            .get(&ref_path)
                            .map(String::as_str)
                            .unwrap_or(&reference_text),
                        &parent.route,
                        &moved_id,
                        reading_move.old_block_id.as_deref(),
                    ) {
                        ResidenceOutcome::Updated { contents, .. } => {
                            ref_postimage = contents
                        }
                        ResidenceOutcome::Unchanged => {
                            ref_postimage = staged
                                .notes
                                .get(&ref_path)
                                .cloned()
                                .unwrap_or(reference_text.clone())
                        }
                        ResidenceOutcome::Skipped { reason } => {
                            return Err(projection_failure(&row.path, reason))
                        }
                    }
                    staged
                        .notes
                        .insert(ref_path.clone(), ref_postimage.clone());
                    postimages.insert(ref_path.clone(), ref_postimage.clone());
                    moves.extend(move_plan.moves.iter().cloned());
                    outcome = "moved".to_string();
                    task_view = Some(TaskView {
                        from: Some(selected.path.clone()),
                        to: Some(parent.route.clone()),
                        block_id: moved_id,
                        from_line: Some(from_line),
                        to_line: Some(reading_move.dest_line),
                    });
                }
                if same_parent {
                    task_view = Some(TaskView {
                        from: Some(selected.path.clone()),
                        to: Some(parent.route.clone()),
                        block_id,
                        from_line: Some(from_line),
                        to_line: Some(from_line),
                    });
                }
            }
        } else {
            ownership = "frontmatter_owned".to_string();
            if v1.iter().any(|tracker| !is_open_mark(tracker.mark)) {
                marker = Some("follows_on_scan".to_string());
            }
            let (updated, _) = edit_parent_only(&reference_text, &parent.route)
                .map_err(|reason| projection_failure(&row.path, reason))?;
            if updated == reference_text {
                outcome = "unchanged".to_string();
            } else {
                ref_postimage = updated;
            }
        }

        if ref_postimage != reference_text {
            staged.notes.insert(ref_path.clone(), ref_postimage.clone());
            postimages.insert(ref_path.clone(), ref_postimage.clone());
            repaired_files
                .entry(row.path.clone())
                .or_default()
                .insert(row.path.clone());
        }
        let parent_after = Some(note_parent_after);
        let embed_after = managed_embed(&ref_postimage);
        if ownership == "live_task" || ownership == "archived_task" {
            let fallback_id = selected_block_id(&ref_index, &row.path);
            let id = task_view
                .as_ref()
                .map(|task| task.block_id.as_str())
                .or(fallback_id.as_deref());
            if let Some(id) = id {
                verify_projection(
                    &ref_postimage,
                    &row.path,
                    id,
                    &parent.route,
                    &embed_route,
                )?;
            }
        }
        if ownership == "book_project"
            && let Some(task) = &task_view
        {
            verify_book_projection(
                &ref_postimage,
                &row.path,
                &task.block_id,
                &embed_route,
            )?;
        }
        let related_family = ref_index
            .rows
            .iter()
            .filter(|candidate| {
                candidate.family == row.family && candidate.path != row.path
            })
            .map(|candidate| candidate.path.clone())
            .collect::<Vec<_>>();
        let undo = from
            .as_ref()
            .filter(|previous| previous.route != parent.route)
            .map(|previous| {
                make_undo(
                    &row.path,
                    &previous.route,
                    config,
                    request.follow_ups,
                )
            });
        let undo_hint = undo.is_none().then(|| match &from {
            None => "there is no valid prior parent route for a reverse command".to_string(),
            Some(previous) if previous.route == parent.route => {
                "the reference already had this parent, so there is no earlier residence to move back to".to_string()
            }
            Some(_) => "there is no valid prior parent route for a reverse command".to_string(),
        });
        let changed_files = repaired_files
            .get(&row.path)
            .map(|paths| paths.iter().cloned().collect())
            .unwrap_or_default();
        results.push(ReferenceResult {
            requested: raw,
            path: row.path.clone(),
            title: row.title.clone(),
            outcome,
            ownership,
            from,
            to: to.clone(),
            task: task_view,
            note: NoteView {
                path: row.path.clone(),
                parent_before: parent_before.clone(),
                parent_after,
                embed_before: current_embed,
                embed_after,
            },
            follow_ups: follow_view,
            marker,
            repaired_files: changed_files,
            relocated: false,
            needs_reconcile: false,
            related_family,
            undo,
            undo_hint,
        });
        let _ = show;
    }

    let mut move_plan = MovePlan {
        postimages: postimages.clone(),
        moves: moves.clone(),
        renamed_block_ids: Vec::new(),
        repaired_files: Vec::new(),
        needs_reconcile,
        ref_parents: Vec::new(),
        warnings: Vec::new(),
    };
    if !move_plan.moves.is_empty() {
        let live_moves: Vec<_> = moves
            .iter()
            .filter(|movement| !is_archive_path(&movement.dest_path))
            .cloned()
            .collect();
        if !live_moves.is_empty() {
            let mut reloc_plan = move_plan.clone();
            reloc_plan.moves = live_moves;
            reloc_plan.postimages = postimages.clone();
            match compute_move_relocation(
                &config.bob_dir,
                &original,
                &reloc_plan,
            ) {
                Ok((daily_edit, relocated)) => {
                    for result in &mut results {
                        result.relocated = relocated.iter().any(|info| {
                            result.task.as_ref().is_some_and(|task| {
                                task.block_id == info.block_id
                                    && task.to.as_deref()
                                        == Some(info.route.as_str())
                            })
                        });
                    }
                    if let Some((path, contents)) = daily_edit {
                        let display = path.display().to_string();
                        for info in &relocated {
                            if let Some(result) =
                                results.iter().find(|result| {
                                    result.task.as_ref().is_some_and(|task| {
                                        task.block_id == info.block_id
                                            && task.to.as_deref()
                                                == Some(info.route.as_str())
                                    })
                                })
                            {
                                repaired_files
                                    .entry(result.path.clone())
                                    .or_default()
                                    .insert(display.clone());
                            }
                        }
                        staged.notes.insert(path.clone(), contents.clone());
                        postimages.insert(path, contents);
                    }
                    for info in relocated {
                        warnings.push(format!(
                            "Pomodoro link for ^{} now uses {}",
                            info.block_id, info.to
                        ));
                    }
                }
                Err(error) => {
                    return Err(Failure::new(
                        "relocation_failed",
                        error,
                        None::<String>,
                    ))
                }
            }
        }
        stamp_moved_roots(
            &config.bob_dir,
            &mut staged,
            &mut postimages,
            &moves,
        )?;
        // These lines are for the report. The write plan settles again, and
        // guards what that read.
        let _ = settle_live_postimages(&config.bob_dir, &mut postimages);
        for (path, contents) in &postimages {
            staged.notes.insert(path.clone(), contents.clone());
        }
        for result in &mut results {
            result.needs_reconcile = move_plan.needs_reconcile;
            if let Some(task) = &mut result.task
                && let Some(found) = locate_task_line(
                    &staged,
                    &config.bob_dir,
                    &task.to,
                    &task.block_id,
                )
            {
                task.to_line = Some(found);
            }
        }
    }
    move_plan.postimages = postimages.clone();

    // Repaired-file reports describe paths whose final bytes differ from the
    // captured snapshot, shared paths appear once per affected reference.
    for result in &mut results {
        let own = repaired_files.entry(result.path.clone()).or_default();
        own.retain(|path| {
            let relative = PathBuf::from(path);
            postimages.get(&relative).is_some_and(|after| {
                original.notes.get(&relative) != Some(after)
            })
        });
        result.repaired_files = own.iter().cloned().collect();
    }

    let write_plan =
        make_write_plan(config, scan, &postimages, &moves, offline)?;
    let _ = (bob_dir_override, ref_dir_override);
    Ok(Prepared {
        results,
        write_plan,
        warnings,
    })
}

fn parent_failure(error: ParentError) -> Failure {
    let (code, candidates) = match &error {
        ParentError::Unknown { suggestions, .. } => (
            "unknown_parent",
            suggestions
                .iter()
                .map(|item| ErrorCandidate::new(&item.route, &item.label))
                .collect(),
        ),
        ParentError::Ambiguous { claimants, .. } => (
            "ambiguous_parent",
            claimants
                .iter()
                .map(|item| ErrorCandidate::new(&item.route, &item.label))
                .collect(),
        ),
        ParentError::Terminal { .. } => ("terminal_project", Vec::new()),
        ParentError::NotParent { .. }
        | ParentError::Notebook { .. }
        | ParentError::IdeaNote { .. }
        | ParentError::Album { .. } => ("not_a_parent", Vec::new()),
    };
    Failure::new(
        code,
        error.message(),
        Some("choose an eligible root area, open project, or inbox"),
    )
    .with_candidates(candidates)
}

fn show_failure(raw: &str, failure: ShowFailure) -> Failure {
    match failure {
        ShowFailure::Ambiguous { candidates, .. } => Failure::new(
            "ambiguous_reference",
            format!("reference locator {raw:?} is ambiguous"),
            Some("use an exact reference path or id"),
        )
        .with_candidates(candidates),
        ShowFailure::NotFound { candidates, .. } => Failure::new(
            "unknown_reference",
            format!("no reference matches {raw:?}"),
            Some("use an exact path, stem, id, URL, arXiv ID, DOI, or title"),
        )
        .with_candidates(candidates),
    }
}

fn archive_failure(
    ref_path: &str,
    error: super::archive::ArchiveError,
) -> Failure {
    Failure::new(
        error.code,
        format!("{ref_path}: {}", error.message),
        error.hint,
    )
}

fn stay_follow_ups<'a>(
    follow_view: &mut FollowUpView,
    staged: &VaultSnapshot,
    follow_refs: impl IntoIterator<Item = (&'a str, usize, &'a str)>,
) {
    for (path, line_index, annotation_block_id) in follow_refs {
        let follow_path = PathBuf::from(path);
        let line = staged.notes.get(&follow_path).and_then(|contents| {
            follow_up_source_line(contents, line_index, annotation_block_id)
        });
        let own_id = line.and_then(trailing_task_block_id);
        follow_view.stayed.push(own_id.map_or_else(
            || format!("{}:{}", path, line_index + 1),
            |id| format!("{path}#^{id}"),
        ));
    }
}

fn display_relative(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn move_failure(
    ref_path: &str,
    error: crate::native::task_move::PlanError,
) -> Failure {
    let code = match &error {
        crate::native::task_move::PlanError::BlockIdCollision { .. } => {
            "block_id_collision"
        }
        crate::native::task_move::PlanError::DestBlocked { .. } => {
            "blocked_destination"
        }
        crate::native::task_move::PlanError::DestKind { .. }
        | crate::native::task_move::PlanError::ProjectWithoutTasks { .. } => {
            "not_a_parent"
        }
        _ => error.code(),
    };
    Failure::new(
        code,
        format!("{ref_path}: {error}"),
        Some("fix the reported destination or task shape, then retry"),
    )
}

fn projection_failure(path: &str, reason: &str) -> Failure {
    let (code, hint) = match reason {
        "embed_disagree" => (
            "embed_conflict",
            "repair the managed embed before reparenting",
        ),
        "ambiguous_parent" => (
            "invalid_parent_frontmatter",
            "remove duplicate parent keys before retrying",
        ),
        "list_parent" => (
            "invalid_parent_frontmatter",
            "convert parent: to one scalar wikilink before retrying",
        ),
        _ => (
            "invalid_reference_projection",
            "repair the reference frontmatter before retrying",
        ),
    };
    Failure::new(
        code,
        format!("{path}: unsafe reference projection ({reason})"),
        Some(hint),
    )
}

fn stale_failure(path: &str) -> Failure {
    Failure::new(
        "stale_snapshot",
        format!("{path} changed or disappeared while the plan was being built"),
        Some("the command will rescan and rebuild before writing"),
    )
}

fn verify_disk_matches_snapshot(
    vault: &Path,
    scan: &SnapshotScan,
    path: &Path,
) -> Result<(), Failure> {
    let Some(snapshot) = scan.snapshot.notes.get(path) else {
        return Err(stale_failure(&path.display().to_string()));
    };
    let disk = fs::read_to_string(vault.join(path))
        .map_err(|_| stale_failure(&path.display().to_string()))?;
    if &disk != snapshot {
        return Err(stale_failure(&path.display().to_string()));
    }
    Ok(())
}

fn note_body(contents: &str) -> String {
    split_frontmatter(contents)
        .map(|(_, body)| body)
        .unwrap_or_else(|| contents.to_string())
}

fn managed_embed(contents: &str) -> Option<String> {
    let body = note_body(contents);
    find_managed_embed(&body)
        .map(|embed| format!("{}#^{}", embed.target, embed.block_id))
}

fn parent_view(parent: &ResolvedParent) -> ParentView {
    ParentView {
        route: parent.route.clone(),
        kind: parent.kind_name().to_string(),
        label: parent.label.clone(),
        matched: match &parent.matched {
            ParentMatchKind::Stem => "stem".to_string(),
            ParentMatchKind::Alias(alias) => format!("alias:{alias}"),
        },
    }
}

fn parent_view_for_route(
    route: &str,
    candidates: &[ParentCandidate],
    matched: &str,
) -> Option<ParentView> {
    candidates
        .iter()
        .find(|candidate| candidate.route.eq_ignore_ascii_case(route))
        .map(|candidate| ParentView {
            route: candidate.route.clone(),
            kind: crate::native::parent_notes::parent_kind_name(
                &candidate.kind,
            )
            .to_string(),
            label: candidate.label.clone(),
            matched: matched.to_string(),
        })
}

fn trailing_task_block_id(line: &str) -> Option<String> {
    line.split_whitespace()
        .last()?
        .strip_prefix('^')
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

fn has_task_tag(line: &str) -> bool {
    line.split_whitespace().any(|token| token == "#task")
}

fn line_number_for_block_id(contents: &str, block_id: &str) -> Option<usize> {
    contents
        .lines()
        .position(|line| {
            trailing_task_block_id(line).as_deref() == Some(block_id)
        })
        .map(|index| index + 1)
}

fn follow_up_source_line<'a>(
    contents: &'a str,
    line_index: usize,
    annotation_block_id: &str,
) -> Option<&'a str> {
    let target = format!("#^{annotation_block_id}");
    let lines: Vec<_> = contents.lines().collect();
    lines
        .get(line_index)
        .copied()
        .filter(|line| {
            line.contains(&target) && trailing_task_block_id(line).is_some()
        })
        .or_else(|| {
            lines.iter().copied().find(|line| {
                line.contains(&target) && trailing_task_block_id(line).is_some()
            })
        })
}

fn verify_projection(
    contents: &str,
    ref_path: &str,
    block_id: &str,
    parent_route: &str,
    embed_route: &str,
) -> Result<(), Failure> {
    let parent = parent_scalar(contents);
    if parent.as_deref() != Some(parent_route) {
        return Err(Failure::new(
            "projection_verify_failed",
            format!(
                "{ref_path} parent does not agree with task residence {parent_route}"
            ),
            None::<String>,
        ));
    }
    let embed = managed_embed(contents).ok_or_else(|| {
        Failure::new(
            "projection_verify_failed",
            format!("{ref_path} has no managed reading-task embed"),
            None::<String>,
        )
    })?;
    if embed != format!("{embed_route}#^{block_id}") {
        return Err(Failure::new(
            "projection_verify_failed",
            format!("{ref_path} embed does not name {embed_route}#^{block_id}"),
            None::<String>,
        ));
    }
    Ok(())
}

fn parent_scalar(contents: &str) -> Option<String> {
    let mut lines = contents.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    for line in lines {
        if line.trim() == "---" {
            break;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.trim() != "parent" {
            continue;
        }
        let value = value.split('#').next().unwrap_or(value).trim();
        let value = value
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
            .unwrap_or(value);
        return value
            .strip_prefix("[[")
            .and_then(|value| value.strip_suffix("]]"))
            .map(str::to_string);
    }
    None
}

fn selected_block_id(index: &RefIndex, ref_path: &str) -> Option<String> {
    index
        .ref_tasks
        .candidates(ref_path)
        .iter()
        .find_map(|task| task.block_id.clone())
}

fn make_undo(
    path: &str,
    parent: &str,
    config: &Config,
    follow_ups: bool,
) -> UndoView {
    let mut argv = vec![
        "bob".to_string(),
        "ref".to_string(),
        "reparent".to_string(),
        path.to_string(),
        parent.to_string(),
        "-b".to_string(),
        config.bob_dir.display().to_string(),
        "-r".to_string(),
        config.ref_dir.display().to_string(),
    ];
    if follow_ups {
        argv.push("-F".to_string());
    }
    UndoView {
        label: "move back",
        argv,
    }
}

fn stamp_moved_roots(
    vault: &Path,
    staged: &mut VaultSnapshot,
    postimages: &mut BTreeMap<PathBuf, String>,
    moves: &[MoveRecord],
) -> Result<(), Failure> {
    let today = crate::native::env::current_datetime().date();
    let settings = crate::native::note_tasks::read_settings(vault);
    for movement in moves {
        let Some(block_id) = movement
            .new_block_id
            .as_deref()
            .or(movement.old_block_id.as_deref())
        else {
            continue;
        };
        let route = movement
            .dest_path
            .with_extension("")
            .to_string_lossy()
            .replace('\\', "/");
        let locator = format!("{route}:{block_id}");
        let located =
            task_locator::resolve_task(&staged.notes, &locator, &settings)
                .map_err(|error| {
                    Failure::new(
                        "move_plan_incomplete",
                        error.message,
                        None::<String>,
                    )
                })?;
        let contents = staged
            .notes
            .get(&movement.dest_path)
            .ok_or_else(|| stale_failure(&route))?;
        let mut lines: Vec<String> =
            contents.split_inclusive('\n').map(str::to_string).collect();
        let index = located.task.line_index;
        let raw = lines.get(index).ok_or_else(|| stale_failure(&route))?;
        let logical = raw
            .strip_suffix("\r\n")
            .or_else(|| raw.strip_suffix('\n'))
            .unwrap_or(raw);
        let stamp = stamp_fresh(logical, today);
        if stamp.changed {
            let ending = if raw.ends_with("\r\n") {
                "\r\n"
            } else if raw.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            lines[index] = format!("{}{ending}", stamp.line);
            let updated = lines.concat();
            staged
                .notes
                .insert(movement.dest_path.clone(), updated.clone());
            postimages.insert(movement.dest_path.clone(), updated);
        }
    }
    Ok(())
}

fn locate_task_line(
    snapshot: &VaultSnapshot,
    vault: &Path,
    route: &Option<String>,
    id: &str,
) -> Option<usize> {
    let route = route.as_deref()?;
    let settings = crate::native::note_tasks::read_settings(vault);
    task_locator::resolve_task(
        &snapshot.notes,
        &format!("{route}:{id}"),
        &settings,
    )
    .ok()
    .map(|task| task.line)
}

fn settle_live_postimages(
    vault: &Path,
    postimages: &mut BTreeMap<PathBuf, String>,
) -> Vec<InputSnapshot> {
    let mut live: BTreeMap<PathBuf, String> = postimages
        .iter()
        .filter(|(path, _)| !is_archive_path(path))
        .map(|(path, contents)| (path.clone(), contents.clone()))
        .collect();
    let reads = task_settle::settle_plan_postimages(vault, &mut live);
    for (path, contents) in live {
        postimages.insert(path, contents);
    }
    reads
}

fn capture_error(relative: &Path, error: CaptureError) -> Failure {
    match error {
        CaptureError::Unstable(_) => {
            stale_failure(&relative.display().to_string())
        }
        other => {
            Failure::new("write_plan_failed", other.message(), None::<String>)
        }
    }
}

fn make_write_plan(
    config: &Config,
    scan: &SnapshotScan,
    postimages: &BTreeMap<PathBuf, String>,
    moves: &[MoveRecord],
    _offline: bool,
) -> Result<WritePlan, Failure> {
    let mut outputs = Vec::new();
    let destinations: BTreeSet<PathBuf> = moves
        .iter()
        .map(|movement| movement.dest_path.clone())
        .collect();
    let sources: BTreeSet<PathBuf> = moves
        .iter()
        .map(|movement| movement.source_path.clone())
        .collect();
    let mut settled = postimages.clone();
    let lane_reads = settle_live_postimages(&config.bob_dir, &mut settled);
    let mut paths: Vec<_> = settled.iter().collect();
    paths.sort_by(|(left, _), (right, _)| {
        output_rank(left, &destinations, &sources)
            .cmp(&output_rank(right, &destinations, &sources))
            .then_with(|| left.cmp(right))
    });
    let mut inputs = scan.inputs.clone();
    for (relative, _) in &paths {
        let absolute = config.bob_dir.join(relative);
        if inputs.iter().any(|input| input.path == absolute) {
            continue;
        }
        if !is_archive_path(relative) {
            return Err(Failure::new(
                "write_plan_failed",
                format!(
                    "{} was not in the guarded read-set",
                    relative.display()
                ),
                None::<String>,
            ));
        }
        let snapshot = capture_optional(&absolute, InputKind::Archive)
            .map_err(|error| capture_error(relative, error))?;
        if !snapshot.is_missing() {
            return Err(stale_failure(&relative.display().to_string()));
        }
        inputs.push(snapshot);
    }
    for (relative, contents) in paths {
        let absolute = config.bob_dir.join(relative);
        let original = inputs
            .iter()
            .find(|input| input.path == absolute)
            .ok_or_else(|| {
                Failure::new(
                    "write_plan_failed",
                    format!(
                        "{} was not in the guarded read-set",
                        relative.display()
                    ),
                    None::<String>,
                )
            })?;
        let before = match original.utf8_contents().map_err(|error| {
            Failure::new("write_plan_failed", error.message(), None::<String>)
        })? {
            Some(text) => text,
            None if original.is_missing() && is_archive_path(relative) => {
                String::new()
            }
            None => return Err(stale_failure(&relative.display().to_string())),
        };
        if &before == contents {
            continue;
        }
        outputs.push(
            planned_write(
                absolute,
                original,
                contents.as_bytes().to_vec(),
                true,
            )
            .map_err(|error| {
                Failure::new(
                    "write_plan_failed",
                    error.message(),
                    None::<String>,
                )
            })?,
        );
    }
    push_new_inputs(&mut inputs, lane_reads);
    Ok(WritePlan {
        vault_path: config.bob_dir.clone(),
        vault_canonical: config
            .bob_dir
            .canonicalize()
            .unwrap_or_else(|_| config.bob_dir.clone()),
        inputs,
        scan_paths: scan.scan_paths.clone(),
        outputs,
    })
}

fn output_rank(
    path: &Path,
    destinations: &BTreeSet<PathBuf>,
    sources: &BTreeSet<PathBuf>,
) -> u8 {
    if destinations.contains(path) {
        0
    } else if sources.contains(path) {
        2
    } else {
        1
    }
}

struct BookReparentOutcome {
    from: Option<ParentView>,
    outcome: String,
    task: TaskView,
    book_stem: String,
}

fn is_books_ref(row: &RefRow) -> bool {
    row.ref_type.as_deref() == Some("books")
        || row.path.replace('\\', "/").starts_with("ref/books/")
}

fn first_wikilink_target(line: &str) -> Option<String> {
    let span = task_dependencies::raw_wikilink_spans(line)
        .into_iter()
        .next()?;
    let inside = line.get(span.open + 2..span.end - 2)?;
    let target = inside
        .split('|')
        .next()
        .unwrap_or("")
        .split('#')
        .next()
        .unwrap_or("")
        .trim();
    if target.is_empty() {
        None
    } else {
        Some(target.to_string())
    }
}

fn wikilink_names_ref(target: &str, row_path: &str) -> bool {
    let path = row_path.replace('\\', "/");
    let stem = Path::new(&path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("");
    let without_md = path.strip_suffix(".md").unwrap_or(&path);
    target == stem
        || target == without_md
        || target.replace('\\', "/") == path
        || Path::new(target).file_stem().and_then(|stem| stem.to_str())
            == Some(stem)
}

fn is_book_project_reading_task(
    row: &RefRow,
    selected: &LocatedRefTask,
    source_contents: &str,
    block_id: &str,
) -> bool {
    if block_id != "prj" || !is_books_ref(row) {
        return false;
    }
    let source = Path::new(&selected.path);
    if source
        .parent()
        .is_some_and(|parent| !parent.as_os_str().is_empty())
    {
        return false;
    }
    let line = source_contents
        .lines()
        .find(|line| trailing_task_block_id(line).as_deref() == Some(block_id));
    let Some(line) = line else {
        return false;
    };
    has_ref_token(line)
        && first_wikilink_target(line)
            .is_some_and(|target| wikilink_names_ref(&target, &row.path))
}

fn apply_book_reparent(
    staged: &mut VaultSnapshot,
    postimages: &mut BTreeMap<PathBuf, String>,
    repaired_files: &mut BTreeMap<String, BTreeSet<String>>,
    selected: &LocatedRefTask,
    dest: &ResolvedParent,
    parents: &[ParentCandidate],
    source_contents: &str,
    from_line: usize,
    block_id: &str,
    ref_path: &str,
) -> Result<BookReparentOutcome, Failure> {
    if dest.kind_name() == "inbox" {
        return Err(book_catalog_missing(&dest.route));
    }
    let book_path = PathBuf::from(&selected.path);
    let book_stem = book_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("")
        .to_string();
    let old_parent = parent_scalar(source_contents);
    let from = old_parent.as_deref().and_then(|route| {
        parent_view_for_route(route, parents, "book_project")
    });
    let mut book_postimage = source_contents.to_string();
    if old_parent.as_deref() != Some(dest.route.as_str()) {
        let (updated, _) = edit_parent_only(source_contents, &dest.route)
            .map_err(|reason| projection_failure(ref_path, reason))?;
        book_postimage = updated;
    }
    staged
        .notes
        .insert(book_path.clone(), book_postimage.clone());
    let today = crate::native::env::current_datetime().date();
    let mut catalog_changed = false;
    if let Some(old) = old_parent.as_deref()
        && old != dest.route
    {
        catalog_changed |= stage_parent_catalog(
            staged,
            postimages,
            repaired_files,
            old,
            today,
            ref_path,
            false,
        )?;
    }
    catalog_changed |= stage_parent_catalog(
        staged,
        postimages,
        repaired_files,
        &dest.route,
        today,
        ref_path,
        true,
    )?;
    let book_changed = book_postimage != source_contents;
    if book_changed {
        postimages.insert(book_path, book_postimage);
        repaired_files
            .entry(ref_path.to_string())
            .or_default()
            .insert(selected.path.clone());
    }
    let outcome = if book_changed || catalog_changed {
        if old_parent.as_deref() == Some(dest.route.as_str()) {
            "repaired".to_string()
        } else {
            "moved".to_string()
        }
    } else {
        "unchanged".to_string()
    };
    Ok(BookReparentOutcome {
        from,
        outcome,
        task: TaskView {
            from: Some(selected.path.clone()),
            to: Some(book_stem.clone()),
            block_id: block_id.to_string(),
            from_line: Some(from_line),
            to_line: Some(from_line),
        },
        book_stem,
    })
}

fn stage_parent_catalog(
    staged: &mut VaultSnapshot,
    postimages: &mut BTreeMap<PathBuf, String>,
    repaired_files: &mut BTreeMap<String, BTreeSet<String>>,
    parent_route: &str,
    today: chrono::NaiveDate,
    ref_path: &str,
    required: bool,
) -> Result<bool, Failure> {
    let overlay_index = NoteIndex::from_paths(staged.notes.keys().cloned());
    match plan_parent_catalog_for_child(
        &staged.notes,
        &overlay_index,
        today,
        parent_route,
    ) {
        Ok(None) => Ok(false),
        Ok(Some(host)) => {
            let Some(edit) = host.edit else {
                return Ok(false);
            };
            staged.notes.insert(host.host.clone(), edit.after.clone());
            postimages.insert(host.host.clone(), edit.after);
            repaired_files
                .entry(ref_path.to_string())
                .or_default()
                .insert(host.host.display().to_string().replace('\\', "/"));
            Ok(true)
        }
        Err(ParentCatalogFailure::Missing) if !required => Ok(false),
        Err(ParentCatalogFailure::Missing) => {
            Err(book_catalog_missing(parent_route))
        }
        Err(ParentCatalogFailure::Damaged { detail, .. }) => {
            Err(Failure::new(
                "not_a_parent",
                format!(
                    "cannot reparent a book project under {parent_route}.md: the Projects catalog is damaged ({detail})"
                ),
                Some("repair the parent's ## Projects catalog, then retry"),
            ))
        }
    }
}

fn book_catalog_missing(parent_route: &str) -> Failure {
    Failure::new(
        "not_a_parent",
        format!(
            "cannot reparent a book project under {parent_route}.md: the parent Projects catalog could not be planned"
        ),
        Some("choose an eligible root area or open project; inbox cannot host a book project"),
    )
}

fn verify_book_projection(
    contents: &str,
    ref_path: &str,
    block_id: &str,
    book_stem: &str,
) -> Result<(), Failure> {
    let parent = parent_scalar(contents);
    if parent.as_deref() != Some(book_stem) {
        return Err(Failure::new(
            "projection_verify_failed",
            format!(
                "{ref_path} parent does not stay on the book project {book_stem}"
            ),
            None::<String>,
        ));
    }
    let embed = managed_embed(contents).ok_or_else(|| {
        Failure::new(
            "projection_verify_failed",
            format!("{ref_path} has no managed reading-task embed"),
            None::<String>,
        )
    })?;
    if embed != format!("{book_stem}#^{block_id}") {
        return Err(Failure::new(
            "projection_verify_failed",
            format!("{ref_path} embed does not stay {book_stem}#^{block_id}"),
            None::<String>,
        ));
    }
    Ok(())
}
