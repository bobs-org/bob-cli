use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    ffi::{OsStr, OsString},
    fs, io, iter,
    ops::Range,
    path::{Component, Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, Utc};
use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const POMODORO_MARKER: &str = "🍅";

use super::{
    capture_pomodoros, collect_done, config as bob_config, env as bob_env,
    is_always_excluded_note_directory_name,
    lane_facts::LaneFacts,
    ob, plan_budget, pomodoro as native_pomodoro, projects,
    style::{display_width, pad_right, Styler},
    task_status_groups::{
        AgentAnswer, GroupedSection, GroupingWarning, LayoutChoice,
        TaskClassification,
    },
    task_status_hooks_write::{
        apply_reconcile_plan, capture_optional, capture_required, new_run_id,
        planned_write, push_new_inputs, snapshot_for_path,
        verify_quiet_without_sleep, wait_quiet_period, ApplyError,
        ApplyOutcome, ApplySession, CaptureError, InputKind, InputSnapshot,
        WritePlan,
    },
    vault_links::{target_to_markdown_path, NoteIndex},
};

const COMMAND_NAME: &str = "bob task reconcile";
const DEFAULT_GLOBAL_FILTER: &str = "#task";
const TASKS_SETTINGS: &str =
    ".obsidian/plugins/obsidian-tasks-plugin/data.json";

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let mut command = build_cli();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };

    let format = OutputFormat::from_matches(&matches);
    let request = Request::from_matches(&matches);
    let outcome = if request.dry_run || request.retry_timeout.is_zero() {
        sync_task_statuses(&request)
    } else {
        run_with_retries(&request, &RetryEnv::production(format))
    };
    match outcome {
        Ok(result) => {
            print_result(&result, format);
            0
        }
        Err(error) => print_error(error, format),
    }
}

fn print_clap_error(error: clap::Error) -> i32 {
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
    exit_code
}

