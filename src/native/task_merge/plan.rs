//! Complete pure task-merge planning over one vault snapshot.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use super::super::{
    capture::{
        notebook_place::find_notebook_parent,
        sections::{line_spans, markdown_headings},
    },
    capture_task_toggle::set_task_line_status,
    freshness::stamp_fresh,
    note_tasks,
    pomodoro::pomodoros_section_range,
    task_cancel::{self, TaskIdentity},
    task_complete::successors::{
        self as successors, DayView, SuccessorPlacement, SuccessorTarget,
    },
    task_locator::{self, LocatedTask, TaskLocator},
    task_move::VaultSnapshot,
    task_status_hooks::{logical_lines, scan_pomodoros},
};
use super::{
    containers,
    note_place::{note_place, NotePlace},
    payload::{prepare_task_merge, validate_merge_request},
    reading::reading_link,
    retirement::{
        self, classify_source, normalize_merge_label, RetirementReports,
        SourceOutcome,
    },
    types::{
        format_merge_origin, DailyNoteReadState, MergeConsequence,
        MergeContainer, MergeContext, MergeError, MergeGesture,
        MergeLineOrigin, MergeNoteKind, MergeOffer, MergeOutcome, MergePlan,
        MergeRecord, MergeRequest, MergeTargetDescriptor, MergeTaskDescriptor,
        PreparedMerge,
    },
};

#[derive(Debug, Clone)]
struct SourceState {
    located: LocatedTask,
    outcome: SourceOutcome,
    /// Set for a source that this merge links, or that is linked already.
    reading_title: Option<String>,
}

/// Compose payload, dependency retirement, cancellation recovery, and a
/// single ledger offer into one all-or-nothing postimage set.
pub(crate) fn plan_task_merge(
    snapshot: &VaultSnapshot,
    request: &MergeRequest,
    context: &MergeContext<'_>,
) -> Result<MergePlan, MergeError> {
    plan_task_merge_with_selected_freshness(snapshot, request, context, true)
}

