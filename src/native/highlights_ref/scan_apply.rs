//! Bounded mutation window for a prepared full scan.
//!
//! Human and JSON full scans share this protocol: recover (if needed) under
//! both locks then release; run the hook and plan the existing library
//! with neither lock held; return lock-free when there is no intake or
//! actual write; otherwise acquire `bob_sync.lock` then `scan.lock`,
//! validate, intake, and write inside that window. Intake-only and
//! create-time ingest keep their own lock protocol.
use super::*;

/// How the pre-scan hook should print.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HookMode {
    Human,
    Json,
}

/// Successful full-scan apply: planning plus, in write mode, assembled
/// write outcomes. `acquired_writer_lock` is the receipt-ownership bit.
pub(super) struct AppliedFullScan {
    pub prepared: PreparedFullScan,
    /// `None` on a dry run (callers report from plan outcomes).
    pub write_outcomes: Option<Vec<ScanWriteOutcome>>,
    pub hook: Option<PreScanHook>,
    pub acquired_writer_lock: bool,
    /// Exact JSON envelope line written as the receipt while the writer
    /// lock was held. Presenters must print this line in JSON mode so
    /// stdout and the receipt stay byte-identical.
    pub receipt_line: Option<String>,
}

/// Failed full-scan apply, with enough context to render the existing
/// error envelope and (when the writer lock was held) its receipt.
pub(super) struct ApplyError {
    pub error: CommandError,
    pub intake: Vec<IntakeMove>,
    pub completed_intake: usize,
    pub acquired_writer_lock: bool,
    pub receipt_line: Option<String>,
}

impl ApplyError {
    fn prelock(error: CommandError) -> Self {
        Self {
            error,
            intake: Vec::new(),
            completed_intake: 0,
            acquired_writer_lock: false,
            receipt_line: None,
        }
    }
}

/// Writer-lock pair: `scan.lock` is declared first so it drops before
/// `bob_sync.lock`, reversing the acquire order.
struct MutationLocks {
    _scan: Option<fs::File>,
    _maintenance: Option<ob::MaintenanceLock>,
}

impl MutationLocks {
    fn held(
        scan: Option<fs::File>,
        maintenance: Option<ob::MaintenanceLock>,
    ) -> Self {
        scan_test::enter_mutation_window();
        Self {
            _scan: scan,
            _maintenance: maintenance,
        }
    }
}

impl Drop for MutationLocks {
    fn drop(&mut self) {
        scan_test::leave_mutation_window();
    }
}

fn acquire_mutation_locks() -> Result<MutationLocks> {
    scan_test::pause("before_lock");
    let maintenance = acquire_scan_maintenance_lock(false)?;
    let scan = acquire_scan_writer_lock(false)?;
    Ok(MutationLocks::held(scan, maintenance))
}

/// Shared full-scan lifecycle for human and JSON entry points.
pub(super) fn apply_full_scan(
    config: &Config,
    options: SyncOptions,
    jobs: usize,
    no_hooks: bool,
    attended: bool,
    hook_mode: HookMode,
    scope: ScanScope,
) -> std::result::Result<AppliedFullScan, ApplyError> {
    validate_library_layout(config).map_err(ApplyError::prelock)?;
    refuse_nested_writing_scan(options.dry_run).map_err(ApplyError::prelock)?;

    recover_pending_overwrite(config, options.clone(), &scope)?;

    let scoped = scope.is_scoped();
    let hook = if scoped {
        None
    } else {
        configured_pre_scan_hook(no_hooks).map_err(ApplyError::prelock)?
    };
    // Scoped runs skip the hook entirely; the envelope still reports
    // `skipped` the same way `-n` does (via `prepared.scope` in the
    // envelope helpers).
    if !scoped {
        run_hook(config, hook.as_ref(), options.dry_run, hook_mode)
            .map_err(ApplyError::prelock)?;
    }

    let prepared = prepare_full_scan_with_retry(
        config,
        options.clone(),
        jobs,
        scope.clone(),
    )
    .map_err(ApplyError::prelock)?;
    scan_test::pause("after_prepare");

    if options.dry_run {
        return Ok(AppliedFullScan {
            prepared,
            write_outcomes: None,
            hook,
            acquired_writer_lock: false,
            receipt_line: None,
        });
    }

    if !prepared_scan_needs_mutation(&prepared) {
        return Ok(no_work_applied(prepared, hook));
    }

    lock_validate_intake_and_execute(
        config, options, jobs, no_hooks, attended, hook, prepared,
    )
}

