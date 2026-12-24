use std::{fs, io};

use super::{
    model::{
        remaining_outputs, AppliedWrite, ApplyError, ApplyOutcome,
        ApplySession, InputState, PlannedWrite, ReasonCode, StagedWrite,
        WritePlan,
    },
    preflight::{preflight, preflight_for_replacement, wait_quiet_period},
    recovery::{create_recovery, prune_completed, update_manifest},
    staging::{cleanup_temps, stage_outputs},
};

pub(crate) fn apply_plan(
    plan: &WritePlan,
    session: &ApplySession,
) -> Result<ApplyOutcome, ApplyError> {
    if plan.outputs.is_empty() {
        return Ok(ApplyOutcome::NoOp);
    }
    refuse_agent_requests(plan)?;

    wait_quiet_period(plan, session)?;
    preflight_then_commit(plan, session)
}

/// Reconcile-specific apply: always validate the captured read set,
/// including live no-op plans, and never sleep for the quiet period.
/// Unrelated `apply_plan` consumers keep the empty-output short-circuit
/// and the sleeping quiet wait.
pub(crate) fn apply_reconcile_plan(
    plan: &WritePlan,
    session: &ApplySession,
) -> Result<ApplyOutcome, ApplyError> {
    if let Some(callback) = &session.before_preflight {
        callback();
    }
    preflight(plan, session, &[])?;
    if plan.outputs.is_empty() {
        return Ok(ApplyOutcome::NoOp);
    }
    refuse_agent_requests(plan)?;
    commit_plan(plan, session)
}

fn utf8_or_empty(bytes: Option<&[u8]>) -> &str {
    bytes
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .unwrap_or("")
}

/// Agents cannot request agents: refuse, before any lock wait or staging,
/// a plan whose Markdown writes add an `#agent` family tag, alter a
/// task-owned `sase` block, or touch `agent_instructions` while
/// `agent.name_env` names an agent. Moves and removals of family tags add
/// nothing; reopening a closed tagged task does. Dry-run previews call this
/// too, so a preview never shows a write the live run would refuse.
pub(crate) fn refuse_agent_requests(
    plan: &WritePlan,
) -> Result<(), ApplyError> {
    let markdown = |output: &&PlannedWrite| {
        crate::native::agent_tags::is_markdown_path(&output.path)
    };
    let writes = plan.outputs.iter().filter(markdown).map(|output| {
        let before = match &output.original {
            InputState::Present { bytes, .. } => Some(bytes.as_slice()),
            InputState::Missing => None,
        };
        (
            utf8_or_empty(before),
            utf8_or_empty(output.proposed_bytes.as_deref()),
        )
    });
    let result = if plan.vault_path.as_os_str().is_empty() {
        crate::native::agent_tags::refuse_added_for_agent(writes)
    } else {
        let settings = crate::native::task_status_hooks::read_tasks_settings(
            &plan.vault_path,
        );
        crate::native::agent_tags::refuse_added_for_agent_with_settings(
            writes, &settings,
        )
    };
    result.map_err(|message| ApplyError {
        reason: ReasonCode::AgentRequestRefused,
        message,
        applied_files: Vec::new(),
        deferred_files: Vec::new(),
        recovery_directory: None,
    })
}

fn preflight_then_commit(
    plan: &WritePlan,
    session: &ApplySession,
) -> Result<ApplyOutcome, ApplyError> {
    if let Some(callback) = &session.before_preflight {
        callback();
    }
    preflight(plan, session, &[])?;
    commit_plan(plan, session)
}

