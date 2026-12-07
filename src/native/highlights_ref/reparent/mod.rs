//! Reference-addressed, guarded residence changes for `bob ref reparent`.

mod cli;
mod plan;
mod report;

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use clap::ArgMatches;

use crate::native::{
    highlights_ref::{intake::vault_identity_problem, Config},
    task_command_shell::TaskCommandShell,
    task_move::scan_snapshot,
    task_status_hooks_write::{
        apply_plan, ApplyOutcome, ApplySession, ReasonCode,
    },
};

pub(crate) use cli::command;

const RETRY_TIMEOUT: Duration = Duration::from_secs(60);

pub(crate) fn run(matches: &ArgMatches) -> i32 {
    let dry_run = matches.get_flag("dry-run");
    let offline = matches.get_flag("offline");
    let json = matches
        .get_one::<String>("format")
        .is_some_and(|format| format == "json");
    let config = Config::from_matches(matches);
    let items = cli::items(matches);
    let parent_option = matches.get_one::<String>("parent").cloned();
    let (refs, parent) = match normalize(items, parent_option) {
        Ok(value) => value,
        Err(failure) => {
            return finish_failure(
                report::Envelope::new(dry_run, offline),
                failure,
                json,
            )
        }
    };
    let request = plan::Request {
        refs,
        parent,
        follow_ups: matches.get_flag("follow-ups"),
    };

    if dry_run {
        let scan = match scan_snapshot(&config.bob_dir) {
            Ok(scan) => scan,
            Err(error) => {
                return finish_failure(
                    report::Envelope::new(true, offline),
                    plan::Failure::new("scan_failed", error, None::<String>),
                    json,
                );
            }
        };
        let prepared =
            match plan::build(&config, &scan, &request, None, None, offline) {
                Ok(prepared) => prepared,
                Err(failure) => {
                    return finish_failure(
                        report::Envelope::new(true, offline),
                        failure,
                        json,
                    )
                }
            };
        let mut envelope = report::Envelope::new(true, offline);
        envelope.changed = !prepared.write_plan.outputs.is_empty();
        envelope.references = prepared.results.clone();
        envelope.warnings = prepared.warnings.clone();
        print(&envelope, json);
        return 0;
    }

    if !offline && let Some(detail) = vault_identity_problem(&config) {
        return finish_failure(
            report::Envelope::new(false, offline),
            plan::Failure::new(
                "vault_mismatch",
                detail,
                Some("point BOB_DIR at the vault passed with -b, or use --offline"),
            ),
            json,
        );
    }

    let shell = match TaskCommandShell::start(
        &config.bob_dir,
        RETRY_TIMEOUT,
        offline,
        json,
    ) {
        Ok(shell) => shell,
        Err(error) => {
            return finish_failure(
                report::Envelope::new(false, offline),
                plan::Failure::new("maintenance_lock", error, Some("wait for the current vault maintenance run to finish, then retry")),
                json,
            );
        }
    };
    if let Some(cycle) = &shell.pre_sync {
        if !cycle.ok || !cycle.conflicts.is_empty() {
            let mut envelope = report::Envelope::new(false, offline);
            envelope.sync = sync_view(cycle, true);
            return finish_failure(
                envelope,
                plan::Failure::new(
                    "pre_sync_failed",
                    cycle.error.clone().unwrap_or_else(|| {
                        "pre-sync reported a conflict".to_string()
                    }),
                    Some("resolve the sync problem before retrying"),
                ),
                json,
            );
        }
    }

    let started = Instant::now();
    loop {
        let scan = match scan_snapshot(&config.bob_dir) {
            Ok(scan) => scan,
            Err(error) => {
                return finish_failure(
                    report::Envelope::new(false, offline),
                    plan::Failure::new("scan_failed", error, None::<String>),
                    json,
                );
            }
        };
        let prepared =
            match plan::build(&config, &scan, &request, None, None, offline) {
                Ok(prepared) => prepared,
                Err(failure)
                    if failure.code == "stale_snapshot"
                        && started.elapsed() < RETRY_TIMEOUT =>
                {
                    eprintln!(
                    "vault changed during planning; rescanning and retrying"
                );
                    continue;
                }
                Err(failure) => {
                    return finish_failure(
                        report::Envelope::new(false, offline),
                        failure,
                        json,
                    )
                }
            };
        let mut envelope = report::Envelope::new(false, offline);
        if shell.warning.is_some() {
            envelope.mode = "not_a_worktree";
        }
        envelope.changed = !prepared.write_plan.outputs.is_empty();
        envelope.references = prepared.results.clone();
        envelope.warnings = prepared.warnings.clone();
        if let Some(cycle) = &shell.pre_sync {
            envelope.sync = sync_view(cycle, true);
        }
        if prepared.write_plan.outputs.is_empty() {
            if let Some(warning) = &shell.warning {
                envelope.warnings.push(warning.clone());
            }
            if let Some(cycle) = &shell.pre_sync {
                envelope.sync = sync_view(cycle, true);
            }
            print(&envelope, json);
            return 0;
        }

        let vault = config.bob_dir.clone();
        let scan_vault = vault.clone();
        let mut session = ApplySession::production(Box::new(move || {
            crate::native::task_move::rescan_markdown_paths(&scan_vault)
        }));
        session.tool = "ref-reparent";
        match apply_plan(&prepared.write_plan, &session) {
            Ok(ApplyOutcome::NoOp) => {
                envelope.changed = false;
                if let Some(cycle) = &shell.pre_sync {
                    envelope.sync = sync_view(cycle, true);
                }
                print(&envelope, json);
                return 0;
            }
            Ok(ApplyOutcome::Applied {
                applied_files,
                recovery_directory,
            }) => {
                envelope.applied = true;
                envelope.applied_paths =
                    display_paths(&config.bob_dir, &applied_files);
                envelope.recovery =
                    Some(recovery_directory.display().to_string());
                if shell.worktree {
                    match shell.commit(
                        &config.bob_dir,
                        &applied_files,
                        &commit_subject(&request, &prepared),
                    ) {
                        Ok(Some(commit)) => {
                            envelope.committed = true;
                            envelope.commit.sha = commit.sha;
                            envelope.commit.subject = Some(commit.subject);
                            envelope.commit.paths = commit
                                .paths
                                .iter()
                                .map(|path| display_path(path))
                                .collect();
                        }
                        Ok(None) => {}
                        Err(error) => {
                            envelope.ok = false;
                            envelope.error = Some(error_view(plan::Failure::new(
                                "commit_failed",
                                format!("files were applied, but the local commit failed: {error}"),
                                Some("resolve the Git failure before retrying; do not replay the move automatically"),
                            )));
                        }
                    }
                }
                if let Some(warning) = &shell.warning {
                    envelope.warnings.push(warning.clone());
                }
                if let Some(cycle) = &shell.pre_sync {
                    envelope.sync = sync_view(cycle, true);
                }
                if envelope.committed && !offline {
                    let cycle = shell.post_sync();
                    envelope.sync = merge_post_sync(envelope.sync, &cycle);
                    if !cycle.ok || !cycle.conflicts.is_empty() {
                        envelope.ok = false;
                        envelope.error = Some(error_view(plan::Failure::new(
                            if cycle.conflicts.is_empty() { "post_sync_failed" } else { "post_sync_conflict" },
                            cycle.error.clone().unwrap_or_else(|| format!("post-sync conflict in {}", cycle.conflicts.join(", "))),
                            Some("local changes remain committed; run bob vault-sync after resolving the conflict"),
                        )));
                    }
                }
                print(&envelope, json);
                return i32::from(!envelope.ok);
            }
            Err(error) => {
                envelope.applied_paths =
                    display_paths(&config.bob_dir, &error.applied_files);
                envelope.deferred_paths =
                    display_paths(&config.bob_dir, &error.deferred_files);
                envelope.recovery = error
                    .recovery_directory
                    .as_ref()
                    .map(|path| path.display().to_string());
                let retryable = matches!(
                    error.reason,
                    ReasonCode::VaultChanged
                        | ReasonCode::QuietPeriod
                        | ReasonCode::UnstableRead
                ) && error.applied_files.is_empty();
                if retryable && started.elapsed() < RETRY_TIMEOUT {
                    continue;
                }
                let partial = !error.applied_files.is_empty();
                if partial {
                    envelope.applied = true;
                    envelope.ok = false;
                    envelope.error = Some(error_view(plan::Failure::new(
                        "partial_apply",
                        format!("{}; applied [{}], deferred [{}]", error.message, envelope.applied_paths.join(", "), envelope.deferred_paths.join(", ")),
                        Some("inspect the recovery directory and applied files; selectors are not replayed automatically"),
                    )));
                    if shell.worktree {
                        match shell.commit(&config.bob_dir, &error.applied_files, &commit_subject(&request, &prepared)) {
                            Ok(Some(commit)) => {
                                envelope.committed = true;
                                envelope.commit.sha = commit.sha;
                                envelope.commit.subject = Some(commit.subject);
                                envelope.commit.paths = commit.paths.iter().map(|path| display_path(path)).collect();
                            }
                            Ok(None) => {}
                            Err(commit_error) => envelope.warnings.push(format!("partial files remain uncommitted: {commit_error}")),
                        }
                    } else if let Some(warning) = &shell.warning {
                        envelope.warnings.push(warning.clone());
                    }
                    if envelope.committed && !offline {
                        let cycle = shell.post_sync();
                        envelope.sync = merge_post_sync(envelope.sync, &cycle);
                    }
                } else {
                    envelope.ok = false;
                    envelope.error = Some(error_view(plan::Failure::new("guarded_write_failed", error.message, Some("no files were applied; resolve the reported condition and retry"))));
                }
                print(&envelope, json);
                return 1;
            }
        }
    }
}

