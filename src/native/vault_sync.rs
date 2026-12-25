use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    fs::{self, OpenOptions},
    io::{self, Write},
    iter,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

use chrono::{Local, SecondsFormat};
use clap::{
    builder::NonEmptyStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde::{Deserialize, Serialize};

use super::{
    conflicts::{self, note_name, Item},
    env as bob_env,
    human_bytes::human_bytes,
    note_queue::overview::{Overview, Trouble},
    ob::{self, ChildEnv},
    style::Styler,
    vault_clobber, vault_emptied,
    vault_task_loss::{self, PendingTaskLoss, TaskLossRecord},
};

mod marker;
mod merge;
mod queue;
mod records;

use queue::NoteQueue;

const COMMAND_NAME: &str = "bob vault-sync";
const REMOTE: &str = "origin";
const BRANCH: &str = "master";
pub(crate) const LARGE_FILE_WARNING_BYTES: u64 = 50 * 1024 * 1024;
pub(crate) const LARGE_FILE_LIMIT_BYTES: u64 = 95 * 1024 * 1024;
const MAX_PUSH_RETRIES: usize = 3;
/// Merges one cycle starts over because a note was saved meanwhile.
const MAX_INTERRUPTED_MERGES: usize = 3;
const CONFLICTS_DIR: &str = "_conflicts";
const CONFLICT_LOG: &str = "_conflicts/sync_conflicts.md";
const HALT_RUNBOOK: &str =
    "https://bobs-org.github.io/vault-git-sync/#halted-sync";
const RECENT_CLOBBER_CAP: usize = 10;
const RECENT_TASK_LOSS_CAP: usize = 10;
static STATUS_TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let args = default_run_args(args);
    let matches = match build_cli().try_get_matches_from(
        iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => {
            let exit_code = error.exit_code();
            if let Err(print_error) = error.print() {
                // A closed pipe renders nothing: stay quiet instead of
                // reporting the failed render, but keep clap's own exit
                // code so a usage error never reports success.
                if print_error.kind() != std::io::ErrorKind::BrokenPipe {
                    eprintln!(
                        "{COMMAND_NAME}: failed to print command-line error: {print_error}"
                    );
                }
            }
            return exit_code;
        }
    };

    match matches.subcommand() {
        Some(("run", sub_matches)) => {
            run_cycle(RunOptions::from_matches(sub_matches))
        }
        Some(("enroll", sub_matches)) => {
            queue::run_enroll(sub_matches.get_flag("replace"))
        }
        Some(("status", sub_matches)) => run_status(sub_matches),
        Some((name, _)) => {
            eprintln!("{COMMAND_NAME}: unknown subcommand: {name}");
            2
        }
        None => 2,
    }
}

fn default_run_args(args: Vec<OsString>) -> Vec<OsString> {
    let Some(first) = args.first() else {
        return vec![OsString::from("run")];
    };
    if first == OsStr::new("-h")
        || first == OsStr::new("--help")
        || first == OsStr::new("enroll")
        || first == OsStr::new("run")
        || first == OsStr::new("status")
    {
        return args;
    }
    if first.to_string_lossy().starts_with('-') {
        return iter::once(OsString::from("run")).chain(args).collect();
    }
    args
}

pub(crate) fn build_cli() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("Reconcile the Bob vault through Git")
        .long_about(
            "Run one lock-protected Git reconcile cycle for the Bob vault, \
             report the last recorded cycle status, or enroll this machine \
             to make the note changes that servers queue.",
        )
        .subcommand(enroll_command())
        .subcommand(run_command())
        .subcommand(status_command())
        .after_help(
            "Examples:\n  bob vault-sync\n  bob vault-sync enroll\n  bob vault-sync run --dry-run\n  bob vault-sync status --json\n\n\
Environment:\n  BOB_DIR                    Bob vault root; defaults to ~/bob\n  \
BOB_VAULT_SYNC_LOCK_FILE   lock file; defaults to ${XDG_RUNTIME_DIR:-/tmp}/bob_sync.lock\n  \
BOB_VAULT_SYNC_NOTIFY      set to 0 to suppress desktop notifications (vault-sync clobber/conflict and Gmail archive receipts)\n  \
BOB_VAULT_SYNC_STATE_FILE  status JSON path; defaults to ${XDG_STATE_HOME:-$HOME/.local/state}/bob-cli/vault-sync.json\n  \
NO_COLOR                   disable color even when stdout is a TTY\n\n\
Legacy BOB_BULK_GIT_COMMIT_* and BOB_SYNC_* environment variables are no longer recognized; use BOB_VAULT_SYNC_*.",
        )
}

fn run_command() -> ClapCommand {
    ClapCommand::new("run")
        .about("Run one reconcile cycle (default)")
        .arg(dry_run_arg())
        .arg(message_arg())
        .arg(quiet_arg())
}

fn enroll_command() -> ClapCommand {
    ClapCommand::new("enroll")
        .about("Have this machine make the note changes servers queue")
        .long_about(
            "Make this machine the one that makes queued changes to notes.\n\n\
             A server does not edit notes that somebody may have open. It \
             queues the change in the vault, and the vault sync of the one \
             enrolled machine, the Mac, makes it. Run this there once per \
             vault.\n\n\
             The next vault sync publishes the enrollment. The sync after \
             that starts making changes, once it has seen the enrollment on \
             the remote. A machine listed in notes.servers cannot enroll, \
             and neither can a second machine unless it takes over with \
             --replace. `bob vault-sync status` shows who is enrolled, what \
             is still queued, and what to do when nothing moves.",
        )
        .after_help(
            "Examples:\n  bob vault-sync enroll\n  bob vault-sync enroll --replace\n\n\
Files:\n  <vault>/.bob/note-queue/<host>.jsonl                  what this machine publishes\n  \
${XDG_STATE_HOME:-~/.local/state}/bob-cli/note-queue/  the ID of this machine, one per vault\n\n\
See docs/vault-git-sync.md for how queued changes are made.",
        )
        .arg(
            Arg::new("replace")
                .long("replace")
                .short('r')
                .action(ArgAction::SetTrue)
                .help("Take over from every machine enrolled before"),
        )
}

fn status_command() -> ClapCommand {
    ClapCommand::new("status")
        .about("Report the last reconcile cycle")
        .after_help(
            "Files:\n  \
${XDG_STATE_HOME:-~/.local/state}/bob-cli/agent-tasks-changed  empty; its time says when a sync last brought in a change to a task of an agent\n\n\
See docs/vault-git-sync.md for every field.",
        )
        .arg(
            Arg::new("json")
                .long("json")
                .short('j')
                .action(ArgAction::SetTrue)
                .help("Print the machine-readable status record"),
        )
}

fn dry_run_arg() -> Arg {
    Arg::new("dry-run")
        .long("dry-run")
        .short('n')
        .action(ArgAction::SetTrue)
        .help(
            "Report the cycle without staging, committing, merging, or pushing",
        )
}

fn message_arg() -> Arg {
    Arg::new("message")
        .long("message")
        .short('m')
        .value_name("MESSAGE")
        .value_parser(NonEmptyStringValueParser::new())
        .help("Override the generated Git commit message")
}

fn quiet_arg() -> Arg {
    Arg::new("quiet")
        .long("quiet")
        .short('q')
        .action(ArgAction::SetTrue)
        .help("Suppress per-step logging; errors and conflicts still print")
}

/// Completion-only entry: the runtime `build_cli()` plus the default
/// `run` options mounted on the parent so bare
/// `bob vault-sync [run options]` parses for completion.
pub(crate) fn completion_command() -> ClapCommand {
    build_cli()
        .arg(dry_run_arg())
        .arg(message_arg())
        .arg(quiet_arg())
        .args_conflicts_with_subcommands(true)
}

#[derive(Debug, Clone, Default)]
struct RunOptions {
    dry_run: bool,
    message: Option<String>,
    quiet: bool,
    /// Standalone `bob vault-sync` recovers a pending overwrite intent
    /// (taking `scan.lock`). In-process `run_cycle_with_existing_lock*`
    /// callers refuse to stage while an intent is pending, except those
    /// that already recovered before invoking the cycle.
    recover_overwrite_intent: bool,
    /// Vault-relative paths intake is holding for its scoped commit.
    /// Untracked matches stay out of this cycle's `git add -A`; tracked
    /// or reused files still sync.
    skip_untracked: Vec<PathBuf>,
}

