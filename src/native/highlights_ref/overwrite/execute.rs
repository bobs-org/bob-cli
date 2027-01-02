//! Staged, task-preserving overwrite transaction.
//!
//! Route renderers hand this module private staged files. The executor owns
//! the locked recheck, publication, sync verification, scoped commit, and
//! rollback boundary; it never queues a half-published overwrite.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

#[cfg(test)]
use std::cell::Cell;

use sha2::{Digest, Sha256};

use super::super::reading_plan::ReadingTaskAction;
use super::super::{
    frontmatter, guard, marker, note, ob, reference_mutation, source_store,
    sync, CommandError, Config, MarkerValue, PdfSyncOutcome, Projection,
    SyncOptions, FIELD_ID, FIELD_PARENT, FIELD_SOURCE_MARKDOWN, FIELD_STATUS,
};
use super::{recovery, OverwritePreflight, OverwriteRequest};
use crate::native::file_coordination::{Coordination, MoveContext};
use crate::native::ref_library;
use crate::native::ref_tasks;

const DEFAULT_OVERWRITE_PRODUCER: &str = "bob ref create";

/// Test-only injection points for the overwrite executor. Never compiled
/// into release builds and never read from a CLI flag or environment
/// variable.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OverwriteFailpoint {
    AfterStagingValidation,
    FailedNewFileWrite,
    LateHistorySaveBeforeRollback,
    CrashAfterLateHistorySave,
    AfterIntentPersistence,
    AfterFrozenNote,
    AfterSidecarRemoval,
    AfterArchivePdf,
    AfterAssets,
    AfterAudio,
    AfterPdf,
    AfterNote,
    AfterTaskEdit,
    AfterSyncWrite,
    AfterBookProject,
    AfterBookParent,
    AfterBookRepairs,
    AfterBookStore,
    ForcedVerificationFailure,
    BeforeCommit,
    CommitReportedAsError,
    PostSyncFailure,
    CrashWithoutRollback,
}

#[cfg(test)]
thread_local! {
    static FAILPOINT: Cell<Option<OverwriteFailpoint>> = Cell::new(None);
}

#[cfg(test)]
fn failpoint_is(point: OverwriteFailpoint) -> bool {
    FAILPOINT.with(|cell| cell.get() == Some(point))
}

#[cfg(test)]
fn trip(point: OverwriteFailpoint) -> Result<(), CommandError> {
    if failpoint_is(point) {
        Err(CommandError::new(format!("injected failpoint {point:?}"))
            .with_code("injected_failpoint"))
    } else {
        Ok(())
    }
}

/// Final marker identity expected from the private PDF renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native::highlights_ref) struct FinalMarkerMetadata {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) status: String,
    pub(crate) parent: Option<String>,
    pub(crate) captured: Option<String>,
}

/// A requested audio replacement. The destination is vault-relative and
/// must have been included in the read-only overwrite preflight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native::highlights_ref) struct StagedAudio {
    pub(crate) private_path: PathBuf,
    pub(crate) destination: String,
}

/// Files produced in private scratch by a capture route. Absence of audio
/// means preserve the existing companion, including under `--no-audio`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native::highlights_ref) struct StagedOverwrite {
    pub(crate) private_pdf: PathBuf,
    pub(crate) audio: Option<StagedAudio>,
    pub(crate) marker: FinalMarkerMetadata,
    /// Markdown or web replacement: staged `source.md` + `code.json`.
    pub(crate) source_store: Option<source_store::StagedStoreFiles>,
}

/// Structured facts for a route-specific success renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native::highlights_ref) struct OverwriteResult {
    pub(crate) note: String,
    pub(crate) pdf: String,
    pub(crate) archive: Option<String>,
    pub(crate) task_path: String,
    pub(crate) task_block_id: Option<String>,
    pub(crate) task_mark: char,
    /// Final task status after applying an explicit `-s`, else the
    /// preserved pre-overwrite status.
    pub(crate) task_status: String,
    /// Highlight count of the replaced reading, for the success line.
    pub(crate) highlights: u64,
    pub(crate) commit_sha: String,
    pub(crate) push_pending: bool,
    /// Recap ownership and other overwrite notes for the route renderer.
    pub(crate) warnings: Vec<String>,
}

/// Apply one prepared overwrite. Network-backed vault sync runs while the
/// two mutation locks are held; tests and future local-only callers use the
/// private service seam below.
pub(in crate::native::highlights_ref) fn execute(
    config: &Config,
    initial: &OverwritePreflight,
    request: &OverwriteRequest,
    staged: StagedOverwrite,
) -> Result<OverwriteResult, CommandError> {
    if initial.annotated.is_some()
        && let Some(refusal) =
            super::annotated_execution_refusal(initial.highlights)
                .map_err(|refusal| refusal.command_error())?
    {
        return Err(refusal.command_error());
    }
    execute_with_sync(config, initial, request, staged, |pre| {
        let report =
            crate::native::vault_sync::run_cycle_with_existing_lock_report(
                &ob::child_env(),
                true,
            );
        if report.ok && report.conflicts.is_empty() {
            Ok(())
        } else if report.conflicts.is_empty() {
            Err(report.error.unwrap_or_else(|| {
                if pre {
                    "pre-sync reported failure".to_string()
                } else {
                    "post-sync reported failure".to_string()
                }
            }))
        } else {
            Err(format!(
                "vault sync conflict in {}",
                report.conflicts.join(", ")
            ))
        }
    })
}

fn execute_with_sync(
    config: &Config,
    initial: &OverwritePreflight,
    request: &OverwriteRequest,
    staged: StagedOverwrite,
    mut vault_sync: impl FnMut(bool) -> Result<(), String>,
) -> Result<OverwriteResult, CommandError> {
    let session =
        super::super::marker_write::MarkerWriteSession::for_explicit_write()?;
    execute_with_sync_and_session(
        config,
        initial,
        request,
        staged,
        &mut vault_sync,
        session,
    )
}

fn execute_with_sync_and_session(
    config: &Config,
    initial: &OverwritePreflight,
    request: &OverwriteRequest,
    mut staged: StagedOverwrite,
    mut vault_sync: impl FnMut(bool) -> Result<(), String>,
    session: super::super::marker_write::MarkerWriteSession,
) -> Result<OverwriteResult, CommandError> {
    let mut stable_request = request.clone();
    if stable_request.book_created_timestamp.is_none() {
        stable_request.book_created_timestamp = initial
            .book
            .as_ref()
            .map(|book| book.created_timestamp.clone());
    }
    stable_request.replacement_title = Some(staged.marker.title.clone());
    let request = &stable_request;
    if initial.annotated.is_some() && !session.coordinates() {
        return Err(CommandError::new(
            "annotated overwrite requires a coordinated macOS file write; no overwrite was written; close it in Highlights and retry",
        )
        .with_code("annotated_reference"));
    }
    validate_staged_files(config, &staged)?;
    validate_staged_metadata(initial, request, &staged)?;
    #[cfg(test)]
    trip(OverwriteFailpoint::AfterStagingValidation)?;

    let child_env = ob::child_env();
    let _locks = reference_mutation::acquire_mutation_session(
        &config.bob_dir,
        &child_env,
        || eprintln!("waiting for another vault maintenance run…"),
    )
    .map_err(|error| match error {
        reference_mutation::MutationSessionError::Maintenance(error) => {
            CommandError::new(format!(
                "could not acquire the vault maintenance lock: {error}"
            ))
            .with_code("lock_busy")
        }
        reference_mutation::MutationSessionError::NotAWorktree => {
            CommandError::new("in-place overwrite requires the Bob vault to be a Git worktree")
                .with_code("not_a_worktree")
        }
        reference_mutation::MutationSessionError::Scan(error) => error,
    })?;

    recovery::recover_with_locks_held(config, &child_env, false)?;
    vault_sync(true).map_err(|detail| {
        CommandError::new(format!("pre-sync failed: {detail}"))
            .with_code("sync_failed")
    })?;

    // Re-derive selection after the locked pre-sync, then re-plan. A
    // default selection must still be the newest live member; an explicit
    // `-N` member must still exist in the same family. The exact prepared
    // manifest, selected task, archive destination, and all preimages must
    // still match the renderer's original plan; the command never silently
    // retargets a changed source.
    let selected = super::reselect_after_presync(config, initial, request)?;
    let locked =
        super::prepare(config, &selected, request, &initial.planned_date)
            .map_err(|refusal| refusal.command_error())?;
    // The title, outline selection, and creation timestamp were frozen
    // into the staged request before the locked pre-sync; compare the full
    // relevant overlay so a newly linked chapter that changes
    // reconciliation mode (without changing bundle preimages) still
    // refuses with `preimage_changed` and publishes no overwrite.
    if locked.bundle_sha256 != initial.bundle_sha256
        || locked.task != initial.task
        || locked.note_path != initial.note_path
        || locked.pdf_path != initial.pdf_path
        || !same_locked_preflight(initial, &locked)
    {
        return Err(CommandError::new(
            "overwrite target changed while the replacement was rendering; no files were written",
        )
        .with_code("preimage_changed"));
    }
    ensure_staged_audio_is_preflighted(request, &locked, &staged)?;
    ensure_staged_store_is_preflighted(request, &locked, &staged)?;
    stage_book_parent_hint(initial, &mut staged)?;

    let base_head = reference_mutation::git_head(&config.bob_dir, &child_env)
        .map_err(|error| {
        CommandError::new(format!("could not read vault HEAD: {error}"))
    })?;
    let subject =
        overwrite_subject(request, &locked.ref_type, &locked.member.stem);
    let manifest = transaction_manifest(&locked);
    let live_pdf = config.bob_dir.join(&locked.pdf_path);
    let transaction = if let Some(annotated) = &locked.annotated {
        let archive_pdf =
            config.bob_dir.join(&annotated.bundle.annotated_pdf_path);
        session.coordinate_explicit_pdf_move_with(
            &live_pdf,
            &archive_pdf,
            |scope| {
                overwrite_inside_accessor(
                    config,
                    &locked,
                    request,
                    &staged,
                    &child_env,
                    &base_head,
                    subject.clone(),
                    &manifest,
                    Some(scope),
                )
            },
        )
    } else {
        session.coordinate_explicit_pdf_write_with(&live_pdf, || {
            overwrite_inside_accessor(
                config,
                &locked,
                request,
                &staged,
                &child_env,
                &base_head,
                subject.clone(),
                &manifest,
                None,
            )
        })
    };

    let mut result = match transaction {
        Ok(Coordination::Granted {
            value: Ok(value), ..
        }) => value,
        Ok(Coordination::Granted {
            value: Err(error), ..
        }) => {
            return Err(error);
        }
        Ok(Coordination::Held(timeout)) => {
            return Err(CommandError::new(format!(
                "PDF coordination timed out after {:.2}s; no overwrite was written; close it in Highlights and retry",
                timeout.waited.as_secs_f64()
            ))
            .with_code("coordination_timeout"));
        }
        Ok(Coordination::Failed(detail)) => {
            return Err(CommandError::new(format!(
                "PDF coordination failed: {detail}; no overwrite was written; close it in Highlights and retry"
            ))
            .with_code("coordination_failed"));
        }
        Err(error) => return Err(error),
    };
    let post_sync = vault_sync(false);
    #[cfg(test)]
    let post_sync = if failpoint_is(OverwriteFailpoint::PostSyncFailure) {
        Err("injected post-sync failure".to_string())
    } else {
        post_sync
    };
    if post_sync.is_err() {
        result.push_pending = true;
    }
    Ok(result)
}

/// Refresh the staged PDF's residence hint when a classic book task moves
/// onto its new project. The PDF is still private here, before its hash is
/// recorded in transaction intent or it is published to the vault.
fn stage_book_parent_hint(
    plan: &OverwritePreflight,
    staged: &mut StagedOverwrite,
) -> Result<(), CommandError> {
    let Some(book) = &plan.book else {
        return Ok(());
    };
    let marker = marker::read_pdf_marker(&staged.private_pdf)?;
    let projection =
        marker::parse_marker_with_normalization(&marker.contents)?.projection;
    let parent = book.final_parent_route();
    // A crash after this hint rewrites the private PDF. Retry must accept
    // the original or destination residence while validating every other
    // staged marker field.
    let actual_parent = projection
        .get(FIELD_PARENT)
        .and_then(MarkerValue::as_string);
    let matches_staged_parent =
        match (actual_parent, staged.marker.parent.as_deref()) {
            (None, None) => true,
            (Some(actual), Some(expected)) => {
                normalize_route(actual) == normalize_route(expected)
            }
            _ => false,
        };
    let matches_final_parent = actual_parent.is_some_and(|actual| {
        normalize_route(actual) == normalize_route(parent)
    });
    if !matches_staged_parent && !matches_final_parent {
        return Err(CommandError::new(
            "staged PDF parent does not match the selected or promoted parent",
        ));
    }
    let mut expected = staged.marker.clone();
    expected.parent = actual_parent.map(str::to_string);
    ensure_marker_matches(&projection, &expected)?;

    let parent_projection =
        super::super::projection::marker_projection_with_parent_hint(
            &projection,
            parent,
        );
    let rendered = marker::render_marker(&parent_projection)?;
    if rendered != marker.contents {
        marker::write_pdf_marker(
            &staged.private_pdf,
            marker.annotation_id,
            &rendered,
        )?;
    }
    staged.marker.parent = Some(parent.to_string());
    Ok(())
}