/// Plan a merge while controlling whether a picked target gets a freshness
/// stamp. Capture passes false for tasks born in the same draft: confirming a
/// task at birth does not create a freshness review record.
pub(crate) fn plan_task_merge_with_selected_freshness(
    snapshot: &VaultSnapshot,
    request: &MergeRequest,
    context: &MergeContext<'_>,
    stamp_selected_target_fresh: bool,
) -> Result<MergePlan, MergeError> {
    if request.sources.is_empty() {
        return Err(MergeError::new(
            "merge_no_sources",
            "select at least one source task",
        ));
    }
    let label = normalize_merge_label(&request.label)?;
    // A destination that can take no merge says so before any source does.
    let place = note_place(snapshot, &request.target, context)?;
    validate_merge_request(snapshot, request, context)?;
    let target_identity = target_identity(snapshot, &request.target, context)?;

    let mut sources = Vec::with_capacity(request.sources.len());
    let mut linked_references = BTreeSet::new();
    for locator in &request.sources {
        let located = containers::resolve_task(snapshot, locator, context)?;
        let (mut outcome, _) = classify_source(
            snapshot,
            locator,
            &request.target,
            &label,
            context,
        )?;
        if request.gesture == MergeGesture::Explicit
            && outcome == SourceOutcome::AlreadyClosed
        {
            return Err(retirement::closed_source_refusal(
                snapshot,
                &located.path,
                &locator.block_id,
                context.task_settings,
                context.note_index,
            ));
        }
        if target_identity.as_ref()
            == Some(&(
                located.path.clone(),
                located.task.block_id.clone().unwrap_or_default(),
            ))
        {
            return Err(MergeError::new(
                "merge_target_is_source",
                format!("^{} cannot be merged into itself", locator.block_id),
            ));
        }
        let mut reading_title = None;
        if matches!(outcome, SourceOutcome::Link | SourceOutcome::AlreadyLinked)
            && let Some(reading) =
                reading_link(snapshot, &located, &request.target)
        {
            // Two readings of one reference share one link.
            if !linked_references.insert(reading.reference) {
                outcome = SourceOutcome::AlreadyLinked;
            }
            reading_title = Some(reading.title);
        }
        sources.push(SourceState {
            located,
            outcome,
            reading_title,
        });
    }

    // The public planner never writes for an unchanged or label-only closed
    // source.
    let new_locators = request
        .sources
        .iter()
        .zip(&sources)
        .filter(|(_, source)| {
            matches!(source.outcome, SourceOutcome::New | SourceOutcome::Link)
        })
        .map(|(locator, _)| locator.clone())
        .collect::<Vec<_>>();
    let new_request = MergeRequest {
        sources: new_locators,
        ..request.clone()
    };
    let prepared = if new_request.sources.is_empty() {
        None
    } else {
        Some(prepare_task_merge(snapshot, &new_request, context)?)
    };
    let target = target_descriptor(
        snapshot,
        &request.target,
        place.as_ref(),
        prepared.as_ref(),
        context,
    )?;

    let active_sources = sources
        .iter()
        .filter(|source| source.outcome == SourceOutcome::New)
        .map(|source| source_identity(&source.located))
        .collect::<BTreeSet<_>>();
    // Slot identities are collected from the staged daily note before any
    // source cancellation prunes its live Task Links.
    let pre_prune_day = if active_sources.is_empty() {
        None
    } else {
        daily_preimage(snapshot, prepared.as_ref(), context)?
    };
    let note_index = context
        .note_index
        .with_additional(snapshot.notes.keys().cloned());
    let prune = task_cancel::prune::prune_daily(
        &context.daily_path,
        pre_prune_day.as_deref(),
        &active_sources,
        &note_index,
    );

    let (mut staged, retirement_reports) = if let Some(prepared) = &prepared {
        retirement::apply_retirement(
            snapshot,
            prepared,
            &new_request,
            target_identity.clone(),
            context,
        )?
    } else {
        (snapshot.notes.clone(), Vec::new())
    };

    // A label gesture on a closed source only adds the relation. It never
    // enters payload, cancellation, recovery, or ledger planning.
    if request.gesture == MergeGesture::Label {
        if let Some(target_identity) = target_identity.as_ref() {
            for source in &sources {
                if source.outcome == SourceOutcome::AlreadyClosed {
                    if !target_is_open(&staged, target_identity, context)? {
                        return Err(MergeError::new(
                            "merge_target_closed",
                            format!("^{} is closed", target_identity.1),
                        ));
                    }
                    retirement::stage_task_provenance(
                        &mut staged,
                        &source_relation_identity(&source.located),
                        target_identity,
                        &label,
                        context,
                    )?;
                }
            }
        } else if sources
            .iter()
            .any(|source| source.outcome == SourceOutcome::AlreadyClosed)
        {
            return Err(MergeError::new(
                "merge_section_closed_label",
                "a closed source can only receive a task merge relation",
            ));
        }
    }

    let mut records = build_records(
        &sources,
        prepared.as_ref(),
        &retirement_reports,
        &target,
        &label,
        context,
        &staged,
    );
    let mut warnings = prepared
        .as_ref()
        .map(|prepared| prepared.warnings.clone())
        .unwrap_or_default();
    warnings.extend(
        retirement_reports
            .iter()
            .flat_map(|report| report.warnings.iter().cloned()),
    );

    if let Some(target_identity) = target_identity.as_ref()
        && !prune.removed_slots.is_empty()
        && let Some(day_text) =
            staged.get(&context.daily_path).or(prune.content.as_ref())
        && !successors::live_link_keys(
            day_text,
            &context.daily_path,
            &note_index,
        )
        .contains(target_identity)
        && target_can_hold_link(&staged, target_identity, context)?
    {
        let slot = prune
            .removed_slots
            .iter()
            .filter(|slot| active_sources.contains(&slot.task))
            .min_by_key(|slot| {
                (
                    slot.entry_index,
                    slot.original_line,
                    slot.task.path.clone(),
                    slot.task.block_id.clone(),
                )
            });
        if let Some(slot) = slot {
            let Some((slot_entry_index, _)) =
                rebase_pruned_slot(day_text, slot)
            else {
                return Err(MergeError::new(
                    "merge_offer_slot_missing",
                    "the removed ledger link slot could not be found after staging",
                ));
            };
            let day_view =
                DayView::parse(day_text, &context.daily_path, &note_index);
            if let Some(entry) = day_view
                .entries
                .get(slot_entry_index)
                .filter(|entry| entry.open)
            {
                let located_target =
                    resolve_identity(&staged, target_identity, context)?;
                let key = task_key(&located_target, context);
                let selected = request.selection.selects(&key);
                let source = sources
                    .iter()
                    .find(|source| {
                        source_identity(&source.located) == slot.task
                    })
                    .expect("pruned slot belongs to an active source");
                let offer = MergeOffer {
                    key,
                    n: 1,
                    group: "hand_off".to_string(),
                    selected,
                    entry_name: entry.name.clone(),
                    entry_role: "slot".to_string(),
                    merged_from: Some(task_key(&source.located, context)),
                };
                if selected {
                    apply_picked_target(
                        &mut staged,
                        target_identity,
                        context,
                        stamp_selected_target_fresh,
                    )?;
                    let day_text = staged
                        .get(&context.daily_path)
                        .or(prune.content.as_ref())
                        .map(String::as_str)
                        .unwrap_or_default();
                    let Some((entry_index, line_index)) =
                        rebase_pruned_slot(day_text, slot)
                    else {
                        return Err(MergeError::new(
                            "merge_offer_slot_missing",
                            "the removed ledger link slot could not be found after target edits",
                        ));
                    };
                    let link = successors::successor_link_text(
                        &target_identity.0,
                        &target_identity.1,
                        &context.daily_path,
                        &note_index,
                    );
                    let (updated, _) = successors::insert_successor_links(
                        day_text,
                        &context.daily_path,
                        &note_index,
                        vec![SuccessorPlacement {
                            target: SuccessorTarget::ExactSlot {
                                entry_index,
                                line_index,
                                indent: slot.indentation.clone(),
                            },
                            block_link: link,
                        }],
                    );
                    staged.insert(context.daily_path.clone(), updated);
                }
                let source_identity = source_identity(&source.located);
                if let Some(record) = records.iter_mut().find(|record| {
                    record.source.path == source_identity.path
                        && record.source.block_id == source_identity.block_id
                }) {
                    record.offers.push(offer);
                }
            }
        }
    }

    enrich_target_lines(&mut records, &staged, context);
    locate_bullets(&mut records, prepared.as_ref(), &staged, context);
    let merge_line_origins =
        forward_insertion_origins(prepared.as_ref(), &staged);
    // Merge never retargets inbound links: source anchors are retained in
    // place, so ordinary links in bodies and owned fields keep resolving
    // to the source. Only the move planner relocates anchors. Digest carry
    // still runs so a drafted canonical note touched by retirement or
    // payload insertion keeps its draft state in both preview and apply.
    let postimages = staged
        .into_iter()
        .filter(|(path, contents)| snapshot.notes.get(path) != Some(contents))
        .map(|(path, contents)| {
            let carried = match snapshot.notes.get(&path) {
                Some(before) => carry_draft_digests(&path, before, &contents)?,
                None => contents,
            };
            Ok((path, carried))
        })
        .collect::<Result<BTreeMap<_, _>, MergeError>>()?
        .into_iter()
        .filter(|(path, contents)| snapshot.notes.get(path) != Some(contents))
        .collect::<BTreeMap<_, _>>();
    let mut read_paths = prepared
        .as_ref()
        .map(|prepared| prepared.read_paths.clone())
        .unwrap_or_else(|| snapshot.notes.keys().cloned().collect());
    read_paths.insert(context.daily_path.clone());
    let renamed_block_ids = prepared
        .as_ref()
        .map(|prepared| prepared.renamed_block_ids.clone())
        .unwrap_or_default();
    let repaired_files = prepared
        .as_ref()
        .map(|prepared| prepared.repaired_files.clone())
        .unwrap_or_default();
    let write_order = ordered_paths(
        &postimages,
        &sources,
        &target.path,
        &retirement_reports,
        &repaired_files,
        &context.daily_path,
    );
    warnings.sort();
    warnings.dedup();
    Ok(MergePlan {
        postimages,
        write_order,
        records,
        renamed_block_ids,
        repaired_files,
        warnings,
        read_paths,
        merge_line_origins,
    })
}