fn no_work_applied(
    prepared: PreparedFullScan,
    hook: Option<PreScanHook>,
) -> AppliedFullScan {
    let write_outcomes = unchanged_write_outcomes_for(&prepared.plan_outcomes);
    AppliedFullScan {
        prepared,
        write_outcomes: Some(write_outcomes),
        hook,
        acquired_writer_lock: false,
        receipt_line: None,
    }
}

fn refuse_nested_writing_scan(dry_run: bool) -> Result<()> {
    if dry_run {
        return Ok(());
    }
    if bob_env::var_os(ENV_IN_PRE_SCAN_HOOK).is_some() {
        return Err(CommandError::new(
            "could not acquire the vault maintenance lock: nested writing scan from a pre-scan hook",
        )
        .with_code("lock_busy"));
    }
    Ok(())
}

/// Recover a pending overwrite under both locks, then release before the
/// hook and ordinary preparation. Dry runs only report. A recovery error
/// stops before the hook; writing recovery that mutated settles a receipt
/// while the locks are still held.
fn recover_pending_overwrite(
    config: &Config,
    options: SyncOptions,
    scope: &ScanScope,
) -> std::result::Result<(), ApplyError> {
    match overwrite::recovery::load_intent(config)
        .map_err(ApplyError::prelock)?
    {
        None => Ok(()),
        Some(_) if options.dry_run => {
            overwrite::recovery::recover_with_locks_held(
                config,
                &ob::child_env(),
                true,
            )
            .map(|_| ())
            .map_err(ApplyError::prelock)
        }
        Some(_) => {
            let locks =
                acquire_mutation_locks().map_err(ApplyError::prelock)?;
            match overwrite::recovery::recover_with_locks_held(
                config,
                &ob::child_env(),
                false,
            ) {
                Ok(notice) => {
                    if let Some(notice) = notice {
                        eprintln!("{notice}");
                        emit_recovery_receipt(config, options);
                    }
                    drop(locks);
                    Ok(())
                }
                Err(error) => Err(finish_locked_error(
                    config,
                    options,
                    scope,
                    error,
                    Vec::new(),
                    0,
                    locks,
                )),
            }
        }
    }
}

fn emit_recovery_receipt(config: &Config, options: SyncOptions) {
    let pdfs = collect_pdf_paths(config, false).unwrap_or_default();
    let mut counts = ScanCounts::default();
    counts.unchanged = pdfs.len();
    emit_scan_receipt(&render_scan_report_envelope(
        true,
        "write",
        options.write_pdf,
        None,
        scan_hook_for_envelope(true, false, None),
        Vec::new(),
        scan_summary_json(&counts, pdfs.len(), 0),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        false,
        Vec::new(),
        Vec::new(),
        Vec::new(),
    ));
}

fn run_hook(
    config: &Config,
    hook: Option<&PreScanHook>,
    dry_run: bool,
    mode: HookMode,
) -> Result<()> {
    match mode {
        HookMode::Human => run_pre_scan_hook(config, hook, dry_run),
        HookMode::Json => run_pre_scan_hook_json(config, hook, dry_run),
    }
}