fn overwrite_inside_accessor(
    config: &Config,
    locked: &OverwritePreflight,
    request: &OverwriteRequest,
    staged: &StagedOverwrite,
    child_env: &ob::ChildEnv,
    base_head: &str,
    subject: String,
    manifest: &BTreeSet<PathBuf>,
    mut pdf_move: Option<&mut MoveContext<'_>>,
) -> Result<OverwriteResult, CommandError> {
    // Coordination asks an open Highlights document to save before
    // the first vault mutation. Re-plan inside the accessor so a
    // presenter save cannot be overwritten as if it were our write.
    if !matches!(preimages_match(config, locked), Ok(true)) {
        return Err(if locked.annotated.is_some() {
            coordinated_preimage_error(config, locked)
        } else {
            CommandError::new(
                "an overwrite input changed during file coordination; no files were written; retry the overwrite",
            )
            .with_code("preimage_changed")
        });
    }
    let current =
        super::prepare(config, &locked.member, request, &locked.planned_date)
            .map_err(|refusal| refusal.command_error())?;
    if !same_locked_preflight(locked, &current) {
        if locked.annotated.is_some() {
            return Err(coordinated_preimage_error(config, locked));
        }
        return Err(CommandError::new(
            "overwrite target changed during PDF coordination; no files were written",
        )
        .with_code("preimage_changed"));
    }

    let mut intent = recovery::OverwriteIntent::for_transaction(
        config,
        &locked.member.stem,
        &locked.ref_type,
        base_head,
        subject.clone(),
        &locked.bundle_preimages,
        &annotated_history_paths(locked),
    )?;
    let writes = transaction_created_writes(locked, staged)?;
    if locked.annotated.is_some() {
        intent = intent
            .with_annotated_moves(annotated_moves(locked, staged)?, Vec::new());
    }
    intent.writes = writes;
    if let Err(error) = recovery::save_intent(config, &intent) {
        let rollback = recovery::rollback_transaction(
            config,
            child_env,
            &intent,
            pdf_move.as_deref_mut(),
        );
        return Err(CommandError::new(format!(
            "could not persist overwrite intent: {error}{}",
            rollback_suffix(rollback)
        ))
        .with_human_code("verify_failed"));
    }
    #[cfg(test)]
    if let Err(error) = trip(OverwriteFailpoint::AfterIntentPersistence) {
        let rollback = recovery::rollback_transaction(
            config,
            child_env,
            &intent,
            pdf_move.as_deref_mut(),
        );
        return Err(CommandError::new(format!(
            "{error}{}",
            rollback_suffix(rollback)
        ))
        .with_human_code("verify_failed"));
    }

    let applied = apply_and_verify(
        config,
        locked,
        request,
        staged,
        manifest,
        pdf_move.as_deref_mut(),
    );
    #[cfg(test)]
    let applied = if applied.is_ok()
        && failpoint_is(OverwriteFailpoint::LateHistorySaveBeforeRollback)
    {
        mutate_older_archive_for_test(config, locked).and_then(|()| {
            Err(CommandError::new(
                "injected failpoint LateHistorySaveBeforeRollback",
            ))
        })
    } else {
        applied
    };
    #[cfg(test)]
    if applied.is_ok()
        && failpoint_is(OverwriteFailpoint::CrashAfterLateHistorySave)
    {
        mutate_older_archive_for_test(config, locked)?;
        return Err(CommandError::new(
            "injected crash after a late save to an older archive",
        )
        .with_code("injected_crash"));
    }
    #[cfg(test)]
    if failpoint_is(OverwriteFailpoint::CrashWithoutRollback) && applied.is_ok()
    {
        return Err(CommandError::new(
            "injected crash after applying the overwrite",
        )
        .with_code("injected_crash"));
    }
    let (task_mark, mut recap_warnings) = match applied {
        Ok(applied) => (applied.task_mark, applied.warnings),
        Err(error) => {
            let rollback = recovery::rollback_transaction(
                config,
                child_env,
                &intent,
                pdf_move.as_deref_mut(),
            );
            return Err(CommandError::new(format!(
                "{error}{}",
                rollback_suffix(rollback)
            ))
            .with_human_code("verify_failed"));
        }
    };
    if let Some(book) = &locked.book {
        recap_warnings.extend(book.warnings.iter().cloned());
    }

    let paths =
        match manifest_commit_paths(&config.bob_dir, child_env, manifest) {
            Ok(paths) => paths,
            Err(error) => {
                let rollback = recovery::rollback_transaction(
                    config,
                    child_env,
                    &intent,
                    pdf_move.as_deref_mut(),
                );
                return Err(CommandError::new(format!(
                    "could not build scoped overwrite commit paths: {error}{}",
                    rollback_suffix(rollback)
                ))
                .with_human_code("verify_failed"));
            }
        };
    if paths.is_empty() {
        let rollback = recovery::rollback_transaction(
            config,
            child_env,
            &intent,
            pdf_move.as_deref_mut(),
        );
        return Err(CommandError::new(format!(
            "verified overwrite produced no scoped Git paths{}",
            rollback_suffix(rollback)
        ))
        .with_human_code("verify_failed"));
    }
    #[cfg(test)]
    if let Err(error) = trip(OverwriteFailpoint::BeforeCommit) {
        let rollback = recovery::rollback_transaction(
            config,
            child_env,
            &intent,
            pdf_move.as_deref_mut(),
        );
        return Err(CommandError::new(format!(
            "{error}{}",
            rollback_suffix(rollback)
        ))
        .with_human_code("verify_failed"));
    }
    let commit_result = {
        let result =
            ob::commit_paths(&config.bob_dir, child_env, &subject, &paths);
        #[cfg(test)]
        if failpoint_is(OverwriteFailpoint::CommitReportedAsError)
            && matches!(result, Ok(Some(_)))
        {
            Err("injected commit reporting error".to_string())
        } else {
            result
        }
        #[cfg(not(test))]
        {
            result
        }
    };
    let sha = match commit_result {
        Ok(Some(sha)) => sha,
        Ok(None) => {
            let rollback = recovery::rollback_transaction(
                config,
                child_env,
                &intent,
                pdf_move.as_deref_mut(),
            );
            return Err(CommandError::new(format!(
                "verified overwrite produced no scoped Git commit{}",
                rollback_suffix(rollback)
            ))
            .with_human_code("verify_failed"));
        }
        Err(error) => {
            if let Some((sha, committed_subject)) =
                reference_mutation::committed_despite_error(
                    &config.bob_dir,
                    child_env,
                    Some(base_head),
                    &subject,
                )
                && committed_subject == subject
            {
                sha
            } else {
                let rollback = recovery::rollback_transaction(
                    config, child_env, &intent, pdf_move,
                );
                return Err(CommandError::new(format!(
                    "Git commit failed: {error}{}",
                    rollback_suffix(rollback)
                ))
                .with_human_code("verify_failed"));
            }
        }
    };

    if !prove_commit(&config.bob_dir, child_env, base_head, &sha, &subject) {
        return Err(CommandError::new(format!(
            "overwrite commit could not be proved; left its intent in place for recovery (HEAD is {sha})"
        ))
        .with_code("commit_unverified"));
    }
    // A crash before this update is still recoverable from the exact
    // HEAD commit subject; storing the SHA makes proof unambiguous.
    let mut push_pending = intent.record_expected_head(config, &sha).is_err();
    if recovery::clear_intent(config).is_err() {
        push_pending = true;
    }

    Ok(OverwriteResult {
        note: locked.note_path.clone(),
        pdf: locked.pdf_path.clone(),
        archive: archive_path(locked).map(str::to_string),
        task_path: locked.book.as_ref().map_or_else(
            || locked.task.path.clone(),
            |book| reference_mutation::vault_path(&book.destination_path),
        ),
        task_block_id: locked.book.as_ref().map_or_else(
            || locked.task.block_id.clone(),
            |_| Some("prj".into()),
        ),
        task_mark,
        task_status: request
            .explicit_status
            .clone()
            .unwrap_or_else(|| locked.status.clone()),
        highlights: locked.member.highlights.unwrap_or(0),
        commit_sha: sha,
        push_pending,
        warnings: recap_warnings,
    })
}

fn overwrite_subject(
    request: &OverwriteRequest,
    ref_type: &str,
    stem: &str,
) -> String {
    let producer = request
        .producer
        .as_deref()
        .unwrap_or(DEFAULT_OVERWRITE_PRODUCER);
    format!("{producer}: overwrite {ref_type}/{stem}")
}

fn same_locked_preflight(
    expected: &OverwritePreflight,
    current: &OverwritePreflight,
) -> bool {
    expected.bundle_sha256 == current.bundle_sha256
        && expected.task == current.task
        && expected.member.path == current.member.path
        && expected.member.stem == current.member.stem
        && expected.member.reading == current.member.reading
        && expected.note_path == current.note_path
        && expected.pdf_path == current.pdf_path
        && expected.ref_type == current.ref_type
        && expected.frozen_note == current.frozen_note
        && expected.annotated == current.annotated
        && expected.status == current.status
        && expected.audio_path == current.audio_path
        && expected.book == current.book
}

fn transaction_manifest(plan: &OverwritePreflight) -> BTreeSet<PathBuf> {
    let mut paths = plan
        .bundle_preimages
        .iter()
        .map(|preimage| PathBuf::from(&preimage.path))
        .collect::<BTreeSet<_>>();
    if let Some(annotated) = &plan.annotated {
        paths.insert(PathBuf::from(&annotated.bundle.note_path));
        paths.insert(PathBuf::from(&annotated.bundle.annotated_pdf_path));
        paths.insert(PathBuf::from(&annotated.bundle.assets_path));
        paths.extend(annotated.asset_map.values().cloned());
    }
    if let Some(book) = &plan.book {
        paths.extend(book.touched_paths.iter().cloned());
        paths.extend(book.created_paths.iter().cloned());
    }
    paths
}

fn preimages_match(
    config: &Config,
    plan: &OverwritePreflight,
) -> Result<bool, CommandError> {
    let paths = plan
        .bundle_preimages
        .iter()
        .map(|preimage| PathBuf::from(&preimage.path))
        .collect::<BTreeSet<_>>();
    let current =
        super::collect_preimages(config, &paths).map_err(|error| {
            CommandError::new(format!(
                "could not recheck overwrite preimages: {error}"
            ))
        })?;
    Ok(current == plan.bundle_preimages)
}

fn coordinated_preimage_error(
    config: &Config,
    plan: &OverwritePreflight,
) -> CommandError {
    let marker_changed = plan.annotated.as_ref().is_some_and(|annotated| {
        super::super::marker::read_pdf_marker(
            &config.bob_dir.join(&plan.pdf_path),
        )
        .is_ok_and(|marker| {
            super::sha256(marker.contents.as_bytes())
                != annotated.live_marker_sha256
        })
    });
    if marker_changed {
        CommandError::new(
            "marker changed in Highlights during overwrite; no files were written; close it in Highlights and retry",
        )
        .with_code("marker_changed")
    } else {
        CommandError::new(
            "Highlights or another writer changed a planned PDF, sidecar, note, or link while the overwrite waited; no files were written. Run bob ref scan -w to commit the save, then retry the overwrite",
        )
        .with_code("preimage_changed")
    }
}

fn annotated_moves(
    plan: &OverwritePreflight,
    staged: &StagedOverwrite,
) -> Result<Vec<recovery::PendingMove>, CommandError> {
    let annotated = plan
        .annotated
        .as_ref()
        .expect("annotated move requested only for annotated plans");
    let pdf_hash = plan
        .bundle_preimages
        .iter()
        .find(|preimage| preimage.path == plan.pdf_path)
        .and_then(|preimage| preimage.sha256.as_deref())
        .ok_or_else(|| {
            CommandError::new("annotated PDF preimage is missing")
        })?;
    let replacement_hash = hash_file(&staged.private_pdf)?;
    let mut moves = vec![recovery::pdf_move_for_archive(
        &annotated.bundle,
        &plan.pdf_path,
        pdf_hash,
        Some(&replacement_hash),
    )];
    if let Some(live_assets) = &annotated.live_assets_path {
        moves.push(recovery::assets_move_for_archive(
            &annotated.bundle,
            live_assets,
            annotated.asset_manifest.clone(),
        ));
    }
    Ok(moves)
}

fn annotated_history_paths(plan: &OverwritePreflight) -> BTreeSet<String> {
    let Some(annotated) = &plan.annotated else {
        return BTreeSet::new();
    };
    let mut paths = BTreeSet::new();
    for record in &annotated.history {
        paths.insert(record.note_path.clone());
        if let Some(pdf) = &record.annotated_pdf {
            paths.insert(pdf.path.clone());
        }
        if let Some(assets) = &record.assets_path {
            paths.insert(assets.clone());
        }
    }
    paths
}