/// Keep the draft state of a canonical note that this merge rewrites.
pub(super) fn carry_draft_digests(
    path: &Path,
    before: &str,
    after: &str,
) -> Result<String, MergeError> {
    let subject = crate::native::intentions::fields::canonical_subject(
        &path.to_string_lossy(),
    );
    crate::native::periods::note::carry_rewrite_digests(before, after, subject)
        .map_err(|error| {
            MergeError::new(
                "merge_digest_carry",
                format!(
                    "could not carry draft digests in {}: {error}",
                    path.display()
                ),
            )
        })
}

/// Rebase a pruned slot onto the final staged daily note using its ledger
/// header identity and the count of retained linked bullets before it.
fn rebase_pruned_slot(
    day_text: &str,
    slot: &task_cancel::prune::PrunedLinkSlot,
) -> Option<(usize, usize)> {
    let lines = logical_lines(day_text);
    let section = pomodoros_section_range(&lines)?;
    let model = scan_pomodoros(&lines, section);
    let entry_index = model
        .entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.context == slot.entry_context)
        .nth(slot.entry_ordinal)
        .map(|(index, _)| index)?;
    let entry = model.entries.get(entry_index)?;
    if !entry.open {
        return None;
    }
    let line_index =
        (entry.line_index + 1 + slot.retained_lines_before).min(entry.end_line);
    Some((entry_index, line_index))
}