fn lock_validate_intake_and_execute(
    config: &Config,
    options: SyncOptions,
    jobs: usize,
    no_hooks: bool,
    attended: bool,
    hook: Option<PreScanHook>,
    mut prepared: PreparedFullScan,
) -> std::result::Result<AppliedFullScan, ApplyError> {
    loop {
        let locks = match acquire_mutation_locks() {
            Ok(locks) => locks,
            Err(error) => return Err(ApplyError::prelock(error)),
        };

        if let Err(error) = validate_library_layout(config) {
            return Err(finish_locked_error(
                config,
                options.clone(),
                &prepared.scope.clone(),
                error,
                Vec::new(),
                0,
                locks,
            ));
        }

        match overwrite::recovery::load_intent(config) {
            Err(error) => {
                return Err(finish_locked_error(
                    config,
                    options.clone(),
                    &prepared.scope.clone(),
                    error,
                    prepared.intake.clone(),
                    0,
                    locks,
                ));
            }
            Ok(Some(_)) => {
                match overwrite::recovery::recover_with_locks_held(
                    config,
                    &ob::child_env(),
                    false,
                ) {
                    Ok(notice) => {
                        if let Some(notice) = notice {
                            eprintln!("{notice}");
                            // Settle recovery-only work while serialized:
                            // publish the receipt while both locks are still
                            // held so a no-work/error rebuild cannot leave
                            // real recovery mutations with a stale sentinel.
                            // A later execution overwrites this with the
                            // complete result; an abandoned retry never
                            // publishes on its own.
                            emit_recovery_receipt(config, options.clone());
                        }
                    }
                    Err(error) => {
                        return Err(finish_locked_error(
                            config,
                            options.clone(),
                            &prepared.scope.clone(),
                            error,
                            prepared.intake.clone(),
                            0,
                            locks,
                        ));
                    }
                }
                drop(locks);
                // Recovery is a full-rebuild cause: it consumes the shared
                // one-rebuild allowance instead of granting a fresh budget.
                prepared = match full_rebuild_prepared(
                    prepared,
                    options.clone(),
                    jobs,
                    "overwrite recovery invalidated the prepared scan",
                ) {
                    Ok(rebuilt) => rebuilt,
                    Err(error) => return Err(ApplyError::prelock(error)),
                };
                if !prepared_scan_needs_mutation(&prepared) {
                    return Ok(no_work_applied(prepared, hook));
                }
                continue;
            }
            Ok(None) => {}
        }

        // Typed coherence check while the locks are held. Every refresh
        // or rebuild below drops both locks first so no planning ever runs
        // inside the mutation window; the loop then reacquires the locks in
        // maintenance/scan order and validates again. The invocation budget
        // (four subset refreshes plus one full rebuild) travels with the
        // prepared scan, so preparation churn and lock reacquisitions share
        // one finite allowance and sustained churn ends in inputs_changed.
        match classify_prepared_scan(&prepared) {
            Err(error) => {
                return Err(finish_locked_error(
                    config,
                    options.clone(),
                    &prepared.scope.clone(),
                    error,
                    prepared.intake.clone(),
                    0,
                    locks,
                ));
            }
            Ok(ScanChange::DestinationAsset { reason }) => {
                // Dest-asset vandalism cannot be restored: overwrite
                // protection refuses Copy onto existing different bytes, so
                // a rebuild would collide at write. Fail closed.
                return Err(finish_locked_error(
                    config,
                    options.clone(),
                    &prepared.scope.clone(),
                    destination_asset_changed_error(&reason),
                    prepared.intake.clone(),
                    0,
                    locks,
                ));
            }
            Ok(ScanChange::Refresh { pdfs, reason }) => {
                drop(locks);
                // Converge outside the locks on the shared budget, consuming
                // every returned change (including empty-subset, global, and
                // destination results) before any no-work return. Hard
                // finalization/I/O/collision errors are not retries; locks are
                // already dropped so they stay prelock failures with no
                // receipt.
                prepared = match settle_prepared_scan(
                    prepared,
                    ScanChange::Refresh { pdfs, reason },
                    options.clone(),
                    jobs,
                ) {
                    Ok(converged) => converged,
                    Err(error) => return Err(ApplyError::prelock(error)),
                };
                // A genuinely stable no-work result returns without
                // reacquiring; any remaining work revalidates under locks.
                if !prepared_scan_needs_mutation(&prepared) {
                    return Ok(no_work_applied(prepared, hook));
                }
                continue;
            }
            Ok(ScanChange::Rebuild { reason }) => {
                drop(locks);
                prepared = match settle_prepared_scan(
                    prepared,
                    ScanChange::Rebuild { reason },
                    options.clone(),
                    jobs,
                ) {
                    Ok(converged) => converged,
                    Err(error) => return Err(ApplyError::prelock(error)),
                };
                if !prepared_scan_needs_mutation(&prepared) {
                    return Ok(no_work_applied(prepared, hook));
                }
                continue;
            }
            Ok(ScanChange::Unchanged) => {}
        }

        scan_test::pause("before_intake");
        // Scoped runs never drain xlib/: intake stays empty and the queue
        // is never walked.
        let intake = if prepared.scope.is_scoped() {
            Vec::new()
        } else {
            match plan_xlib_intake(config) {
                Ok(intake) => intake,
                Err(error) => {
                    return Err(finish_locked_error(
                        config,
                        options.clone(),
                        &prepared.scope.clone(),
                        error,
                        prepared.intake.clone(),
                        0,
                        locks,
                    ));
                }
            }
        };
        if intake != prepared.intake {
            drop(locks);
            // Fresh intake is a full-rebuild cause on the same shared
            // allowance; a second intake change after the rebuild is spent
            // ends the invocation with inputs_changed.
            prepared = match full_rebuild_prepared(
                prepared,
                options.clone(),
                jobs,
                "intake membership changed",
            ) {
                Ok(rebuilt) => rebuilt,
                Err(error) => return Err(ApplyError::prelock(error)),
            };
            if !prepared_scan_needs_mutation(&prepared) {
                return Ok(no_work_applied(prepared, hook));
            }
            continue;
        }

        // Validate prospective note outputs for the existing library plus
        // all queued destination PDFs under the mutation locks, before the
        // first move. This restores the former collision guard for
        // intake-only initial libraries and for conflicts between existing
        // and new PDFs. Uses the existing guard helpers so code, paths, and
        // human/JSON behavior stay identical to dry-run. Scoped runs check
        // the selected PDFs against the full library by name (no byte reads).
        {
            let scoped = prepared.scope.is_scoped();
            let collision = if scoped {
                validate_scoped_output_collisions(config, &prepared.pdfs)
            } else {
                let mut combined = prepared.pdfs.clone();
                combined.extend(intake_affected_pdfs(&intake));
                combined.sort();
                combined.dedup();
                validate_output_collisions(config, &combined)
            };
            if let Err(error) = collision {
                return Err(finish_locked_error(
                    config,
                    options.clone(),
                    &prepared.scope.clone(),
                    error,
                    intake.clone(),
                    0,
                    locks,
                ));
            }
        }

        let (moved, result) = execute_xlib_intake_counting(&intake);
        if let Err(error) = result {
            return Err(finish_locked_error(
                config,
                options.clone(),
                &prepared.scope.clone(),
                error,
                intake,
                moved,
                locks,
            ));
        }
        prepared.intake = intake.clone();
        scan_test::pause("after_intake_move");

        if let Err(error) = integrate_intake_plans(
            &mut prepared,
            &intake,
            options.clone(),
            jobs,
        ) {
            return Err(finish_locked_error(
                config,
                options.clone(),
                &prepared.scope.clone(),
                error,
                intake.clone(),
                intake.len(),
                locks,
            ));
        }

        // Recheck the combined final plans for output and asset collisions
        // before any plan executes. Intake planning alone cannot see
        // conflicts across the combined set (e.g., two queued PDFs mapping
        // to one ref note, or a queued/existing note collision). New retry
        // branches are forbidden after any owned move; failures use the
        // existing protected failure/cleanup semantics and never erase
        // intervening data. Scoped runs check the selected PDFs against the
        // full library by name (no byte reads).
        {
            let scoped_collision = if prepared.scope.is_scoped() {
                validate_scoped_output_collisions(config, &prepared.pdfs)
            } else {
                validate_output_collisions(config, &prepared.pdfs)
            };
            if let Err(error) = scoped_collision {
                return Err(finish_locked_error(
                    config,
                    options.clone(),
                    &prepared.scope.clone(),
                    error,
                    intake.clone(),
                    intake.len(),
                    locks,
                ));
            }
            let combined_plans = prepared
                .plan_outcomes
                .iter()
                .filter_map(|outcome| match outcome {
                    ScanPlanOutcome::Planned(plan) => Some(plan.as_ref()),
                    ScanPlanOutcome::Held(_) | ScanPlanOutcome::Failed(_) => {
                        None
                    }
                })
                .collect::<Vec<_>>();
            if let Err(error) =
                validate_planned_asset_collisions(&combined_plans)
            {
                return Err(finish_locked_error(
                    config,
                    options.clone(),
                    &prepared.scope.clone(),
                    error,
                    intake.clone(),
                    intake.len(),
                    locks,
                ));
            }
        }

        let scope_for_error = prepared.scope.clone();
        let executed = match execute_prepared_plans(
            config,
            options.clone(),
            attended,
            no_hooks,
            hook,
            prepared,
        ) {
            Ok(applied) => applied,
            Err(error) => {
                return Err(finish_locked_error(
                    config,
                    options.clone(),
                    &scope_for_error,
                    error,
                    intake.clone(),
                    intake.len(),
                    locks,
                ));
            }
        };
        drop(locks);
        return Ok(executed);
    }
}

