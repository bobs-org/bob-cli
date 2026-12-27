use std::{
    collections::HashMap,
    ffi::OsString,
    fs, io, iter,
    path::{Path, PathBuf},
};

use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde::Serialize;
use serde_json::json;

use super::{
    capture, env as bob_env,
    notebooks::snapshot::{LiteKind, VaultSnapshot},
    projects::{
        frontmatter_is_area, frontmatter_is_notebook, frontmatter_is_project,
        frontmatter_is_prose, frontmatter_value, is_markdown_file,
        parse_frontmatter, project_name_aliases, sase_project,
        wikilink_path_target, ProjectStatus,
    },
    records::{context::RecordContext, RecordCatalog},
    style::{display_width, pad_right, Styler},
    task_complete::successors::is_inbox_note,
    vault_links::NoteIndex,
};

mod home_roles;

#[cfg(test)]
pub(crate) use home_roles::fixture as home_scope_fixture;
pub(crate) use home_roles::{home_breadcrumb, HomeNoteKind, HomeRole};

const COMMAND_NAME: &str = "bob capture-targets";

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let mut command = build_cli();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };

    let output_format = OutputFormat::from_matches(&matches);
    let verbose = matches.get_flag("verbose");
    let bob_dir = bob_dir_from_matches(&matches);
    let report = scan_capture_targets_with_notebooks(&bob_dir);

    if report.issues.is_empty() {
        print_success(&report.result(&bob_dir), output_format);
        if verbose {
            for warning in &report.warnings {
                eprintln!("{COMMAND_NAME}: {}", warning.display());
            }
        }
        return 0;
    }

    print_scan_error(&report, &bob_dir, output_format, verbose);
    1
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
        .about(
            "List capture routes for inbox, area, project, notebook, and record notes",
        )
        .long_about(
            "List the routable Bob notes that capture pickers can offer.\n\n\
The command reads top-level area and non-terminal project notes, opt-in \
notebook notes, plus album record folders. It always pins mac_inbox \
first as the default task-capture target. It is read-only.",
        )
        .after_help(
            "Examples:\n  bob capture-targets --format json\n  bob capture-targets\n  bob capture-targets -f json\n  bob capture-targets -b ~/bob",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(verbose_arg())
}