fn target_descriptor(
    snapshot: &VaultSnapshot,
    target: &MergeContainer,
    place: Option<&NotePlace<'_>>,
    prepared: Option<&PreparedMerge>,
    context: &MergeContext<'_>,
) -> Result<MergeTargetDescriptor, MergeError> {
    if let Some(place) = place {
        return Ok(MergeTargetDescriptor {
            path: place.path.clone(),
            block_id: place.parent_id().map(str::to_string),
            title: Some(place.title.clone()),
            drawer: None,
            section: place.section().map(str::to_string),
            kind: place.target_kind().to_string(),
            note_kind: Some(place.kind()),
            line: None,
            created: prepared.is_some() && place.body.is_none(),
            status_symbol: None,
            status_name: None,
        });
    }
    match target {
        MergeContainer::Task(locator) | MergeContainer::Drawer(locator, _) => {
            let located = containers::resolve_task(snapshot, locator, context)?;
            let (kind, drawer, created) = match target {
                MergeContainer::Task(_) => ("task", None, false),
                MergeContainer::Drawer(_, selector) => {
                    let (title, created) = prepared
                        .and_then(|prepared| prepared.container.as_ref())
                        .and_then(|container| match &container.kind {
                            super::types::PreparedContainerKind::Drawer {
                                title,
                                created,
                            } => Some((title.clone(), *created)),
                            _ => None,
                        })
                        .unwrap_or_else(|| {
                            let title = containers::existing_drawer_title(
                                snapshot, &located, selector, context,
                            );
                            (title.unwrap_or(selector.text.clone()), false)
                        });
                    ("drawer", Some(title), created)
                }
                MergeContainer::Section { .. }
                | MergeContainer::Note { .. }
                | MergeContainer::NoteBullet(_) => unreachable!(),
            };
            Ok(MergeTargetDescriptor {
                path: located.path,
                block_id: located.task.block_id,
                title: Some(note_tasks::clean_title(
                    &located.task.description,
                    &context.task_settings.global_filter,
                    None,
                )),
                drawer,
                section: None,
                kind: kind.to_string(),
                note_kind: None,
                line: None,
                created,
                status_symbol: Some(located.task.status_symbol),
                status_name: Some(located.task.status_name.clone()),
            })
        }
        MergeContainer::Note { note }
        | MergeContainer::NoteBullet(TaskLocator { note, .. }) => {
            Err(MergeError::new(
                "merge_container_failed",
                format!("`{note}` names no section"),
            ))
        }
        MergeContainer::Section { note, selector } => {
            let (path, _, section) =
                containers::area_section(snapshot, note, selector, context)?;
            Ok(MergeTargetDescriptor {
                path,
                block_id: None,
                title: None,
                drawer: None,
                section: Some(section.title),
                kind: "section".to_string(),
                note_kind: None,
                line: None,
                created: prepared.is_some() && section.existing.is_none(),
                status_symbol: None,
                status_name: None,
            })
        }
    }
}

fn target_identity(
    snapshot: &VaultSnapshot,
    target: &MergeContainer,
    context: &MergeContext<'_>,
) -> Result<Option<(PathBuf, String)>, MergeError> {
    let locator = match target {
        MergeContainer::Task(locator) | MergeContainer::Drawer(locator, _) => {
            locator
        }
        MergeContainer::Section { .. }
        | MergeContainer::Note { .. }
        | MergeContainer::NoteBullet(_) => {
            return Ok(None);
        }
    };
    let located = containers::resolve_task(snapshot, locator, context)?;
    Ok(Some((
        located.path,
        located.task.block_id.unwrap_or_default(),
    )))
}

fn source_identity(located: &LocatedTask) -> TaskIdentity {
    TaskIdentity {
        path: located.path.clone(),
        block_id: located.task.block_id.clone().unwrap_or_default(),
    }
}

fn source_relation_identity(located: &LocatedTask) -> (PathBuf, String) {
    (
        located.path.clone(),
        located.task.block_id.clone().unwrap_or_default(),
    )
}

fn resolve_identity(
    notes: &BTreeMap<PathBuf, String>,
    identity: &(PathBuf, String),
    context: &MergeContext<'_>,
) -> Result<LocatedTask, MergeError> {
    task_locator::resolve_task(
        notes,
        &format!("{}:{}", identity.0.display(), identity.1),
        context.task_settings,
    )
    .map_err(|error| MergeError::new(error.code, error.message))
}

fn target_is_open(
    notes: &BTreeMap<PathBuf, String>,
    identity: &(PathBuf, String),
    context: &MergeContext<'_>,
) -> Result<bool, MergeError> {
    Ok(resolve_identity(notes, identity, context)?
        .task
        .status_type
        .is_open())
}

fn target_can_hold_link(
    notes: &BTreeMap<PathBuf, String>,
    identity: &(PathBuf, String),
    context: &MergeContext<'_>,
) -> Result<bool, MergeError> {
    let task = resolve_identity(notes, identity, context)?;
    Ok(task.task.status_type.is_open() && task.task.status_symbol != '?')
}

fn task_key(located: &LocatedTask, context: &MergeContext<'_>) -> String {
    note_tasks::stable_task_key(
        &located.path,
        located.task.block_id.as_deref(),
        &located.task.description,
        context.task_settings.global_filter.as_str(),
        1,
    )
}

fn daily_preimage(
    snapshot: &VaultSnapshot,
    prepared: Option<&PreparedMerge>,
    context: &MergeContext<'_>,
) -> Result<Option<String>, MergeError> {
    let staged = prepared
        .and_then(|prepared| prepared.postimages.get(&context.daily_path))
        .cloned();
    match &context.daily_read {
        DailyNoteReadState::Failed(error) => {
            Err(MergeError::new("merge_daily_read_failed", error.clone()))
        }
        DailyNoteReadState::Missing => Ok(None),
        DailyNoteReadState::Read(text) => Ok(Some(
            staged
                .or_else(|| snapshot.notes.get(&context.daily_path).cloned())
                .unwrap_or_else(|| text.clone()),
        )),
        DailyNoteReadState::NotRead => {
            Ok(staged
                .or_else(|| snapshot.notes.get(&context.daily_path).cloned()))
        }
    }
}

