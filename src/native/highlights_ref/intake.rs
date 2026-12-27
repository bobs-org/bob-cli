//! Locked, one-reference intake used by `bob ref create` and later
//! reference producers.

use super::intake_status;
use super::relate_to::{RelateTo, Relation};
use super::*;
use crate::native::{note_queue::enqueue::Route, vault_sync};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

const DEFAULT_MAINTENANCE_WAIT: Duration = Duration::from_secs(60);
const DEFAULT_SCAN_WAIT: Duration = Duration::from_secs(30);
const ENV_INTAKE_LOCK_WAIT_SECONDS: &str = "BOB_REF_INTAKE_LOCK_WAIT_SECONDS";
const ENV_INGEST_ON_CREATE: &str = "BOB_HIGHLIGHTS_INGEST_ON_CREATE";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum IntakeUnit {
    Pdf {
        source: PathBuf,
        destination: PathBuf,
    },
    LibraryPdf {
        pdf: PathBuf,
    },
    Audio {
        source: PathBuf,
        destination: PathBuf,
        pdf: PathBuf,
    },
}

impl IntakeUnit {
    pub(super) fn display_path(&self, config: &Config) -> PathBuf {
        let path = match self {
            Self::Pdf { source, .. } | Self::Audio { source, .. } => {
                source.clone()
            }
            Self::LibraryPdf { pdf } => pdf.clone(),
        };
        path.strip_prefix(&config.bob_dir)
            .unwrap_or(&path)
            .to_path_buf()
    }

    pub(super) fn library_pdf(&self) -> &Path {
        match self {
            Self::Pdf { destination, .. }
            | Self::LibraryPdf { pdf: destination } => destination,
            Self::Audio { pdf, .. } => pdf,
        }
    }

    fn is_library_pdf(&self) -> bool {
        matches!(self, Self::LibraryPdf { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QueueReason {
    LockBusy,
    ScanBusy,
    OtherVault,
    OutsideVault,
    NotAWorktree,
    PreSyncFailed,
    Collision,
    TooLarge,
    Refused,
    NeedsWritePdfs,
    /// A queued change to the note of the reading task goes first.
    NoteQueuePending,
}

impl QueueReason {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::LockBusy => "lock_busy",
            Self::ScanBusy => "scan_busy",
            Self::OtherVault => "other_vault",
            Self::OutsideVault => "outside_vault",
            Self::NotAWorktree => "not_a_worktree",
            Self::PreSyncFailed => "pre_sync_failed",
            Self::Collision => "collision",
            Self::TooLarge => "too_large",
            Self::Refused => "refused",
            Self::NeedsWritePdfs => "needs_write_pdfs",
            Self::NoteQueuePending => {
                crate::native::agents::requests::NOTE_QUEUE_PENDING
            }
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::LockBusy => "lock busy",
            Self::ScanBusy => "scan busy",
            Self::OtherVault => "different vault",
            Self::OutsideVault => "configured path outside vault",
            Self::NotAWorktree => "vault is not a Git worktree",
            Self::PreSyncFailed => "pre-sync failed",
            Self::Collision => "library collision",
            Self::TooLarge => "file too large",
            Self::Refused => "ingest refused",
            Self::NeedsWritePdfs => "requires --write-pdfs",
            Self::NoteQueuePending => "queued changes go first",
        }
    }
}

#[derive(Debug)]
struct QueueFailure {
    reason: QueueReason,
    detail: String,
    kind: Option<&'static str>,
}

impl QueueFailure {
    fn new(reason: QueueReason, detail: impl Into<String>) -> Self {
        Self {
            reason,
            detail: detail.into(),
            kind: None,
        }
    }

    fn with_kind(mut self, kind: &'static str) -> Self {
        self.kind = Some(kind);
        self
    }
}

/// Optional typed in-place edit of one daily-note Event Task row, applied
/// inside the locked intake transaction. Only meetings use this: a missing
/// or inbox `[root::]` is replaced with the chosen filing parent, using
/// `gcal::render::set_row_metadata` so the Google-owned badge span is
/// preserved. The daily note joins dirty checks, preimage handling, and
/// the scoped commit set. It is applied only on successful ingest; queued
/// or refused ingest leaves the daily note untouched and reports the
/// skipped re-root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EventRootEdit {
    /// Vault-relative daily note, for example `2026/20261124.md`.
    pub(super) path: PathBuf,
    /// One-based line number of the Event Task row.
    pub(super) line: usize,
    /// The row's `^id`.
    pub(super) block_id: String,
    /// Google event id when known, for identity recheck.
    pub(super) event_id: Option<String>,
    /// Previous root (`None` for missing).
    pub(super) from: Option<String>,
    /// Whether the previous root was an inbox note (missing counts as true).
    pub(super) from_is_inbox: bool,
    /// Chosen filing parent route.
    pub(super) to: String,
    /// Exact expected row bytes at prepare time.
    pub(super) expected_line: String,
    /// Whole-file SHA-256 at prepare time, for stale-row diagnosis.
    pub(super) expected_file_sha256: String,
}

/// Locked identity recheck for a fresh meeting ingest, independent of
/// whether the filing also mutates the event root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MeetingOccurrenceGuard {
    /// Google event id when known.
    pub(super) event_id: Option<String>,
    /// Vault-relative daily note of the Event Task.
    pub(super) path: PathBuf,
    /// The row's `^id`.
    pub(super) block_id: String,
}

pub(super) struct IntakeRequest<'a> {
    pub(super) producer: &'a str,
    pub(super) keep_reason: Option<&'a str>,
    pub(super) expected_source_pointer: Option<&'a str>,
    pub(super) dry_run: bool,
    pub(super) progress: Option<&'a dyn Fn(&str)>,
    pub(super) event_root_edit: Option<EventRootEdit>,
    pub(super) occurrence_guard: Option<MeetingOccurrenceGuard>,
    /// Explicit book-birth request. `None` means automatic selection;
    /// queued non-automatic intent is written before reporting queued.
    pub(super) book_birth: Option<crate::native::books::BookBirthRequest>,
    /// The witnessed birth minute of a synchronous `bob ref create` run,
    /// carried into [`SyncOptions::birth_minute`]. Every other producer,
    /// a queued unit's later drain, and a kept install pass `None`.
    pub(super) birth_minute: Option<chrono::NaiveDateTime>,
    /// `bob ref create -R`. Every other producer, and a queued unit's later
    /// drain, pass `None`.
    pub(super) relate_to: Option<&'a RelateTo>,
}

#[derive(Debug, Clone)]
pub(super) enum IntakeOutcome {
    Ingested {
        pdf: PathBuf,
        note: PathBuf,
        task_destination: Option<PathBuf>,
        task_block_id: Option<String>,
        /// The task is still queued, so its note does not have it yet.
        task_queued: bool,
        /// What became of the request's `relate_to`.
        relation: Option<Relation>,
        adopted: bool,
        commit_sha: Option<String>,
        commit_warning: Option<String>,
        sync_status: String,
    },
    Queued {
        path: PathBuf,
        reason: QueueReason,
        detail: String,
    },
    Kept {
        why: String,
    },
    Incomplete {
        error: String,
    },
    WouldIngest {
        pdf: PathBuf,
        note: PathBuf,
    },
    WouldKeep {
        why: String,
    },
}

struct IntakeSession {
    // Field order is the release order: scan.lock, then bob_sync.lock.
    _scan_lock: fs::File,
    _maintenance_lock: ob::MaintenanceLock,
    child_env: ob::ChildEnv,
}

pub(super) fn ingest_on_create() -> Result<(bool, &'static str)> {
    let config = bob_config::load_highlights_config(&bob_config::config_path())
        .map_err(super::config_error)?;
    let configured = config.ingest_on_create().unwrap_or(true);
    let raw = match bob_env::var(ENV_INGEST_ON_CREATE) {
        Ok(raw) => raw,
        Err(std::env::VarError::NotPresent) => {
            return Ok((configured, "highlights.ingest_on_create is false"));
        }
        Err(std::env::VarError::NotUnicode(value)) => {
            return Err(CommandError::new(format!(
                "invalid {ENV_INGEST_ON_CREATE} value {value:?}; accepted values are 0, false, no, off, 1, true, yes, on"
            )));
        }
    };
    let value = raw.trim();
    if value.is_empty() {
        return Ok((configured, "highlights.ingest_on_create is false"));
    }
    match value.to_ascii_lowercase().as_str() {
        "0" | "false" | "no" | "off" => {
            Ok((false, "disabled by BOB_HIGHLIGHTS_INGEST_ON_CREATE"))
        }
        "1" | "true" | "yes" | "on" => Ok((
            true,
            "enabled by BOB_HIGHLIGHTS_INGEST_ON_CREATE",
        )),
        _ => Err(CommandError::new(format!(
            "invalid {ENV_INGEST_ON_CREATE} value {raw:?}; accepted values are 0, false, no, off, 1, true, yes, on"
        ))),
    }
}

pub(super) fn finish_intake(
    config: &Config,
    unit: IntakeUnit,
    request: IntakeRequest<'_>,
) -> IntakeOutcome {
    let producer = request.producer;
    let progress = request.progress;
    let outcome = file_unit(config, unit, request);
    let warning = match &outcome {
        IntakeOutcome::Ingested { .. } => {
            intake_status::record_success(producer, 1)
        }
        IntakeOutcome::Queued { reason, detail, .. } => {
            intake_status::record_failure(producer, reason.as_str(), detail)
        }
        IntakeOutcome::Incomplete { error } => {
            intake_status::record_failure(producer, "incomplete", error)
        }
        IntakeOutcome::Kept { .. }
        | IntakeOutcome::WouldKeep { .. }
        | IntakeOutcome::WouldIngest { .. } => None,
    };
    if let (Some(warning), Some(callback)) = (warning, progress) {
        callback(&warning);
    }
    outcome
}

