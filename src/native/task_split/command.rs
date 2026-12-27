//! CLI shell for the pure task-split planner.

use std::{
    ffi::OsString,
    iter,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use chrono::NaiveDateTime;
use clap::{
    parser::ValueSource, Arg, ArgAction, ArgGroup, ArgMatches,
    Command as ClapCommand,
};
use serde_json::{json, Value};

use crate::native::{
    capture::{self},
    collect_done::link_repair_markdown_files,
    config, env as bob_env,
    note_tasks::{self, BlockIdLookup},
    req_instants::req_birth_suffix,
    rerun_line::RerunLine,
    style::Styler,
    task_command_shell::{self, TaskCommandShell},
    task_fields::parse_strict_local_minute,
    task_move::VaultSnapshot,
    task_reqs,
    task_settle::{settle_plan_notes, SettledNotes},
    task_status_hooks_write::{
        apply_plan, capture_required, planned_write, push_new_inputs,
        refuse_agent_requests, ApplyOutcome, ApplySession, InputKind,
        InputSnapshot, ReasonCode, WritePlan,
    },
    task_todos::{
        card::ArmGesture,
        confirm::{self, AgentTodoReport, Approval, Landed, TaskOrigin},
    },
};

use super::plan::{
    list_task_split_candidates, plan_task_split, SplitCandidate, SplitPlan,
    SplitRequest, SplitSelection, SplitSettings,
};

const COMMAND_NAME: &str = "bob task split";
const TOOL_NAME: &str = "task-split";
const DEFAULT_RETRY_TIMEOUT_SECS: u64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Human,
    Json,
}

struct Scan {
    snapshot: VaultSnapshot,
    inputs: Vec<InputSnapshot>,
    scan_paths: Vec<PathBuf>,
}

struct Report {
    vault: PathBuf,
    format: Format,
    dry_run: bool,
    offline: bool,
    plan: Option<SplitPlan>,
    candidates: Vec<SplitCandidate>,
    applied: Vec<String>,
    deferred: Vec<String>,
    recovery: Option<String>,
    commit: Option<task_command_shell::CommitResult>,
    pre_sync: Option<Value>,
    post_sync: Option<Value>,
    mode: &'static str,
    error: Option<(String, String, String)>,
    /// How this run answers for new `#agent` tasks that have TODOs.
    approval: Approval,
    /// What a dry run would ask, or what a real run was refused for.
    agent_todo: Option<AgentTodoReport>,
}

/// What to split and the one clock it is split by. A real run replans the
/// same split until its write lands.
struct Split<'a> {
    owner: &'a OwnerRef,
    selection: &'a SplitSelection,
    now: NaiveDateTime,
    settings: &'a SplitSettings,
    task_settings: &'a note_tasks::NoteTaskSettings,
}

