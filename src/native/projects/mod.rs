use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsString,
    fs, io, iter,
    path::{Path, PathBuf},
};

use chrono::NaiveDate;
use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};

use super::{
    env as bob_env, is_always_excluded_note_directory_name,
    style::{display_width, pad_right, Styler},
};

const COMMAND_NAME: &str = "bob projects";
const PLACEHOLDER_CRITERIA: &str =
    "<short_project_completion_criteria_goes_here>";
const PROJECT_TASK_SHAPE: &str =
    "- [ ] #task #prj <completion criteria> #hide ^prj";
const HIDE_TAG: &str = "#hide";
const PROJECT_TASK_TAG: &str = "#prj";
const PROJECT_BLOCKED_TAG: &str = "#prj_is_blocked";
pub(crate) const SUBPROJECTS_MARKER_PREFIX: &str = "🧩 **Sub-projects:**";
pub(crate) const SUBPROJECT_FUTURE_SCHEDULE_MARKER: &str = "🗓️";
pub(crate) const SUBPROJECT_DONE_MARKER: &str = "✅";
pub(crate) const SUBPROJECT_CANCELED_MARKER: &str = "❌";

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let mut command = build_cli();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };

    match matches.subcommand() {
        Some(("cancel", sub_matches)) => gesture::run_cancel(sub_matches),
        Some(("list", sub_matches)) => run_list(sub_matches),
        Some(("reopen", sub_matches)) => gesture::run_reopen(sub_matches),
        Some(("sync", sub_matches)) => run_sync(sub_matches),
        Some((name, _)) => {
            eprintln!("{COMMAND_NAME}: unknown subcommand: {name}");
            2
        }
        None => 2,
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
        .about("Manage project notes via their ^prj tasks")
        .long_about(
            "Manage Bob project notes through the completion-criteria task \
anchored with ^prj.\n\n\
The list subcommand is read-only: it scans project notes, validates leftover \
scheduled: YYYY-MM-DD frontmatter and inline [scheduled:: YYYY-MM-DD] on \
^prj, counts open #task items, counts open non-hidden tasks, and shows the \
current ^prj state. The sync subcommand updates project lifecycles, inserts a \
blank line between the property card and a flush ^prj task, hoists leftover \
frontmatter scheduled onto ^prj, propagates that date onto ordinary tasks, \
and repairs the generated ## Projects catalog in one guarded transaction. \
The cancel subcommand cancels a project's ^prj and takes its open work with \
it; reopen brings that work back. Both run the sync pipeline as one guarded \
transaction with a `--dry-run` preview.",
        )
        .after_help(
            "Examples:\n  bob projects list\n  bob projects sync --dry-run\n  bob projects sync -b ~/bob\n  bob projects cancel sase_blog_drafts --dry-run\n  bob projects reopen sase_blog_drafts",
        )
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(cancel_command())
        .subcommand(list_command())
        .subcommand(reopen_command())
        .subcommand(sync_command())
}

fn cancel_command() -> ClapCommand {
    ClapCommand::new("cancel")
        .about("Cancel a project and its open work with it")
        .long_about(
            "Cancel a project's ^prj task and every open task in its note \
and its open sub-projects in the same gesture, each logging a pristine \
`📁 project canceled` Cancel Log entry. The command edits the ^prj line \
(`[-]` with `[cancelled::]` and its `[closed_at::]` minute from the run \
stamp, which every cascaded row shares, plus the `-r` reason in the \
^prj's own Cancel Log when given), then runs the projects sync \
pipeline — cascade, restore invariant, lifecycle flips, generated \
catalogs — as one guarded transaction with one scoped commit \
`projects: cancel P with N tasks`. A refusal (a malformed or duplicate \
^prj, a missing ^prj, cycles, depth over 16, an ambiguous parent, or a \
recurring root) writes nothing and exits 1; an already-canceled ^prj is \
a no-op with exit 0. `--dry-run` plans the identical pipeline and prints \
the authoritative preview with no writes. `-o/--offline` skips the \
vault-git pre- and post-sync for plugin settles; it still takes the \
lock, requires a Git worktree, and commits locally.",
        )
        .after_help(
            "Examples:\n  bob projects cancel sase_blog_drafts --dry-run\n  bob projects cancel sase_blog_drafts -r \"Superseded\"\n  bob projects cancel sub/kid -o -f json",
        )
        .arg(project_arg())
        .arg(bob_dir_arg())
        .arg(dry_run_arg())
        .arg(format_arg())
        .arg(offline_arg())
        .arg(reason_arg())
}