fn apply_picked_target(
    staged: &mut BTreeMap<PathBuf, String>,
    identity: &(PathBuf, String),
    context: &MergeContext<'_>,
    stamp_target_freshness: bool,
) -> Result<(), MergeError> {
    let located = resolve_identity(staged, identity, context)?;
    let contents = staged.get(&identity.0).cloned().ok_or_else(|| {
        MergeError::new(
            "task_not_found",
            format!("no note matches `{}`", identity.0.display()),
        )
    })?;
    let mut lines = contents
        .split_inclusive('\n')
        .map(str::to_string)
        .collect::<Vec<_>>();
    let Some(line) = lines.get_mut(located.task.line_index) else {
        return Err(MergeError::new(
            "task_not_found",
            format!("no task `^{}` in `{}`", identity.1, identity.0.display()),
        ));
    };
    let ending = if line.ends_with("\r\n") {
        "\r\n"
    } else if line.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    let body = line.strip_suffix(ending).unwrap_or(line).to_string();
    let status = successors::successor_new_status(located.task.status_symbol);
    let mut updated = set_task_line_status(&body, status).unwrap_or(body);
    if stamp_target_freshness {
        updated = stamp_fresh(&updated, context.today).line;
    }
    updated.push_str(ending);
    *line = updated;
    staged.insert(identity.0.clone(), lines.concat());
    Ok(())
}

fn build_records(
    sources: &[SourceState],
    prepared: Option<&PreparedMerge>,
    reports: &[RetirementReports],
    target: &MergeTargetDescriptor,
    label: &str,
    context: &MergeContext<'_>,
    staged: &BTreeMap<PathBuf, String>,
) -> Vec<MergeRecord> {
    sources
        .iter()
        .map(|source| {
            let identity = source_identity(&source.located);
            let prepared_source = prepared.and_then(|prepared| {
                prepared.sources.iter().find(|candidate| {
                    candidate.path == identity.path
                        && candidate.block_id == identity.block_id
                })
            });
            let report_index = prepared.and_then(|prepared| {
                prepared.sources.iter().position(|candidate| {
                    candidate.path == identity.path
                        && candidate.block_id == identity.block_id
                })
            });
            let report = report_index
                .and_then(|index| reports.get(index))
                .cloned()
                .unwrap_or_default();
            let is_reading = source.reading_title.is_some();
            let outcome = match source.outcome {
                SourceOutcome::New => MergeOutcome::Merged,
                SourceOutcome::Link => MergeOutcome::Linked,
                SourceOutcome::Unchanged | SourceOutcome::AlreadyLinked => {
                    MergeOutcome::Unchanged
                }
                SourceOutcome::AlreadyClosed => MergeOutcome::AlreadyClosed,
            };
            let moved_lines = prepared_source
                .map(|source| source.moved_lines)
                .unwrap_or_default();
            let moved_notes = prepared_source
                .map(|source| source.moved_notes)
                .unwrap_or_default();
            let target_title = target_display(target);
            let source_title =
                source.reading_title.clone().unwrap_or_else(|| {
                    note_tasks::clean_title(
                        &source.located.task.description,
                        &context.task_settings.global_filter,
                        source.located.task.block_id.as_deref(),
                    )
                });
            let message = match outcome {
                MergeOutcome::Merged => {
                    let moved = if moved_notes == 0 {
                        "title only".to_string()
                    } else if moved_notes == 1 {
                        "1 note copied".to_string()
                    } else {
                        format!("{moved_notes} notes copied")
                    };
                    format!(
                        "⊘ {source_title}  {}:{} · {} → Cancelled · {moved}",
                        source.located.path.display(),
                        source.located.line,
                        source.located.task.status_name,
                    )
                }
                MergeOutcome::Linked => format!(
                    "🔗 {source_title}  {}:{} · stays {}",
                    source.located.path.display(),
                    source.located.line,
                    source.located.task.status_name,
                ),
                MergeOutcome::Unchanged if is_reading => {
                    format!("Already linked in “{target_title}”")
                }
                MergeOutcome::Unchanged => {
                    format!("Already merged into “{target_title}”")
                }
                MergeOutcome::AlreadyClosed => format!(
                    "Recorded merge relation to “{target_title}”; source was already closed"
                ),
            };
            let mut consequences = build_consequences(
                &source_title,
                &target_title,
                &report,
                staged,
                context,
            );
            let kept_notes =
                prepared_source.map_or(0, |source| source.kept_notes);
            if kept_notes > 0 {
                consequences.push(notes_kept(&source_title, kept_notes));
            }
            let plain_checkboxes =
                prepared_source.map_or(0, |source| source.plain_checkboxes);
            if plain_checkboxes > 0 {
                consequences.push(checkboxes_plain(plain_checkboxes));
            }
            let (status_symbol, status_name) = if is_reading {
                (
                    source.located.task.status_symbol,
                    source.located.task.status_name.clone(),
                )
            } else {
                ('-', vault_status_name(context.task_settings, '-'))
            };
            MergeRecord {
                source: MergeTaskDescriptor {
                    path: source.located.path.clone(),
                    block_id: identity.block_id,
                    key: None,
                    line: source.located.line,
                    title: source_title,
                },
                target: target.clone(),
                label: label.to_string(),
                outcome,
                previous_status: Some(source.located.task.status_symbol),
                previous_status_name: Some(
                    source.located.task.status_name.clone(),
                ),
                status_symbol: Some(status_symbol),
                status_name: Some(status_name),
                moved_lines,
                moved_notes,
                dependents_repointed: report.dependents_repointed,
                prerequisites_left: report.prerequisites_left,
                successors_orphaned: report.successors_orphaned,
                links_pruned: report.links_pruned,
                absorbed_plain_links: report.absorbed_plain_links,
                consequences,
                offers: Vec::new(),
                message,
                is_reading,
                landing_line: None,
                retired_line: None,
            }
        })
        .collect()
}