pub(crate) fn build_cli() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("Promote task notes into linked tasks")
        .long_about("Split selected authored bullets from a task into new tasks. The parent keeps an in-place task link to each new task, and the selected bullets' children move with them. A live run uses the task maintenance lock, guarded writes, a scoped commit, and vault sync; --dry-run prints the same plan without changing the vault.\n\nA bullet that carries #agent becomes a live agent request. When such a new task still has TODOs, a live run writes nothing until --agent-todos gets the digest that --dry-run or the refusal prints.")
        .after_help("Examples:\n  bob task split --dry-run db:upgrade -n 1\n                                 Preview the first splittable note\n  bob task split db:upgrade -m 'rollback runbook'\n                                 Split the unique matching note\n  bob task split dev -s 'Future Work'\n                                 Promote every bullet in a note section\n  bob task split -f json db:upgrade\n                                 List numbered candidates as JSON\n\nA task locator is note:block-id or [[note#^block-id]].")
        .disable_help_flag(true)
        .arg(Arg::new("owner").value_name("TASK|NOTE").required(true).index(1).help("Task locator, or note path when --section is given"))
        .arg(confirm::digest_arg())
        .arg(Arg::new("dry-run").long("dry-run").short('d').action(ArgAction::SetTrue).help("Plan and print only; do not lock, sync, or write"))
        .arg(Arg::new("format").long("format").short('f').value_name("FORMAT").value_parser(["human", "json"]).default_value("human").help("Output format: human or json"))
        .arg(Arg::new("help").long("help").short('h').action(ArgAction::Help).help("Show help"))
        .arg(Arg::new("match").long("match").short('m').value_name("TEXT").action(ArgAction::Append).help("Select a unique splittable bullet containing this text; repeatable"))
        .arg(Arg::new("nth").long("nth").short('n').value_name("N").value_parser(clap::value_parser!(usize)).action(ArgAction::Append).help("Select the Nth candidate; repeatable and 1-based"))
        .arg(Arg::new("offline").long("offline").short('o').action(ArgAction::SetTrue).help("Skip both sync cycles; commit locally"))
        .arg(Arg::new("retry-timeout").long("retry-timeout").short('r').value_name("SECONDS").value_parser(clap::value_parser!(u64)).default_value("60").help("Lock wait and re-plan budget"))
        .arg(Arg::new("section").long("section").short('s').value_name("TITLE").conflicts_with_all(["match", "nth", "bullet-ref"]).help("Select section bullets in this note; created Tasks intake receives the new tasks"))
        .arg(Arg::new("bullet-ref").long("bullet-ref").value_name("LINE:DIGEST").hide(true).conflicts_with_all(["match", "nth"]))
        .group(ArgGroup::new("selector").args(["match", "nth", "bullet-ref"]).multiple(false))
}

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let mut command = build_cli();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };
    let format = if matches.get_one::<String>("format").map(String::as_str)
        == Some("json")
    {
        Format::Json
    } else {
        Format::Human
    };
    let dry_run = matches.get_flag("dry-run");
    let offline = matches.get_flag("offline");
    let retry = matches
        .get_one::<u64>("retry-timeout")
        .copied()
        .unwrap_or(DEFAULT_RETRY_TIMEOUT_SECS);
    let vault = bob_env::bob_dir();
    let approval = Approval::new(
        matches.get_one::<String>("agent-todos").cloned(),
        rerun_line(&matches, &vault),
    );
    let mut report = Report {
        vault,
        format,
        dry_run,
        offline,
        plan: None,
        candidates: Vec::new(),
        applied: Vec::new(),
        deferred: Vec::new(),
        recovery: None,
        commit: None,
        pre_sync: None,
        post_sync: None,
        mode: if dry_run {
            "dry_run"
        } else if offline {
            "offline"
        } else {
            "sync"
        },
        error: None,
        approval,
        agent_todo: None,
    };
    let owner_text = matches.get_one::<String>("owner").unwrap();
    let section = matches.get_one::<String>("section").cloned();
    let owner_ref = match parse_locator(owner_text, section.is_some()) {
        Ok(locator) => locator,
        Err(message) => {
            report.error =
                Some(("plan".into(), "split_owner_invalid".into(), message));
            print_report(&report);
            return 2;
        }
    };
    let task_settings = note_tasks::read_settings(&report.vault);
    let relation_settings =
        config::load_relations_config(&config::config_path())
            .unwrap_or_default();
    let split_settings = SplitSettings {
        linked_from_lines: relation_settings.linked_from_lines,
        linked_from_mentions: relation_settings.linked_from_mentions,
        inbox_route: capture::INBOX_FILE.to_string(),
    };
    let selection = if let Some(section) = section {
        SplitSelection::Section { title: section }
    } else if let Some(values) = matches.get_many::<String>("match") {
        SplitSelection::Match(values.cloned().collect())
    } else if let Some(values) = matches.get_many::<usize>("nth") {
        SplitSelection::Nth(values.copied().collect())
    } else if let Some(reference) = matches.get_one::<String>("bullet-ref") {
        SplitSelection::BulletRef(reference.clone())
    } else {
        SplitSelection::Cursor { line: 0 }
    };
    if matches.get_many::<String>("match").is_none()
        && matches.get_many::<usize>("nth").is_none()
        && matches.get_one::<String>("bullet-ref").is_none()
    {
        return list_candidates(
            &mut report,
            &owner_ref,
            selection,
            &task_settings,
        );
    }
    // One gesture clock per run: every new task's `created` date and its
    // `created_at` minute come from this sample, retries included.
    let now = bob_env::current_datetime();
    if dry_run {
        let scan = match scan_vault(&report.vault) {
            Ok(scan) => scan,
            Err(error) => {
                report.error =
                    Some(("plan".into(), "split_scan_failed".into(), error));
                print_report(&report);
                return 1;
            }
        };
        let request = match resolve_request(
            &scan.snapshot,
            &owner_ref,
            selection,
            &task_settings,
        ) {
            Ok(request) => request,
            Err(error) => {
                report.error =
                    Some(("plan".into(), error.code.into(), error.message));
                print_report(&report);
                return 1;
            }
        };
        match plan_task_split(
            &scan.snapshot,
            &request,
            &now.date().to_string(),
            Some(now),
            &split_settings,
            &task_settings,
        ) {
            Ok(plan) => match build_write_plan(&report.vault, &scan, &plan) {
                Ok((write_plan, settled)) => {
                    if let Err(error) = refuse_agent_requests(&write_plan) {
                        report.error = Some((
                            "plan".into(),
                            error.reason.as_str().into(),
                            error.message,
                        ));
                    } else {
                        report.agent_todo =
                            agent_todos(&plan, &settled, &task_settings)
                                .map(|todos| report.approval.preview(todos));
                        report.plan = Some(plan);
                    }
                }
                Err(error) => {
                    report.error = Some((
                        "plan".into(),
                        "write_plan_failed".into(),
                        error,
                    ));
                }
            },
            Err(error) => {
                report.error =
                    Some(("plan".into(), error.code.into(), error.message))
            }
        }
        print_report(&report);
        return if report.error.is_some() { 1 } else { 0 };
    }
    execute_live(
        &mut report,
        &Split {
            owner: &owner_ref,
            selection: &selection,
            now,
            settings: &split_settings,
            task_settings: &task_settings,
        },
        retry,
    )
}