fn file_unit(
    config: &Config,
    unit: IntakeUnit,
    request: IntakeRequest<'_>,
) -> IntakeOutcome {
    if let Some(why) = request.keep_reason {
        return if request.dry_run {
            IntakeOutcome::WouldKeep {
                why: why.to_string(),
            }
        } else {
            // A kept install is already queued in xlib: an explicit
            // birth choice must survive the source file going away, so
            // the intent is recorded before reporting the keep. A failed
            // intent write must not report a safely queued create.
            if let Err(error) = persist_queued_book_birth(
                config,
                unit_pdf_for_pending(&unit),
                request.book_birth.as_ref(),
            ) {
                return IntakeOutcome::Incomplete { error };
            }
            IntakeOutcome::Kept {
                why: why.to_string(),
            }
        };
    }
    if request.dry_run {
        let pdf = unit.library_pdf().to_path_buf();
        let note = match ref_note_path(config, &pdf) {
            Ok(note) => note,
            Err(error) => {
                return IntakeOutcome::Queued {
                    path: unit.display_path(config),
                    reason: QueueReason::Refused,
                    detail: error.to_string(),
                };
            }
        };
        return IntakeOutcome::WouldIngest { pdf, note };
    }

    let path = unit.display_path(config);
    let mut progress = |line: &str| {
        if let Some(callback) = request.progress {
            callback(line);
        }
    };
    let session = match IntakeSession::open(config, &mut progress) {
        Ok(session) => session,
        Err(failure) => {
            return queue_intake(
                config,
                &unit,
                &request,
                path,
                failure.reason,
                failure.detail,
            );
        }
    };

    if !unit.is_library_pdf()
        && let Err(failure) = session.pre_sync(&pending_pre_sync_paths(
            config,
            &unit,
            request.expected_source_pointer,
        ))
    {
        return queue_intake(
            config,
            &unit,
            &request,
            path,
            failure.reason,
            failure.detail,
        );
    }

    match session.ingest(
        config,
        &unit,
        request.producer,
        request.expected_source_pointer,
        request.event_root_edit.as_ref(),
        request.occurrence_guard.as_ref(),
        request.book_birth.clone(),
        request.birth_minute,
        request.relate_to,
    ) {
        Ok(mut ingested) => {
            ingested.sync_status = session.post_sync();
            for path in &ingested.ignored_paths {
                progress(&ignored_path_warning(path));
            }
            let _ =
                super::book_birth::clear_pending_intent(config, &ingested.pdf);
            IntakeOutcome::Ingested {
                pdf: ingested.pdf,
                note: ingested.note,
                task_destination: ingested.task_destination,
                task_block_id: ingested.task_block_id,
                task_queued: ingested.task_queued,
                relation: ingested.relation,
                adopted: ingested.adopted,
                commit_sha: ingested.commit_sha,
                commit_warning: ingested.commit_warning,
                sync_status: ingested.sync_status,
            }
        }
        Err(IngestFailure::Queued(failure)) => queue_intake(
            config,
            &unit,
            &request,
            path,
            failure.reason,
            failure.detail,
        ),
        Err(IngestFailure::Incomplete(error)) => {
            IntakeOutcome::Incomplete { error }
        }
    }
}

impl IntakeSession {
    fn open(
        config: &Config,
        progress: &mut dyn FnMut(&str),
    ) -> std::result::Result<Self, QueueFailure> {
        validate_vault_identity(config)?;
        let (maintenance_wait, scan_wait) = intake_lock_waits();
        let maintenance = ob::acquire_lock_waiting(maintenance_wait, || {
            progress("waiting for another vault maintenance run…")
        })
        .map_err(|error| {
            QueueFailure::new(QueueReason::LockBusy, error.to_string())
        })?;
        let child_env = ob::child_env();
        match ob::vault_git_root(&config.bob_dir, &child_env) {
            Ok(ob::VaultGitRoot::Root) => {}
            Ok(ob::VaultGitRoot::Nested { toplevel }) => {
                return Err(QueueFailure::new(
                    QueueReason::NotAWorktree,
                    format!(
                        "{} sits inside {}: {}",
                        config.bob_dir.display(),
                        toplevel.display(),
                        ob::NOT_OWN_REPOSITORY
                    ),
                ));
            }
            Ok(ob::VaultGitRoot::NotWorktree) | Err(_) => {
                return Err(QueueFailure::new(
                    QueueReason::NotAWorktree,
                    format!(
                        "{} is not a Git worktree",
                        config.bob_dir.display()
                    ),
                ));
            }
        }
        // A filing that stopped half way is taken back before anything reads
        // or publishes what there is of it.
        let recovered = crate::native::vault_rewrite::recover_pending(
            &config.bob_dir,
            &child_env,
        )
        .map_err(|failure| {
            QueueFailure::new(QueueReason::Refused, failure.message)
        })?;
        if let Some(warning) = recovered {
            progress(&warning);
        }
        let scan = super::acquire_scan_writer_lock_with_timeout_and_wait(
            scan_wait,
            || progress("waiting for another bob ref scan to finish…"),
        )
        .map_err(|error| {
            QueueFailure::new(QueueReason::ScanBusy, error.to_string())
        })?;
        Ok(Self {
            _scan_lock: scan,
            _maintenance_lock: maintenance,
            child_env,
        })
    }

    fn pre_sync(
        &self,
        skip_untracked: &[PathBuf],
    ) -> std::result::Result<(), QueueFailure> {
        let report = vault_sync::run_cycle_with_existing_lock_report_skipping(
            &self.child_env,
            true,
            skip_untracked,
        );
        if report.ok && report.conflicts.is_empty() {
            return Ok(());
        }
        let is_network =
            report.conflicts.is_empty() && report.error_kind == Some("network");
        let detail = if report.conflicts.is_empty() {
            report
                .error
                .unwrap_or_else(|| "vault-sync reported failure".to_string())
        } else {
            format!("vault sync conflict in {}", report.conflicts.join(", "))
        };
        let failure = QueueFailure::new(QueueReason::PreSyncFailed, detail);
        if is_network {
            Err(failure.with_kind("network"))
        } else {
            Err(failure)
        }
    }

    fn post_sync(&self) -> String {
        let report = vault_sync::run_cycle_with_existing_lock_report(
            &self.child_env,
            true,
        );
        if !report.conflicts.is_empty() {
            return format!(
                "pushed with conflicts in {} (see _conflicts/sync_conflicts.md)",
                report.conflicts.join(", ")
            );
        }
        if !report.ok {
            return format!(
                "push pending ({}); background vault-sync will publish it",
                report.error.unwrap_or_else(|| "push failed".to_string())
            );
        }
        "pushed".to_string()
    }