fn vault_status_name(
    settings: &crate::native::note_tasks::NoteTaskSettings,
    symbol: char,
) -> String {
    settings
        .status_definitions
        .iter()
        .find(|definition| {
            let mut characters = definition.symbol.chars();
            characters.next() == Some(symbol) && characters.next().is_none()
        })
        .map(|definition| definition.name.clone())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| {
            if symbol == '-' {
                "Cancelled".to_string()
            } else {
                "Unknown".to_string()
            }
        })
}

fn title_for_key(
    notes: &BTreeMap<PathBuf, String>,
    key: &str,
    settings: &crate::native::note_tasks::NoteTaskSettings,
) -> Option<String> {
    let (path_text, block_id) = key.split_once("#^")?;
    let path = PathBuf::from(path_text);
    let contents = notes.get(&path)?;
    let scan = note_tasks::scan(contents, settings);
    let task = scan
        .tasks()
        .iter()
        .find(|task| task.block_id.as_deref() == Some(block_id))?;
    Some(note_tasks::clean_title(
        &task.description,
        &settings.global_filter,
        task.block_id.as_deref(),
    ))
}

fn quoted_title_or_fallback(
    notes: &BTreeMap<PathBuf, String>,
    key: &str,
    settings: &crate::native::note_tasks::NoteTaskSettings,
) -> String {
    if let Some(title) = title_for_key(notes, key, settings)
        && !title.is_empty()
    {
        return format!("“{title}”");
    }
    let path = key.split_once("#^").map(|(path, _)| path).unwrap_or(key);
    format!("a task in {path}")
}

fn hint_for_key(key: &str) -> String {
    let (path_text, block_id) = key
        .split_once("#^")
        .map_or((key, ""), |(path, id)| (path, id));
    let stem = path_text.strip_suffix(".md").unwrap_or(path_text);
    if block_id.is_empty() {
        format!("&{stem}")
    } else {
        format!("&{stem}:{block_id}")
    }
}

fn build_consequences(
    source_title: &str,
    target_title: &str,
    report: &RetirementReports,
    staged: &BTreeMap<PathBuf, String>,
    context: &MergeContext<'_>,
) -> Vec<MergeConsequence> {
    let mut out = Vec::new();
    for key in &report.dependents_repointed {
        let dependent =
            quoted_title_or_fallback(staged, key, context.task_settings);
        out.push(MergeConsequence {
            kind: "dependent".to_string(),
            tone: "info".to_string(),
            text: format!("{dependent} now waits on “{target_title}”"),
            keys: vec![key.clone()],
        });
    }
    if !report.prerequisites_left.is_empty() {
        let names: Vec<String> = report
            .prerequisites_left
            .iter()
            .map(|key| {
                if let Some(title) =
                    title_for_key(staged, key, context.task_settings)
                    && !title.is_empty()
                {
                    format!("“{title}”")
                } else {
                    let path = key
                        .split_once("#^")
                        .map(|(path, _)| path)
                        .unwrap_or(key.as_str());
                    format!("a task in {path}")
                }
            })
            .collect();
        let hints: Vec<String> = report
            .prerequisites_left
            .iter()
            .map(|key| hint_for_key(key))
            .collect();
        out.push(MergeConsequence {
            kind: "prerequisite_left".to_string(),
            tone: "warning".to_string(),
            text: format!(
                "“{source_title}” waited on {}; “{target_title}” does not · add {}",
                names.join(", "),
                hints.join(", "),
            ),
            keys: report.prerequisites_left.clone(),
        });
    }
    if !report.successors_orphaned.is_empty() {
        let count = report.successors_orphaned.len();
        out.push(MergeConsequence {
            kind: "successor_orphaned".to_string(),
            tone: "warning".to_string(),
            text: format!(
                "{count} task(s) start after “{source_title}”; they won't be offered when “{target_title}” finishes · relink with ~"
            ),
            keys: report.successors_orphaned.clone(),
        });
    }
    if !report.pruned_entries.is_empty() {
        for entry in &report.pruned_entries {
            out.push(MergeConsequence {
                kind: "link_pruned".to_string(),
                tone: "info".to_string(),
                text: format!("“{source_title}” leaves {entry}"),
                keys: Vec::new(),
            });
        }
    } else if report.links_pruned > 0 {
        out.push(MergeConsequence {
            kind: "link_pruned".to_string(),
            tone: "info".to_string(),
            text: format!(
                "“{source_title}” leaves {} of today's Pomodoros",
                report.links_pruned
            ),
            keys: Vec::new(),
        });
    }
    out
}