impl RunOptions {
    fn from_matches(matches: &ArgMatches) -> Self {
        Self {
            dry_run: matches.get_flag("dry-run"),
            message: matches.get_one::<String>("message").cloned(),
            quiet: matches.get_flag("quiet"),
            recover_overwrite_intent: true,
            skip_untracked: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct StatusRecord {
    last_attempt_at: Option<String>,
    last_success_at: Option<String>,
    local_sha: Option<String>,
    remote_sha: Option<String>,
    files_committed: usize,
    push_retries: usize,
    duration_ms: u64,
    conflicts: Vec<String>,
    /// Machine-readable kind of `last_error` (`"network"` when the remote
    /// was unreachable). Additive: absent or null means no typed kind.
    #[serde(default)]
    last_error_kind: Option<String>,
    /// Markdown paths whose conflict was merged by block in this cycle with
    /// nothing set aside (no conflict copy).
    #[serde(default)]
    auto_merged: Vec<String>,
    /// Emptied notes restored this cycle, for the notification.
    #[serde(skip)]
    refilled: Vec<String>,
    interrupted_merge_recovered: bool,
    #[serde(default)]
    aborted_merge_head: Option<String>,
    #[serde(default)]
    halted_merge_head: Option<String>,
    #[serde(default)]
    interrupted_fast_forward_recovered: bool,
    last_error: Option<String>,
    #[serde(default)]
    clobbers: Vec<ClobberRecord>,
    #[serde(default)]
    recent_clobbers: Vec<ClobberRecord>,
    #[serde(default)]
    pending_task_losses: Vec<PendingTaskLoss>,
    #[serde(default)]
    task_losses: Vec<TaskLossRecord>,
    #[serde(default)]
    recent_task_losses: Vec<TaskLossRecord>,
    /// The last notification about open conflicts. Each machine keeps its
    /// own clock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conflict_reminder: Option<records::Reminder>,
    /// Why this machine could not make a queued change, and since when.
    /// `status` reports it under `note_queue`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note_queue_error: Option<Trouble>,
}

/// Whether vault-sync is keeping this vault up to date, for clients that show
/// conflicts. A stopped sync matters even when nothing is in conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SyncState {
    Ok,
    /// Stopped until a merge is finished by hand. Nothing syncs.
    Halted,
    /// The remote could not be reached. The next cycle tries again.
    Offline,
    /// The last cycle failed for another reason. The next one tries again.
    Failed,
    /// No cycle has run here, or the record is about another vault.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SyncHealth {
    pub(crate) state: SyncState,
    pub(crate) reason: Option<String>,
    pub(crate) runbook: Option<String>,
    pub(crate) last_attempt_at: Option<String>,
    pub(crate) last_success_at: Option<String>,
}

pub(crate) fn health(vault: &Path) -> SyncHealth {
    let unknown = |reason: Option<String>| SyncHealth {
        state: SyncState::Unknown,
        reason,
        runbook: None,
        last_attempt_at: None,
        last_success_at: None,
    };
    if vault_identity_problem(vault).is_some() {
        return unknown(None);
    }
    let status = match read_status_record(&state_file_path()) {
        Ok(Some(status)) => status,
        Ok(None) => return unknown(None),
        Err(error) => {
            return unknown(Some(format!(
                "The vault-sync status record cannot be read: {error}"
            )));
        }
    };
    let (state, reason, runbook) = if let Some(sha) = &status.halted_merge_head
    {
        (
            SyncState::Halted,
            Some(format!(
                "The merge of origin/master {} was interrupted twice. Finish or abort it by hand; nothing syncs until then.",
                short_sha(sha)
            )),
            Some(HALT_RUNBOOK.to_string()),
        )
    } else if status.last_error_kind.as_deref() == Some("network") {
        (SyncState::Offline, status.last_error, None)
    } else if status.last_error.is_some() {
        (SyncState::Failed, status.last_error, None)
    } else {
        (SyncState::Ok, None, None)
    };
    SyncHealth {
        state,
        reason,
        runbook,
        last_attempt_at: status.last_attempt_at,
        last_success_at: status.last_success_at,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct ClobberRecord {
    path: String,
    matched_note: String,
    evidence: String,
    action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conflict_copy: Option<String>,
    detected_at: String,
}

fn run_cycle(options: RunOptions) -> i32 {
    let child_env = ob::child_env();
    let mut precheck_env = child_env.clone();
    precheck_env.retain(|(key, _)| key != OsStr::new("GIT_OPTIONAL_LOCKS"));
    precheck_env
        .push((OsString::from("GIT_OPTIONAL_LOCKS"), OsString::from("0")));
    let vault = bob_env::bob_dir();
    let precheck_started = Instant::now();
    if !options.dry_run
        && let Ok(Some(precheck)) = no_work_precheck(&vault, &precheck_env)
    {
        let notice = precheck.notice(&vault, &precheck_env);
        match write_no_work_status(
            &precheck.status_snapshot,
            &precheck.sha,
            precheck_started,
            notice.reminder.clone(),
        ) {
            Ok(true) => {
                records::send(&notice);
                print_log(&options, "vault is current; skipped bob_sync.lock");
                return 0;
            }
            Ok(false) => {}
            Err(error) => {
                eprintln!("{COMMAND_NAME}: failed to write status: {error}");
                return 1;
            }
        }
    }

    let _lock = match ob::acquire_lock_quiet_if_held() {
        Ok(lock) => lock,
        Err(code) => return code,
    };
    run_cycle_with_env(options, &child_env)
}

/// Return the common SHA when a read-only check proves that a standalone
/// sync has no work. Any uncertainty is an error so the caller falls through
/// to the existing locked cycle, which remains the authority.
struct NoWorkPrecheck {
    sha: String,
    status_snapshot: Option<Vec<u8>>,
    /// Conflicts that are still open. An idle vault reminds of them too.
    open: Vec<Item>,
    reminder: Option<records::Reminder>,
}

impl NoWorkPrecheck {
    fn notice(&self, vault: &Path, child_env: &ChildEnv) -> records::Notice {
        if records::can_notify() {
            // An error of the queue needs a locked cycle, which clears it.
            let stall = queue::stall(vault, child_env, None);
            records::notice(
                &self.open,
                stall,
                self.reminder.as_ref(),
                &now_rfc3339(),
            )
        } else {
            records::Notice {
                body: None,
                reminder: self.reminder.clone(),
            }
        }
    }
}

fn no_work_precheck(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<Option<NoWorkPrecheck>, CycleError> {
    ob::verify_bob_worktree(vault, child_env).map_err(CycleError::fatal)?;

    if crate::native::highlights_ref::overwrite::recovery::has_pending_intent(
        vault,
    )
    .map_err(CycleError::fatal)?
        || crate::native::vault_rewrite::has_pending(vault)
            .map_err(|failure| CycleError::fatal(failure.message))?
    {
        return Ok(None);
    }

    for marker in [
        "MERGE_HEAD",
        "rebase-merge",
        "rebase-apply",
        "CHERRY_PICK_HEAD",
        records::JOURNAL_STASH,
    ] {
        if git_path_exists(vault, child_env, marker)? {
            return Ok(None);
        }
    }
    if interrupted_fast_forward_pending(vault, child_env)? {
        return Ok(None);
    }

    let changed_paths = working_tree_status(vault, child_env)?;
    // Clobber candidates are a subset of changed tracked Markdown paths, so
    // an empty porcelain result proves there are none to quarantine.
    if !changed_paths.is_empty() {
        return Ok(None);
    }

    let state_file = state_file_path();
    let (status_snapshot, status) =
        read_status_snapshot(&state_file).map_err(CycleError::fatal)?;
    let task_losses = vault_task_loss::scan(
        vault,
        child_env,
        &status.pending_task_losses,
        &status.recent_task_losses,
        &now_rfc3339(),
    )
    .map_err(CycleError::fatal)?;
    if !task_losses.pending.is_empty()
        || !task_losses.confirmed.is_empty()
        || !task_losses.would_report.is_empty()
    {
        return Ok(None);
    }

    let remote_sha = ls_remote_master(vault, child_env)?;
    let Some(remote_sha) = remote_sha else {
        return Ok(None);
    };
    let cached_sha = cached_origin_master(vault, child_env)?;
    let local_sha = rev_parse(vault, child_env, "HEAD")?;
    if cached_sha.as_deref() != Some(remote_sha.as_str())
        || local_sha.as_deref() != Some(remote_sha.as_str())
    {
        return Ok(None);
    }

    if git_tuning_needed(vault, child_env)? {
        return Ok(None);
    }

    // `git status` says nothing about a journal the vault ignores, and a
    // change that is back in the vault still needs its answer written.
    if records::has_untracked_journal(vault, child_env)?
        || queue::needs_cycle(vault, child_env)
    {
        return Ok(None);
    }
    let standing = conflicts::standing(vault, child_env)
        .map_err(|error| CycleError::fatal(error.to_string()))?;
    if !standing.fixed.is_empty() {
        return Ok(None);
    }
    Ok(Some(NoWorkPrecheck {
        sha: remote_sha,
        status_snapshot,
        open: standing.items,
        reminder: status.conflict_reminder,
    }))
}

fn write_no_work_status(
    expected_snapshot: &Option<Vec<u8>>,
    sha: &str,
    started: Instant,
    reminder: Option<records::Reminder>,
) -> io::Result<bool> {
    write_no_work_status_at(
        &state_file_path(),
        expected_snapshot,
        sha,
        started,
        reminder,
    )
}

fn write_no_work_status_at(
    state_file: &Path,
    expected_snapshot: &Option<Vec<u8>>,
    sha: &str,
    started: Instant,
    reminder: Option<records::Reminder>,
) -> io::Result<bool> {
    let current_snapshot = read_status_bytes(state_file)?;
    if &current_snapshot != expected_snapshot {
        return Ok(false);
    }
    let mut status = match current_snapshot {
        Some(bytes) => {
            serde_json::from_slice(&bytes).map_err(io::Error::other)?
        }
        None => StatusRecord::default(),
    };
    let now = now_rfc3339();
    status.last_attempt_at = Some(now.clone());
    status.last_success_at = Some(now);
    status.local_sha = Some(sha.to_string());
    status.remote_sha = Some(sha.to_string());
    status.files_committed = 0;
    status.push_retries = 0;
    status.duration_ms = elapsed_ms(started);
    status.conflicts.clear();
    status.last_error_kind = None;
    status.auto_merged.clear();
    status.refilled.clear();
    status.conflict_reminder = reminder;
    status.note_queue_error = None;
    status.interrupted_merge_recovered = false;
    status.aborted_merge_head = None;
    status.halted_merge_head = None;
    status.interrupted_fast_forward_recovered = false;
    status.last_error = None;
    status.clobbers.clear();
    status.pending_task_losses.clear();
    status.task_losses.clear();
    write_status_record(state_file, &status)?;
    Ok(true)
}

/// Local Git settings each locked cycle converges the vault to.
///
/// `core.fsmonitor` is only ever turned off. Bob installs new notes with
/// `hard_link(temp, target)` (a no-clobber create), and macOS FSEvents never
/// reports deleting a file that was once hard-linked, so Git's builtin
/// fsmonitor would hide those deletions from `git status` and `git add -A`
/// and they would never sync. Earlier bob versions enabled it on macOS;
/// this resets those vaults.
const GIT_TUNING: [(&str, bool); 3] = [
    ("core.untrackedCache", true),
    ("fetch.writeCommitGraph", true),
    ("core.fsmonitor", false),
];

/// Whether `key` must be rewritten to reach `want`.
///
/// A setting bob only turns off is left alone when it is unset or holds a
/// non-boolean value (a `core.fsmonitor` hook path is the user's choice).
fn git_tuning_differs(
    vault: &Path,
    child_env: &ChildEnv,
    key: &str,
    want: bool,
) -> Result<bool, CycleError> {
    let output = git_output(
        vault,
        child_env,
        ["config", "--local", "--type=bool", "--get", key],
    )?;
    let enabled = match output.status.code() {
        Some(0) => String::from_utf8_lossy(&output.stdout)
            .trim()
            .eq_ignore_ascii_case("true"),
        Some(1) => false,
        Some(128) if !want => return Ok(false),
        _ => {
            return Err(CycleError::from_output("git config --get", output));
        }
    };
    Ok(enabled != want)
}

fn git_tuning_needed(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<bool, CycleError> {
    for (key, want) in GIT_TUNING {
        if git_tuning_differs(vault, child_env, key, want)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn tune_git(
    vault: &Path,
    child_env: &ChildEnv,
    options: &RunOptions,
) -> Result<(), CycleError> {
    for (key, want) in GIT_TUNING {
        if !git_tuning_differs(vault, child_env, key, want)? {
            continue;
        }
        let value = if want { "true" } else { "false" };
        git_success(vault, child_env, ["config", "--local", key, value])?;
        let verb = if want { "enabled" } else { "disabled" };
        print_log(options, &format!("{verb} local git config {key}={value}"));
        if key == "core.fsmonitor" {
            // Best effort: nothing queries the daemon once the setting is
            // off, so stop it rather than leave it watching the vault.
            // Platforms without the builtin daemon just report an error.
            let _ = git_output(vault, child_env, ["fsmonitor--daemon", "stop"]);
        }
    }
    Ok(())
}

pub(crate) fn run_cycle_with_existing_lock(child_env: &ChildEnv) -> i32 {
    run_cycle_with_env(RunOptions::default(), child_env)
}

/// Refuse an override that would sync a different vault. Call before taking
/// locks for an online mutation; offline writes and previews need no sync.
pub(crate) fn vault_identity_problem(vault: &Path) -> Option<String> {
    let actual = match fs::canonicalize(vault) {
        Ok(path) => path,
        Err(error) => {
            return Some(format!("resolve vault {}: {error}", vault.display()));
        }
    };
    let default = bob_env::bob_dir();
    let selected = match fs::canonicalize(&default) {
        Ok(path) => path,
        Err(error) => {
            return Some(format!(
                "resolve BOB_DIR {}: {error}",
                default.display()
            ));
        }
    };
    (actual != selected).then(|| {
        format!(
            "selected vault {} differs from BOB_DIR {}",
            actual.display(),
            selected.display()
        )
    })
}

/// Outcome of one in-process vault-sync cycle for programmatic callers.
pub(crate) struct CycleReport {
    pub ok: bool,
    /// The raw process outcome. `bob task archive` exits with it when a
    /// cycle fails; most callers render `ok`/`error` instead.
    pub exit_code: i32,
    pub error: Option<String>,
    /// Machine-readable failure kind (`Some("network")` when the remote
    /// was unreachable). Additive; `None` preserves the old untyped shape.
    pub error_kind: Option<&'static str>,
    pub files_committed: usize,
    pub conflicts: Vec<String>,
    pub pushed: bool,
    // Reserved for programmatic callers; `bob task reroll` reads the
    // commit it creates via `git rev-parse` in its own scoped step.
    #[allow(dead_code)]
    pub local_sha: Option<String>,
}

/// Structured report variant of the in-process vault-sync cycle.
///
/// Runs the same cycle and status-record writing as
/// [`run_cycle_with_existing_lock`]. When `quiet` is set, the `print_log`
/// stdout lines and the final stderr error print are suppressed (the caller
/// renders the error from the report); warnings stay on stderr.
pub(crate) fn run_cycle_with_existing_lock_report(
    child_env: &ChildEnv,
    quiet: bool,
) -> CycleReport {
    run_cycle_with_existing_lock_report_skipping(child_env, quiet, &[])
}

/// [`run_cycle_with_existing_lock_report`] that leaves the given
/// currently-untracked vault-relative paths unstaged. Tracked files in
/// the same list still sync. Scope this to intake pre-sync.
pub(crate) fn run_cycle_with_existing_lock_report_skipping(
    child_env: &ChildEnv,
    quiet: bool,
    skip_untracked: &[PathBuf],
) -> CycleReport {
    let options = RunOptions {
        quiet,
        skip_untracked: skip_untracked
            .iter()
            .filter(|path| !path.as_os_str().is_empty() && !path.is_absolute())
            .cloned()
            .collect(),
        ..RunOptions::default()
    };
    run_cycle_with_env_report(options, child_env, quiet).1
}

fn run_cycle_with_env(options: RunOptions, child_env: &ChildEnv) -> i32 {
    run_cycle_with_env_report(options, child_env, false).0
}

fn run_cycle_with_env_report(
    options: RunOptions,
    child_env: &ChildEnv,
    suppress_error_print: bool,
) -> (i32, CycleReport) {
    let vault = bob_env::bob_dir();
    let state_file = state_file_path();
    let styler = Styler::detect();

    let started = Instant::now();
    let mut status = read_status_record(&state_file)
        .unwrap_or_default()
        .unwrap_or_default();
    status.last_attempt_at = Some(now_rfc3339());
    status.files_committed = 0;
    status.push_retries = 0;
    status.duration_ms = 0;
    status.conflicts.clear();
    status.auto_merged.clear();
    status.refilled.clear();
    status.clobbers.clear();
    status.interrupted_merge_recovered = false;
    let halted_before = status.halted_merge_head.take();
    status.interrupted_fast_forward_recovered = false;
    status.last_error = None;
    status.last_error_kind = None;

    let outcome =
        run_cycle_inner(&vault, child_env, &options, &styler, &mut status);
    // A cycle that failed before it looked at the merge proves nothing about
    // it, so the alarm stays on.
    if outcome.is_err()
        && status.halted_merge_head.is_none()
        && let Some(sha) = halted_before
        && is_still_merging(&vault, child_env, &sha)
    {
        status.halted_merge_head = Some(sha);
    }
    if !options.dry_run {
        let notice = records::cycle_notice(&vault, child_env, &styler, &status);
        records::send(&notice);
        status.conflict_reminder = notice.reminder;
    }
    status.duration_ms = elapsed_ms(started);
    refresh_status_shas(&vault, child_env, &mut status);

    let report_of =
        |ok: bool,
         exit_code: i32,
         error: Option<String>,
         error_kind: Option<&'static str>| CycleReport {
            ok,
            exit_code,
            error,
            error_kind,
            files_committed: status.files_committed,
            conflicts: status.conflicts.clone(),
            pushed: ok && !options.dry_run,
            local_sha: status.local_sha.clone(),
        };

    match outcome {
        Ok(()) => {
            if options.dry_run {
                print_log(&options, "dry-run complete; status file unchanged");
                return (0, report_of(true, 0, None, None));
            }
            status.aborted_merge_head = None;
            status.last_success_at = status.last_attempt_at.clone();
            status.last_error = None;
            status.last_error_kind = None;
            if let Err(error) = write_status_record(&state_file, &status) {
                eprintln!(
                    "{COMMAND_NAME}: failed to write status file {}: {error}",
                    state_file.display()
                );
                return (
                    1,
                    report_of(
                        false,
                        1,
                        Some(format!(
                            "failed to write status file {}: {error}",
                            state_file.display()
                        )),
                        None,
                    ),
                );
            }
            print_log(
                &options,
                &format!("wrote status record {}", state_file.display()),
            );
            (0, report_of(true, 0, None, None))
        }
        Err(error) => {
            status.last_error = Some(error.message.clone());
            status.last_error_kind =
                error.is_network().then(|| "network".to_string());
            if !options.dry_run
                && let Err(write_error) =
                    write_status_record(&state_file, &status)
            {
                eprintln!(
                    "{COMMAND_NAME}: failed to write status file {}: {write_error}",
                    state_file.display()
                );
            }
            if !suppress_error_print {
                eprintln!("{}: {}", styler.red("error"), error.message);
            }
            let code = error.code;
            let error_kind = error.error_kind();
            let message = error.message;
            (code, report_of(false, code, Some(message), error_kind))
        }
    }
}

/// Whether the merge that halted sync is still waiting to be finished. When
/// Git cannot tell, it is.
fn is_still_merging(vault: &Path, child_env: &ChildEnv, sha: &str) -> bool {
    match git_path_exists(vault, child_env, "MERGE_HEAD") {
        Ok(false) => false,
        Ok(true) => rev_parse(vault, child_env, "MERGE_HEAD")
            .ok()
            .flatten()
            .is_none_or(|head| head == sha),
        Err(_) => true,
    }
}

fn run_cycle_inner(
    vault: &Path,
    child_env: &ChildEnv,
    options: &RunOptions,
    styler: &Styler,
    status: &mut StatusRecord,
) -> Result<(), CycleError> {
    ob::verify_bob_worktree(vault, child_env).map_err(CycleError::fatal)?;
    if !options.dry_run {
        tune_git(vault, child_env, options)?;
    }
    print_log(
        options,
        &format!("reconciling Bob vault at {}", vault.display()),
    );
    gate_pending_overwrite_intent(vault, child_env, options, styler)?;
    recover_pending_vault_rewrite(vault, child_env, options, styler)?;

    let interrupted_merge_recovered = recover_interrupted_operation(
        vault, child_env, options, styler, status,
    )?;
    status.interrupted_merge_recovered = interrupted_merge_recovered;
    let arrivals = marker::Arrivals::new(vault, child_env, options, styler);
    let before = arrivals.head();
    status.interrupted_fast_forward_recovered =
        complete_interrupted_fast_forward(vault, child_env, options, styler)?;
    arrivals.signal(before);

    status.task_losses.clear();
    let mut queue = NoteQueue::new(vault, child_env, options, styler);
    queue.publish();
    commit_local_changes(vault, child_env, options, styler, status)?;
    if options.dry_run {
        queue.describe_dry_run();
        return report_dry_run_remote_plan(vault, child_env, options);
    }

    let mut interruptions = 0;
    for attempt in 0..=MAX_PUSH_RETRIES {
        fetch_if_needed(vault, child_env, options)?;
        let mut before = arrivals.head();
        let mut made = queue.before_merge();
        while reconcile_origin_master(
            vault, child_env, options, styler, status,
        )? == merge::Merged::Interrupted
        {
            interruptions += 1;
            if interruptions > MAX_INTERRUPTED_MERGES {
                return Err(CycleError::fatal(
                    "notes kept being saved while they were merged; every save is kept and the next sync tries again",
                ));
            }
            warn(
                styler,
                "a note was saved during the merge; committing it and merging again",
            );
            commit_local_changes(vault, child_env, options, styler, status)?;
            before = arrivals.head();
            made = queue.before_merge();
        }
        queue.after_merge(made, status);
        // Before the push: when that fails, the next cycle sees nothing new.
        arrivals.signal(before);

        match push_origin_master(vault, child_env) {
            Ok(()) => {
                print_log(options, "pushed vault state");
                return Ok(());
            }
            Err(error)
                if error.is_non_fast_forward()
                    && attempt < MAX_PUSH_RETRIES =>
            {
                status.push_retries += 1;
                warn(
                    styler,
                    &format!(
                        "push rejected by a newer remote; retrying ({}/{MAX_PUSH_RETRIES})",
                        attempt + 1
                    ),
                );
                thread::sleep(Duration::from_millis(250));
            }
            Err(error) => return Err(error),
        }
    }

    Err(CycleError::fatal("push retry limit exceeded"))
}

/// Guard, stage and commit what changed in the working tree. A dry run only
/// says what it would stage.
fn commit_local_changes(
    vault: &Path,
    child_env: &ChildEnv,
    options: &RunOptions,
    styler: &Styler,
    status: &mut StatusRecord,
) -> Result<(), CycleError> {
    let mut changed_paths = working_tree_status(vault, child_env)?;
    let skip_untracked = untracked_skip_paths(
        vault,
        child_env,
        &options.skip_untracked,
        &changed_paths,
    )?;
    if !skip_untracked.is_empty() {
        changed_paths.retain(|entry| !skip_untracked.contains(&entry.path));
    }
    let emptied_force_add = handle_emptied(
        vault,
        child_env,
        options,
        styler,
        status,
        &changed_paths,
    )?;
    if !emptied_force_add.is_empty() {
        changed_paths = working_tree_status(vault, child_env)?;
    }
    let clobber_force_add = handle_clobbers(
        vault,
        child_env,
        options,
        styler,
        status,
        &changed_paths,
    )?;
    if !clobber_force_add.is_empty() {
        changed_paths = working_tree_status(vault, child_env)?;
    }
    let task_loss_force_add =
        handle_task_losses(vault, child_env, options, styler, status);
    if !task_loss_force_add.is_empty() {
        changed_paths = working_tree_status(vault, child_env)?;
    }
    let record_force_add =
        handle_open_changes(vault, child_env, options, styler, &changed_paths);
    if !record_force_add.is_empty() {
        changed_paths = working_tree_status(vault, child_env)?;
    }
    let mut force_add = emptied_force_add;
    force_add.extend(clobber_force_add);
    force_add.extend(task_loss_force_add);
    force_add.extend(record_force_add);
    force_add.sort();
    force_add.dedup();
    if changed_paths.is_empty() && force_add.is_empty() {
        print_log(options, "working tree clean; skipping git add -A");
    } else {
        preflight_large_files(vault, &changed_paths, styler)?;
        if !force_add.is_empty() {
            let forced_entries = force_add
                .iter()
                .map(|path| StatusEntry {
                    code: "M ".to_string(),
                    path: path.clone(),
                })
                .collect::<Vec<_>>();
            preflight_large_files(vault, &forced_entries, styler)?;
        }
        if options.dry_run {
            print_log(
                options,
                &format!("would stage {} changed path(s)", changed_paths.len()),
            );
        } else {
            if changed_paths.is_empty() {
                print_log(
                    options,
                    "staging report paths with no other changes",
                );
            } else {
                print_log(
                    options,
                    &format!("staging {} changed path(s)", changed_paths.len()),
                );
                git_success(vault, child_env, ["add", "-A", "."])?;
                for path in &skip_untracked {
                    git_unstage_path(vault, child_env, path)?;
                }
            }
            for path in &force_add {
                git_add_path(vault, child_env, path)?;
            }
        }
    }

    if options.dry_run {
        return Ok(());
    }
    handle_emptied_backstop(vault, child_env, styler, status)?;

    if git_diff_cached(vault, child_env, None)? {
        let paths = cached_diff_paths(vault, child_env)?;
        let name_status = cached_diff_name_status(vault, child_env)?;
        let message = options
            .message
            .clone()
            .unwrap_or_else(|| generated_commit_message(&paths, &name_status));
        print_log(
            options,
            &format!("committing {} staged file(s)", paths.len()),
        );
        git_commit(vault, child_env, &message)?;
        status.files_committed += paths.len();
    } else {
        print_log(options, "no staged changes to commit");
    }
    Ok(())
}

/// Keep the conflict journal up to date with the notes this cycle commits,
/// and return the records Git needs to be told about. Like the loss guard,
/// this never stops a commit.
fn handle_open_changes(
    vault: &Path,
    child_env: &ChildEnv,
    options: &RunOptions,
    styler: &Styler,
    changed_paths: &[StatusEntry],
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    match records::save_fixes(
        vault,
        child_env,
        options.dry_run,
        styler,
        changed_paths,
    ) {
        Ok(journal) => paths.extend(journal),
        Err(error) => warn(
            styler,
            &format!("could not update the conflicts: {}", error.message),
        ),
    }
    if options.dry_run {
        return Vec::new();
    }
    match records::unstaged_records(vault, child_env) {
        Ok(records) => paths.extend(records),
        Err(error) => warn(
            styler,
            &format!("could not stage conflict records: {}", error.message),
        ),
    }
    paths
}

fn handle_clobbers(
    vault: &Path,
    child_env: &ChildEnv,
    options: &RunOptions,
    styler: &Styler,
    status: &mut StatusRecord,
    changed_paths: &[StatusEntry],
) -> Result<Vec<PathBuf>, CycleError> {
    let candidates = changed_paths
        .iter()
        .filter(|entry| {
            vault_clobber::is_clobber_candidate(&entry.code, &entry.path)
        })
        .map(|entry| entry.path.clone())
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }

    let hits = vault_clobber::detect_clobbers(vault, child_env, &candidates)
        .map_err(CycleError::fatal)?;
    if hits.is_empty() {
        return Ok(Vec::new());
    }

    let timestamp = Local::now().format("%Y-%m-%dT%H%M%S%z").to_string();
    let detected_at = now_rfc3339();
    let mut rescue = records::Rescue::new(vault, child_env)?;
    let mut force_add = BTreeSet::new();
    let mut note_lines = Vec::new();
    let mut records = Vec::new();

    for hit in &hits {
        let path_display = display_path(&hit.path);
        let matched = display_path(&hit.matched_note);
        if options.dry_run {
            clobber_warn(
                styler,
                &format!(
                    "would quarantine {path_display} (matches {matched}: {})",
                    hit.evidence
                ),
            );
            continue;
        }

        let Some((conflict_copy, refreshed)) =
            quarantine_clobber_hit(vault, hit, |bytes| {
                rescue.clobber(hit, bytes, &timestamp)
            })?
        else {
            clobber_warn(
                styler,
                &format!(
                    "skipping quarantine of {path_display}: file disappeared before restore"
                ),
            );
            continue;
        };
        let conflict_display = display_path(&conflict_copy);
        if refreshed {
            clobber_warn(
                styler,
                &format!(
                    "quarantined clobber of {path_display} (matches {matched}: {}; file changed after detection; newest bytes quarantined); conflict copy at {conflict_display}",
                    hit.evidence
                ),
            );
        } else {
            clobber_warn(
                styler,
                &format!(
                    "quarantined clobber of {path_display} (matches {matched}: {}); conflict copy at {conflict_display}",
                    hit.evidence
                ),
            );
        }
        note_lines.push(format!(
            "- {timestamp} {path_display} -> {conflict_display} (clobber; matches {matched}: {})",
            hit.evidence
        ));
        force_add.insert(hit.path.clone());
        force_add.insert(conflict_copy.clone());
        force_add.extend(rescue.journal());
        records.push(ClobberRecord {
            path: path_display,
            matched_note: matched,
            evidence: hit.evidence.clone(),
            action: "quarantined".to_string(),
            conflict_copy: Some(conflict_display),
            detected_at: detected_at.clone(),
        });
    }

    if options.dry_run {
        return Ok(Vec::new());
    }

    let conflict_log = PathBuf::from(CONFLICT_LOG);
    append_conflict_log(vault, &conflict_log, &note_lines)?;
    force_add.insert(conflict_log);
    record_clobbers(status, records);
    Ok(force_add.into_iter().collect())
}

/// Quarantine one clobber hit from the freshest on-disk bytes.
///
/// Re-reads the live file: when it differs from `hit.work_bytes` the fresh
/// bytes are what `save` gets. It puts them away and returns their conflict
/// copy; only then is the note restored to `head_bytes`. Returns the conflict
/// copy and whether the bytes were refreshed, or `None` when the file
/// disappeared before the restore (a deletion that gets committed stays
/// recoverable from history).
fn quarantine_clobber_hit(
    vault: &Path,
    hit: &vault_clobber::ClobberHit,
    save: impl FnOnce(&[u8]) -> Result<PathBuf, CycleError>,
) -> Result<Option<(PathBuf, bool)>, CycleError> {
    // The quarantine decision was made from `hit.work_bytes`, but
    // `detect_clobbers` spent time in `git grep` + candidate reads since
    // then. Refresh the conflict copy from the fresh bytes first so the
    // newest edit is preserved instead of being skipped and committed.
    let live = match fs::read(vault.join(&hit.path)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => {
            return Err(CycleError::fatal(format!(
                "failed to re-read {} before quarantine: {error}",
                vault.join(&hit.path).display()
            )));
        }
    };
    let refreshed = live != hit.work_bytes;
    let conflict_copy = save(&live)?;
    restore_head_bytes(vault, &hit.path, &hit.head_bytes)?;
    Ok(Some((conflict_copy, refreshed)))
}

fn handle_emptied(
    vault: &Path,
    child_env: &ChildEnv,
    options: &RunOptions,
    styler: &Styler,
    status: &mut StatusRecord,
    changed_paths: &[StatusEntry],
) -> Result<Vec<PathBuf>, CycleError> {
    let candidates = changed_paths
        .iter()
        .filter(|entry| {
            vault_emptied::is_emptied_candidate(&entry.code, &entry.path)
        })
        .map(|entry| entry.path.clone())
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }

    let hits = vault_emptied::detect_emptied(vault, child_env, &candidates)
        .map_err(CycleError::fatal)?;
    if hits.is_empty() {
        return Ok(Vec::new());
    }

    if options.dry_run {
        for hit in &hits {
            clobber_warn(
                styler,
                &format!("would restore emptied {}", display_path(&hit.path)),
            );
        }
        return Ok(Vec::new());
    }

    let head_sha = rev_parse(vault, child_env, "HEAD")?
        .map(|sha| short_sha(&sha))
        .unwrap_or_else(|| "HEAD".to_string());
    let timestamp = Local::now().format("%Y-%m-%dT%H%M%S%z").to_string();
    let detected_at = now_rfc3339();
    let mut note_lines = Vec::new();
    let mut records = Vec::new();

    for hit in &hits {
        let path_display = display_path(&hit.path);
        // Final size gate immediately before acting.
        match fs::metadata(vault.join(&hit.path)).map(|metadata| metadata.len())
        {
            Ok(0) => {}
            _ => continue,
        }
        restore_head_bytes(vault, &hit.path, &hit.head_bytes)?;
        let line_count =
            String::from_utf8_lossy(&hit.head_bytes).lines().count();
        clobber_warn(
            styler,
            &format!(
                "restored emptied {path_display} from HEAD {head_sha} ({line_count} lines)"
            ),
        );
        note_lines.push(format!(
            "- {timestamp} {path_display} emptied to 0 bytes -> restored from HEAD {head_sha} ({line_count} lines)"
        ));
        records.push(ClobberRecord {
            path: path_display,
            matched_note: String::new(),
            evidence: format!(
                "emptied to 0 bytes; restored from HEAD {head_sha} ({line_count} lines)"
            ),
            action: "restored_emptied".to_string(),
            conflict_copy: None,
            detected_at: detected_at.clone(),
        });
    }

    if records.is_empty() {
        return Ok(Vec::new());
    }

    let conflict_log = PathBuf::from(CONFLICT_LOG);
    append_conflict_log(vault, &conflict_log, &note_lines)?;
    status
        .refilled
        .extend(records.iter().map(|record| record.path.clone()));
    record_clobbers(status, records);
    Ok(vec![conflict_log])
}

fn handle_emptied_backstop(
    vault: &Path,
    child_env: &ChildEnv,
    styler: &Styler,
    status: &mut StatusRecord,
) -> Result<(), CycleError> {
    let staged = cached_staged_paths(vault, child_env)?;
    let mut candidates = Vec::new();
    for path in staged {
        if !vault_emptied::is_emptied_scan_path(&path) {
            continue;
        }
        let staged_id = staged_blob_id(vault, child_env, &path)?;
        let Some(staged_id) = staged_id else {
            continue;
        };
        if staged_id != vault_emptied::EMPTY_BLOB_ID {
            continue;
        }
        let head_bytes =
            match vault_clobber::git_head_blob(vault, child_env, &path) {
                Ok(bytes) => bytes,
                Err(_) => continue,
            };
        if head_bytes.is_empty() {
            continue;
        }
        candidates.push((path, head_bytes));
    }
    if candidates.is_empty() {
        return Ok(());
    }

    let head_sha = rev_parse(vault, child_env, "HEAD")?
        .map(|sha| short_sha(&sha))
        .unwrap_or_else(|| "HEAD".to_string());
    let timestamp = Local::now().format("%Y-%m-%dT%H%M%S%z").to_string();
    let detected_at = now_rfc3339();
    let mut note_lines = Vec::new();
    let mut records = Vec::new();

    for (path, head_bytes) in &candidates {
        let outcome = vault_emptied::settle_backstop_path(vault, path);
        if vault_emptied::is_refilled_outcome(outcome) {
            // The note refilled during the grace: stage the fresh content
            // instead of the torn empty read.
            git_add_path(vault, child_env, path)?;
            continue;
        }
        if !vault_emptied::is_still_empty_outcome(outcome) {
            continue;
        }
        match fs::metadata(vault.join(path)).map(|metadata| metadata.len()) {
            Ok(0) => {}
            _ => {
                let _ = git_add_path(vault, child_env, path);
                continue;
            }
        }
        restore_head_bytes(vault, path, head_bytes)?;
        git_add_path(vault, child_env, path)?;
        let path_display = display_path(path);
        let line_count = String::from_utf8_lossy(head_bytes).lines().count();
        clobber_warn(
            styler,
            &format!(
                "restored emptied {path_display} from HEAD {head_sha} ({line_count} lines)"
            ),
        );
        note_lines.push(format!(
            "- {timestamp} {path_display} emptied to 0 bytes -> restored from HEAD {head_sha} ({line_count} lines)"
        ));
        records.push(ClobberRecord {
            path: path_display,
            matched_note: String::new(),
            evidence: format!(
                "emptied to 0 bytes; restored from HEAD {head_sha} ({line_count} lines)"
            ),
            action: "restored_emptied".to_string(),
            conflict_copy: None,
            detected_at: detected_at.clone(),
        });
    }

    if records.is_empty() {
        return Ok(());
    }
    let conflict_log = PathBuf::from(CONFLICT_LOG);
    append_conflict_log(vault, &conflict_log, &note_lines)?;
    git_add_path(vault, child_env, &conflict_log)?;
    status
        .refilled
        .extend(records.iter().map(|record| record.path.clone()));
    record_clobbers(status, records);
    Ok(())
}

fn cached_staged_paths(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<Vec<PathBuf>, CycleError> {
    let output = git_output(
        vault,
        child_env,
        ["diff", "--cached", "--name-only", "-z"],
    )?;
    if !output.status.success() {
        return Err(CycleError::from_output(
            "git diff --cached --name-only",
            output,
        ));
    }
    Ok(output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
        .map(|record| {
            PathBuf::from(String::from_utf8_lossy(record).into_owned())
        })
        .collect())
}

fn staged_blob_id(
    vault: &Path,
    child_env: &ChildEnv,
    path: &Path,
) -> Result<Option<String>, CycleError> {
    let mut spec = std::ffi::OsString::from(":");
    spec.push(path.as_os_str());
    let output = git_output_os(
        vault,
        child_env,
        &[
            std::ffi::OsStr::new("rev-parse"),
            std::ffi::OsStr::new("--verify"),
            std::ffi::OsStr::new("--quiet"),
        ],
        Path::new(&spec),
    )?;
    match output.status.code() {
        Some(0) => Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
        )),
        Some(1) => Ok(None),
        _ => Err(CycleError::from_output("git rev-parse :path", output)),
    }
}

fn record_clobbers(status: &mut StatusRecord, records: Vec<ClobberRecord>) {
    if records.is_empty() {
        return;
    }
    let mut recent = records.clone();
    recent.append(&mut status.recent_clobbers);
    recent.truncate(RECENT_CLOBBER_CAP);
    status.recent_clobbers = recent;
    status.clobbers.extend(records);
}

/// Record task losses found in this host's diff. Detection and reporting are
/// deliberately best-effort: a broken audit must never stop a vault commit.
fn handle_task_losses(
    vault: &Path,
    child_env: &ChildEnv,
    options: &RunOptions,
    styler: &Styler,
    status: &mut StatusRecord,
) -> Vec<PathBuf> {
    let now = now_rfc3339();
    let mut scan = match vault_task_loss::scan(
        vault,
        child_env,
        &status.pending_task_losses,
        &status.recent_task_losses,
        &now,
    ) {
        Ok(scan) => scan,
        Err(error) => {
            warn(styler, &format!("task-loss scan skipped: {error}"));
            return Vec::new();
        }
    };
    if let Err(error) = records::drop_known_losses(vault, child_env, &mut scan)
    {
        warn(
            styler,
            &format!("could not read the conflict journal: {}", error.message),
        );
    }

    if options.dry_run {
        for loss in &scan.confirmed {
            task_loss_warn(
                styler,
                &format!(
                    "would report {} task loss {} in {} ({} inbound link(s))",
                    loss.kind,
                    loss.id,
                    loss.path,
                    loss.inbound_links.len()
                ),
            );
        }
        for loss in scan.would_report {
            task_loss_warn(
                styler,
                &format!(
                    "would report {} task loss {} in {} ({} inbound link(s))",
                    loss.kind,
                    loss.id,
                    loss.path,
                    loss.inbound_links.len()
                ),
            );
        }
        return Vec::new();
    }

    let pending =
        std::mem::replace(&mut status.pending_task_losses, scan.pending);
    if scan.confirmed.is_empty() {
        return Vec::new();
    }
    let journal =
        match records::record_losses(vault, child_env, &scan.confirmed) {
            Ok(journal) => journal,
            Err(error) => {
                warn(
                    styler,
                    &format!(
                        "could not record lost tasks, will try again: {}",
                        error.message
                    ),
                );
                // A pending loss knows its base commit, so the next cycle can
                // still confirm it after the note is committed.
                status
                    .pending_task_losses
                    .extend(pending.into_iter().filter(|loss| {
                        scan.confirmed.iter().any(|confirmed| {
                            confirmed.id == loss.id
                                && confirmed.path == loss.path
                        })
                    }));
                return Vec::new();
            }
        };

    let timestamp = Local::now().format("%Y-%m-%dT%H%M%S%z").to_string();
    let lines = scan
        .confirmed
        .iter()
        .map(|loss| {
            let links = if loss.inbound_links.is_empty() {
                "no inbound links".to_string()
            } else {
                format!("links: {}", loss.inbound_links.join(", "))
            };
            format!(
                "- {timestamp} task loss ({}) {} in {}: {} ({links}; restore: {})",
                loss.kind, loss.id, loss.path, loss.task, loss.restore_hint
            )
        })
        .collect::<Vec<_>>();
    let conflict_log = PathBuf::from(CONFLICT_LOG);
    let log_written = match append_conflict_log(vault, &conflict_log, &lines) {
        Ok(()) => true,
        Err(error) => {
            warn(
                styler,
                &format!(
                    "could not append task-loss report: {}",
                    error.message
                ),
            );
            false
        }
    };

    for loss in &scan.confirmed {
        task_loss_warn(
            styler,
            &format!(
                "lost {} task {} in {} ({} inbound link(s)); restore with {}",
                loss.kind,
                loss.id,
                loss.path,
                loss.inbound_links.len(),
                loss.restore_hint
            ),
        );
    }
    let mut force_add = journal.into_iter().collect::<Vec<_>>();
    record_task_losses(status, scan.confirmed);
    if log_written {
        force_add.push(conflict_log);
    }
    force_add
}

fn record_task_losses(status: &mut StatusRecord, records: Vec<TaskLossRecord>) {
    let mut recent = records.clone();
    recent.append(&mut status.recent_task_losses);
    recent.truncate(RECENT_TASK_LOSS_CAP);
    status.recent_task_losses = recent;
    status.task_losses = records;
}

fn task_loss_warn(styler: &Styler, message: &str) {
    eprintln!("[{}] {}: {message}", log_timestamp(), styler.red("warning"));
}

fn restore_head_bytes(
    vault: &Path,
    path: &Path,
    bytes: &[u8],
) -> Result<(), CycleError> {
    let dest = vault.join(path);
    let tmp_name = format!(
        ".{}.bob-clobber-restore",
        path.file_name().and_then(OsStr::to_str).unwrap_or("note")
    );
    let tmp = dest.with_file_name(tmp_name);
    fs::write(&tmp, bytes).map_err(|error| {
        CycleError::fatal(format!(
            "failed to write restore temp {}: {error}",
            tmp.display()
        ))
    })?;
    fs::File::open(&tmp)
        .and_then(|file| file.sync_all())
        .map_err(|error| {
            let _ = fs::remove_file(&tmp);
            CycleError::fatal(format!(
                "failed to sync restore temp {}: {error}",
                tmp.display()
            ))
        })?;
    fs::rename(&tmp, &dest).map_err(|error| {
        CycleError::fatal(format!(
            "failed to restore {}: {error}",
            dest.display()
        ))
    })
}

fn clobber_warn(styler: &Styler, message: &str) {
    eprintln!("[{}] {}: {message}", log_timestamp(), styler.red("warning"));
}

fn gate_pending_overwrite_intent(
    vault: &Path,
    child_env: &ChildEnv,
    options: &RunOptions,
    styler: &Styler,
) -> Result<(), CycleError> {
    if options.recover_overwrite_intent {
        match crate::native::highlights_ref::overwrite::recovery::recover_for_standalone_sync(
            vault, child_env, options.dry_run,
        ) {
            Ok(None) => Ok(()),
            Ok(Some(notice)) => {
                print_log(options, &notice);
                Ok(())
            }
            Err(message) => {
                warn(styler, &message);
                Err(CycleError::fatal(message))
            }
        }
    } else {
        crate::native::highlights_ref::overwrite::recovery::refuse_sync_if_overwrite_pending(
            vault,
        )
        .map_err(CycleError::fatal)
    }
}

/// Recover a vault rewrite interrupted before its intent was removed.
/// Runs in the vault-sync pre-cycle next to the overwrite-intent gate, so
/// standalone `bob vault-sync` heals a crashed rewrite, and refuses with
/// `recovery_pending` when the worktree no longer matches either image.
fn recover_pending_vault_rewrite(
    vault: &Path,
    child_env: &ChildEnv,
    options: &RunOptions,
    styler: &Styler,
) -> Result<(), CycleError> {
    match crate::native::vault_rewrite::recover_pending(vault, child_env) {
        Ok(None) => Ok(()),
        Ok(Some(notice)) => {
            print_log(options, &notice);
            Ok(())
        }
        Err(failure) => {
            warn(styler, &failure.message);
            Err(CycleError::fatal(failure.message))
        }
    }
}

/// Take back an unfinished merge, rebase, or cherry-pick. That resets its
/// notes, so text somebody typed into one meanwhile is set aside first. It is
/// committed with the other local changes later in this cycle.
fn abort_operation(
    vault: &Path,
    child_env: &ChildEnv,
    styler: &Styler,
    operation: &str,
) -> Result<(), CycleError> {
    preserve_worktree_before_abort(vault, child_env, styler, operation)?;
    records::abort(vault, child_env, operation)
}

fn preserve_worktree_before_abort(
    vault: &Path,
    child_env: &ChildEnv,
    styler: &Styler,
    operation: &str,
) -> Result<(), CycleError> {
    let entries = git_status_entries(
        vault,
        child_env,
        ["status", "--porcelain=v1", "-z", "--untracked-files=no"],
    )?;
    let timestamp = Local::now().format("%Y-%m-%dT%H%M%S%z").to_string();
    let mut rescue = None;
    for entry in entries {
        let is_unmerged = is_unmerged_code(&entry.code);
        // A note that is as it was staged goes back and is merged again.
        let differs_from_index = entry.code.as_bytes().get(1) != Some(&b' ');
        if entry.path.starts_with(CONFLICTS_DIR)
            || !(is_unmerged || differs_from_index)
        {
            continue;
        }
        let full = vault.join(&entry.path);
        if !full.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
            continue;
        }
        let Ok(bytes) = fs::read(&full) else {
            continue;
        };
        let path = display_path(&entry.path);
        if !records::is_from_git(vault, child_env, &path, &bytes)? {
            let rescue = match &mut rescue {
                Some(rescue) => rescue,
                None => rescue.insert(records::Rescue::new(vault, child_env)?),
            };
            let copy = rescue.interrupted(&entry.path, &bytes, &timestamp)?;
            warn(
                styler,
                &format!(
                    "{path} was edited during an unfinished {operation}; that text is at {}",
                    display_path(&copy)
                ),
            );
        }
        // Git refuses to take back a note it has merged and staged while the
        // text on disk is another one.
        if !is_unmerged && !entry.code.starts_with(' ') {
            git_success_os(
                vault,
                child_env,
                &["checkout", "-q", "--"].map(OsStr::new),
                &entry.path,
            )?;
        }
    }
    Ok(())
}

fn recover_interrupted_operation(
    vault: &Path,
    child_env: &ChildEnv,
    options: &RunOptions,
    styler: &Styler,
    status: &mut StatusRecord,
) -> Result<bool, CycleError> {
    let mut recovered = false;

    if !options.dry_run {
        // A cycle that died while it took a merge back has left journal lines
        // in the Git directory. With them, what is on record is found again.
        records::restore_journal(vault, child_env)?;
    }
    if git_path_exists(vault, child_env, "MERGE_HEAD")? {
        recovered = true;
        let merge_head = rev_parse(vault, child_env, "MERGE_HEAD")?
            .ok_or_else(|| {
                CycleError::fatal(
                    "MERGE_HEAD exists but its SHA could not be read",
                )
            })?;
        if status.aborted_merge_head.as_deref() == Some(merge_head.as_str()) {
            let short_sha = short_sha(&merge_head);
            status.halted_merge_head = Some(merge_head);
            return Err(CycleError::fatal(format!(
                "halted: interrupted merge of origin/master {short_sha} was already aborted and retried once; resolve it by hand (docs/vault-git-sync.md#halted-sync)"
            )));
        }
        if options.dry_run {
            warn(styler, "would abort interrupted merge before reconciling");
        } else {
            warn(styler, "aborting interrupted merge before reconciling");
            preserve_worktree_before_abort(vault, child_env, styler, "merge")?;
            status.aborted_merge_head = Some(merge_head);
            records::abort(vault, child_env, "merge")?;
        }
    }
    if git_path_exists(vault, child_env, "rebase-merge")?
        || git_path_exists(vault, child_env, "rebase-apply")?
    {
        recovered = true;
        if options.dry_run {
            warn(styler, "would abort interrupted rebase before reconciling");
        } else {
            warn(styler, "aborting interrupted rebase before reconciling");
            abort_operation(vault, child_env, styler, "rebase")?;
        }
    }
    if git_path_exists(vault, child_env, "CHERRY_PICK_HEAD")? {
        recovered = true;
        if options.dry_run {
            warn(
                styler,
                "would abort interrupted cherry-pick before reconciling",
            );
        } else {
            warn(
                styler,
                "aborting interrupted cherry-pick before reconciling",
            );
            abort_operation(vault, child_env, styler, "cherry-pick")?;
        }
    }

    Ok(recovered)
}

fn complete_interrupted_fast_forward(
    vault: &Path,
    child_env: &ChildEnv,
    options: &RunOptions,
    styler: &Styler,
) -> Result<bool, CycleError> {
    if !interrupted_fast_forward_pending(vault, child_env)? {
        return Ok(false);
    }

    if options.dry_run {
        warn(
            styler,
            "would complete a fast-forward to origin/master that a git lock interrupted",
        );
    } else {
        warn(
            styler,
            "completing a fast-forward to origin/master that a git lock interrupted",
        );
        fast_forward_to_origin_master(vault, child_env, styler)?;
    }
    Ok(true)
}

fn interrupted_fast_forward_pending(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<bool, CycleError> {
    const ORIGIN_MASTER: &str = "refs/remotes/origin/master";

    let Some(remote_sha) = cached_origin_master(vault, child_env)? else {
        return Ok(false);
    };
    let Some(local_sha) = rev_parse(vault, child_env, "HEAD")? else {
        return Ok(false);
    };
    if local_sha == remote_sha
        || !is_ancestor(vault, child_env, "HEAD", ORIGIN_MASTER)?
        || !git_diff_cached(vault, child_env, None)?
        || git_diff_cached(vault, child_env, Some(ORIGIN_MASTER))?
    {
        return Ok(false);
    }
    Ok(true)
}

fn working_tree_status(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<Vec<StatusEntry>, CycleError> {
    git_status_entries(
        vault,
        child_env,
        ["status", "--porcelain=v1", "-z", "-uall"],
    )
}

fn git_status_entries<const N: usize>(
    vault: &Path,
    child_env: &ChildEnv,
    args: [&str; N],
) -> Result<Vec<StatusEntry>, CycleError> {
    let output = git_output(vault, child_env, args)?;
    if !output.status.success() {
        return Err(CycleError::from_output("git status", output));
    }
    parse_status_entries(&output.stdout)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StatusEntry {
    code: String,
    path: PathBuf,
}

fn parse_status_entries(bytes: &[u8]) -> Result<Vec<StatusEntry>, CycleError> {
    let mut entries = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes.len().saturating_sub(index) < 4 {
            return Err(CycleError::fatal("malformed git status output"));
        }
        let code =
            String::from_utf8_lossy(&bytes[index..index + 2]).into_owned();
        if bytes[index + 2] != b' ' {
            return Err(CycleError::fatal("malformed git status output"));
        }
        index += 3;

        let Some(path_end) = bytes[index..].iter().position(|byte| *byte == 0)
        else {
            return Err(CycleError::fatal("malformed git status output"));
        };
        let path = PathBuf::from(
            String::from_utf8_lossy(&bytes[index..index + path_end])
                .into_owned(),
        );
        index += path_end + 1;

        if code.starts_with('R') || code.starts_with('C') {
            let Some(old_path_end) =
                bytes[index..].iter().position(|byte| *byte == 0)
            else {
                return Err(CycleError::fatal("malformed git status output"));
            };
            index += old_path_end + 1;
        }

        entries.push(StatusEntry { code, path });
    }
    Ok(entries)
}

fn preflight_large_files(
    vault: &Path,
    entries: &[StatusEntry],
    styler: &Styler,
) -> Result<(), CycleError> {
    let mut paths = BTreeSet::new();
    for entry in entries {
        if entry.code == " D" || entry.code == "D " || entry.code == "DD" {
            continue;
        }
        paths.insert(entry.path.clone());
    }

    for path in paths {
        let full_path = vault.join(&path);
        let Ok(metadata) = fs::metadata(&full_path) else {
            continue;
        };
        if metadata.is_dir() {
            preflight_directory(vault, &full_path, styler)?;
        } else if metadata.is_file() {
            preflight_one_file(&path, metadata.len(), styler)?;
        }
    }

    Ok(())
}

fn preflight_directory(
    vault: &Path,
    directory: &Path,
    styler: &Styler,
) -> Result<(), CycleError> {
    for entry in fs::read_dir(directory).map_err(|error| {
        CycleError::fatal(format!(
            "failed to read {} during size preflight: {error}",
            directory.display()
        ))
    })? {
        let entry = entry.map_err(|error| {
            CycleError::fatal(format!(
                "failed to read {} during size preflight: {error}",
                directory.display()
            ))
        })?;
        let path = entry.path();
        let metadata = entry.metadata().map_err(|error| {
            CycleError::fatal(format!(
                "failed to stat {} during size preflight: {error}",
                path.display()
            ))
        })?;
        if metadata.is_dir() {
            preflight_directory(vault, &path, styler)?;
        } else if metadata.is_file() {
            let relative = path.strip_prefix(vault).unwrap_or(&path);
            preflight_one_file(relative, metadata.len(), styler)?;
        }
    }
    Ok(())
}

fn preflight_one_file(
    relative_path: &Path,
    size: u64,
    styler: &Styler,
) -> Result<(), CycleError> {
    if size >= LARGE_FILE_LIMIT_BYTES {
        return Err(CycleError::fatal(format!(
            "refusing to stage {} ({}); GitHub rejects files at 100 MiB",
            display_path(relative_path),
            human_bytes(size)
        )));
    }
    if size >= LARGE_FILE_WARNING_BYTES {
        warn(
            styler,
            &format!(
                "{} is large ({}) and will be staged",
                display_path(relative_path),
                human_bytes(size)
            ),
        );
    }
    Ok(())
}

fn report_dry_run_remote_plan(
    vault: &Path,
    child_env: &ChildEnv,
    options: &RunOptions,
) -> Result<(), CycleError> {
    let remote_sha = ls_remote_master(vault, child_env)?;
    let cached_sha = cached_origin_master(vault, child_env)?;
    match (remote_sha.as_deref(), cached_sha.as_deref()) {
        (Some(remote), Some(cached)) if remote == cached => {
            print_log(options, "remote master matches cached origin/master");
        }
        (Some(_), Some(_)) => {
            print_log(options, "would fetch and reconcile newer remote master");
        }
        (Some(_), None) => {
            print_log(options, "would fetch remote master");
        }
        (None, _) => {
            print_log(
                options,
                "remote master is absent; would push local HEAD",
            );
        }
    }
    print_log(options, "would push after reconcile");
    Ok(())
}

fn fetch_if_needed(
    vault: &Path,
    child_env: &ChildEnv,
    options: &RunOptions,
) -> Result<(), CycleError> {
    let remote_sha = ls_remote_master(vault, child_env)?;
    let Some(remote_sha) = remote_sha else {
        print_log(options, "remote master absent; skipping fetch");
        return Ok(());
    };

    if cached_origin_master(vault, child_env)?.as_deref()
        == Some(remote_sha.as_str())
    {
        print_log(options, "cached origin/master is current; skipping fetch");
        return Ok(());
    }

    print_log(options, "fetching origin/master");
    git_success(vault, child_env, ["fetch", "--no-tags", REMOTE, BRANCH])
}

fn reconcile_origin_master(
    vault: &Path,
    child_env: &ChildEnv,
    options: &RunOptions,
    styler: &Styler,
    status: &mut StatusRecord,
) -> Result<merge::Merged, CycleError> {
    const ORIGIN_MASTER: &str = "refs/remotes/origin/master";
    let done = Ok(merge::Merged::Committed);

    let Some(remote_sha) = cached_origin_master(vault, child_env)? else {
        print_log(options, "no cached origin/master; skipping merge");
        return done;
    };
    let Some(local_sha) = rev_parse(vault, child_env, "HEAD")? else {
        print_log(options, "local HEAD absent; skipping merge");
        return done;
    };

    if local_sha == remote_sha {
        print_log(options, "local HEAD already matches origin/master");
        return done;
    }

    if is_ancestor(vault, child_env, "HEAD", ORIGIN_MASTER)? {
        print_log(options, "fast-forwarding to origin/master");
        fast_forward_to_origin_master(vault, child_env, styler)?;
        return done;
    }
    if is_ancestor(vault, child_env, ORIGIN_MASTER, "HEAD")? {
        print_log(options, "local HEAD is ahead of origin/master");
        return done;
    }

    print_log(options, "merging origin/master");
    merge::merge_origin_master(
        vault,
        child_env,
        options,
        styler,
        status,
        (&local_sha, &remote_sha),
    )
}

fn conflict_entries(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<Vec<StatusEntry>, CycleError> {
    Ok(git_status_entries(
        vault,
        child_env,
        ["status", "--porcelain=v1", "-z", "--untracked-files=no"],
    )?
    .into_iter()
    .filter(|entry| is_unmerged_code(&entry.code))
    .collect())
}

fn is_unmerged_code(code: &str) -> bool {
    matches!(code, "DD" | "AU" | "UD" | "UA" | "DU" | "AA" | "UU")
}

fn fast_forward_to_origin_master(
    vault: &Path,
    child_env: &ChildEnv,
    styler: &Styler,
) -> Result<(), CycleError> {
    const RETRY_DELAYS: [Duration; 5] = [
        Duration::from_millis(250),
        Duration::from_millis(500),
        Duration::from_secs(1),
        Duration::from_secs(2),
        Duration::from_secs(4),
    ];

    let mut retries = 0;
    loop {
        match git_success(
            vault,
            child_env,
            ["merge", "--ff-only", "refs/remotes/origin/master"],
        ) {
            Ok(()) => return Ok(()),
            Err(error)
                if error.is_lock_contention()
                    && retries < RETRY_DELAYS.len() =>
            {
                retries += 1;
                warn(
                    styler,
                    &format!(
                        "fast-forward blocked by a git lock; retrying ({retries}/{})",
                        RETRY_DELAYS.len()
                    ),
                );
                thread::sleep(RETRY_DELAYS[retries - 1]);
            }
            Err(error) => return Err(error),
        }
    }
}

fn conflict_kind(conflict: &StatusEntry) -> &'static str {
    match conflict.code.as_str() {
        "AA" => "both-added",
        "UU" if is_text_conflict_path(&conflict.path) => "both-modified text",
        "UU" => "both-modified binary",
        _ => "conflict",
    }
}

fn is_markdown_path(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

fn write_planned_note(
    vault: &Path,
    relative_path: &Path,
    text: &[u8],
) -> Result<(), CycleError> {
    // Temp-file + fsync + rename (not a truncating `fs::write`) so a power
    // loss cannot leave a half-written merged note in the vault.
    let full_path = vault.join(relative_path);
    let tmp_name = format!(
        ".{}.bob-merge",
        relative_path
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or("note")
    );
    let tmp = full_path.with_file_name(tmp_name);
    fs::write(&tmp, text).map_err(|error| {
        CycleError::fatal(format!(
            "failed to write merge temp {}: {error}",
            tmp.display()
        ))
    })?;
    fs::File::open(&tmp)
        .and_then(|file| file.sync_all())
        .map_err(|error| {
            let _ = fs::remove_file(&tmp);
            CycleError::fatal(format!(
                "failed to sync merge temp {}: {error}",
                tmp.display()
            ))
        })?;
    fs::rename(&tmp, &full_path).map_err(|error| {
        let _ = fs::remove_file(&tmp);
        CycleError::fatal(format!(
            "failed to write merged {}: {error}",
            full_path.display()
        ))
    })
}

fn is_text_conflict_path(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "md" | "canvas" | "base"
            )
        })
}

fn write_conflict_copy_bytes(
    vault: &Path,
    original: &Path,
    host: &str,
    timestamp: &str,
    contents: &[u8],
) -> Result<PathBuf, CycleError> {
    let relative = unique_conflict_path(
        vault,
        conflict_copy_path(original, host, timestamp),
    );
    write_copy_at(vault, &relative, contents)?;
    Ok(relative)
}

fn write_copy_at(
    vault: &Path,
    relative: &Path,
    contents: &[u8],
) -> Result<(), CycleError> {
    let full_path = vault.join(relative);
    if let Some(parent) = full_path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            CycleError::fatal(format!(
                "failed to create conflict directory {}: {error}",
                parent.display()
            ))
        })?;
    }
    fs::write(&full_path, contents).map_err(|error| {
        CycleError::fatal(format!(
            "failed to write conflict copy {}: {error}",
            relative.display()
        ))
    })?;
    // Best-effort durability for the safety copy itself; a sync failure
    // must not block the quarantine, so only warn.
    if let Err(error) =
        fs::File::open(&full_path).and_then(|file| file.sync_all())
    {
        warn(
            &Styler::detect(),
            &format!(
                "could not sync conflict copy {}: {error}",
                relative.display()
            ),
        );
    }
    Ok(())
}