/// This run's command line without its `--agent-todos` digest.
fn rerun_line(matches: &ArgMatches, vault: &Path) -> RerunLine {
    let mut rerun = RerunLine::in_vault(COMMAND_NAME, vault);
    let texts = |name: &str| matches.get_many::<String>(name);
    rerun.values("--match", texts("match").into_iter().flatten());
    for nth in matches.get_many::<usize>("nth").into_iter().flatten() {
        rerun.value("--nth", &nth.to_string());
    }
    rerun.values("--bullet-ref", texts("bullet-ref").into_iter().flatten());
    rerun.values("--section", texts("section").into_iter().flatten());
    rerun.switch("--offline", matches.get_flag("offline"));
    if matches.value_source("retry-timeout") == Some(ValueSource::CommandLine)
        && let Some(seconds) = matches.get_one::<u64>("retry-timeout")
    {
        rerun.value("--retry-timeout", &seconds.to_string());
    }
    if let Some(owner) = matches.get_one::<String>("owner") {
        rerun.text(owner);
    }
    rerun
}

/// The question about new tasks that are live agent requests and still have
/// TODOs. Only the tasks this split creates count: one that moves along
/// inside a bullet is the same request as before.
fn agent_todos(
    plan: &SplitPlan,
    settled: &SettledNotes,
    task_settings: &note_tasks::NoteTaskSettings,
) -> Option<AgentTodoReport> {
    let mut source = confirm::slashes(&plan.owner_path);
    if let Some(id) = &plan.owner_block_id {
        source.push_str(&format!("#^{id}"));
    }
    let landed = plan
        .tasks
        .iter()
        .filter_map(|task| {
            let path = PathBuf::from(&task.path);
            // Another ID may be generated on the next run, but an anchor
            // the bullet already had is its author's.
            let name = if task.anchor_reused {
                let anchor = plan
                    .renamed_block_ids
                    .iter()
                    .find(|rename| rename.new_block_id == task.block_id)
                    .map_or(&task.block_id, |rename| &rename.old_block_id);
                format!("{source} ^{anchor}")
            } else {
                source.clone()
            };
            Some(Landed {
                line_index: settled.line(&path, task.line.checked_sub(1)?)?,
                path,
                gesture: if task.req_depth.is_some() {
                    ArmGesture::Carry
                } else {
                    ArmGesture::Split
                },
                origin: TaskOrigin::New { name: Some(name) },
            })
        })
        .collect();
    confirm::landed_report(
        landed,
        |path| settled.notes.get(path).map(String::as_str),
        task_settings,
    )
}

#[derive(Debug)]
struct OwnerRef {
    path: PathBuf,
    block_id: Option<String>,
}

fn parse_locator(raw: &str, allow_note: bool) -> Result<OwnerRef, String> {
    let text = raw
        .strip_prefix("[[")
        .and_then(|s| s.strip_suffix("]]"))
        .unwrap_or(raw);
    if let Some((path, block)) = text.rsplit_once("#^") {
        return Ok(OwnerRef {
            path: with_md(path),
            block_id: Some(block.to_string()),
        });
    }
    if let Some((path, block)) = text.rsplit_once(':')
        && !block.is_empty()
    {
        return Ok(OwnerRef {
            path: with_md(path),
            block_id: Some(block.trim_start_matches('^').to_string()),
        });
    }
    if allow_note {
        return Ok(OwnerRef {
            path: with_md(text),
            block_id: None,
        });
    }
    Err(
        "use a task locator such as db:upgrade, or name a note with --section"
            .to_string(),
    )
}