#[cfg(test)]
fn mutate_older_archive_for_test(
    config: &Config,
    plan: &OverwritePreflight,
) -> Result<(), CommandError> {
    let path = plan
        .annotated
        .as_ref()
        .and_then(|annotated| annotated.history.first())
        .and_then(|record| record.annotated_pdf.as_ref())
        .map(|pdf| pdf.path.as_str())
        .ok_or_else(|| {
            CommandError::new("test fixture has no older annotated archive")
        })?;
    let absolute = config.bob_dir.join(path);
    let mut bytes = fs::read(&absolute).map_err(|error| {
        CommandError::new(format!("read older archive for test: {error}"))
    })?;
    bytes.extend_from_slice(b"\nlate older archive save\n");
    fs::write(&absolute, bytes).map_err(|error| {
        CommandError::new(format!("write older archive for test: {error}"))
    })
}

fn staged_created_writes(
    plan: &OverwritePreflight,
    staged: &StagedOverwrite,
) -> Result<Vec<recovery::PendingWrite>, CommandError> {
    let mut writes = Vec::new();
    if let Some(annotated) = &plan.annotated {
        writes.push(recovery::PendingWrite {
            path: annotated.frozen.path.clone(),
            sha256: super::sha256(annotated.frozen.contents.as_bytes()),
        });
    }
    if let Some(audio) = &staged.audio
        && plan
            .bundle_preimages
            .iter()
            .find(|preimage| preimage.path == audio.destination)
            .is_some_and(|preimage| preimage.sha256.is_none())
    {
        let hash = hash_file(&audio.private_path)?;
        writes.push(recovery::PendingWrite {
            path: audio.destination.clone(),
            sha256: hash,
        });
    }
    if let Some(store) = &staged.source_store {
        for (relative, scratch) in [
            (
                store.planned.source_rel.as_str(),
                store.scratch_source.as_path(),
            ),
            (
                store.planned.code_rel.as_str(),
                store.scratch_code.as_path(),
            ),
        ] {
            let created = plan.bundle_preimages.iter().any(|preimage| {
                preimage.path == relative && preimage.sha256.is_none()
            });
            if created {
                writes.push(recovery::PendingWrite {
                    path: relative.to_string(),
                    sha256: hash_file(scratch)?,
                });
            }
        }
        if let (Some(relative), Some(scratch)) = (
            store.planned.audible_rel.as_deref(),
            store.scratch_audible.as_deref(),
        ) {
            let created = plan.bundle_preimages.iter().any(|preimage| {
                preimage.path == relative && preimage.sha256.is_none()
            });
            if created {
                writes.push(recovery::PendingWrite {
                    path: relative.to_string(),
                    sha256: hash_file(scratch)?,
                });
            }
        }
        if let (Some(relative), Some(scratch)) = (
            store.planned.video_rel.as_deref(),
            store.scratch_video.as_deref(),
        ) {
            let created = plan.bundle_preimages.iter().any(|preimage| {
                preimage.path == relative && preimage.sha256.is_none()
            });
            if created {
                writes.push(recovery::PendingWrite {
                    path: relative.to_string(),
                    sha256: hash_file(scratch)?,
                });
            }
        }
        if let Some(carry) = &store.carried {
            for file in &carry.files {
                let relative =
                    file.relative.to_string_lossy().replace('\\', "/");
                let created = plan.bundle_preimages.iter().any(|preimage| {
                    preimage.path == relative && preimage.sha256.is_none()
                });
                if created {
                    let Some(scratch) = file.staged.as_deref() else {
                        return Err(CommandError::new(format!(
                            "new carried destination has no staged bytes: {relative}"
                        )));
                    };
                    writes.push(recovery::PendingWrite {
                        path: relative,
                        sha256: hash_file(scratch)?,
                    });
                }
            }
        }
    }
    Ok(writes)
}

fn book_created_writes(
    plan: &OverwritePreflight,
) -> Result<Vec<recovery::PendingWrite>, CommandError> {
    let Some(book) = &plan.book else {
        return Ok(Vec::new());
    };
    let mut writes = Vec::new();
    for path in &book.created_paths {
        let relative = path.to_string_lossy().replace('\\', "/");
        let preimage = plan
            .bundle_preimages
            .iter()
            .find(|preimage| preimage.path == relative)
            .ok_or_else(|| {
                CommandError::new(format!(
                    "book promotion creation was not preflighted: {relative}"
                ))
            })?;
        if preimage.sha256.is_some() {
            continue;
        }
        let bytes = if path == &book.destination_path {
            book.postimages.get(path).map(String::as_bytes).ok_or_else(
                || {
                    CommandError::new(format!(
                        "book promotion is missing project bytes for {relative}"
                    ))
                },
            )?
        } else if path == &book.chapters_path {
            book.chapters_bytes.as_deref().ok_or_else(|| {
                CommandError::new(format!(
                    "book promotion is missing chapter bytes for {relative}"
                ))
            })?
        } else {
            return Err(CommandError::new(format!(
                "book promotion has an unsupported created path: {relative}"
            )));
        };
        writes.push(recovery::PendingWrite {
            path: relative,
            sha256: super::sha256(bytes),
        });
    }
    Ok(writes)
}

fn transaction_created_writes(
    plan: &OverwritePreflight,
    staged: &StagedOverwrite,
) -> Result<Vec<recovery::PendingWrite>, CommandError> {
    let mut by_path = BTreeMap::new();
    for write in staged_created_writes(plan, staged)?
        .into_iter()
        .chain(book_created_writes(plan)?)
    {
        if let Some(existing) =
            by_path.insert(write.path.clone(), write.sha256.clone())
            && existing != write.sha256
        {
            return Err(CommandError::new(format!(
                "conflicting ownership hashes for created overwrite path {}",
                write.path
            )));
        }
    }
    if let Some(archive) = archive_note(plan)
        && plan
            .bundle_preimages
            .iter()
            .find(|preimage| preimage.path == archive.path)
            .is_some_and(|preimage| preimage.sha256.is_none())
    {
        let hash = super::sha256(archive.contents.as_bytes());
        if let Some(existing) =
            by_path.insert(archive.path.clone(), hash.clone())
            && existing != hash
        {
            return Err(CommandError::new(format!(
                "conflicting ownership hashes for created overwrite path {}",
                archive.path
            )));
        }
    }
    Ok(by_path
        .into_iter()
        .map(|(path, sha256)| recovery::PendingWrite { path, sha256 })
        .collect())
}

fn hash_file(path: &Path) -> Result<String, CommandError> {
    let bytes = fs::read(path).map_err(|error| {
        CommandError::new(format!(
            "could not read {} for SHA-256: {error}",
            path.display()
        ))
    })?;
    Ok(super::sha256(&bytes))
}

fn archive_path(plan: &OverwritePreflight) -> Option<&str> {
    plan.annotated
        .as_ref()
        .map(|annotated| annotated.frozen.path.as_str())
        .or_else(|| {
            plan.frozen_note
                .as_ref()
                .map(|archive| archive.path.as_str())
        })
}

fn archive_note(plan: &OverwritePreflight) -> Option<&super::FrozenNote> {
    plan.annotated
        .as_ref()
        .map(|annotated| &annotated.frozen)
        .or(plan.frozen_note.as_ref())
}

/// The link plan has already been rendered from the exact preflight bytes.
/// Exclude the live note, which is replaced by the new capture skeleton and
/// whose self-links are rewritten in the frozen archive body.
fn planned_inbound_writes(
    plan: &OverwritePreflight,
) -> BTreeMap<String, String> {
    let Some(annotated) = &plan.annotated else {
        return BTreeMap::new();
    };
    annotated
        .inbound
        .files
        .iter()
        .filter(|file| {
            reference_mutation::vault_path(&file.path) != plan.note_path
        })
        .map(|file| {
            (
                reference_mutation::vault_path(&file.path),
                file.contents.clone(),
            )
        })
        .collect()
}

/// Apply the reading-task edit on top of any planned inbound link rewrites
/// to the same Markdown file. The file preimage was checked before intent
/// persistence, and link rewrites preserve line count, so its row remains
/// addressable by its original block ID or line index.
fn replace_task_subtree_after_links(
    contents: &str,
    plan: &OverwritePreflight,
    replacement: &str,
) -> Result<String, CommandError> {
    let mut lines = contents.split_inclusive('\n').collect::<Vec<_>>();
    let line_index = task_line_index(&lines, plan)?;
    let end = task_subtree_end(&lines, line_index);
    lines.splice(
        line_index..end,
        replacement.split_inclusive('\n').collect::<Vec<_>>(),
    );
    Ok(lines.concat())
}

fn task_subtree_from_contents(
    contents: &str,
    plan: &OverwritePreflight,
) -> Result<String, CommandError> {
    let lines = contents.split_inclusive('\n').collect::<Vec<_>>();
    let start = task_line_index(&lines, plan)?;
    let end = task_subtree_end(&lines, start);
    Ok(lines[start..end].concat())
}

fn task_line_index(
    lines: &[&str],
    plan: &OverwritePreflight,
) -> Result<usize, CommandError> {
    if let Some(block_id) = plan.task.block_id.as_deref() {
        if lines
            .get(plan.task.line_index)
            .is_some_and(|line| line_has_exact_block_id(line, block_id))
        {
            return Ok(plan.task.line_index);
        }
        return lines
            .iter()
            .position(|line| line_has_exact_block_id(line, block_id))
            .ok_or_else(|| {
                CommandError::new(
                    "could not locate the preserved reading task after inbound link planning",
                )
            });
    }
    (plan.task.line_index < lines.len())
        .then_some(plan.task.line_index)
        .ok_or_else(|| {
            CommandError::new(
                "could not locate the preserved reading task after inbound link planning",
            )
        })
}

fn line_has_exact_block_id(line: &str, expected: &str) -> bool {
    crate::native::collect_done::trailing_block_id_in_line(line).as_deref()
        == Some(expected)
}

fn rollback_suffix(result: Result<(), CommandError>) -> String {
    match result {
        Ok(()) => "; rolled back the staged overwrite".to_string(),
        Err(error) => format!(
            "; rollback failed and the overwrite intent remains: {error}"
        ),
    }
}

fn prove_commit(
    vault: &Path,
    child_env: &ob::ChildEnv,
    base_head: &str,
    commit: &str,
    expected_subject: &str,
) -> bool {
    let subject = ob::git_command(vault, child_env)
        .args(["log", "-1", "--format=%s", commit])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| {
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        });
    if subject.as_deref() != Some(expected_subject) {
        return false;
    }
    let Some(head) = reference_mutation::git_head(vault, child_env).ok() else {
        return false;
    };
    head != base_head
        && ob::git_command(vault, child_env)
            .args(["merge-base", "--is-ancestor", commit, &head])
            .output()
            .is_ok_and(|output| output.status.success())
}

fn manifest_commit_paths(
    vault: &Path,
    child_env: &ob::ChildEnv,
    manifest: &BTreeSet<PathBuf>,
) -> Result<Vec<PathBuf>, CommandError> {
    let mut paths = Vec::new();
    for relative in manifest {
        let absolute = vault.join(relative);
        match fs::symlink_metadata(&absolute) {
            Ok(metadata) if metadata.is_file() => {
                if source_store::is_store_code_json(relative)
                    && source_store::code_catalog_ignored(
                        vault,
                        relative.parent().unwrap_or(relative),
                    )
                {
                    // Keep `code.json` on disk and omit it from the commit
                    // so `git add` cannot fail on an ignored catalog.
                    continue;
                }
                paths.push(relative.clone());
            }
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                return Err(CommandError::new(format!(
                    "unsupported overwrite path type: {}",
                    relative.display()
                )));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let tracked = ob::git_command_literal(vault, child_env)
                    .args(["ls-files", "--error-unmatch", "--"])
                    .arg(relative)
                    .output()
                    .map_err(|error| {
                        CommandError::new(format!(
                            "could not inspect scoped Git path: {error}"
                        ))
                    })?;
                if tracked.status.success() {
                    paths.push(relative.clone());
                }
            }
            Err(error) => {
                return Err(CommandError::new(format!(
                    "could not inspect overwrite path {}: {error}",
                    relative.display()
                )));
            }
        }
    }
    paths.sort();
    paths.dedup();
    Ok(paths)
}

fn validate_staged_files(
    config: &Config,
    staged: &StagedOverwrite,
) -> Result<(), CommandError> {
    let vault = fs::canonicalize(&config.bob_dir).map_err(|error| {
        CommandError::new(format!("could not resolve Bob vault: {error}"))
    })?;
    let store_files: Vec<(&str, &Path)> = staged
        .source_store
        .as_ref()
        .map(|store| {
            let mut files = vec![
                ("source.md", store.scratch_source.as_path()),
                ("code.json", store.scratch_code.as_path()),
            ];
            if let Some(snapshot) = store.scratch_audible.as_deref() {
                files.push(("audible.json", snapshot));
            }
            if let Some(snapshot) = store.scratch_video.as_deref() {
                files.push(("video.json", snapshot));
            }
            if let Some(carry) = &store.carried {
                files.extend(carry.files.iter().filter_map(|file| {
                    file.staged.as_deref().map(|path| ("carried file", path))
                }));
            }
            files
        })
        .unwrap_or_default();
    for (label, path) in std::iter::once(("PDF", staged.private_pdf.as_path()))
        .chain(
            staged
                .audio
                .iter()
                .map(|audio| ("audio", audio.private_path.as_path())),
        )
        .chain(store_files)
    {
        let metadata = fs::symlink_metadata(path).map_err(|error| {
            CommandError::new(format!(
                "could not read staged {label} {}: {error}",
                path.display()
            ))
        })?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(CommandError::new(format!(
                "staged {label} is not a regular file: {}",
                path.display()
            )));
        }
        let canonical = fs::canonicalize(path).map_err(|error| {
            CommandError::new(format!(
                "could not resolve staged {label}: {error}"
            ))
        })?;
        if canonical.starts_with(&vault) {
            return Err(CommandError::new(format!(
                "staged {label} must stay outside the Bob vault until publication"
            )));
        }
    }
    Ok(())
}