    fn ingest(
        &self,
        config: &Config,
        unit: &IntakeUnit,
        producer: &str,
        expected_source_pointer: Option<&str>,
        event_root_edit: Option<&EventRootEdit>,
        occurrence_guard: Option<&MeetingOccurrenceGuard>,
        book_birth: Option<crate::native::books::BookBirthRequest>,
        birth_minute: Option<chrono::NaiveDateTime>,
        relate_to: Option<&RelateTo>,
    ) -> std::result::Result<Ingested, IngestFailure> {
        // Locked reread recheck before any move/task/note mutation: when
        // another host filed the whole-bundle name after queue time,
        // refuse filing and preserve the queued source for recovery.
        if !matches!(unit, IntakeUnit::Audio { .. }) {
            let occupants = recheck_reread_occupancy(
                config,
                unit.library_pdf(),
                &reread_own_files(unit),
            )
            .map_err(|error| {
                IngestFailure::Queued(QueueFailure::new(
                    QueueReason::Refused,
                    error.to_string(),
                ))
            })?;
            if !occupants.is_empty() {
                return Err(IngestFailure::Queued(reread_collision(
                    unit.library_pdf(),
                    occupants,
                )));
            }
        }
        let mut moves =
            unit_moves(config, unit).map_err(IngestFailure::Queued)?;
        validate_unit_collisions(config, unit, &moves)
            .map_err(IngestFailure::Queued)?;
        validate_move_sizes(&moves).map_err(IngestFailure::Queued)?;
        perform_moves(&mut moves).map_err(IngestFailure::Queued)?;

        let pdf = unit.library_pdf().to_path_buf();
        let mut plan = match plan_single_pdf_sync(
            config,
            &pdf,
            SyncOptions {
                dry_run: false,
                write_pdf: false,
                prefer: None,
                ignore_unannotated_sidecar: false,
                book_birth,
                birth_minute,
            },
        ) {
            Ok(plan) => plan,
            Err(error) => {
                return rollback_or_queue(
                    &mut moves,
                    QueueFailure::new(
                        queue_reason_for_plan_error(&error),
                        error.to_string(),
                    ),
                );
            }
        };
        if let Some(expected) = expected_source_pointer {
            if let Some(error) = source_pointer_mismatch(
                "planned reference note",
                expected,
                plan.stable_metadata.source_markdown.as_deref(),
            ) {
                return rollback_or_queue(
                    &mut moves,
                    QueueFailure::new(QueueReason::Refused, error),
                );
            }
            let saved =
                super::source_store::read_store(&config.bob_dir, expected);
            let saved_for_pdf = saved.catalog.as_ref().is_some_and(|catalog| {
                catalog.pdf.sha256 == plan.marker.source_pdf_sha256
            });
            if saved.bytes.is_none() || !saved_for_pdf {
                let detail = saved.detail.unwrap_or_else(|| {
                    "saved catalog does not match the installed PDF digest"
                        .to_string()
                });
                return rollback_or_queue(
                    &mut moves,
                    QueueFailure::new(
                        QueueReason::Refused,
                        format!(
                            "saved-source pointer {expected} failed verification before ingest: {detail}"
                        ),
                    ),
                );
            }
        }
        let refused = |error: CommandError| {
            QueueFailure::new(QueueReason::Refused, error.to_string())
        };
        match super::reading_queue::route(config, &plan) {
            Ok(Route::Direct) => {}
            Ok(Route::Queue) => plan.queues_reading = true,
            Ok(Route::Wait(reason)) => {
                return rollback_or_queue(
                    &mut moves,
                    QueueFailure::new(QueueReason::NoteQueuePending, reason),
                );
            }
            Err(error) => return rollback_or_queue(&mut moves, refused(error)),
        }
        let relation = relate_to
            .map(|wanted| wanted.for_plan(config, &self.child_env, &plan));
        plan.reading_link = relation.clone().and_then(Relation::ok);
        if let Err(error) = ensure_safe_to_write(config, iter::once(&plan)) {
            return rollback_or_queue(
                &mut moves,
                QueueFailure::new(QueueReason::Refused, error.to_string()),
            );
        }
        // Meeting identity recheck: every fresh meeting ingest rechecks
        // Google event ID or resolved Event Task identity under the locks
        // after pre-sync, whether or not a root edit is planned.
        if let Some(guard) = occurrence_guard
            && let Err(failure) = verify_meeting_occurrence(config, guard)
        {
            return rollback_or_queue(&mut moves, failure);
        }
        // Meeting re-root preconditions, checked under the intake locks
        // after the pre-sync pull and before any mutation. A changed event
        // row, a newly filed meeting, an unresolvable parent, a dirty
        // daily note, or a malformed root refuses without touching the
        // daily note.
        let root_preimage: Option<(PathBuf, Vec<u8>)> =
            if let Some(edit) = event_root_edit {
                match verify_event_root_edit(config, edit) {
                    Ok(preimage) => Some(preimage),
                    Err(failure) => {
                        return rollback_or_queue(&mut moves, failure);
                    }
                }
            } else {
                None
            };
        // Dirty-target guard for the daily note itself: an uncommitted
        // edit to the event note refuses rather than rebasing the
        // in-place root change on top of it.
        if let Some(edit) = event_root_edit
            && let Err(failure) = ensure_daily_note_clean(config, edit)
        {
            return rollback_or_queue(&mut moves, failure);
        }
        // Capture before `execute_pdf_sync`: routed intents drop out of
        // `scoped_write_path_set` once their destination already contains
        // the candidate identity.
        let mut path_set = scoped_write_path_set(config, &plan).write_paths;
        // Birth-only `source_markdown` store files join the scoped ingest
        // commit after the dirty-target guard. They are never part of
        // `scoped_write_path_set` (the guard refuses untracked paths); when
        // the pre-sync already committed them, adding them is a no-op and
        // ignored paths are filtered with a warning below.
        if let Some(pointer) = plan.stable_metadata.source_markdown.as_deref() {
            let source_abs = config.bob_dir.join(pointer);
            path_set.insert(source_abs.clone());
            if let Some(parent) = source_abs.parent() {
                path_set.insert(parent.join("code.json"));
            }
            path_set.extend(
                super::source_store::carried_paths_for_pdf(
                    &config.bob_dir,
                    pointer,
                    &plan.marker.source_pdf_sha256,
                )
                .into_iter()
                .map(|relative| config.bob_dir.join(relative)),
            );
        }
        if let Some(pointer) = plan.stable_metadata.source_chapters.as_deref() {
            path_set.insert(config.bob_dir.join(pointer));
        }
        let mut session = MarkerWriteSession::for_explicit_write()
            .map_err(|error| IngestFailure::Incomplete(error.to_string()))?;
        let write = match execute_pdf_sync(
            config,
            &plan,
            &mut RunWriteState::default(),
            &mut session,
        ) {
            Ok(PdfSyncOutcome::Written(report)) => report,
            Ok(PdfSyncOutcome::Held(hold)) => {
                return rollback_or_queue(
                    &mut moves,
                    QueueFailure::new(QueueReason::Refused, hold.message),
                );
            }
            Err(error) => {
                if git_changes_only_moved_files(config, &self.child_env, &moves)
                {
                    return rollback_or_queue(
                        &mut moves,
                        QueueFailure::new(
                            QueueReason::Refused,
                            error.to_string(),
                        ),
                    );
                }
                return Err(IngestFailure::Incomplete(format!(
                    "ingest stopped after moving the PDF into lib/: {error}"
                )));
            }
        };

        // The meeting re-root lands only on successful ingest, inside the
        // same scoped commit. Queued, held, or incomplete ingest leaves the
        // daily note untouched; the queued drain never replays the intent.
        let mut applied_root: Option<Vec<u8>> = None;
        if let Some(edit) = event_root_edit {
            let daily_abs = config.bob_dir.join(&edit.path);
            path_set.insert(daily_abs.clone());
            if let Err(error) = apply_event_root_edit(&daily_abs, edit) {
                // Restore the preimage so a failed in-place edit never
                // leaves a half-written event row behind.
                if let Some((restore_path, before)) = root_preimage.as_ref() {
                    let _ = fs::write(restore_path, before);
                }
                return Err(IngestFailure::Incomplete(error));
            }
            applied_root = fs::read(&daily_abs).ok();
        }

        let note = plan.note_path.clone();
        if let Some(expected) = expected_source_pointer {
            let persisted = match super::frontmatter::read_note(&note) {
                Ok(note) => note
                    .frontmatter_value(FIELD_SOURCE_MARKDOWN)
                    .and_then(|value| value.as_string().map(str::to_string)),
                Err(error) => {
                    restore_event_root_if_unchanged(
                        root_preimage.as_ref(),
                        applied_root.as_deref(),
                    );
                    return Err(IngestFailure::Incomplete(format!(
                        "saved-source pointer verification could not read the persisted reference note {}: {error}",
                        note.display()
                    )));
                }
            };
            if let Some(error) = source_pointer_mismatch(
                "persisted reference note",
                expected,
                persisted.as_deref(),
            ) {
                restore_event_root_if_unchanged(
                    root_preimage.as_ref(),
                    applied_root.as_deref(),
                );
                return Err(IngestFailure::Incomplete(error));
            }
        }
        for moved in &moves {
            path_set.insert(moved.to.clone());
        }
        let (paths, ignored) =
            filter_ignored_paths(&config.bob_dir, &self.child_env, path_set);
        let subject = intake_commit_subject(producer, unit, config);
        // The vault may ignore the queue, but the reference is not whole
        // without the change that adds its task.
        let stream = plan
            .queues_reading
            .then(|| super::reading_queue::stream_path(config));
        let (commit_sha, commit_warning) = match ob::commit_paths_with(
            &config.bob_dir,
            &self.child_env,
            &subject,
            &paths,
            stream.as_slice(),
        ) {
            Ok(Some(sha)) => (Some(sha), None),
            Ok(None) => (None, None),
            Err(error) => (None, Some(error)),
        };
        let task = task_destination_and_id(config, &plan, &write);
        let adopted =
            write.reading_created.is_none() && plan.reading_located.is_some();
        let task_queued = plan.queues_reading
            || (adopted
                && plan
                    .reading_located
                    .as_ref()
                    .is_some_and(|task| task.queued.is_some()));
        let _ = super::book_birth::clear_pending_intent(config, &pdf);
        Ok(Ingested {
            pdf,
            note,
            task_destination: task.as_ref().map(|(path, _)| path.clone()),
            task_block_id: task.map(|(_, id)| id),
            task_queued,
            relation,
            adopted,
            commit_sha,
            commit_warning,
            sync_status: String::new(),
            title: note_title(&plan.pdf, &plan.synced_projection),
            ref_type: plan.stable_metadata.ref_type.clone(),
            source_pdf: plan.stable_metadata.source_pdf.clone(),
            moved: moves
                .iter()
                .map(|moved| (moved.from.clone(), moved.to.clone()))
                .collect(),
            write,
            ignored_paths: ignored,
        })
    }
}

pub(super) struct Ingested {
    pdf: PathBuf,
    pub(super) note: PathBuf,
    task_destination: Option<PathBuf>,
    task_block_id: Option<String>,
    task_queued: bool,
    relation: Option<Relation>,
    adopted: bool,
    commit_sha: Option<String>,
    commit_warning: Option<String>,
    sync_status: String,
    pub(super) write: SyncWriteReport,
    pub(super) title: String,
    pub(super) ref_type: Option<String>,
    pub(super) source_pdf: String,
    pub(super) moved: Vec<(PathBuf, PathBuf)>,
    ignored_paths: Vec<PathBuf>,
}

enum IngestFailure {
    Queued(QueueFailure),
    Incomplete(String),
}

fn unit_ref_type_and_stem(
    config: &Config,
    unit: &IntakeUnit,
) -> Option<(String, String)> {
    let pdf = unit.library_pdf();
    let rel = pdf
        .strip_prefix(&config.lib_dir)
        .ok()
        .or_else(|| pdf.strip_prefix(&config.xlib_dir).ok())?;
    if rel.components().count() != 2 {
        return None;
    }
    let ref_type = rel.parent()?.to_str()?.to_string();
    let stem = rel.file_stem()?.to_str()?.to_string();
    if ref_type.is_empty() || stem.is_empty() {
        None
    } else {
        Some((ref_type, stem))
    }
}