fn bob_dir_arg() -> Arg {
    Arg::new("bob-dir")
        .long("bob-dir")
        .short('b')
        .value_name("DIR")
        .value_parser(OsStringValueParser::new())
        .help("Bob vault root; defaults to BOB_DIR or ~/bob")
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

fn help_arg() -> Arg {
    Arg::new("help")
        .long("help")
        .short('h')
        .action(ArgAction::Help)
        .help("Show help")
}

fn verbose_arg() -> Arg {
    Arg::new("verbose")
        .long("verbose")
        .short('v')
        .action(ArgAction::SetTrue)
        .help("Print skipped non-routable note warnings to stderr")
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

fn bob_dir_from_matches(matches: &ArgMatches) -> PathBuf {
    matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CaptureTargetsReport {
    pub(crate) targets: Vec<CaptureTarget>,
    pub(crate) warnings: Vec<ScanNote>,
    pub(crate) issues: Vec<ScanNote>,
    /// Alias problems recorded structurally (also still in `warnings`);
    /// doctor reads this instead of matching on message text.
    pub(crate) alias_warnings: Vec<ScanNote>,
}

impl CaptureTargetsReport {
    fn result(&self, bob_dir: &Path) -> CaptureTargetsResult {
        CaptureTargetsResult {
            ok: true,
            bob_dir: bob_dir.display().to_string(),
            count: self.targets.len(),
            targets: self.targets.clone(),
        }
    }

    pub(crate) fn issue_summary(&self) -> String {
        self.issues
            .iter()
            .map(ScanNote::display)
            .collect::<Vec<_>>()
            .join("; ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScanNote {
    relative_path: PathBuf,
    message: String,
}

impl ScanNote {
    fn path(
        relative_path: impl Into<PathBuf>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            relative_path: relative_path.into(),
            message: message.into(),
        }
    }

    pub(crate) fn display(&self) -> String {
        format!("{}: {}", display_path(&self.relative_path), self.message)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct CaptureTargetsResult {
    ok: bool,
    bob_dir: String,
    count: usize,
    targets: Vec<CaptureTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct CaptureTarget {
    pub(crate) route: String,
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) kind: CaptureTargetKind,
    pub(crate) is_default: bool,
    /// Whether this route is one of the vault's inbox destinations.
    pub(crate) is_inbox: bool,
    pub(crate) status: Option<String>,
    pub(crate) relative_path: String,
    pub(crate) project_name_aliases: Vec<String>,
    /// Album record noun, present only on album-backed record rows.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub(crate) record_type: Option<String>,
    /// Album emoji, present only on album-backed record rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) emoji: Option<String>,
    /// Indexed note count, present only on album-backed record rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) count: Option<usize>,
    /// Notebook title, present only on notebook rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) title: Option<String>,
    /// Notebook summary, present only on notebook rows with a summary.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) summary: Option<String>,
    /// Notebook owner route, present only on notebook rows with an owner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) owner: Option<String>,
    /// Notebook breadcrumb (owner through title), present only on rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) breadcrumb: Option<Vec<String>>,
    /// The target note's own frontmatter parent route, when present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) parent: Option<String>,
    /// The target note's own `sase_project`, when present. Only a scan
    /// `with_sase_projects` reads it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sase_project: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CaptureTargetKind {
    Inbox,
    Area,
    Project,
    Record,
    Notebook,
}

pub(crate) fn scan_capture_targets(bob_dir: &Path) -> CaptureTargetsReport {
    scan_capture_targets_inner(bob_dir)
}

/// Completion reads the same route inventory without persisting a snapshot
/// cache entry as a side effect.
pub(crate) fn scan_capture_targets_for_completion(
    bob_dir: &Path,
) -> CaptureTargetsReport {
    scan_capture_targets_read_only(bob_dir)
}

/// [`scan_capture_targets`] for read-only callers, such as `bob ref scan`
/// planning: a valid snapshot cache still accelerates the scan, but a miss
/// never persists a cache entry.
pub(crate) fn scan_capture_targets_read_only(
    bob_dir: &Path,
) -> CaptureTargetsReport {
    scan_capture_targets_inner_with_cache_policy(
        bob_dir,
        SnapshotCachePolicy::ReadOnly,
    )
}

/// Opt-in route scan that also offers notebooks as capture destinations.
/// The base [`scan_capture_targets`] stays task-only; only `bob
/// capture-targets` and route completion use this scanner. Notebook rows
/// sort after projects (before record folders) and carry `kind: notebook`
/// plus `title`, `summary`, `owner`, and `breadcrumb`. Every row says which
/// `sase_project` its note names.
pub(crate) fn scan_capture_targets_with_notebooks(
    bob_dir: &Path,
) -> CaptureTargetsReport {
    scan_completion_route_inventory_inner(
        bob_dir,
        SnapshotCachePolicy::Writable,
        CompletionInventoryOptions {
            with_sase_projects: true,
            ..CompletionInventoryOptions::default()
        },
    )
    .report
}

/// Completion reads the notebook-inclusive route inventory without
/// persisting a snapshot cache entry as a side effect.
pub(crate) fn scan_capture_targets_with_notebooks_for_completion(
    bob_dir: &Path,
) -> CaptureTargetsReport {
    scan_capture_targets_with_notebooks_inner(
        bob_dir,
        SnapshotCachePolicy::ReadOnly,
    )
}

/// One root prose note offered only on scoped route completion. Prose
/// never appears in `capture-targets` JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProseRouteTarget {
    pub(crate) route: String,
    pub(crate) label: String,
}

/// The warm completion scan: capture-targets rows plus root prose notes
/// and task-home facts taken from the same already-loaded snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CompletionRouteInventory {
    pub(crate) report: CaptureTargetsReport,
    pub(crate) prose: Vec<ProseRouteTarget>,
    /// Task-home facts keyed by row route, filled only `with_homes`. Rows
    /// absent here are not task homes: records, notebooks, the vault root
    /// `root.md`, and a default inbox row with no area or project note.
    pub(crate) homes: HashMap<String, HomeRowFacts>,
}

/// What a scoped completion scan computes beyond the capture-targets rows.
/// Every pass is opt-in so unscoped and album/notebook menus keep the plain
/// scan's cost.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CompletionInventoryOptions {
    /// Root prose notes, for a prose scope.
    pub(crate) with_prose: bool,
    /// Per-row note type and summary, for task-home scopes.
    pub(crate) with_homes: bool,
    /// Snapshot-backed leaf/root roles, for leaf, root, and project scopes.
    /// Implies `with_homes`.
    pub(crate) with_roles: bool,
    /// Per-row `sase_project`, for `bob capture-targets`. No menu shows it.
    pub(crate) with_sase_projects: bool,
}

/// Scoped-menu facts for one area or project capture row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HomeRowFacts {
    pub(crate) note: HomeNoteKind,
    /// The note's frontmatter `summary:`, trimmed to one line.
    pub(crate) summary: Option<String>,
    /// Present only when the scan ran `with_roles`.
    pub(crate) role: Option<HomeRole>,
}

/// Completion reads albums, notebooks, and the opt-in passes in `options`
/// from one snapshot. Only a prose scope pays for the prose pass and only
/// a leaf, root, or project scope pays for the role pass.
pub(crate) fn scan_completion_route_inventory(
    bob_dir: &Path,
    options: CompletionInventoryOptions,
) -> CompletionRouteInventory {
    scan_completion_route_inventory_inner(
        bob_dir,
        SnapshotCachePolicy::ReadOnly,
        options,
    )
}

fn scan_capture_targets_with_notebooks_inner(
    bob_dir: &Path,
    cache_policy: SnapshotCachePolicy,
) -> CaptureTargetsReport {
    scan_completion_route_inventory_inner(
        bob_dir,
        cache_policy,
        CompletionInventoryOptions::default(),
    )
    .report
}

fn scan_completion_route_inventory_inner(
    bob_dir: &Path,
    cache_policy: SnapshotCachePolicy,
    options: CompletionInventoryOptions,
) -> CompletionRouteInventory {
    let entries = match read_sorted_root_directory(bob_dir) {
        Ok(entries) => entries,
        Err(error) => {
            return CompletionRouteInventory {
                report: root_directory_error(error),
                prose: Vec::new(),
                homes: HashMap::new(),
            };
        }
    };
    let snapshot = snapshot_for_cache_policy(bob_dir, cache_policy);
    let prose = if options.with_prose {
        collect_prose_route_targets(&snapshot)
    } else {
        Vec::new()
    };
    let context = RecordContext::from_registry(
        super::albums::registry::AlbumRegistry::from_snapshot(
            bob_dir, &snapshot,
        ),
    );
    let index = snapshot.index();
    let (mut report, notebook_routes) = scan_capture_targets_from_snapshot(
        bob_dir, entries, &snapshot, &index, &context,
    );
    if !report.issues.is_empty() {
        return CompletionRouteInventory {
            report,
            prose,
            homes: HashMap::new(),
        };
    }
    let homes = if options.with_homes || options.with_roles {
        collect_home_row_facts(
            &report.targets,
            &snapshot,
            &index,
            options.with_roles,
        )
    } else {
        HashMap::new()
    };
    let notebooks =
        collect_notebook_targets(bob_dir, &snapshot, notebook_routes);
    if !notebooks.is_empty() {
        let insert_at = report
            .targets
            .iter()
            .position(|target| target.kind == CaptureTargetKind::Record)
            .unwrap_or(report.targets.len());
        report.targets.splice(insert_at..insert_at, notebooks);
    }
    if options.with_sase_projects {
        for target in &mut report.targets {
            target.sase_project = snapshot
                .policy_source(Path::new(&target.relative_path))
                .and_then(parse_frontmatter)
                .and_then(|frontmatter| sase_project(&frontmatter));
        }
    }
    CompletionRouteInventory {
        report,
        prose,
        homes,
    }
}

/// Note type, summary, and (optionally) role for every area and project
/// capture row, read from the already-loaded snapshot with no body reads.
/// The exact vault root `root.md` is never a home, whatever its
/// frontmatter says. The default inbox row counts only when its note is an
/// area or open project.
fn collect_home_row_facts(
    targets: &[CaptureTarget],
    snapshot: &VaultSnapshot,
    index: &NoteIndex,
    with_roles: bool,
) -> HashMap<String, HomeRowFacts> {
    let mut classifier = with_roles
        .then(|| home_roles::HomeRoleClassifier::new(snapshot, index));
    let mut homes = HashMap::new();
    for target in targets {
        if super::vault_root::is_vault_root_path(&target.relative_path) {
            continue;
        }
        let relative = Path::new(&target.relative_path);
        let file = snapshot.files.get(relative);
        let note = match target.kind {
            CaptureTargetKind::Area => HomeNoteKind::Area,
            CaptureTargetKind::Project => HomeNoteKind::Project,
            CaptureTargetKind::Inbox => match file.map(|file| file.lite.kind) {
                Some(LiteKind::Area) => HomeNoteKind::Area,
                Some(LiteKind::Project { terminal: false }) => {
                    HomeNoteKind::Project
                }
                _ => continue,
            },
            CaptureTargetKind::Record | CaptureTargetKind::Notebook => {
                continue;
            }
        };
        let summary = file
            .and_then(|file| file.lite.summary_raw.as_deref())
            .and_then(home_roles::summary_line);
        let role = classifier
            .as_mut()
            .map(|classifier| classifier.role(relative, note));
        homes.insert(
            target.route.clone(),
            HomeRowFacts {
                note,
                summary,
                role,
            },
        );
    }
    homes
}

/// Root-file prose and legacy article notes, sorted by route. Subdirectory
/// notes and notes whose stem is not a capture route stay out.
fn collect_prose_route_targets(
    snapshot: &VaultSnapshot,
) -> Vec<ProseRouteTarget> {
    let mut targets = Vec::new();
    for (relative, file) in &snapshot.files {
        if file.lite.kind == LiteKind::Untyped
            || !is_vault_root_relative(relative)
        {
            continue;
        }
        let Some(route) = routable_route_for_root_file(relative) else {
            continue;
        };
        let Some(frontmatter) = parse_frontmatter(&file.header) else {
            continue;
        };
        if !frontmatter_is_prose(&frontmatter) {
            continue;
        }
        targets.push(ProseRouteTarget {
            route: route.clone(),
            label: capture::route_label(&route),
        });
    }
    targets.sort_by(|left, right| left.route.cmp(&right.route));
    targets
}

fn is_vault_root_relative(relative: &Path) -> bool {
    relative
        .parent()
        .is_none_or(|parent| parent.as_os_str().is_empty())
}

/// Root notebook notes as capture targets, sorted by route. Each row keeps
/// the vault-relative filename as `label` and reports the notebook catalog
/// title, summary, owner, and breadcrumb. Notes that fail to read or that
/// the notebook policy does not recognize stay absent.
fn collect_notebook_targets(
    bob_dir: &Path,
    snapshot: &VaultSnapshot,
    mut routes: Vec<String>,
) -> Vec<CaptureTarget> {
    routes.sort();
    routes.dedup();
    let mut targets = Vec::new();
    for route in routes {
        let policy =
            super::capture_notebooks::notebook_policy_for_forced_route_from_snapshot(
                bob_dir, &route, snapshot,
            );
        let Some(info) = policy.get(&route) else {
            continue;
        };
        let label = capture::route_label(&route);
        let parent = snapshot.files.get(Path::new(&label)).and_then(|file| {
            parent_route_from_raw(file.lite.parent_raw.as_deref())
        });
        targets.push(CaptureTarget {
            route: route.clone(),
            name: route.clone(),
            label: label.clone(),
            kind: CaptureTargetKind::Notebook,
            is_default: false,
            is_inbox: false,
            status: None,
            relative_path: label,
            project_name_aliases: Vec::new(),
            record_type: None,
            emoji: None,
            count: None,
            title: Some(info.title.clone()),
            summary: info.summary.clone(),
            owner: info.owner.clone(),
            breadcrumb: Some(info.breadcrumb.clone()),
            parent,
            sase_project: None,
        });
    }
    targets
}

#[derive(Clone, Copy)]
enum SnapshotCachePolicy {
    Writable,
    ReadOnly,
}

fn snapshot_for_cache_policy(
    bob_dir: &Path,
    cache_policy: SnapshotCachePolicy,
) -> VaultSnapshot {
    match cache_policy {
        SnapshotCachePolicy::Writable => VaultSnapshot::load(bob_dir),
        SnapshotCachePolicy::ReadOnly => VaultSnapshot::load_read_only(bob_dir),
    }
}

fn scan_capture_targets_inner(bob_dir: &Path) -> CaptureTargetsReport {
    scan_capture_targets_inner_with_cache_policy(
        bob_dir,
        SnapshotCachePolicy::Writable,
    )
}

fn scan_capture_targets_inner_with_cache_policy(
    bob_dir: &Path,
    cache_policy: SnapshotCachePolicy,
) -> CaptureTargetsReport {
    let entries = match read_sorted_root_directory(bob_dir) {
        Ok(entries) => entries,
        Err(error) => return root_directory_error(error),
    };
    let snapshot = snapshot_for_cache_policy(bob_dir, cache_policy);
    let context = RecordContext::from_registry(
        super::albums::registry::AlbumRegistry::from_snapshot(
            bob_dir, &snapshot,
        ),
    );
    let index = snapshot.index();
    scan_capture_targets_from_snapshot(
        bob_dir, entries, &snapshot, &index, &context,
    )
    .0
}

/// Lean task-bearing route inventory for the `+`, `:`, and `/` pickers
/// (and the `^` lane when it needs it): inbox plus routable areas and
/// non-terminal projects only. Unlike [`scan_capture_targets`], this never
/// builds the album registry or the record catalog, never collects
/// notebook routes, and never opens a record, notebook, or `done/` note.
/// Callers take note bodies from the returned [`VaultSnapshot`] (whose
/// area/project bodies are retained) instead of rereading them, so a warm
/// vault pays no body opens at all. Under the `bob __complete` guard the
/// snapshot write is refused and the load stays in memory, so this one
/// entry point serves both `capture-complete` and shell completion.
pub(crate) fn scan_task_bearing_targets(
    bob_dir: &Path,
) -> (CaptureTargetsReport, VaultSnapshot) {
    scan_task_bearing_targets_inner(bob_dir, SnapshotCachePolicy::Writable)
}

fn scan_task_bearing_targets_inner(
    bob_dir: &Path,
    cache_policy: SnapshotCachePolicy,
) -> (CaptureTargetsReport, VaultSnapshot) {
    let entries = match read_sorted_root_directory(bob_dir) {
        Ok(entries) => entries,
        Err(error) => {
            return (
                root_directory_error(error),
                snapshot_for_cache_policy(bob_dir, cache_policy),
            );
        }
    };
    let snapshot = snapshot_for_cache_policy(bob_dir, cache_policy);
    let index = snapshot.index();
    let mut report = CaptureTargetsReport {
        targets: vec![inbox_target_from_snapshot(&snapshot)],
        warnings: Vec::new(),
        issues: Vec::new(),
        alias_warnings: Vec::new(),
    };
    let mut areas = Vec::new();
    let mut projects = Vec::new();
    for entry in entries {
        scan_task_bearing_root_entry(
            bob_dir,
            entry,
            &snapshot,
            &index,
            &mut report,
            &mut areas,
            &mut projects,
        );
    }
    sort_targets(&mut areas);
    sort_targets(&mut projects);
    report.targets.extend(areas);
    report.targets.extend(projects);
    let conflicts = alias_conflict_warnings(&report.targets);
    report.warnings.extend(conflicts.iter().cloned());
    report.alias_warnings.extend(conflicts);
    (report, snapshot)
}

/// One vault-root entry for the lean inventory: the same eligible-file and
/// routable-route predicates as [`scan_root_entry`], but classification
/// comes from the snapshot alone and notebook routes are ignored, so no
/// album, record, or notebook work ever runs on this path.
fn scan_task_bearing_root_entry(
    root: &Path,
    entry: fs::DirEntry,
    snapshot: &VaultSnapshot,
    index: &NoteIndex,
    report: &mut CaptureTargetsReport,
    areas: &mut Vec<CaptureTarget>,
    projects: &mut Vec<CaptureTarget>,
) {
    let path = entry.path();
    let relative_path = relative_or_original(root, &path);
    let file_type = match entry.file_type() {
        Ok(file_type) => file_type,
        Err(error) => {
            report.issues.push(ScanNote::path(
                relative_path,
                format!("failed to inspect path: {error}"),
            ));
            return;
        }
    };

    if !file_type.is_file() || !is_markdown_file(&path) {
        return;
    }

    let Some(route) = routable_route_for_root_file(&path) else {
        report.warnings.push(ScanNote::path(
            relative_path,
            "skipping non-routable note; file stem must be valid UTF-8, lowercase, and contain only letters, digits, '_' or '-'",
        ));
        return;
    };

    if route == capture::inbox_route() {
        return;
    }

    if let Some(file) = snapshot.files.get(&relative_path) {
        let facts = &file.lite;
        let contents = file.contents.as_deref().unwrap_or(&file.header);
        if facts.has_area {
            push_alias_warnings(
                report,
                &relative_path,
                facts.project_alias_warnings.clone(),
            );
            areas.push(with_parent(
                target_from_route(
                    route,
                    CaptureTargetKind::Area,
                    None,
                    facts.project_name_aliases.clone(),
                ),
                parent_route_from_raw(facts.parent_raw.as_deref()),
                &relative_path,
                contents,
                index,
            ));
            return;
        }
        if !facts.has_project || facts.project_status.is_terminal() {
            return;
        }
        push_alias_warnings(
            report,
            &relative_path,
            facts.project_alias_warnings.clone(),
        );
        projects.push(with_parent(
            target_from_route(
                route,
                CaptureTargetKind::Project,
                Some(facts.project_status.label().to_string()),
                facts.project_name_aliases.clone(),
            ),
            parent_route_from_raw(facts.parent_raw.as_deref()),
            &relative_path,
            contents,
            index,
        ));
        return;
    }

    // A path can appear after the snapshot inventory was collected. Keep the
    // old direct read behavior for that race, and for unreadable paths so the
    // capture-targets diagnostic remains specific to the source file.
    let contents = match fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(error) => {
            report.issues.push(ScanNote::path(
                relative_path,
                format!("failed to read file: {error}"),
            ));
            return;
        }
    };

    // Unreachable in practice: the snapshot classifies every readable
    // root file, so this fallback only serves the narrow race where a path
    // appears after the snapshot inventory was collected.
    let Some(frontmatter) = parse_frontmatter(&contents) else {
        return;
    };

    if frontmatter_is_area(&frontmatter) {
        let (aliases, alias_warnings) = project_name_aliases(&frontmatter);
        push_alias_warnings(report, &relative_path, alias_warnings);
        areas.push(with_parent(
            target_from_route(route, CaptureTargetKind::Area, None, aliases),
            parent_route_from_raw(frontmatter_value(&frontmatter, "parent")),
            &relative_path,
            &contents,
            index,
        ));
        return;
    }

    if !frontmatter_is_project(&frontmatter) {
        return;
    }

    let status =
        ProjectStatus::parse(frontmatter_value(&frontmatter, "status"));
    if status.is_terminal() {
        return;
    }

    let (aliases, alias_warnings) = project_name_aliases(&frontmatter);
    push_alias_warnings(report, &relative_path, alias_warnings);
    projects.push(with_parent(
        target_from_route(
            route,
            CaptureTargetKind::Project,
            Some(status.label().to_string()),
            aliases,
        ),
        parent_route_from_raw(frontmatter_value(&frontmatter, "parent")),
        &relative_path,
        &contents,
        index,
    ));
}

fn root_directory_error(error: io::Error) -> CaptureTargetsReport {
    let mut report = CaptureTargetsReport {
        targets: vec![default_inbox_target()],
        warnings: Vec::new(),
        issues: Vec::new(),
        alias_warnings: Vec::new(),
    };
    report.issues.push(ScanNote::path(
        PathBuf::from("."),
        format!("failed to read directory: {error}"),
    ));
    report
}

fn scan_capture_targets_from_snapshot(
    bob_dir: &Path,
    entries: Vec<fs::DirEntry>,
    snapshot: &VaultSnapshot,
    index: &NoteIndex,
    context: &RecordContext,
) -> (CaptureTargetsReport, Vec<String>) {
    let mut report = CaptureTargetsReport {
        targets: vec![inbox_target_from_snapshot(snapshot)],
        warnings: Vec::new(),
        issues: Vec::new(),
        alias_warnings: Vec::new(),
    };
    let mut areas = Vec::new();
    let mut projects = Vec::new();
    let mut notebook_routes = Vec::new();

    for entry in entries {
        scan_root_entry(
            bob_dir,
            entry,
            snapshot,
            index,
            &mut report,
            &mut areas,
            &mut projects,
            &mut notebook_routes,
        );
    }

    sort_targets(&mut areas);
    sort_targets(&mut projects);
    report.targets.extend(areas);
    report.targets.extend(projects);
    append_record_targets(bob_dir, &mut report, context);
    let conflicts = alias_conflict_warnings(&report.targets);
    report.warnings.extend(conflicts.iter().cloned());
    report.alias_warnings.extend(conflicts);
    (report, notebook_routes)
}

/// Cross-note alias problems: two notes claiming one alias, and an alias
/// equal to another candidate's stem (the stem wins at resolve time).
pub(crate) fn alias_conflict_warnings(
    targets: &[CaptureTarget],
) -> Vec<ScanNote> {
    use std::collections::BTreeMap;

    let mut warnings = Vec::new();
    let mut claimants: BTreeMap<String, Vec<&CaptureTarget>> = BTreeMap::new();
    for target in targets {
        for alias in &target.project_name_aliases {
            claimants
                .entry(alias.to_ascii_lowercase())
                .or_default()
                .push(target);
        }
    }
    for (alias, claimants) in &claimants {
        if claimants.len() > 1 {
            let notes = claimants
                .iter()
                .map(|target| target.label.clone())
                .collect::<Vec<_>>()
                .join(", ");
            warnings.push(ScanNote::path(
                PathBuf::from("."),
                format!(
                    "project_name_aliases '{alias}' is claimed by more than one note ({notes}); the alias is ambiguous"
                ),
            ));
        }
    }
    for target in targets {
        for alias in &target.project_name_aliases {
            let lowered = alias.to_ascii_lowercase();
            if let Some(owner) =
                targets.iter().find(|other| other.route == lowered)
                && owner.route != target.route
            {
                warnings.push(ScanNote::path(
                    PathBuf::from(&target.relative_path),
                    format!(
                        "project_name_aliases '{alias}' is shadowed by the {} stem; the stem wins",
                        owner.route
                    ),
                ));
            }
        }
    }
    warnings
}

fn read_sorted_root_directory(
    directory: &Path,
) -> io::Result<Vec<fs::DirEntry>> {
    let mut entries =
        fs::read_dir(directory)?.collect::<Result<Vec<_>, io::Error>>()?;
    entries.sort_by_key(|entry| entry.path());
    Ok(entries)
}

fn scan_root_entry(
    root: &Path,
    entry: fs::DirEntry,
    snapshot: &VaultSnapshot,
    index: &NoteIndex,
    report: &mut CaptureTargetsReport,
    areas: &mut Vec<CaptureTarget>,
    projects: &mut Vec<CaptureTarget>,
    notebook_routes: &mut Vec<String>,
) {
    let path = entry.path();
    let relative_path = relative_or_original(root, &path);
    let file_type = match entry.file_type() {
        Ok(file_type) => file_type,
        Err(error) => {
            report.issues.push(ScanNote::path(
                relative_path,
                format!("failed to inspect path: {error}"),
            ));
            return;
        }
    };

    if !file_type.is_file() || !is_markdown_file(&path) {
        return;
    }

    let Some(route) = routable_route_for_root_file(&path) else {
        report.warnings.push(ScanNote::path(
            relative_path,
            "skipping non-routable note; file stem must be valid UTF-8, lowercase, and contain only letters, digits, '_' or '-'",
        ));
        return;
    };

    if route == capture::inbox_route() {
        return;
    }

    if let Some(file) = snapshot.files.get(&relative_path) {
        let facts = &file.lite;
        let contents = file.contents.as_deref().unwrap_or(&file.header);
        if facts.has_notebook {
            notebook_routes.push(route.clone());
        }
        if facts.has_area {
            push_alias_warnings(
                report,
                &relative_path,
                facts.project_alias_warnings.clone(),
            );
            areas.push(with_parent(
                target_from_route(
                    route,
                    CaptureTargetKind::Area,
                    None,
                    facts.project_name_aliases.clone(),
                ),
                parent_route_from_raw(facts.parent_raw.as_deref()),
                &relative_path,
                contents,
                index,
            ));
            return;
        }
        if !facts.has_project || facts.project_status.is_terminal() {
            return;
        }
        push_alias_warnings(
            report,
            &relative_path,
            facts.project_alias_warnings.clone(),
        );
        projects.push(with_parent(
            target_from_route(
                route,
                CaptureTargetKind::Project,
                Some(facts.project_status.label().to_string()),
                facts.project_name_aliases.clone(),
            ),
            parent_route_from_raw(facts.parent_raw.as_deref()),
            &relative_path,
            contents,
            index,
        ));
        return;
    }

    // A path can appear after the snapshot inventory was collected. Keep the
    // old direct read behavior for that race, and for unreadable paths so the
    // capture-targets diagnostic remains specific to the source file.
    let contents = match fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(error) => {
            report.issues.push(ScanNote::path(
                relative_path,
                format!("failed to read file: {error}"),
            ));
            return;
        }
    };

    let Some(frontmatter) = parse_frontmatter(&contents) else {
        return;
    };

    if frontmatter_is_notebook(&frontmatter) {
        notebook_routes.push(route.clone());
    }

    if frontmatter_is_area(&frontmatter) {
        let (aliases, alias_warnings) = project_name_aliases(&frontmatter);
        push_alias_warnings(report, &relative_path, alias_warnings);
        areas.push(with_parent(
            target_from_route(route, CaptureTargetKind::Area, None, aliases),
            parent_route_from_raw(frontmatter_value(&frontmatter, "parent")),
            &relative_path,
            &contents,
            index,
        ));
        return;
    }

    if !frontmatter_is_project(&frontmatter) {
        return;
    }

    let status =
        ProjectStatus::parse(frontmatter_value(&frontmatter, "status"));
    if status.is_terminal() {
        return;
    }

    let (aliases, alias_warnings) = project_name_aliases(&frontmatter);
    push_alias_warnings(report, &relative_path, alias_warnings);
    projects.push(with_parent(
        target_from_route(
            route,
            CaptureTargetKind::Project,
            Some(status.label().to_string()),
            aliases,
        ),
        parent_route_from_raw(frontmatter_value(&frontmatter, "parent")),
        &relative_path,
        &contents,
        index,
    ));
}