fn resolve_request(
    snapshot: &VaultSnapshot,
    owner: &OwnerRef,
    selection: SplitSelection,
    task_settings: &note_tasks::NoteTaskSettings,
) -> Result<SplitRequest, super::plan::SplitError> {
    let contents = snapshot.notes.get(&owner.path).ok_or_else(|| {
        super::plan::SplitError {
            code: "split_owner_missing",
            message: format!(
                "{} does not exist in the vault",
                owner.path.display()
            ),
        }
    })?;
    let line = if let Some(id) = &owner.block_id {
        match note_tasks::scan(contents, task_settings).by_block_id(id) {
            BlockIdLookup::Found(task) => task.line_index + 1,
            BlockIdLookup::Missing => {
                return Err(super::plan::SplitError {
                    code: "split_owner_missing",
                    message: format!(
                        "no task with block ID ^{id} in {}",
                        owner.path.display()
                    ),
                })
            }
            BlockIdLookup::Duplicate(count) => {
                return Err(super::plan::SplitError {
                    code: "split_owner_ambiguous",
                    message: format!(
                        "block ID ^{id} appears {count} times in {}",
                        owner.path.display()
                    ),
                })
            }
            BlockIdLookup::NotATask { line_index, .. } => {
                return Err(super::plan::SplitError {
                    code: "split_owner_not_task",
                    message: format!(
                        "^{id} at line {} is not a task",
                        line_index + 1
                    ),
                })
            }
        }
    } else {
        1
    };
    Ok(SplitRequest {
        owner_path: owner.path.clone(),
        owner_line: line,
        selection,
    })
}

fn list_candidates(
    report: &mut Report,
    owner: &OwnerRef,
    selection: SplitSelection,
    task_settings: &note_tasks::NoteTaskSettings,
) -> i32 {
    let scan = match scan_vault(&report.vault) {
        Ok(scan) => scan,
        Err(error) => {
            report.error =
                Some(("plan".into(), "split_scan_failed".into(), error));
            print_report(report);
            return 1;
        }
    };
    let request = match resolve_request(
        &scan.snapshot,
        owner,
        selection,
        task_settings,
    ) {
        Ok(request) => request,
        Err(error) => {
            report.error =
                Some(("plan".into(), error.code.into(), error.message));
            print_report(report);
            return 1;
        }
    };
    match list_task_split_candidates(&scan.snapshot, &request, task_settings) {
        Ok(candidates) => report.candidates = candidates,
        Err(error) => {
            report.error =
                Some(("plan".into(), error.code.into(), error.message));
            print_report(report);
            return 1;
        }
    }
    print_report(report);
    2
}

fn execute_live(report: &mut Report, split: &Split<'_>, retry: u64) -> i32 {
    let shell = match TaskCommandShell::start(
        &report.vault,
        Duration::from_secs(retry),
        report.offline,
        report.format == Format::Json,
    ) {
        Ok(shell) => shell,
        Err(error) => {
            report.error =
                Some(("lock".into(), "maintenance_lock".into(), error));
            print_report(report);
            return 1;
        }
    };
    if let Some(warning) = shell.warning.as_ref() {
        eprintln!("warning: {warning}");
        report.mode = "not_a_worktree";
    }
    if let Some(cycle) = &shell.pre_sync {
        report.pre_sync = Some(
            json!({"ok":cycle.ok,"files_committed":cycle.files_committed,"error":cycle.error}),
        );
        if !cycle.ok {
            report.error = Some((
                "pre_sync".into(),
                "vault_sync_failed".into(),
                cycle
                    .error
                    .clone()
                    .unwrap_or_else(|| "pre-sync failed".into()),
            ));
            print_report(report);
            return 1;
        }
    }
    let (applied, partial) = plan_and_apply(
        report,
        split,
        Duration::from_secs(retry),
        &mut |vault| {
            let rescan_root = vault.to_path_buf();
            ApplySession::production(Box::new(move || {
                link_repair_markdown_files(&rescan_root)
            }))
        },
    );
    report.applied = display_paths(&report.vault, &applied);
    if !applied.is_empty() && shell.worktree {
        let subject = report
            .plan
            .as_ref()
            .map(split_subject)
            .unwrap_or_else(|| "bob task split".into());
        match shell.commit(&report.vault, &applied, &subject) {
            Ok(commit) => report.commit = commit,
            Err(error) => {
                report.error =
                    Some(("commit".into(), "git_commit_failed".into(), error))
            }
        }
    }
    if shell.worktree && !report.offline && (report.error.is_none() || partial)
    {
        let cycle = shell.post_sync();
        report.post_sync = Some(
            json!({"ok":cycle.ok,"pushed":cycle.pushed,"conflicts":cycle.conflicts,"error":cycle.error}),
        );
        if !cycle.ok && report.error.is_none() {
            report.error = Some((
                "post_sync".into(),
                "vault_sync_failed".into(),
                cycle.error.unwrap_or_else(|| "post-sync failed".into()),
            ));
        }
    }
    print_report(report);
    if report.error.is_some() {
        1
    } else {
        0
    }
}