fn pending_pre_sync_paths(
    config: &Config,
    unit: &IntakeUnit,
    expected_source_pointer: Option<&str>,
) -> Vec<PathBuf> {
    let pdf = unit_pdf_for_pending(unit);
    let Ok(digest) = super::io::sha256_file(pdf) else {
        return Vec::new();
    };
    let pointer = if let Some(pointer) = expected_source_pointer {
        pointer.to_string()
    } else {
        let Some((ref_type, stem)) = unit_ref_type_and_stem(config, unit)
        else {
            return Vec::new();
        };
        match super::source_store::find_birth_store(
            &config.bob_dir,
            &ref_type,
            &stem,
            &digest,
        ) {
            Some(pointer) => pointer,
            None => return Vec::new(),
        }
    };
    super::source_store::pending_ingest_paths(
        &config.bob_dir,
        &pointer,
        &digest,
    )
}

fn pending_pre_sync_paths_for_units(
    config: &Config,
    units: &[IntakeUnit],
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for unit in units {
        paths.extend(pending_pre_sync_paths(config, unit, None));
    }
    paths.sort();
    paths.dedup();
    paths
}

fn unit_pdf_for_pending(unit: &IntakeUnit) -> &Path {
    match unit {
        IntakeUnit::Pdf {
            source,
            destination,
        } => {
            if destination.is_file() {
                destination
            } else {
                source
            }
        }
        IntakeUnit::LibraryPdf { pdf } => pdf,
        IntakeUnit::Audio { pdf, .. } => pdf,
    }
}

fn persist_queued_book_birth(
    config: &Config,
    pdf: &Path,
    book_birth: Option<&crate::native::books::BookBirthRequest>,
) -> std::result::Result<(), String> {
    let Some(request) = book_birth else {
        return Ok(());
    };
    if matches!(request, crate::native::books::BookBirthRequest::Automatic) {
        return Ok(());
    }
    super::book_birth::persist_pending_intent(config, pdf, request)
        .map_err(|error| error.to_string())
}

fn queue_intake(
    config: &Config,
    unit: &IntakeUnit,
    request: &IntakeRequest<'_>,
    path: PathBuf,
    reason: QueueReason,
    detail: String,
) -> IntakeOutcome {
    match persist_queued_book_birth(
        config,
        unit_pdf_for_pending(unit),
        request.book_birth.as_ref(),
    ) {
        Ok(()) => IntakeOutcome::Queued {
            path,
            reason,
            detail,
        },
        Err(error) => IntakeOutcome::Incomplete { error },
    }
}

fn queue_reason_for_plan_error(error: &CommandError) -> QueueReason {
    if error.code == Some("needs_write_pdfs") {
        QueueReason::NeedsWritePdfs
    } else {
        QueueReason::Refused
    }
}

fn source_pointer_mismatch(
    stage: &str,
    expected: &str,
    actual: Option<&str>,
) -> Option<String> {
    if actual == Some(expected) {
        return None;
    }
    Some(format!(
        "saved-source pointer mismatch in {stage}: expected {expected}, found {}",
        actual.unwrap_or("missing")
    ))
}

fn ignored_path_warning(path: &Path) -> String {
    format!(
        "warning: skipped ignored intake write path {}",
        path.display()
    )
}

struct MovedFile {
    from: PathBuf,
    to: PathBuf,
}

/// Why intake cannot file into `config`'s vault, if it cannot: the same
/// identity check an intake session runs before any lock or sync, which
/// syncs `BOB_DIR` rather than the `-b` vault.
pub(super) fn vault_identity_problem(config: &Config) -> Option<String> {
    validate_vault_identity(config)
        .err()
        .map(|failure| failure.detail)
}

fn validate_vault_identity(
    config: &Config,
) -> std::result::Result<(), QueueFailure> {
    let actual = fs::canonicalize(&config.bob_dir).map_err(|error| {
        QueueFailure::new(
            QueueReason::OutsideVault,
            format!("resolve vault {}: {error}", config.bob_dir.display()),
        )
    })?;
    if let Some(detail) = vault_sync::vault_identity_problem(&actual) {
        return Err(QueueFailure::new(QueueReason::OtherVault, detail));
    }
    for (name, path) in [
        ("lib_dir", &config.lib_dir),
        ("ref_dir", &config.ref_dir),
        ("xlib_dir", &config.xlib_dir),
    ] {
        let resolved = canonicalize_with_missing(path).map_err(|error| {
            QueueFailure::new(
                QueueReason::OutsideVault,
                format!("resolve {name} {}: {error}", path.display()),
            )
        })?;
        if !resolved.starts_with(&actual) {
            return Err(QueueFailure::new(
                QueueReason::OutsideVault,
                format!(
                    "{name} resolves outside {}: {}",
                    actual.display(),
                    resolved.display()
                ),
            ));
        }
    }
    Ok(())
}

fn canonicalize_with_missing(path: &Path) -> std::io::Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut ancestor = absolute.as_path();
    let mut suffix = Vec::new();
    while !ancestor.exists() {
        let name = ancestor.file_name().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("no existing ancestor for {}", path.display()),
            )
        })?;
        suffix.push(name.to_os_string());
        ancestor = ancestor.parent().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("no existing ancestor for {}", path.display()),
            )
        })?;
    }
    let mut canonical = fs::canonicalize(ancestor)?;
    for component in suffix.iter().rev() {
        canonical.push(component);
    }
    Ok(super::stamp::normalize_lexically(&canonical))
}

fn intake_lock_waits() -> (Duration, Duration) {
    match bob_env::var(ENV_INTAKE_LOCK_WAIT_SECONDS)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(Duration::from_secs)
    {
        Some(wait) => (wait, wait),
        None => (DEFAULT_MAINTENANCE_WAIT, DEFAULT_SCAN_WAIT),
    }
}

fn unit_moves(
    config: &Config,
    unit: &IntakeUnit,
) -> std::result::Result<Vec<MovedFile>, QueueFailure> {
    let planned = match unit {
        IntakeUnit::Pdf { source, .. } => {
            let plan = plan_single_xlib_pdf_intake(config, source).map_err(
                |error| {
                    QueueFailure::new(QueueReason::Refused, error.to_string())
                },
            )?;
            std::iter::once((plan.source, plan.destination))
                .chain(plan.companions)
                .collect::<Vec<_>>()
        }
        IntakeUnit::LibraryPdf { .. } => Vec::new(),
        IntakeUnit::Audio {
            source,
            destination,
            ..
        } => {
            vec![(source.clone(), destination.clone())]
        }
    };
    Ok(planned
        .into_iter()
        .map(|(from, to)| MovedFile { from, to })
        .collect())
}

/// Recheck complete reread occupancy under the intake locks, after
/// lock-taking and pre-sync and before any move/task/note mutation. Only
/// `<base>__vN` stems probe; ordinary births keep the existing collision
/// checks. The whole-bundle set (notes, PDFs, sidecars, `.textbundle`,
/// companion audio, `.assets/`, and case-insensitive reference ids across
/// every type under `ref/`, `lib/`, and `xlib/`) is rechecked minus the
/// queued unit's own files. A taken name refuses filing with a
/// collision/nothing-filed report and preserves the queued source for
/// recovery; it never re-uses the occupant or leaves a marker id
/// different from its stem.
pub(super) fn recheck_reread_occupancy(
    config: &Config,
    pdf: &Path,
    own: &[PathBuf],
) -> Result<Vec<PathBuf>> {
    let Some(stem) = pdf.file_stem().and_then(|stem| stem.to_str()) else {
        return Ok(Vec::new());
    };
    if split_reread_stem(stem).is_none() {
        return Ok(Vec::new());
    }
    let ref_type = pdf_path_metadata(config, pdf)?.ref_type;
    let Some(ref_type) = ref_type else {
        return Ok(Vec::new());
    };
    let occupancy = DefaultTargetOccupancy::build(config, &ref_type)?;
    let mut occupants = occupancy.occupants_except(stem, own);
    occupants.sort();
    Ok(occupants)
}

fn reread_collision(pdf: &Path, mut occupants: Vec<PathBuf>) -> QueueFailure {
    let stem = pdf
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("<unknown>");
    occupants.sort();
    QueueFailure::new(
        QueueReason::Collision,
        format!(
            "reread {stem} is already filed ({}); nothing filed, queued source preserved",
            occupants
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
        ),
    )
}

/// The queued unit's own files, ignored by the locked reread recheck:
/// queued sources plus their same-stem companions, and already-placed
/// library destinations (which do not exist yet for queued PDFs, but are
/// harmless to list).
pub(super) fn reread_own_files(unit: &IntakeUnit) -> Vec<PathBuf> {
    if let IntakeUnit::Audio {
        source,
        destination,
        ..
    } = unit
    {
        return vec![source.clone(), destination.clone()];
    }
    let (primary, secondary) = match unit {
        IntakeUnit::Pdf {
            source,
            destination,
        } => (source, Some(destination)),
        IntakeUnit::LibraryPdf { pdf } => (pdf, None),
        IntakeUnit::Audio { .. } => unreachable!("handled above"),
    };
    let mut own = vec![primary.clone()];
    let mut bases = vec![primary.clone()];
    if let Some(other) = secondary {
        own.push(other.clone());
        bases.push(other.clone());
    }
    for base in &bases {
        for extension in ["md", "textbundle"] {
            own.push(base.with_extension(extension));
        }
        for extension in AUDIO_COMPANION_EXTENSIONS {
            own.push(base.with_extension(extension));
        }
    }
    own
}

