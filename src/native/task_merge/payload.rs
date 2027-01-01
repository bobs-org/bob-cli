use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use super::{
    super::{
        capture,
        collect_done::{
            split_line_ending, vault_relative_link_target, MovedBlockTargets,
        },
        idea_notes, markdown, note_tasks,
        note_tasks::sase_blocks::SaseBlock,
        note_tasks::NoteTaskSettings,
        project_dependencies, projects,
        req_instants::OwnerReqGate,
        task_answer,
        task_block_layout::{self, ReqTarget, TaskBlock},
        task_children::{self, TaskChildKind},
        task_complete,
        task_dependencies::inline_code_spans,
        task_locator::{self, LocatedTask},
        task_move::{
            transplant::{self, LineRange, RepairedFile},
            VaultSnapshot,
        },
        task_status_hooks::after_list_marker,
    },
    containers::{self, ResolvedDestination},
    note_place::{is_notebook, landing_lines},
    plain_rows::drop_checkboxes,
    reading::{reading_link, ReadingLink},
    types::{
        locator_text, MergeContext, MergeError, MergeRequest, PreparedMerge,
        PreparedPayload, PreparedSource, SourceDisposition,
    },
};

struct SourceWork {
    prepared: PreparedSource,
    located: LocatedTask,
    start_offset: usize,
    payload: SourcePayload,
    /// Set when the destination links this source instead of copying it.
    reading: Option<ReadingLink>,
}

/// What one source hands to the destination.
#[derive(Default)]
struct SourcePayload {
    /// Copied line ranges of the source note, the answer excluded when the
    /// target adopts it.
    ranges: Vec<LineRange>,
    /// The text of each range, with the source's indent unit.
    fragments: Vec<(String, String)>,
    /// The answer the target adopts, with the source's indent unit.
    answer: Option<(String, String)>,
    moved_notes: usize,
}

struct RawPayload {
    source_index: usize,
    source_path: PathBuf,
    contents: String,
}

/// Refuse a source row that no merge can retire: a recurring task.
pub(crate) fn source_identity_refusal(
    source_line: &str,
    _task: &note_tasks::NoteTask,
    block_id: &str,
) -> Option<MergeError> {
    if task_complete::is_recurring_task_line(source_line) {
        return Some(MergeError::new(
            "merge_source_recurring",
            format!("^{block_id} is recurring"),
        ));
    }
    None
}

/// Whether a merge would take `source` as it stands, for a refusal elsewhere
/// that offers one. The merge's own checks answer, except those that depend
/// on where the source would go.
pub(crate) fn source_can_merge(
    snapshot: &VaultSnapshot,
    source: &LocatedTask,
    settings: &NoteTaskSettings,
    note_index: &crate::native::vault_links::NoteIndex,
) -> bool {
    let Ok(contents) = note_contents(snapshot, &source.path) else {
        return false;
    };
    let lines = capture::line_spans(contents);
    let Some(line) = lines.get(source.task.line_index) else {
        return false;
    };
    let tasks = note_tasks::scan(contents, settings);
    source.task.status_type.is_open()
        && open_subtask_count(tasks.tasks(), &lines, &source.task) == 0
        && retirement_refusal(
            snapshot,
            source,
            contents,
            line.text,
            source.task.block_id.as_deref().unwrap_or_default(),
            (settings, note_index),
        )
        .is_none()
}

/// The refusal for a source that a merge could not cancel.
fn retirement_refusal(
    snapshot: &VaultSnapshot,
    located: &LocatedTask,
    contents: &str,
    line: &str,
    block_id: &str,
    (settings, note_index): (
        &NoteTaskSettings,
        &crate::native::vault_links::NoteIndex,
    ),
) -> Option<MergeError> {
    source_identity_refusal(line, &located.task, block_id).or_else(|| {
        project_open_work_refusal(
            snapshot,
            &located.path,
            contents,
            &located.task,
            settings,
            note_index,
        )
        .or_else(|| notebook_source_refusal(snapshot, located, block_id))
    })
}

/// A notebook holds no checkboxes, so a stray task there cannot stay behind
/// as a cancelled one.
fn notebook_source_refusal(
    snapshot: &VaultSnapshot,
    located: &LocatedTask,
    block_id: &str,
) -> Option<MergeError> {
    if !located.task.status_type.is_open()
        || !is_notebook(note_contents(snapshot, &located.path).ok()?)
    {
        return None;
    }
    let route = located.path.with_extension("");
    let route = route.display();
    Some(MergeError::new(
        "notebook_holds_no_tasks",
        format!(
            "{route} is a notebook and holds no tasks; move ^{block_id} out first with `bob task move -t NOTE {route}:{block_id}`"
        ),
    ))
}

/// An open project anchor cannot be merged while its project still owns open
/// resident work or direct open sub-projects. A canceled or otherwise closed
/// project can be merged after its lifecycle has settled.
pub(crate) fn project_open_work_refusal(
    snapshot: &VaultSnapshot,
    source_path: &Path,
    source_contents: &str,
    source: &note_tasks::NoteTask,
    settings: &NoteTaskSettings,
    note_index: &crate::native::vault_links::NoteIndex,
) -> Option<MergeError> {
    if source.block_id.as_deref() != Some("prj")
        || !source.status_type.is_open()
    {
        return None;
    }

    let residents = note_tasks::scan(source_contents, settings)
        .tasks()
        .iter()
        .filter(|task| {
            task.line_index != source.line_index && task.status_type.is_open()
        })
        .count();
    let owners = idea_notes::owners_among(
        snapshot
            .notes
            .iter()
            .map(|(path, text)| (path.as_path(), text.as_str())),
        Some(note_index),
    );
    let parked: usize = owners
        .iter()
        .filter(|(_, owner)| owner.as_path() == source_path)
        .filter_map(|(note, _)| snapshot.notes.get(note))
        .map(|text| note_tasks::scan(text, settings).open_tasks().count())
        .sum();
    let residents = residents + parked;
    let subprojects = snapshot
        .notes
        .iter()
        .filter(|(path, contents)| {
            let frontmatter = projects::parse_frontmatter(contents);
            path.as_path() != source_path
                && frontmatter
                    .as_ref()
                    .is_some_and(projects::frontmatter_is_project)
                && project_dependencies::resolve_project_parent(
                    path, contents, note_index,
                )
                .as_deref()
                    == Some(source_path)
                && note_tasks::scan(contents, settings).tasks().iter().any(
                    |task| {
                        task.block_id.as_deref() == Some("prj")
                            && task.status_type.is_open()
                    },
                )
        })
        .count();
    if residents == 0 && subprojects == 0 {
        return None;
    }

    let mut open_work = Vec::new();
    if residents > 0 {
        open_work.push(format!(
            "{residents} open resident {}",
            if residents == 1 { "task" } else { "tasks" }
        ));
    }
    if subprojects > 0 {
        open_work.push(format!(
            "{subprojects} open sub-project{}",
            if subprojects == 1 { "" } else { "s" }
        ));
    }
    Some(MergeError::new(
        "merge_project_open_work",
        format!(
            "“{}” still has {}; cancel the project first (it takes its work with it) or move its tasks out",
            source.description,
            open_work.join(" and ")
        ),
    ))
}