fn commit_plan(
    plan: &WritePlan,
    session: &ApplySession,
) -> Result<ApplyOutcome, ApplyError> {
    let recovery_dir = create_recovery(plan, session)?;
    let staged = stage_outputs(plan, session, &recovery_dir)?;
    if let Some(callback) = &session.after_staging {
        callback();
    }
    if let Err(mut error) = preflight(plan, session, &[]) {
        cleanup_temps(&staged, session.tool);
        if error.recovery_directory.is_none() {
            error.recovery_directory = Some(recovery_dir);
        }
        return Err(error);
    }

    let mut applied = Vec::new();
    let mut remaining_temps = staged;
    while !remaining_temps.is_empty() {
        let next = remaining_temps.remove(0);
        if let Some(callback) = &session.before_replace {
            callback(&next.dest);
        }
        if let Err(mut error) =
            preflight_for_replacement(plan, session, &next, &applied)
        {
            cleanup_current_and_remaining(
                &next,
                &remaining_temps,
                session.tool,
            );
            let _ = update_manifest(
                &recovery_dir,
                plan,
                session,
                if applied.is_empty() {
                    "planned"
                } else {
                    "partial"
                },
                &applied,
            );
            if error.recovery_directory.is_none() {
                error.recovery_directory = Some(recovery_dir);
            }
            if applied.is_empty() {
                return Err(error);
            }
            let remaining = remaining_outputs(
                plan,
                &applied
                    .iter()
                    .map(|item| item.path.clone())
                    .collect::<Vec<_>>(),
            );
            return Err(ApplyError {
                reason: ReasonCode::PartialApply,
                message: format!(
                    "applied {} note(s) then stopped ({}); remaining notes were not written",
                    applied.len(),
                    error.message
                ),
                applied_files: applied.iter().map(|item| item.path.clone()).collect(),
                deferred_files: remaining,
                recovery_directory: error.recovery_directory,
            });
        }
        match install_staged(&next) {
            Ok(InstallResult::Applied { leftover_temp }) => {
                if leftover_temp {
                    let temp = next
                        .temp
                        .as_ref()
                        .expect("leftover staging implies a temp path");
                    eprintln!(
                        "bob {}: warning: created {} but failed to remove staging file {}; recovery evidence remains",
                        session.tool,
                        next.dest.display(),
                        temp.display()
                    );
                }
            }
            Err(error) => {
                cleanup_current_and_remaining(
                    &next,
                    &remaining_temps,
                    session.tool,
                );
                let _ = update_manifest(
                    &recovery_dir,
                    plan,
                    session,
                    if applied.is_empty() {
                        "planned"
                    } else {
                        "partial"
                    },
                    &applied,
                );
                let applied_paths = applied
                    .iter()
                    .map(|item| item.path.clone())
                    .collect::<Vec<_>>();
                let remaining = remaining_outputs(plan, &applied_paths);
                if next.is_create
                    && error.kind() == io::ErrorKind::AlreadyExists
                {
                    return Err(ApplyError::vault_changed(
                        plan,
                        &applied_paths,
                        Some(recovery_dir),
                        format!(
                            "destination {} already exists",
                            next.dest.display()
                        ),
                    ));
                }
                if next.is_remove() && error.kind() == io::ErrorKind::NotFound {
                    return Err(ApplyError::vault_changed(
                        plan,
                        &applied_paths,
                        Some(recovery_dir),
                        format!(
                            "destination {} is already missing",
                            next.dest.display()
                        ),
                    ));
                }
                let verb = if next.is_create {
                    "create"
                } else if next.is_remove() {
                    "remove"
                } else {
                    "replace"
                };
                return Err(ApplyError::io(
                    format!(
                        "failed to {verb} {}: {error}",
                        next.dest.display()
                    ),
                    applied_paths,
                    remaining,
                    Some(recovery_dir),
                ));
            }
        }
        applied.push(AppliedWrite {
            path: next.dest.clone(),
            proposed_bytes: next.proposed_bytes.clone(),
        });
        if let Err(error) =
            update_manifest(&recovery_dir, plan, session, "partial", &applied)
        {
            eprintln!(
                "bob {}: warning: failed to update recovery manifest {}: {error}",
                session.tool,
                recovery_dir.display()
            );
        }
    }

    if let Err(error) =
        update_manifest(&recovery_dir, plan, session, "applied", &applied)
    {
        eprintln!(
            "bob {}: warning: failed to finalize recovery manifest {}: {error}",
            session.tool,
            recovery_dir.display()
        );
    }
    if let Err(error) = prune_completed(
        &session.state_home.join("bob-cli").join(session.tool),
        session.tool,
        session.now(),
        session.retention,
    ) {
        eprintln!(
            "bob {}: warning: failed to prune old recovery records: {error}",
            session.tool
        );
    }

    Ok(ApplyOutcome::Applied {
        applied_files: applied.into_iter().map(|item| item.path).collect(),
        recovery_directory: recovery_dir,
    })
}

enum InstallResult {
    Applied { leftover_temp: bool },
}

fn install_staged(next: &StagedWrite) -> io::Result<InstallResult> {
    if next.is_remove() {
        fs::remove_file(&next.dest)?;
        return Ok(InstallResult::Applied {
            leftover_temp: false,
        });
    }
    let temp = next
        .temp
        .as_ref()
        .expect("create and replace stage a temporary");
    if next.is_create {
        fs::hard_link(temp, &next.dest)?;
        match fs::remove_file(temp) {
            Ok(()) => Ok(InstallResult::Applied {
                leftover_temp: false,
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                Ok(InstallResult::Applied {
                    leftover_temp: false,
                })
            }
            Err(_) => Ok(InstallResult::Applied {
                leftover_temp: true,
            }),
        }
    } else {
        fs::rename(temp, &next.dest)?;
        Ok(InstallResult::Applied {
            leftover_temp: false,
        })
    }
}

fn cleanup_current_and_remaining(
    current: &StagedWrite,
    remaining: &[StagedWrite],
    tool: &str,
) {
    cleanup_temps(std::slice::from_ref(current), tool);
    cleanup_temps(remaining, tool);
}
