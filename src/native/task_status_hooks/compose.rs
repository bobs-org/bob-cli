//! Output composition and task-grouping eligibility.
use std::io;

use super::super::{task_settle::settle_note, task_status_groups::Grouping};
use super::*;

pub(super) fn compose_outputs(
    files: &[FileScan],
    changes: &[PlannedChange],
    ctx: ComposeContext<'_>,
    extra_structural: &BTreeSet<usize>,
    original_contents: &BTreeMap<usize, String>,
) -> ComposeResult {
    let mut by_file: BTreeMap<usize, Vec<&PlannedChange>> = BTreeMap::new();
    for change in changes {
        by_file.entry(change.file_index).or_default().push(change);
    }
    let mut updated = BTreeMap::new();
    for (file_index, mut file_changes) in by_file {
        let file = &files[file_index];
        file_changes.sort_by_key(|change| change.status_byte_offset);
        let mut contents = file.contents.clone();
        for change in file_changes.into_iter().rev() {
            let offset = change.status_byte_offset;
            let status_len = contents[offset..]
                .chars()
                .next()
                .map(char::len_utf8)
                .unwrap_or(1);
            contents.replace_range(
                offset..offset + status_len,
                &change.replacement.to_string(),
            );
        }
        // Full line rewrites land after the byte swaps (which never
        // change lengths, so offsets stay valid): one rewrite carries
        // the status plus `#prj_is_blocked` / `[unblocked::]` edits for
        // its line. The stored line has no ending; the file's own
        // `\r\n` or `\n` terminator is preserved.
        let mut rewrites: Vec<(usize, &str)> = changes
            .iter()
            .filter(|change| change.file_index == file_index)
            .filter_map(|change| {
                change
                    .new_line
                    .as_deref()
                    .map(|new| (change.line_index, new))
            })
            .collect();
        rewrites.sort_by_key(|(line_index, _)| *line_index);
        rewrites.dedup_by_key(|(line_index, _)| *line_index);
        for (line_index, new_line) in rewrites.into_iter().rev() {
            contents = replace_logical_line(&contents, line_index, new_line);
        }
        updated.insert(file_index, contents);
    }

    let canonical_daily_path = ctx.daily_path.canonicalize().ok();
    let daily_file_index = files.iter().position(|file| {
        file.path == ctx.daily_path
            || canonical_daily_path.as_ref().is_some_and(|daily| {
                file.path.canonicalize().ok().as_ref() == Some(daily)
            })
    });
    // `files` already carries the reconciled contents, so a daily
    // note with no status change still keeps its adoptions and target
    // stamps; falling back to the pre-reconcile normalized contents
    // would report those edits but never write them.
    let daily_base = daily_file_index
        .and_then(|index| {
            updated
                .get(&index)
                .map(String::as_str)
                .or(Some(files[index].contents.as_str()))
        })
        .unwrap_or(ctx.normalized_daily_contents);
    let updated_daily = daily_base.to_string();
    let external_daily = if let Some(index) = daily_file_index {
        updated.insert(index, updated_daily);
        None
    } else {
        Some(updated_daily)
    };

    let classification = task_group_classification(ctx.settings);
    let mut grouped_task_sections = Vec::new();
    let mut grouping_warnings = Vec::new();
    let mut structural_files = BTreeSet::new();
    for (index, file) in files.iter().enumerate() {
        if ctx
            .previous_daily_path
            .is_some_and(|path| paths_match(&file.path, path))
        {
            continue;
        }
        let input = updated
            .get(&index)
            .map(String::as_str)
            .unwrap_or(&file.contents);
        let daily_relative = if paths_match(&file.path, ctx.daily_path) {
            &file.relative_path
        } else {
            ctx.daily_relative_path.unwrap_or(Path::new(""))
        };
        let agents = |line: &str| (ctx.agents)(&file.relative_path, line);
        let transformed = settle_note(
            &file.relative_path,
            input,
            ctx.today,
            &Grouping {
                classification: &classification,
                layout: ctx.layout,
                agents: &agents,
            },
            daily_relative,
        );
        grouped_task_sections.extend(
            transformed
                .grouped_sections
                .iter()
                .map(|section| grouped_section_report(file, section)),
        );
        grouping_warnings.extend(
            transformed
                .warnings
                .iter()
                .map(|warning| grouping_warning_report(file, warning)),
        );
        if transformed.changed {
            structural_files.insert(index);
            updated.insert(index, transformed.contents);
        }
    }

    // Dependency projection edits count as structural, so notes
    // modified less than the quiet interval ago defer through the
    // normal guarded-write path (`contract` §4.1, R10).
    structural_files.extend(extra_structural.iter().copied());
    // Projection-only notes have no status change: seed them so their
    // reconciled contents still reach the guarded write.
    for index in extra_structural {
        updated
            .entry(*index)
            .or_insert_with(|| files[*index].contents.clone());
    }
    let mut outputs = updated
        .into_iter()
        .filter_map(|(index, contents)| {
            let original_contents = if Some(index) == daily_file_index {
                ctx.daily_contents
            } else {
                original_contents
                    .get(&index)
                    .map(String::as_str)
                    .unwrap_or(&files[index].contents)
            };
            (contents != original_contents).then(|| ComposedOutput {
                path: files[index].path.clone(),
                contents,
                structural_regrouping: structural_files.contains(&index),
            })
        })
        .collect::<Vec<_>>();
    if let Some(updated_daily) = external_daily
        && updated_daily != ctx.daily_contents
    {
        outputs.push(ComposedOutput {
            path: ctx.daily_path.to_path_buf(),
            contents: updated_daily,
            structural_regrouping: false,
        });
    }

    ComposeResult {
        outputs,
        grouped_task_sections,
        grouping_warnings,
    }
}

