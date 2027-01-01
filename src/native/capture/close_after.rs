//! One close-after step over the final staged notes, shared by capture,
//! relate and the explicit repair command. No writer runs inside the rule.

use super::{
    offer_verdicts::{OfferVerdictOutcome, OfferVerdictRequest},
    *,
};
use crate::native::{
    agents::{
        links::configured_folder,
        requests::{task_lane, Lane},
    },
    projects::{wikilink_path_target, wikilink_spans_in_line},
    task_complete::{
        self as engine,
        close_after::{self as rule, Plan},
    },
    task_relations::{
        replacements::{Link, Place, Replacements},
        resolve::resolve_relation_target_path,
    },
    task_status_hooks,
    vault_links::NoteIndex,
};
use chrono::NaiveDateTime;

/// Capture and relate have no use for the quiet, still-waiting rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Notice {
    pub(super) closed: Vec<rule::Closed>,
    pub(super) held: Vec<rule::Held>,
    pub(super) message: String,
}

pub(super) fn finish_batch(
    request: &CaptureRequest,
    planner: &mut CaptureBatchPlanner,
    ctx: &DependencyContext,
    lineage: &TaskLineage,
    items: &mut [PlannedCaptureItem],
    deferred: &[OfferVerdictRequest],
) -> Result<Option<Notice>, CaptureError> {
    // Even plain text can land in a note full of old Done rows. Don't
    // inspect that note or read settings unless a writer could close a task.
    if request.offer_verdicts.is_empty()
        && !items.iter().any(|item| {
            let result = &item.result;
            result.task_complete.is_some()
                || result.pomodoro_close.is_some()
                || result.pomodoro_past.is_some()
                || !result.relation_completes.is_empty()
                || !result.relation_cancels.is_empty()
                || !result.relation_merge_output.merges.is_empty()
        })
    {
        return Ok(None);
    }
    if ctx.relations().close_after_labels.is_empty() {
        return Ok(None);
    }
    let root = &request.bob_dir;
    let changes: Vec<_> = planner
        .note_changes()
        .map(|(path, before, after)| NoteChange {
            relative: path.strip_prefix(root).unwrap_or(path),
            before,
            after,
        })
        .collect();
    let mut events = Vec::new();
    super::agent_waits::newly_closed(
        root,
        lineage,
        &changes,
        ctx.settings(),
        |path, task, _| {
            events.push(Place::new(path, task.line_index));
        },
    );
    // A verdict on a task freed by this pass is itself a trigger. Model
    // its status in the rule's view only. The ordinary verdict writer
    // revalidates its key and eligibility after recovery, or refuses the
    // whole batch. A task without a block ID can't have followers.
    let mut projected = BTreeMap::new();
    for verdict in deferred {
        let Some((path, id)) = verdict.key.rsplit_once("#^") else {
            continue;
        };
        let path = Path::new(path);
        let Some(text) = planner.current_contents_from_snapshot(
            &root.join(path),
            ctx.dependents_snapshot().get(path).map(str::to_owned),
        )?
        else {
            continue;
        };
        let scan = note_tasks::scan(&text, ctx.settings());
        if let note_tasks::BlockIdLookup::Found(task) = scan.by_block_id(id) {
            let place = Place::new(path, task.line_index);
            let status = match verdict.outcome {
                OfferVerdictOutcome::Done => 'x',
                OfferVerdictOutcome::Cancelled => '-',
            };
            projected.insert(place.clone(), status);
            events.push(place);
        }
    }
    let plan = stage(root, planner, ctx, &events, ctx.now, &projected)?;
    if plan.message.is_empty() {
        return Ok(None);
    }
    if !plan.closed.is_empty() {
        let rows =
            recover(root, planner, ctx, &plan, Some(&request.selection))?;
        // Use the same offer collection and numbering as the close that
        // released the chain, including nested relation and Pomodoro closes.
        if let Some(unblocked) = items.iter_mut().rev().find_map(|item| {
            super::output::unblocked_vecs_mut(&mut item.result).pop()
        }) {
            unblocked.extend(rows);
        }
    }
    Ok(Some(Notice {
        closed: plan.closed,
        held: plan.held,
        message: plan.message,
    }))
}