/// Scan, plan, and write, again whenever the vault moves underneath. Returns
/// the notes written, and whether only part of the plan landed.
fn plan_and_apply(
    report: &mut Report,
    split: &Split<'_>,
    timeout: Duration,
    session_factory: &mut impl FnMut(&Path) -> ApplySession,
) -> (Vec<PathBuf>, bool) {
    let started = Instant::now();
    let mut applied = Vec::new();
    let mut partial = false;
    loop {
        let scan = match scan_vault(&report.vault) {
            Ok(scan) => scan,
            Err(error) => {
                report.error =
                    Some(("plan".into(), "split_scan_failed".into(), error));
                break;
            }
        };
        let request = match resolve_request(
            &scan.snapshot,
            split.owner,
            split.selection.clone(),
            split.task_settings,
        ) {
            Ok(request) => request,
            Err(error) => {
                report.error =
                    Some(("plan".into(), error.code.into(), error.message));
                break;
            }
        };
        let plan = match plan_task_split(
            &scan.snapshot,
            &request,
            &split.now.date().to_string(),
            Some(split.now),
            split.settings,
            split.task_settings,
        ) {
            Ok(plan) => plan,
            Err(error) => {
                report.error =
                    Some(("plan".into(), error.code.into(), error.message));
                break;
            }
        };
        let (write_plan, settled) =
            match build_write_plan(&report.vault, &scan, &plan) {
                Ok(planned) => planned,
                Err(error) => {
                    report.error = Some((
                        "apply".into(),
                        "write_plan_failed".into(),
                        error,
                    ));
                    break;
                }
            };
        // Asked about every replan. A signed agent's request is refused by
        // the apply itself, and no digest gets past that.
        let refused = agent_todos(&plan, &settled, split.task_settings)
            .and_then(|todos| report.approval.refuse(todos))
            .filter(|_| refuse_agent_requests(&write_plan).is_ok());
        report.plan = Some(plan);
        if let Some((todos, refusal)) = refused {
            report.agent_todo = Some(todos);
            report.error =
                Some(("apply".into(), refusal.code.into(), refusal.message));
            break;
        }
        let mut session = session_factory(&report.vault);
        session.tool = TOOL_NAME;
        match apply_plan(&write_plan, &session) {
            Ok(ApplyOutcome::NoOp) => break,
            Ok(ApplyOutcome::Applied {
                applied_files,
                recovery_directory,
            }) => {
                applied = applied_files;
                report.recovery =
                    Some(recovery_directory.display().to_string());
                break;
            }
            Err(error) => {
                let retryable = matches!(
                    error.reason,
                    ReasonCode::VaultChanged
                        | ReasonCode::QuietPeriod
                        | ReasonCode::UnstableRead
                ) && error.applied_files.is_empty();
                if retryable && started.elapsed() < timeout {
                    continue;
                }
                applied = error.applied_files;
                report.applied = display_paths(&report.vault, &applied);
                report.deferred =
                    display_paths(&report.vault, &error.deferred_files);
                report.recovery = error
                    .recovery_directory
                    .map(|path| path.display().to_string());
                if error.reason == ReasonCode::AgentRequestRefused {
                    report.error = Some((
                        "apply".into(),
                        error.reason.as_str().into(),
                        error.message,
                    ));
                } else if applied.is_empty() {
                    report.error = Some((
                        "apply".into(),
                        "guarded_write_failed".into(),
                        error.message,
                    ));
                } else {
                    partial = true;
                    report.error = Some((
                        "apply".into(),
                        "partial_write".into(),
                        error.message,
                    ));
                }
                break;
            }
        }
    }
    (applied, partial)
}