fn reopen_command() -> ClapCommand {
    ClapCommand::new("reopen")
        .about("Reopen a project and restore its cascaded work")
        .long_about(
            "Reopen a project's ^prj task and restore the tasks its cancel \
took with it, with no Bob log left behind unless a task has since been \
given its own reason. The command opens the ^prj line (stripping \
`[cancelled::]` / `[completion::]` with their `[closed_at::]` minute and \
deriving its Blocked state), then \
runs the projects sync pipeline — restore invariant, lifecycle flips, \
generated catalogs — as one guarded transaction with one scoped commit \
`projects: reopen P, restoring N tasks`. An already-open ^prj is a no-op \
with exit 0; reopening from Done is allowed. `--dry-run` plans the \
identical pipeline and prints the authoritative preview with no writes. \
`-o/--offline` skips the vault-git pre- and post-sync for plugin settles; \
it still takes the lock, requires a Git worktree, and commits locally.\n\n\
Reopening a ^prj task that carries #agent makes its agent request live \
again. When it still has TODOs, a real run writes nothing until \
`--agent-todos` gets the digest that `--dry-run` or the refusal prints. The \
tasks it restores are never asked about.",
        )
        .after_help(
            "Examples:\n  bob projects reopen sase_blog_drafts --dry-run\n  bob projects reopen sase_blog_drafts -o -f json",
        )
        .arg(project_arg())
        .arg(crate::native::task_todos::confirm::digest_arg())
        .arg(bob_dir_arg())
        .arg(dry_run_arg())
        .arg(format_arg())
        .arg(offline_arg())
}

fn project_arg() -> Arg {
    Arg::new("project")
        .value_name("PROJECT")
        .value_parser(OsStringValueParser::new())
        .help("Project note: a vault-relative path or a unique note stem")
}

fn reason_arg() -> Arg {
    Arg::new("reason")
        .long("reason")
        .short('r')
        .value_name("REASON")
        .help("Cancel reason recorded in the ^prj task's own Cancel Log")
}

fn list_command() -> ClapCommand {
    ClapCommand::new("list")
        .about("List project notes and ^prj task state")
        .long_about(
            "List project notes, their lifecycle tasks, direct sub-projects, and \
            the health of each generated Projects catalog. The human table remains \
            the default; --format json prints the versioned report used by \
            Bob Ledger Tools. A missing or stale catalog is reported as a warning \
            and can be repaired with `bob projects sync`; a damaged catalog is an \
            error because it cannot be read or safely repaired.",
        )
        .after_help(
            "Examples:\n  bob projects list\n  bob projects list -f json\n  bob projects list --bob-dir ~/bob\n  bob projects list -b /tmp/bob-vault -f json",
        )
        .arg(bob_dir_arg())
        .arg(format_arg())
}

