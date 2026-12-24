//! Git worktree detection and the commit/push lifecycle as structured
//! outcomes.
//!
//! Nothing here prints to stdout: every step records its result in a
//! [`GitReport`] so human and JSON rendering read the same facts. Subprocess
//! diagnostics go to stderr only.
use super::*;

use crate::native::vault_sync;

/// `failure.step` when vault-sync could not finish a rejected push.
const VAULT_SYNC_STEP: &str = "vault-sync";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GitOutcome {
    /// Git was not touched (dry run, empty plan, or an earlier failure).
    NotRun,
    /// Git ran far enough to decide there was nothing to commit or no
    /// worktree to commit into.
    Skipped,
    /// The touched paths were committed and pushed.
    Pushed,
    /// A Git step failed; the vault changes were already applied.
    Failed,
}

impl GitOutcome {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::NotRun => "not_run",
            Self::Skipped => "skipped",
            Self::Pushed => "pushed",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GitFailure {
    pub(super) step: &'static str,
    pub(super) message: String,
    pub(super) exit_code: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GitReport {
    pub(super) outcome: GitOutcome,
    pub(super) skip_reason: Option<&'static str>,
    pub(super) warning: Option<String>,
    pub(super) detected_worktree: bool,
    pub(super) staged_paths: Option<usize>,
    pub(super) committed: bool,
    pub(super) commit_message: Option<String>,
    pub(super) pushed: bool,
    /// The archive's own push was rejected and vault-sync pushed instead.
    /// Only the human report says so.
    pub(super) pushed_by_vault_sync: bool,
    pub(super) paths: Vec<PathBuf>,
    pub(super) failure: Option<GitFailure>,
}

impl GitReport {
    pub(super) fn not_run(reason: &'static str) -> Self {
        Self {
            outcome: GitOutcome::NotRun,
            skip_reason: Some(reason),
            warning: None,
            detected_worktree: false,
            staged_paths: None,
            committed: false,
            commit_message: None,
            pushed: false,
            pushed_by_vault_sync: false,
            paths: Vec::new(),
            failure: None,
        }
    }

    fn skipped(reason: &'static str) -> Self {
        Self {
            outcome: GitOutcome::Skipped,
            ..Self::not_run(reason)
        }
    }

    /// The Git step was deliberately not needed: nothing was changed.
    pub(super) fn no_changes() -> Self {
        Self::skipped("no_changes")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GitDetection {
    Worktree,
    NotWorktree,
    /// The vault sits inside another repository's worktree.
    NotOwnRepository,
    MissingGit,
}

/// Commit exactly `touched_paths` and push, reporting every step.
///
/// A push that the remote rejects is finished by one vault-sync cycle, so the
/// caller must hold the maintenance lock.
///
/// Only called after a complete guarded apply. A non-worktree vault or a
/// missing `git` skips with a warning; a failing step stops the lifecycle and
/// is recorded as a failure — the vault changes are already on disk and the
/// archive mutation is never replayed.
pub(super) fn finish_git(
    vault: &Path,
    child_env: &ChildEnv,
    touched_paths: Vec<PathBuf>,
) -> GitReport {
    let mut report = GitReport::skipped("not_worktree");
    report.paths = touched_paths.clone();
    match detect_git_worktree(vault, child_env) {
        Ok(GitDetection::Worktree) => {
            report.detected_worktree = true;
            report.outcome = GitOutcome::NotRun;
            report.skip_reason = None;
        }
        Ok(GitDetection::NotWorktree) => {
            report.warning = Some(
                "vault is not a git worktree; skipping commit and push"
                    .to_string(),
            );
            return report;
        }
        Ok(GitDetection::NotOwnRepository) => {
            report.warning = Some(ob::NOT_OWN_REPOSITORY.to_string());
            return report;
        }
        Ok(GitDetection::MissingGit) => {
            report.skip_reason = Some("git_missing");
            report.warning = Some(
                "git command not found; skipping commit and push".to_string(),
            );
            return report;
        }
        Err(failure) => return failed(report, failure),
    }

    if let Err(failure) = stage_git_paths(vault, child_env, &touched_paths) {
        return failed(report, failure);
    }
    report.staged_paths = Some(touched_paths.len());

    match git_has_staged_changes(vault, child_env, &touched_paths) {
        Ok(true) => {}
        Ok(false) => {
            report.outcome = GitOutcome::Skipped;
            report.skip_reason = Some("nothing_to_commit");
            return report;
        }
        Err(failure) => return failed(report, failure),
    }

    let message = collect_done_commit_message();
    if let Err(failure) =
        commit_git_paths(vault, child_env, &message, &touched_paths)
    {
        return failed(report, failure);
    }
    report.committed = true;
    report.commit_message = Some(message);
    if let Err(failure) = publish(vault, child_env, &mut report) {
        return failed(report, failure);
    }
    report.pushed = true;
    report.outcome = GitOutcome::Pushed;
    report
}

fn failed(mut report: GitReport, failure: GitFailure) -> GitReport {
    report.outcome = GitOutcome::Failed;
    report.skip_reason = None;
    report.failure = Some(failure);
    report
}

pub(super) fn detect_git_worktree(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<GitDetection, GitFailure> {
    match ob::vault_git_root(vault, child_env) {
        Ok(ob::VaultGitRoot::Root) => Ok(GitDetection::Worktree),
        Ok(ob::VaultGitRoot::NotWorktree) => Ok(GitDetection::NotWorktree),
        Ok(ob::VaultGitRoot::Nested { .. }) => {
            Ok(GitDetection::NotOwnRepository)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Ok(GitDetection::MissingGit)
        }
        Err(error) => Err(spawn_failure("git rev-parse", &error)),
    }
}

/// Vault-relative touched paths, sorted and deduplicated.
pub(super) fn touched_git_paths(applied: &[PathBuf]) -> Vec<PathBuf> {
    applied
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn stage_git_paths(
    vault: &Path,
    child_env: &ChildEnv,
    paths: &[PathBuf],
) -> Result<(), GitFailure> {
    let mut command = ob::git_command_literal(vault, child_env);
    command.arg("add").arg("--").args(paths);
    run_git_success(command, "git add")
}

fn git_has_staged_changes(
    vault: &Path,
    child_env: &ChildEnv,
    paths: &[PathBuf],
) -> Result<bool, GitFailure> {
    let mut command = ob::git_command_literal(vault, child_env);
    command
        .arg("diff")
        .arg("--cached")
        .arg("--quiet")
        .arg("--exit-code")
        .arg("--")
        .args(paths);
    let output = command
        .output()
        .map_err(|error| spawn_failure("git diff", &error))?;

    match output.status.code() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(report_git_failure("git diff --cached", &output)),
    }
}

fn commit_git_paths(
    vault: &Path,
    child_env: &ChildEnv,
    message: &str,
    paths: &[PathBuf],
) -> Result<(), GitFailure> {
    let mut command = ob::git_command_literal(vault, child_env);
    command
        .arg("commit")
        .arg("-m")
        .arg(message)
        .arg("--")
        .args(paths);
    run_git_success(command, "git commit")
}

/// Push the archive commit. When the remote rejects it, let vault-sync fetch,
/// merge block by block, and push. Every other failure stands.
///
/// The cycle always works on `BOB_DIR`, so a rejected push of any other vault
/// stands too.
fn publish(
    vault: &Path,
    child_env: &ChildEnv,
    report: &mut GitReport,
) -> Result<(), GitFailure> {
    const ACTION: &str = "git push";
    let mut command = ob::git_command(vault, child_env);
    command.arg("push");
    let output = command
        .output()
        .map_err(|error| spawn_failure(ACTION, &error))?;
    if output.status.success() {
        return Ok(());
    }
    if !vault_sync::is_rejected_push(&merged_output(&output))
        || vault_sync::vault_identity_problem(vault).is_some()
    {
        return Err(report_git_failure(ACTION, &output));
    }

    eprintln!(
        "{COMMAND_NAME}: the push was rejected, usually because another machine pushed first; vault-sync is merging and pushing"
    );
    // Quiet, because `-f json` allows one document on stdout.
    let cycle =
        vault_sync::run_cycle_with_existing_lock_report(child_env, true);
    if !cycle.ok {
        let detail = cycle
            .error
            .unwrap_or_else(|| "vault sync reported failure".to_string());
        return Err(GitFailure {
            step: VAULT_SYNC_STEP,
            message: format!("{VAULT_SYNC_STEP} failed: {detail}"),
            exit_code: cycle.exit_code.max(1),
        });
    }
    report.pushed_by_vault_sync = true;
    if !cycle.conflicts.is_empty() {
        report.warning = Some(format!(
            "vault-sync set aside part of a change in {}; see `bob conflicts`",
            cycle.conflicts.join(", ")
        ));
    }
    Ok(())
}

fn run_git_success(
    mut command: Command,
    action: &'static str,
) -> Result<(), GitFailure> {
    let output = command
        .output()
        .map_err(|error| spawn_failure(action, &error))?;

    if output.status.success() {
        Ok(())
    } else {
        Err(report_git_failure(action, &output))
    }
}

fn spawn_failure(action: &'static str, error: &io::Error) -> GitFailure {
    let message = format!("failed to run {action}: {error}");
    eprintln!("{COMMAND_NAME}: {message}");
    GitFailure {
        step: action,
        message,
        exit_code: 1,
    }
}

/// Echo a failed subprocess's output to stderr and describe the failure.
fn report_git_failure(action: &'static str, output: &Output) -> GitFailure {
    write_stderr_output(&merged_output(output));
    let exit_code = bob_env::exit_code(output.status);
    let message = format!("{action} failed with exit code {exit_code}");
    eprintln!("{COMMAND_NAME}: {message}");
    GitFailure {
        step: action,
        message,
        exit_code,
    }
}

pub(super) fn collect_done_commit_message() -> String {
    format!(
        "{} {}",
        super::COMMAND_NAME,
        bob_env::current_datetime().format("%Y-%m-%d")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn run_git(vault: &Path, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(vault)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn collect_done_git_paths_keep_glob_siblings_out_of_the_commit() {
        let temp = tempfile::tempdir().expect("vault");
        let vault = temp.path();
        run_git(vault, &["init", "-q"]);
        run_git(vault, &["config", "user.email", "test@example.com"]);
        run_git(vault, &["config", "user.name", "Test"]);
        run_git(vault, &["config", "commit.gpgsign", "false"]);
        fs::write(vault.join("What is Rust?.md"), "old named file\n")
            .expect("named file");
        fs::write(vault.join("What is RustX.md"), "old sibling\n")
            .expect("sibling");
        run_git(vault, &["add", "-A"]);
        run_git(vault, &["commit", "-q", "-m", "fixture"]);

        fs::write(vault.join("What is Rust?.md"), "new named file\n")
            .expect("edit named file");
        fs::write(vault.join("What is RustX.md"), "new sibling\n")
            .expect("edit sibling");
        let child_env = ob::child_env();
        let named = [PathBuf::from("What is Rust?.md")];

        stage_git_paths(vault, &child_env, &named).expect("stage named path");
        assert!(git_has_staged_changes(vault, &child_env, &named)
            .expect("diff named"));
        assert!(
            !git_has_staged_changes(
                vault,
                &child_env,
                &[PathBuf::from("What is RustX.md")],
            )
            .expect("diff sibling"),
            "staging the question-mark filename must not stage its glob sibling"
        );
        commit_git_paths(vault, &child_env, "literal filename", &named)
            .expect("commit named path");

        let committed = Command::new("git")
            .arg("-C")
            .arg(vault)
            .args(["show", "HEAD:What is Rust?.md"])
            .output()
            .expect("read committed file");
        assert!(committed.status.success());
        assert_eq!(committed.stdout, b"new named file\n");
        let sibling_diff = Command::new("git")
            .arg("-C")
            .arg(vault)
            .args(["diff", "--quiet", "HEAD", "--", "What is RustX.md"])
            .status()
            .expect("check sibling worktree diff");
        assert!(
            !sibling_diff.success(),
            "the sibling edit remains in the worktree after committing the named file"
        );
    }
}