pub(crate) fn build_cli() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("Sync active and derived-Blocked task statuses")
        .long_about(
            "Make the current Pomodoro ledger the source of truth for active task statuses and use the latest existing earlier daily note as a read-only recent-activity source.\n\n\
Tasks block-linked from child bullets of open Pomodoro entries have a minimum \
desired status of Next [*]; tasks already In Progress [/] keep that stronger \
status. Dependency tasks are discovered recursively from Depends-On line \
Depends-On line links (see docs/task-dependencies.md) and \
inherit the strongest effective parent status, \
promoting Ready [ ] tasks to Next or In Progress and Next tasks to In Progress. \
Depends-On lines are reconciled into [dependsOn::] / [id::] fields first \
(R1-R10: project, adopt, heal, canonicalize, warn), and human and JSON \
reports include the dependency projection counts. \
Status propagation never lowers a task, and removing a link never changes a \
lane: unlinked Next [*] and In Progress [/] tasks stay as they are. Only a \
daily-note Next task still clears: a [*] that lives in a canonical daily note \
or the selected current ledger and is not reachable from an open entry is reset \
to [ ], unless it is directly referenced by recent activity or a live-or-blocked \
Snoozed row, in which case it is kept. Historical links and direct Snoozed rows \
supply recovery-only rank for Blocked tasks without promoting Ready tasks; a \
recovered Snoozed task returns to Next unless a stronger existing recovery rank wins. \
Snoozed membership never creates promotion roots, dependency reach, or Today links, \
and the Snoozed row is not rewritten. The historical note is never modified. Tasks whose Dataview \
[dependsOn:: ...] metadata names an open \
vault-wide [id:: ...] task, or whose task-level [scheduled:: YYYY-MM-DD] date \
is later than the effective daily anchor, are marked Blocked [?], overriding \
Ready, Next, and In Progress. A schedule on the anchor date or earlier is not \
future. When every derived blocking reason clears, Blocked tasks recover to \
Next when directly recent, In Progress only through a stronger eligible \
transclusion path, or Ready when unreachable. No pre-Blocked status is stored. \
Blocking starts from an open project's `^prj` Depends-On line and inline \
schedule, and cascades through project `parent:` links. Descendant `^prj` \
tasks inherit ancestor reasons and carry `#prj_is_blocked`; every open \
resident of a blocked project carries the same tag, and every \
automatic Blocked-to-Ready recovery writes `[unblocked::]` (see \
docs/task-dependencies.md §13). \
Closed, child-bearing rows in the selected daily ledger coalesce when they \
are adjacent, continuous, on the same clock, and have the same normalized \
type components and child indentation; MEET rows and rows that took no time \
(`2215-2215`) never coalesce. A join is \
accepted only when it preserves every linked task's and type component's \
credited minutes, and reconcile repeats the pass to a fixed point for an \
idempotent result. \
Canonical daily notes also sort completed timed Pomodoros by start time \
after settling; ties keep file order, and each moved entry carries its \
children. Sorting is structural and follows the quiet-period and stale-input \
guards. \
Completed linked-task references \
are retired as struck, non-embedded links. References found under open \
Pomodoros keep the existing policy of moving their containing bullets beneath \
the current timed Pomodoro, or the last completed Pomodoro when \
there is no current one. A link to an unambiguously cancelled Tasks task is \
removed from an open Pomodoro, including for custom single-character statuses \
whose Tasks type is CANCELLED; the cancelled task status itself is left \
unchanged. A bullet holding only such links is removed when no child list item \
survives; with surviving children it stays, and each link becomes the task's \
plain text. On any other line only the link goes. \
A live Task Link to an effectively Blocked task under today's open \
Pomodoros is consumed: it seeds promotion along the task's dependency \
edges, then the link is removed under the same bullet rules. \
After duplicate, canceled, blocked-link \
consumption, completed-reference, and marker repairs are \
composed, childless open or completed Pomodoro entries in the current daily \
ledger are removed with their full entry blocks. \
Done, cancelled, non-task, and unknown task statuses are never transitioned.\n\n\
When the same resolved task is linked beneath multiple open Pomodoros, the \
first open Pomodoro in file order keeps ownership and every conflicting \
physical line beneath later open Pomodoros is removed in full. Aliases, \
embeds, same-note links, and alternate note spellings compare by resolved \
vault-relative path plus block ID. Repeats within one owning Pomodoro are \
preserved, as are unresolved links and links beneath completed or cancelled \
Pomodoros. If a block ID matches multiple task lines, canceled-reference \
removal requires every match to have a recognized CANCELLED status.\n\n\
After final checkbox and daily structural changes are composed, eligible \
area/project Tasks sections are grouped into generated child headings: \
Next & In Progress, Blocked, and Done & Canceled. With \
plan.split_lane_sections in the Bob config, Review, In Progress, and Next \
replace the first, and a [/] task is under Review while an agent it links \
waits on you. Ready [ ] tasks and \
introductory prose stay in the unheaded intake where ordinary capture adds \
new tasks. Decorated containers carry a linked status-count badge row, authored \
topic headings keep their local context, generated groups exist \
only while they hold a task, and unsupported containers are warned and left \
unchanged. Grouping excludes daily notes, the selected previous daily, \
ordinary notes, archives, generated notes, and templates.\n\n\
Only Markdown checkbox lines allowed by the Obsidian Tasks globalFilter are \
considered. The scan skips hidden directories, templates, generated notes, \
and done archives. Blocked writes require exactly one compatible Tasks status \
named Blocked with symbol [?], type ON_HOLD, and next status Ready. Missing \
current daily notes and current daily notes without a Pomodoros section, as \
well as current notes with multiple non-empty open timed Pomodoros, fail before any file \
is changed. No earlier daily note is valid; an earlier note without a \
Pomodoros section contributes no historical references. Live writes use \
guarded snapshots, recovery copies, and a bounded quiet-period check for \
structural regrouping. Dry-run computes the same grouping preview without \
locking, waiting, staging, writing notes, or creating recovery records.",
        )
        .after_help(format!(
            "Examples:\n  {COMMAND_NAME}\n  {COMMAND_NAME} --dry-run\n  {COMMAND_NAME} --format json\n  {COMMAND_NAME} --bob-dir /tmp/bob-vault\n  {COMMAND_NAME} --retry-timeout 0\n  {COMMAND_NAME} --retry-timeout 300\n\nEnvironment:\n  BOB_DAY_FILE  exact current daily ledger; its dated filename anchors earlier-note lookup and future schedules\n  BOB_DIR       Bob vault root when --bob-dir is omitted\n  BOB_NOW       current date/time fallback for current and earlier-note selection"
        ))
        .disable_help_flag(true)
        .arg(
            Arg::new("bob-dir")
                .long("bob-dir")
                .short('b')
                .value_name("DIR")
                .value_parser(OsStringValueParser::new())
                .help("Bob vault root; defaults to BOB_DIR or ~/bob"),
        )
        .arg(
            Arg::new("dry-run")
                .long("dry-run")
                .short('d')
                .action(ArgAction::SetTrue)
                .help("Compute and report the sync without writing notes"),
        )
        .arg(
            Arg::new("format")
                .long("format")
                .short('f')
                .value_name("FORMAT")
                .value_parser(["human", "json"])
                .default_value("human")
                .help("Output format: human or json"),
        )
        .arg(
            Arg::new("help")
                .long("help")
                .short('h')
                .action(ArgAction::Help)
                .help("Show help"),
        )
        .arg(
            Arg::new("retry-timeout")
                .long("retry-timeout")
                .short('r')
                .value_name("SECONDS")
                .value_parser(clap::value_parser!(u64))
                .default_value("120")
                .help(
                    "Retry recoverable failures for up to this many seconds; 0 attempts once and fails fast. Lock contention polls the pending acquisition every 150ms inside the normal backoff window without replanning; a changed vault, an unstable read, or a missed quiet interval backs off with jitter and rebuilds the plan",
                ),
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Human,
    Json,
}