fn push_alias_warnings(
    report: &mut CaptureTargetsReport,
    relative_path: &Path,
    warnings: Vec<String>,
) {
    for warning in warnings {
        let note = ScanNote::path(relative_path.to_path_buf(), warning);
        report.warnings.push(note.clone());
        report.alias_warnings.push(note);
    }
}

fn default_inbox_target() -> CaptureTarget {
    let route = capture::inbox_route().to_string();
    CaptureTarget {
        route: route.clone(),
        name: route,
        label: capture::INBOX_FILE.to_string(),
        kind: CaptureTargetKind::Inbox,
        is_default: true,
        is_inbox: true,
        status: None,
        relative_path: capture::INBOX_FILE.to_string(),
        project_name_aliases: Vec::new(),
        record_type: None,
        emoji: None,
        count: None,
        title: None,
        summary: None,
        owner: None,
        breadcrumb: None,
        parent: None,
        sase_project: None,
    }
}

fn target_from_route(
    route: String,
    kind: CaptureTargetKind,
    status: Option<String>,
    project_name_aliases: Vec<String>,
) -> CaptureTarget {
    let label = capture::route_label(&route);
    CaptureTarget {
        route: route.clone(),
        name: route,
        label: label.clone(),
        kind,
        is_default: false,
        is_inbox: false,
        status,
        relative_path: label,
        project_name_aliases,
        record_type: None,
        emoji: None,
        count: None,
        title: None,
        summary: None,
        owner: None,
        breadcrumb: None,
        parent: None,
        sase_project: None,
    }
}