fn validate_staged_metadata(
    initial: &OverwritePreflight,
    request: &OverwriteRequest,
    staged: &StagedOverwrite,
) -> Result<(), CommandError> {
    if staged.marker.id != initial.member.stem {
        return Err(CommandError::new(format!(
            "staged PDF identity {} does not match selected reference {}",
            staged.marker.id, initial.member.stem
        )));
    }
    if staged.marker.title.trim().is_empty() {
        return Err(CommandError::new("staged PDF has an empty title"));
    }
    if let Some(title) = &request.explicit_title
        && staged.marker.title != *title
    {
        return Err(CommandError::new(
            "staged PDF title does not match the explicit overwrite title",
        ));
    }
    let expected_parent = request
        .resolved_parent
        .as_deref()
        .or(initial.parent.as_deref());
    if expected_parent.is_some_and(|parent| {
        staged.marker.parent.as_deref().is_none_or(|staged_parent| {
            let staged_route = normalize_route(staged_parent);
            normalize_route(parent) != staged_route
                && initial.book.as_ref().is_none_or(|book| {
                    normalize_route(book.final_parent_route()) != staged_route
                })
        })
    }) {
        return Err(CommandError::new(
            "staged PDF parent does not match the selected reference parent",
        ));
    }
    if let Some(status) = &request.explicit_status
        && status != "blocked"
        && staged.marker.status != marker_status_for_request(status)?
    {
        return Err(CommandError::new(
            "staged PDF status does not match the explicit overwrite status",
        ));
    }
    if request.explicit_status.is_none() {
        let status_matches = match initial.status.as_str() {
            "blocked" => matches!(
                staged.marker.status.as_str(),
                "ready" | "next" | "wip"
            ),
            status => status == staged.marker.status,
        };
        if !status_matches {
            return Err(CommandError::new(
                "staged PDF status would change the selected reading task",
            ));
        }
    }
    if staged.marker.captured.as_deref().is_none_or(str::is_empty) {
        return Err(CommandError::new(
            "staged PDF is missing the refreshed captured date",
        ));
    }
    Ok(())
}

fn ensure_staged_audio_is_preflighted(
    request: &OverwriteRequest,
    plan: &OverwritePreflight,
    staged: &StagedOverwrite,
) -> Result<(), CommandError> {
    match (&staged.audio, &request.replacement_audio_path) {
        (None, _) => Ok(()),
        (Some(audio), Some(expected))
            if &audio.destination == expected
                && plan
                    .bundle_preimages
                    .iter()
                    .any(|preimage| preimage.path == audio.destination) =>
        {
            Ok(())
        }
        (Some(_), _) => Err(CommandError::new(
            "replacement audio destination was not included in overwrite preflight",
        )),
    }
}

fn ensure_staged_store_is_preflighted(
    request: &OverwriteRequest,
    plan: &OverwritePreflight,
    staged: &StagedOverwrite,
) -> Result<(), CommandError> {
    let Some(store) = &staged.source_store else {
        return Ok(());
    };
    let Some(planned) = &request.planned_source_store else {
        return Err(CommandError::new(
            "staged source store was not included in overwrite preflight",
        ));
    };
    if planned.source_rel != store.planned.source_rel
        || planned.code_rel != store.planned.code_rel
        || planned.audible_rel != store.planned.audible_rel
        || planned.video_rel != store.planned.video_rel
        || planned.carried_rel_paths != store.planned.carried_rel_paths
    {
        return Err(CommandError::new(
            "staged source store does not match the overwrite preflight",
        ));
    }
    let source_ok = plan
        .bundle_preimages
        .iter()
        .any(|preimage| preimage.path == store.planned.source_rel);
    let code_ok = plan
        .bundle_preimages
        .iter()
        .any(|preimage| preimage.path == store.planned.code_rel);
    let audible_ok = match &store.planned.audible_rel {
        Some(path) => plan
            .bundle_preimages
            .iter()
            .any(|preimage| preimage.path == *path),
        None => store.scratch_audible.is_none(),
    };
    let video_ok = match &store.planned.video_rel {
        Some(path) => plan
            .bundle_preimages
            .iter()
            .any(|preimage| preimage.path == *path),
        None => store.scratch_video.is_none(),
    };
    let carried_ok = store.planned.carried_rel_paths.iter().all(|path| {
        plan.bundle_preimages
            .iter()
            .any(|preimage| preimage.path == path.to_string_lossy())
    });
    if source_ok && code_ok && audible_ok && video_ok && carried_ok {
        Ok(())
    } else {
        Err(CommandError::new(
            "staged source store destination was not included in overwrite preflight",
        ))
    }
}

struct AppliedOverwrite {
    task_mark: char,
    warnings: Vec<String>,
}