fn execute_prepared_plans(
    config: &Config,
    options: SyncOptions,
    attended: bool,
    no_hooks: bool,
    hook: Option<PreScanHook>,
    prepared: PreparedFullScan,
) -> Result<AppliedFullScan> {
    let write_outcomes = {
        let plans = prepared
            .plan_outcomes
            .iter()
            .filter_map(|outcome| match outcome {
                ScanPlanOutcome::Planned(plan) => Some(plan.as_ref()),
                ScanPlanOutcome::Held(_) | ScanPlanOutcome::Failed(_) => None,
            })
            .collect::<Vec<_>>();
        let dirty_preflight =
            scan_dirty_preflight(config, plans.iter().copied())?;
        let mut session = MarkerWriteSession::for_scan(attended)?;
        let mut run_state = RunWriteState::default();
        let mut write_outcomes = Vec::new();
        for plan in &plans {
            match execute_scan_plan(
                config,
                plan,
                &dirty_preflight,
                &mut run_state,
                &mut session,
            ) {
                Ok(PdfSyncOutcome::Written(report)) => {
                    write_outcomes.push(ScanWriteOutcome::Written(report))
                }
                Ok(PdfSyncOutcome::Held(hold)) => {
                    write_outcomes.push(ScanWriteOutcome::Held(hold))
                }
                Err(error) => {
                    write_outcomes.push(ScanWriteOutcome::Failed(
                        ScanFailure::new(plan.pdf.clone(), error),
                    ));
                }
            }
        }
        write_outcomes
    };
    let receipt_line = write_scan_envelope_line(
        config,
        options,
        no_hooks,
        hook.as_ref(),
        &prepared,
        &write_outcomes,
    );
    emit_scan_receipt(&receipt_line);
    Ok(AppliedFullScan {
        prepared,
        write_outcomes: Some(write_outcomes),
        hook,
        acquired_writer_lock: true,
        receipt_line: Some(receipt_line),
    })
}

fn finish_locked_error(
    config: &Config,
    options: SyncOptions,
    scope: &ScanScope,
    error: CommandError,
    intake: Vec<IntakeMove>,
    completed_intake: usize,
    _locks: MutationLocks,
) -> ApplyError {
    let scope_envelope = scan_scope_for_envelope(config, scope);
    let mut receipt = WriteScanReceipt::new(config, options, scope_envelope);
    receipt.set_intake(intake.clone(), completed_intake);
    let line = receipt.write_error(&error);
    ApplyError {
        error,
        intake,
        completed_intake,
        acquired_writer_lock: true,
        receipt_line: Some(line),
    }
}