/// Plan once. Even for a hypothetical finish only waiting lines enter the
/// write set. The input tasks themselves stay as they were on disk.
pub(super) fn stage(
    root: &Path,
    planner: &mut CaptureBatchPlanner,
    ctx: &DependencyContext,
    events: &[Place],
    minute: NaiveDateTime,
    projected: &BTreeMap<Place, char>,
) -> Result<Plan, CaptureError> {
    let relations = ctx.relations();
    if events.is_empty() || relations.close_after_labels.is_empty() {
        return Ok(Plan::default());
    }
    let staged =
        super::relation_sources::staged_markdown_overlay(root, planner);
    let snapshot = ctx.relation_sources_snapshot();
    // A missing identity or duplicate could make an apparent match unsafe.
    if !snapshot.snapshot_complete(&staged)
        || !ctx.dependents_snapshot().snapshot_complete(&staged)
    {
        return Ok(Plan::default());
    }
    let sources = snapshot.overlaid_matching(&staged, |_, text| {
        text.lines()
            .filter(|line| line.contains("**LINKS"))
            .any(|line| {
                Link::on_line(line).iter().any(|link| {
                    link.label
                        .as_deref()
                        .is_some_and(|key| relations.is_close_after_label(key))
                })
            })
    });
    if sources.is_empty() {
        return Ok(Plan::default());
    }
    let index = super::dependencies::staged_note_index(ctx, planner, root);
    let day = pomodoro::day_file_for(root);
    let day_path = capture_pomodoros::relative_day_file(&day, root);
    let day_text = planner.current_contents(&day)?.unwrap_or_default();
    let mut notes = BTreeMap::new();
    let mut pending = BTreeSet::new();
    for (path, text) in super::relation_sources::dependency_proof_notes(
        ctx.dependents_snapshot(),
        &staged,
        &sources,
        ctx.settings(),
    ) {
        notes.insert(path, text);
    }
    for (path, text) in sources {
        // The policy also consults the waiting task's Depends On line,
        // mail and agent links, and the note's home.
        for line in text.lines().filter(|line| {
            line.contains("[[")
                && (line.contains(&ctx.settings().global_filter)
                    || line.contains("**LINKS")
                    || crate::native::task_dependencies::parse::is_dependency_line(line)
                    || crate::native::gmail::sync::scan::link_only_bullet(line).is_some())
        }) {
            for span in wikilink_spans_in_line(line) {
                if let Some(target) =
                    wikilink_path_target(&line[span.start..span.end])
                    && let Some(target) = index.resolve(Some(&path), &target)
                {
                    pending.insert(target);
                }
            }
        }
        pending.insert(path.clone());
        notes.insert(path, text);
    }
    pending.extend(events.iter().map(|event| event.path.clone()));
    let replacements = Replacements::new(relations);
    let mut visited = BTreeSet::new();
    while let Some(path) = pending.pop_first() {
        if !visited.insert(path.clone()) {
            continue;
        }
        if !notes.contains_key(&path) {
            let text = if let Some(staged) = staged.get(&path) {
                staged.clone()
            } else if let Some(text) = snapshot
                .get(&path)
                .or_else(|| ctx.dependents_snapshot().get(&path))
            {
                Some(text.to_owned())
            } else {
                // A linked note can be missing or unreadable even when
                // it didn't match the shared snapshot's byte markers.
                let Ok(contents) = planner.current_contents(&root.join(&path))
                else {
                    return Ok(Plan::default());
                };
                contents
            };
            let Some(text) = text else {
                continue;
            };
            notes.insert(path.clone(), text);
        }
        add_targets(&path, &notes[&path], &index, &replacements, &mut pending);
    }
    for (event, &status) in projected {
        if let Some(text) = notes.get_mut(&event.path)
            && let Some(line) = engine::tree::line_text_at(text, event.line)
            && let Some(done) =
                capture_task_toggle::set_task_line_status(line, status)
        {
            *text = engine::tree::replace_line(text, event.line, &done)
                .expect("resolved task");
        }
    }
    let result = rule::plan(rule::Input {
        notes: &notes,
        index: &index,
        settings: ctx.settings(),
        relations,
        config: ctx.plan_config(),
        agents_folder: configured_folder(),
        day_path: Path::new(&day_path),
        day_text: &day_text,
        closed: events,
        minute,
    });
    if result.closed.is_empty() {
        return Ok(result);
    }

    // Keep the exact preimages the rule used. The hypothetical target
    // status exists only in notes; existing planner contents always win.
    super::snooze::guard_settings(planner, root, None)?;
    planner.guard_merge_read(&day, None);
    let mut changes = BTreeMap::<&Path, BTreeMap<usize, &rule::Closed>>::new();
    for edit in &result.closed {
        changes
            .entry(&edit.task.path)
            .or_default()
            .insert(edit.task.line - 1, edit);
    }
    for (path, text) in notes {
        let absolute = root.join(&path);
        if let Some(lines) = changes.get(path.as_path()) {
            let before = planner
                .current_contents_from_snapshot(&absolute, Some(text))?
                .expect("waiting note");
            let mut after = String::with_capacity(before.len());
            for (i, raw) in before.split_inclusive('\n').enumerate() {
                if let Some(edit) = lines.get(&i) {
                    let ending =
                        raw.strip_prefix(&edit.before).ok_or_else(|| {
                            CaptureError::io(
                                "waiting task changed while planning",
                            )
                            .with_typed(CaptureFailureKind::NoteChanged)
                        })?;
                    after.push_str(&edit.after);
                    after.push_str(ending);
                } else {
                    after.push_str(raw);
                }
            }
            planner.stage(&absolute, after)?;
        } else {
            planner.guard_merge_read(&absolute, Some(text));
        }
    }
    Ok(result)
}