/// A copy with the same content that an earlier try left behind, whatever its
/// time. `wanted` is where a new one would go.
fn same_copy(
    vault: &Path,
    wanted: &Path,
    timestamp: &str,
    bytes: &[u8],
) -> Option<PathBuf> {
    let name = wanted.file_name()?.to_str()?;
    let at = name.find(timestamp)?;
    let (start, end) = (&name[..at], &name[at + timestamp.len()..]);
    let directory = wanted.parent()?;
    fs::read_dir(vault.join(directory))
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| {
            entry.file_name().to_str().is_some_and(|name| {
                name.starts_with(start) && name.ends_with(end)
            })
        })
        .find(|entry| {
            entry
                .metadata()
                .is_ok_and(|meta| meta.len() == bytes.len() as u64)
                && fs::read(entry.path()).is_ok_and(|kept| kept == bytes)
        })
        .map(|entry| directory.join(entry.file_name()))
}

fn conflict_copy_path(original: &Path, host: &str, timestamp: &str) -> PathBuf {
    let mut relative = PathBuf::from("_conflicts");
    if let Some(parent) = original.parent() {
        relative.push(parent);
    }

    let file_name = original
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("conflict");
    let extension = original.extension().and_then(OsStr::to_str);
    let stem = original
        .file_stem()
        .and_then(OsStr::to_str)
        .unwrap_or(file_name);
    let conflict_name = match extension {
        Some(extension) if !extension.is_empty() => {
            format!("{stem}.{host}-{timestamp}.{extension}")
        }
        _ => format!("{file_name}.{host}-{timestamp}"),
    };
    relative.push(conflict_name);
    relative
}