fn apply_and_verify(
    config: &Config,
    plan: &OverwritePreflight,
    request: &OverwriteRequest,
    staged: &StagedOverwrite,
    manifest: &BTreeSet<PathBuf>,
    pdf_move: Option<&mut MoveContext<'_>>,
) -> Result<AppliedOverwrite, CommandError> {
    let pdf = config.bob_dir.join(&plan.pdf_path);
    let note_path = config.bob_dir.join(&plan.note_path);
    let old_note = fs::read_to_string(&note_path).map_err(|error| {
        CommandError::new(format!(
            "could not read selected reference note: {error}"
        ))
    })?;
    let original_task_file = fs::read(config.bob_dir.join(&plan.task.path))
        .map_err(|error| {
            CommandError::new(format!("could not read selected task: {error}"))
        })?;
    if hex::encode(Sha256::digest(&original_task_file)) != plan.task.file_sha256
    {
        return Err(CommandError::new(
            "selected reading task changed after locked preflight",
        ));
    }

    let marker = marker::read_pdf_marker(&staged.private_pdf)?;
    let mut projection =
        marker::parse_marker_with_normalization(&marker.contents)?.projection;
    ensure_marker_matches(&projection, &staged.marker)?;
    apply_final_projection(plan, request, staged, &mut projection)?;

    let expected_mark = request
        .explicit_status
        .as_deref()
        .map(status_to_mark)
        .transpose()?
        .unwrap_or(plan.task.mark);
    let mut rewritten_files = planned_inbound_writes(plan);
    if let Some(book) = &plan.book {
        for (path, contents) in &book.postimages {
            if path != &book.reference_path {
                rewritten_files.insert(
                    reference_mutation::vault_path(path),
                    contents.clone(),
                );
            }
        }
    }
    let expected_subtree = if let Some(book) = &plan.book {
        book.expected_subtree.clone()
    } else {
        let task_subtree_before_gesture = if plan.task.path != plan.note_path {
            let task_contents = rewritten_files
                .get(&plan.task.path)
                .cloned()
                .unwrap_or_else(|| {
                    String::from_utf8(original_task_file.clone())
                        .expect("preflighted task Markdown is UTF-8")
                });
            task_subtree_from_contents(&task_contents, plan)?
        } else {
            plan.task.subtree.clone()
        };
        rewrite_task_subtree(
            &task_subtree_before_gesture,
            &plan.note_path,
            &plan.pdf_path,
            &staged.marker.title,
            expected_mark,
            request.explicit_status.is_some(),
            staged.marker.title != plan.title,
        )?
    };

    let mut all_paths = BTreeSet::new();
    for path in [&plan.note_path, &plan.pdf_path, &plan.task.path] {
        all_paths.insert(PathBuf::from(path));
    }
    if let Some(book) = &plan.book {
        all_paths.extend(book.touched_paths.iter().cloned());
        all_paths.extend(book.created_paths.iter().cloned());
    }
    if let Some(audio) = &staged.audio {
        all_paths.insert(PathBuf::from(&audio.destination));
    }
    if let Some(store) = &staged.source_store {
        all_paths.insert(PathBuf::from(&store.planned.source_rel));
        all_paths.insert(PathBuf::from(&store.planned.code_rel));
        if let Some(path) = &store.planned.audible_rel {
            all_paths.insert(PathBuf::from(path));
        }
        if let Some(path) = &store.planned.video_rel {
            all_paths.insert(PathBuf::from(path));
        }
        all_paths.extend(store.planned.carried_rel_paths.iter().cloned());
    }
    if let Some(annotated) = &plan.annotated {
        all_paths.insert(PathBuf::from(&annotated.bundle.note_path));
        all_paths.insert(PathBuf::from(&annotated.bundle.annotated_pdf_path));
        all_paths.insert(PathBuf::from(&annotated.bundle.assets_path));
        all_paths.extend(annotated.asset_map.values().cloned());
        all_paths.extend(
            annotated.inbound.files.iter().map(|file| file.path.clone()),
        );
    }
    if !all_paths.is_subset(manifest) {
        return Err(CommandError::new(format!(
            "overwrite transaction predicted an unplanned write: {}",
            all_paths
                .difference(manifest)
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }

    if let Some(archive) = archive_note(plan) {
        ensure_vault_parent_is_safe(config, Path::new(&archive.path))?;
        write_new_file(
            &config.bob_dir.join(&archive.path),
            archive.contents.as_bytes(),
        )?;
    }
    #[cfg(test)]
    trip(OverwriteFailpoint::AfterFrozenNote)?;

    remove_old_sidecar(config, plan)?;
    #[cfg(test)]
    trip(OverwriteFailpoint::AfterSidecarRemoval)?;
    if plan.annotated.is_some() {
        let Some(scope) = pdf_move else {
            return Err(CommandError::new(
                "annotated overwrite is missing its coordinated PDF move scope",
            ));
        };
        move_annotated_bundle(config, plan, scope)?;
    }
    if let Some(store) = &staged.source_store {
        install_staged_carried_files(config, plan, store)?;
    }
    publish_audio(config, plan, staged)?;
    #[cfg(test)]
    trip(OverwriteFailpoint::AfterAudio)?;
    if plan.annotated.is_some() {
        publish_pdf_after_archive(config, plan, &staged.private_pdf)?;
    } else {
        write_expected_file(config, plan, &plan.pdf_path, &staged.private_pdf)?;
    }
    #[cfg(test)]
    trip(OverwriteFailpoint::AfterPdf)?;

    if let Some(store) = &staged.source_store {
        install_staged_source_store(config, plan, store)?;
    }

    let body = super::render_fresh_skeleton(
        config,
        &plan.note_path,
        &pdf,
        Path::new(&plan.pdf_path),
        &projection,
        &plan.task_view,
        &staged.marker.title,
        current_audio_absolute(config, plan, staged).as_deref(),
    );
    let body = if plan.book.is_none() && plan.task.path == plan.note_path {
        replace_inline_tracker(&body, &expected_subtree)?
    } else {
        body
    };
    let mut warnings = Vec::new();
    let body = if let Some(replacement) = request.meeting_recap.as_deref() {
        let old_body = super::super::split_frontmatter(&old_note)
            .map(|(_, body)| body)
            .unwrap_or_else(|| old_note.clone());
        let applied = crate::native::meetings::apply_overwrite_recap(
            &old_body,
            &body,
            replacement,
        )
        .map_err(|error| CommandError::new(error.to_string()))?;
        if let Some(warning) = applied.warning {
            warnings.push(warning);
        }
        applied.body
    } else {
        body
    };
    let mut note_contents = fresh_note_contents(
        &old_note,
        &body,
        archive_path(plan),
        &plan.planned_date,
        plan.highlights,
        staged
            .source_store
            .as_ref()
            .map(|store| store.planned.pointer.clone()),
        request.clear_source_markdown || staged.source_store.is_some(),
    )?;
    if let Some(book) = &plan.book {
        note_contents =
            super::book::apply_reference_projection(&note_contents, book)
                .map_err(CommandError::new)?;
        publish_book_project(config, plan, book, &mut rewritten_files)?;
        #[cfg(test)]
        trip(OverwriteFailpoint::AfterBookProject)?;
    }
    write_expected_bytes(
        config,
        plan,
        &plan.note_path,
        note_contents.as_bytes(),
    )?;
    #[cfg(test)]
    trip(OverwriteFailpoint::AfterNote)?;

    let mut expected_task_file = None;
    if plan.book.is_none() && plan.task.path != plan.note_path {
        let task_contents =
            rewritten_files.remove(&plan.task.path).unwrap_or_else(|| {
                String::from_utf8(original_task_file.clone())
                    .expect("preflighted task Markdown is UTF-8")
            });
        let updated = replace_task_subtree_after_links(
            &task_contents,
            plan,
            &expected_subtree,
        )?;
        expected_task_file = Some(updated.as_bytes().to_vec());
        rewritten_files.insert(plan.task.path.clone(), updated);
    }
    if let Some(book) = &plan.book {
        publish_book_parent(config, plan, book, &mut rewritten_files)?;
        #[cfg(test)]
        trip(OverwriteFailpoint::AfterBookParent)?;
    }
    for (relative, contents) in &rewritten_files {
        write_expected_bytes(config, plan, relative, contents.as_bytes())?;
    }
    #[cfg(test)]
    trip(OverwriteFailpoint::AfterTaskEdit)?;
    if plan.book.is_some() {
        #[cfg(test)]
        trip(OverwriteFailpoint::AfterBookRepairs)?;
        publish_book_chapters_store(config, plan)?;
        #[cfg(test)]
        trip(OverwriteFailpoint::AfterBookStore)?;
    }

    let sync_plan = sync::plan_single_pdf_sync(
        config,
        &pdf,
        SyncOptions {
            dry_run: false,
            write_pdf: false,
            prefer: None,
            ignore_unannotated_sidecar: false,
            book_birth: None,
            birth_minute: None,
        },
    )?;
    ensure_sync_writes_are_scoped(config, &sync_plan, manifest)?;
    if !matches!(
        sync_plan
            .reading_task_plan
            .as_ref()
            .map(|reading| &reading.action),
        Some(ReadingTaskAction::NoWrite)
    ) {
        return Err(CommandError::new(
            "replacement sync planned a reading-task change or birth",
        ));
    }
    match sync::write_single_pdf_sync_with_external_coordination(
        config, &sync_plan,
    )? {
        PdfSyncOutcome::Written(_) => {}
        PdfSyncOutcome::Held(hold) => {
            return Err(CommandError::new(hold.message))
        }
    }
    #[cfg(test)]
    trip(OverwriteFailpoint::AfterSyncWrite)?;

    let verification = sync::plan_single_pdf_sync(
        config,
        &pdf,
        SyncOptions {
            dry_run: true,
            write_pdf: false,
            prefer: None,
            ignore_unannotated_sidecar: false,
            book_birth: None,
            birth_minute: None,
        },
    )?;
    if verification.stable_note_action != "none"
        || verification.marker_write_needed
        || !matches!(
            verification
                .reading_task_plan
                .as_ref()
                .map(|reading| &reading.action),
            Some(ReadingTaskAction::NoWrite)
        )
    {
        return Err(CommandError::new(
            "second dry-run single-PDF sync was not a no-op",
        ));
    }

    verify_identity_and_links(config, plan, &staged.marker, &rewritten_files)?;
    if plan.book.is_some() {
        verify_book_promotion(config, plan, expected_mark)?;
    } else {
        verify_task_subtree(
            config,
            plan,
            &expected_subtree,
            expected_mark,
            &original_task_file,
            expected_task_file.as_deref(),
        )?;
    }
    #[cfg(test)]
    trip(OverwriteFailpoint::ForcedVerificationFailure)?;
    Ok(AppliedOverwrite {
        task_mark: expected_mark,
        warnings,
    })
}

fn apply_final_projection(
    plan: &OverwritePreflight,
    request: &OverwriteRequest,
    staged: &StagedOverwrite,
    projection: &mut Projection,
) -> Result<(), CommandError> {
    projection.insert(
        "title".to_string(),
        MarkerValue::String(staged.marker.title.clone()),
    );
    let planned_parent = plan
        .book
        .as_ref()
        .map(super::book::BookOverwriteOverlay::final_parent_route);
    if let Some(parent) = planned_parent
        .or(request.resolved_parent.as_deref())
        .or(staged.marker.parent.as_deref())
        .or(plan.parent.as_deref())
    {
        projection.insert(
            FIELD_PARENT.to_string(),
            MarkerValue::String(parent.to_string()),
        );
    }
    if let Some(status) = request.explicit_status.as_deref()
        && status != "blocked"
    {
        projection.insert(
            FIELD_STATUS.to_string(),
            MarkerValue::String(marker_status_for_request(status)?.to_string()),
        );
    }
    Ok(())
}

fn ensure_marker_matches(
    projection: &Projection,
    expected: &FinalMarkerMetadata,
) -> Result<(), CommandError> {
    let id = projection
        .get(FIELD_ID)
        .and_then(MarkerValue::as_string)
        .unwrap_or_default();
    let title = projection
        .get("title")
        .and_then(MarkerValue::as_string)
        .unwrap_or_default();
    let status = projection
        .get(FIELD_STATUS)
        .and_then(MarkerValue::as_string)
        .unwrap_or_default();
    let parent = projection
        .get(FIELD_PARENT)
        .and_then(MarkerValue::as_string);
    let captured = projection.get("captured").and_then(MarkerValue::as_string);
    if id != expected.id || title != expected.title || status != expected.status
    {
        return Err(CommandError::new(
            "staged PDF marker changed after the route validated its final metadata",
        ));
    }
    if expected.parent.as_deref().is_some_and(|expected_parent| {
        parent.is_none_or(|parent| {
            normalize_route(parent) != normalize_route(expected_parent)
        })
    }) {
        return Err(CommandError::new(
            "staged PDF parent does not match the selected reference parent",
        ));
    }
    if expected
        .captured
        .as_deref()
        .is_some_and(|expected_captured| captured != Some(expected_captured))
    {
        return Err(CommandError::new(
            "staged PDF capture date does not match its final marker metadata",
        ));
    }
    Ok(())
}

fn move_annotated_bundle(
    config: &Config,
    plan: &OverwritePreflight,
    pdf_move: &mut MoveContext<'_>,
) -> Result<(), CommandError> {
    let annotated = plan
        .annotated
        .as_ref()
        .expect("annotated bundle move requires an annotated plan");
    let pdf_preimage = plan
        .bundle_preimages
        .iter()
        .find(|preimage| preimage.path == plan.pdf_path)
        .ok_or_else(|| {
            CommandError::new("annotated PDF was not preflighted")
        })?;
    let pdf_hash = pdf_preimage
        .sha256
        .as_deref()
        .ok_or_else(|| CommandError::new("annotated PDF preimage is absent"))?;
    verify_expected_preimage(config, plan, &plan.pdf_path)?;
    let archive_pdf = &annotated.bundle.annotated_pdf_path;
    require_preflighted_absent(config, plan, archive_pdf)?;
    let source = config.bob_dir.join(&plan.pdf_path);
    let destination = config.bob_dir.join(archive_pdf);
    ensure_vault_parent_is_safe(config, Path::new(archive_pdf))?;
    let parent = destination.parent().unwrap_or(&config.bob_dir);
    ensure_same_filesystem(&source, parent)?;
    let before = fs::symlink_metadata(&source).map_err(|error| {
        CommandError::new(format!("could not inspect annotated PDF: {error}"))
    })?;
    pdf_move.move_forward().map_err(|error| {
        CommandError::new(format!(
            "could not rename annotated PDF into its archive without replacement: {error}"
        ))
    })?;
    if hash_file(&destination)? != pdf_hash {
        return Err(CommandError::new(
            "annotated PDF changed while it was being archived",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let after = fs::symlink_metadata(&destination).map_err(|error| {
            CommandError::new(format!("could not verify archived PDF: {error}"))
        })?;
        if before.dev() != after.dev() || before.ino() != after.ino() {
            return Err(CommandError::new(
                "annotated PDF archive did not preserve the original file object",
            ));
        }
    }

    #[cfg(test)]
    trip(OverwriteFailpoint::AfterArchivePdf)?;

    if let Some(live_assets) = &annotated.live_assets_path {
        let live_manifest =
            recovery::asset_manifest(&config.bob_dir, live_assets)
                .map_err(CommandError::new)?;
        if live_manifest != annotated.asset_manifest {
            return Err(CommandError::new(
                "annotated assets changed before their archive move",
            ));
        }
        let archive_assets = &annotated.bundle.assets_path;
        require_preflighted_absent(config, plan, archive_assets)?;
        let source = config.bob_dir.join(live_assets);
        let destination = config.bob_dir.join(archive_assets);
        ensure_vault_parent_is_safe(config, Path::new(archive_assets))?;
        let parent = destination.parent().unwrap_or(&config.bob_dir);
        ensure_same_filesystem(&source, parent)?;
        super::super::io::rename_no_replace(&source, &destination).map_err(
            |error| {
                CommandError::new(format!(
                    "could not rename annotated assets into their archive without replacement: {error}"
                ))
            },
        )?;
        let archived_manifest =
            recovery::asset_manifest(&config.bob_dir, archive_assets)
                .map_err(CommandError::new)?;
        if archived_manifest != annotated.asset_manifest {
            return Err(CommandError::new(
                "archived assets do not match the preflighted bundle",
            ));
        }
    }
    #[cfg(test)]
    trip(OverwriteFailpoint::AfterAssets)?;
    Ok(())
}

fn require_preflighted_absent(
    config: &Config,
    plan: &OverwritePreflight,
    relative: &str,
) -> Result<(), CommandError> {
    let expected_absent = plan
        .bundle_preimages
        .iter()
        .any(|preimage| preimage.path == relative && preimage.sha256.is_none());
    if !expected_absent {
        return Err(CommandError::new(format!(
            "archive destination was not preflighted as absent: {relative}"
        )));
    }
    match fs::symlink_metadata(config.bob_dir.join(relative)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(CommandError::new(format!(
            "could not inspect archive destination {relative}: {error}"
        ))),
        Ok(_) => Err(CommandError::new(format!(
            "archive destination appeared after preflight: {relative}"
        ))),
    }
}

fn ensure_vault_parent_is_safe(
    config: &Config,
    relative: &Path,
) -> Result<(), CommandError> {
    if relative.is_absolute()
        || relative.components().any(|component| {
            !matches!(component, std::path::Component::Normal(_))
        })
    {
        return Err(CommandError::new("archive path is not vault-relative"));
    }
    let parent = relative.parent().unwrap_or_else(|| Path::new(""));
    let mut current = config.bob_dir.clone();
    for component in parent.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(CommandError::new("archive parent path is unsafe"));
        };
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(CommandError::new(format!(
                    "archive parent contains a symlink: {}",
                    current.display()
                )));
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err(CommandError::new(format!(
                    "archive parent is not a directory: {}",
                    current.display()
                )));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(error) => {
                return Err(CommandError::new(format!(
                    "could not inspect archive parent {}: {error}",
                    current.display()
                )));
            }
        }
    }
    Ok(())
}

fn ensure_same_filesystem(
    source: &Path,
    destination_parent: &Path,
) -> Result<(), CommandError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let source_metadata =
            fs::symlink_metadata(source).map_err(|error| {
                CommandError::new(format!(
                    "could not inspect move source {}: {error}",
                    source.display()
                ))
            })?;
        let parent_metadata =
            fs::metadata(destination_parent).map_err(|error| {
                CommandError::new(format!(
                    "could not inspect archive filesystem {}: {error}",
                    destination_parent.display()
                ))
            })?;
        if source_metadata.dev() != parent_metadata.dev() {
            return Err(CommandError::new(format!(
                "cannot archive {} without copying because the archive is on another filesystem",
                source.display()
            )));
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (source, destination_parent);
        Err(CommandError::new(
            "cannot guarantee a same-filesystem annotated archive move on this platform",
        ))
    }
}

fn publish_pdf_after_archive(
    config: &Config,
    plan: &OverwritePreflight,
    staged: &Path,
) -> Result<(), CommandError> {
    let annotated = plan
        .annotated
        .as_ref()
        .expect("replacement publish requires an annotated plan");
    let destination = config.bob_dir.join(&plan.pdf_path);
    match fs::symlink_metadata(&destination) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(CommandError::new(format!(
                "could not inspect live PDF destination: {error}"
            )));
        }
        Ok(_) => {
            return Err(CommandError::new(
                "live PDF destination was recreated before replacement publication",
            ));
        }
    }
    let pdf_archive = config.bob_dir.join(&annotated.bundle.annotated_pdf_path);
    let expected_old = plan
        .bundle_preimages
        .iter()
        .find(|preimage| preimage.path == plan.pdf_path)
        .and_then(|preimage| preimage.sha256.as_deref())
        .ok_or_else(|| {
            CommandError::new("annotated PDF preimage is missing")
        })?;
    if hash_file(&pdf_archive)? != expected_old {
        return Err(CommandError::new(
            "annotated PDF archive changed before replacement publication",
        ));
    }
    let bytes = fs::read(staged).map_err(|error| {
        CommandError::new(format!("could not read staged PDF: {error}"))
    })?;
    atomic_publish_new_file(&destination, &bytes, "replacement PDF")
}