fn inbox_target_from_snapshot(snapshot: &VaultSnapshot) -> CaptureTarget {
    let mut target = default_inbox_target();
    target.parent = snapshot
        .files
        .get(Path::new(capture::INBOX_FILE))
        .and_then(|file| {
            parent_route_from_raw(file.lite.parent_raw.as_deref())
        });
    target
}

fn parent_route_from_raw(raw: Option<&str>) -> Option<String> {
    let raw = raw?;
    let target = wikilink_path_target(raw)
        .or_else(|| super::ref_library::bare_parent_name(raw))?;
    let last = target.rsplit('/').next().unwrap_or(target.as_str());
    let stem = last
        .strip_suffix(".md")
        .or_else(|| last.strip_suffix(".MD"))
        .unwrap_or(last)
        .trim();
    (!stem.is_empty()).then(|| stem.to_ascii_lowercase())
}

fn with_parent(
    mut target: CaptureTarget,
    parent: Option<String>,
    relative: &Path,
    contents: &str,
    index: &NoteIndex,
) -> CaptureTarget {
    // Mirror `is_inbox_note` exactly: the synthetic default inbox is true,
    // root `inbox.md` is true, and only direct area children whose parent
    // canonically resolves to it are true. Projects, untyped notes, and
    // area grandchildren are false, whatever their stem.
    target.is_inbox = match target.kind {
        CaptureTargetKind::Inbox => true,
        _ => is_inbox_note(relative, contents, index),
    };
    target.parent = parent;
    target
}

fn append_record_targets(
    bob_dir: &Path,
    report: &mut CaptureTargetsReport,
    context: &RecordContext,
) {
    // A partial album-registry walk hides every record capture target. This
    // matches the completion provider, which also offers no record types
    // unless discovery is Complete. The root scan above
    // already reports unreadable files, so skip registry errors that name
    // an already-reported failure instead of listing one file twice.
    if let super::albums::registry::DiscoveryHealth::Partial(errors) =
        &context.registry().health
    {
        for error in errors {
            let duplicate =
                report.issues.iter().any(|issue| issue.display() == *error);
            if !duplicate {
                report
                    .issues
                    .push(ScanNote::path(PathBuf::from("."), error.clone()));
            }
        }
        return;
    }

    // A broken album still owns its noun and folder, so report its schema
    // findings while keeping it out of the actionable record routes. Other
    // valid albums remain available.
    for album in context.invalid_album_claims() {
        for finding in &album.findings {
            if finding.severity != super::albums::AlbumIssueSeverity::Error {
                continue;
            }
            let mut message = format!("{}: {}", finding.code, finding.message);
            if let Some(line) = finding.line_number {
                message.push_str(&format!(" (line {line})"));
            }
            report
                .warnings
                .push(ScanNote::path(PathBuf::from(&finding.path), message));
        }
    }

    let mut record_types = context.usable_kinds();
    record_types.sort_by(|left, right| {
        left.record_type()
            .dir
            .to_ascii_lowercase()
            .cmp(&right.record_type().dir.to_ascii_lowercase())
            .then_with(|| left.record_type().id.cmp(&right.record_type().id))
    });
    let mut catalog = RecordCatalog::new(bob_dir);
    for kind in record_types {
        let record_type = kind.record_type();
        let count = catalog.folder(&record_type.dir).notes().len();
        let route = format!("{}/", record_type.dir);
        let album = kind.album.as_ref();
        report.targets.push(CaptureTarget {
            route: route.clone(),
            name: route.clone(),
            label: record_type.label.clone(),
            kind: CaptureTargetKind::Record,
            is_default: false,
            is_inbox: false,
            status: None,
            relative_path: route,
            project_name_aliases: Vec::new(),
            record_type: Some(record_type.id.clone()),
            emoji: record_type.emoji.clone(),
            count: Some(count),
            title: album.map(|album| album.title.clone()),
            summary: context.album_summary_for(&kind).map(str::to_owned),
            owner: album.and_then(|album| album.owner.clone()),
            breadcrumb: album.map(|album| album.breadcrumb.clone()),
            parent: None,
            sase_project: None,
        });
    }
}