fn build_write_plan(
    vault: &Path,
    scan: &Scan,
    plan: &SplitPlan,
) -> Result<(WritePlan, SettledNotes), String> {
    // Settle every staged note before staging so a later reconcile plans
    // nothing note-local.
    let (settled, reads) = settle_plan_notes(vault, &plan.postimages);
    let destination = plan.tasks.first().map(|task| PathBuf::from(&task.path));
    let mut postimages = settled.notes.iter().collect::<Vec<_>>();
    postimages.sort_by(|(left, _), (right, _)| {
        let rank = |path: &Path| {
            if destination.as_deref() == Some(path) {
                0
            } else if path == plan.owner_path {
                2
            } else {
                1
            }
        };
        rank(left).cmp(&rank(right)).then_with(|| left.cmp(right))
    });
    let mut outputs = Vec::new();
    for (relative, contents) in postimages {
        let path = vault.join(relative);
        let input = scan
            .inputs
            .iter()
            .find(|input| input.path == path)
            .ok_or_else(|| {
                format!(
                    "{} was not in the planning read-set",
                    relative.display()
                )
            })?;
        outputs.push(
            planned_write(path, input, contents.as_bytes().to_vec(), true)
                .map_err(|error| error.message())?,
        );
    }
    let mut inputs = scan.inputs.clone();
    push_new_inputs(&mut inputs, reads);
    let write_plan = WritePlan {
        vault_path: vault.to_path_buf(),
        vault_canonical: vault
            .canonicalize()
            .unwrap_or_else(|_| vault.to_path_buf()),
        inputs,
        scan_paths: scan.scan_paths.clone(),
        outputs,
    };
    Ok((write_plan, settled))
}

fn scan_vault(vault: &Path) -> Result<Scan, String> {
    let files = link_repair_markdown_files(vault)
        .map_err(|error| format!("scan vault {}: {error}", vault.display()))?;
    let mut notes = Vec::new();
    let mut inputs = Vec::new();
    let mut scan_paths = Vec::new();
    for path in files {
        let input =
            capture_required(&path, InputKind::Note).map_err(|error| {
                format!("read {}: {}", path.display(), error.message())
            })?;
        let text = input
            .utf8_contents()
            .map_err(|error| error.message())?
            .ok_or_else(|| format!("{} disappeared", path.display()))?;
        let relative = path
            .strip_prefix(vault)
            .map_err(|error| {
                format!("{} is outside vault: {error}", path.display())
            })?
            .to_path_buf();
        notes.push((relative, text));
        scan_paths.push(path);
        inputs.push(input);
    }
    Ok(Scan {
        snapshot: VaultSnapshot::from_notes(notes),
        inputs,
        scan_paths,
    })
}