fn notes_kept(source_title: &str, count: usize) -> MergeConsequence {
    let notes = if count == 1 {
        "1 note stays".to_string()
    } else {
        format!("{count} notes stay")
    };
    MergeConsequence {
        kind: "notes_kept".to_string(),
        tone: "info".to_string(),
        text: format!("{notes} with “{source_title}”"),
        keys: Vec::new(),
    }
}

fn checkboxes_plain(count: usize) -> MergeConsequence {
    MergeConsequence {
        kind: "checkboxes_plain".to_string(),
        tone: "info".to_string(),
        text: if count == 1 {
            "1 checkbox becomes a plain bullet".to_string()
        } else {
            format!("{count} checkboxes become plain bullets")
        },
        keys: Vec::new(),
    }
}

/// What the messages call the target.
pub(super) fn target_display(target: &MergeTargetDescriptor) -> String {
    if target.note_kind.is_some()
        && let Some(title) = &target.title
    {
        return match (&target.section, &target.block_id) {
            (Some(section), _) => format!("{title} › {section}"),
            (None, Some(parent)) => format!("{title} › ^{parent}"),
            (None, None) => title.clone(),
        };
    }
    target
        .title
        .clone()
        .or_else(|| target.drawer.clone())
        .or_else(|| target.section.clone())
        .unwrap_or_else(|| target.path.to_string_lossy().into_owned())
}

fn enrich_target_lines(
    records: &mut [MergeRecord],
    staged: &BTreeMap<PathBuf, String>,
    context: &MergeContext<'_>,
) {
    for record in records.iter_mut() {
        let line = target_line(&record.target, staged, context);
        record.target.line = line;
        if (record.target.kind == "task" || record.target.kind == "drawer")
            && let Some(contents) = staged.get(&record.target.path)
        {
            let scan = note_tasks::scan(contents, context.task_settings);
            if let Some(block_id) = record.target.block_id.as_deref()
                && let Some(task) = scan
                    .tasks()
                    .iter()
                    .find(|task| task.block_id.as_deref() == Some(block_id))
            {
                record.target.status_symbol = Some(task.status_symbol);
                record.target.status_name = Some(task.status_name.clone());
            }
        }
    }
}

/// Find each source's new bullet and its cancelled original in the staged
/// notes.
fn locate_bullets(
    records: &mut [MergeRecord],
    prepared: Option<&PreparedMerge>,
    staged: &BTreeMap<PathBuf, String>,
    context: &MergeContext<'_>,
) {
    let Some(prepared) = prepared else {
        return;
    };
    let forward = prepared
        .insertion_dest
        .as_ref()
        .and_then(|dest| ForwardedLines::new(prepared, staged, dest));
    for record in records {
        let Some(source) = prepared.sources.iter().find(|source| {
            source.path == record.source.path
                && source.block_id == record.source.block_id
        }) else {
            continue;
        };
        record.landing_line = source
            .landing_line
            .zip(forward.as_ref())
            .and_then(|(line, forward)| forward.line(line));
        if record.outcome == MergeOutcome::Merged {
            record.retired_line =
                staged.get(&source.path).and_then(|contents| {
                    note_tasks::scan(contents, context.task_settings)
                        .tasks()
                        .iter()
                        .find(|task| {
                            task.block_id.as_deref()
                                == Some(source.block_id.as_str())
                        })
                        .map(|task| task.line_index)
                });
        }
    }
}

/// Where the lines of one note's `PreparedMerge` postimage are after
/// retirement, mirror, dependency, and offer edits. Uses actual Myers edit
/// mapping with deterministic Replace pairing: Equal runs map directly,
/// Replace pairs the first `min(old, new)` lines, Deletes drop. Never
/// searches payload text or source titles.
enum ForwardedLines {
    Unchanged,
    Moved(BTreeMap<usize, usize>),
}