/// One level of indentation under `task`: its first child's own indent, else
/// what its note mostly uses.
pub(crate) fn source_indent_unit(
    lines: &[capture::LineSpan<'_>],
    task: &note_tasks::NoteTask,
) -> String {
    capture::first_child_indentation(
        lines,
        task.line_index,
        task.block_end,
        &task.indentation,
    )
    .and_then(|indent| {
        indent.strip_prefix(&task.indentation).map(str::to_string)
    })
    .filter(|indent| !indent.is_empty())
    .unwrap_or_else(|| {
        capture::dominant_indent_unit(lines)
            .unwrap_or("\t")
            .to_string()
    })
}

/// Count the open tasks nested inside `source`'s block. `tasks` and `lines`
/// come from one scan of the source note, so callers that check every row of
/// a note scan it once.
pub(crate) fn open_subtask_count(
    tasks: &[note_tasks::NoteTask],
    lines: &[capture::LineSpan<'_>],
    source: &note_tasks::NoteTask,
) -> usize {
    open_subtasks(tasks, lines, source).count()
}

/// The actual rows, so a staged close can account for children that
/// finish in the same step.
pub(crate) fn open_subtasks<'a>(
    tasks: &'a [note_tasks::NoteTask],
    lines: &'a [capture::LineSpan<'_>],
    source: &'a note_tasks::NoteTask,
) -> impl Iterator<Item = &'a note_tasks::NoteTask> {
    tasks
        .iter()
        .filter(move |task| task.line_index > source.line_index)
        .filter(|task| task.status_type.is_open())
        .filter(move |task| {
            lines
                .get(task.line_index)
                .is_some_and(|line| line.end <= source.block_end)
        })
}