/// Walk only replacement edges and parent notes beyond the source notes.
/// A backlink or a mention in a linked note cannot expand the search.
fn add_targets(
    path: &Path,
    text: &str,
    index: &NoteIndex,
    replacements: &Replacements,
    pending: &mut BTreeSet<PathBuf>,
) {
    for line in text.lines().filter(|line| line.contains("**LINKS")) {
        let links = Link::on_line(line);
        for link in replacements
            .links(Lane::Done, &links)
            .chain(replacements.links(Lane::Cancelled, &links))
        {
            if let Some(target) =
                resolve_relation_target_path(path, &link.note, index, |p| {
                    index.contains(p)
                })
            {
                pending.insert(target);
            }
        }
    }
    if let Some(parent) = parse_frontmatter(text)
        .as_ref()
        .and_then(|fm| frontmatter_value(fm, "parent"))
        .and_then(wikilink_path_target)
        && let Some(parent) = index.resolve(Some(path), &parent)
    {
        pending.insert(parent);
    }
}

pub(super) fn recover(
    root: &Path,
    planner: &mut CaptureBatchPlanner,
    ctx: &DependencyContext,
    plan: &Plan,
    selection: Option<&engine::SuccessorSelection>,
) -> Result<Vec<TaskCompleteUnblockedJson>, CaptureError> {
    let completed: Vec<_> = plan
        .closed
        .iter()
        .filter_map(|edit| {
            let id = edit.task.block_id.as_deref();
            let task_id =
                task_status_hooks::task_metadata(&edit.after, id).task_id?;
            Some(engine::CompletedTask {
                relative_path: edit.task.path.clone(),
                block_id: id.unwrap_or_default().to_owned(),
                task_id,
                text: edit.task.title.clone(),
                is_root: true,
            })
        })
        .collect();
    if completed.is_empty() {
        return Ok(Vec::new());
    }
    let day = pomodoro::day_file_for(root);
    let relative = capture_pomodoros::relative_day_file(&day, root);
    let staged = super::task_complete::staged_overlay_map(root, planner);
    let dependencies = ctx.dependents_snapshot();
    let index = super::dependencies::staged_note_index(ctx, planner, root);
    let input = engine::SuccessorInput {
        bob_dir: Some(root),
        completed,
        snapshot_complete: dependencies.snapshot_complete(&staged),
        snapshot: dependencies.overlaid(staged),
        note_texts: Vec::new(),
        pre_day: planner.peek_text(&day),
        post_day: None,
        closing: None,
        day_relative: PathBuf::from(&relative),
        today: ctx.today,
        tasks_settings: ctx.settings(),
        note_settings: ctx.settings(),
        link_unblocked: selection.is_some() && ctx.link_unblocked(),
        keep_moving: false,
        selection: selection
            .cloned()
            .unwrap_or(engine::SuccessorSelection::None),
        index: &index,
        relation: None,
    };
    let recovery = engine::plan_successors(input, &mut planner.id_reservations)
        .map_err(CaptureError::io)?;
    for (path, text) in recovery.changed_files {
        let original = dependencies.get(&path).map(str::to_owned);
        planner.stage_snapshot_postimage(&root.join(path), original, text)?;
    }
    if let Some(text) = recovery.new_day_text {
        planner.stage(&day, text)?;
    }
    Ok(recovery
        .unblocked
        .iter()
        .map(|row| {
            unblocked_row_json(
                row,
                root,
                &relative,
                &ctx.settings().global_filter,
            )
        })
        .collect())
}