fn split_subject(plan: &SplitPlan) -> String {
    format!(
        "bob task split {} ({} {})",
        plan.owner_path.display(),
        plan.tasks.len(),
        if plan.tasks.len() == 1 {
            "task"
        } else {
            "tasks"
        }
    )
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
fn with_md(value: &str) -> PathBuf {
    let mut path = PathBuf::from(value);
    if path.extension().is_none() {
        path.set_extension("md");
    }
    path
}

fn print_report(report: &Report) {
    if report.format == Format::Json {
        println!("{}", json_document(report));
        return;
    }
    let styler = Styler::detect();
    if let (Some(todos), Some((stage, _, message))) =
        (&report.agent_todo, &report.error)
    {
        eprintln!("{} {}: {}", styler.red("✗"), stage, message);
        confirm::print_block(todos, true);
        return;
    }
    if !report.candidates.is_empty() {
        // Req birth-minute labels read from the current Bob day.
        let today = bob_env::current_datetime().date();
        println!("{}", styler.bold("Split candidates"));
        for candidate in &report.candidates {
            let title = match (&candidate.req, &candidate.drawer) {
                (Some(req), _) => {
                    let state = if req.carriable {
                        String::new()
                    } else {
                        let label = match (req.state, req.mark) {
                            ("excluded", _) => "excluded",
                            (_, "legacy-met") => "checked",
                            (_, mark) => mark,
                        };
                        format!(" {}", styler.dim(&format!("· {label}")))
                    };
                    let added = req_birth_suffix(
                        req.created_at
                            .as_deref()
                            .and_then(parse_strict_local_minute),
                        today,
                    )
                    .map(|added| styler.dim(&added))
                    .unwrap_or_default();
                    format!(
                        "{}{} {}{added}{state}",
                        "  ".repeat(req.depth.saturating_sub(1)),
                        styler.cyan(task_reqs::req_glyph(
                            task_reqs::EffectiveReqState::Pending
                        )),
                        candidate.title
                    )
                }
                (None, Some(drawer)) => {
                    format!("{drawer} › {}", candidate.title)
                }
                (None, None) => candidate.title.clone(),
            };
            let children = if candidate.child_lines > 0 {
                format!(" (+{})", candidate.child_lines)
            } else {
                String::new()
            };
            println!("  {}  {}{}", candidate.ordinal, title, children);
        }
        println!("\nChoose with --nth N or --match TEXT.");
        return;
    }
    if report.error.is_none() && report.plan.is_none() {
        println!("No splittable bullets found.");
        return;
    }
    let action = if report.dry_run {
        "Would split"
    } else {
        "Split"
    };
    println!("{}", styler.bold(action));
    if let Some(plan) = &report.plan {
        println!("\n{}", plan.notice);
        for task in &plan.tasks {
            println!(
                "  ◯ {}  ^{} · {}:{}",
                task.title, task.block_id, task.path, task.line
            );
        }
        for rename in &plan.renamed_block_ids {
            println!(
                "  ↻ ^{} is now ^{} in {}",
                rename.old_block_id,
                rename.new_block_id,
                confirm::slashes(&rename.path)
            );
        }
        if !report.dry_run && !report.applied.is_empty() {
            println!(
                "\nApplied {} file(s): {}",
                report.applied.len(),
                report.applied.join(", ")
            );
        }
    }
    if let Some(plan) = &report.plan
        && !plan.repaired_files.is_empty()
    {
        let links: usize =
            plan.repaired_files.iter().map(|file| file.link_count).sum();
        let notes = plan.repaired_files.len();
        println!("  ↻ repaired {links} link(s) in {notes} note(s)");
    }
    if let Some(todos) = &report.agent_todo {
        confirm::print_block(todos, false);
    }
    if let Some((stage, _, message)) = &report.error {
        eprintln!("{} {}: {}", styler.red("✗"), stage, message);
    }
}

fn json_document(report: &Report) -> Value {
    let splits=report.plan.as_ref().map(|plan|vec![json!({
        "owner":{"path":plan.owner_path,"line":plan.owner_line,"block_id":plan.owner_block_id,"minted_id":plan.owner_minted_id},
        "tasks":plan.tasks,"stubs":plan.stubs,"placement":plan.placement,"notice":plan.notice,
        "cursor":{"path":plan.cursor_path,"line":plan.cursor_line},
        "clamped":plan.clamped.map(|(requested,split)|json!({"requested":requested,"split":split})),
    })]).unwrap_or_default();
    let repaired: Vec<Value> = report.plan.as_ref().map(|plan|plan.repaired_files.iter().map(|file|json!({"path":file.path,"link_count":file.link_count,"dependency_token_count":file.dependency_token_count})).collect()).unwrap_or_default();
    let renamed: Vec<Value> = report.plan.as_ref().map(|plan|plan.renamed_block_ids.iter().map(|item|json!({"destination_path":item.path,"old_block_id":item.old_block_id,"new_block_id":item.new_block_id})).collect()).unwrap_or_default();
    let mut document = json!({"schema_version":1,"ok":report.error.is_none(),"dry_run":report.dry_run,"candidates":report.candidates,"splits":splits,"warnings":[],"renamed_block_ids":renamed,"repaired_files":repaired,"git":{"mode":report.mode,"pre_sync":report.pre_sync,"commit":report.commit.as_ref().map(|commit|json!({"sha":commit.sha,"subject":commit.subject,"paths":commit.paths})),"post_sync":report.post_sync},"applied_paths":report.applied,"deferred_paths":report.deferred,"recovery_directory":report.recovery,"error":report.error.as_ref().map(|(stage,code,message)|json!({"stage":stage,"code":code,"message":message,"hint":null}))});
    if let Some(todos) = &report.agent_todo {
        document["agent_todo"] = json!(todos);
    }
    document
}

fn print_clap_error(error: clap::Error) -> i32 {
    let code = error.exit_code();
    let _ = error.print();
    code
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, fs, rc::Rc};

    use super::*;
    use crate::native::{env::TestEnvGuard, rerun_line::shell_words};

    fn matches(args: &[&str]) -> ArgMatches {
        build_cli()
            .try_get_matches_from(iter::once(&COMMAND_NAME).chain(args))
            .unwrap_or_else(|error| panic!("{error}"))
    }

    #[test]
    fn a_rerun_line_repeats_every_option() {
        // Options that the line adds itself or leaves out on purpose.
        const NOT_REPEATED: &[&str] =
            &["agent-todos", "dry-run", "format", "help", "owner"];
        let sets: [&[&str]; 4] = [
            &["--match", "it's \"x\" $HOME", "--match=-dash", "--offline"],
            &["--nth", "2", "--nth", "1", "--retry-timeout", "5"],
            &["--bullet-ref", "3:0123abcd"],
            &["--section", "Future Work"],
        ];
        for flags in sets {
            let args = [&["-d", "-f", "json"], flags, &["a b:c"]].concat();
            let first = rerun_line(&matches(&args), Path::new("/a b's/vault"));
            let words = shell_words(&first.approving("--agent-todos", "0a0a"));
            assert_eq!(words[0], "BOB_DIR=/a b's/vault");
            assert_eq!(words[1..4], ["bob", "task", "split"]);
            let words: Vec<&str> =
                words[4..].iter().map(String::as_str).collect();
            let again = matches(&words);
            assert_eq!(rerun_line(&again, Path::new("/a b's/vault")), first);
            assert!(!again.get_flag("dry-run"));
            assert_eq!(again.get_one::<String>("agent-todos").unwrap(), "0a0a");
            assert_eq!(again.get_one::<String>("owner").unwrap(), "a b:c");
        }
        // A new option must join a set above, or NOT_REPEATED.
        for option in build_cli().get_arguments() {
            let name = option.get_id().as_str();
            let flag = format!("--{name}");
            assert!(
                NOT_REPEATED.contains(&name)
                    || sets.concat().contains(&flag.as_str()),
                "the rerun line drops {flag}"
            );
        }
    }

    /// A TODO that arrives after the first plan passed quietly must still be
    /// asked about: the write is planned again, and so is the question.
    #[test]
    fn a_replan_asks_about_a_todo_that_arrived_meanwhile() {
        let temp = tempfile::tempdir().expect("temp directory");
        let vault = temp.path().join("vault");
        let note = vault.join("db.md");
        fs::create_dir_all(&vault).expect("create vault");
        // No config file, so no ambient agent signature.
        let config = temp.path().join("none.yml");
        let _env =
            TestEnvGuard::set(&[("BOB_CONFIG_FILE", Some(config.as_os_str()))]);
        let quiet = "- [ ] #task Up ^up\n  - Bench it #agent\n";
        let marked = format!("{quiet}    - TODO: on which host\n");
        fs::write(&note, quiet).expect("write note");
        let args = ["-o", "-n", "1", "db:up"];
        let args = matches(&args);
        let mut report = Report {
            vault: vault.clone(),
            format: Format::Json,
            dry_run: false,
            offline: true,
            plan: None,
            candidates: Vec::new(),
            applied: Vec::new(),
            deferred: Vec::new(),
            recovery: None,
            commit: None,
            pre_sync: None,
            post_sync: None,
            mode: "offline",
            error: None,
            approval: Approval::new(None, rerun_line(&args, &vault)),
            agent_todo: None,
        };
        let sessions = Rc::new(Cell::new(0));
        let mut session_factory = |root: &Path| {
            sessions.set(sessions.get() + 1);
            let root = root.to_path_buf();
            let mut session = ApplySession::production(Box::new(move || {
                link_repair_markdown_files(&root)
            }));
            session.state_home = temp.path().join("state");
            session.quiet_period = Duration::ZERO;
            let (note, marked) = (note.clone(), marked.clone());
            session.before_preflight = Some(Box::new(move || {
                fs::write(&note, &marked).expect("edit during the write");
            }));
            session
        };
        let owner = parse_locator("db:up", false).expect("locator");
        let (applied, partial) = plan_and_apply(
            &mut report,
            &Split {
                owner: &owner,
                selection: &SplitSelection::Nth(vec![1]),
                now: bob_env::current_datetime(),
                settings: &SplitSettings::default(),
                task_settings: &note_tasks::read_settings(&vault),
            },
            Duration::from_secs(5),
            &mut session_factory,
        );
        assert_eq!((applied, partial), (Vec::new(), false));
        assert_eq!(sessions.get(), 1, "the second plan never reached a write");
        let (stage, code, _) = report.error.as_ref().expect("refused");
        assert_eq!(
            (stage.as_str(), code.as_str()),
            ("apply", confirm::CONFIRMATION_REQUIRED)
        );
        assert_eq!(report.agent_todo.as_ref().expect("asked").total, 1);
        assert_eq!(fs::read_to_string(&note).expect("read"), marked);
    }
}