fn normalize(
    items: Vec<String>,
    parent_option: Option<String>,
) -> Result<(Vec<String>, String), plan::Failure> {
    match parent_option {
        Some(parent) if !items.is_empty() => Ok((items, parent)),
        Some(_) => Err(syntax_failure("batch form needs at least one REF after -P <PARENT>")),
        None if items.len() == 2 => Ok((vec![items[0].clone()], items[1].clone())),
        None => Err(syntax_failure("single form needs exactly <REF> <PARENT>; batch form is -P <PARENT> <REF>...")),
    }
}

fn syntax_failure(message: &str) -> plan::Failure {
    let mut failure = plan::Failure::new(
        "usage",
        message,
        Some("run bob ref reparent --help for both forms"),
    );
    failure.exit = 2;
    failure
}

fn finish_failure(
    mut envelope: report::Envelope,
    failure: plan::Failure,
    json: bool,
) -> i32 {
    let exit = failure.exit;
    envelope.ok = false;
    envelope.error = Some(error_view(failure));
    print(&envelope, json);
    exit
}

fn error_view(failure: plan::Failure) -> report::ErrorView {
    report::ErrorView {
        code: failure.code,
        message: failure.message,
        hint: failure.hint,
        candidates: failure.candidates,
    }
}

fn print(envelope: &report::Envelope, json: bool) {
    if json {
        report::print_json(envelope);
    } else {
        report::print_human(envelope);
    }
}