/// Replace one logical line's text, preserving its own line ending
/// (`\r\n`, `\n`, or none on the final line). Out-of-range indices
/// leave the contents unchanged.
fn replace_logical_line(
    contents: &str,
    line_index: usize,
    new_line: &str,
) -> String {
    let mut output = String::with_capacity(contents.len() + new_line.len());
    for (index, segment) in contents.split_inclusive('\n').enumerate() {
        if index == line_index {
            let ending = if segment.ends_with("\r\n") {
                "\r\n"
            } else if segment.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            output.push_str(new_line);
            output.push_str(ending);
        } else {
            output.push_str(segment);
        }
    }
    output
}

pub(crate) fn task_group_classification(
    settings: &TasksSettings,
) -> TaskClassification {
    TaskClassification::from_status_types(
        &settings.global_filter,
        settings.status_types.iter().map(|(symbol, status_type)| {
            (*symbol, status_type.as_tasks_type_name())
        }),
        '*',
        '/',
        '?',
        ' ',
    )
}

/// Whether a note's contents are grouping-eligible: `[[area]]` or
/// `[[project]]` frontmatter, not a canonical `YYYY/YYYYMMDD.md` daily note,
/// and not today's day file. Shared with `bob task reroll`, which composes
/// status and grouping in the same write so hooks have nothing left to do.
pub(crate) fn grouping_eligible_note(
    relative_path: &Path,
    path: &Path,
    contents: &str,
    daily_path: &Path,
) -> bool {
    grouping_eligible_kind_and_date(relative_path, contents)
        && !paths_match(path, daily_path)
}

/// Filesystem-free grouping eligibility for settle's pure transform. The
/// caller supplies vault-relative paths, so today's file is excluded by
/// lexical identity and canonical daily notes by their path shape.
pub(crate) fn grouping_eligible_relative_note(
    relative_path: &Path,
    contents: &str,
    daily_relative_path: &Path,
) -> bool {
    grouping_eligible_kind_and_date(relative_path, contents)
        && relative_path != daily_relative_path
}

fn grouping_eligible_kind_and_date(
    relative_path: &Path,
    contents: &str,
) -> bool {
    note_kind(contents).is_area_or_project()
        && canonical_daily_date(relative_path).is_none()
}