fn validate_unit_collisions(
    config: &Config,
    unit: &IntakeUnit,
    moves: &[MovedFile],
) -> std::result::Result<(), QueueFailure> {
    let collision = |path: &Path| {
        QueueFailure::new(
            QueueReason::Collision,
            format!("destination already exists: {}", path.display()),
        )
    };
    for moved in moves {
        if moved.to.exists() {
            return Err(collision(&moved.to));
        }
    }
    let pdf = unit.library_pdf();
    if matches!(unit, IntakeUnit::Pdf { .. }) {
        for sidecar in library_destination_sidecars(pdf) {
            if sidecar.exists() {
                return Err(collision(&sidecar));
            }
        }
        for extension in AUDIO_COMPANION_EXTENSIONS {
            let audio = pdf.with_extension(extension);
            if audio.exists() && !moves.iter().any(|moved| moved.to == audio) {
                return Err(collision(&audio));
            }
        }
    }
    if let IntakeUnit::Audio { .. } = unit
        && !pdf.with_extension("pdf").is_file()
    {
        return Err(QueueFailure::new(
            QueueReason::Collision,
            format!(
                "matching library PDF is missing: {}",
                pdf.with_extension("pdf").display()
            ),
        ));
    }
    let note = ref_note_path(config, pdf).map_err(|error| {
        QueueFailure::new(QueueReason::Refused, error.to_string())
    })?;
    if note.exists() && matches!(unit, IntakeUnit::Pdf { .. }) {
        return Err(collision(&note));
    }
    Ok(())
}

fn validate_move_sizes(
    moves: &[MovedFile],
) -> std::result::Result<(), QueueFailure> {
    for moved in moves {
        let metadata = fs::metadata(&moved.from).map_err(|error| {
            QueueFailure::new(
                QueueReason::Refused,
                format!("stat {}: {error}", moved.from.display()),
            )
        })?;
        if metadata.len() >= vault_sync::LARGE_FILE_LIMIT_BYTES {
            return Err(QueueFailure::new(
                QueueReason::TooLarge,
                format!(
                    "{} is {} bytes; vault-sync's limit is 95 MiB",
                    moved.from.display(),
                    metadata.len()
                ),
            ));
        }
    }
    Ok(())
}

fn perform_moves(
    moves: &mut Vec<MovedFile>,
) -> std::result::Result<(), QueueFailure> {
    let mut completed = Vec::new();
    for moved in moves.iter() {
        if let Some(parent) = moved.to.parent()
            && let Err(error) = fs::create_dir_all(parent)
        {
            let detail = format!("create {}: {error}", parent.display());
            return Err(rollback_moves(&mut completed, detail));
        }
        if let Err(error) = super::io::rename_no_replace(&moved.from, &moved.to)
        {
            let detail = format!(
                "move {} to {}: {error}",
                moved.from.display(),
                moved.to.display()
            );
            return Err(rollback_moves(&mut completed, detail));
        }
        completed.push(MovedFile {
            from: moved.from.clone(),
            to: moved.to.clone(),
        });
    }
    *moves = completed;
    Ok(())
}

fn rollback_moves(moves: &mut Vec<MovedFile>, detail: String) -> QueueFailure {
    let mut rollback_errors = Vec::new();
    for moved in moves.iter().rev() {
        if let Some(parent) = moved.from.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Err(error) = super::io::rename_no_replace(&moved.to, &moved.from)
        {
            rollback_errors.push(format!(
                "{} -> {}: {error}",
                moved.to.display(),
                moved.from.display()
            ));
        }
    }
    moves.clear();
    let detail = if rollback_errors.is_empty() {
        detail
    } else {
        format!("{detail}; rollback failed: {}", rollback_errors.join(", "))
    };
    QueueFailure::new(QueueReason::Refused, detail)
}

fn rollback_or_queue<T>(
    moves: &mut Vec<MovedFile>,
    failure: QueueFailure,
) -> std::result::Result<T, IngestFailure> {
    let reason = failure.reason;
    let detail = failure.detail;
    let rollback = rollback_moves(moves, detail);
    Err(IngestFailure::Queued(QueueFailure::new(
        reason,
        rollback.detail,
    )))
}

fn git_changes_only_moved_files(
    config: &Config,
    child_env: &ob::ChildEnv,
    moves: &[MovedFile],
) -> bool {
    let Ok(output) = ob::git_command(&config.bob_dir, child_env)
        .args(["status", "--porcelain=v1", "--untracked-files=all", "-z"])
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let allowed = moves
        .iter()
        .filter_map(|moved| moved.to.strip_prefix(&config.bob_dir).ok())
        .map(Path::to_path_buf)
        .collect::<BTreeSet<_>>();
    output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
        .all(|record| {
            record
                .get(3..)
                .and_then(|path| std::str::from_utf8(path).ok())
                .map(Path::new)
                .is_some_and(|path| allowed.contains(path))
        })
}

fn filter_ignored_paths(
    vault: &Path,
    child_env: &ob::ChildEnv,
    paths: BTreeSet<PathBuf>,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut included = Vec::new();
    let mut ignored = Vec::new();
    for path in paths {
        let relative = path.strip_prefix(vault).unwrap_or(&path);
        let result = ob::git_check_ignore_command(vault, child_env)
            .arg("-q")
            .arg("--")
            .arg(relative)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if result.is_ok_and(|status| status.success()) {
            ignored.push(path);
        } else {
            included.push(relative.to_path_buf());
        }
    }
    (included, ignored)
}

fn task_destination_and_id(
    config: &Config,
    plan: &PdfSyncPlan,
    write: &SyncWriteReport,
) -> Option<(PathBuf, String)> {
    let outcome = write
        .reading_created
        .as_ref()
        .or(write.reading_updated.as_ref());
    if let Some(outcome) = outcome {
        return Some((config.bob_dir.join(&outcome.dest), outcome.id.clone()));
    }
    plan.reading_located.as_ref().and_then(|located| {
        located
            .block_id
            .clone()
            .map(|id| (config.bob_dir.join(&located.path), id))
    })
}