fn unique_conflict_path(vault: &Path, relative: PathBuf) -> PathBuf {
    if !vault.join(&relative).exists() {
        return relative;
    }

    let parent = relative.parent().map(Path::to_path_buf).unwrap_or_default();
    let file_name = relative
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("conflict");
    let extension = Path::new(file_name).extension().and_then(OsStr::to_str);
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(OsStr::to_str)
        .unwrap_or(file_name);
    for index in 2.. {
        let mut candidate = parent.clone();
        let name = match extension {
            Some(extension) if !extension.is_empty() => {
                format!("{stem}.{index}.{extension}")
            }
            _ => format!("{stem}.{index}"),
        };
        candidate.push(name);
        if !vault.join(&candidate).exists() {
            return candidate;
        }
    }
    unreachable!("unbounded conflict-copy suffix search must return")
}

fn append_conflict_log(
    vault: &Path,
    relative_path: &Path,
    lines: &[String],
) -> Result<(), CycleError> {
    if lines.is_empty() {
        return Ok(());
    }
    let full_path = vault.join(relative_path);
    if let Some(parent) = full_path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            CycleError::fatal(format!(
                "failed to create conflict log directory {}: {error}",
                parent.display()
            ))
        })?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&full_path)
        .map_err(|error| {
            CycleError::fatal(format!(
                "failed to open conflict log {}: {error}",
                full_path.display()
            ))
        })?;
    for line in lines {
        writeln!(file, "{line}").map_err(|error| {
            CycleError::fatal(format!(
                "failed to write conflict log {}: {error}",
                full_path.display()
            ))
        })?;
    }
    Ok(())
}