pub(super) fn paths_match(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

pub(super) fn grouped_section_report(
    file: &FileScan,
    section: &GroupedSection,
) -> GroupedTaskSectionReport {
    GroupedTaskSectionReport {
        path: display_path(&file.relative_path),
        original_heading_line: section.original_heading_line,
        heading_ancestry: section.heading_ancestry.clone(),
        open: section.open,
        next_and_in_progress: section.next_and_in_progress,
        review: section.lanes.map(|lanes| lanes.review),
        in_progress: section.lanes.map(|lanes| lanes.in_progress),
        next: section.lanes.map(|lanes| lanes.next),
        blocked: section.blocked,
        done_and_canceled: section.done_and_canceled,
        moved_block_count: section.moved_block_count,
        moved_blocks: section
            .moved_blocks
            .iter()
            .map(|block| GroupedMovedBlockReport {
                original_line: block.original_line,
                destination: block.destination.as_str().to_string(),
            })
            .collect(),
    }
}

pub(super) fn grouping_warning_report(
    file: &FileScan,
    warning: &GroupingWarning,
) -> GroupingWarningReport {
    GroupingWarningReport {
        path: display_path(&file.relative_path),
        original_heading_line: warning.original_heading_line,
        heading_ancestry: warning.heading_ancestry.clone(),
        code: warning.code.as_str().to_string(),
        message: warning.message.clone(),
    }
}

pub(super) fn write_plan_and_session(
    vault: &Path,
    inputs: &[InputSnapshot],
    scan_paths: &[PathBuf],
    journal_paths: &[PathBuf],
    outputs: Vec<ComposedOutput>,
    sleep: Box<dyn Fn(Duration)>,
) -> Result<(WritePlan, ApplySession), SyncError> {
    let mut planned = Vec::new();
    for output in outputs {
        let original =
            snapshot_for_path(inputs, &output.path).ok_or_else(|| {
                SyncError::new(format!(
                    "planned write is missing a snapshot: {}",
                    output.path.display()
                ))
            })?;
        planned.push(
            planned_write(
                output.path,
                original,
                output.contents.into_bytes(),
                output.structural_regrouping,
            )
            .map_err(|error| capture_to_sync("plan note write", error))?,
        );
    }
    let vault_canonical =
        vault.canonicalize().unwrap_or_else(|_| vault.to_path_buf());
    let rescan_vault = vault.to_path_buf();
    // Frozen membership is the plan-time union. Re-walking live files
    // here would bake post-plan additions into the expected set and
    // let apply succeed against a stale plan. A scan failure on the
    // apply-time rescan is an error, never an empty inventory.
    let mut full_scan_paths = scan_paths.to_vec();
    full_scan_paths.extend(journal_paths.iter().cloned());
    full_scan_paths.sort();
    full_scan_paths.dedup();
    let mut session = ApplySession::production(Box::new(move || {
        live_membership(&rescan_vault)
    }));
    session.sleep = sleep;
    Ok((
        WritePlan {
            vault_path: vault.to_path_buf(),
            vault_canonical,
            inputs: inputs.to_vec(),
            scan_paths: full_scan_paths,
            outputs: planned,
        },
        session,
    ))
}

pub(super) fn apply_report_from_outcome(
    vault: &Path,
    outcome: ApplyOutcome,
) -> ApplyReport {
    match outcome {
        ApplyOutcome::NoOp => ApplyReport::default(),
        ApplyOutcome::Applied {
            applied_files,
            recovery_directory,
        } => ApplyReport {
            applied_files: applied_files
                .iter()
                .map(|path| display_report_path(vault, path))
                .collect(),
            deferred_files: Vec::new(),
            recovery_directory: Some(recovery_directory.display().to_string()),
        },
    }
}

pub(super) fn live_membership(vault: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = markdown_files(vault)?;
    paths.extend(crate::native::vault_links::resolver_visible_markdown_abs(
        vault,
    )?);
    paths.extend(list_journal_paths(vault)?);
    paths.extend(list_archive_markdown(vault)?);
    paths.sort();
    paths.dedup();
    Ok(paths)
}

pub(super) fn list_journal_paths(vault: &Path) -> io::Result<Vec<PathBuf>> {
    let dir = vault.join(".bob/themes");
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Vec::new());
        }
        Err(error) => return Err(error),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "jsonl") {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

pub(super) fn list_archive_markdown(vault: &Path) -> io::Result<Vec<PathBuf>> {
    let done_root = vault.join("done");
    match std::fs::metadata(&done_root) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
        Ok(metadata) if metadata.is_dir() => {
            let mut paths = Vec::new();
            collect_markdown_files(vault, &done_root, &mut paths)?;
            Ok(paths)
        }
        Ok(_) => Ok(Vec::new()),
    }
}

pub(super) fn display_report_path(vault: &Path, path: &Path) -> String {
    path.strip_prefix(vault)
        .map(display_path)
        .unwrap_or_else(|_| path.display().to_string())
}

pub(super) fn push_unique_input(
    inputs: &mut Vec<InputSnapshot>,
    snapshot: InputSnapshot,
) {
    if snapshot_for_path(inputs, &snapshot.path).is_some() {
        return;
    }
    inputs.push(snapshot);
}

/// Reuse an already captured path's exact bytes. A later consumer never
/// parses a different version than the one validation will check.
pub(super) fn capture_reusing(
    inputs: &mut Vec<InputSnapshot>,
    path: &Path,
    kind: InputKind,
) -> Result<InputSnapshot, SyncError> {
    if let Some(existing) = snapshot_for_path(inputs, path) {
        return Ok(existing.clone());
    }
    let snapshot = capture_optional(path, kind)
        .map_err(|error| capture_to_sync("read captured input", error))?;
    inputs.push(snapshot.clone());
    Ok(snapshot)
}

/// Recapture a path already in the set and reject it when the bytes or
/// identity differ from the retained preimage.
#[cfg(test)]
pub(super) fn reject_inconsistent_recapture(
    inputs: &[InputSnapshot],
    snapshot: &InputSnapshot,
) -> Result<(), SyncError> {
    let Some(existing) = snapshot_for_path(inputs, &snapshot.path) else {
        return Ok(());
    };
    if existing.matches(snapshot) {
        return Ok(());
    }
    let mut error = SyncError::new(format!(
        "captured input changed during planning: {}",
        snapshot.path.display()
    ));
    error.reason = Some("vault_changed".to_string());
    Err(error)
}

pub(super) fn required_utf8(
    snapshot: &InputSnapshot,
) -> Result<String, CaptureError> {
    snapshot
        .utf8_contents()?
        .ok_or_else(|| CaptureError::NotFound(snapshot.path.clone()))
}

pub(super) fn capture_to_sync(action: &str, error: CaptureError) -> SyncError {
    let reason = match &error {
        CaptureError::Unstable(_) => Some("unstable_read"),
        CaptureError::Unsupported { .. } => Some("unsupported_file"),
        CaptureError::InvalidUtf8(_) => Some("io"),
        _ => None,
    };
    let mut sync_error =
        SyncError::new(format!("failed to {action} {}", error.message()));
    sync_error.reason = reason.map(str::to_string);
    sync_error
}