fn remove_old_sidecar(
    config: &Config,
    plan: &OverwritePreflight,
) -> Result<(), CommandError> {
    let pdf = config.bob_dir.join(&plan.pdf_path);
    let Some(sidecar) = super::super::sidecar::discover_sidecar_path(&pdf)?
    else {
        return Ok(());
    };
    let bundle_root = sidecar.parent().filter(|parent| {
        parent
            .extension()
            .is_some_and(|extension| extension == "textbundle")
    });
    if let Some(root) = bundle_root {
        let root_rel = root
            .strip_prefix(&config.bob_dir)
            .map_err(|_| CommandError::new("sidecar escaped the Bob vault"))?;
        let root_name = reference_mutation::vault_path(root_rel);
        if !plan
            .bundle_preimages
            .iter()
            .any(|preimage| preimage.path == root_name)
        {
            return Err(CommandError::new(
                "sidecar directory appeared after overwrite preflight",
            ));
        }
        let mut files = plan
            .bundle_preimages
            .iter()
            .filter(|preimage| {
                Path::new(&preimage.path).starts_with(root_rel)
                    && preimage.sha256.is_some()
                    && config.bob_dir.join(&preimage.path).is_file()
            })
            .map(|preimage| PathBuf::from(&preimage.path))
            .collect::<Vec<_>>();
        files.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
        for relative in files {
            verify_expected_preimage(
                config,
                plan,
                &relative.to_string_lossy(),
            )?;
            fs::remove_file(config.bob_dir.join(relative)).map_err(
                |error| {
                    CommandError::new(format!(
                        "could not remove stale sidecar file: {error}"
                    ))
                },
            )?;
        }
        let mut directories = plan
            .bundle_preimages
            .iter()
            .filter(|preimage| Path::new(&preimage.path).starts_with(root_rel))
            .map(|preimage| config.bob_dir.join(&preimage.path))
            .filter(|path| path.is_dir())
            .collect::<Vec<_>>();
        directories
            .sort_by_key(|path| std::cmp::Reverse(path.components().count()));
        for directory in directories {
            let empty = fs::read_dir(&directory)
                .map_err(|error| {
                    CommandError::new(format!(
                        "could not inspect stale sidecar directory: {error}"
                    ))
                })?
                .next()
                .is_none();
            if empty {
                fs::remove_dir(directory).map_err(|error| {
                    CommandError::new(format!(
                        "could not remove stale sidecar directory: {error}"
                    ))
                })?;
            } else if directory == root {
                return Err(CommandError::new(
                    "sidecar directory changed after overwrite preflight",
                ));
            }
        }
    } else {
        let relative = sidecar
            .strip_prefix(&config.bob_dir)
            .map_err(|_| CommandError::new("sidecar escaped the Bob vault"))?;
        let relative = reference_mutation::vault_path(relative);
        verify_expected_preimage(config, plan, &relative)?;
        fs::remove_file(sidecar).map_err(|error| {
            CommandError::new(format!(
                "could not remove stale sidecar: {error}"
            ))
        })?;
    }
    Ok(())
}

fn publish_audio(
    config: &Config,
    plan: &OverwritePreflight,
    staged: &StagedOverwrite,
) -> Result<(), CommandError> {
    let Some(audio) = &staged.audio else {
        return Ok(());
    };
    if plan
        .audio_path
        .as_deref()
        .is_some_and(|old| old != audio.destination)
    {
        let old_relative = plan.audio_path.as_deref().unwrap();
        verify_expected_preimage(config, plan, old_relative)?;
        let old = config.bob_dir.join(old_relative);
        fs::remove_file(old).map_err(|error| {
            CommandError::new(format!(
                "could not remove replaced companion audio: {error}"
            ))
        })?;
    }
    let bytes = fs::read(&audio.private_path).map_err(|error| {
        CommandError::new(format!("could not read staged audio: {error}"))
    })?;
    write_expected_bytes(config, plan, &audio.destination, &bytes)
}

fn write_expected_file(
    config: &Config,
    plan: &OverwritePreflight,
    relative: &str,
    source: &Path,
) -> Result<(), CommandError> {
    let bytes = fs::read(source).map_err(|error| {
        CommandError::new(format!("could not read staged PDF: {error}"))
    })?;
    write_expected_bytes(config, plan, relative, &bytes)
}

fn install_staged_carried_files(
    config: &Config,
    plan: &OverwritePreflight,
    store: &source_store::StagedStoreFiles,
) -> Result<(), CommandError> {
    let Some(carry) = &store.carried else {
        return Ok(());
    };
    for file in &carry.files {
        let Some(staged) = &file.staged else {
            continue;
        };
        if !crate::native::highlights_ref::local_links::carry::destination_is_contained(
            &config.bob_dir,
            &file.relative,
        ) {
            return Err(CommandError::new(format!(
                "carried destination leaves the vault: {}",
                file.relative.display()
            )));
        }
        let relative = file.relative.to_string_lossy().replace('\\', "/");
        let bytes = fs::read(staged).map_err(|error| {
            CommandError::new(format!(
                "could not read staged carried file {}: {error}",
                staged.display()
            ))
        })?;
        if bytes.len() as u64 != file.bytes
            || hex::encode(Sha256::digest(&bytes)) != file.sha256
        {
            return Err(CommandError::new(format!(
                "staged carried file changed after planning: {relative}"
            )));
        }
        write_expected_bytes(config, plan, &relative, &bytes)?;
    }
    Ok(())
}

fn install_staged_source_store(
    config: &Config,
    plan: &OverwritePreflight,
    store: &source_store::StagedStoreFiles,
) -> Result<(), CommandError> {
    let source_bytes = fs::read(&store.scratch_source).map_err(|error| {
        CommandError::new(format!("could not read staged source.md: {error}"))
    })?;
    let dest_source = config.bob_dir.join(&store.planned.source_rel);
    let existing_source = dest_source
        .is_file()
        .then(|| fs::read(&dest_source).ok())
        .flatten();
    let reuse = existing_source.as_deref() == Some(source_bytes.as_slice());
    if existing_source.is_some() && !reuse {
        eprintln!(
            "warning: source store {} already holds different bytes; refusing to overwrite",
            store.planned.dir_rel.display()
        );
        return Ok(());
    }
    if !reuse {
        write_expected_bytes(
            config,
            plan,
            &store.planned.source_rel,
            &source_bytes,
        )?;
    }
    let code_bytes = fs::read(&store.scratch_code).map_err(|error| {
        CommandError::new(format!("could not read staged code.json: {error}"))
    })?;
    let dest_code = config.bob_dir.join(&store.planned.code_rel);
    let code_unchanged = dest_code.is_file()
        && fs::read(&dest_code).ok().as_deref() == Some(code_bytes.as_slice());
    if !code_unchanged {
        write_expected_bytes(
            config,
            plan,
            &store.planned.code_rel,
            &code_bytes,
        )?;
    }
    if source_store::code_catalog_ignored(
        config.bob_dir.as_path(),
        &store.planned.dir_rel,
    ) {
        eprintln!("{}", source_store::ignored_catalog_warning());
    }
    if let (Some(relative), Some(scratch)) = (
        store.planned.audible_rel.as_deref(),
        store.scratch_audible.as_deref(),
    ) {
        let destination = config.bob_dir.join(relative);
        if !destination.exists() {
            let snapshot_bytes = fs::read(scratch).map_err(|error| {
                CommandError::new(format!(
                    "could not read staged audible.json: {error}"
                ))
            })?;
            write_expected_bytes(config, plan, relative, &snapshot_bytes)?;
        }
    }
    if let (Some(relative), Some(scratch)) = (
        store.planned.video_rel.as_deref(),
        store.scratch_video.as_deref(),
    ) {
        let destination = config.bob_dir.join(relative);
        if !destination.exists() {
            let snapshot_bytes = fs::read(scratch).map_err(|error| {
                CommandError::new(format!(
                    "could not read staged video.json: {error}"
                ))
            })?;
            write_expected_bytes(config, plan, relative, &snapshot_bytes)?;
        }
    }
    Ok(())
}

fn publish_book_project(
    config: &Config,
    plan: &OverwritePreflight,
    book: &super::book::BookOverwriteOverlay,
    postimages: &mut BTreeMap<String, String>,
) -> Result<(), CommandError> {
    let relative = reference_mutation::vault_path(&book.destination_path);
    let Some(contents) = postimages.remove(&relative) else {
        // Reconciliation keeps an unchanged project byte-identical: there
        // is no project postimage to publish. Classic promotion must always
        // stage its new project.
        if book.mode == super::book::BookOverwriteMode::ClassicPromotion {
            return Err(CommandError::new(format!(
                "book promotion is missing its project postimage: {relative}"
            )));
        }
        return Ok(());
    };
    write_expected_bytes(config, plan, &relative, contents.as_bytes())
}

fn publish_book_parent(
    config: &Config,
    plan: &OverwritePreflight,
    book: &super::book::BookOverwriteOverlay,
    postimages: &mut BTreeMap<String, String>,
) -> Result<(), CommandError> {
    // Reconciliation never cuts a parent task: the owner already lives in
    // the book project, so there is no parent postimage to publish.
    if book.mode != super::book::BookOverwriteMode::ClassicPromotion {
        return Ok(());
    }
    if book.source_path == book.reference_path {
        return Ok(());
    }
    let relative = reference_mutation::vault_path(&book.source_path);
    let contents = postimages.remove(&relative).ok_or_else(|| {
        CommandError::new(format!(
            "book promotion is missing its parent postimage: {relative}"
        ))
    })?;
    write_expected_bytes(config, plan, &relative, contents.as_bytes())
}

fn publish_book_chapters_store(
    config: &Config,
    plan: &OverwritePreflight,
) -> Result<(), CommandError> {
    let book = plan.book.as_ref().ok_or_else(|| {
        CommandError::new("chapter store publication has no book overlay")
    })?;
    let relative = reference_mutation::vault_path(&book.chapters_path);
    let bytes = book.chapters_bytes.as_deref().ok_or_else(|| {
        CommandError::new("book promotion is missing chapter store bytes")
    })?;
    verify_expected_preimage(config, plan, &relative)?;
    let absolute = config.bob_dir.join(&book.chapters_path);
    let preimage = plan
        .bundle_preimages
        .iter()
        .find(|preimage| preimage.path == relative)
        .ok_or_else(|| {
            CommandError::new(format!(
                "chapter store was not preflighted: {relative}"
            ))
        })?;
    if preimage.sha256.is_none() {
        atomic_publish_new_file(&absolute, bytes, "chapter store")?;
    } else {
        let existing = fs::read(&absolute).map_err(|error| {
            CommandError::new(format!(
                "could not read immutable chapter store {relative}: {error}"
            ))
        })?;
        if existing != bytes {
            return Err(CommandError::new(format!(
                "immutable chapter store changed after preflight: {relative}"
            )));
        }
    }
    let stored = crate::native::books::store::read_chapters_store(
        &config.bob_dir,
        &book.reference_stem,
        &relative,
    )
    .map_err(CommandError::new)?;
    if stored != book.outline {
        return Err(CommandError::new(format!(
            "chapter store {relative} does not match the planned outline"
        )));
    }
    Ok(())
}

fn write_expected_bytes(
    config: &Config,
    plan: &OverwritePreflight,
    relative: &str,
    bytes: &[u8],
) -> Result<(), CommandError> {
    verify_expected_preimage(config, plan, relative)?;
    let destination = config.bob_dir.join(relative);
    let parent = destination.parent().unwrap_or(&config.bob_dir);
    fs::create_dir_all(parent).map_err(|error| {
        CommandError::new(format!(
            "could not create overwrite destination directory: {error}"
        ))
    })?;
    reference_mutation::atomic_write_bytes(&destination, bytes).map_err(
        |error| {
            CommandError::new(format!(
                "could not install overwrite file: {error}"
            ))
        },
    )
}

fn verify_expected_preimage(
    config: &Config,
    plan: &OverwritePreflight,
    relative: &str,
) -> Result<(), CommandError> {
    let preimage = plan
        .bundle_preimages
        .iter()
        .find(|preimage| preimage.path == relative)
        .ok_or_else(|| {
            CommandError::new(format!(
                "overwrite path was not preflighted: {relative}"
            ))
        })?;
    let path = config.bob_dir.join(relative);
    let actual = match fs::read(&path) {
        Ok(bytes) => Some(hex::encode(Sha256::digest(&bytes))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(CommandError::new(format!(
                "could not recheck overwrite path {relative}: {error}"
            )));
        }
    };
    if actual != preimage.sha256 {
        return Err(CommandError::new(format!(
            "overwrite path changed after locked preflight: {relative}"
        )));
    }
    Ok(())
}

fn write_new_file(path: &Path, bytes: &[u8]) -> Result<(), CommandError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            CommandError::new(format!(
                "could not create frozen-note directory: {error}"
            ))
        })?;
    }
    atomic_publish_new_file(path, bytes, "frozen note")
}

static NEXT_OVERWRITE_TEMP_ID: AtomicU64 = AtomicU64::new(0);