/// The refusal for a source that still has open subtasks, if it has any.
pub(crate) fn open_subtasks_refusal(
    source: &note_tasks::NoteTask,
    open_nested: usize,
) -> Option<MergeError> {
    (open_nested > 0).then(|| {
        MergeError::new(
            "merge_source_open_subtasks",
            format!(
                "“{}” has {open_nested} open subtasks; move or close ^{} first",
                source.description,
                source.block_id.as_deref().unwrap_or("?")
            ),
        )
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SaseRecipe {
    machine: Option<String>,
    payload: String,
}

/// Read the usable recipe owned by one task. Empty hostless fences are
/// semantically absent. A machine-only fence is present. Malformed
/// ownership fails closed.
fn task_sase_recipe(
    contents: &str,
    task: &note_tasks::NoteTask,
    context: &MergeContext<'_>,
) -> Result<Option<SaseRecipe>, MergeError> {
    let scan = note_tasks::scan(contents, context.task_settings);
    match scan.sase_block(task.line_index) {
        SaseBlock::Absent => Ok(None),
        SaseBlock::Present { text, machine, .. } => Ok(Some(SaseRecipe {
            machine: machine.clone(),
            payload: text.clone(),
        })),
        SaseBlock::Invalid { diagnostics, .. } => {
            let detail = diagnostics
                .first()
                .map(|diagnostic| diagnostic.message)
                .unwrap_or("the block has invalid ownership");
            let block_id = task.block_id.as_deref().unwrap_or("?");
            Err(MergeError::new(
                "merge_sase_block_invalid",
                format!(
                    "^{block_id} has an invalid SASE block ({detail}); fix it before merging"
                ),
            ))
        }
    }
}

/// Resolve the one recipe that a task destination should retain after this
/// merge. The target's recipe wins when present; otherwise a source adopts
/// its recipe. Every other present recipe must match machine and payload.
fn task_merge_sase_recipe(
    snapshot: &VaultSnapshot,
    target: &LocatedTask,
    sources: &[SourceWork],
    context: &MergeContext<'_>,
) -> Result<(Option<SaseRecipe>, Option<SaseRecipe>), MergeError> {
    let target_recipe = task_sase_recipe(
        note_contents(snapshot, &target.path)?,
        &target.task,
        context,
    )?;
    let target_id = target.task.block_id.as_deref().unwrap_or("target");
    let mut selected = target_recipe
        .as_ref()
        .map(|recipe| (recipe.clone(), target_id.to_string()));

    for source in sources
        .iter()
        .filter(|source| source.prepared.disposition == SourceDisposition::Open)
    {
        let Some(recipe) = task_sase_recipe(
            note_contents(snapshot, &source.prepared.path)?,
            &source.located.task,
            context,
        )?
        else {
            continue;
        };
        if let Some((existing, existing_id)) = &selected {
            if existing != &recipe {
                return Err(MergeError::new(
                    "merge_sase_block_conflict",
                    format!(
                        "^{existing_id} and ^{} have different SASE recipes; make the machine and payload identical or clear one before merging",
                        source.prepared.block_id
                    ),
                ));
            }
        } else {
            selected = Some((recipe, source.prepared.block_id.clone()));
        }
    }

    Ok((target_recipe, selected.map(|(recipe, _)| recipe)))
}

/// The source whose answer the target task adopts, as an index into
/// `sources`: the first open source that holds one, when the target is a
/// question with no answer of its own. Refuses when that source holds two.
fn adopted_answer_source(
    snapshot: &VaultSnapshot,
    target: &LocatedTask,
    sources: &[SourceWork],
    context: &MergeContext<'_>,
) -> Result<Option<usize>, MergeError> {
    if !context.target_is_question {
        return Ok(None);
    }
    let block_of = |located: &LocatedTask| {
        Ok::<_, MergeError>(TaskBlock::read(
            note_contents(snapshot, &located.path)?,
            &located.task,
            &context.task_settings.global_filter,
            &context.task_settings.gmail_folder,
        ))
    };
    if block_of(target)?
        .children
        .iter()
        .any(|child| child.kind == TaskChildKind::Answer)
    {
        return Ok(None);
    }
    for (index, source) in sources.iter().enumerate() {
        if source.prepared.disposition == SourceDisposition::Closed {
            continue;
        }
        let block = block_of(&source.located)?;
        let answer = block.answer().map_err(|refusal| {
            MergeError::new(
                refusal.code,
                format!(
                    "^{} has two answers; remove one before merging it into a question",
                    source.prepared.block_id
                ),
            )
        })?;
        if answer.is_some() {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

/// Validate source identities and structural relationships for the complete
/// request, including sources that are already closed. This deliberately does
/// not resolve or create the destination container, so an unchanged retry can
/// remain harmless when the original container has since disappeared.
pub(crate) fn validate_merge_request(
    snapshot: &VaultSnapshot,
    request: &MergeRequest,
    context: &MergeContext<'_>,
) -> Result<(), MergeError> {
    if request.sources.is_empty() {
        return Err(MergeError::new(
            "merge_no_sources",
            "select at least one source task",
        ));
    }

    let mut sources = Vec::with_capacity(request.sources.len());
    let mut identities = BTreeSet::new();
    for locator in &request.sources {
        let located = task_locator::resolve_task(
            &snapshot.notes,
            &locator_text(locator),
            context.task_settings,
        )
        .map_err(|error| MergeError::new(error.code, error.message))?;
        let identity = (
            located.path.clone(),
            located.task.block_id.clone().unwrap_or_default(),
        );
        if !identities.insert(identity) {
            return Err(MergeError::new(
                "merge_duplicate_source",
                format!(
                    "source ^{} was selected more than once",
                    locator.block_id
                ),
            ));
        }
        let source_contents = note_contents(snapshot, &located.path)?;
        let lines = capture::line_spans(source_contents);
        let source_line = lines
            .get(located.task.line_index)
            .map(|line| line.text)
            .ok_or_else(|| {
                MergeError::new(
                    "task_not_found",
                    format!(
                        "no task `^{}` in `{}`",
                        locator.block_id,
                        located.path.display()
                    ),
                )
            })?;
        let reading = reading_link(snapshot, &located, &request.target);
        if reading.is_none()
            && let Some(refusal) = retirement_refusal(
                snapshot,
                &located,
                source_contents,
                source_line,
                &locator.block_id,
                (context.task_settings, context.note_index),
            )
        {
            return Err(refusal);
        }
        sources.push(SourceWork {
            prepared: PreparedSource {
                locator: locator.clone(),
                path: located.path.clone(),
                line: located.line,
                block_id: located.task.block_id.clone().unwrap_or_default(),
                title: String::new(),
                previous_status: located.task.status_symbol,
                disposition: source_disposition(&located, reading.as_ref()),
                moved_lines: 0,
                moved_notes: 0,
                kept_notes: 0,
                plain_checkboxes: 0,
                landing_line: None,
            },
            start_offset: line_start_offset(&lines, located.task.line_index),
            located,
            payload: SourcePayload::default(),
            reading,
        });
    }

    let target_task = target_task(snapshot, &request.target, context)?;
    // A8: merging into a recurring task refuses — the merged source
    // would become a req in the target's reqs zone and recur forever.
    // Drawer and section targets stay allowed.
    if matches!(request.target, super::types::MergeContainer::Task(_))
        && let Some(target) = target_task.as_ref()
    {
        let contents = note_contents(snapshot, &target.path)?;
        let lines = capture::line_spans(contents);
        if let Some(span) = lines.get(target.task.line_index)
            && task_complete::is_recurring_task_line(span.text)
        {
            let block_id = target.task.block_id.clone().unwrap_or_default();
            return Err(MergeError::new(
                "merge_target_recurring",
                format!(
                    "^{block_id} repeats — merge into its Notes drawer instead so the source does not recur"
                ),
            ));
        }
    }
    validate_target_and_source_ranges(
        snapshot,
        &sources,
        target_task.as_ref(),
    )?;
    if matches!(request.target, super::types::MergeContainer::Task(_))
        && sources.iter().any(|source| {
            source.prepared.disposition == SourceDisposition::Open
        })
        && let Some(target) = target_task.as_ref()
    {
        task_merge_sase_recipe(snapshot, target, &sources, context)?;
        adopted_answer_source(snapshot, target, &sources, context)?;
    }
    for source in &sources {
        source_payload(
            note_contents(snapshot, &source.located.path)?,
            source,
            false,
            context,
        )?;
    }
    Ok(())
}

/// Prepare destination payloads by copying each source's authored body.
/// Sources are not cut here: retirement later cancels them in place.
pub(crate) fn prepare_task_merge(
    snapshot: &VaultSnapshot,
    request: &MergeRequest,
    context: &MergeContext<'_>,
) -> Result<PreparedMerge, MergeError> {
    if request.sources.is_empty() {
        return Err(MergeError::new(
            "merge_no_sources",
            "select at least one source task",
        ));
    }

    let mut sources = Vec::with_capacity(request.sources.len());
    let mut identities = BTreeSet::new();
    for locator in &request.sources {
        let located = task_locator::resolve_task(
            &snapshot.notes,
            &locator_text(locator),
            context.task_settings,
        )
        .map_err(|error| MergeError::new(error.code, error.message))?;
        let identity = (located.path.clone(), locator.block_id.clone());
        if !identities.insert(identity) {
            return Err(MergeError::new(
                "merge_duplicate_source",
                format!(
                    "source ^{} was selected more than once",
                    locator.block_id
                ),
            ));
        }
        let source_contents = note_contents(snapshot, &located.path)?;
        let source_lines = capture::line_spans(source_contents);
        let source_line = source_lines
            .get(located.task.line_index)
            .map(|line| line.text)
            .ok_or_else(|| {
                MergeError::new(
                    "task_not_found",
                    format!(
                        "no task `^{}` in `{}`",
                        locator.block_id,
                        located.path.display()
                    ),
                )
            })?;
        let reading = reading_link(snapshot, &located, &request.target);
        if reading.is_none()
            && let Some(refusal) = retirement_refusal(
                snapshot,
                &located,
                source_contents,
                source_line,
                &locator.block_id,
                (context.task_settings, context.note_index),
            )
        {
            return Err(refusal);
        }
        let disposition = source_disposition(&located, reading.as_ref());
        let prepared = PreparedSource {
            locator: locator.clone(),
            path: located.path.clone(),
            line: located.line,
            block_id: locator.block_id.clone(),
            // The copied title drops the source's agent link; the
            // cancelled source line keeps it.
            title: note_tasks::clean_title(
                &located.task.description,
                &context.task_settings.global_filter,
                located.task.block_id.as_deref(),
            ),
            previous_status: located.task.status_symbol,
            disposition,
            moved_lines: 0,
            moved_notes: 0,
            kept_notes: 0,
            plain_checkboxes: 0,
            landing_line: None,
        };
        let start_offset =
            line_start_offset(&source_lines, located.task.line_index);
        sources.push(SourceWork {
            prepared,
            located,
            start_offset,
            payload: SourcePayload::default(),
            reading,
        });
    }

    if sources
        .iter()
        .all(|source| source.prepared.disposition == SourceDisposition::Closed)
    {
        return Ok(PreparedMerge {
            container: None,
            sources: sources
                .into_iter()
                .map(|source| source.prepared)
                .collect(),
            payloads: Vec::new(),
            postimages: BTreeMap::new(),
            renamed_block_ids: Vec::new(),
            repaired_files: Vec::new(),
            read_paths: snapshot.notes.keys().cloned().collect(),
            warnings: Vec::new(),
            insertion_dest: None,
            insertion_origins: Vec::new(),
        });
    }

    let initial_destination =
        containers::resolve_destination(snapshot, &request.target, context)?;
    let target_task = target_task(snapshot, &request.target, context)?;

    validate_target_and_source_ranges(
        snapshot,
        &sources,
        target_task.as_ref(),
    )?;

    // Resolve destination relationships before inspecting source children so a
    // target nested in a source gets its specific refusal rather than the
    // broader open-subtasks refusal.
    let mut destination = initial_destination;
    let task_destination = matches!(
        &destination.container.kind,
        super::types::PreparedContainerKind::Task
    );
    let adopted = match target_task.as_ref() {
        Some(target) if task_destination => {
            adopted_answer_source(snapshot, target, &sources, context)?
        }
        _ => None,
    };
    for (index, source) in sources.iter_mut().enumerate() {
        if source.prepared.disposition == SourceDisposition::Closed {
            continue;
        }
        let payload = source_payload(
            note_contents(snapshot, &source.located.path)?,
            source,
            adopted == Some(index),
            context,
        )?;
        if source.reading.is_some() {
            source.prepared.kept_notes = payload.moved_notes;
            continue;
        }
        source.prepared.moved_lines = payload
            .ranges
            .iter()
            .map(|range| range.end.saturating_sub(range.start))
            .sum::<usize>()
            + payload
                .answer
                .as_ref()
                .map_or(0, |(answer, _)| answer.lines().count());
        source.prepared.moved_notes = payload.moved_notes;
        source.payload = payload;
    }

    let note_index = context
        .note_index
        .with_additional(snapshot.notes.keys().cloned());
    if task_destination {
        let target = target_task.as_ref().ok_or_else(|| {
            MergeError::new("merge_container_failed", "task target is missing")
        })?;
        let (target_recipe, merged_recipe) =
            task_merge_sase_recipe(snapshot, target, &sources, context)?;
        if target_recipe.is_none()
            && let Some(recipe) = merged_recipe
        {
            destination.contents = task_block_layout::set_sase_block(
                &destination.contents,
                &target.task,
                recipe.machine.as_deref(),
                &recipe.payload,
                context.task_settings,
            )
            .map_err(|refusal| MergeError::new(refusal.code, refusal.message))?
            .updated;
        }
    }
    let raw_payloads = if task_destination {
        build_req_payloads(&sources, &destination)
    } else {
        build_payloads(&sources, &destination, context)
    };
    // Merge copies payloads and retires sources in place: every source
    // anchor is retained, so no inbound link (body or owned field) is
    // ever retargeted. The empty map keeps that contract explicit: only
    // the move planner's relocation paths use moved-target repair, and
    // pathless links to stayed anchors are qualified back to the source.
    let empty_targets = MovedBlockTargets::new();
    let empty_id_map = BTreeMap::new();
    let mut prepared_payloads = Vec::with_capacity(raw_payloads.len());
    let mut payload_link_count = 0;
    let mut payload_dependency_count = 0;
    let mut copy_text = |source: &SourceWork, text: &str| {
        let source_target =
            vault_relative_link_target(&source.prepared.path, "merge source")
                .map_err(|error| {
                MergeError::new("merge_invalid_path", error.to_string())
            })?;
        let stayed_source_ids = snapshot
            .notes
            .get(&source.prepared.path)
            .map(|contents| {
                transplant::live_block_ids(contents)
                    .into_iter()
                    .collect::<BTreeSet<_>>()
            })
            .unwrap_or_default();
        let sanitized = sanitize_copied_payload(text, context.task_settings);
        let repaired = transplant::repair_moved_fragment(
            &sanitized,
            &source.prepared.path,
            &source_target,
            &note_index,
            &empty_targets,
            &stayed_source_ids,
            &empty_id_map,
        );
        payload_link_count += repaired.link_count;
        payload_dependency_count += repaired.dependency_count;
        Ok::<_, MergeError>(repaired.contents)
    };
    let mut plain_checkboxes = Vec::with_capacity(raw_payloads.len());
    for raw in &raw_payloads {
        let source = &sources[raw.source_index];
        let mut contents = if source.reading.is_some() {
            raw.contents.clone()
        } else {
            copy_text(source, &raw.contents)?
        };
        if destination.place.is_some() {
            let (plain, count) =
                drop_checkboxes(&contents, context.task_settings, |line| {
                    is_copied_task_row(line, context.task_settings)
                });
            contents = plain;
            plain_checkboxes.push((raw.source_index, count));
        }
        prepared_payloads.push(PreparedPayload {
            source_index: raw.source_index,
            source_path: raw.source_path.clone(),
            contents,
        });
    }
    let adopted_answer = sources
        .iter()
        .find_map(|source| {
            let (answer, source_unit) = source.payload.answer.as_ref()?;
            let block =
                relative_answer(answer, source_unit, &destination.child_unit);
            Some(copy_text(source, &block).map(|block| (source, block)))
        })
        .transpose()?;

    // Where each source's new bullet starts in the destination's postimage.
    let mut landings = Vec::with_capacity(prepared_payloads.len());
    let (destination_postimage, insertion_origins) = if task_destination {
        let target = target_task.as_ref().ok_or_else(|| {
            MergeError::new("merge_container_failed", "task target is missing")
        })?;
        let target_line = capture::line_spans(&destination.contents)
            .get(target.task.line_index)
            .map(|line| line.text)
            .ok_or_else(|| {
                MergeError::new(
                    "merge_container_failed",
                    "task target line is missing",
                )
            })?;
        // S's description becomes a new depth-1 req head on T, gated at
        // the merge's one clock against T's birth minute. The reqs and
        // notes copied under it keep their bytes.
        if let Some(minute) = context.close_minute {
            let gate = OwnerReqGate::new(
                target_line,
                minute,
                context.target_born_in_gesture,
            );
            for payload in &mut prepared_payloads {
                payload.contents = gate.stamp(&payload.contents);
            }
        }
        let blocks: Vec<String> = prepared_payloads
            .iter()
            .map(|payload| payload.contents.clone())
            .collect();
        let write = task_block_layout::insert_reqs(
            &destination.contents,
            ReqTarget {
                line_index: target.task.line_index,
                preimage: target_line,
            },
            &blocks,
            context.task_settings,
        )
        .map_err(|refusal| MergeError::new(refusal.code, refusal.message))?;
        let mut origins = Vec::with_capacity(prepared_payloads.len());
        let mut offset = 0;
        for payload in &prepared_payloads {
            let Some(source) = sources.get(payload.source_index) else {
                continue;
            };
            if source.prepared.disposition == SourceDisposition::Closed {
                continue;
            }
            // insert_reqs splits each relative block on `\n`, retaining a
            // trailing blank block line, so use the same count for origins.
            let line_count = payload.contents.split('\n').count();
            origins.push(super::types::PayloadInsertion {
                source_path: source.prepared.path.clone(),
                source_block_id: source.prepared.block_id.clone(),
                start_line: write.first_line + offset,
                line_count,
            });
            offset += line_count;
        }
        let mut updated = write.updated;
        let req_heads = origins.len();
        if let Some((source, answer)) = &adopted_answer {
            let write = task_block_layout::insert_answer(
                &updated,
                target.task.line_index,
                answer,
                context.task_settings,
            )
            .map_err(|refusal| {
                MergeError::new(refusal.code, refusal.message)
            })?;
            for origin in &mut origins {
                if origin.start_line >= write.first_line {
                    origin.start_line += write.line_count;
                }
            }
            origins.push(super::types::PayloadInsertion {
                source_path: source.prepared.path.clone(),
                source_block_id: source.prepared.block_id.clone(),
                start_line: write.first_line,
                line_count: write.line_count,
            });
            updated = write.updated;
        }
        // The adopted answer, last in `origins`, is not a landing.
        landings.extend(
            origins[..req_heads]
                .iter()
                .map(|origin| Some(origin.start_line)),
        );
        (updated, origins)
    } else if let Some(place) = &destination.place {
        let blocks: Vec<String> = prepared_payloads
            .iter()
            .map(|payload| payload.contents.clone())
            .collect();
        let written = place.write(&blocks, context)?;
        landings = landing_lines(place.contents, &written, &blocks);
        // A section card carries no line origins.
        (written, Vec::new())
    } else {
        let fragments: Vec<String> = prepared_payloads
            .iter()
            .map(|payload| payload.contents.clone())
            .collect();
        let (postimage, landing_lines) = transplant::insert_fragments_at_byte(
            &destination.contents,
            destination.container.insertion_offset,
            &fragments,
            destination.container.empty_heading,
        )
        .ok_or_else(|| {
            MergeError::new(
                "merge_container_failed",
                "destination insertion offset is not a character boundary",
            )
        })?;
        // Capture exact insertion extents in destination-postimage coordinates
        // using the sanitized fragments. Each payload group's lines share its
        // source identity; coincident text stays distinct by range, never by
        // search.
        let mut origins = Vec::with_capacity(raw_payloads.len());
        for ((raw, landing), prepared) in raw_payloads
            .iter()
            .zip(landing_lines.iter())
            .zip(prepared_payloads.iter())
        {
            let Some(source) = sources.get(raw.source_index) else {
                continue;
            };
            if source.prepared.disposition == SourceDisposition::Closed {
                continue;
            }
            origins.push(super::types::PayloadInsertion {
                source_path: source.prepared.path.clone(),
                source_block_id: source.prepared.block_id.clone(),
                start_line: *landing,
                line_count: prepared.contents.lines().count().max(1),
            });
            landings.push(Some(*landing));
        }
        (postimage, origins)
    };
    // Capture exact insertion extents in destination-postimage coordinates
    // using the sanitized fragments. Each payload group's lines share its
    // source identity; coincident text stays distinct by range, never by
    // search.
    let mut repaired_files = Vec::new();
    if payload_link_count > 0 || payload_dependency_count > 0 {
        repaired_files.push(RepairedFile {
            path: destination.container.path.clone(),
            link_count: payload_link_count,
            dependency_token_count: payload_dependency_count,
        });
    }
    let mut postimages = BTreeMap::new();
    if let Some(place) = &destination.place
        && let Some((album, index)) =
            place.album_index(snapshot, &destination_postimage, context)?
    {
        postimages.insert(album, index);
    }
    if snapshot
        .notes
        .get(&destination.container.path)
        .map(String::as_str)
        != Some(destination_postimage.as_str())
    {
        postimages
            .insert(destination.container.path.clone(), destination_postimage);
    }
    let mut warnings = Vec::new();
    if let Some(warning) = destination.warning {
        warnings.push(warning);
    }
    let insertion_dest = Some(destination.container.path.clone());
    for (index, count) in plain_checkboxes {
        sources[index].prepared.plain_checkboxes = count;
    }
    for (payload, landing) in prepared_payloads.iter().zip(landings) {
        sources[payload.source_index].prepared.landing_line = landing;
    }
    let sources = sources.into_iter().map(|source| source.prepared).collect();

    Ok(PreparedMerge {
        container: Some(destination.container),
        sources,
        payloads: prepared_payloads,
        postimages,
        renamed_block_ids: Vec::new(),
        repaired_files,
        read_paths: snapshot.notes.keys().cloned().collect(),
        warnings,
        insertion_dest,
        insertion_origins,
    })
}

fn source_disposition(
    located: &LocatedTask,
    reading: Option<&ReadingLink>,
) -> SourceDisposition {
    if reading.is_some() {
        SourceDisposition::Linked
    } else {
        SourceDisposition::from(located)
    }
}

/// Read what `work` hands over. With `adopt_answer` its answer bullet is
/// set apart for the target; otherwise the answer is copied as an ordinary
/// note.
fn source_payload(
    contents: &str,
    work: &SourceWork,
    adopt_answer: bool,
    context: &MergeContext<'_>,
) -> Result<SourcePayload, MergeError> {
    let source = &work.located;
    let lines = capture::line_spans(contents);
    let tasks = note_tasks::scan(contents, context.task_settings);
    if work.reading.is_none()
        && let Some(refusal) = open_subtasks_refusal(
            &source.task,
            open_subtask_count(tasks.tasks(), &lines, &source.task),
        )
    {
        return Err(refusal);
    }

    let children = task_children::classify_direct_children_with(
        &lines,
        &tasks.markdown,
        &source.task,
        &context.task_settings.global_filter,
        &context.task_settings.gmail_folder,
        |index| tasks.task_at(index).map(|task| task.status_type.is_open()),
    );
    let end_line = lines
        .iter()
        .position(|line| line.end > source.task.block_end)
        .unwrap_or(lines.len());
    let source_unit = source_indent_unit(&lines, &source.task);
    // Direct list roots define the boundaries of managed child blocks, but
    // authored bytes also include continuations before the first root and
    // paragraphs, tables, or fences with no wrapper bullet. Copy the whole
    // task body, skipping direct managed roots, owned SASE fence ranges, and
    // an answer the target adopts.
    let body_start = source.task.line_index + 1;
    let mut ranges = Vec::new();
    let mut cursor = body_start;
    let mut answer_range = None;
    for (offset, child) in children.iter().enumerate() {
        let is_sase_block = matches!(child.kind, TaskChildKind::SaseBlock);
        let is_adopted = adopt_answer && child.kind == TaskChildKind::Answer;
        if !child.kind.is_managed() && !is_sase_block && !is_adopted {
            continue;
        }
        let end = if is_sase_block {
            tasks
                .markdown
                .fences
                .iter()
                .find(|fence| fence.open_line == child.line_index)
                .map_or(child.line_index + 1, |fence| fence.end_line)
        } else {
            children
                .get(offset + 1)
                .map(|next| next.line_index)
                .unwrap_or(end_line)
        };
        if cursor < child.line_index {
            ranges.push(LineRange {
                start: cursor,
                end: child.line_index,
            });
        }
        cursor = cursor.max(end);
        if is_adopted {
            answer_range = Some(LineRange {
                start: child.line_index,
                end,
            });
        }
    }
    if cursor < end_line {
        ranges.push(LineRange {
            start: cursor,
            end: end_line,
        });
    }

    let cut = |range: &LineRange| {
        transplant::cut_line_range(contents, range).ok_or_else(|| {
            MergeError::new(
                "merge_source_structure",
                format!(
                    "could not read child block of ^{}",
                    source.task.block_id.as_deref().unwrap_or("?")
                ),
            )
        })
    };
    let answer = answer_range
        .as_ref()
        .map(|range| {
            // Blank lines under the answer separate it from the next row.
            let text = cut(range)?;
            Ok::<_, MergeError>((
                text.trim_end().to_string(),
                source_unit.clone(),
            ))
        })
        .transpose()?;
    let answer_heads: BTreeSet<usize> = children
        .iter()
        .filter(|child| child.kind == TaskChildKind::Answer)
        .map(|child| child.line_index)
        .collect();
    let mut fragments = Vec::new();
    for range in &ranges {
        let mut fragment = cut(range)?;
        if answer_heads.range(range.start..range.end).next().is_some() {
            fragment = fragment
                .split_inclusive('\n')
                .enumerate()
                .map(|(offset, line)| {
                    if answer_heads.contains(&(range.start + offset)) {
                        task_answer::answer_as_note(line)
                    } else {
                        line.to_string()
                    }
                })
                .collect();
        }
        fragments.push((fragment, source_unit.clone()));
    }
    let authored_roots = children
        .iter()
        .filter(|child| {
            !child.kind.is_managed()
                && !matches!(child.kind, TaskChildKind::SaseBlock)
                && !(adopt_answer && child.kind == TaskChildKind::Answer)
        })
        .count();
    let moved_notes = if authored_roots > 0 {
        authored_roots
    } else if fragments
        .iter()
        .any(|(fragment, _)| !fragment.trim().is_empty())
    {
        1
    } else {
        0
    };
    Ok(SourcePayload {
        ranges,
        fragments,
        answer,
        moved_notes,
    })
}

/// The adopted answer as one relative block: no indent on its first line,
/// and `child_unit` for each level beneath it.
fn relative_answer(
    answer: &str,
    source_unit: &str,
    child_unit: &str,
) -> String {
    let indent = first_fragment_indent(answer).unwrap_or_default();
    transplant::rebase_fragment(
        answer,
        &indent,
        "",
        source_unit,
        child_unit,
        true,
    )
}

fn build_payloads(
    sources: &[SourceWork],
    destination: &ResolvedDestination<'_>,
    context: &MergeContext<'_>,
) -> Vec<RawPayload> {
    let ending = transplant::document_line_ending(&destination.contents);
    let mut payloads = Vec::new();
    for (source_index, source) in sources.iter().enumerate() {
        if source.prepared.disposition == SourceDisposition::Closed {
            continue;
        }
        let head = source
            .reading
            .as_ref()
            .map_or(source.prepared.title.as_str(), |reading| &reading.link);
        let bullet = destination.place.as_ref().map_or_else(
            || format!("- {head}"),
            |place| place.bullet_line(head, context),
        );
        let mut group = format!("{}{bullet}{ending}", destination.title_indent);
        for (fragment, source_unit) in &source.payload.fragments {
            let child_indent = first_fragment_indent(fragment)
                .unwrap_or_else(|| source_unit.clone());
            let rebased = if destination.place.is_some() {
                transplant::rebase_fragment_with_fences(
                    fragment,
                    &child_indent,
                    &destination.child_indent,
                    source_unit,
                    &destination.child_unit,
                )
            } else {
                transplant::rebase_fragment(
                    fragment,
                    &child_indent,
                    &destination.child_indent,
                    source_unit,
                    &destination.child_unit,
                    true,
                )
            };
            if !group.ends_with('\n') {
                group.push_str(ending);
            }
            group.push_str(&rebased);
        }
        payloads.push(RawPayload {
            source_index,
            source_path: source.prepared.path.clone(),
            contents: group,
        });
    }
    payloads
}

/// Build one relative req block per source for task destinations. The req
/// writer adds the destination task's child indentation to every nonblank
/// line, so these blocks start at column zero and their descendants use one
/// relative destination unit.
fn build_req_payloads(
    sources: &[SourceWork],
    destination: &ResolvedDestination<'_>,
) -> Vec<RawPayload> {
    let mut payloads = Vec::new();
    for (source_index, source) in sources.iter().enumerate() {
        if source.prepared.disposition == SourceDisposition::Closed {
            continue;
        }
        let mut group = format!("- [ ] {}", source.prepared.title);
        for (fragment, source_unit) in &source.payload.fragments {
            let source_indent = first_fragment_indent(fragment)
                .unwrap_or_else(|| source_unit.clone());
            let rebased = transplant::rebase_fragment(
                fragment,
                &source_indent,
                &destination.child_indent,
                source_unit,
                &destination.child_unit,
                true,
            );
            let normalized = rebased.replace("\r\n", "\n").replace('\r', "\n");
            let body = normalized.strip_suffix('\n').unwrap_or(&normalized);
            if !body.is_empty() {
                group.push('\n');
                group.push_str(body);
            }
        }
        payloads.push(RawPayload {
            source_index,
            source_path: source.prepared.path.clone(),
            contents: group,
        });
    }
    payloads
}

fn first_fragment_indent(fragment: &str) -> Option<String> {
    fragment
        .lines()
        .find(|line| !line.trim().is_empty())
        .map(capture::leading_whitespace)
        .map(str::to_string)
}

/// Strip identity from a copied payload, then leave fenced and inline-code
/// text untouched. Live `^id` anchors and `[id:: …]` fields stay on S.
/// Only live identity outside inline and fenced code is stripped; literal
/// `[id:: …]`, `^id`, wiki links, and Markdown links inside code survive.
/// A plain authored note containing `#task` is not a task row.
fn sanitize_copied_payload(
    fragment: &str,
    settings: &NoteTaskSettings,
) -> String {
    strip_copied_id_fields(&strip_copied_anchors(fragment), settings)
}

fn strip_copied_anchors(fragment: &str) -> String {
    let fenced = copied_fenced_lines(fragment);
    let occurrences = transplant::fragment_occurrences(fragment);
    let mut updated = fragment.to_string();
    for occurrence in occurrences.iter().rev() {
        let line_index = fragment[..occurrence.start].matches('\n').count();
        if fenced.contains(&line_index) {
            continue;
        }
        let line_start = fragment[..occurrence.start]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        let line_end = fragment[occurrence.end..]
            .find('\n')
            .map_or(fragment.len(), |rel| occurrence.end + rel);
        let line = &fragment[line_start..line_end];
        let relative = occurrence.start.saturating_sub(line_start);
        if inline_code_spans(split_line_ending(line).0)
            .iter()
            .any(|span| {
                relative < span.end && occurrence.end - line_start > span.start
            })
        {
            continue;
        }
        let caret = occurrence.start.saturating_sub(1);
        if updated.as_bytes().get(caret) != Some(&b'^') {
            continue;
        }
        let mut strip_start = caret;
        if strip_start > 0 {
            let previous = updated.as_bytes()[strip_start - 1];
            if previous == b' ' || previous == b'\t' {
                strip_start -= 1;
            }
        }
        updated.replace_range(strip_start..occurrence.end, "");
    }
    updated
}

fn strip_copied_id_fields(
    fragment: &str,
    settings: &NoteTaskSettings,
) -> String {
    let lines: Vec<&str> = fragment.split_inclusive('\n').collect();
    let fenced = copied_fenced_lines(fragment);
    let mut result = String::with_capacity(fragment.len());
    for (index, line) in lines.iter().enumerate() {
        let (content, ending) = split_line_ending(line);
        if fenced.contains(&index) || !is_copied_task_row(content, settings) {
            result.push_str(line);
            continue;
        }
        let cleaned = remove_live_id_fields(content);
        result.push_str(&cleaned);
        result.push_str(ending);
    }
    result
}

/// A merge-copy task row is a list item with a checkbox whose body carries
/// the live global filter (usually `#task`) outside inline code. Plain prose
/// that merely mentions `#task` is not a task row, and a `#task` that only
/// appears inside backticks does not make the line a task.
fn is_copied_task_row(content: &str, settings: &NoteTaskSettings) -> bool {
    let indent = content
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    let Some(marker_end) = after_list_marker(content, indent) else {
        return false;
    };
    let mut index = marker_end;
    while content
        .as_bytes()
        .get(index)
        .is_some_and(u8::is_ascii_whitespace)
    {
        index += 1;
    }
    if content.as_bytes().get(index) != Some(&b'[') {
        return false;
    }
    let Some(close_relative) = content[index + 1..].find(']') else {
        return false;
    };
    let close = index + 1 + close_relative;
    let status_text = &content[index + 1..close];
    let mut status_chars = status_text.chars();
    let Some(_status) = status_chars.next() else {
        return false;
    };
    if status_chars.next().is_some() {
        return false;
    }
    let after_checkbox = &content[close + 1..];
    if !after_checkbox.is_empty()
        && !after_checkbox.starts_with(char::is_whitespace)
    {
        return false;
    }
    let body = after_checkbox.trim_start();
    if settings.global_filter.is_empty() {
        return true;
    }
    let code_spans = inline_code_spans(content);
    let mut offset = 0;
    for token in body.split_whitespace() {
        let Some(relative) = body[offset..].find(token) else {
            break;
        };
        let token_start_in_body = offset + relative;
        let token_start = content.len() - body.len() + token_start_in_body;
        let token_end = token_start + token.len();
        offset = token_start_in_body + token.len();
        if token != settings.global_filter {
            continue;
        }
        if code_spans
            .iter()
            .any(|span| token_start < span.end && token_end > span.start)
        {
            continue;
        }
        return true;
    }
    false
}

struct CopiedFieldSpan {
    start: usize,
    end: usize,
}

/// Live `[id:: …]` / `(id:: …)` spans outside inline code.
fn copied_live_field_spans(
    text: &str,
    key: &str,
    code_spans: &[std::ops::Range<usize>],
) -> Vec<CopiedFieldSpan> {
    let mut fields = Vec::new();
    let mut offset = 0;
    while offset < text.len() {
        let square = text[offset..].find('[');
        let parenthesis = text[offset..].find('(');
        let Some(open_relative) = (match (square, parenthesis) {
            (Some(left), Some(right)) => Some(left.min(right)),
            (Some(left), None) => Some(left),
            (None, Some(right)) => Some(right),
            (None, None) => None,
        }) else {
            break;
        };
        let open = offset + open_relative;
        let opening = text.as_bytes()[open];
        let closing = if opening == b'[' { ']' } else { ')' };
        let Some(close_relative) = text[open + 1..].find(closing) else {
            offset = open + 1;
            continue;
        };
        let close = open + 1 + close_relative;
        let inner = &text[open + 1..close];
        if let Some((field_key, value)) = inner.split_once("::")
            && field_key.trim() == key
            && !code_spans
                .iter()
                .any(|span| open < span.end && close + 1 > span.start)
        {
            let value_start = open + 1 + field_key.len() + "::".len();
            let _ = value;
            fields.push(CopiedFieldSpan {
                start: open,
                end: close + 1,
                // value offsets retained for parity with the canonical
                // scanner; removal only needs the outer span.
                // value_start,
                // value_end: value_start + value.len(),
            });
            let _ = value_start;
        }
        offset = close + 1;
    }
    fields
}

fn remove_live_id_fields(line: &str) -> String {
    let code_spans = inline_code_spans(line);
    let spans = copied_live_field_spans(line, "id", &code_spans);
    let raw_spans = spans
        .iter()
        .map(|field| (field.start, field.end))
        .collect::<Vec<_>>();
    remove_copied_field_spans(line, 0, &raw_spans)
}

fn remove_copied_field_spans(
    line: &str,
    task_text_offset: usize,
    spans: &[(usize, usize)],
) -> String {
    let mut removal_ranges = spans
        .iter()
        .map(|(start, end)| {
            copied_field_removal_range(
                line,
                task_text_offset + start,
                task_text_offset + end,
            )
        })
        .collect::<Vec<_>>();
    removal_ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for range in removal_ranges {
        if let Some(last) = merged.last_mut()
            && range.0 <= last.1
        {
            last.1 = last.1.max(range.1);
        } else {
            merged.push(range);
        }
    }
    let mut output = String::with_capacity(line.len());
    let mut cursor = 0;
    for (start, end) in merged {
        output.push_str(&line[cursor..start]);
        cursor = end;
    }
    output.push_str(&line[cursor..]);
    output
}

fn copied_field_removal_range(
    line_text: &str,
    field_start: usize,
    field_end: usize,
) -> (usize, usize) {
    let bytes = line_text.as_bytes();
    let mut after = field_end;
    while after < bytes.len() && is_copied_field_space(bytes[after]) {
        after += 1;
    }
    if after > field_end {
        return (field_start, after);
    }
    let mut before = field_start;
    while before > 0 && is_copied_field_space(bytes[before - 1]) {
        before -= 1;
    }
    (before, field_end)
}

fn is_copied_field_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t')
}

fn copied_fenced_lines(fragment: &str) -> BTreeSet<usize> {
    let lines: Vec<&str> = fragment.split_inclusive('\n').collect();
    let logical: Vec<&str> =
        lines.iter().map(|line| split_line_ending(line).0).collect();
    let mut fenced = markdown::fenced_lines(&logical, 0..logical.len());
    let mut marker: Option<(char, usize)> = None;
    for (index, line) in logical.iter().enumerate() {
        let trimmed = line.trim_start_matches([' ', '\t']);
        if let Some(open) = marker {
            fenced.insert(index);
            if copied_fence_closes(trimmed, open) {
                marker = None;
            }
        } else if let Some(open) = copied_fence_marker(trimmed) {
            fenced.insert(index);
            marker = Some(open);
        }
    }
    fenced
}

fn copied_fence_marker(line: &str) -> Option<(char, usize)> {
    let marker = line.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let count = line
        .chars()
        .take_while(|character| *character == marker)
        .count();
    (count >= 3).then_some((marker, count))
}

fn copied_fence_closes(line: &str, open: (char, usize)) -> bool {
    let (marker, length) = open;
    let count = line
        .chars()
        .take_while(|character| *character == marker)
        .count();
    count >= length.max(3) && line[count..].trim().is_empty()
}

fn validate_target_and_source_ranges(
    snapshot: &VaultSnapshot,
    sources: &[SourceWork],
    target_task: Option<&LocatedTask>,
) -> Result<(), MergeError> {
    if let Some(target_task) = target_task {
        if sources.iter().any(|source| {
            source.prepared.path == target_task.path
                && source.prepared.block_id
                    == target_task.task.block_id.as_deref().unwrap_or_default()
        }) {
            return Err(MergeError::new(
                "merge_target_is_source",
                "the destination task is also a source",
            ));
        }
        if sources.iter().any(|source| {
            if source.prepared.path != target_task.path {
                return false;
            }
            let Some(contents) = snapshot.notes.get(&target_task.path) else {
                return false;
            };
            let lines = capture::line_spans(contents);
            let target_start =
                line_start_offset(&lines, target_task.task.line_index);
            target_start > source.start_offset
                && target_start < source.located.task.block_end
        }) {
            return Err(MergeError::new(
                "merge_target_inside_source",
                "the destination task is nested under a source task",
            ));
        }
    }

    for (index, left) in sources.iter().enumerate() {
        for right in &sources[index + 1..] {
            if left.prepared.path != right.prepared.path {
                continue;
            }
            let left_range = left.start_offset..left.located.task.block_end;
            let right_range = right.start_offset..right.located.task.block_end;
            if left_range.start < right_range.end
                && right_range.start < left_range.end
            {
                return Err(MergeError::new(
                    "merge_source_overlap",
                    format!(
                        "source task blocks ^{} and ^{} overlap",
                        left.prepared.block_id, right.prepared.block_id
                    ),
                ));
            }
        }
    }
    Ok(())
}

fn target_task(
    snapshot: &VaultSnapshot,
    container: &super::types::MergeContainer,
    context: &MergeContext<'_>,
) -> Result<Option<LocatedTask>, MergeError> {
    match container {
        super::types::MergeContainer::Task(locator)
        | super::types::MergeContainer::Drawer(locator, _) => {
            containers::resolve_task(snapshot, locator, context).map(Some)
        }
        super::types::MergeContainer::Section { .. }
        | super::types::MergeContainer::Note { .. }
        | super::types::MergeContainer::NoteBullet(_) => Ok(None),
    }
}

fn note_contents<'a>(
    snapshot: &'a VaultSnapshot,
    path: &Path,
) -> Result<&'a str, MergeError> {
    snapshot.notes.get(path).map(String::as_str).ok_or_else(|| {
        MergeError::new(
            "task_not_found",
            format!("no note matches `{}`", path.display()),
        )
    })
}

fn line_start_offset(lines: &[capture::LineSpan<'_>], index: usize) -> usize {
    if index == 0 {
        0
    } else {
        lines.get(index - 1).map(|line| line.end).unwrap_or(0)
    }
}