fn sync_command() -> ClapCommand {
    ClapCommand::new("sync")
        .about("Sync project lifecycles and sub-project catalogs")
        .long_about(
            "Sync Bob project notes from the completion-criteria task anchored \
with ^prj and repair the generated ## Projects catalog in every area or \
project with direct child projects.\n\n\
A checked ^prj task sets frontmatter status to done. Canceling a project's \
^prj cancels every open task in its note and its open sub-projects in the \
same gesture, each logging a pristine `📁 project canceled` Cancel Log entry; \
reopening the ^prj restores those tasks exactly as they were, with no Bob log \
left behind, unless you have since given a task your own reason. A hand-rescued \
child stays open (its residue entry is cleared), and a refused tree keeps its \
pending status with a `project_cancel_refused` warning and exits 1 so the \
cascade retries after the fix. Active projects with no non-hidden open tasks \
and no open sub-projects have the #hide tag removed from their open ^prj task \
so it surfaces in dash.md's Tasks section; projects with non-hidden open tasks \
or open sub-projects get #hide added back. When the first line after the \
closing frontmatter fence is the ^prj task, sync inserts one blank line \
between them (already-spaced notes and notes with other content there stay \
untouched). Leftover scheduled: YYYY-MM-DD \
frontmatter is hoisted onto ^prj as [scheduled:: YYYY-MM-DD] and the key is \
deleted when ^prj is open (frontmatter wins when both exist). Terminal projects \
are skipped silently. A missing ^prj leaves the key in place with the 'cannot \
hoist leftover scheduled onto ^prj' warning; malformed or duplicate ^prj tasks \
are project issues and make sync exit 1. When ^prj has a valid inline date, it \
overrides the normal surfacing rule: every open ordinary task receives a matching \
[scheduled:: YYYY-MM-DD] field unless it already has a valid equal or later \
schedule, and ordinary-task #hide tags are removed. Future dates keep exactly \
one #hide on ^prj; today and past dates preserve ^prj visibility unless it is the \
note's only task. Run `bob task reconcile` afterward to reconcile derived [?] \
Blocked markers. Invalid dates are reported and that file is left untouched.\n\n\
Hosts and membership: a host is any area or project note with at least one \
direct child project; the child scalar parent: resolves by exact path, then \
unique basename. Rows are open A-Z, then newest-first Closed. Warning children \
keep an otherwise empty parent hidden. A damaged [!projects] region refuses \
that host with projects_catalog_damaged and is never rewritten. A real run \
takes the shared vault lock, pre-syncs, installs one combined postimage per \
changed note, and makes one scoped commit `projects: sync lifecycles and \
catalogs (N notes)`; `--dry-run` prints lifecycle and catalog events plus one \
colored unified diff per changed path and changes nothing. `-o/--offline` \
skips the vault-git pre- and post-sync for plugin settles; it still takes the \
lock, requires a Git worktree, and commits locally.",
        )
        .after_help(
            "Examples:\n  bob projects sync --dry-run\n  bob projects sync -d -b ~/bob\n  bob projects sync -f json\n  bob projects sync -o -f json\n\nSee docs/projects.md for the catalog contract.",
        )
        .arg(bob_dir_arg())
        .arg(dry_run_arg())
        .arg(format_arg())
        .arg(offline_arg())
}

fn bob_dir_arg() -> Arg {
    Arg::new("bob-dir")
        .long("bob-dir")
        .short('b')
        .value_name("DIR")
        .value_parser(OsStringValueParser::new())
        .help("Bob vault root; defaults to BOB_DIR or ~/bob")
}

fn dry_run_arg() -> Arg {
    Arg::new("dry-run")
        .long("dry-run")
        .short('d')
        .action(ArgAction::SetTrue)
        .help("Preview changes without writing files")
}

fn format_arg() -> Arg {
    Arg::new("format")
        .long("format")
        .short('f')
        .value_name("FORMAT")
        .value_parser(["human", "json"])
        .default_value("human")
        .help("Output format: human or json")
}

fn offline_arg() -> Arg {
    Arg::new("offline")
        .long("offline")
        .short('o')
        .action(ArgAction::SetTrue)
        .help("Skip the vault-git pre- and post-sync; commit locally only")
}