fn atomic_publish_new_file(
    destination: &Path,
    bytes: &[u8],
    description: &str,
) -> Result<(), CommandError> {
    let parent = destination.parent().ok_or_else(|| {
        CommandError::new(format!(
            "{description} destination has no parent: {}",
            destination.display()
        ))
    })?;
    fs::create_dir_all(parent).map_err(|error| {
        CommandError::new(format!(
            "could not create {description} directory {}: {error}",
            parent.display()
        ))
    })?;
    let filename = destination.file_name().ok_or_else(|| {
        CommandError::new(format!(
            "{description} destination has no filename: {}",
            destination.display()
        ))
    })?;
    let (temp_path, mut file) = loop {
        let id = NEXT_OVERWRITE_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let mut name = std::ffi::OsString::from(".bob-overwrite-tmp-");
        name.push(filename);
        name.push(format!("-{}-{id}.tmp", std::process::id()));
        let temp_path = parent.join(name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
        {
            Ok(file) => break (temp_path, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                continue;
            }
            Err(error) => {
                return Err(CommandError::new(format!(
                    "could not create temporary {description} without replacement: {error}"
                )));
            }
        }
    };

    let write_result = (|| {
        #[cfg(test)]
        if failpoint_is(OverwriteFailpoint::FailedNewFileWrite) {
            let partial = bytes.len().max(1) / 2;
            file.write_all(&bytes[..partial.min(bytes.len())])?;
            return Err(std::io::Error::other(
                "injected partial write failure",
            ));
        }
        file.write_all(bytes)?;
        file.sync_all()
    })();
    drop(file);
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temp_path);
        return Err(CommandError::new(format!(
            "could not write complete {description} {}: {error}",
            destination.display()
        )));
    }

    if let Err(error) =
        super::super::io::rename_no_replace(&temp_path, destination)
    {
        let _ = fs::remove_file(&temp_path);
        return Err(CommandError::new(format!(
            "could not publish {description} without replacing a file at {}: {error}",
            destination.display()
        )));
    }
    fs::File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| {
            CommandError::new(format!(
                "could not sync {description} directory {}: {error}",
                parent.display()
            ))
        })
}

fn current_audio_absolute(
    config: &Config,
    plan: &OverwritePreflight,
    staged: &StagedOverwrite,
) -> Option<PathBuf> {
    staged
        .audio
        .as_ref()
        .map(|audio| config.bob_dir.join(&audio.destination))
        .or_else(|| {
            plan.audio_path
                .as_ref()
                .map(|path| config.bob_dir.join(path))
        })
}

fn fresh_note_contents(
    existing: &str,
    body: &str,
    archive: Option<&str>,
    date: &str,
    highlights: u64,
    source_markdown: Option<String>,
    replace_source_markdown: bool,
) -> Result<String, CommandError> {
    let lined = match archive {
        Some(path) => {
            super::prepend_archive_lineage(existing, path, date, highlights)
                .map_err(CommandError::new)?
        }
        None => existing.to_string(),
    };
    let parsed = frontmatter::parse_note(&lined);
    let retained = retain_note_local_frontmatter(
        parsed.frontmatter,
        replace_source_markdown,
    );
    let mut entries = with_recaptured(retained, date);
    if let Some(pointer) = source_markdown {
        entries.push(source_markdown_entry(&pointer));
    }
    let note = super::super::ParsedNote {
        frontmatter: entries,
        body: body.to_string(),
        original: None,
    };
    Ok(note.render_original())
}

fn source_markdown_entry(pointer: &str) -> super::super::FrontmatterEntry {
    super::super::FrontmatterEntry {
        key: Some(FIELD_SOURCE_MARKDOWN.to_string()),
        value: Some(MarkerValue::String(pointer.to_string())),
        raw: format!(
            "{FIELD_SOURCE_MARKDOWN}: {}",
            MarkerValue::String(pointer.to_string()).as_frontmatter_value()
        ),
    }
}

fn retain_note_local_frontmatter(
    entries: Vec<super::super::FrontmatterEntry>,
    drop_source_markdown: bool,
) -> Vec<super::super::FrontmatterEntry> {
    let mut retained = Vec::new();
    let mut skipping_continuations = false;
    for entry in entries {
        let keep = match entry.key.as_deref() {
            Some("created" | "earlier" | "recaptured") => true,
            Some(FIELD_SOURCE_MARKDOWN) if drop_source_markdown => false,
            Some(key) => {
                !super::super::is_managed_frontmatter_field(key)
                    && !super::super::is_standard_user_field(key)
            }
            None => !skipping_continuations,
        };
        match entry.key.as_deref() {
            Some(key) => skipping_continuations = !keep && !key.is_empty(),
            None if keep => skipping_continuations = false,
            None => {}
        }
        if keep
            && entry.key.as_deref() != Some("recaptured")
            && !(drop_source_markdown
                && entry.key.as_deref() == Some(FIELD_SOURCE_MARKDOWN))
        {
            retained.push(entry);
        }
    }
    retained
}

fn with_recaptured(
    mut entries: Vec<super::super::FrontmatterEntry>,
    date: &str,
) -> Vec<super::super::FrontmatterEntry> {
    entries.push(super::super::FrontmatterEntry {
        key: Some("recaptured".to_string()),
        value: Some(MarkerValue::String(date.to_string())),
        raw: format!(
            "recaptured: {}",
            MarkerValue::String(date.to_string()).as_frontmatter_value()
        ),
    });
    entries
}

fn replace_inline_tracker(
    body: &str,
    subtree: &str,
) -> Result<String, CommandError> {
    let trackers = ref_tasks::find_trackers(body);
    if trackers.len() != 1 {
        return Err(CommandError::new(
            "fresh replacement skeleton did not contain exactly one managed reading task",
        ));
    }
    let index = body
        .lines()
        .position(|line| line.trim() == trackers[0].line)
        .ok_or_else(|| {
            CommandError::new(
                "could not locate the generated reading-task line",
            )
        })?;
    let segments = body.split_inclusive('\n').collect::<Vec<_>>();
    let mut rendered = String::new();
    for (current, segment) in segments.iter().enumerate() {
        if current == index {
            rendered.push_str(subtree);
            if !subtree.ends_with('\n') && segment.ends_with('\n') {
                rendered.push('\n');
            }
        } else {
            rendered.push_str(segment);
        }
    }
    Ok(rendered)
}

pub(super) fn rewrite_task_subtree(
    subtree: &str,
    note_path: &str,
    pdf_path: &str,
    title: &str,
    target_mark: char,
    change_status: bool,
    require_title_link: bool,
) -> Result<String, CommandError> {
    let (line, rest) = subtree.split_once('\n').unwrap_or((subtree, ""));
    let carriage_return = line.ends_with('\r');
    let line = line.strip_suffix('\r').unwrap_or(line);
    // The alias is rewritten only on a real title change; an unchanged
    // title keeps the task line (and any custom alias) byte-identical.
    let (mut updated, title_link_found) = if require_title_link {
        rewrite_task_alias(line, note_path, pdf_path, title)
    } else {
        (line.to_string(), true)
    };
    if require_title_link && !title_link_found {
        return Err(CommandError::new(
            "selected reading task has no link to the reference whose title changed",
        ));
    }
    if change_status {
        let stripped = ref_tasks::strip_blockquote_prefix(&updated);
        let old_mark = ref_tasks::task_mark(stripped).ok_or_else(|| {
            CommandError::new("selected reading task no longer has a checkbox")
        })?;
        let marker = format!("[{old_mark}]");
        let at = updated.find(&marker).ok_or_else(|| {
            CommandError::new(
                "could not locate the selected reading task checkbox",
            )
        })?;
        updated.replace_range(at + 1..at + 2, &target_mark.to_string());
        if matches!(target_mark, 'x' | 'X' | '-') {
            updated = note::stamp_close_date(&updated, target_mark);
        }
    }
    if carriage_return {
        updated.push('\r');
    }
    let mut result = updated;
    if subtree.contains('\n') {
        result.push('\n');
        result.push_str(rest);
    }
    Ok(result)
}

pub(super) fn rewrite_task_alias(
    line: &str,
    note_path: &str,
    pdf_path: &str,
    title: &str,
) -> (String, bool) {
    let wanted = [note_path, pdf_path]
        .iter()
        .map(|path| normalize_route(path))
        .collect::<HashSet<_>>();
    let mut output = String::with_capacity(line.len() + title.len());
    let mut cursor = 0usize;
    let mut found = false;
    while let Some(start_rel) = line[cursor..].find("[[") {
        let start = cursor + start_rel;
        output.push_str(&line[cursor..start]);
        let content_start = start + 2;
        let Some(end_rel) = line[content_start..].find("]]") else {
            output.push_str(&line[start..]);
            return (output, found);
        };
        let end = content_start + end_rel;
        let inner = &line[content_start..end];
        let (target, old_alias) = inner.split_once('|').unwrap_or((inner, ""));
        if wanted.contains(&normalize_route(target)) {
            found = true;
            output.push_str("[[");
            output.push_str(target);
            output.push('|');
            output.push_str(&ref_tasks::overwrite_task_alias(title, old_alias));
            output.push_str("]]");
        } else {
            output.push_str(&line[start..end + 2]);
        }
        cursor = end + 2;
    }
    output.push_str(&line[cursor..]);
    (output, found)
}

fn verify_task_subtree(
    config: &Config,
    plan: &OverwritePreflight,
    expected: &str,
    expected_mark: char,
    original_file: &[u8],
    expected_task_file: Option<&[u8]>,
) -> Result<(), CommandError> {
    let path = config.bob_dir.join(&plan.task.path);
    let contents = fs::read_to_string(&path).map_err(|error| {
        CommandError::new(format!("could not verify reading task: {error}"))
    })?;
    let lines = contents.split_inclusive('\n').collect::<Vec<_>>();
    let line_index = find_task_line(&lines, &plan.task, expected)?;
    let end = task_subtree_end(&lines, line_index);
    let actual = lines[line_index..end].concat();
    if normalized_subtree(&actual) != normalized_subtree(expected) {
        return Err(CommandError::new(
            "reading-task children or content changed during overwrite",
        ));
    }
    let line = lines[line_index].trim_end_matches(['\r', '\n']);
    if ref_tasks::task_mark(ref_tasks::strip_blockquote_prefix(line))
        != Some(expected_mark)
    {
        return Err(CommandError::new(
            "reading-task checkbox does not match the requested status",
        ));
    }

    if plan.task.path != plan.note_path {
        let expected_file = match expected_task_file {
            Some(bytes) => bytes.to_vec(),
            None => replace_subtree_in_bytes(
                original_file,
                plan.task.line_index,
                &plan.task.subtree,
                expected,
            )?,
        };
        if fs::read(&path).ok().as_deref() != Some(expected_file.as_slice()) {
            return Err(CommandError::new(
                "unrelated reading-task file content changed during overwrite",
            ));
        }
    }
    let index =
        ref_tasks::RefTaskIndex::build(&config.bob_dir, &config.ref_dir);
    let note_key = plan.note_path.as_str();
    let matching = index
        .candidates(note_key)
        .iter()
        .filter(|candidate| {
            candidate.path == plan.task.path
                && candidate.block_id == plan.task.block_id
        })
        .count();
    if matching != 1 {
        return Err(CommandError::new(format!(
            "expected exactly one reading task after overwrite, found {matching}"
        )));
    }
    Ok(())
}

fn verify_book_promotion(
    config: &Config,
    plan: &OverwritePreflight,
    expected_mark: char,
) -> Result<(), CommandError> {
    let book = plan.book.as_ref().ok_or_else(|| {
        CommandError::new("book promotion verification has no overlay")
    })?;
    for (relative, expected) in &book.postimages {
        if relative == &book.reference_path {
            continue;
        }
        let actual = fs::read_to_string(config.bob_dir.join(relative))
            .map_err(|error| {
                CommandError::new(format!(
                    "could not verify promoted postimage {}: {error}",
                    relative.display()
                ))
            })?;
        if actual != *expected {
            return Err(CommandError::new(format!(
                "book promotion postimage did not persist exactly in {}",
                relative.display()
            )));
        }
    }

    let project =
        fs::read_to_string(config.bob_dir.join(&book.destination_path))
            .map_err(|error| {
                CommandError::new(format!(
                    "could not verify promoted project {}: {error}",
                    book.destination_path.display()
                ))
            })?;
    let lines = project.split_inclusive('\n').collect::<Vec<_>>();
    let owner_line = lines
        .iter()
        .position(|line| line_has_exact_block_id(line, "prj"))
        .ok_or_else(|| {
            CommandError::new("promoted project is missing its ^prj owner")
        })?;
    let actual =
        lines[owner_line..task_subtree_end(&lines, owner_line)].concat();
    if normalized_subtree(&actual) != normalized_subtree(&book.expected_subtree)
    {
        return Err(CommandError::new(
            "promoted project owner or carried subtree differs from the planned postimage",
        ));
    }
    let owner = ref_tasks::strip_blockquote_prefix(
        lines[owner_line].trim_end_matches(['\r', '\n']),
    );
    if ref_tasks::task_mark(owner) != Some(expected_mark)
        || !owner.contains("#prj")
        || !owner.contains("#ref")
    {
        return Err(CommandError::new(
            "promoted project owner has the wrong mark or task identity",
        ));
    }

    let reference = fs::read_to_string(
        config.bob_dir.join(&book.reference_path),
    )
    .map_err(|error| {
        CommandError::new(format!(
            "could not verify promoted reference {}: {error}",
            book.reference_path.display()
        ))
    })?;
    let parsed = frontmatter::parse_note(&reference);
    let value = |key: &str| {
        parsed
            .frontmatter
            .iter()
            .find(|entry| entry.key.as_deref() == Some(key))
            .and_then(|entry| entry.value.as_ref())
            .and_then(MarkerValue::as_string)
    };
    if value(super::super::FIELD_PARENT).is_none_or(|parent| {
        normalize_route(parent) != normalize_route(book.final_parent_route())
    }) {
        return Err(CommandError::new(
            "promoted reference parent does not match its new project residence",
        ));
    }
    if value(super::super::FIELD_SOURCE_CHAPTERS)
        != book.reference_chapters_pointer.as_deref()
    {
        return Err(CommandError::new(
            "promoted reference has the wrong source_chapters pointer",
        ));
    }
    let embed =
        ref_tasks::find_managed_embed(&parsed.body).ok_or_else(|| {
            CommandError::new("promoted reference is missing its project embed")
        })?;
    if normalize_route(&embed.target)
        != normalize_route(book.final_parent_route())
        || embed.block_id != "prj"
    {
        return Err(CommandError::new(
            "promoted reference embed does not target the new project owner",
        ));
    }
    if let Some(planned_reference) = book.postimages.get(&book.reference_path) {
        let actual_chapters = chapter_region(&reference);
        let planned_chapters = chapter_region(planned_reference);
        if actual_chapters != planned_chapters {
            return Err(CommandError::new(
                "promoted reference chapter catalog differs from the planned catalog",
            ));
        }
    } else if book.mode == super::book::BookOverwriteMode::ClassicPromotion {
        return Err(CommandError::new(
            "book promotion is missing its reference postimage",
        ));
    }

    let task_index =
        ref_tasks::RefTaskIndex::build(&config.bob_dir, &config.ref_dir);
    let candidates = task_index.candidates(&plan.note_path);
    if candidates.len() != 1
        || candidates[0].path
            != reference_mutation::vault_path(&book.destination_path)
        || candidates[0].block_id.as_deref() != Some("prj")
    {
        return Err(CommandError::new(format!(
            "expected exactly one promoted reference owner at {}, found {}",
            book.final_owner,
            candidates.len()
        )));
    }

    let pointer = book.chapters_pointer.as_deref().ok_or_else(|| {
        CommandError::new("book promotion is missing its chapters pointer")
    })?;
    let stored = crate::native::books::store::read_chapters_store(
        &config.bob_dir,
        &book.reference_stem,
        pointer,
    )
    .map_err(CommandError::new)?;
    if stored != book.outline {
        return Err(CommandError::new(
            "promoted chapter store differs from its planned outline",
        ));
    }
    Ok(())
}