fn git_add_path(
    vault: &Path,
    child_env: &ChildEnv,
    relative_path: &Path,
) -> Result<(), CycleError> {
    git_success_os(
        vault,
        child_env,
        &[OsStr::new("add"), OsStr::new("-f"), OsStr::new("--")],
        relative_path,
    )
}

fn git_unstage_path(
    vault: &Path,
    child_env: &ChildEnv,
    relative_path: &Path,
) -> Result<(), CycleError> {
    git_success_os(
        vault,
        child_env,
        &[
            OsStr::new("reset"),
            OsStr::new("-q"),
            OsStr::new("HEAD"),
            OsStr::new("--"),
        ],
        relative_path,
    )
}

fn path_is_tracked(
    vault: &Path,
    child_env: &ChildEnv,
    relative_path: &Path,
) -> Result<bool, CycleError> {
    let output = git_output_os(
        vault,
        child_env,
        &[
            OsStr::new("ls-files"),
            OsStr::new("--error-unmatch"),
            OsStr::new("--"),
        ],
        relative_path,
    )?;
    Ok(output.status.success())
}

fn untracked_skip_paths(
    vault: &Path,
    child_env: &ChildEnv,
    requested: &[PathBuf],
    changed_paths: &[StatusEntry],
) -> Result<BTreeSet<PathBuf>, CycleError> {
    let changed: BTreeSet<&Path> = changed_paths
        .iter()
        .map(|entry| entry.path.as_path())
        .collect();
    let mut skip = BTreeSet::new();
    for path in requested {
        if path.as_os_str().is_empty() || path.is_absolute() {
            continue;
        }
        if !changed.contains(path.as_path()) && !vault.join(path).is_file() {
            continue;
        }
        if !path_is_tracked(vault, child_env, path)? {
            skip.insert(path.clone());
        }
    }
    Ok(skip)
}