impl OutputFormat {
    fn from_matches(matches: &ArgMatches) -> Self {
        match matches
            .get_one::<String>("format")
            .map(String::as_str)
            .unwrap_or("human")
        {
            "json" => Self::Json,
            _ => Self::Human,
        }
    }
}

#[derive(Debug, Clone)]
struct Request {
    bob_dir: PathBuf,
    dry_run: bool,
    retry_timeout: Duration,
}

impl Request {
    fn from_matches(matches: &ArgMatches) -> Self {
        let bob_dir = matches
            .get_one::<OsString>("bob-dir")
            .map(PathBuf::from)
            .map(|path| bob_env::expand_tilde(&path))
            .unwrap_or_else(bob_env::bob_dir);
        let retry_timeout = matches
            .get_one::<u64>("retry-timeout")
            .copied()
            .unwrap_or(120);
        Self {
            bob_dir,
            dry_run: matches.get_flag("dry-run"),
            retry_timeout: Duration::from_secs(retry_timeout),
        }
    }
}

mod blocks;
mod coalesce;
mod compose;
pub(super) mod facts;
mod model;
mod output;
mod parse;
mod pomodoro;
mod reconcile;
mod references;
mod relations;
pub(crate) use relations::reassign_mentions;
mod retry;
mod settings;
mod settle;
pub(crate) mod snapshot_inputs;
mod structure;
mod sync;
#[cfg(test)]
mod tests;

use blocks::*;
use coalesce::*;
use compose::*;
use model::*;
use output::*;
use parse::*;
use pomodoro::*;
use reconcile::*;
use references::*;
use relations::*;
use retry::*;
use structure::*;
use sync::*;