fn chapter_region(contents: &str) -> Option<String> {
    let (_, body) = super::super::split_frontmatter(contents)?;
    let (start, end) = crate::native::books::plan::book_chapters_span(&body)?;
    Some(
        body.split_inclusive('\n')
            .skip(start)
            .take(end - start + 1)
            .collect(),
    )
}

fn replace_subtree_in_bytes(
    original: &[u8],
    line_index: usize,
    old_subtree: &str,
    new_subtree: &str,
) -> Result<Vec<u8>, CommandError> {
    let contents = String::from_utf8(original.to_vec()).map_err(|error| {
        CommandError::new(format!("reading task is not UTF-8: {error}"))
    })?;
    let mut lines = contents.split_inclusive('\n').collect::<Vec<_>>();
    let end = task_subtree_end(&lines, line_index);
    if normalized_subtree(&lines[line_index..end].concat())
        != normalized_subtree(old_subtree)
    {
        return Err(CommandError::new(
            "selected reading task preimage changed",
        ));
    }
    lines.splice(
        line_index..end,
        new_subtree.split_inclusive('\n').collect::<Vec<_>>(),
    );
    Ok(lines.concat().into_bytes())
}

fn find_task_line(
    lines: &[&str],
    task: &super::TaskFingerprint,
    expected: &str,
) -> Result<usize, CommandError> {
    if let Some(block_id) = task.block_id.as_deref() {
        if lines
            .get(task.line_index)
            .is_some_and(|line| line_has_exact_block_id(line, block_id))
        {
            return Ok(task.line_index);
        }
        return lines
            .iter()
            .position(|line| line_has_exact_block_id(line, block_id))
            .ok_or_else(|| {
                CommandError::new("could not locate the preserved reading task")
            });
    }
    let first = expected.lines().next().unwrap_or_default();
    lines
        .iter()
        .position(|line| {
            normalize_task_line(line) == normalize_task_line(first)
        })
        .ok_or_else(|| {
            CommandError::new("could not locate the preserved reading task")
        })
}

fn task_subtree_end(lines: &[&str], start: usize) -> usize {
    let indent = lines[start]
        .chars()
        .take_while(|character| matches!(character, ' ' | '\t'))
        .count();
    let mut end = start + 1;
    for (index, line) in lines.iter().enumerate().skip(start + 1) {
        if line.trim().is_empty() {
            end = index + 1;
            continue;
        }
        let child_indent = line
            .chars()
            .take_while(|character| matches!(character, ' ' | '\t'))
            .count();
        if child_indent <= indent {
            break;
        }
        end = index + 1;
    }
    end
}

fn verify_identity_and_links(
    config: &Config,
    plan: &OverwritePreflight,
    marker: &FinalMarkerMetadata,
    rewritten_files: &BTreeMap<String, String>,
) -> Result<(), CommandError> {
    let library = ref_library::build_index(&ref_library::LibraryConfig {
        bob_dir: config.bob_dir.clone(),
        ref_dir: config.ref_dir.clone(),
        xlib_dir: config.xlib_dir.clone(),
    })
    .map_err(|error| {
        CommandError::new(format!(
            "could not verify reference identity: {error}"
        ))
    })?;
    let row = library
        .rows
        .iter()
        .find(|row| row.path == plan.note_path)
        .ok_or_else(|| {
            CommandError::new("replacement reference is missing from the index")
        })?;
    if row.id.as_deref() != Some(marker.id.as_str())
        || row.title != marker.title
        || marker
            .captured
            .as_deref()
            .is_some_and(|captured| row.captured.as_deref() != Some(captured))
        || plan.book.is_none()
            && marker.parent.as_deref().is_some_and(|parent| {
                row.parent.as_deref().is_none_or(|actual| {
                    normalize_route(actual) != normalize_route(parent)
                })
            })
        || row
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "duplicate_identity")
    {
        return Err(CommandError::new(
            "replacement identity is inconsistent or duplicated",
        ));
    }
    let note_contents = fs::read_to_string(
        config.bob_dir.join(&plan.note_path),
    )
    .map_err(|error| {
        CommandError::new(format!("could not verify replacement note: {error}"))
    })?;
    let front_lines = frontmatter::split_frontmatter(&note_contents)
        .map(|(lines, _)| lines)
        .unwrap_or_default();
    let front = ref_library::ParsedFrontmatter::parse(&front_lines);
    for entry in ref_library::lineage::parse_earlier(&front) {
        let mut target = PathBuf::from(entry.target);
        if target.extension().is_none() {
            target.set_extension("md");
        }
        if !config.bob_dir.join(&target).is_file() {
            return Err(CommandError::new(format!(
                "replacement lineage link does not resolve: {}",
                target.display()
            )));
        }
    }
    let parsed_note = frontmatter::parse_note(&note_contents);
    let managed_embed = ref_tasks::find_managed_embed(&parsed_note.body);
    if plan.task.path != plan.note_path {
        let embed = managed_embed.ok_or_else(|| {
            CommandError::new(
                "replacement note is missing its managed reading-task embed",
            )
        })?;
        let (expected_path, expected_block) = plan.book.as_ref().map_or_else(
            || {
                (
                    plan.task.path.as_str(),
                    plan.task.block_id.as_deref().unwrap_or(""),
                )
            },
            |book| (book.final_parent_route(), "prj"),
        );
        if normalize_route(&embed.target) != normalize_route(expected_path)
            || expected_block != embed.block_id
        {
            return Err(CommandError::new(
                "replacement managed embed does not resolve to the preserved reading task",
            ));
        }
    }
    for (relative, expected) in rewritten_files {
        let actual = fs::read_to_string(config.bob_dir.join(relative))
            .map_err(|error| {
                CommandError::new(format!(
                    "could not verify inbound highlight links in {relative}: {error}"
                ))
            })?;
        if actual != *expected {
            return Err(CommandError::new(format!(
                "inbound highlight-link rewrite did not persist exactly in {relative}"
            )));
        }
    }
    if let Some(annotated) = &plan.annotated {
        let archive_contents = fs::read_to_string(
            config.bob_dir.join(&annotated.bundle.note_path),
        )
        .map_err(|error| {
            CommandError::new(format!(
                "could not read frozen annotated note: {error}"
            ))
        })?;
        if archive_contents != annotated.frozen.contents {
            return Err(CommandError::new(
                "frozen annotated note differs from its prepared archive contents",
            ));
        }
        let archive_pdf_path =
            config.bob_dir.join(&annotated.bundle.annotated_pdf_path);
        let archive_hash = hash_file(&archive_pdf_path)?;
        let expected_hash = plan
            .bundle_preimages
            .iter()
            .find(|preimage| preimage.path == plan.pdf_path)
            .and_then(|preimage| preimage.sha256.as_deref());
        if expected_hash != Some(archive_hash.as_str()) {
            return Err(CommandError::new(
                "archived annotated PDF hash does not match its preimage",
            ));
        }
        let records = super::archive::records_for_live_note(
            &config.bob_dir,
            &plan.note_path,
        )
        .map_err(|error| CommandError::new(error.message))?;
        let valid_record = records.iter().any(|record| {
            record.note_path == annotated.bundle.note_path
                && record.parent
                    == format!("[[{}]]", plan.note_path.trim_end_matches(".md"))
                && record.annotated_pdf.as_ref().is_some_and(|pdf| {
                    pdf.path == annotated.bundle.annotated_pdf_path
                        && pdf.sha256 == archive_hash
                })
        });
        if !valid_record {
            return Err(CommandError::new(
                "annotated archive metadata or lineage does not match the retained PDF",
            ));
        }
        for finding in &annotated.inbound.highlight_fragments {
            let Some((_, fragment)) = finding.target.rsplit_once("#^") else {
                continue;
            };
            if fragment.starts_with("h-")
                && !archive_contents.contains(&format!("^{fragment}"))
            {
                return Err(CommandError::new(format!(
                    "rewritten highlight anchor does not resolve in {}: ^{fragment}",
                    annotated.bundle.note_path
                )));
            }
        }
        for (source, dest) in &annotated.asset_map {
            let from = config.bob_dir.join(source);
            let to = config.bob_dir.join(dest);
            if fs::symlink_metadata(&from).is_ok() || !to.is_file() {
                return Err(CommandError::new(format!(
                    "archived asset move is incomplete: {} -> {}",
                    source.display(),
                    dest.display()
                )));
            }
        }
        if let Some(live_assets) = &annotated.live_assets_path {
            let archived_assets = recovery::asset_manifest(
                &config.bob_dir,
                &annotated.bundle.assets_path,
            )
            .map_err(CommandError::new)?;
            if archived_assets != annotated.asset_manifest
                || fs::symlink_metadata(config.bob_dir.join(live_assets))
                    .is_ok()
            {
                return Err(CommandError::new(
                    "archived assets do not match the preflighted bundle",
                ));
            }
        }
    }
    Ok(())
}

fn ensure_sync_writes_are_scoped(
    config: &Config,
    plan: &super::super::PdfSyncPlan,
    manifest: &BTreeSet<PathBuf>,
) -> Result<(), CommandError> {
    let writes = guard::scoped_write_path_set(config, plan).write_paths;
    let mut unexpected = Vec::new();
    for absolute in &writes {
        let Ok(relative) = absolute.strip_prefix(&config.bob_dir) else {
            unexpected.push(absolute.display().to_string());
            continue;
        };
        if !manifest.contains(&PathBuf::from(relative)) {
            unexpected.push(reference_mutation::vault_path(relative));
        }
    }
    if unexpected.is_empty() {
        Ok(())
    } else {
        Err(CommandError::new(format!(
            "single-PDF sync planned writes outside the overwrite manifest: {}",
            unexpected.join(", ")
        )))
    }
}

pub(in crate::native::highlights_ref) fn status_to_mark(
    status: &str,
) -> Result<char, CommandError> {
    match status {
        "ready" => Ok(' '),
        "next" => Ok('*'),
        "wip" | "in_progress" => Ok('/'),
        "blocked" => Ok('?'),
        "read" => Ok('x'),
        "abandoned" => Ok('-'),
        _ => Err(CommandError::new(format!(
            "unsupported overwrite task status: {status}"
        ))),
    }
}

fn marker_status_for_request(
    status: &str,
) -> Result<&'static str, CommandError> {
    match status {
        "ready" => Ok("ready"),
        "next" => Ok("next"),
        "wip" | "in_progress" => Ok("wip"),
        "read" => Ok("read"),
        "abandoned" => Ok("abandoned"),
        "blocked" => Ok("blocked"),
        _ => Err(CommandError::new(format!(
            "unsupported overwrite task status: {status}"
        ))),
    }
}

fn normalize_route(value: &str) -> String {
    let value = value
        .trim()
        .strip_prefix("[[")
        .and_then(|value| value.strip_suffix("]]"))
        .unwrap_or(value.trim());
    let target = value.split('|').next().unwrap_or(value);
    target
        .strip_suffix(".md")
        .or_else(|| target.strip_suffix(".MD"))
        .unwrap_or(target)
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_ascii_lowercase()
}

fn normalize_task_line(line: &str) -> String {
    line.trim_end_matches(['\r', '\n']).to_string()
}

fn normalized_subtree(value: &str) -> String {
    value.replace("\r\n", "\n")
}

#[cfg(test)]
mod tests;