fn run_list(matches: &ArgMatches) -> i32 {
    let bob_dir = bob_dir_from_matches(matches);

    // One directory walk reads each Markdown file once for both the
    // project report and the typed notes (dedupe-tasks).
    let (mut report, typed_notes, note_contents) =
        scan_projects_and_typed_notes(&bob_dir);
    let today = projects_list_today(&bob_dir);
    let mut typed_paths = HashSet::new();
    for note in &typed_notes {
        typed_paths.insert(PathBuf::from(&note.path));
    }
    let link_resolver =
        crate::native::vault_links::VaultLinkResolver::new(bob_dir.clone());
    let note_index = link_resolver.note_index();
    facts::add_parked_tasks(
        &mut report.projects,
        &report.parked,
        note_index,
        today,
    );
    let catalogs = catalog::plan_catalogs(&note_contents, note_index, today);

    let mut details = BTreeMap::new();
    let mut parents = BTreeMap::new();
    let mut children = BTreeMap::new();
    for project in &report.projects {
        if let Some(contents) = note_contents.get(&project.relative_path) {
            details.insert(
                project.relative_path.clone(),
                catalog::child_info(
                    &project.relative_path,
                    contents,
                    project,
                    note_index,
                    today,
                ),
            );
        }
        let parent = project
            .parent_target
            .as_deref()
            .and_then(|target| {
                note_index.resolve(Some(&project.relative_path), target)
            })
            .filter(|path| typed_paths.contains(path))
            .map(|path| display_slash(&path));
        parents.insert(project.relative_path.clone(), parent);
        let descendants = catalogs
            .host(&project.relative_path)
            .map(|host| {
                host.rows
                    .iter()
                    .map(|row| display_slash(&row.path))
                    .collect()
            })
            .unwrap_or_default();
        children.insert(project.relative_path.clone(), descendants);
    }

    let day_file = crate::native::pomodoro::day_file_for(&bob_dir);
    let absolute_day_file = if day_file.is_absolute() {
        day_file.clone()
    } else {
        bob_dir.join(&day_file)
    };
    let daily_relative = absolute_day_file
        .strip_prefix(&bob_dir)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| day_file.clone());
    let today_tasks =
        fs::read_to_string(&absolute_day_file).ok().map(|contents| {
            crate::native::plan_budget::today::today_tasks(
                &bob_dir,
                &daily_relative.to_string_lossy(),
                &contents,
            )
            .tasks
        });
    let parked_for: HashMap<String, String> = report
        .parked
        .iter()
        .filter_map(|note| {
            let owner = note.owner(note_index)?;
            Some((display_slash(&note.relative_path), display_slash(&owner)))
        })
        .collect();
    let today_counts = today_tasks.map(|tasks| {
        let mut counts = HashMap::new();
        for task in tasks {
            let path = parked_for.get(&task.path).unwrap_or(&task.path);
            *counts.entry(path.clone()).or_insert(0usize) += 1;
        }
        counts
    });

    let styler = Styler::detect();
    let catalogs_needing_repair = catalogs
        .hosts
        .iter()
        .filter(|catalog| catalog.state != catalog::CatalogState::Current)
        .count();
    let json_format = matches
        .get_one::<String>("format")
        .is_some_and(|format| format == "json");
    if json_format {
        let rows = report
            .projects
            .iter()
            .map(|project| {
                let path = &project.relative_path;
                output::ProjectListRow {
                    project,
                    detail: details.get(path),
                    parent: parents.get(path).cloned().flatten(),
                    children: children.get(path).cloned().unwrap_or_default(),
                    today: today_counts.as_ref().map(|counts| {
                        counts.get(&display_slash(path)).copied().unwrap_or(0)
                    }),
                    contract_issues: note_contents
                        .get(path)
                        .map(|contents| {
                            crate::native::props::contract::issues::from_contents(
                                contents,
                            )
                        })
                        .unwrap_or_default(),
                }
            })
            .collect::<Vec<_>>();
        let payload =
            output::project_list_json(today, &rows, &catalogs, &report.issues);
        println!("{}", payload);
    } else {
        print_project_list(&report.projects, catalogs_needing_repair, &styler);
    }

    for issue in &report.issues {
        eprintln!("{COMMAND_NAME}: {}", issue.display());
    }
    for host in catalogs
        .hosts
        .iter()
        .filter(|host| host.state == catalog::CatalogState::Damaged)
    {
        for issue in &host.issues {
            eprintln!("{COMMAND_NAME}: {}", issue.message);
        }
    }

    if report.issues.is_empty()
        && !catalogs
            .hosts
            .iter()
            .any(|host| host.state == catalog::CatalogState::Damaged)
    {
        0
    } else {
        1
    }
}

fn projects_list_today(bob_dir: &Path) -> NaiveDate {
    let day_file = crate::native::pomodoro::day_file_for(bob_dir);
    day_file
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(crate::native::pomodoro::parse_day_file_date)
        .unwrap_or_else(|| bob_env::current_datetime().date())
}