fn intake_commit_subject(
    producer: &str,
    unit: &IntakeUnit,
    config: &Config,
) -> String {
    let pdf = unit.library_pdf();
    let relative = pdf.strip_prefix(&config.lib_dir).unwrap_or(pdf);
    let reference = relative
        .components()
        .find_map(|component| match component {
            std::path::Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .unwrap_or("reference");
    let stem = pdf
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("reference");
    match unit {
        IntakeUnit::Audio { .. } => {
            format!("{producer}: attach audio {reference}/{stem}")
        }
        _ => format!("{producer}: ingest {reference}/{stem}"),
    }
}

/// Recheck that no other host filed this occurrence after preparation.
/// Identity is the Google event id or the Event Task `(path, ^id)`, never
/// the notes filename.
fn verify_meeting_occurrence(
    config: &Config,
    guard: &MeetingOccurrenceGuard,
) -> std::result::Result<(), QueueFailure> {
    let filed = crate::native::meetings::filed_notes_index(&config.bob_dir);
    let already_filed = guard
        .event_id
        .as_deref()
        .and_then(|event_id| filed.by_event_id.get(event_id))
        .is_some()
        || filed
            .by_target
            .contains_key(&(guard.path.clone(), guard.block_id.clone()));
    if already_filed {
        return Err(QueueFailure::new(
            QueueReason::Refused,
            "meeting notes are already filed for this occurrence".to_string(),
        ));
    }
    Ok(())
}

/// Restore a meeting re-root only when the daily note still holds the
/// bytes this transaction wrote. Independently changed bytes stay put.
fn restore_event_root_if_unchanged(
    preimage: Option<&(PathBuf, Vec<u8>)>,
    applied: Option<&[u8]>,
) {
    let Some((path, before)) = preimage else {
        return;
    };
    let Some(applied) = applied else {
        return;
    };
    let Ok(current) = fs::read(path) else {
        return;
    };
    if current != applied {
        return;
    }
    let _ = fs::write(path, before);
}

/// Verify a meeting re-root before any vault mutation. The checks run
/// under the intake locks after the pre-sync pull: the daily note must
/// still contain the exact expected event row, the root transition must
/// still be a missing-or-inbox to explicit-parent move, the meeting must
/// still be unfiled, and the chosen parent must still resolve. Returns the
/// daily-note absolute path and its pre-edit bytes for rollback handling.
/// A changed event or a newly filed meeting queues without touching the
/// daily note.
fn verify_event_root_edit(
    config: &Config,
    edit: &EventRootEdit,
) -> std::result::Result<(PathBuf, Vec<u8>), QueueFailure> {
    let refused =
        |detail: String| QueueFailure::new(QueueReason::Refused, detail);
    // The chosen parent must still be an eligible filing parent; an
    // unresolvable parent is never written into the event row.
    if crate::native::parent_notes::resolve_parent(&config.bob_dir, &edit.to)
        .is_err()
    {
        return Err(refused(format!(
            "meeting parent `{}` no longer resolves; re-root refused",
            edit.to
        )));
    }
    verify_meeting_occurrence(
        config,
        &MeetingOccurrenceGuard {
            event_id: edit.event_id.clone(),
            path: edit.path.clone(),
            block_id: edit.block_id.clone(),
        },
    )?;
    let absolute = config.bob_dir.join(&edit.path);
    let before = fs::read(&absolute).map_err(|error| {
        refused(format!(
            "could not read the event note {}: {error}",
            absolute.display()
        ))
    })?;
    let text = String::from_utf8(before.clone()).map_err(|_| {
        refused(format!(
            "the event note {} is not valid UTF-8",
            absolute.display()
        ))
    })?;
    let current =
        text.lines()
            .nth(edit.line.saturating_sub(1))
            .ok_or_else(|| {
                refused(
                    "the selected Event Task moved while it was being prepared"
                        .to_string(),
                )
            })?;
    if current != edit.expected_line {
        let current_sha = super::source_store::sha256_hex(&before);
        return Err(refused(format!(
            "the selected event changed while it was being prepared (expected sha {}, found {current_sha}); re-root refused",
            edit.expected_file_sha256
        )));
    }
    match crate::native::task_root::parse_task_root(current) {
        crate::native::task_root::TaskRootState::Repair { .. } => {
            return Err(refused(
                "the event has a malformed root field and cannot be re-rooted safely"
                    .to_string(),
            ));
        }
        crate::native::task_root::TaskRootState::Set { .. } => {
            // An edit is only created for a missing or inbox root. The
            // exact-line check above already proves the row still carries
            // the prepared `from` value; reject here if the prepared
            // transition itself was never an inbox/missing re-root.
            if !edit.from_is_inbox && edit.from.is_some() {
                return Err(refused(
                    "the event root is no longer a missing or inbox root; re-root refused"
                        .to_string(),
                ));
            }
        }
        crate::native::task_root::TaskRootState::None => {
            if edit.from.is_some() {
                return Err(refused(
                    "the event root changed while it was being prepared; re-root refused"
                        .to_string(),
                ));
            }
        }
    }
    Ok((absolute, before))
}

/// Refuse a re-root onto a dirty daily note rather than rebasing the
/// in-place `[root::]` edit on top of uncommitted user changes.
fn ensure_daily_note_clean(
    config: &Config,
    edit: &EventRootEdit,
) -> std::result::Result<(), QueueFailure> {
    let absolute = config.bob_dir.join(&edit.path);
    let status = git_status(config, &[absolute]).map_err(|error| {
        QueueFailure::new(QueueReason::Refused, error.to_string())
    })?;
    match status {
        GitStatus::Worktree { entries } if !entries.is_empty() => {
            Err(QueueFailure::new(
                QueueReason::Refused,
                format!(
                    "refusing to re-root a dirty event note: {}",
                    edit.path.display()
                ),
            ))
        }
        _ => Ok(()),
    }
}

/// Apply the checked in-place root edit with the shared gcal renderer so
/// the Google-owned badge span is preserved. Never uses
/// `task_root::set_task_root`, which would move `[buffer::]` out of the
/// hashed span.
fn apply_event_root_edit(
    daily_abs: &Path,
    edit: &EventRootEdit,
) -> std::result::Result<(), String> {
    let before = fs::read(daily_abs).map_err(|error| {
        format!("read event note {}: {error}", daily_abs.display())
    })?;
    let text = String::from_utf8(before).map_err(|_| {
        format!("the event note {} is not valid UTF-8", daily_abs.display())
    })?;
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let index = edit.line.saturating_sub(1);
    if index >= lines.len() {
        return Err(
            "the selected Event Task moved while it was being prepared"
                .to_string(),
        );
    }
    if lines[index] != edit.expected_line {
        return Err("the selected event changed while it was being prepared"
            .to_string());
    }
    let next = crate::native::gcal::render::set_row_metadata(
        &lines[index],
        Some(&edit.to),
        false,
    );
    if next == lines[index] {
        return Err(format!(
            "re-root of {} to `{}` changed nothing; refusing",
            edit.path.display(),
            edit.to
        ));
    }
    lines[index] = next;
    let mut output = lines.join("\n");
    if text.ends_with('\n') {
        output.push('\n');
    }
    fs::write(daily_abs, output).map_err(|error| {
        format!("write event note {}: {error}", daily_abs.display())
    })?;
    Ok(())
}

/// Producer name in the commit subject of every queue drain.
const DRAIN_PRODUCER: &str = "bob ref scan";

/// One queued intake item and what the drain did with it.
pub(super) enum DrainItem {
    Filed {
        unit: IntakeUnit,
        ingested: Box<Ingested>,
    },
    Queued {
        unit: IntakeUnit,
        reason: QueueReason,
        detail: String,
    },
    Incomplete {
        unit: IntakeUnit,
        error: String,
    },
}

/// Everything one drain did, in queue order.
pub(super) struct DrainReport {
    pub(super) items: Vec<DrainItem>,
    /// The single closing sync: `pushed`, `push pending (…)`, or conflicts.
    /// `None` when nothing was filed.
    pub(super) sync_status: Option<String>,
}

impl DrainReport {
    pub(super) fn filed(
        &self,
    ) -> impl Iterator<Item = (&IntakeUnit, &Ingested)> {
        self.items.iter().filter_map(|item| match item {
            DrainItem::Filed { unit, ingested } => {
                Some((unit, ingested.as_ref()))
            }
            _ => None,
        })
    }

    pub(super) fn filed_count(&self) -> usize {
        self.filed().count()
    }

    /// Items still waiting in `xlib/`: queued by a reason, or stopped
    /// mid-ingest.
    pub(super) fn stuck_count(&self) -> usize {
        self.items.len() - self.filed_count()
    }
}

/// What a dry run reports for one queued item.
pub(super) enum QueuePreview {
    Would {
        unit: IntakeUnit,
        note: PathBuf,
    },
    WouldQueue {
        unit: IntakeUnit,
        reason: QueueReason,
        detail: String,
    },
}

pub(super) enum IntakeOnlyRun {
    /// `xlib/` holds nothing to file; no lock was taken and nothing synced.
    Empty,
    Preview(Vec<QueuePreview>),
    Drained(DrainReport),
}

fn xlib_relative(config: &Config, path: &Path) -> Result<PathBuf> {
    path.strip_prefix(&config.xlib_dir)
        .map(Path::to_path_buf)
        .map_err(|error| {
            CommandError::new(format!(
                "derive xlib-relative path for {}: {error}",
                path.display()
            ))
        })
}

/// Every queued item, sorted: each xlib PDF as one unit (its companions and
/// same-stem audio ride along) in filing order (a `<base>__vN` reread after
/// its lower readings), then each xlib audio file whose library PDF
/// already exists. Audio without any PDF is not drainable and is skipped.
/// Takes no locks.
pub(super) fn enumerate_queue(config: &Config) -> Result<Vec<IntakeUnit>> {
    if !config.xlib_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut pdfs = Vec::new();
    collect_pdf_paths_from_dir(&config.xlib_dir, &mut pdfs)?;
    pdfs.sort_by_cached_key(|path| super::birth::queue_order_key(path));
    let mut queued_stems = BTreeSet::new();
    let mut units = Vec::new();
    for source in pdfs {
        let relative = xlib_relative(config, &source)?;
        queued_stems.insert(relative.with_extension(""));
        units.push(IntakeUnit::Pdf {
            destination: config.lib_dir.join(&relative),
            source,
        });
    }
    let mut audio_files = Vec::new();
    collect_audio_paths_from_dir(&config.xlib_dir, &mut audio_files)?;
    audio_files.sort();
    for source in audio_files {
        let relative = xlib_relative(config, &source)?;
        if queued_stems.contains(&relative.with_extension("")) {
            continue;
        }
        let Some(pdf) = library_pdf_for_xlib_audio(config, &source) else {
            continue;
        };
        units.push(IntakeUnit::Audio {
            destination: config.lib_dir.join(&relative),
            source,
            pdf,
        });
    }
    Ok(units)
}

/// Local, lock-free checks a drain would also make: collisions, sizes, and
/// the note path. The pulled tree can still add a collision later.
fn preflight_unit(
    config: &Config,
    unit: &IntakeUnit,
) -> std::result::Result<PathBuf, QueueFailure> {
    if !matches!(unit, IntakeUnit::Audio { .. }) {
        let occupants = recheck_reread_occupancy(
            config,
            unit.library_pdf(),
            &reread_own_files(unit),
        )
        .map_err(|error| {
            QueueFailure::new(QueueReason::Refused, error.to_string())
        })?;
        if !occupants.is_empty() {
            return Err(reread_collision(unit.library_pdf(), occupants));
        }
    }
    let moves = unit_moves(config, unit)?;
    validate_unit_collisions(config, unit, &moves)?;
    validate_move_sizes(&moves)?;
    ref_note_path(config, unit.library_pdf()).map_err(|error| {
        QueueFailure::new(QueueReason::Refused, error.to_string())
    })
}

pub(super) fn preview_queue(
    config: &Config,
    units: Vec<IntakeUnit>,
) -> Vec<QueuePreview> {
    units
        .into_iter()
        .map(|unit| match preflight_unit(config, &unit) {
            Ok(note) => QueuePreview::Would { unit, note },
            Err(failure) => QueuePreview::WouldQueue {
                unit,
                reason: failure.reason,
                detail: failure.detail,
            },
        })
        .collect()
}

fn session_error(failure: QueueFailure) -> CommandError {
    let error = CommandError::new(format!(
        "{}: {}",
        failure.reason.label(),
        failure.detail
    ))
    .with_code(failure.reason.as_str());
    if let Some(kind) = failure.kind {
        error.with_kind(kind)
    } else {
        error
    }
}

/// Drain the local `xlib/` queue for `bob ref scan --intake-only`.
///
/// Validates the layout and looks for work without locks; an empty queue
/// costs nothing. Otherwise it opens one session (`bob_sync.lock`, then
/// `scan.lock`), pulls once, files every unit with its own commit, and
/// pushes once. A unit that cannot be filed stays queued and the drain
/// moves on; a unit that stops mid-ingest ends the drain. `on_item` sees
/// each result as it happens.
/// Update the per-host intake status record for one real drain. An empty
/// queue leaves the record alone.
fn record_drain_status(run: &Result<IntakeOnlyRun>) {
    const COMMAND: &str = "bob ref scan -i";
    match run {
        Err(error) => {
            if let Some(warning) = intake_status::record_failure(
                COMMAND,
                error.code.unwrap_or("scan_failed"),
                &error.message,
            ) {
                eprintln!("{warning}");
            }
        }
        Ok(IntakeOnlyRun::Drained(report)) => {
            if report.filed_count() > 0
                && let Some(warning) =
                    intake_status::record_success(COMMAND, report.filed_count())
            {
                eprintln!("{warning}");
            }
            let stuck = report.items.iter().find_map(|item| match item {
                DrainItem::Filed { .. } => None,
                DrainItem::Queued { reason, detail, .. } => {
                    Some((reason.as_str(), detail.as_str()))
                }
                DrainItem::Incomplete { error, .. } => {
                    Some(("incomplete", error.as_str()))
                }
            });
            if let Some((reason, detail)) = stuck
                && let Some(warning) =
                    intake_status::record_failure(COMMAND, reason, detail)
            {
                eprintln!("{warning}");
            }
        }
        Ok(IntakeOnlyRun::Empty | IntakeOnlyRun::Preview(_)) => {}
    }
}

/// Whether an intake-only drain acquired the scan writer lock. A drain
/// writes the scan receipt exactly when the lock was acquired: writing
/// drains and hard failures after the lock. Dry runs, empty queues, and
/// scans that never got the lock write none.
pub(super) struct IntakeOnlyOutcome {
    pub(super) run: Result<IntakeOnlyRun>,
    pub(super) lock_held: bool,
}

/// Drain with lock tracking for the scan receipt. See [`drain_queue`]: the
/// flag is true exactly when the scan writer lock was acquired.
pub(super) fn run_intake_only_tracked(
    config: &Config,
    dry_run: bool,
    progress: &mut dyn FnMut(&str),
    on_item: &mut dyn FnMut(&DrainItem),
) -> IntakeOnlyOutcome {
    let (run, lock_held) = drain_queue(config, dry_run, progress, on_item);
    if !dry_run {
        record_drain_status(&run);
    }
    IntakeOnlyOutcome { run, lock_held }
}

fn drain_queue(
    config: &Config,
    dry_run: bool,
    progress: &mut dyn FnMut(&str),
    on_item: &mut dyn FnMut(&DrainItem),
) -> (Result<IntakeOnlyRun>, bool) {
    // Recover an interrupted overwrite before draining: a pending intent
    // blocks even dry runs (which stay read-only) until a writing command
    // repairs the vault. This hook owns its own locks; the session below
    // locks again sequentially. Recovery notices use the stderr progress
    // reporter so JSON stdout stays parseable.
    match super::overwrite::recovery::recover_before_command(config, dry_run) {
        Ok(notice) => {
            if let Some(notice) = notice {
                progress(&notice);
            }
        }
        Err(error) => return (Err(error), false),
    }
    let layout = (|| -> Result<Vec<IntakeUnit>> {
        validate_library_layout(config)?;
        enumerate_queue(config)
    })();
    let units = match layout {
        Ok(units) => units,
        Err(error) => return (Err(error), false),
    };
    if units.is_empty() {
        return (Ok(IntakeOnlyRun::Empty), false);
    }
    if dry_run {
        return (
            Ok(IntakeOnlyRun::Preview(preview_queue(config, units))),
            false,
        );
    }

    let session = match IntakeSession::open(config, progress) {
        Ok(session) => session,
        Err(failure) => return (Err(session_error(failure)), false),
    };
    let skip = pending_pre_sync_paths_for_units(config, &units);
    if let Err(error) = session.pre_sync(&skip).map_err(session_error) {
        return (Err(error), true);
    }
    // The pull cannot add to the gitignored queue, but another drain may have
    // emptied it while this one waited for the locks.
    let units = match enumerate_queue(config) {
        Ok(units) => units,
        Err(error) => return (Err(error), true),
    };
    let mut items = Vec::new();
    let mut stopped = false;
    for unit in units {
        let item = if stopped {
            DrainItem::Queued {
                unit,
                reason: QueueReason::Refused,
                detail: "not attempted: an earlier item stopped mid-ingest"
                    .to_string(),
            }
        } else {
            match session.ingest(
                config,
                &unit,
                DRAIN_PRODUCER,
                None,
                None,
                None,
                None,
                // A drain files an earlier create's queued PDF: not the
                // create moment, so its births stay date-only and unlinked.
                None,
                None,
            ) {
                Ok(ingested) => {
                    for path in &ingested.ignored_paths {
                        progress(&ignored_path_warning(path));
                    }
                    DrainItem::Filed {
                        unit,
                        ingested: Box::new(ingested),
                    }
                }
                Err(IngestFailure::Queued(failure)) => DrainItem::Queued {
                    unit,
                    reason: failure.reason,
                    detail: failure.detail,
                },
                Err(IngestFailure::Incomplete(error)) => {
                    stopped = true;
                    DrainItem::Incomplete { unit, error }
                }
            }
        };
        on_item(&item);
        items.push(item);
    }
    let filed = items
        .iter()
        .any(|item| matches!(item, DrainItem::Filed { .. }));
    // An incomplete ingest leaves uncommitted writes behind; syncing now
    // would commit them. Background vault-sync publishes the filed commits.
    let sync_status = match (filed, stopped) {
        (false, _) => None,
        (true, false) => Some(session.post_sync()),
        (true, true) => Some(
            "push pending (an item stopped mid-ingest); background vault-sync will publish it"
                .to_string(),
        ),
    };
    (
        Ok(IntakeOnlyRun::Drained(DrainReport { items, sync_status })),
        true,
    )
}

/// Human `bob ref scan --intake-only`. Returns the process exit code: 0 when
/// the queue is empty or fully filed (or on `--dry-run`), 1 when an item is
/// stuck or the drain could not start. A writing drain holds the scan
/// writer lock, so it writes the same envelope line JSON mode would print
/// as the scan receipt; dry runs, empty queues, and lock-busy scans write
/// none.
pub(super) fn scan_intake_only(config: &Config, dry_run: bool) -> i32 {
    let mode = if dry_run { "dry_run" } else { "write" };
    let styler = Styler::detect();
    let mut progress = |line: &str| eprintln!("{line}");
    let mut on_item =
        |item: &DrainItem| print_drain_item(config, &styler, item);
    let outcome =
        run_intake_only_tracked(config, dry_run, &mut progress, &mut on_item);
    match outcome.run {
        Err(error) => {
            if outcome.lock_held {
                emit_scan_receipt(&render_scan_error_envelope(
                    config,
                    SyncOptions {
                        dry_run,
                        write_pdf: false,
                        prefer: None,
                        ignore_unannotated_sidecar: false,
                        book_birth: None,
                        birth_minute: None,
                    },
                    mode,
                    None,
                    Vec::new(),
                    &error,
                    true,
                ));
            }
            eprintln!("{COMMAND_NAME}: {error}");
            1
        }
        Ok(IntakeOnlyRun::Empty) => {
            println!("intake: nothing queued");
            0
        }
        Ok(IntakeOnlyRun::Preview(previews)) => {
            print_queue_preview(config, &styler, &previews);
            0
        }
        Ok(IntakeOnlyRun::Drained(report)) => {
            if let Some(status) = &report.sync_status {
                println!("sync: {status}");
            }
            println!(
                "intake: filed {} · queued {}",
                report.filed_count(),
                report.stuck_count()
            );
            let run = IntakeOnlyRun::Drained(report);
            let (line, code) =
                render_intake_only_envelope(config, mode, dry_run, &run);
            emit_scan_receipt(&line);
            code
        }
    }
}

fn print_drain_item(config: &Config, styler: &Styler, item: &DrainItem) {
    match item {
        DrainItem::Filed { unit, ingested } => {
            println!("{}", filed_line(config, styler, unit, ingested));
            print_commit_line(ingested);
        }
        DrainItem::Queued {
            unit,
            reason,
            detail,
        } => println!(
            "{} {} ({}: {})",
            styler.yellow("queued:"),
            unit.display_path(config).display(),
            reason.label(),
            detail
        ),
        DrainItem::Incomplete { unit, error } => println!(
            "{} {} ({})",
            styler.red("incomplete:"),
            unit.display_path(config).display(),
            error
        ),
    }
}

fn filed_line(
    config: &Config,
    styler: &Styler,
    unit: &IntakeUnit,
    ingested: &Ingested,
) -> String {
    if let IntakeUnit::Audio { destination, .. } = unit {
        return format!(
            "{} {} → {}",
            styler.green("attached audio:"),
            report_path(config, destination),
            report_path(config, &ingested.note)
        );
    }
    ingested_line_with_label(config, &styler.green("ingested:"), ingested)
}

fn ingested_line_with_label(
    config: &Config,
    label: &str,
    ingested: &Ingested,
) -> String {
    let mut line = format!(
        "{label} {} → {}",
        report_path(config, &ingested.pdf),
        report_path(config, &ingested.note)
    );
    if let (Some(destination), Some(block_id)) =
        (&ingested.task_destination, &ingested.task_block_id)
    {
        line.push_str(&format!(
            " · task → {} ^{block_id}{}",
            report_path(config, destination),
            if ingested.task_queued {
                " (queued)"
            } else {
                ""
            }
        ));
    }
    if ingested.adopted {
        line.push_str(" (adopted)");
    }
    line
}

fn print_commit_line(ingested: &Ingested) {
    if let Some(warning) = &ingested.commit_warning {
        println!(
            "sync: commit failed ({warning}); background vault-sync will commit it"
        );
    } else if let Some(sha) = &ingested.commit_sha {
        println!("sync: committed {}", &sha[..sha.len().min(7)]);
    } else {
        println!("sync: already committed");
    }
}

fn print_queue_preview(
    config: &Config,
    styler: &Styler,
    previews: &[QueuePreview],
) {
    let mut would = 0usize;
    let mut queued = 0usize;
    for preview in previews {
        match preview {
            QueuePreview::Would { unit, note } => {
                would += 1;
                match unit {
                    IntakeUnit::Audio { destination, .. } => println!(
                        "{} {} → {}",
                        styler.green("would attach audio:"),
                        unit.display_path(config).display(),
                        report_path(config, destination)
                    ),
                    _ => println!(
                        "{} {} → {} → {}",
                        styler.green("would ingest:"),
                        unit.display_path(config).display(),
                        report_path(config, unit.library_pdf()),
                        report_path(config, note)
                    ),
                }
            }
            QueuePreview::WouldQueue {
                unit,
                reason,
                detail,
            } => {
                queued += 1;
                println!(
                    "{} {} ({}: {})",
                    styler.yellow("would queue:"),
                    unit.display_path(config).display(),
                    reason.label(),
                    detail
                );
            }
        }
    }
    println!("intake: would file {would} · would queue {queued}");
}

pub(super) fn print_preview(
    config: &Config,
    unit: &IntakeUnit,
    keep_reason: Option<&str>,
) {
    if let Some(why) = keep_reason {
        println!("intake: keep ({why})");
        return;
    }
    let pdf = unit.library_pdf();
    match ref_note_path(config, pdf) {
        Ok(note) => println!(
            "intake: would ingest into {} → {} (pull, file note and reading task, commit, push)",
            report_path(config, pdf),
            report_path(config, &note)
        ),
        Err(error) => println!("intake: cannot plan ({error})"),
    }
}

pub(super) fn print_outcome(
    config: &Config,
    plan: &TargetPlan,
    outcome: IntakeOutcome,
) -> Result<()> {
    match outcome {
        IntakeOutcome::Kept { why } | IntakeOutcome::WouldKeep { why } => {
            let _ = why;
            print_next_step(plan);
            Ok(())
        }
        IntakeOutcome::Incomplete { error } => {
            print_next_step(plan);
            Err(CommandError::new(error))
        }
        other => print_intake_result(config, other),
    }
}

/// Print ingested, queued, or dry-run intake without a create target plan.
pub(super) fn print_intake_result(
    config: &Config,
    outcome: IntakeOutcome,
) -> Result<()> {
    match outcome {
        IntakeOutcome::Ingested {
            pdf,
            note,
            task_destination,
            task_block_id,
            task_queued,
            relation,
            adopted,
            commit_sha,
            commit_warning,
            sync_status,
        } => {
            let mut line = format!(
                "ingested: {} → {}",
                report_path(config, &pdf),
                report_path(config, &note)
            );
            if let (Some(destination), Some(block_id)) =
                (task_destination, task_block_id)
            {
                line.push_str(&format!(
                    " · task → {} ^{block_id}",
                    report_path(config, &destination)
                ));
            }
            if adopted {
                line.push_str(" (adopted)");
            }
            println!("{line}");
            if let Some(Ok(link)) = relation {
                println!("linked: {link}");
            }
            if task_queued {
                println!(
                    "task: queued; its note changes when the enrolled machine syncs"
                );
            }
            if let Some(warning) = commit_warning {
                println!(
                    "sync: commit failed ({warning}); background vault-sync will commit it · {sync_status}"
                );
            } else if let Some(sha) = commit_sha {
                println!(
                    "sync: committed {} · {sync_status}",
                    &sha[..sha.len().min(7)]
                );
            } else {
                println!("sync: already committed · {sync_status}");
            }
            Ok(())
        }
        IntakeOutcome::Queued {
            path,
            reason,
            detail,
        } => {
            println!(
                "queued: {} ({}: {}) · next: bob ref scan",
                report_path(config, &path),
                reason.label(),
                detail
            );
            Ok(())
        }
        IntakeOutcome::WouldIngest { pdf, note } => {
            println!(
                "intake: would ingest into {} → {} (pull, file note and reading task, commit, push)",
                report_path(config, &pdf),
                report_path(config, &note)
            );
            Ok(())
        }
        IntakeOutcome::Kept { .. }
        | IntakeOutcome::WouldKeep { .. }
        | IntakeOutcome::Incomplete { .. } => Err(CommandError::new(
            "internal: kept or incomplete intake needs the create next-step printer",
        )),
    }
}

fn report_path(config: &Config, path: &Path) -> String {
    path.strip_prefix(&config.bob_dir)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(root: &Path) -> Config {
        Config {
            bob_dir: root.to_path_buf(),
            lib_dir: root.join("lib"),
            ref_dir: root.join("ref"),
            xlib_dir: root.join("xlib"),
        }
    }

    fn pdf_case() -> (tempfile::TempDir, Config, IntakeUnit, Vec<MovedFile>) {
        let temp = tempfile::tempdir().expect("create temp vault");
        let config = config(temp.path());
        let source = config.xlib_dir.join("chat/queued.pdf");
        fs::create_dir_all(source.parent().expect("source parent"))
            .expect("create xlib type");
        fs::write(&source, b"%PDF-1.4\n").expect("write xlib PDF");
        let unit = IntakeUnit::Pdf {
            source: source.clone(),
            destination: config.lib_dir.join("chat/queued.pdf"),
        };
        let moves = unit_moves(&config, &unit).expect("plan source unit");
        (temp, config, unit, moves)
    }

    #[test]
    fn single_unit_recheck_detects_pdf_sidecar_audio_and_note_collisions() {
        for (relative, expected) in [
            ("lib/chat/queued.pdf", "collision"),
            ("lib/chat/queued.md", "collision"),
            ("lib/chat/queued.opus", "collision"),
            ("ref/chat/queued.md", "collision"),
        ] {
            let (_temp, config, unit, moves) = pdf_case();
            let conflict = config.bob_dir.join(relative);
            fs::create_dir_all(conflict.parent().expect("collision parent"))
                .expect("create collision parent");
            fs::write(&conflict, b"occupied").expect("write conflict");
            let failure = validate_unit_collisions(&config, &unit, &moves)
                .expect_err("occupied destination must queue");
            assert_eq!(failure.reason.as_str(), expected, "{relative}");
        }
    }

    #[test]
    fn queue_enumeration_lists_pdfs_then_late_audio_and_skips_the_rest() {
        let temp = tempfile::tempdir().expect("create temp vault");
        let config = config(temp.path());
        for relative in [
            "xlib/chat/b.pdf",
            "xlib/chat/b.mp3",
            "xlib/chat/a.pdf",
            "xlib/paper/late.mp3",
            "xlib/paper/orphan.mp3",
            "lib/paper/late.pdf",
        ] {
            let path = temp.path().join(relative);
            fs::create_dir_all(path.parent().expect("parent"))
                .expect("create parent");
            fs::write(path, b"x").expect("write fixture");
        }

        let units = enumerate_queue(&config).expect("enumerate queue");
        let shapes = units
            .iter()
            .map(|unit| match unit {
                IntakeUnit::Pdf { source, .. } => format!(
                    "pdf {}",
                    source.strip_prefix(temp.path()).unwrap().display()
                ),
                IntakeUnit::Audio { source, .. } => format!(
                    "audio {}",
                    source.strip_prefix(temp.path()).unwrap().display()
                ),
                IntakeUnit::LibraryPdf { .. } => unreachable!(),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            shapes,
            [
                "pdf xlib/chat/a.pdf",
                "pdf xlib/chat/b.pdf",
                "audio xlib/paper/late.mp3",
            ],
            "audio beside a queued PDF rides with it; audio with no PDF is skipped"
        );
    }

    #[test]
    fn single_unit_size_preflight_uses_vault_sync_limit() {
        let temp = tempfile::tempdir().expect("create temp directory");
        let large = temp.path().join("large.pdf");
        fs::File::create(&large)
            .and_then(|file| file.set_len(vault_sync::LARGE_FILE_LIMIT_BYTES))
            .expect("create sparse file");
        let failure = validate_move_sizes(&[MovedFile {
            from: large,
            to: temp.path().join("lib/large.pdf"),
        }])
        .expect_err("file at the vault-sync limit must queue");
        assert_eq!(failure.reason, QueueReason::TooLarge);
    }

    #[test]
    fn plan_error_with_needs_write_pdfs_code_queues_that_reason() {
        let coded = CommandError::new(
            "reference note changed but --write-pdf was not supplied; refusing to update the PDF marker",
        )
        .with_code("needs_write_pdfs");
        assert_eq!(
            queue_reason_for_plan_error(&coded),
            QueueReason::NeedsWritePdfs
        );
        let other = CommandError::new("planning refused");
        assert_eq!(queue_reason_for_plan_error(&other), QueueReason::Refused);
        let mismatched_text = CommandError::new("requires --write-pdf");
        assert_eq!(
            queue_reason_for_plan_error(&mismatched_text),
            QueueReason::Refused
        );
    }

    #[test]
    fn source_pointer_mismatch_names_missing_and_different_values() {
        assert_eq!(
            source_pointer_mismatch(
                "planned reference note",
                "expected.md",
                Some("expected.md")
            ),
            None
        );
        assert_eq!(
            source_pointer_mismatch("planned reference note", "expected.md", None)
                .as_deref(),
            Some("saved-source pointer mismatch in planned reference note: expected expected.md, found missing")
        );
        assert_eq!(
            source_pointer_mismatch(
                "persisted reference note",
                "expected.md",
                Some("other.md"),
            )
            .as_deref(),
            Some("saved-source pointer mismatch in persisted reference note: expected expected.md, found other.md")
        );
    }

    #[test]
    fn restore_event_root_if_unchanged_restores_only_matching_bytes() {
        let temp = tempfile::tempdir().expect("temp");
        let path = temp.path().join("2026/20261124.md");
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        let before = b"# Day\n- [*] event\n";
        let applied = b"# Day\n- [*] event [root:: job]\n";
        fs::write(&path, applied).expect("write applied");
        restore_event_root_if_unchanged(
            Some(&(path.clone(), before.to_vec())),
            Some(applied.as_slice()),
        );
        assert_eq!(fs::read(&path).expect("read restored"), before);

        fs::write(&path, b"# Day\nindependent edit\n").expect("write other");
        restore_event_root_if_unchanged(
            Some(&(path.clone(), before.to_vec())),
            Some(applied.as_slice()),
        );
        assert_eq!(
            fs::read(&path).expect("read independent"),
            b"# Day\nindependent edit\n"
        );
    }
}