fn sync_view(
    cycle: &crate::native::vault_sync::CycleReport,
    pre: bool,
) -> report::SyncView {
    report::SyncView {
        ok: cycle.ok,
        files_committed: if pre { cycle.files_committed } else { 0 },
        pushed: !pre && cycle.pushed,
        conflicts: cycle.conflicts.clone(),
        error: cycle.error.clone(),
    }
}

fn merge_post_sync(
    mut before: report::SyncView,
    after: &crate::native::vault_sync::CycleReport,
) -> report::SyncView {
    if before.error.is_none() && before.conflicts.is_empty() {
        before.ok = after.ok;
    }
    before.pushed = after.pushed;
    before.conflicts = after.conflicts.clone();
    before.error = after.error.clone();
    before
}

fn display_paths(vault: &Path, paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|path| {
            path.strip_prefix(vault)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect()
}

fn display_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn commit_subject(
    request: &plan::Request,
    prepared: &plan::Prepared,
) -> String {
    let parent = prepared
        .results
        .first()
        .map(|item| item.to.route.as_str())
        .unwrap_or(&request.parent);
    if prepared.results.len() == 1 {
        format!(
            "bob ref reparent {} -> {parent}",
            Path::new(&prepared.results[0].path)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(&prepared.results[0].path)
        )
    } else {
        format!(
            "bob ref reparent {} references -> {parent}",
            prepared.results.len()
        )
    }
}