pub(crate) use super::markdown::{
    after_list_marker, leading_indentation_width,
};
pub(crate) use super::task_dependencies;
pub(crate) use blocks::title_for_mint;
pub(crate) use compose::{
    grouping_eligible_note, grouping_eligible_relative_note,
    task_group_classification,
};
pub(crate) use model::{TaskStatusDefinition, TaskStatusType, TasksSettings};
pub(crate) use output::SyncError;
pub(crate) use parse::{
    archived_markdown_files, markdown_files, task_metadata, trailing_block_id,
};
pub(crate) use pomodoro::logical_lines;
pub(crate) use reconcile::{
    is_cancel_log_line, rebuild_child_line, set_task_fields,
};
pub(crate) use references::nearest_parent_list_item;
#[cfg(test)]
pub(crate) use settings::test_settings_read_count;
pub(crate) use settings::{
    clear_request_settings_cache, parse_tasks_settings, read_tasks_settings,
    validate_blocked_status,
};

/// Vault-relative path of the Obsidian Tasks plugin settings file.
pub(crate) fn tasks_settings_relative_path() -> &'static Path {
    Path::new(TASKS_SETTINGS)
}
pub(crate) use structure::{fenced_lines, joinable_entry};
pub(crate) use sync::{canonical_daily_date, daily_anchor_date};
// Shared completion-engine surface: the scoped ledger retirement and
// dependent recovery in `task_complete` build on these.
pub(crate) use model::{
    BlockedLinkAction, DeduplicatedCompletedReference, EmptyPomodoroPlan,
    FileScan, LinkBullet, LinkOccurrence, MovedCompletedReference,
    PomodoroEntry, PomodoroModel, RawReference, RemovedBlockedReference,
    RemovedEmptyPomodoro, ResolvedReference, SettledEvent,
    StruckCompletedReference, StructuralPlan, TaskLine,
    TookRetirementDestination, TookRetirementOverride,
};

/// Build the same explicit and project-resident dependency graph used by
/// reconcile, directly from an in-memory note snapshot. Merge planning uses
/// this pure adapter to validate the graph after a complete batch of edge
/// replacements without loading configuration or reading the filesystem.
pub(crate) fn merge_dependency_edges(
    notes: &BTreeMap<PathBuf, String>,
    settings: &TasksSettings,
) -> BTreeMap<(PathBuf, String), BTreeSet<(PathBuf, String)>> {
    let files = notes
        .iter()
        .map(|(relative_path, contents)| FileScan {
            path: relative_path.clone(),
            relative_path: relative_path.clone(),
            contents: contents.clone(),
            tasks: parse_tasks(contents, settings),
        })
        .collect::<Vec<_>>();
    let note_index = NoteIndex::from_paths(
        files.iter().map(|file| file.relative_path.clone()),
    );
    let contexts = files
        .iter()
        .map(super::project_dependencies::ProjectContext::for_note)
        .collect::<Vec<_>>();
    let reasons = vec![
        super::project_dependencies::ProjectBlockReasons::default(
        );
        files.len()
    ];
    let project_tree = super::project_dependencies::ProjectTree::build(
        &files,
        &contexts,
        &reasons,
        &note_index,
    );
    let task_blocks = parse::task_blocks(&files);
    references::dependency_edges(
        &files,
        &note_index,
        &task_blocks,
        &project_tree,
    )
}
pub(crate) use parse::{parse_tasks, parse_tasks_indexed};
#[cfg(test)]
pub(crate) fn reconcile_for_scanner_isolation(contents: &str) -> String {
    let settings = tests::test_settings();
    let relative_path = PathBuf::from("daily/2026-11-02.md");
    let mut files = vec![FileScan {
        path: PathBuf::from("scanner-isolation-vault/daily/2026-11-02.md"),
        relative_path: relative_path.clone(),
        contents: contents.to_string(),
        tasks: parse_tasks(contents, &settings),
    }];
    let note_index = NoteIndex::from_paths([relative_path]);
    let contexts = files
        .iter()
        .map(super::project_dependencies::ProjectContext::for_note)
        .collect::<Vec<_>>();
    let reasons = vec![
        super::project_dependencies::ProjectBlockReasons::default(
        );
        files.len()
    ];
    let project_tree = super::project_dependencies::ProjectTree::build(
        &files,
        &contexts,
        &reasons,
        &note_index,
    );
    let mut inputs = Vec::new();
    reconcile::reconcile_dependencies(
        Path::new("scanner-isolation-vault"),
        &mut files,
        &note_index,
        &project_tree,
        &settings,
        None,
        &mut inputs,
    )
    .expect("scanner isolation reconcile");
    files.remove(0).contents
}