pub(crate) struct PreparedCloseAfter {
    pub(crate) tasks: Vec<rule::Row>,
    pub(crate) plan: Plan,
    pub(crate) warnings: Vec<String>,
    pub(crate) write_plan: crate::native::task_status_hooks_write::WritePlan,
}

/// Repair after an external close. The input set is validated as a unit
/// before any waiting task is planned. A preview can also model a future
/// finish (the Agent Card).
pub(crate) fn prepare_close_after(
    root: &Path,
    locators: &[String],
    preview: bool,
) -> Result<PreparedCloseAfter, RelationGestureError> {
    use crate::native::{
        agents::waits::title_of,
        questions::close::{
            same_note_origins, unfiled_closes, ANSWER_REQUIRED,
        },
        task_instants::task_instants,
        task_locator::{self, TaskLocator, TaskLocatorError},
    };

    let now = bob_env::current_datetime();
    let ctx = DependencyContext::with_now(root, now.date(), now);
    let expected = collect_done::link_repair_markdown_files(root)
        .map_err(|error| CaptureError::io(error.to_string()))?;
    let mut planner = CaptureBatchPlanner::default();
    let mut events = Vec::new();
    let mut tasks = Vec::new();
    let mut minute = None;
    let mut projected = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let lookup_error =
        |err: TaskLocatorError| CaptureError::io_code(err.message, err.code);
    for raw in locators {
        let locator = TaskLocator::parse(raw).ok_or_else(|| {
            CaptureError::usage_code(
                format!("Use note:block-id or [[note#^block-id]] for `{raw}`"),
                "task_not_found",
            )
        })?;
        let path = task_locator::resolve_note(
            &ctx.catalog().index,
            &locator,
            ctx.settings(),
            |path| fs::read_to_string(root.join(path)).ok(),
        )
        .map_err(lookup_error)?;
        let text = planner.read_existing(&root.join(&path))?;
        let found = task_locator::find_task(
            &text,
            path.clone(),
            &locator,
            ctx.settings(),
        )
        .map_err(lookup_error)?;
        let place = Place::new(&path, found.task.line_index);
        if !seen.insert(place.clone()) {
            continue;
        }
        let lane = task_lane(&found.task);
        let when = match lane {
            Lane::Done | Lane::Cancelled => {
                engine::tree::line_text_at(&text, place.line)
                    .and_then(|line| task_instants(line).closed?.minute)
            }
            Lane::Ready | Lane::Next | Lane::Blocked | Lane::InProgress
                if preview =>
            {
                projected.insert(place.clone(), 'x');
                Some(now)
            }
            _ => {
                return Err(CaptureError::io_code(
                    format!("Task `{raw}` is not done. Use --dry-run to preview a finish."),
                    "task_not_done",
                ).into());
            }
        };
        minute = minute.max(when);
        tasks.push(rule::Row {
            path,
            line: found.line,
            block_id: found.task.block_id,
            title: title_of(&found.task.description, configured_folder()),
        });
        events.push(place);
    }
    let plan = stage(
        root,
        &mut planner,
        &ctx,
        &events,
        minute.unwrap_or(now),
        &projected,
    )?;
    recover(root, &mut planner, &ctx, &plan, None)?;
    let changes: Vec<_> = planner
        .note_changes()
        .map(|(path, before, after)| NoteChange {
            relative: path.strip_prefix(root).unwrap_or(path),
            before,
            after,
        })
        .collect();
    if let Some(report) = unfiled_closes(root, &changes, now, same_note_origins)
        .map_err(|err| CaptureError::io_code(err.message, err.code))?
    {
        return Err(
            CaptureError::io_code(report.message(), ANSWER_REQUIRED).into()
        );
    }
    let guards = std::mem::take(&mut planner.read_guards);
    let files = planner.into_staged_files()?;
    let write_plan = super::relation_gesture::write_plan_from_batch(
        root, &files, &guards, &expected,
    )?;
    Ok(PreparedCloseAfter {
        tasks,
        plan,
        warnings: ctx.close_policy_warning().into_iter().collect(),
        write_plan,
    })
}