fn display_slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn run_sync(matches: &ArgMatches) -> i32 {
    let bob_dir = bob_dir_from_matches(matches);
    let dry_run = matches.get_flag("dry-run");
    let json_mode =
        matches.get_one::<String>("format").map(String::as_str) == Some("json");
    let offline = matches.get_flag("offline");

    if dry_run {
        let report = sync_engine::dry_run(&bob_dir);
        if json_mode {
            println!("{}", report.to_json());
            for issue in &report.issues {
                eprintln!("{COMMAND_NAME}: {}", issue.display());
            }
        } else {
            sync_engine::print_human(&report);
            for issue in &report.issues {
                eprintln!("{COMMAND_NAME}: {}", issue.display());
            }
        }
        return report.exit_code();
    }

    let report = if offline {
        sync_engine::run_offline(&bob_dir, json_mode)
    } else {
        sync_engine::run_standalone(&bob_dir, json_mode)
    };
    if json_mode {
        println!("{}", report.to_json());
        for issue in &report.issues {
            eprintln!("{COMMAND_NAME}: {}", issue.display());
        }
        return report.exit_code();
    }
    sync_engine::print_human(&report);
    for issue in &report.issues {
        eprintln!("{COMMAND_NAME}: {}", issue.display());
    }
    report.exit_code()
}

fn bob_dir_from_matches(matches: &ArgMatches) -> PathBuf {
    matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir)
}

pub(crate) mod catalog;
mod catalog_rows;
mod gesture;
pub(crate) use catalog::{
    plan_parent_catalog_for_child, CatalogState, ParentCatalogFailure,
};
pub(crate) use catalog_rows::{
    glyph_prefix_len, parse_catalog, parse_row, CatalogRead, CatalogRowState,
    BLOCKED_GLYPH, CANCELED_GLYPH, DONE_GLYPH, SCHEDULED_GLYPH, WARNING_GLYPH,
};

/// Count open direct child projects in the generated `## Projects` catalog.
/// `None` means the owned catalog region is damaged and its count is unknown.
pub(crate) fn catalog_open_subproject_count(contents: &str) -> Option<usize> {
    match parse_catalog(contents) {
        CatalogRead::Absent => Some(0),
        CatalogRead::Damaged(_) => None,
        CatalogRead::Rows(rows) => {
            Some(rows.iter().filter(|row| row.state.is_open()).count())
        }
    }
}
pub(crate) mod edits;
mod facts;
mod model;
mod output;
mod scan;
mod surface;
mod sync;
pub(crate) mod sync_engine;
mod tags;
#[cfg(test)]
mod tests;

use edits::*;
use model::*;
use output::*;
use scan::*;
use sync::*;
use tags::*;

pub(crate) use model::{
    Frontmatter, ProjectStatus, SubprojectDisplay, SubprojectState,
    WikilinkRef, WikilinkSpan,
};
#[allow(unused_imports)]
// Added now for the album parser and registry phases.
pub(crate) use scan::{
    frontmatter_has_type, frontmatter_is_album, frontmatter_is_legacy_record,
    frontmatter_is_record, frontmatter_top_level_value,
};
pub(crate) use scan::{
    frontmatter_is_area, frontmatter_is_idea_note, frontmatter_is_notebook,
    frontmatter_is_project, frontmatter_is_prose, frontmatter_scalar,
    frontmatter_type_names, frontmatter_value, is_excluded_directory,
    is_markdown_file, is_prose_type_name, list_item_content, open_task_count,
    parse_frontmatter, parse_offclock_types, project_is_finished,
    project_name_aliases, sase_project, task_hide_owner, trim_yaml_scalar,
    walk_typed_notes, wikilink_path_target, wikilink_spans_in_line,
    FrontmatterScalar, OffclockTypesParsed,
};
pub(crate) use surface::{project_surface, project_surfaces, ProjectSurface};
pub(crate) use sync::{
    display_for_wikilink, subproject_displays_in_marker_line,
};
pub(crate) use tags::{
    contains_tag, contains_task_tag, has_trailing_prj_anchor,
};