/// Run the production Depends-On, BLOCKS, and LINKED FROM reconciliation
/// planners over an in-memory note set for task-merge invariants.
#[cfg(test)]
pub(crate) fn reconcile_merge_snapshot_for_tests(
    notes: &BTreeMap<PathBuf, String>,
    settings: &TasksSettings,
) -> BTreeMap<PathBuf, String> {
    let vault = Path::new("/task-merge-test-vault");
    let mut files = notes
        .iter()
        .map(|(relative_path, contents)| FileScan {
            path: vault.join(relative_path),
            relative_path: relative_path.clone(),
            contents: contents.clone(),
            tasks: parse_tasks(contents, settings),
        })
        .collect::<Vec<_>>();
    let note_index = NoteIndex::from_paths(
        files.iter().map(|file| file.relative_path.clone()),
    );
    let contexts = files
        .iter()
        .map(super::project_dependencies::ProjectContext::for_note)
        .collect::<Vec<_>>();
    let reasons = vec![
        super::project_dependencies::ProjectBlockReasons::default(
        );
        files.len()
    ];
    let project_tree = super::project_dependencies::ProjectTree::build(
        &files,
        &contexts,
        &reasons,
        &note_index,
    );
    let mut inputs = Vec::new();
    let dependencies = reconcile_dependencies(
        vault,
        &mut files,
        &note_index,
        &project_tree,
        settings,
        None,
        &mut inputs,
    )
    .expect("merge snapshot reconcile");
    for file_index in &dependencies.touched_files {
        let file = &mut files[*file_index];
        file.tasks = parse_tasks(&file.contents, settings);
    }
    let empty = BTreeSet::new();
    let mut reservations =
        crate::native::collect_done::BlockIdReservations::from_notes(
            notes
                .iter()
                .map(|(path, text)| (path.as_path(), text.as_str())),
        );
    let blocks = reconcile_blocks_lines(
        &mut files,
        &mut reservations,
        &note_index,
        settings,
        &dependencies.explicit_edges,
        &dependencies.uncertain_dependents,
        None,
        &empty,
        true,
    )
    .expect("blocks projection");
    for file_index in &blocks.touched_files {
        let file = &mut files[*file_index];
        file.tasks = parse_tasks(&file.contents, settings);
    }
    reconcile_relation_lines(
        &mut files,
        &mut reservations,
        &note_index,
        &[],
        settings,
        None,
        &empty,
        &dependencies.uncertain_dependents,
        true,
        true,
    )
    .expect("relations projection");
    files
        .into_iter()
        .map(|file| (file.relative_path, file.contents))
        .collect()
}
#[cfg(test)]
pub(crate) use pomodoro::plan_empty_pomodoro_removals;
pub(crate) use pomodoro::{
    apply_empty_pomodoro_plan, plan_empty_pomodoro_removals_with_options,
    scan_pomodoros,
};
pub(crate) use settle::plan_settle;
#[cfg(test)]
pub(crate) use structure::apply_blocked_consumption;
pub(crate) use structure::{
    apply_blocked_consumption_with_options, apply_structural_plan,
    kept_notes_display_text, plan_structural_changes,
    plan_structural_changes_with_override, BlockedConsumptionOptions,
};
pub(crate) use sync::{task_dependency_states, TaskDependencyState};