fn push_origin_master(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<(), CycleError> {
    git_success(vault, child_env, ["push", REMOTE, "HEAD:master"])
}

fn git_diff_cached(
    vault: &Path,
    child_env: &ChildEnv,
    treeish: Option<&str>,
) -> Result<bool, CycleError> {
    let mut command = ob::git_command(vault, child_env);
    command.args(["diff", "--cached", "--quiet", "--exit-code"]);
    if let Some(treeish) = treeish {
        command.arg(treeish);
    }
    let output = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| {
            CycleError::fatal(format!("failed to run git: {error}"))
        })?;
    match output.status.code() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(CycleError::from_output("git diff --cached", output)),
    }
}

fn cached_diff_paths(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<Vec<String>, CycleError> {
    let output =
        git_output(vault, child_env, ["diff", "--cached", "--name-only"])?;
    if !output.status.success() {
        return Err(CycleError::from_output(
            "git diff --cached --name-only",
            output,
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect())
}

fn cached_diff_name_status(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<Vec<String>, CycleError> {
    let output =
        git_output(vault, child_env, ["diff", "--cached", "--name-status"])?;
    if !output.status.success() {
        return Err(CycleError::from_output(
            "git diff --cached --name-status",
            output,
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect())
}

fn generated_commit_message(
    paths: &[String],
    name_status: &[String],
) -> String {
    let host = hostname_slug();
    let count = paths.len();
    let mut subject_paths = paths.iter().take(3).cloned().collect::<Vec<_>>();
    subject_paths.sort();
    let tail = count.saturating_sub(subject_paths.len());
    let plural = if count == 1 { "file" } else { "files" };
    let tail_text = if tail > 0 {
        format!(" (+{tail})")
    } else {
        String::new()
    };
    let subject = format!(
        "vault({host}): {count} {plural} - {}{tail_text}",
        subject_paths.join(", ")
    );

    let mut body = name_status.iter().take(30).cloned().collect::<Vec<_>>();
    let extra = name_status.len().saturating_sub(body.len());
    if extra > 0 {
        body.push(format!("... and {extra} more"));
    }

    if body.is_empty() {
        subject
    } else {
        format!("{subject}\n\n{}", body.join("\n"))
    }
}

fn git_commit(
    vault: &Path,
    child_env: &ChildEnv,
    message: &str,
) -> Result<(), CycleError> {
    let mut child = ob::git_command(vault, child_env)
        .arg("commit")
        .arg("-F")
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            CycleError::fatal(format!("failed to run git commit: {error}"))
        })?;
    child
        .stdin
        .as_mut()
        .ok_or_else(|| CycleError::fatal("failed to open git commit stdin"))?
        .write_all(message.as_bytes())
        .map_err(|error| {
            CycleError::fatal(format!(
                "failed to write git commit message: {error}"
            ))
        })?;
    let output = child.wait_with_output().map_err(|error| {
        CycleError::fatal(format!("failed to wait for git commit: {error}"))
    })?;
    if output.status.success() {
        Ok(())
    } else {
        Err(CycleError::from_output("git commit", output))
    }
}

fn ls_remote_master(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<Option<String>, CycleError> {
    let output = git_output(vault, child_env, ["ls-remote", REMOTE, BRANCH])?;
    if !output.status.success() {
        return Err(CycleError::from_output("git ls-remote", output));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(stdout
        .lines()
        .find_map(|line| line.split_whitespace().next())
        .filter(|sha| !sha.is_empty())
        .map(str::to_string))
}

fn cached_origin_master(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<Option<String>, CycleError> {
    rev_parse(vault, child_env, "refs/remotes/origin/master")
}

fn rev_parse(
    vault: &Path,
    child_env: &ChildEnv,
    revision: &str,
) -> Result<Option<String>, CycleError> {
    let output = git_output(
        vault,
        child_env,
        ["rev-parse", "--verify", "--quiet", revision],
    )?;
    match output.status.code() {
        Some(0) => Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
        )),
        Some(1) => Ok(None),
        _ => Err(CycleError::from_output("git rev-parse", output)),
    }
}

fn is_ancestor(
    vault: &Path,
    child_env: &ChildEnv,
    ancestor: &str,
    descendant: &str,
) -> Result<bool, CycleError> {
    let output = git_output(
        vault,
        child_env,
        ["merge-base", "--is-ancestor", ancestor, descendant],
    )?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(CycleError::from_output(
            "git merge-base --is-ancestor",
            output,
        )),
    }
}

/// Where Git keeps this file of its own, in a linked worktree too.
fn git_path(
    vault: &Path,
    child_env: &ChildEnv,
    path: &str,
) -> Result<PathBuf, CycleError> {
    let output =
        git_output(vault, child_env, ["rev-parse", "--git-path", path])?;
    let git_path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !output.status.success() || git_path.is_empty() {
        return Err(CycleError::from_output(
            "git rev-parse --git-path",
            output,
        ));
    }
    Ok(vault.join(git_path))
}

fn git_path_exists(
    vault: &Path,
    child_env: &ChildEnv,
    path: &str,
) -> Result<bool, CycleError> {
    Ok(git_path(vault, child_env, path)?.exists())
}

/// The blob of these bytes. `args` can store it, or name the path whose
/// filters `git add` would apply.
fn hash_object(
    vault: &Path,
    child_env: &ChildEnv,
    args: &[&str],
    bytes: &[u8],
) -> Result<String, CycleError> {
    let failed = |error: io::Error| {
        CycleError::fatal(format!("failed to run git hash-object: {error}"))
    };
    let mut child = ob::git_command(vault, child_env)
        .args(["hash-object", "--stdin"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    child
        .stdin
        .take()
        .expect("stdin is piped")
        .write_all(bytes)
        .map_err(failed)?;
    let output = child.wait_with_output().map_err(failed)?;
    if !output.status.success() {
        return Err(CycleError::from_output("git hash-object", output));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[derive(Debug, Default)]
struct PathStages {
    stages: BTreeMap<u8, String>,
}

impl PathStages {
    fn stage(&self, stage: u8) -> Option<&str> {
        self.stages.get(&stage).map(String::as_str)
    }
}

fn unmerged_stages(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<BTreeMap<PathBuf, PathStages>, CycleError> {
    let output = git_output(vault, child_env, ["ls-files", "-u", "-z"])?;
    if !output.status.success() {
        return Err(CycleError::from_output("git ls-files -u", output));
    }

    let mut result = BTreeMap::<PathBuf, PathStages>::new();
    for record in output.stdout.split(|byte| *byte == 0) {
        if record.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(record);
        let Some((metadata, path)) = text.split_once('\t') else {
            return Err(CycleError::fatal("malformed git ls-files -u output"));
        };
        let mut parts = metadata.split_whitespace();
        let _mode = parts.next();
        let Some(object_id) = parts.next() else {
            return Err(CycleError::fatal("malformed git ls-files -u output"));
        };
        let Some(stage) =
            parts.next().and_then(|value| value.parse::<u8>().ok())
        else {
            return Err(CycleError::fatal("malformed git ls-files -u output"));
        };
        result
            .entry(PathBuf::from(path))
            .or_default()
            .stages
            .insert(stage, object_id.to_string());
    }
    Ok(result)
}

fn git_cat_file(
    vault: &Path,
    child_env: &ChildEnv,
    object_id: &str,
) -> Result<Vec<u8>, CycleError> {
    let output = git_output(vault, child_env, ["cat-file", "-p", object_id])?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(CycleError::from_output("git cat-file", output))
    }
}

fn git_success<const N: usize>(
    vault: &Path,
    child_env: &ChildEnv,
    args: [&str; N],
) -> Result<(), CycleError> {
    let command = format!("git {}", args.join(" "));
    let output = git_output(vault, child_env, args)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(CycleError::from_output(&command, output))
    }
}

fn git_success_os(
    vault: &Path,
    child_env: &ChildEnv,
    prefix: &[&OsStr],
    path: &Path,
) -> Result<(), CycleError> {
    let output = git_output_os(vault, child_env, prefix, path)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(CycleError::from_output("git", output))
    }
}

fn git_output_os(
    vault: &Path,
    child_env: &ChildEnv,
    prefix: &[&OsStr],
    path: &Path,
) -> Result<Output, CycleError> {
    let mut command = ob::git_command_literal(vault, child_env);
    command.args(prefix).arg(path);
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| {
            CycleError::fatal(format!("failed to run git: {error}"))
        })
}

fn git_output<const N: usize>(
    vault: &Path,
    child_env: &ChildEnv,
    args: [&str; N],
) -> Result<Output, CycleError> {
    ob::git_command(vault, child_env)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| {
            CycleError::fatal(format!("failed to run git: {error}"))
        })
}

fn run_status(matches: &ArgMatches) -> i32 {
    let state_file = state_file_path();
    let status = match read_status_record(&state_file) {
        Ok(Some(status)) => status,
        Ok(None) => {
            eprintln!(
                "{COMMAND_NAME}: no status record found at {}",
                state_file.display()
            );
            return 1;
        }
        Err(error) => {
            eprintln!(
                "{COMMAND_NAME}: failed to read status file {}: {error}",
                state_file.display()
            );
            return 1;
        }
    };

    let vault = bob_env::bob_dir();
    let child_env = ob::child_env();
    let standing = conflicts::standing(&vault, &child_env)
        .map(|standing| standing.items)
        .map_err(|error| error.to_string());
    let note_queue = queue::overview(&vault, &child_env, &status);
    let marker = marker::read();
    if matches.get_flag("json") {
        let open = standing.as_ref().map(|items| {
            items
                .iter()
                .map(|item| {
                    serde_json::json!({
                        "id": item.id,
                        "kind": item.kind,
                        "path": item.path,
                        "title": item.title,
                    })
                })
                .collect::<Vec<_>>()
        });
        let json = serde_json::to_value(&status).map(|mut value| {
            // Null when the journal cannot be read: not known to be none.
            value["open_conflicts"] = serde_json::json!(open.ok());
            if let Some(value) = value.as_object_mut() {
                value.remove("note_queue_error");
            }
            // Null when the queue cannot be read, for the same reason.
            value["note_queue"] = serde_json::json!(note_queue.ok());
            value["agent_task_marker"] = serde_json::json!(marker);
            value
        });
        match json.and_then(|value| serde_json::to_string_pretty(&value)) {
            Ok(json) => println!("{json}"),
            Err(error) => {
                eprintln!(
                    "{COMMAND_NAME}: failed to encode status JSON: {error}"
                );
                return 1;
            }
        }
        return 0;
    }

    print_status_panel(&state_file, &status, &standing, &note_queue, &marker);
    0
}

fn print_open_conflicts(styler: Styler, open: &Result<Vec<Item>, String>) {
    match open {
        Ok(items) if items.is_empty() => println!("open_conflicts: none"),
        Ok(items) => {
            println!("open_conflicts: {} (see bob conflicts)", items.len());
            for item in items {
                println!(
                    "{}",
                    styler.red(&format!(
                        "  - {} \"{}\" in {} [{}]",
                        item.label,
                        item.title,
                        note_name(&item.path),
                        item.id
                    ))
                );
            }
        }
        Err(error) => println!(
            "open_conflicts: {}",
            styler.red(&format!("unknown; {error}"))
        ),
    }
}

fn print_status_panel(
    state_file: &Path,
    status: &StatusRecord,
    open: &Result<Vec<Item>, String>,
    note_queue: &Result<Overview, String>,
    marker: &marker::Marker,
) {
    let styler = Styler::detect();
    println!("{}", styler.cyan("bob vault-sync status"));
    println!("state_file: {}", state_file.display());
    print_open_conflicts(styler, open);
    marker::print(styler, marker);
    queue::print(styler, note_queue);
    println!(
        "last_attempt_at: {}",
        status.last_attempt_at.as_deref().unwrap_or("-")
    );
    println!(
        "last_success_at: {}",
        status.last_success_at.as_deref().unwrap_or("-")
    );
    println!(
        "local_sha: {}",
        status
            .local_sha
            .as_deref()
            .map(short_sha)
            .unwrap_or_else(|| "-".to_string())
    );
    println!(
        "remote_sha: {}",
        status
            .remote_sha
            .as_deref()
            .map(short_sha)
            .unwrap_or_else(|| "-".to_string())
    );
    println!("files_committed: {}", status.files_committed);
    println!("push_retries: {}", status.push_retries);
    println!("duration_ms: {}", status.duration_ms);
    println!(
        "interrupted_merge_recovered: {}",
        status.interrupted_merge_recovered
    );
    println!(
        "aborted_merge_head: {}",
        status
            .aborted_merge_head
            .as_deref()
            .map(short_sha)
            .unwrap_or_else(|| "-".to_string())
    );
    match status.halted_merge_head.as_deref() {
        Some(sha) => {
            println!("halted_merge_head: {}", styler.red(&short_sha(sha)))
        }
        None => println!("halted_merge_head: -"),
    }
    println!(
        "interrupted_fast_forward_recovered: {}",
        status.interrupted_fast_forward_recovered
    );
    if status.conflicts.is_empty() {
        println!("conflicts: none");
    } else {
        println!("conflicts:");
        for conflict in &status.conflicts {
            println!("  - {conflict}");
        }
    }
    if status.auto_merged.is_empty() {
        println!("auto_merged: none");
    } else {
        println!("auto_merged:");
        for path in &status.auto_merged {
            println!("  - {}", styler.green(path));
        }
    }
    print_clobber_status_lines(styler, "clobbers", &status.clobbers);
    print_clobber_status_lines(
        styler,
        "recent_clobbers",
        &status.recent_clobbers,
    );
    print_task_loss_status_lines(styler, "task_losses", &status.task_losses);
    print_task_loss_status_lines(
        styler,
        "recent_task_losses",
        &status.recent_task_losses,
    );
    match &status.last_error {
        Some(error) => println!("last_error: {}", styler.red(error)),
        None => println!("last_error: {}", styler.green("none")),
    }
}

fn print_clobber_status_lines(
    styler: Styler,
    label: &str,
    records: &[ClobberRecord],
) {
    if records.is_empty() {
        println!("{label}: none");
        return;
    }
    println!("{label}:");
    for record in records {
        let copy = record
            .conflict_copy
            .as_deref()
            .map(|path| format!("; copy {path}"))
            .unwrap_or_default();
        if record.matched_note.is_empty() {
            println!(
                "{}",
                styler.red(&format!(
                    "  - {} ({}): {}{copy}",
                    record.path, record.action, record.evidence
                ))
            );
        } else {
            println!(
                "{}",
                styler.red(&format!(
                    "  - {} (matches {}; {}): {}{copy}",
                    record.path,
                    record.matched_note,
                    record.action,
                    record.evidence
                ))
            );
        }
    }
}

fn print_task_loss_status_lines(
    styler: Styler,
    label: &str,
    records: &[TaskLossRecord],
) {
    if records.is_empty() {
        println!("{label}: none");
        return;
    }
    println!("{label}:");
    for record in records {
        println!(
            "{}",
            styler.red(&format!(
                "  - {} task ^{} in {} ({} inbound link(s)); restore: {}",
                record.kind,
                record.id,
                record.path,
                record.inbound_links.len(),
                record.restore_hint
            ))
        );
    }
}

fn state_file_path() -> PathBuf {
    bob_env::var_os("BOB_VAULT_SYNC_STATE_FILE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(|| bob_env::bob_cli_state_dir().join("vault-sync.json"))
}

fn read_status_record(path: &Path) -> Result<Option<StatusRecord>, String> {
    match fs::read_to_string(path) {
        Ok(contents) => serde_json::from_str(&contents)
            .map(Some)
            .map_err(|error| error.to_string()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn read_status_bytes(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn read_status_snapshot(
    path: &Path,
) -> Result<(Option<Vec<u8>>, StatusRecord), String> {
    let snapshot =
        read_status_bytes(path).map_err(|error| error.to_string())?;
    let record = match &snapshot {
        Some(bytes) => {
            serde_json::from_slice(bytes).map_err(|error| error.to_string())?
        }
        None => StatusRecord::default(),
    };
    Ok((snapshot, record))
}

fn write_status_record(path: &Path, status: &StatusRecord) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json =
        serde_json::to_string_pretty(status).map_err(io::Error::other)?;
    let file_name = path
        .file_name()
        .unwrap_or_else(|| OsStr::new("vault-sync-status"))
        .to_string_lossy();
    let (temp_path, mut temp_file) = loop {
        let sequence = STATUS_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = path.with_file_name(format!(
            ".{file_name}.{}.{}.tmp",
            std::process::id(),
            sequence
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => break (candidate, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                continue;
            }
            Err(error) => return Err(error),
        }
    };
    let result = (|| {
        temp_file.write_all(json.as_bytes())?;
        temp_file.sync_all()?;
        drop(temp_file);
        fs::rename(&temp_path, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp_path);
    }
    result
}

fn refresh_status_shas(
    vault: &Path,
    child_env: &ChildEnv,
    status: &mut StatusRecord,
) {
    status.local_sha = rev_parse(vault, child_env, "HEAD").ok().flatten();
    status.remote_sha = ls_remote_master(vault, child_env).ok().flatten();
}

/// Transport signatures that prove a remote git command failed because
/// the network or the remote host was unreachable. Checked
/// case-insensitively against the combined stdout/stderr of a failed
/// `git ls-remote`, `git fetch`, or `git push`. Wording follows
/// `google/gog.rs` and `gkeep/adapter.rs` where it overlaps.
const NETWORK_ERROR_SIGNATURES: &[&str] = &[
    "could not resolve host",
    "could not resolve hostname",
    "temporary failure in name resolution",
    "network is unreachable",
    "no route to host",
    "connection timed out",
    "operation timed out",
    "connection refused",
    "connection reset",
    "connection closed by remote host",
    "ssh: connect to host",
    "kex_exchange_identification",
    "failed to connect to",
    "early eof",
    "no such host",
    "i/o timeout",
    "tls handshake",
    "dial tcp",
];

#[derive(Debug, Clone)]
struct CycleError {
    code: i32,
    message: String,
    is_network: bool,
}

impl CycleError {
    fn fatal(message: impl Into<String>) -> Self {
        Self {
            code: 1,
            message: message.into(),
            is_network: false,
        }
    }

    fn network(code: i32, message: String) -> Self {
        Self {
            code,
            message,
            is_network: true,
        }
    }

    fn from_output(command: &str, output: Output) -> Self {
        let details = command_output_details(&output);
        let code = bob_env::exit_code(output.status);
        let message = format!("{command} failed{details}");
        if is_remote_transport_command(command)
            && is_network_transport_failure(&message)
        {
            return Self::network(code, message);
        }
        Self {
            code,
            message,
            is_network: false,
        }
    }

    /// Machine-readable kind for programmatic callers.
    fn error_kind(&self) -> Option<&'static str> {
        self.is_network.then_some("network")
    }

    /// True when the remote was unreachable (transport failure).
    fn is_network(&self) -> bool {
        self.is_network
    }

    fn is_non_fast_forward(&self) -> bool {
        is_rejected_push(&self.message)
    }

    fn is_lock_contention(&self) -> bool {
        let lower = self.message.to_ascii_lowercase();
        lower.contains("cannot lock ref")
            || lower.contains(".lock': file exists")
    }
}

/// True when the output of a failed `git push` says that the remote refused
/// it, so a fetch and a merge may let the next push through. Network and
/// authentication failures are not rejections.
pub(crate) fn is_rejected_push(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("non-fast-forward")
        || lower.contains("fetch first")
        || lower.contains("rejected")
}

/// True for the remote transport commands whose stderr proves an offline
/// remote: `git ls-remote`, `git fetch`, and `git push`.
fn is_remote_transport_command(command: &str) -> bool {
    let command = command.strip_prefix("git ").unwrap_or(command);
    command.starts_with("ls-remote")
        || command.starts_with("fetch")
        || command.starts_with("push")
}

/// True when `message` proves a transport failure. Local git failures,
/// auth failures, and bare remote-repository errors never count.
fn is_network_transport_failure(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    // Never network: conflicts, lock contention, auth/setup, local git.
    if lower.contains("non-fast-forward")
        || lower.contains("fetch first")
        || lower.contains("cannot lock ref")
        || lower.contains(".lock': file exists")
        || lower.contains("permission denied (publickey)")
        || lower.contains("permission denied (public key)")
        || lower.contains("authentication failed")
        || lower.contains("repository not found")
        || lower.contains("could not read username")
    {
        return false;
    }
    // `unable to access` and `the remote end hung up unexpectedly` only
    // count combined with another transport signature: SSH auth failures
    // print the bare `Could not read from remote repository` too.
    let mut matched_plain = false;
    for signature in NETWORK_ERROR_SIGNATURES {
        if lower.contains(signature) {
            matched_plain = true;
            break;
        }
    }
    if matched_plain {
        return true;
    }
    // HTTP 5xx over Smart HTTP: `http` plus a 5xx status token.
    if lower.contains("http") && contains_http_5xx(&lower) {
        return true;
    }
    // Combined forms: `unable to access ...` plus a transport line, or
    // `the remote end hung up unexpectedly` plus a transport line.
    let combined_anchor = lower.contains("unable to access")
        || lower.contains("the remote end hung up unexpectedly");
    if combined_anchor {
        // Re-check with the anchor stripped: any other signature still
        // present means the anchor rides a real transport failure.
        // (The plain loop above already failed, so look for the looser
        // `could not read from remote repository` + transport pairing
        // via the 5xx check, which the plain loop missed.)
        return contains_http_5xx(&lower);
    }
    false
}

/// True when `lower` holds an HTTP `5xx` status token that is not part of
/// an identifier.
fn contains_http_5xx(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    let mut index = 0;
    while index + 3 <= lower.len() {
        if bytes[index] == b'5'
            && bytes[index + 1].is_ascii_digit()
            && bytes[index + 2].is_ascii_digit()
        {
            let prev = index.checked_sub(1).map(|i| bytes[i]).unwrap_or(b' ');
            let next = bytes.get(index + 3).copied().unwrap_or(b' ');
            let prev_ok = !(prev.is_ascii_alphanumeric()
                || matches!(prev, b'-' | b'_' | b'.' | b'@'));
            let next_ok = !(next.is_ascii_alphanumeric()
                || matches!(next, b'-' | b'_' | b'.' | b'@'));
            if prev_ok && next_ok {
                return true;
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    false
}

impl From<String> for CycleError {
    fn from(message: String) -> Self {
        Self::fatal(message)
    }
}

fn command_output_details(output: &Output) -> String {
    let mut details = String::new();
    if !output.stdout.is_empty() {
        details.push_str(": ");
        details.push_str(String::from_utf8_lossy(&output.stdout).trim());
    }
    if !output.stderr.is_empty() {
        if details.is_empty() {
            details.push_str(": ");
        } else {
            details.push('\n');
        }
        details.push_str(String::from_utf8_lossy(&output.stderr).trim());
    }
    details
}

fn print_log(options: &RunOptions, message: &str) {
    if !options.quiet {
        println!("[{}] {message}", log_timestamp());
    }
}

fn warn(styler: &Styler, message: &str) {
    eprintln!(
        "[{}] {}: {message}",
        log_timestamp(),
        styler.warning_prefix()
    );
}

fn now_rfc3339() -> String {
    Local::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn log_timestamp() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S%z").to_string()
}

fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis().try_into().unwrap_or(u64::MAX)
}

/// Store these bytes in the vault's Git and return the blob.
pub(crate) fn store_blob(
    vault: &Path,
    child_env: &ChildEnv,
    bytes: &[u8],
) -> Result<String, String> {
    records::store_blob(vault, child_env, bytes).map_err(|error| error.message)
}

pub(crate) fn hostname_slug() -> String {
    bob_env::var("HOSTNAME")
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| {
            Command::new("hostname")
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .output()
                .ok()
                .filter(|output| output.status.success())
                .map(|output| {
                    String::from_utf8_lossy(&output.stdout).trim().to_string()
                })
        })
        .filter(|value| !value.is_empty())
        .map(|value| super::writer_pin::host_slug(&value))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

fn short_sha(sha: &str) -> String {
    sha.chars().take(12).collect()
}

fn display_path(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_identity_checks_default_fallback_and_missing_paths() {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("bob");
        let other = temp.path().join("other");
        fs::create_dir(&vault).unwrap();
        fs::create_dir(&other).unwrap();
        let _guard = bob_env::TestEnvGuard::set(&[
            ("BOB_DIR", None),
            ("HOME", Some(temp.path().as_os_str())),
        ]);
        assert_eq!(vault_identity_problem(&vault), None);
        assert_eq!(vault_identity_problem(&vault.join(".")), None);
        assert!(vault_identity_problem(&other)
            .unwrap()
            .contains("differs from BOB_DIR"));
        assert!(vault_identity_problem(&temp.path().join("missing"))
            .unwrap()
            .starts_with("resolve vault"));
        fs::remove_dir(&vault).unwrap();
        assert!(vault_identity_problem(&other)
            .unwrap()
            .starts_with("resolve BOB_DIR"));
    }

    #[cfg(unix)]
    #[test]
    fn vault_identity_accepts_symlink_aliases() {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let alias = temp.path().join("alias");
        fs::create_dir(&vault).unwrap();
        std::os::unix::fs::symlink(&vault, &alias).unwrap();
        let _guard =
            bob_env::TestEnvGuard::set(&[("BOB_DIR", Some(alias.as_os_str()))]);
        assert_eq!(vault_identity_problem(&vault), None);
        assert_eq!(vault_identity_problem(&alias), None);
    }

    fn fatal(message: &str) -> CycleError {
        CycleError::fatal(message)
    }

    #[test]
    fn lock_contention_detection_matches_ref_and_index_locks() {
        assert!(fatal(
            "git merge --ff-only failed: fatal: cannot lock ref 'HEAD': Unable to create '/home/bryan/bob/.git/HEAD.lock': File exists."
        )
        .is_lock_contention());
        assert!(fatal(
            "git add failed: fatal: Unable to create '/vault/.git/index.lock': File exists."
        )
        .is_lock_contention());
        assert!(!fatal("git push failed: rejected non-fast-forward update")
            .is_lock_contention());
    }

    #[test]
    fn network_classifier_marks_remote_transport_failures() {
        for command in [
            "git ls-remote",
            "git fetch --no-tags origin master",
            "git push origin HEAD:master",
        ] {
            assert!(
                is_remote_transport_command(command),
                "{command} is remote"
            );
        }
        for command in [
            "git status",
            "git diff --cached",
            "git rev-parse --verify --quiet HEAD",
            "git commit",
            "git add -A .",
        ] {
            assert!(
                !is_remote_transport_command(command),
                "{command} is local"
            );
        }
        for message in [
            "git ls-remote failed: Could not resolve host github.com",
            "git fetch failed: Could not resolve hostname github.com",
            "git push failed: temporary failure in name resolution",
            "git ls-remote failed: Network is unreachable",
            "git fetch failed: No route to host",
            "git push failed: Connection timed out",
            "git ls-remote failed: Operation timed out",
            "git fetch failed: Connection refused",
            "git ls-remote failed: Connection reset by peer",
            "git fetch failed: ssh: connect to host github.com port 22: Connection timed out",
            "git push failed: kex_exchange_identification: Connection closed by remote host",
            "git ls-remote failed: failed to connect to github.com",
            "git fetch failed: early EOF",
            "git push failed: the remote end hung up unexpectedly: early EOF",
        ] {
            assert!(
                is_network_transport_failure(message),
                "network: {message}"
            );
        }
        for message in [
            "git push failed: rejected non-fast-forward update",
            "git push failed: Permission denied (publickey)",
            "git fetch failed: Authentication failed",
            "git ls-remote failed: Repository not found",
            "git ls-remote failed: could not read Username",
            "git status failed: fatal: cannot lock ref",
            "git ls-remote failed: Could not read from remote repository",
        ] {
            assert!(
                !is_network_transport_failure(message),
                "not network: {message}"
            );
        }
    }

    #[test]
    fn network_from_output_needs_remote_command_and_signature() {
        use std::process::Command as ProcCommand;
        let status = ProcCommand::new("sh")
            .arg("-c")
            .arg("exit 128")
            .status()
            .expect("sh runs");
        let output = std::process::Output {
            status,
            stdout: Vec::new(),
            stderr:
                b"ssh: connect to host github.com port 22: Connection timed out"
                    .to_vec(),
        };
        let error = CycleError::from_output("git ls-remote", output);
        assert!(error.is_network());
        assert_eq!(error.error_kind(), Some("network"));

        let status = ProcCommand::new("sh")
            .arg("-c")
            .arg("exit 128")
            .status()
            .expect("sh runs");
        let output = std::process::Output {
            status,
            stdout: Vec::new(),
            stderr: b"Repository not found.".to_vec(),
        };
        let error = CycleError::from_output("git ls-remote", output);
        assert!(!error.is_network());

        let status = ProcCommand::new("sh")
            .arg("-c")
            .arg("exit 1")
            .status()
            .expect("sh runs");
        let output = std::process::Output {
            status,
            stdout: Vec::new(),
            stderr: b"Could not resolve host github.com".to_vec(),
        };
        let error = CycleError::from_output("git status", output);
        assert!(!error.is_network());
    }

    #[test]
    fn legacy_status_record_defaults_new_fields() {
        let status: StatusRecord = serde_json::from_str(
            r#"{
                "last_attempt_at": null,
                "last_success_at": null,
                "local_sha": null,
                "remote_sha": null,
                "files_committed": 0,
                "push_retries": 0,
                "duration_ms": 0,
                "conflicts": [],
                "interrupted_merge_recovered": false,
                "last_error": null
            }"#,
        )
        .expect("legacy status should deserialize");

        assert_eq!(status.aborted_merge_head, None);
        assert_eq!(status.halted_merge_head, None);
        assert!(!status.interrupted_fast_forward_recovered);
        assert!(status.clobbers.is_empty());
        assert!(status.recent_clobbers.is_empty());
        assert!(status.auto_merged.is_empty());
    }

    #[test]
    fn no_work_status_write_skips_a_changed_snapshot() {
        let temp = tempfile::tempdir().unwrap();
        let state_file = temp.path().join("vault-sync.json");
        let precheck_snapshot = None;
        let pending = PendingTaskLoss {
            id: "lost-task".to_string(),
            path: "tasks.md".to_string(),
            kind: "linked".to_string(),
            open: true,
            task: "important work".to_string(),
            base_commit: "deadbeef".to_string(),
            line: 12,
            first_seen: "2026-11-30T12:00:00Z".to_string(),
            inbound_links: Vec::new(),
        };
        let concurrent_status = StatusRecord {
            pending_task_losses: vec![pending.clone()],
            ..StatusRecord::default()
        };
        write_status_record(&state_file, &concurrent_status).unwrap();
        let before = fs::read(&state_file).unwrap();

        let wrote = write_no_work_status_at(
            &state_file,
            &precheck_snapshot,
            "deadbeef",
            Instant::now(),
            None,
        )
        .unwrap();

        assert!(!wrote, "changed status must make the precheck fall through");
        assert_eq!(fs::read(&state_file).unwrap(), before);
        let after = read_status_record(&state_file).unwrap().unwrap();
        assert_eq!(after.pending_task_losses, [pending]);
    }

    #[test]
    fn sync_notifications_follow_env_override() {
        use crate::native::desktop_notify;

        let suppress = bob_env::TestEnvGuard::set(&[(
            "BOB_VAULT_SYNC_NOTIFY",
            Some(OsStr::new("0")),
        )]);
        assert!(!desktop_notify::notifications_enabled());
        drop(suppress);
        let enable = bob_env::TestEnvGuard::set(&[(
            "BOB_VAULT_SYNC_NOTIFY",
            Some(OsStr::new("1")),
        )]);
        assert!(desktop_notify::notifications_enabled());
        drop(enable);
        assert!(!desktop_notify::notifications_enabled());
    }

    #[test]
    fn health_puts_a_halt_before_any_other_failure() {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        fs::create_dir(&vault).unwrap();
        let state = temp.path().join("vault-sync.json");
        let _guard = bob_env::TestEnvGuard::set(&[
            ("BOB_DIR", Some(vault.as_os_str())),
            ("BOB_VAULT_SYNC_STATE_FILE", Some(state.as_os_str())),
        ]);
        assert_eq!(health(&vault).state, SyncState::Unknown);

        let mut status = StatusRecord {
            last_success_at: Some("2026-12-22T09:00:00-05:00".to_string()),
            ..StatusRecord::default()
        };
        let mut check = |change: &dyn Fn(&mut StatusRecord)| {
            change(&mut status);
            write_status_record(&state, &status).unwrap();
            health(&vault)
        };
        assert_eq!(check(&|_| {}).state, SyncState::Ok);
        let failed = check(&|status| {
            status.last_error = Some("git push failed".to_string());
        });
        assert_eq!(failed.state, SyncState::Failed);
        assert_eq!(failed.reason.as_deref(), Some("git push failed"));
        let offline = check(&|status| {
            status.last_error_kind = Some("network".to_string());
        });
        assert_eq!(offline.state, SyncState::Offline);
        assert_eq!(offline.runbook, None, "it mends itself");
        let halted = check(&|status| {
            status.halted_merge_head = Some("deadbeefcafe".to_string());
        });
        assert_eq!(halted.state, SyncState::Halted);
        assert!(halted.reason.unwrap().contains("deadbee"));
        assert_eq!(halted.runbook.as_deref(), Some(HALT_RUNBOOK));

        fs::write(&state, "not json").unwrap();
        let unreadable = health(&vault);
        assert_eq!(unreadable.state, SyncState::Unknown);
        assert!(unreadable.reason.is_some());
    }

    #[test]
    fn merged_notes_install_atomically_with_no_temp_left() {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        fs::create_dir(&vault).unwrap();
        write_planned_note(&vault, Path::new("note.md"), b"merged\n").unwrap();
        assert_eq!(
            fs::read_to_string(vault.join("note.md")).unwrap(),
            "merged\n"
        );
        let leftovers: Vec<_> = fs::read_dir(&vault)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry.file_name().to_string_lossy().contains("bob-merge")
            })
            .collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");
    }

    /// A repository with `files` committed, and the opened events of what
    /// `preserve_worktree_before_abort` does to it after `change`.
    fn preserved(
        files: &[(&str, &str)],
        change: impl Fn(&Path, &dyn Fn(&[&str])),
    ) -> (tempfile::TempDir, Vec<serde_json::Value>) {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path();
        let run = |args: &[&str]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(vault)
                .args(args)
                .status()
                .expect("git runs");
            assert!(status.success(), "git {args:?} failed");
        };
        run(&["init", "-q"]);
        run(&["config", "user.email", "t@t"]);
        run(&["config", "user.name", "t"]);
        for (path, text) in files {
            fs::write(vault.join(path), text).unwrap();
        }
        run(&["add", "-A"]);
        run(&["commit", "-qm", "init"]);
        change(vault, &run);

        let child_env: ChildEnv = Vec::new();
        let styler = Styler::detect();
        // The second time finds what the first one left behind.
        for _ in 0..2 {
            preserve_worktree_before_abort(vault, &child_env, &styler, "merge")
                .unwrap();
        }
        let journal = vault
            .join("_conflicts/journal")
            .join(format!("{}.jsonl", hostname_slug()));
        let events = fs::read_to_string(journal)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        (temp, events)
    }

    #[test]
    fn abort_preservation_copies_dirty_worktree() {
        let (vault, events) =
            preserved(&[("note.md", "committed\n")], |vault, _| {
                fs::write(vault.join("note.md"), "hand-resolved\n").unwrap();
            });
        let [event] = events.as_slice() else {
            panic!("one event, and one copy: {events:#?}");
        };
        assert_eq!(event["path"], "note.md");
        assert_eq!(event["cause"], "interrupted");
        let copy = vault.path().join(event["copy"].as_str().unwrap());
        assert_eq!(fs::read_to_string(&copy).unwrap(), "hand-resolved\n");
        let copies = fs::read_dir(copy.parent().unwrap()).unwrap();
        assert_eq!(copies.count(), 2, "the copy and the journal directory");
    }

    #[test]
    fn abort_preservation_skips_index_only_staged() {
        let (_vault, events) = preserved(
            &[("note.md", "committed\n"), ("staged.md", "committed\n")],
            |vault, run| {
                // The worktree equals the index in one note and not in the
                // other.
                fs::write(vault.join("note.md"), "hand-resolved\n").unwrap();
                fs::write(vault.join("staged.md"), "staged change\n").unwrap();
                run(&["add", "staged.md"]);
            },
        );
        assert_eq!(events.len(), 1, "{events:#?}");
        assert_eq!(events[0]["path"], "note.md");
    }

    #[test]
    fn clobber_quarantine_refreshes_from_newer_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        fs::create_dir(&vault).unwrap();
        fs::write(vault.join("note.md"), b"newer\n").unwrap();
        let hit = vault_clobber::ClobberHit {
            path: PathBuf::from("note.md"),
            matched_note: PathBuf::from("other.md"),
            evidence: "test evidence".to_string(),
            head_bytes: b"head\n".to_vec(),
            work_bytes: b"stale\n".to_vec(),
        };
        let (copy, refreshed) = quarantine_clobber_hit(&vault, &hit, |bytes| {
            assert_eq!(
                fs::read(vault.join("note.md")).unwrap(),
                b"newer\n",
                "the note stays until its text is safe"
            );
            write_conflict_copy_bytes(
                &vault,
                &hit.path,
                "testhost",
                "20261111T000000+0000",
                bytes,
            )
        })
        .expect("quarantine runs")
        .expect("file exists");
        assert!(refreshed, "newer bytes should refresh the quarantine");
        assert_eq!(fs::read(vault.join(&copy)).unwrap(), b"newer\n");
        assert_eq!(fs::read(vault.join("note.md")).unwrap(), b"head\n");
    }

    /// Scratch vault with an isolated state dir, so the vault-rewrite
    /// intent journal never touches the real `~/.local/state`.
    fn scratch_vault_isolated(
        tag: &str,
    ) -> (
        tempfile::TempDir,
        tempfile::TempDir,
        PathBuf,
        bob_env::TestEnvGuard,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        fs::create_dir(&vault).unwrap();
        let run = |args: &[&str]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(&vault)
                .args(args)
                .status()
                .expect("git runs");
            assert!(status.success(), "git {args:?} failed");
        };
        run(&["init", "-q"]);
        run(&["config", "user.email", "t@t"]);
        run(&["config", "user.name", "t"]);
        fs::write(vault.join("note.md"), "hello\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-qm", "init"]);
        let lock = temp.path().join(format!("{tag}.lock"));
        let state = tempfile::tempdir().unwrap();
        let guard = bob_env::TestEnvGuard::set(&[
            ("BOB_VAULT_SYNC_LOCK_FILE", Some(lock.as_os_str())),
            ("XDG_STATE_HOME", Some(state.path().as_os_str())),
        ]);
        (temp, state, vault, guard)
    }

    /// Crash a vault rewrite through `vault_rewrite::run`, leaving its
    /// intent pending. Each test runs in its own vault and state dir.
    fn crash_rewrite(vault: &Path) {
        use crate::native::vault_rewrite::{
            set_crash_at, FaultPoint, FileRewrite, ReadyPlan,
        };
        set_crash_at(Some(FaultPoint::BeforeWrite(1)));
        let child_env: ChildEnv = Vec::new();
        let failure = crate::native::vault_rewrite::run(
            vault,
            &child_env,
            "bob vault-sync",
            "test subject",
            true,
            false,
            move || {
                Ok(ReadyPlan {
                    files: vec![FileRewrite {
                        path: "note.md".to_string(),
                        before_contents: Some("hello\n".to_string()),
                        after_contents: "hello world\n".to_string(),
                        trash: false,
                    }],
                    subject: "test: sync-recovery".to_string(),
                    post_write: Box::new(|| Ok(Vec::new())),
                    verify: Box::new(|| Ok(())),
                    on_committed: Box::new(|| {}),
                    context: (),
                })
            },
        )
        .expect_err("injected crash aborts");
        set_crash_at(None);
        assert_eq!(failure.code, "crash_injected");
    }

    #[test]
    fn sync_precycle_recovers_interrupted_vault_rewrite() {
        let (_temp, _state, vault, _guard) =
            scratch_vault_isolated("sync-rewrite-ok");
        crash_rewrite(&vault);
        assert_eq!(
            fs::read_to_string(vault.join("note.md")).unwrap(),
            "hello world\n",
            "the crash lands after the write"
        );
        let child_env: ChildEnv = Vec::new();
        let options = RunOptions::default();
        let styler = Styler::detect();
        recover_pending_vault_rewrite(&vault, &child_env, &options, &styler)
            .expect("the pre-cycle recovers");
        assert_eq!(
            fs::read_to_string(vault.join("note.md")).unwrap(),
            "hello\n",
            "the pre-cycle rolls the rewrite back"
        );
        // A second pass finds nothing pending.
        recover_pending_vault_rewrite(&vault, &child_env, &options, &styler)
            .expect("no intent remains");
    }

    #[test]
    fn sync_precycle_refuses_diverged_vault_rewrite() {
        let (_temp, _state, vault, _guard) =
            scratch_vault_isolated("sync-rewrite-bad");
        crash_rewrite(&vault);
        // An editor saves over the crashed after-image.
        fs::write(vault.join("note.md"), "tampered\n").unwrap();
        let child_env: ChildEnv = Vec::new();
        let options = RunOptions::default();
        let styler = Styler::detect();
        let error = recover_pending_vault_rewrite(
            &vault, &child_env, &options, &styler,
        )
        .expect_err("the pre-cycle refuses");
        assert!(
            error
                .message
                .contains("interrupted vault rewrite is pending"),
            "{}",
            error.message
        );
        assert!(error.message.contains("note.md"), "{}", error.message);
        assert_eq!(
            fs::read_to_string(vault.join("note.md")).unwrap(),
            "tampered\n",
            "a refused pre-cycle touches nothing"
        );
    }
}