impl ForwardedLines {
    fn new(
        prepared: &PreparedMerge,
        staged: &BTreeMap<PathBuf, String>,
        path: &Path,
    ) -> Option<Self> {
        let old_text = prepared.postimages.get(path)?;
        let new_text = staged.get(path)?;
        if old_text == new_text {
            return Some(Self::Unchanged);
        }
        let old_lines: Vec<&str> = old_text.lines().collect();
        let new_lines: Vec<&str> = new_text.lines().collect();
        let mut moved = BTreeMap::new();
        for op in similar::capture_diff_slices(
            similar::Algorithm::Myers,
            &old_lines,
            &new_lines,
        ) {
            let (old_index, new_index, len) = match op {
                similar::DiffOp::Equal {
                    old_index,
                    new_index,
                    len,
                } => (old_index, new_index, len),
                similar::DiffOp::Replace {
                    old_index,
                    old_len,
                    new_index,
                    new_len,
                } => (old_index, new_index, old_len.min(new_len)),
                similar::DiffOp::Delete { .. }
                | similar::DiffOp::Insert { .. } => continue,
            };
            moved.extend((0..len).map(|at| (old_index + at, new_index + at)));
        }
        Some(Self::Moved(moved))
    }

    fn line(&self, line: usize) -> Option<usize> {
        match self {
            Self::Unchanged => Some(line),
            Self::Moved(moved) => moved.get(&line).copied(),
        }
    }
}

/// Forward insertion extents from `PreparedMerge::postimages` coordinates to
/// the final staged coordinates.
fn forward_insertion_origins(
    prepared: Option<&PreparedMerge>,
    staged: &BTreeMap<PathBuf, String>,
) -> Vec<MergeLineOrigin> {
    let Some(prepared) = prepared else {
        return Vec::new();
    };
    let Some(dest) = prepared.insertion_dest.as_ref() else {
        return Vec::new();
    };
    if prepared.insertion_origins.is_empty() {
        return Vec::new();
    }
    let Some(forward) = ForwardedLines::new(prepared, staged, dest) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for insertion in &prepared.insertion_origins {
        let origin = format_merge_origin(
            &insertion.source_path,
            &insertion.source_block_id,
        );
        let lines =
            insertion.start_line..insertion.start_line + insertion.line_count;
        out.extend(lines.filter_map(|line| forward.line(line)).map(|line| {
            MergeLineOrigin {
                path: dest.clone(),
                line,
                origin: origin.clone(),
            }
        }));
    }
    if matches!(forward, ForwardedLines::Moved(_)) {
        out.sort_by(|left, right| {
            (&left.path, left.line).cmp(&(&right.path, right.line))
        });
    }
    out
}

fn target_line(
    target: &MergeTargetDescriptor,
    staged: &BTreeMap<PathBuf, String>,
    context: &MergeContext<'_>,
) -> Option<usize> {
    let contents = staged.get(&target.path)?;
    if let Some(kind) = target.note_kind {
        if let Some(parent) = target.block_id.as_deref() {
            return find_notebook_parent(contents, parent, "")
                .ok()
                .map(|(line, _)| line + 1);
        }
        let section = target.section.as_deref()?;
        let lines = line_spans(contents);
        let mut headings = markdown_headings(&lines);
        headings.retain(|heading| {
            heading.title.trim() == section.trim()
                && (kind == MergeNoteKind::Prose || heading.level == 2)
        });
        // Capture prefers any deeper heading to a title.
        return headings
            .iter()
            .find(|heading| heading.level != 1)
            .or(headings.first())
            .map(|heading| heading.line_index + 1);
    }
    if target.kind == "section" {
        let section = target.section.as_deref()?;
        for (index, line) in contents.lines().enumerate() {
            if let Some((level, title)) =
                crate::native::markdown::atx_heading(line)
                && level == 2
                && title == section
            {
                return Some(index + 1);
            }
        }
        return None;
    }
    let block_id = target.block_id.as_deref()?;
    let scan = note_tasks::scan(contents, context.task_settings);
    scan.tasks()
        .iter()
        .find(|task| task.block_id.as_deref() == Some(block_id))
        .map(|task| task.line_index + 1)
}

fn ordered_paths(
    postimages: &BTreeMap<PathBuf, String>,
    sources: &[SourceState],
    target_path: &Path,
    reports: &[RetirementReports],
    repaired_files: &[super::super::task_move::transplant::RepairedFile],
    daily_path: &Path,
) -> Vec<PathBuf> {
    let source_paths = sources
        .iter()
        .map(|source| source.located.path.clone())
        .collect::<BTreeSet<_>>();
    let dependent_paths = reports
        .iter()
        .flat_map(|report| report.dependents_repointed.iter())
        .filter_map(|dependent| {
            dependent
                .split_once('#')
                .map(|(path, _)| PathBuf::from(path))
        })
        .collect::<BTreeSet<_>>();
    let repaired_paths = repaired_files
        .iter()
        .map(|file| file.path.clone())
        .collect::<BTreeSet<_>>();
    let mut ranked = postimages
        .keys()
        .cloned()
        .map(|path| {
            let rank = if path == target_path {
                0
            } else if dependent_paths.contains(&path) {
                1
            } else if repaired_paths.contains(&path) {
                2
            } else if path == daily_path {
                3
            } else if source_paths.contains(&path) {
                4
            } else {
                2
            };
            (rank, path)
        })
        .collect::<Vec<_>>();
    ranked.sort();
    ranked.into_iter().map(|(_, path)| path).collect()
}