pub(crate) fn routable_route_for_root_file(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    if stem == stem.to_ascii_lowercase() && capture::is_route_token(stem) {
        Some(stem.to_string())
    } else {
        None
    }
}

fn sort_targets(targets: &mut [CaptureTarget]) {
    targets.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.relative_path.cmp(&right.relative_path))
    });
}

fn print_success(result: &CaptureTargetsResult, output_format: OutputFormat) {
    match output_format {
        OutputFormat::Human => print_human_success(result),
        OutputFormat::Json => println!("{}", success_json(result)),
    }
}

fn print_human_success(result: &CaptureTargetsResult) {
    let styler = Styler::detect();
    print_human_success_with_styler(result, &styler);
}

fn print_human_success_with_styler(
    result: &CaptureTargetsResult,
    styler: &Styler,
) {
    let widths = ColumnWidths::from_targets(&result.targets);
    let inbox = targets_of_kind(result, CaptureTargetKind::Inbox);
    let areas = targets_of_kind(result, CaptureTargetKind::Area);
    let projects = targets_of_kind(result, CaptureTargetKind::Project);
    let notebooks = targets_of_kind(result, CaptureTargetKind::Notebook);
    let records = targets_of_kind(result, CaptureTargetKind::Record);

    println!("Capture targets {} {}", styler.separator(), result.bob_dir);
    println!();
    print_group("Inbox", &inbox, &widths, styler);
    if !areas.is_empty() {
        println!();
        print_group("Areas", &areas, &widths, styler);
    }
    if !projects.is_empty() {
        println!();
        print_group("Active projects", &projects, &widths, styler);
    }
    if !notebooks.is_empty() {
        println!();
        print_group("Notebooks", &notebooks, &widths, styler);
    }
    if !records.is_empty() {
        println!();
        print_group("Record folders", &records, &widths, styler);
    }
    if areas.is_empty()
        && projects.is_empty()
        && notebooks.is_empty()
        && records.is_empty()
    {
        println!();
        println!("  No area or active project targets found.");
    }

    println!();
    println!(
        "{} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
        result.count,
        plural(result.count, "target", "targets"),
        styler.separator(),
        inbox.len(),
        plural(inbox.len(), "inbox", "inboxes"),
        styler.separator(),
        areas.len(),
        plural(areas.len(), "area", "areas"),
        styler.separator(),
        active_project_count_label(projects.len()),
        styler.separator(),
        notebooks.len(),
        plural(notebooks.len(), "notebook", "notebooks"),
        styler.separator(),
        records.len(),
        plural(records.len(), "record folder", "record folders")
    );
}

fn print_group(
    heading: &str,
    targets: &[&CaptureTarget],
    widths: &ColumnWidths,
    styler: &Styler,
) {
    println!("  {heading}");
    for target in targets {
        print_target_row(target, widths, styler);
    }
}

fn print_target_row(
    target: &CaptureTarget,
    widths: &ColumnWidths,
    styler: &Styler,
) {
    let marker = if target.is_default {
        if styler.is_color() {
            styler.yellow("\u{2605}")
        } else {
            "*".to_string()
        }
    } else {
        " ".to_string()
    };
    let name = styler.cyan(&pad_right(&target.name, widths.name));
    let label = styler.dim(&pad_right(&target.label, widths.label));
    let detail = target_detail(target, styler);

    if detail.is_empty() {
        println!("    {marker} {name}  {label}");
    } else {
        println!("    {marker} {name}  {label}   {detail}");
    }
}

fn target_detail(target: &CaptureTarget, styler: &Styler) -> String {
    let aka = if target.project_name_aliases.is_empty() {
        String::new()
    } else {
        format!("aka {}", target.project_name_aliases.join(", "))
    };

    if target.is_default {
        let default = styler.yellow("default");
        if aka.is_empty() {
            return default;
        }
        return format!("{default} · {aka}");
    }

    if target.kind == CaptureTargetKind::Notebook {
        let title = target.title.as_deref().unwrap_or(&target.route);
        let trail = target
            .breadcrumb
            .as_deref()
            .map(|crumbs| crumbs.join(" › "))
            .filter(|trail| !trail.is_empty());
        let mut detail = match trail {
            Some(trail) => format!("📓 {title} · {trail}"),
            None => format!("📓 {title}"),
        };
        if let Some(summary) = target.summary.as_deref()
            && !summary.is_empty()
        {
            detail.push_str(&format!(" · {summary}"));
        }
        return detail;
    }

    if target.kind != CaptureTargetKind::Project {
        if target.kind != CaptureTargetKind::Record {
            return aka;
        }
        let emoji = target.emoji.as_deref().unwrap_or("");
        let count = target.count.unwrap_or(0);
        return format!("{emoji} {count} {}", plural(count, "note", "notes"));
    }

    let status = target.status.as_deref().unwrap_or("wip");
    let status = if status == "waiting" {
        styler.blue(status)
    } else {
        styler.yellow(status)
    };
    if aka.is_empty() {
        status
    } else {
        format!("{status} · {aka}")
    }
}

fn targets_of_kind(
    result: &CaptureTargetsResult,
    kind: CaptureTargetKind,
) -> Vec<&CaptureTarget> {
    result
        .targets
        .iter()
        .filter(|target| target.kind == kind)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ColumnWidths {
    name: usize,
    label: usize,
}

impl ColumnWidths {
    fn from_targets(targets: &[CaptureTarget]) -> Self {
        Self {
            name: targets
                .iter()
                .map(|target| display_width(&target.name))
                .max()
                .unwrap_or(0),
            label: targets
                .iter()
                .map(|target| display_width(&target.label))
                .max()
                .unwrap_or(0),
        }
    }
}

fn active_project_count_label(count: usize) -> String {
    format!(
        "{} {}",
        count,
        plural(count, "active project", "active projects")
    )
}

fn plural<'a>(count: usize, singular: &'a str, plural: &'a str) -> &'a str {
    if count == 1 {
        singular
    } else {
        plural
    }
}

fn success_json(result: &CaptureTargetsResult) -> String {
    serde_json::to_string(result).expect("serialize capture targets result")
}

fn print_scan_error(
    report: &CaptureTargetsReport,
    bob_dir: &Path,
    output_format: OutputFormat,
    verbose: bool,
) {
    match output_format {
        OutputFormat::Human => {
            print_human_success(&report.result(bob_dir));
            if verbose {
                for warning in &report.warnings {
                    eprintln!("{COMMAND_NAME}: {}", warning.display());
                }
            }
            for issue in &report.issues {
                eprintln!("{COMMAND_NAME}: {}", issue.display());
            }
        }
        OutputFormat::Json => {
            println!(
                "{}",
                json!({ "ok": false, "error": report.issue_summary() })
            );
        }
    }
}

fn relative_or_original(root: &Path, path: &Path) -> PathBuf {
    path.strip_prefix(root).unwrap_or(path).to_path_buf()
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
    use std::{
        fs,
        sync::atomic::{AtomicUsize, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn routable_route_requires_lowercase_valid_token() {
        let base = Path::new("/tmp");
        assert_eq!(
            routable_route_for_root_file(&base.join("cash.md")).as_deref(),
            Some("cash")
        );
        assert_eq!(routable_route_for_root_file(&base.join("Foo.md")), None);
        assert_eq!(
            routable_route_for_root_file(&base.join("bad route.md")),
            None
        );
    }

    #[test]
    fn area_and_project_frontmatter_are_classified() {
        let area = parse_frontmatter("---\ntype: \"[[area]]\"\n---\n")
            .expect("area frontmatter");
        assert!(frontmatter_is_area(&area));
        assert!(!frontmatter_is_project(&area));

        let project =
            parse_frontmatter("---\ntype: [[project]]\nstatus: waiting\n---\n")
                .expect("project frontmatter");
        assert!(frontmatter_is_project(&project));
        let status =
            ProjectStatus::parse(frontmatter_value(&project, "status"));
        assert_eq!(status.label(), "waiting");
        assert!(!status.is_terminal());
    }

    #[test]
    fn scan_orders_inbox_areas_then_active_projects() {
        let temp = TempDir::new("bob-cli-capture-targets-unit");
        write_file(
            &temp.path().join("mac_inbox.md"),
            "---\ntype: [[area]]\n---\n",
        );
        write_file(
            &temp.path().join("z_area.md"),
            "---\ntype: [[area]]\n---\n",
        );
        write_file(
            &temp.path().join("a_area.md"),
            "---\ntype: [[area]]\n---\n",
        );
        write_file(
            &temp.path().join("waiting.md"),
            "---\ntype: [[project]]\nstatus: waiting\n---\n",
        );
        write_file(
            &temp.path().join("done.md"),
            "---\ntype: [[project]]\nstatus: done\n---\n",
        );
        write_file(
            &temp.path().join("nested/child.md"),
            "---\ntype: [[area]]\n---\n",
        );
        write_file(&temp.path().join("Bad.md"), "---\ntype: [[area]]\n---\n");

        let report = scan_capture_targets_inner(temp.path());
        let routes = report
            .targets
            .iter()
            .map(|target| target.route.as_str())
            .collect::<Vec<_>>();

        assert_eq!(routes, ["mac_inbox", "a_area", "z_area", "waiting"]);
        assert_eq!(report.warnings.len(), 1);
        assert!(report.issues.is_empty());
        assert_eq!(
            report
                .targets
                .iter()
                .filter(|target| target.is_default)
                .count(),
            1
        );
    }

    #[test]
    fn scan_appends_indexed_record_folders_after_note_targets() {
        let temp = TempDir::new("bob-cli-capture-targets-records");
        write_file(
            &temp.path().join("eat.md"),
            "---\ntype: [[album]]\nparent: \"[[cash]]\"\nemoji: \"🍽️\"\nrecord:\n  noun: restaurant\n  label: Restaurant\n  fields:\n    status:\n      required: true\n      values: {liked: \"💚 Liked\"}\n---\n# Restaurants\n",
        );
        write_file(
            &temp.path().join("podcasts.md"),
            "---\ntype: [[album]]\nparent: \"[[cash]]\"\nrecord:\n  noun: podcast\n  fields:\n    status:\n      required: true\n      values: {subscribed: Subscribed}\n---\n# Podcasts\n",
        );
        write_file(&temp.path().join("cash.md"), "---\ntype: [[area]]\n---\n");
        write_file(
            &temp.path().join("eat/ninja_sushi.md"),
            "---\ntype: [[record]]\nparent: \"[[eat]]\"\ntitle: Ninja Sushi\nstatus: liked\n---\n",
        );

        let report = scan_capture_targets_inner(temp.path());
        assert!(report.issues.is_empty());
        let routes = report
            .targets
            .iter()
            .map(|target| target.route.as_str())
            .collect::<Vec<_>>();
        assert_eq!(routes, ["mac_inbox", "cash", "eat/", "podcasts/"]);
        let restaurant = report
            .targets
            .iter()
            .find(|target| target.kind == CaptureTargetKind::Record)
            .expect("restaurant folder target");
        assert_eq!(restaurant.route, "eat/");
        assert_eq!(restaurant.record_type.as_deref(), Some("restaurant"));
        assert_eq!(restaurant.label, "Restaurant");
        assert_eq!(restaurant.emoji.as_deref(), Some("🍽️"));
        assert_eq!(restaurant.count, Some(1));
        assert_eq!(restaurant.relative_path, "eat/");
        let podcast = report
            .targets
            .iter()
            .find(|target| target.route == "podcasts/")
            .unwrap();
        assert_eq!(podcast.count, Some(0));

        let value: serde_json::Value =
            serde_json::from_str(&success_json(&report.result(temp.path())))
                .unwrap();
        let record_row = value["targets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|target| target["route"] == "eat/")
            .unwrap();
        assert_eq!(record_row["kind"], "record");
        assert_eq!(record_row["type"], "restaurant");
        assert_eq!(record_row["label"], "Restaurant");
        assert_eq!(record_row["emoji"], "🍽️");
        assert_eq!(record_row["count"], 1);
    }

    #[test]
    fn scan_uses_album_registry_and_enriches_record_target_metadata() {
        let temp = TempDir::new("bob-cli-capture-targets-album");
        write_file(
            &temp.path().join("body.md"),
            "---\ntype: [[area]]\n---\n# Body\n",
        );
        write_file(
            &temp.path().join("eat.md"),
            concat!(
                "---\n",
                "parent: \"[[body]]\"\n",
                "type: [[album]]\n",
                "summary: Restaurants we have tried.\n",
                "emoji: 🍽️\n",
                "record:\n",
                "  noun: restaurant\n",
                "  label: Restaurant\n",
                "---\n",
                "# Restaurants\n",
            ),
        );
        write_file(
            &temp.path().join("eat/nagi.md"),
            "---\nparent: \"[[eat]]\"\ntype: \"[[record]]\"\n---\n# Nagi\n",
        );

        let report = scan_capture_targets_inner(temp.path());
        assert!(report.issues.is_empty(), "{:?}", report.issues);
        let target = report
            .targets
            .iter()
            .find(|target| target.route == "eat/")
            .expect("album target");
        assert_eq!(target.kind, CaptureTargetKind::Record);
        assert_eq!(target.record_type.as_deref(), Some("restaurant"));
        assert_eq!(target.label, "Restaurant");
        assert_eq!(target.emoji.as_deref(), Some("🍽️"));
        assert_eq!(target.count, Some(1));
        assert_eq!(target.title.as_deref(), Some("Restaurants"));
        assert_eq!(
            target.summary.as_deref(),
            Some("Restaurants we have tried.")
        );
        assert_eq!(target.owner.as_deref(), Some("body"));
        assert_eq!(
            target.breadcrumb.as_deref(),
            Some(&["body".to_string(), "Restaurants".to_string()][..])
        );

        let value: serde_json::Value =
            serde_json::from_str(&success_json(&report.result(temp.path())))
                .expect("json");
        let row = value["targets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["route"] == "eat/")
            .expect("album row json");
        assert_eq!(row["title"], "Restaurants");
        assert_eq!(row["summary"], "Restaurants we have tried.");
        assert_eq!(row["owner"], "body");
        assert_eq!(
            row["breadcrumb"],
            serde_json::json!(["body", "Restaurants"])
        );
    }

    #[test]
    fn broken_album_is_reported_without_hiding_healthy_or_config_routes() {
        let temp = TempDir::new("bob-cli-capture-targets-broken-album");
        write_file(
            &temp.path().join("body.md"),
            "---\ntype: [[area]]\n---\n# Body\n",
        );
        write_file(
            &temp.path().join("eat.md"),
            "---\nparent: \"[[body]]\"\ntype: [[album]]\nrecord:\n  noun: restaurant\n  unknown: value\n---\n# Broken restaurants\n",
        );
        write_file(
            &temp.path().join("podcasts.md"),
            "---\nparent: \"[[body]]\"\ntype: [[album]]\nrecord:\n  noun: podcast\n---\n# Podcasts\n",
        );
        write_file(
            &temp.path().join("podcasts/show.md"),
            "---\nparent: \"[[podcasts]]\"\ntype: \"[[record]]\"\n---\n# Show\n",
        );

        let report = scan_capture_targets_inner(temp.path());
        assert!(report.issues.is_empty(), "{:?}", report.issues);
        let record_routes = report
            .targets
            .iter()
            .filter(|target| target.kind == CaptureTargetKind::Record)
            .map(|target| target.route.as_str())
            .collect::<Vec<_>>();
        assert_eq!(record_routes, ["podcasts/"]);
        let podcast = report
            .targets
            .iter()
            .find(|target| target.route == "podcasts/")
            .expect("healthy album remains available");
        assert_eq!(podcast.record_type.as_deref(), Some("podcast"));
        assert_eq!(podcast.count, Some(1));
        assert!(report.warnings.iter().any(|warning| {
            warning.display().contains("album_schema_invalid")
                && warning.display().contains("eat.md")
        }));
        assert!(
            report.targets.iter().all(|target| target.route != "eat/"),
            "broken album is not actionable"
        );
    }

    #[test]
    fn legacy_records_config_does_not_add_capture_routes() {
        let temp = TempDir::new("bob-cli-capture-targets-records-isolation");
        write_file(&temp.path().join("cash.md"), "---\ntype: [[area]]\n---\n");
        let report = scan_capture_targets_inner(temp.path());
        assert!(report.issues.is_empty());
        assert_eq!(
            report
                .targets
                .iter()
                .map(|target| target.route.as_str())
                .collect::<Vec<_>>(),
            ["mac_inbox", "cash"]
        );
        assert!(report
            .targets
            .iter()
            .all(|target| target.kind != CaptureTargetKind::Record));
    }

    #[test]
    fn partial_registry_hides_every_record_capture_target() {
        let temp = TempDir::new("bob-cli-capture-targets-partial-registry");
        write_file(&temp.path().join("body.md"), "---\ntype: [[area]]\n---\n");
        write_file(
            &temp.path().join("eat.md"),
            "---\ntype: [[album]]\nparent: \"[[body]]\"\nrecord: {noun: restaurant}\n---\n# Eat\n",
        );
        write_file(&temp.path().join("cash.md"), "---\ntype: [[area]]\n---\n");
        write_file(
            &temp.path().join("eat/ninja.md"),
            "---\ntype: [[record]]\nparent: \"[[eat]]\"\n---\n",
        );
        let locked = temp.path().join("locked.md");
        write_file(&locked, "---\ntype: [[area]]\n---\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o000))
                .expect("remove read permission");
        }
        let report = scan_capture_targets_inner(temp.path());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o644))
                .expect("restore read permission");
        }
        if !report
            .issues
            .iter()
            .any(|issue| issue.display().contains("failed to read"))
        {
            // Privileges that ignore file permissions never produce a
            // partial registry walk, so the drop-all policy cannot fire.
            return;
        }
        assert!(
            report
                .targets
                .iter()
                .all(|target| target.kind != CaptureTargetKind::Record),
            "partial discovery must drop record routes: {:?}",
            report.targets
        );
        assert!(
            report.targets.iter().any(|target| target.route == "cash"),
            "task routes remain: {:?}",
            report.targets
        );
    }

    #[test]
    fn json_shape_is_stable() {
        let result = CaptureTargetsReport {
            targets: vec![
                default_inbox_target(),
                target_from_route(
                    "cash".to_string(),
                    CaptureTargetKind::Area,
                    None,
                    Vec::new(),
                ),
                target_from_route(
                    "bob".to_string(),
                    CaptureTargetKind::Project,
                    Some("wip".to_string()),
                    vec!["bob-cli".to_string()],
                ),
            ],
            warnings: Vec::new(),
            issues: Vec::new(),
            alias_warnings: Vec::new(),
        }
        .result(Path::new("/tmp/bob"));

        let value: serde_json::Value =
            serde_json::from_str(&success_json(&result)).expect("json");
        assert_eq!(value["ok"], true);
        assert_eq!(value["bob_dir"], "/tmp/bob");
        assert_eq!(value["count"], 3);
        assert_eq!(value["targets"][0]["route"], "mac_inbox");
        assert_eq!(value["targets"][0]["kind"], "inbox");
        assert_eq!(value["targets"][0]["is_default"], true);
        assert_eq!(value["targets"][0]["is_inbox"], true);
        assert_eq!(value["targets"][1]["is_inbox"], false);
        assert_eq!(value["targets"][2]["is_inbox"], false);
        assert!(value["targets"][0]["status"].is_null());
        assert_eq!(
            value["targets"][0]["project_name_aliases"],
            serde_json::json!([])
        );
        assert_eq!(value["targets"][1]["kind"], "area");
        assert_eq!(
            value["targets"][1]["project_name_aliases"],
            serde_json::json!([])
        );
        assert_eq!(value["targets"][2]["kind"], "project");
        assert_eq!(value["targets"][2]["status"], "wip");
        assert_eq!(
            value["targets"][2]["project_name_aliases"],
            serde_json::json!(["bob-cli"])
        );
        assert!(value["targets"][0].get("parent").is_none());
        assert!(value["targets"][1].get("parent").is_none());
        assert!(value["targets"][2].get("parent").is_none());
    }

    #[test]
    fn parent_route_from_raw_uses_last_path_component() {
        assert_eq!(
            parent_route_from_raw(Some("[[sase]]")),
            Some("sase".to_string())
        );
        assert_eq!(
            parent_route_from_raw(Some("\"[[dev/Obsidian.md]]\"")),
            Some("obsidian".to_string())
        );
        assert_eq!(parent_route_from_raw(None), None);
        assert_eq!(parent_route_from_raw(Some("")), None);
    }

    #[test]
    fn scan_reports_frontmatter_parent_on_inbox_area_project_and_notebook() {
        let temp = TempDir::new("bob-cli-capture-targets-parent");
        write_file(
            &temp.path().join("mac_inbox.md"),
            "---\ntype: [[area]]\nparent: \"[[root]]\"\n---\n",
        );
        write_file(
            &temp.path().join("dev.md"),
            "---\ntype: [[area]]\nparent: \"[[root]]\"\n---\n",
        );
        write_file(
            &temp.path().join("bob.md"),
            "---\ntype: [[project]]\nstatus: wip\nparent: \"[[dev]]\"\n---\n",
        );
        write_file(
            &temp.path().join("notes.md"),
            "---\ntype: [[notebook]]\nparent: \"[[dev]]\"\n---\n\n# Notes\n",
        );

        let report = scan_capture_targets_with_notebooks(temp.path());
        let parent_of = |route: &str| {
            report
                .targets
                .iter()
                .find(|target| target.route == route)
                .map(|target| target.parent.clone())
        };
        assert_eq!(parent_of("mac_inbox"), Some(Some("root".to_string())));
        assert_eq!(parent_of("dev"), Some(Some("root".to_string())));
        assert_eq!(parent_of("bob"), Some(Some("dev".to_string())));
        assert_eq!(parent_of("notes"), Some(Some("dev".to_string())));
    }

    #[test]
    fn capture_targets_report_the_sase_project_of_each_note() {
        let temp = TempDir::new("bob-cli-capture-targets-sase-project");
        for (note, frontmatter) in [
            ("mac_inbox.md", "type: [[area]]\nsase_project: chores"),
            ("dev.md", "type: [[area]]\nsase_project: \"dev-tools\""),
            (
                "bob.md",
                "type: [[project]]\nstatus: wip\nsase_project: bob-cli",
            ),
            (
                "child.md",
                "type: [[project]]\nstatus: wip\nparent: \"[[bob]]\"",
            ),
            ("blank.md", "type: [[area]]\nsase_project:"),
            ("notes.md", "type: [[notebook]]\nsase_project: notes"),
        ] {
            write_file(
                &temp.path().join(note),
                &format!("---\n{frontmatter}\n---\n\n# Note\n"),
            );
        }

        let report = scan_capture_targets_with_notebooks(temp.path());
        let value: serde_json::Value =
            serde_json::from_str(&success_json(&report.result(temp.path())))
                .expect("json");
        let projects = value["targets"]
            .as_array()
            .expect("targets")
            .iter()
            .map(|row| {
                let route = row["route"].as_str().expect("route");
                (route, row.get("sase_project").cloned())
            })
            .collect::<Vec<_>>();
        // A note without one has no key, and none comes from its parent.
        assert_eq!(
            projects,
            [
                ("mac_inbox", Some(json!("chores"))),
                ("blank", None),
                ("dev", Some(json!("dev-tools"))),
                ("bob", Some(json!("bob-cli"))),
                ("child", None),
                ("notes", Some(json!("notes"))),
            ]
        );
        let menu =
            scan_capture_targets_with_notebooks_for_completion(temp.path());
        assert!(menu.targets.iter().all(|row| row.sase_project.is_none()));
    }

    #[test]
    fn scan_reads_aliases_and_warns_on_conflicts() {
        let temp = TempDir::new("bob-cli-capture-targets-aliases");
        write_file(
            &temp.path().join("bob.md"),
            "---\ntype: [[project]]\nstatus: wip\nproject_name_aliases: [\"bob-cli\"]\n---\n",
        );
        write_file(
            &temp.path().join("sase.md"),
            "---\ntype: [[area]]\nproject_name_aliases:\n  - sase-alias\n  - \"\"\n---\n",
        );
        write_file(
            &temp.path().join("other.md"),
            "---\ntype: [[area]]\nproject_name_aliases: [\"bob-cli\"]\n---\n",
        );

        let report = scan_capture_targets_inner(temp.path());
        let bob = report
            .targets
            .iter()
            .find(|target| target.route == "bob")
            .expect("bob target");
        assert_eq!(bob.project_name_aliases, vec!["bob-cli".to_string()]);
        let sase = report
            .targets
            .iter()
            .find(|target| target.route == "sase")
            .expect("sase target");
        assert_eq!(sase.project_name_aliases, vec!["sase-alias".to_string()]);
        let warnings = report
            .warnings
            .iter()
            .map(ScanNote::display)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            warnings.contains("empty; ignoring"),
            "empty entries warn:\n{warnings}"
        );
        assert!(
            warnings.contains("claimed by more than one note"),
            "duplicate claims warn:\n{warnings}"
        );
    }

    #[test]
    fn scan_warns_on_shadowed_alias() {
        let temp = TempDir::new("bob-cli-capture-targets-shadow");
        write_file(
            &temp.path().join("bob.md"),
            "---\ntype: [[project]]\nstatus: wip\n---\n",
        );
        write_file(
            &temp.path().join("sase.md"),
            "---\ntype: [[area]]\nproject_name_aliases: [\"bob\"]\n---\n",
        );

        let report = scan_capture_targets_inner(temp.path());
        let warnings = report
            .warnings
            .iter()
            .map(ScanNote::display)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            warnings.contains("shadowed by the bob stem"),
            "shadowed aliases warn:\n{warnings}"
        );
    }

    #[test]
    fn base_scan_hides_notebooks_while_opt_in_lists_them_after_projects() {
        let temp = TempDir::new("bob-cli-capture-targets-notebooks");
        write_file(
            &temp.path().join("dev.md"),
            "---\ntype: \"[[area]]\"\n---\n",
        );
        write_file(
            &temp.path().join("bob.md"),
            "---\ntype: [[project]]\nstatus: wip\n---\n",
        );
        write_file(
            &temp.path().join("dev_tools.md"),
            "---\nparent: \"[[dev]]\"\ntype: \"[[notebook]]\"\nsummary: Tools.\n---\n\n# **Developer** [[tools]]\n",
        );
        write_file(
            &temp.path().join("notes.md"),
            "---\nparent: \"[[dev]]\"\ntype: \"[[notebook]]\"\n---\n\n# Notes\n",
        );

        let base = scan_capture_targets_inner(temp.path());
        assert!(
            base.targets
                .iter()
                .all(|target| target.kind != CaptureTargetKind::Notebook),
            "base scan stays task-only: {:?}",
            base.targets
        );

        let report = scan_capture_targets_with_notebooks(temp.path());
        let routes = report
            .targets
            .iter()
            .map(|target| (target.route.as_str(), target.kind))
            .collect::<Vec<_>>();
        assert_eq!(
            routes.iter().map(|(route, _)| *route).collect::<Vec<_>>(),
            ["mac_inbox", "dev", "bob", "dev_tools", "notes"]
        );
        let notebook = report
            .targets
            .iter()
            .find(|target| target.route == "dev_tools")
            .expect("notebook row");
        assert_eq!(notebook.kind, CaptureTargetKind::Notebook);
        assert_eq!(notebook.title.as_deref(), Some("Developer tools"));
        assert_eq!(notebook.summary.as_deref(), Some("Tools."));
        assert_eq!(notebook.owner.as_deref(), Some("dev"));
        assert_eq!(
            notebook.breadcrumb.as_deref(),
            Some(&["dev".to_string(), "Developer tools".to_string()][..])
        );
        assert_eq!(notebook.relative_path, "dev_tools.md");
        assert_eq!(notebook.label, "dev_tools.md");

        let value: serde_json::Value =
            serde_json::from_str(&success_json(&report.result(temp.path())))
                .expect("json");
        let row = value["targets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["route"] == "dev_tools")
            .expect("notebook json row");
        assert_eq!(row["kind"], "notebook");
        assert_eq!(row["title"], "Developer tools");
        assert_eq!(row["summary"], "Tools.");
        assert_eq!(row["owner"], "dev");
        assert_eq!(
            row["breadcrumb"],
            serde_json::json!(["dev", "Developer tools"])
        );
    }

    #[test]
    fn completion_inventory_offers_root_prose_without_capture_target_rows() {
        let temp = TempDir::new("bob-cli-capture-targets-prose-inventory");
        write_file(&temp.path().join("body.md"), "---\ntype: [[area]]\n---\n");
        write_file(
            &temp.path().join("sase_blog_contents.md"),
            "---\ntype: [[prose]]\n---\n# Contents\n",
        );
        write_file(
            &temp.path().join("word_of_day.md"),
            "---\ntype: [[article]]\n---\n# Word\n",
        );
        write_file(
            &temp.path().join("nested/hidden_essay.md"),
            "---\ntype: [[prose]]\n---\n# Nested\n",
        );

        let report = scan_capture_targets_with_notebooks(temp.path());
        assert!(
            report
                .targets
                .iter()
                .all(|target| target.route != "sase_blog_contents"
                    && target.route != "word_of_day"),
            "prose stays out of capture-targets: {:?}",
            report.targets
        );

        let inventory = scan_completion_route_inventory(
            temp.path(),
            CompletionInventoryOptions {
                with_prose: true,
                ..CompletionInventoryOptions::default()
            },
        );
        let prose: Vec<&str> = inventory
            .prose
            .iter()
            .map(|row| row.route.as_str())
            .collect();
        assert_eq!(prose, ["sase_blog_contents", "word_of_day"]);
    }

    #[test]
    fn scan_is_inbox_matches_classifier_for_all_scanners() {
        let temp = TempDir::new("bob-cli-capture-targets-inbox-parity");
        // Five normal inboxes: root plus four area children of inbox.
        write_file(&temp.path().join("inbox.md"), "---\ntype: [[area]]\n---\n");
        write_file(
            &temp.path().join("mac_inbox.md"),
            "---\ntype: [[area]]\nparent: \"[[inbox]]\"\n---\n",
        );
        write_file(
            &temp.path().join("gkeep_inbox.md"),
            "---\ntype: [[area]]\nparent: \"[[inbox]]\"\n---\n",
        );
        write_file(
            &temp.path().join("gmail_inbox.md"),
            "---\ntype: [[area]]\nparent: inbox\n---\n",
        );
        write_file(
            &temp.path().join("meet_inbox.md"),
            "---\ntype: [[area]]\nparent: \"[[inbox.md]]\"\n---\n",
        );
        // Custom direct area child, project child, and area grandchild.
        write_file(
            &temp.path().join("custom_area.md"),
            "---\ntype: [[area]]\nparent: \"[[inbox]]\"\n---\n",
        );
        write_file(
            &temp.path().join("proj_child.md"),
            "---\ntype: [[project]]\nstatus: wip\nparent: \"[[inbox]]\"\n---\n",
        );
        write_file(
            &temp.path().join("grandchild.md"),
            "---\ntype: [[area]]\nparent: \"[[custom_area]]\"\n---\n",
        );
        // Familiar stem shape with missing/different parents stays false.
        write_file(
            &temp.path().join("noparent_area.md"),
            "---\ntype: [[area]]\n---\n",
        );
        write_file(&temp.path().join("other.md"), "---\ntype: [[area]]\n---\n");
        write_file(
            &temp.path().join("stray.md"),
            "---\ntype: [[area]]\nparent: \"[[other]]\"\n---\n",
        );
        // Supported parent link spellings all resolve to inbox.
        write_file(
            &temp.path().join("alias_spelling.md"),
            "---\ntype: [[area]]\nparent: \"[[inbox|Inbox]]\"\n---\n",
        );
        write_file(
            &temp.path().join("section_spelling.md"),
            "---\ntype: [[area]]\nparent: \"[[inbox#section]]\"\n---\n",
        );
        write_file(
            &temp.path().join("upper_spelling.md"),
            "---\ntype: [[area]]\nparent: \"[[INBOX]]\"\n---\n",
        );

        let reports = [
            scan_capture_targets_inner(temp.path()),
            scan_capture_targets_with_notebooks(temp.path()),
            scan_capture_targets_read_only(temp.path()),
            scan_capture_targets_with_notebooks_inner(
                temp.path(),
                SnapshotCachePolicy::ReadOnly,
            ),
            scan_task_bearing_targets_inner(
                temp.path(),
                SnapshotCachePolicy::Writable,
            )
            .0,
        ];
        // Completion variants share the same inbox facts.
        let completion_reports = [
            scan_capture_targets_for_completion(temp.path()),
            scan_capture_targets_with_notebooks_for_completion(temp.path()),
        ];

        for report in reports.iter().chain(completion_reports.iter()) {
            let by_route = report
                .targets
                .iter()
                .map(|target| (target.route.as_str(), target.is_inbox))
                .collect::<std::collections::BTreeMap<_, _>>();
            // Synthetic default inbox is always true.
            assert_eq!(by_route.get("mac_inbox"), Some(&true));
            // Root and direct area children are true.
            for route in [
                "inbox",
                "gkeep_inbox",
                "gmail_inbox",
                "meet_inbox",
                "custom_area",
                "alias_spelling",
                "section_spelling",
                "upper_spelling",
            ] {
                assert_eq!(
                    by_route.get(route),
                    Some(&true),
                    "route {route} should be inbox"
                );
            }
            // Projects, grandchildren, and non-inbox parents are false.
            for route in [
                "proj_child",
                "grandchild",
                "noparent_area",
                "other",
                "stray",
            ] {
                assert_eq!(
                    by_route.get(route),
                    Some(&false),
                    "route {route} should not be inbox"
                );
            }
        }

        // Parity against the classifier for every note on disk.
        let snapshot = VaultSnapshot::load(temp.path());
        let index = snapshot.index();
        for (relative, file) in &snapshot.files {
            let contents = file.contents.as_deref().unwrap_or(&file.header);
            let expected = is_inbox_note(relative, contents, &index);
            let route = relative
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            // mac_inbox.md is skipped in the scan; the synthetic default
            // row carries its inbox fact.
            if route == "mac_inbox" {
                assert!(expected, "mac_inbox fixture should classify as inbox");
                continue;
            }
            let report = scan_capture_targets_inner(temp.path());
            if let Some(target) =
                report.targets.iter().find(|target| target.route == route)
            {
                assert_eq!(target.is_inbox, expected, "parity for {route}");
            } else {
                assert!(
                    !expected || file.lite.has_project || !file.lite.has_area,
                    "missing target for inbox {route}"
                );
            }
        }
    }

    #[test]
    fn familiar_inbox_stem_with_different_parent_is_not_inbox() {
        let temp = TempDir::new("bob-cli-capture-targets-inbox-stray");
        write_file(&temp.path().join("inbox.md"), "---\ntype: [[area]]\n---\n");
        write_file(&temp.path().join("other.md"), "---\ntype: [[area]]\n---\n");
        write_file(
            &temp.path().join("gmail_inbox.md"),
            "---\ntype: [[area]]\nparent: \"[[other]]\"\n---\n",
        );
        let report = scan_capture_targets_inner(temp.path());
        let gmail = report
            .targets
            .iter()
            .find(|target| target.route == "gmail_inbox")
            .expect("gmail_inbox target");
        assert!(
            !gmail.is_inbox,
            "familiar stem with non-inbox parent must be false"
        );
    }

    fn write_file(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap_or_else(|error| {
                panic!("create parent {}: {error}", parent.display())
            });
        }
        fs::write(path, contents).unwrap_or_else(|error| {
            panic!("write {}: {error}", path.display())
        });
    }

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(prefix: &str) -> Self {
            let mut path = std::env::temp_dir();
            path.push(format!(
                "{}-{}-{}-{}",
                prefix,
                std::process::id(),
                current_time_nanos(),
                TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).unwrap_or_else(|error| {
                panic!("create temp dir {}: {error}", path.display())
            });
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            if let Err(error) = fs::remove_dir_all(&self.path) {
                eprintln!("failed to remove {}: {error}", self.path.display());
            }
        }
    }

    fn current_time_nanos() -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time before epoch")
            .as_nanos()
    }
}
