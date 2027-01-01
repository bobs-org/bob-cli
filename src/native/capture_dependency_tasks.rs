//! Vault-wide prerequisite discovery for the `&` picker.
//!
//! A read-only scanner that lists every task in the vault — open and
//! closed, hidden and archived — annotated with its exact vault-relative
//! note identity, a short display locator, a stable picker group, and
//! the ID-assignment metadata the explicit Add block ID flow needs. The
//! `:` picker pool (`capture_link_tasks`) is untouched: this catalog
//! scans every task-bearing note (untyped root notes, nested folders,
//! ref notes, terminal projects, daily notes, and history), not just
//! routable capture targets, and it never requires today's ledger file.
//!
//! Note identities resolve through the same basename semantics as vault
//! links (an explicit relative path first, otherwise a unique
//! case-insensitive basename), without the lowercasing route parser, so
//! nested, case-sensitive, and quoted paths round-trip exactly. Ranking
//! reuses the shared tiered AND-term matcher from
//! [`capture_link_tasks::rank_fields`].

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsStr,
    fs, io,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::{
    agents::links::strip_agent_links_in,
    block_links, capture_block_ids, capture_link_tasks, capture_tasks,
    idea_notes::{self, InBothNotes, PairFacts, Parking},
    is_always_excluded_note_directory_name,
    note_tasks::{self, TaskStatusType},
    task_agent_ids::{self, TaskScore},
    task_complete, task_dependencies, task_fields, task_instants,
    task_link_marks::{picker::current_agents_folder, TaskAgentFacts},
    task_relations, vault_cache,
    vault_links::NoteIndex,
};

pub(crate) const DEPENDENCY_TASK_NAMESPACE: &str = "dependency-task-facts";
const DEPENDENCY_TASK_SCHEMA: u32 = 6;
const DEPENDENCY_TASK_INPUT: &[u8] = b"dependency-task-facts-v6";

#[cfg(test)]
thread_local! {
    static DEPENDENCY_FACT_PARSE_PATHS: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static DISCOVERIES: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// How many vault discoveries this test thread has run.
#[cfg(test)]
pub(crate) fn discovery_count() -> usize {
    DISCOVERIES.get()
}

/// One prerequisite candidate: any task in the vault that the `&`
/// picker can name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DependencyTask {
    /// Exact vault-relative note path including extension
    /// (`projects/foo.md`), case and Unicode preserved. Never a
    /// lowercased route.
    pub(crate) note_path: String,
    /// Short human display form of the note it is listed under: the
    /// basename when it is unique in the vault, otherwise the full
    /// relative path without `.md`.
    pub(crate) locator: String,
    /// Set for a task in an idea note, which lists under its owner.
    pub(crate) parked: Option<ParkedTask>,
    /// Set when the note's idea note uses this block ID too, so the
    /// note's name cannot say which task is meant.
    pub(crate) in_both_notes: Option<InBothNotes>,
    pub(crate) block_id: Option<String>,
    pub(crate) block_id_suggestions: Vec<String>,
    pub(crate) status_symbol: char,
    pub(crate) status_name: String,
    pub(crate) status_type: TaskStatusType,
    pub(crate) text: String,
    pub(crate) section: Option<String>,
    pub(crate) depth: usize,
    pub(crate) line: usize,
    pub(crate) task_ref: String,
    /// A `#hide` task: subdued in the picker and ordered last within
    /// its section.
    pub(crate) hidden: bool,
    /// `false` for Done/Cancelled (and other terminal) tasks, which
    /// list in the separate completed-history section as non-blocking.
    pub(crate) open: bool,
    /// The task's block ID occurs more than once in its own note, so
    /// no replacement can name it unambiguously until the note is
    /// repaired.
    pub(crate) duplicate_id: bool,
    pub(crate) task_kind: Option<&'static str>,
    /// First strict close date on the raw task line (`YYYY-MM-DD`):
    /// `completion` for DONE rows, `cancelled` otherwise. `None` when
    /// the line carries no strict date.
    pub(crate) closed_on: Option<String>,
    /// The valid `closed_at` minute (`YYYY-MM-DDTHH:MM`) on the same day
    /// as `closed_on` (`docs/task-instants.md`). `None` for open rows and
    /// for every close Bob did not witness.
    pub(crate) closed_at: Option<String>,
    /// Parsed Depends-On targets, cached with the note-local task row.
    pub(crate) dependency_links: Vec<DependencyLinkFact>,
    /// Parsed LINKS entries, cached with the note-local task row.
    pub(crate) relation_links: Vec<RelationLinkFact>,
    pub(crate) malformed_relation_links: bool,
    /// Note-local values consumed by the `!` picker.
    pub(crate) scheduled: Option<String>,
    pub(crate) recurring: bool,
    /// Note-local agent links, `#task`, and `#agent`/SASE-recipe facts, cached
    /// with the task row before display cleanup.
    pub(crate) agent: TaskAgentFacts,
    /// See `task_agent_ids`. Filled only by [`discover_for_search`] and
    /// [`discover_open_only_for_search`], because it reads agent notes.
    pub(crate) agent_ids: Vec<String>,
}

/// Where the pickers list a parked task, and how they name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParkedTask {
    /// The owner's path.
    pub(crate) owner: String,
    /// The note a typed name should use: the owner when its name reaches
    /// the task, else the idea note.
    pub(crate) typed_note: String,
}

impl DependencyTask {
    /// The note the pickers list this task under.
    pub(crate) fn home_note(&self) -> &str {
        self.parked
            .as_ref()
            .map_or(&self.note_path, |parked| &parked.owner)
    }

    /// The note a typed `note:block-id` should name.
    pub(crate) fn typed_note(&self) -> &Path {
        Path::new(
            self.parked
                .as_ref()
                .map_or(&self.note_path, |parked| &parked.typed_note),
        )
    }

    /// Whether the task is in `note` or in its idea note.
    pub(crate) fn is_in(&self, note: &str) -> bool {
        self.home_note() == note || self.note_path == note
    }

    /// Picker order within a group: by note, a note's own tasks before its
    /// parked ones, then by line.
    pub(crate) fn note_order(&self) -> NoteOrder<'_> {
        (self.home_note(), self.parked.is_some(), self.line)
    }

    /// Why no typed `note:block-id` can name this task.
    pub(crate) fn unusable_id(&self) -> Option<String> {
        if self.duplicate_id {
            return Some(format!(
                "duplicate block ID ^{} in {}",
                self.block_id.as_deref().unwrap_or_default(),
                self.note_path
            ));
        }
        self.in_both_notes.as_ref().map(InBothNotes::to_string)
    }
}

/// The [`DependencyTask::note_order`] tuple.
pub(crate) type NoteOrder<'a> = (&'a str, bool, usize);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct DependencyLinkFact {
    pub(crate) target: String,
    pub(crate) block_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct RelationLinkFact {
    pub(crate) target: String,
    pub(crate) block_id: String,
    pub(crate) label: Option<String>,
}

/// Discovery output: canonically ordered candidates plus bounded
/// warnings. Unreadable notes yield a warning and never destroy the
/// good results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DependencyTaskResult {
    pub(crate) tasks: Vec<DependencyTask>,
    pub(crate) warnings: Vec<String>,
    /// Basename index over the discovered note paths, for exact-path
    /// and unique-basename resolution without re-walking the vault.
    pub(crate) index: NoteIndex,
    /// Lowercased file stem to every sorted vault-relative display
    /// path carrying it, for ambiguous-basename diagnostics.
    pub(crate) basenames: HashMap<String, Vec<String>>,
    /// The single settings read used to build the per-note facts. Other
    /// completion guards reuse it instead of rereading Tasks settings.
    pub(crate) settings: note_tasks::NoteTaskSettings,
    /// All source block IDs per note, including non-task anchors.
    pub(crate) used_block_ids: HashMap<String, Vec<String>>,
    /// The IDs a block link opens besides `used_block_ids`, those on quoted
    /// lines, for the notes that have any. `None` marks a note whose IDs an
    /// unclosed fence may hide.
    pub(crate) quoted_block_ids: HashMap<String, Option<Vec<String>>>,
    /// The vault's idea notes and their owners.
    pub(crate) parking: Parking,
}

impl DependencyTaskResult {
    /// The note that shares `note`'s block IDs.
    pub(crate) fn partner_of(&self, note: &str) -> Option<String> {
        self.parking.partner_of(Path::new(note)).map(display_path)
    }

    /// The note that holds `^block_id` when `note` is named: `note` itself
    /// or its idea note.
    pub(crate) fn note_with_task<'a>(
        &'a self,
        note: &'a Path,
        block_id: &str,
    ) -> Result<&'a Path, InBothNotes> {
        self.parking.note_with_task(note, block_id, |note| {
            self.used_block_ids
                .get(&display_path(note))
                .is_some_and(|ids| ids.iter().any(|id| id == block_id))
        })
    }
}

/// Exact task identity used by dependency completion: vault-relative note
/// path plus block ID.
pub(crate) type TaskIdentity = (String, String);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct DependencyTaskFileFact {
    /// Every block ID in the note, including non-task anchors, so an
    /// ID-less task receives the same suggestions on a cache hit.
    used_block_ids: Vec<String>,
    /// See [`block_links::quoted_block_ids`].
    quoted_block_ids: Option<Vec<String>>,
    pair: PairFacts,
    tasks: Vec<DependencyTaskFact>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct DependencyTaskFact {
    block_id: Option<String>,
    block_id_suggestions: Vec<String>,
    status_symbol: char,
    status_name: String,
    status_type: TaskStatusType,
    text: String,
    section: Option<String>,
    depth: usize,
    line: usize,
    task_ref: String,
    hidden: bool,
    open: bool,
    duplicate_id: bool,
    task_kind_ref: bool,
    closed_on: Option<String>,
    closed_at: Option<String>,
    dependency_links: Vec<DependencyLinkFact>,
    relation_links: Vec<RelationLinkFact>,
    malformed_relation_links: bool,
    scheduled: Option<String>,
    recurring: bool,
    #[serde(default)]
    agent: TaskAgentFacts,
}

/// Scan every task-bearing vault note for prerequisite candidates.
///
/// Included: untyped root notes, nested folders, ref notes, terminal
/// projects, daily notes, hidden tasks, and completed/cancelled/archive
/// history. Excluded: dot-directories, `_templates`, `_generated`,
/// `_conflicts` (plus the other always-excluded names), fenced code,
/// and non-task block anchors (the task scan only yields real task
/// lines, and the shared global filter still applies). Symlinked
/// directories are never descended; unreadable notes warn and continue.
/// Vault-relative note paths for dependency resolution, in canonical
/// order, plus bounded walk warnings. Read-free: only the directory
/// walk runs, so note resolution can build its basename index without
/// scanning any note contents. The set matches [`discover`]: every
/// `.md` note including `done/` archive history, minus dot-directories
/// and the always-excluded names.
pub(crate) fn vault_note_paths(bob_dir: &Path) -> (Vec<PathBuf>, Vec<String>) {
    vault_note_paths_with_archive_policy(bob_dir, true)
}

/// The [`vault_note_paths`] whose name `keep` accepts. Dropping the rest
/// during the walk skips most of its cost, which is sorting paths.
pub(crate) fn vault_note_paths_named(
    bob_dir: &Path,
    keep: &dyn Fn(&OsStr) -> bool,
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    collect_note_paths(
        bob_dir,
        bob_dir,
        true,
        keep,
        &mut paths,
        &mut Vec::new(),
    );
    paths.sort();
    paths
}

fn vault_note_paths_with_archive_policy(
    bob_dir: &Path,
    include_archives: bool,
) -> (Vec<PathBuf>, Vec<String>) {
    let mut warnings = Vec::new();
    let mut relative_paths = Vec::new();
    collect_note_paths(
        bob_dir,
        bob_dir,
        include_archives,
        &|_| true,
        &mut relative_paths,
        &mut warnings,
    );
    relative_paths.sort();
    (relative_paths, warnings)
}

pub(crate) fn discover(bob_dir: &Path) -> DependencyTaskResult {
    discover_with_archive_policy(bob_dir, true)
}

/// Discover the open-task surface without walking or opening top-level
/// `done/` archive notes. The `*` and `!` pickers can only return open
/// rows, so archive history is outside their inventory.
pub(crate) fn discover_open_only(bob_dir: &Path) -> DependencyTaskResult {
    discover_with_archive_policy(bob_dir, false)
}

/// [`discover`] with every task's agent IDs, for the pickers that search
/// them.
pub(crate) fn discover_for_search(bob_dir: &Path) -> DependencyTaskResult {
    let mut discovered = discover(bob_dir);
    let DependencyTaskResult { tasks, index, .. } = &mut discovered;
    attach_agent_ids(bob_dir, tasks, Some(index));
    discovered
}

/// [`discover_open_only`] with every task's agent IDs.
pub(crate) fn discover_open_only_for_search(
    bob_dir: &Path,
) -> DependencyTaskResult {
    let mut discovered = discover_open_only(bob_dir);
    // This index leaves out `done/`, so it cannot say which names are shared.
    attach_agent_ids(bob_dir, &mut discovered.tasks, None);
    discovered
}

fn attach_agent_ids(
    bob_dir: &Path,
    tasks: &mut [DependencyTask],
    vault: Option<&NoteIndex>,
) {
    let agents = task_agent_ids::shared(bob_dir);
    for task in tasks {
        task.agent_ids = agents.ids_for(
            &task.note_path,
            task.block_id.as_deref(),
            &task.agent.links,
            vault,
        );
    }
}

fn discover_with_archive_policy(
    bob_dir: &Path,
    include_archives: bool,
) -> DependencyTaskResult {
    #[cfg(test)]
    DISCOVERIES.set(DISCOVERIES.get() + 1);
    let (relative_paths, mut warnings) =
        vault_note_paths_with_archive_policy(bob_dir, include_archives);
    let index = NoteIndex::from_paths(relative_paths.iter().cloned());
    let settings = note_tasks::read_settings(bob_dir);
    let agents_folder = current_agents_folder();
    let mut input_fingerprint = DEPENDENCY_TASK_INPUT.to_vec();
    input_fingerprint.extend_from_slice(format!("{settings:?}").as_bytes());
    input_fingerprint.extend_from_slice(agents_folder.as_bytes());
    let absolute_paths = relative_paths
        .iter()
        .map(|relative| bob_dir.join(relative))
        .collect::<Vec<_>>();
    let parse = |path: &Path, _relative: &str, bytes: &[u8]| {
        parse_dependency_task_file(path, bytes, &settings, &agents_folder)
            .map(|fact| vec![fact])
    };
    let (facts_by_path, cache_errors) = if include_archives {
        vault_cache::load_namespace_lenient(
            bob_dir,
            &absolute_paths,
            DEPENDENCY_TASK_NAMESPACE,
            DEPENDENCY_TASK_SCHEMA,
            &input_fingerprint,
            parse,
        )
    } else {
        // Open-only callers (`!`, `*`) skip `done/`. Keep the cached archive
        // entries, so a later `&`, `~`, or `((` does not read `done/` again.
        vault_cache::load_namespace_subset_lenient(
            bob_dir,
            &absolute_paths,
            DEPENDENCY_TASK_NAMESPACE,
            DEPENDENCY_TASK_SCHEMA,
            &input_fingerprint,
            parse,
        )
    }
    .unwrap_or_else(|error| (Default::default(), vec![error]));
    for error in cache_errors {
        let relative = error
            .path
            .strip_prefix(bob_dir)
            .map(display_path)
            .unwrap_or_else(|_| {
                error.path.to_string_lossy().replace('\\', "/")
            });
        warnings.push(bounded_warning(format!(
            "failed to read {relative}: {}",
            error.error
        )));
    }

    let mut tasks = Vec::new();
    let mut used_block_ids = HashMap::new();
    let mut quoted_block_ids = HashMap::new();
    let mut pair_facts = BTreeMap::new();
    for (relative, mut fact_vec) in facts_by_path {
        let Some(file_fact) = fact_vec.pop() else {
            continue;
        };
        let relative = PathBuf::from(relative);
        let note_path = display_path(&relative);
        let locator = locator_for(&index, &relative);
        if file_fact.pair.can_pair() {
            pair_facts.insert(relative.clone(), file_fact.pair);
        }
        used_block_ids.insert(note_path.clone(), file_fact.used_block_ids);
        if file_fact.quoted_block_ids != Some(Vec::new()) {
            quoted_block_ids
                .insert(note_path.clone(), file_fact.quoted_block_ids);
        }
        tasks.extend(file_fact.tasks.into_iter().map(|task| DependencyTask {
            note_path: note_path.clone(),
            locator: locator.clone(),
            parked: None,
            in_both_notes: None,
            block_id: task.block_id,
            block_id_suggestions: task.block_id_suggestions,
            status_symbol: task.status_symbol,
            status_name: task.status_name,
            status_type: task.status_type,
            text: task.text,
            section: task.section,
            depth: task.depth,
            line: task.line,
            task_ref: task.task_ref,
            hidden: task.hidden,
            open: task.open,
            duplicate_id: task.duplicate_id,
            task_kind: task.task_kind_ref.then_some("ref"),
            closed_on: task.closed_on,
            closed_at: task.closed_at,
            dependency_links: task.dependency_links,
            relation_links: task.relation_links,
            malformed_relation_links: task.malformed_relation_links,
            scheduled: task.scheduled,
            recurring: task.recurring,
            agent: task.agent,
            agent_ids: Vec::new(),
        }));
    }
    let parking = Parking::among(&pair_facts, &index, |note| {
        used_block_ids
            .get(&display_path(note))
            .cloned()
            .unwrap_or_default()
    });
    if !parking.is_empty() {
        for tasks in tasks.chunk_by_mut(|a, b| a.note_path == b.note_path) {
            suggest_around_partner(tasks, &parking, &used_block_ids);
            list_under_owner(tasks, &parking, &index);
        }
        // A parked task follows its owner's own tasks.
        tasks.sort_by(|left, right| left.note_order().cmp(&right.note_order()));
    }
    let mut basenames: HashMap<String, Vec<String>> = HashMap::new();
    for relative in &relative_paths {
        if let Some(stem) = relative.file_stem().and_then(OsStr::to_str) {
            basenames
                .entry(stem.to_lowercase())
                .or_default()
                .push(display_path(relative));
        }
    }
    for paths in basenames.values_mut() {
        paths.sort();
    }
    DependencyTaskResult {
        tasks,
        warnings,
        index,
        basenames,
        settings,
        used_block_ids,
        quoted_block_ids,
        parking,
    }
}

/// A cached suggestion knows only its own note. Suggest again for the tasks of
/// one note whose partner note uses one of them.
fn suggest_around_partner(
    tasks: &mut [DependencyTask],
    parking: &Parking,
    used_block_ids: &HashMap<String, Vec<String>>,
) {
    let note = tasks[0].note_path.clone();
    let theirs = parking.partner_ids(Path::new(&note));
    if theirs.is_empty() {
        return;
    }
    let own = used_block_ids.get(&note).into_iter().flatten();
    let used: HashSet<&str> = own.chain(&theirs).map(String::as_str).collect();
    for task in tasks {
        let is_taken = |id: &String| theirs.contains(id);
        if task.block_id_suggestions.iter().any(is_taken) {
            task.block_id_suggestions =
                capture_block_ids::suggest_ids_with_used(
                    &task.text, ':', &used,
                );
        }
    }
}

/// List the tasks of one note under its owner, when it is an idea note.
fn list_under_owner(
    tasks: &mut [DependencyTask],
    parking: &Parking,
    index: &NoteIndex,
) {
    let note_path = tasks[0].note_path.clone();
    let note = Path::new(&note_path);
    let Some(owner) = parking.owner_of(note) else {
        if parking.idea_note_of(note).is_some() {
            for task in tasks {
                let block_id = task.block_id.as_deref();
                task.in_both_notes =
                    block_id.and_then(|id| parking.in_both(note, id));
            }
        }
        return;
    };
    let locator = locator_for(index, owner);
    let owner_path = display_path(owner);
    for task in tasks {
        let typed_note = parking.typed_note(note, task.block_id.as_deref());
        task.parked = Some(ParkedTask {
            owner: owner_path.clone(),
            typed_note: if typed_note == owner {
                owner_path.clone()
            } else {
                note_path.clone()
            },
        });
        task.locator.clone_from(&locator);
        task.section =
            Some(idea_notes::listed_section(task.section.as_deref()));
    }
}

fn parse_dependency_task_file(
    path: &Path,
    bytes: &[u8],
    settings: &note_tasks::NoteTaskSettings,
    agents_folder: &str,
) -> Result<DependencyTaskFileFact, vault_cache::CacheError> {
    #[cfg(test)]
    DEPENDENCY_FACT_PARSE_PATHS.with(|paths| {
        paths.borrow_mut().push(path.to_string_lossy().into_owned());
    });
    let contents = std::str::from_utf8(bytes).map_err(|error| {
        vault_cache::CacheError::new(
            path,
            io::Error::new(io::ErrorKind::InvalidData, error),
        )
    })?;
    let scan = note_tasks::scan(contents, settings);
    let used_block_ids = super::collect_done::block_ids_in_markdown(contents);
    let used: HashSet<&str> =
        used_block_ids.iter().map(String::as_str).collect();
    let lines = contents.lines().collect::<Vec<_>>();
    let fenced = scan.markdown.fenced_lines();
    let tasks = scan
        .tasks()
        .iter()
        .map(|task| {
            let raw_line =
                lines.get(task.line_index).copied().unwrap_or_default();
            let duplicate_id = task.block_id.as_deref().is_some_and(|id| {
                matches!(
                    scan.by_block_id(id),
                    note_tasks::BlockIdLookup::Duplicate(_)
                )
            });
            let dependency_links =
                task_dependencies::parse::dependency_child_of(
                    &lines,
                    &fenced,
                    task.line_index,
                )
                .and_then(|child| match child.parsed {
                    task_dependencies::DependencyLine::Accepted {
                        links,
                        ..
                    } => Some(
                        links
                            .into_iter()
                            .map(|link| DependencyLinkFact {
                                target: link.target,
                                block_id: link.block_id,
                            })
                            .collect(),
                    ),
                    _ => None,
                })
                .unwrap_or_default();
            let mut relation_links = Vec::new();
            let mut malformed_relation_links = false;
            for child in task_relations::parse::links_children_of(
                &lines,
                &fenced,
                task.line_index,
            ) {
                match child.parsed {
                    task_relations::LinksLine::Accepted { entries, .. } => {
                        relation_links.extend(entries.into_iter().map(
                            |entry| RelationLinkFact {
                                target: entry.target,
                                block_id: entry.block_id,
                                label: entry.label,
                            },
                        ));
                    }
                    task_relations::LinksLine::Malformed => {
                        malformed_relation_links = true;
                    }
                    task_relations::LinksLine::Empty
                    | task_relations::LinksLine::NotALine => {}
                }
            }
            let closed_on = closed_on_for(task.status_type, raw_line);
            let closed_at = (!task.status_type.is_open())
                .then(|| {
                    task_instants::task_instants(raw_line)
                        .closed_minute_text_on(closed_on.as_deref())
                })
                .flatten();
            DependencyTaskFact {
                block_id: task.block_id.clone(),
                block_id_suggestions: if task.block_id.is_some() {
                    Vec::new()
                } else {
                    capture_block_ids::suggest_ids_with_used(
                        &task.description,
                        ':',
                        &used,
                    )
                },
                status_symbol: task.status_symbol,
                status_name: task.status_name.clone(),
                status_type: task.status_type,
                text: task.description.clone(),
                section: task.section.clone(),
                depth: capture_tasks::indentation_depth(&task.indentation),
                line: task.line_index + 1,
                task_ref: task.task_ref(),
                hidden: has_hide_tag(raw_line),
                open: task.status_type.is_open(),
                duplicate_id,
                task_kind_ref: task.task_kind == Some("ref"),
                closed_on,
                closed_at,
                dependency_links,
                relation_links,
                malformed_relation_links,
                scheduled: task_fields::inline_fields(raw_line, "scheduled")
                    .iter()
                    .find_map(|field| {
                        task_fields::parse_strict_calendar_date(&field.value)
                            .map(|_| field.value.clone())
                    }),
                recurring: task_complete::is_recurring_task_line(raw_line),
                agent: TaskAgentFacts::from_line(
                    raw_line,
                    scan.sase_block(task.line_index),
                    agents_folder,
                ),
            }
        })
        .collect();
    Ok(DependencyTaskFileFact {
        quoted_block_ids: block_links::quoted_block_ids(
            contents,
            &scan.markdown,
        ),
        used_block_ids,
        pair: PairFacts::parse(contents),
        tasks,
    })
}

fn collect_note_paths(
    root: &Path,
    directory: &Path,
    include_archives: bool,
    keep: &dyn Fn(&OsStr) -> bool,
    paths: &mut Vec<PathBuf>,
    warnings: &mut Vec<String>,
) {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => {
            let mut entries = entries
                .filter_map(Result::ok)
                .filter(|entry| {
                    !entry.file_type().is_ok_and(|kind| kind.is_file())
                        || keep(&entry.file_name())
                })
                .collect::<Vec<_>>();
            entries.sort_by_cached_key(|entry| entry.file_name());
            entries
        }
        Err(error) => {
            warnings.push(bounded_warning(format!(
                "failed to read directory {}: {error}",
                display_path(directory.strip_prefix(root).unwrap_or(directory))
            )));
            return;
        }
    };
    for entry in entries {
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                warnings.push(bounded_warning(format!(
                    "skipping {}: {error}",
                    display_path(path.strip_prefix(root).unwrap_or(&path))
                )));
                continue;
            }
        };
        // `file_type` never follows symlinks, so symlinked directories
        // are skipped here rather than descended (or escaped through).
        if file_type.is_dir() {
            if !include_archives
                && super::done_archive::skip_archive_directory(root, &path)
            {
                continue;
            }
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with('.'))
                || is_always_excluded_note_directory_name(&entry.file_name())
            {
                continue;
            }
            // Tracks are bob-owned projections under `<album>/tracks/`;
            // task pickers never descend into them (their task lines are
            // neutralized at render time, so this is defense in depth).
            if let Ok(relative_dir) = path.strip_prefix(root)
                && crate::native::albums::tracks::is_album_tracks_dir_in_vault(
                    root,
                    relative_dir,
                )
            {
                continue;
            }
            collect_note_paths(
                root,
                &path,
                include_archives,
                keep,
                paths,
                warnings,
            );
        } else if file_type.is_file()
            && path
                .extension()
                .and_then(OsStr::to_str)
                .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
            && let Ok(relative) = path.strip_prefix(root)
        {
            if crate::native::albums::tracks::is_album_tracks_path_in_vault(
                root, relative,
            ) {
                continue;
            }
            paths.push(relative.to_path_buf());
        }
    }
}

pub(crate) fn display_path(relative: &Path) -> String {
    relative.to_string_lossy().replace('\\', "/")
}

fn bounded_warning(message: String) -> String {
    super::capture_active_tasks::bounded_warning(message)
}

/// Whether a raw task line carries the `#hide` tag as its own token:
/// near-matches such as `#hidden` or `#hideaway` do not count.
pub(crate) fn has_hide_tag(raw_line: &str) -> bool {
    raw_line.split_whitespace().any(|token| token == "#hide")
}

/// First strict close date on a raw task line: the first strict
/// `completion` value for DONE rows, the first strict `cancelled`
/// value otherwise. `None` when the line carries no strict date.
pub(crate) fn closed_on_for(
    status_type: TaskStatusType,
    raw_line: &str,
) -> Option<String> {
    let key = if status_type == TaskStatusType::Done {
        "completion"
    } else {
        "cancelled"
    };
    task_fields::inline_fields(raw_line, key)
        .iter()
        .find_map(|field| {
            task_fields::parse_strict_calendar_date(&field.value)
                .map(|_| field.value.clone())
        })
}

/// Whether a raw task line carries the machine-owned project-block tag as
/// its own token (`#prj_is_blocked` does not match a longer token).
pub(crate) fn has_prj_is_blocked_tag(raw_line: &str) -> bool {
    raw_line
        .split_whitespace()
        .any(|token| token == "#prj_is_blocked")
}

/// Short display locator for a note path: the file stem when that
/// basename is unique in the vault (case-insensitive, like link
/// resolution), otherwise the full vault-relative path without `.md`.
pub(crate) fn locator_for(index: &NoteIndex, path: &Path) -> String {
    let without_extension = path_without_extension(path);
    if let Some(stem) = path.file_stem().and_then(OsStr::to_str)
        && index.resolve(None, stem).as_deref() == Some(path)
    {
        return stem.to_string();
    }
    without_extension
}

fn path_without_extension(path: &Path) -> String {
    let mut without_extension = path.to_path_buf();
    without_extension.set_extension("");
    without_extension
        .components()
        .filter_map(|component| {
            component.as_os_str().to_str().map(str::to_string)
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Whether a locator must be quoted in a `&"note":block-id`
/// replacement: any whitespace, `"`, `:`, `&`-leading sigil confusion,
/// or Markdown/code-sensitive byte that the unquoted run would still
/// scan but a reader could mis-split. Quoted replacements always
/// round-trip; unquoted ones stay readable.
pub(crate) fn needs_quoting(note: &str) -> bool {
    note.is_empty()
        || note.bytes().any(|byte| {
            matches!(
                byte,
                b' ' | b'\t'
                    | b'\n'
                    | b'\r'
                    | b'"'
                    | b':'
                    | b'['
                    | b']'
                    | b'|'
                    | b'`'
                    | b'\\'
            )
        })
}

/// Escape a locator for a quoted replacement: only `\"` and `\\` are
/// escapes inside the quoted component.
pub(crate) fn escape_quoted_note(note: &str) -> String {
    let mut escaped = String::with_capacity(note.len());
    for character in note.chars() {
        if matches!(character, '"' | '\\') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

/// Bob-authored replacement an accept inserts for an identified task
/// (`&note:block-id`, or `&"Note":block-id` when the locator needs
/// quoting). Callers must never insert an empty string: ID-less and
/// guarded rows resolve through the explicit Add block ID flow instead.
pub(crate) fn replacement_for(
    index: &NoteIndex,
    path: &Path,
    block_id: &str,
) -> String {
    replacement_for_sigil(index, path, block_id, b'&')
}

/// Sigil-generalized replacement: `&` for dependency rows, `!` for
/// task-completion rows. Quoting rules are sigil-independent.
pub(crate) fn replacement_for_sigil(
    index: &NoteIndex,
    path: &Path,
    block_id: &str,
    sigil: u8,
) -> String {
    replacement_for_prefix(index, path, block_id, &(sigil as char).to_string())
}

/// Sigil-prefix formatter for relation arrows, whose incoming form uses two
/// bytes (`~~`). Quoting rules are shared with dependency markers.
pub(crate) fn replacement_for_prefix(
    index: &NoteIndex,
    path: &Path,
    block_id: &str,
    sigil: &str,
) -> String {
    let locator = locator_for(index, path);
    if needs_quoting(&locator) {
        format!("{sigil}\"{}\":{block_id}", escape_quoted_note(&locator))
    } else {
        format!("{sigil}{locator}:{block_id}")
    }
}

/// Why a typed note identity cannot resolve to a vault note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LocatorError {
    /// A usage-shaped diagnostic the picker surfaces without a scan.
    Usage(String),
    /// The note resolved but escapes the vault (or is unreadable).
    Io(String),
}

/// Resolve a typed `&note` identity (quotes already removed, escapes
/// decoded, case and Unicode preserved) to its exact vault-relative
/// path with extension.
///
/// An explicit relative path (`projects/foo`) resolves first and only
/// as that exact file; a bare basename resolves only when it names one
/// vault note (case-insensitive, like wikilink resolution). Traversal
/// (`.`, `..`), absolute paths, empty components, backslashes, and
/// symlink escapes are rejected rather than normalized, and the
/// lowercasing route parser is never consulted.
pub(crate) fn resolve_dependency_note(
    bob_dir: &Path,
    discovered: &DependencyTaskResult,
    typed: &str,
) -> Result<PathBuf, LocatorError> {
    resolve_dependency_note_in(
        bob_dir,
        &discovered.index,
        &discovered.basenames,
        typed,
    )
}

/// The task a typed `note:block-id` names, in that note or in its idea
/// note. `None` when the note does not resolve or both notes use the ID.
pub(crate) fn resolve_task(
    bob_dir: &Path,
    discovered: &DependencyTaskResult,
    typed: &str,
    block_id: &str,
) -> Option<TaskIdentity> {
    let named = resolve_dependency_note(bob_dir, discovered, typed).ok()?;
    let note = discovered.note_with_task(&named, block_id).ok()?;
    Some((display_path(note), block_id.to_string()))
}

/// [`resolve_dependency_note`] over a walk-only catalog: identical
/// resolution (exact relative path first, otherwise a unique
/// case-insensitive basename) without the vault-wide task scan. The
/// index and basenames must come from the same walk
/// ([`vault_note_paths`]) so diagnostics match [`discover`].
pub(crate) fn resolve_dependency_note_in(
    bob_dir: &Path,
    index: &NoteIndex,
    basenames: &HashMap<String, Vec<String>>,
    typed: &str,
) -> Result<PathBuf, LocatorError> {
    if typed.is_empty() {
        return Err(LocatorError::Usage(
            "empty note identity; use &note:block-id".to_string(),
        ));
    }
    if typed.contains('\\') {
        return Err(LocatorError::Usage(format!(
            "invalid note identity {typed:?}: backslashes are not path separators"
        )));
    }
    let path = Path::new(typed);
    if path.is_absolute() {
        return Err(LocatorError::Usage(format!(
            "invalid note identity {typed:?}: absolute paths escape the vault"
        )));
    }
    for component in path.components() {
        match component {
            Component::Normal(_) => {}
            Component::CurDir | Component::ParentDir => {
                return Err(LocatorError::Usage(format!(
                    "invalid note identity {typed:?}: `.` and `..` escape the vault"
                )));
            }
            _ => {
                return Err(LocatorError::Usage(format!(
                    "invalid note identity {typed:?}: absolute paths escape the vault"
                )));
            }
        }
    }
    let has_separator = typed.contains('/');
    if typed.split('/').any(str::is_empty) {
        return Err(LocatorError::Usage(format!(
            "invalid note identity {typed:?}: empty path components are not notes"
        )));
    }
    // Extensionless, like routes: `foo` and `foo.md` name the same
    // note, but an explicit `.md` is honored, not doubled.
    let with_extension = if typed.rsplit('/').next().is_some_and(|file| {
        file.rsplit('.')
            .next()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
    }) {
        typed.to_string()
    } else {
        format!("{typed}.md")
    };
    if has_separator {
        let candidate = PathBuf::from(&with_extension);
        if !bob_dir.join(&candidate).is_file() {
            return Err(LocatorError::Usage(format!("no such note: {typed}")));
        }
        reject_symlink_escape(bob_dir, &candidate)?;
        return Ok(candidate);
    }
    match index.resolve(None, typed) {
        Some(resolved) => {
            reject_symlink_escape(bob_dir, &resolved)?;
            Ok(resolved)
        }
        None => Err(LocatorError::Usage(no_such_note(basenames, typed))),
    }
}

/// Refuse a resolved note that escapes the vault through a symlink:
/// the canonical locations of both the vault root and the joined
/// target must nest.
fn reject_symlink_escape(
    bob_dir: &Path,
    relative: &Path,
) -> Result<(), LocatorError> {
    let root = bob_dir.canonicalize().map_err(|error| {
        LocatorError::Io(format!("read vault {}: {error}", bob_dir.display()))
    })?;
    let target = bob_dir.join(relative).canonicalize().map_err(|error| {
        LocatorError::Io(format!(
            "read note {}: {error}",
            display_path(relative)
        ))
    })?;
    if target.starts_with(&root) {
        return Ok(());
    }
    Err(LocatorError::Usage(format!(
        "invalid note identity {}: escapes the vault through a symlink",
        display_path(relative)
    )))
}

/// Targeted missing/ambiguous diagnostics: a duplicate basename must
/// be disambiguated with its full relative path.
fn no_such_note(
    basenames: &HashMap<String, Vec<String>>,
    typed: &str,
) -> String {
    let stem = typed
        .strip_suffix(".md")
        .or_else(|| typed.strip_suffix(".MD"))
        .unwrap_or(typed);
    if let Some(paths) = basenames.get(&stem.to_lowercase())
        && paths.len() > 1
    {
        return format!(
            "ambiguous note {typed:?}: matches {}; use the full relative path",
            paths.join(", ")
        );
    }
    format!("no such note: {typed}")
}

/// How well a task answers a picker query, or `None` for a miss.
pub(crate) fn match_task(
    task: &DependencyTask,
    query: &str,
) -> Option<TaskScore> {
    if query.is_empty() {
        return Some(TaskScore::default());
    }
    capture_link_tasks::match_task(
        &dependency_search_fields(task),
        &task.agent_ids,
        query,
    )
}

/// Raw searchable fields for a dependency task: cleaned description
/// without its agent links,
/// `locator:block-id` and block ID (identified tasks only), locator,
/// full note path, and section heading. The shared tiered matcher
/// scores these exactly like the `:` picker's fields.
fn dependency_search_fields(task: &DependencyTask) -> Vec<String> {
    let mut fields = Vec::new();
    if let Some(block_id) = &task.block_id {
        fields.push(format!("{}:{block_id}", task.locator));
        fields.push(block_id.clone());
    }
    let agents_folder = current_agents_folder();
    fields.push(strip_agent_links_in(&task.text, &agents_folder));
    fields.push(task.locator.clone());
    fields.push(task.note_path.clone());
    if let Some(section) = &task.section {
        fields.push(section.clone());
    }
    fields
}

/// Stable picker group for a task: `in_this_note`, `in_progress`,
/// `next`, `open`, or `completed`. Hidden tasks share their section's
/// group; the client subdues them from the row flag.
pub(crate) fn group_for(
    task: &DependencyTask,
    owner_note: Option<&str>,
) -> &'static str {
    if !task.open {
        "completed"
    } else if owner_note.is_some_and(|owner| task.is_in(owner)) {
        "in_this_note"
    } else if task.status_symbol == '/' {
        "in_progress"
    } else if task.status_symbol == '*' {
        "next"
    } else {
        "open"
    }
}

/// Whether a task belongs to the closed-history payload rather than the
/// open-first picker snapshot.
pub(crate) fn is_closed_or_archived(task: &DependencyTask) -> bool {
    !task.open
        || super::done_archive::is_archive_path(Path::new(&task.note_path))
}

/// Canonical empty-query order key for a task: same-note open tasks
/// in document order, then In Progress (`/`), Next (`*`), other open
/// tasks grouped by note, then completed/cancelled history; hidden
/// tasks order last within their section. Stable path/line order
/// breaks every remaining tie, and ranked queries keep this order for
/// equal scores.
fn canonical_key<'a>(
    task: &'a DependencyTask,
    owner_note: Option<&str>,
) -> (u8, u8, NoteOrder<'a>) {
    let section: u8 = if !task.open {
        4
    } else if owner_note.is_some_and(|owner| task.is_in(owner)) {
        0
    } else if task.status_symbol == '/' {
        1
    } else if task.status_symbol == '*' {
        2
    } else {
        3
    };
    let hidden = u8::from(task.hidden);
    (section, hidden, task.note_order())
}

/// Order catalog tasks for the picker: query matches by score, with
/// ties in canonical order, or the plain canonical order for an empty
/// query. Completed history ranks by score too, so a closed task that
/// matches best leads; it trails open matches only at equal score.
pub(crate) fn order_for_picker<'a>(
    tasks: &'a [DependencyTask],
    query: &str,
    owner_note: Option<&str>,
) -> Vec<&'a DependencyTask> {
    let mut scored: Vec<(&'a DependencyTask, TaskScore)> = tasks
        .iter()
        .filter_map(|task| match_task(task, query).map(|score| (task, score)))
        .collect();
    // Score dominates; the canonical key breaks ties, and its first
    // component sends completed history (section 4) behind open
    // matches only at equal score. The sort is stable, so full ties
    // keep catalog (path/line) order.
    scored.sort_by(|left, right| {
        let (left_task, left_score) = left;
        let (right_task, right_score) = right;
        right_score.cmp(left_score).then_with(|| {
            canonical_key(left_task, owner_note)
                .cmp(&canonical_key(right_task, owner_note))
        })
    });
    scored.into_iter().map(|(task, _)| task).collect()
}

/// Close-date order for closed rows: dated rows first, newest first,
/// undated last. Same-day closes break by `closed_at`, newest minute
/// first, with rows that carry no minute after the timed ones; then by
/// `note_path`, then `line`. Shared by the closed-only `/` and `((` lists.
pub(crate) fn closed_order_key(task: &DependencyTask) -> ClosedOrderKey<'_> {
    let undated = u8::from(task.closed_on.is_none());
    let untimed = u8::from(task.closed_at.is_none());
    (
        undated,
        std::cmp::Reverse(task.closed_on.as_deref().unwrap_or_default()),
        untimed,
        std::cmp::Reverse(task.closed_at.as_deref().unwrap_or_default()),
        &task.note_path,
        task.line,
    )
}

/// The [`closed_order_key`] tuple.
pub(crate) type ClosedOrderKey<'a> = (
    u8,
    std::cmp::Reverse<&'a str>,
    u8,
    std::cmp::Reverse<&'a str>,
    &'a str,
    usize,
);

/// Order the closed/archive history pool for a closed-only picker list:
/// query matches by score, then `#hide` rows last, then
/// [`closed_order_key`]. Rows outside [`is_closed_or_archived`] are
/// dropped before scoring.
pub(crate) fn order_closed_for_picker<'a>(
    tasks: &'a [DependencyTask],
    query: &str,
) -> Vec<&'a DependencyTask> {
    let mut scored: Vec<(&'a DependencyTask, TaskScore)> = tasks
        .iter()
        .filter(|task| is_closed_or_archived(task))
        .filter_map(|task| match_task(task, query).map(|score| (task, score)))
        .collect();
    scored.sort_by(|left, right| {
        let (left_task, left_score) = left;
        let (right_task, right_score) = right;
        right_score
            .cmp(left_score)
            .then_with(|| left_task.hidden.cmp(&right_task.hidden))
            .then_with(|| {
                closed_order_key(left_task).cmp(&closed_order_key(right_task))
            })
    });
    scored.into_iter().map(|(task, _)| task).collect()
}

/// Prerequisites already on the dependent that an accept must not
/// duplicate: the managed Depends-On line of the existing dependent
/// task (resolved against the vault index, same-note links included)
/// plus every `&note:block-id` already typed in the draft item. Each
/// entry is an exact `(note_path, block_id)` pair.
pub(crate) fn already_present_prerequisites(
    bob_dir: &Path,
    discovered: &DependencyTaskResult,
    dependent_note: Option<&Path>,
    dependent_block_id: Option<&str>,
    typed: &[(String, String)],
) -> HashSet<(String, String)> {
    let mut present = HashSet::new();
    for (note, block_id) in typed {
        present.extend(resolve_task(bob_dir, discovered, note, block_id));
    }
    if let (Some(note), Some(block_id)) = (dependent_note, dependent_block_id)
        && let Ok(note) = discovered.note_with_task(note, block_id)
    {
        present.extend(depends_on_prerequisites(
            bob_dir, discovered, note, block_id,
        ));
    }
    present
}

/// Read the accepted managed Depends-On edges for every identified task.
/// The candidate picker uses these edges only to explain likely cycle
/// guards; the writer remains authoritative when capture is submitted.
pub(crate) fn dependency_graph(
    bob_dir: &Path,
    discovered: &DependencyTaskResult,
) -> HashMap<TaskIdentity, HashSet<TaskIdentity>> {
    dependency_graph_inner(bob_dir, discovered, None)
}

#[cfg(test)]
pub(crate) fn dependency_graph_counted(
    bob_dir: &Path,
    discovered: &DependencyTaskResult,
    work: &mut usize,
) -> HashMap<TaskIdentity, HashSet<TaskIdentity>> {
    dependency_graph_inner(bob_dir, discovered, Some(work))
}

fn dependency_graph_inner(
    _bob_dir: &Path,
    discovered: &DependencyTaskResult,
    mut work: Option<&mut usize>,
) -> HashMap<TaskIdentity, HashSet<TaskIdentity>> {
    let mut bump = |n: usize| {
        if let Some(counter) = work.as_mut() {
            **counter += n;
        }
    };
    // Dependency edges are parsed into the same note-local cache entry as
    // each task row, so a warm graph never reopens source notes.
    let mut graph = HashMap::new();
    for task in &discovered.tasks {
        let Some(block_id) = task.block_id.as_deref() else {
            continue;
        };
        bump(1 + task.dependency_links.len());
        let dependent_path = Path::new(&task.note_path);
        let prerequisites = task
            .dependency_links
            .iter()
            .filter_map(|link| {
                let resolved = if link.target.is_empty() {
                    Some(dependent_path.to_path_buf())
                } else {
                    discovered.index.resolve(Some(dependent_path), &link.target)
                }?;
                Some((display_path(&resolved), link.block_id.clone()))
            })
            .collect();
        graph.insert(
            (task.note_path.clone(), block_id.to_string()),
            prerequisites,
        );
    }
    graph
}

/// Exact `(note_path, block_id)` pairs on one existing task's managed
/// Depends-On child line. Unresolvable link targets are skipped: only
/// provable duplicates are reported.
fn depends_on_prerequisites(
    bob_dir: &Path,
    discovered: &DependencyTaskResult,
    dependent_note: &Path,
    dependent_block_id: &str,
) -> HashSet<(String, String)> {
    let mut present = HashSet::new();
    let Ok(contents) = fs::read_to_string(bob_dir.join(dependent_note)) else {
        return present;
    };
    let settings = note_tasks::read_settings(bob_dir);
    let scan = note_tasks::scan(&contents, &settings);
    let task = scan
        .tasks()
        .iter()
        .find(|task| task.block_id.as_deref() == Some(dependent_block_id));
    let Some(task) = task else {
        return present;
    };
    let lines: Vec<&str> = contents.lines().collect();
    let fenced = scan.markdown.fenced_lines();
    let Some(child) = task_dependencies::parse::dependency_child_of(
        &lines,
        &fenced,
        task.line_index,
    ) else {
        return present;
    };
    let task_dependencies::parse::DependencyLine::Accepted { links, .. } =
        &child.parsed
    else {
        return present;
    };
    for link in links {
        let resolved = if link.target.is_empty() {
            Some(dependent_note.to_path_buf())
        } else {
            discovered.index.resolve(Some(dependent_note), &link.target)
        };
        if let Some(resolved) = resolved {
            present.insert((display_path(&resolved), link.block_id.clone()));
        }
    }
    present
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        ffi::OsStr,
        fs,
        time::{Duration, SystemTime},
    };

    use crate::native::env::TestEnvGuard;

    fn reset_fact_parse_paths() {
        super::DEPENDENCY_FACT_PARSE_PATHS
            .with(|paths| paths.borrow_mut().clear());
    }

    fn fact_parse_paths() -> Vec<String> {
        super::DEPENDENCY_FACT_PARSE_PATHS.with(|paths| paths.borrow().clone())
    }

    // Most scanner fixtures test parsing behavior, not persistence. Keep
    // them off the user's cache; dedicated cache tests opt in explicitly.
    fn discover(bob_dir: &Path) -> DependencyTaskResult {
        let _cache =
            TestEnvGuard::set(&[("BOB_NO_CACHE", Some(OsStr::new("1")))]);
        super::discover(bob_dir)
    }

    fn write_file(path: &Path, contents: &str) {
        fs::create_dir_all(path.parent().expect("parent")).expect("parent");
        fs::write(path, contents).expect("write fixture note");
    }

    fn age_file(path: &Path) {
        let old = SystemTime::now() - Duration::from_secs(5);
        fs::File::open(path)
            .expect("open fixture note")
            .set_times(fs::FileTimes::new().set_modified(old))
            .expect("age fixture note");
    }

    fn dependency_cache_file(cache_home: &Path) -> Option<PathBuf> {
        let root = cache_home.join("bob-cli/vault-cache");
        let entries = fs::read_dir(root).ok()?;
        for entry in entries.flatten() {
            let cache_file = entry
                .path()
                .join(format!("{DEPENDENCY_TASK_NAMESPACE}.json"));
            if cache_file.is_file() {
                return Some(cache_file);
            }
        }
        None
    }

    fn wait_for_dependency_cache(
        bob_dir: &Path,
        cache_home: &Path,
        expected: &DependencyTaskResult,
    ) -> Option<PathBuf> {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(cache_file) = dependency_cache_file(cache_home) {
                return Some(cache_file);
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
            reset_fact_parse_paths();
            assert_eq!(super::discover(bob_dir), *expected);
        }
    }

    fn vault_fixture() -> tempfile::TempDir {
        let temp = tempfile::tempdir().expect("temporary vault");
        write_file(
            &temp
                .path()
                .join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
            r##"{
              "globalFilter": "#task",
              "statusSettings": {
                "coreStatuses": [
                  {"symbol":" ","name":"Todo","type":"TODO"},
                  {"symbol":"x","name":"Done","type":"DONE"},
                  {"symbol":"/","name":"In Progress","type":"IN_PROGRESS"},
                  {"symbol":"*","name":"Next","type":"ON_HOLD"},
                  {"symbol":"?","name":"Blocked","type":"ON_HOLD"}
                ]
              }
            }"##,
        );
        temp
    }

    /// The pair is known from the same cached facts as the rows, so a warm
    /// picker opens neither note.
    #[test]
    fn a_warm_scan_lists_parked_tasks_without_opening_a_note() {
        let temp = vault_fixture();
        for (note, text) in [
            (
                "sase.md",
                "---\ntype: \"[[area]]\"\nidea_note: \"[[sase_ideas]]\"\n---\n- [ ] #task Live ^live\n",
            ),
            (
                "sase_ideas.md",
                "---\ntype: \"[[idea_note]]\"\nparent: \"[[sase]]\"\n---\n- [ ] #task Wash ^wash\n",
            ),
        ] {
            write_file(&temp.path().join(note), text);
            age_file(&temp.path().join(note));
        }
        let cache_home = temp.path().join("cache");
        let _env = TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache_home.as_os_str())),
            ("BOB_NO_CACHE", None),
        ]);

        let cold = super::discover(temp.path());
        wait_for_dependency_cache(temp.path(), &cache_home, &cold)
            .expect("cache file");
        reset_fact_parse_paths();
        let warm = super::discover(temp.path());
        assert_eq!(fact_parse_paths(), Vec::<String>::new());
        assert_eq!(warm, cold);

        let wash = &warm.tasks[1];
        assert_eq!(wash.locator, "sase");
        assert_eq!(wash.section.as_deref(), Some("ideas"));
        assert_eq!(wash.note_path, "sase_ideas.md");
        assert_eq!(wash.typed_note(), Path::new("sase.md"));
        assert_eq!(
            resolve_task(temp.path(), &warm, "sase", "wash"),
            Some(("sase_ideas.md".into(), "wash".into()))
        );
    }

    #[test]
    fn dependency_task_facts_are_warm_equivalent_and_binary_scoped() {
        let temp = vault_fixture();
        write_file(
            &temp.path().join("work.md"),
            "- [ ] #task Work ^work\n  - ⛓️ **DEPENDS ON:** [[#^base]]\n  - 🪢 **LINKS:** [[#^base|follow-up of]]\n- [ ] #task Base ^base\n\n> Quote ^quote\n",
        );
        age_file(&temp.path().join("work.md"));
        let cache_home = temp.path().join("cache");
        let _env = TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache_home.as_os_str())),
            ("BOB_NO_CACHE", None),
        ]);

        reset_fact_parse_paths();
        let cold = super::discover(temp.path());
        assert_eq!(fact_parse_paths().len(), 1, "cold scan parses work.md");
        assert_eq!(
            cold.used_block_ids["work.md"],
            vec![String::from("work"), String::from("base")]
        );
        assert_eq!(
            cold.quoted_block_ids["work.md"],
            Some(vec![String::from("quote")]),
            "only a link reaches a quoted line"
        );
        let work = cold
            .tasks
            .iter()
            .find(|task| task.block_id.as_deref() == Some("work"))
            .expect("work task");
        assert_eq!(work.dependency_links.len(), 1);
        assert_eq!(work.relation_links.len(), 1);

        let graph = super::dependency_graph(temp.path(), &cold);
        assert_eq!(
            graph[&(String::from("work.md"), String::from("work"))],
            HashSet::from([(String::from("work.md"), String::from("base"))])
        );

        let Some(cache_file) =
            wait_for_dependency_cache(temp.path(), &cache_home, &cold)
        else {
            eprintln!(
                "cache-write admission stayed unavailable; skipping warm-cache and binary-scope assertions"
            );
            return;
        };

        reset_fact_parse_paths();
        let warm = super::discover(temp.path());
        assert_eq!(warm, cold);
        assert!(
            fact_parse_paths().is_empty(),
            "warm scan opens no note bodies"
        );
        assert_eq!(super::dependency_graph(temp.path(), &warm), graph);

        let _bypass =
            TestEnvGuard::set(&[("BOB_NO_CACHE", Some(OsStr::new("1")))]);
        reset_fact_parse_paths();
        let bypass = super::discover(temp.path());
        assert_eq!(bypass, cold);
        assert_eq!(fact_parse_paths().len(), 1);
        drop(_bypass);

        let mut envelope: serde_json::Value = serde_json::from_slice(
            &fs::read(&cache_file).expect("cache envelope"),
        )
        .expect("valid envelope");
        envelope["build"]["executable"] =
            serde_json::Value::String("/other/build/bob".to_string());
        fs::write(
            &cache_file,
            serde_json::to_vec(&envelope).expect("serialize envelope"),
        )
        .expect("rewrite binary identity");

        reset_fact_parse_paths();
        let other_binary = super::discover(temp.path());
        assert_eq!(other_binary, cold);
        assert_eq!(
            fact_parse_paths().len(),
            1,
            "a different executable identity rebuilds note facts"
        );
    }

    #[test]
    fn open_only_discovery_never_enters_done_archive() {
        let temp = vault_fixture();
        write_file(&temp.path().join("live.md"), "- [ ] #task Live ^live\n");
        write_file(
            &temp.path().join("done/archive.md"),
            "- [ ] #task Archived but open ^archived\n",
        );
        let cache_home = temp.path().join("cache");
        let _env = TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache_home.as_os_str())),
            ("BOB_NO_CACHE", None),
        ]);

        reset_fact_parse_paths();
        let discovered = super::discover_open_only(temp.path());
        assert_eq!(
            discovered
                .tasks
                .iter()
                .map(|task| task.text.as_str())
                .collect::<Vec<_>>(),
            ["Live"]
        );
        assert_eq!(fact_parse_paths().len(), 1);
        assert!(
            fact_parse_paths()
                .iter()
                .all(|path| !path.contains("/done/")),
            "archive notes must not be opened: {:?}",
            fact_parse_paths()
        );
    }

    #[test]
    fn quoted_locator_round_trips_through_replacement() {
        let index = NoteIndex::from_paths(vec![
            PathBuf::from("Shopping List.md"),
            PathBuf::from("foo.md"),
        ]);
        assert!(needs_quoting("Shopping List"));
        assert!(!needs_quoting("projects/foo"));
        assert_eq!(
            replacement_for(&index, Path::new("Shopping List.md"), "bar"),
            "&\"Shopping List\":bar"
        );
        assert_eq!(
            replacement_for(&index, Path::new("foo.md"), "bar"),
            "&foo:bar"
        );
    }

    #[test]
    fn unique_basename_resolves_before_ambiguous_paths() {
        let temp = vault_fixture();
        write_file(&temp.path().join("Solo.md"), "- [ ] #task Solo ^solo\n");
        write_file(&temp.path().join("a/Dup.md"), "- [ ] #task Dup a ^dup-a\n");
        write_file(&temp.path().join("b/Dup.md"), "- [ ] #task Dup b ^dup-b\n");
        let discovered = discover(temp.path());
        assert_eq!(
            resolve_dependency_note(temp.path(), &discovered, "Solo"),
            Ok(PathBuf::from("Solo.md"))
        );
        assert!(resolve_dependency_note(temp.path(), &discovered, "Missing")
            .is_err());
        assert!(
            resolve_dependency_note(temp.path(), &discovered, "../escape")
                .is_err()
        );
        assert!(
            resolve_dependency_note(temp.path(), &discovered, "/abs").is_err()
        );
        let ambiguous =
            resolve_dependency_note(temp.path(), &discovered, "Dup");
        assert!(ambiguous.is_err());
        if let Err(LocatorError::Usage(message)) = ambiguous {
            assert!(message.contains("ambiguous"), "{message}");
        } else {
            panic!("expected an ambiguous usage diagnostic");
        }
        assert_eq!(
            resolve_dependency_note(temp.path(), &discovered, "a/Dup"),
            Ok(PathBuf::from("a/Dup.md"))
        );
    }

    #[test]
    fn hidden_tasks_detect_only_the_exact_tag() {
        assert!(has_hide_tag("- [ ] #task Quiet #hide ^quiet"));
        assert!(!has_hide_tag("- [ ] #task Loud #hidden ^loud"));
        assert!(!has_hide_tag("- [ ] #task Den #hideaway ^den"));
    }

    fn catalog_fixture() -> tempfile::TempDir {
        let temp = vault_fixture();
        write_file(
            &temp.path().join("home.md"),
            concat!(
                "- [ ] #task Buy milk ^milk\n",
                "- [/] #task Cook dinner ^dinner\n",
                "- [ ] #task No id yet\n",
                "- [ ] #task Hidden chore #hide ^hidden-chore\n",
                "- [x] #task Done deed ^done-deed\n",
                "```\n",
                "- [ ] #task Fenced ^fenced\n",
                "```\n",
                "Plain ^plain-anchor\n",
            ),
        );
        write_file(
            &temp.path().join("projects/alpha.md"),
            "- [*] #task Alpha next ^alpha\n",
        );
        write_file(
            &temp.path().join("ref/beta.md"),
            "- [ ] #task Beta ref ^beta\n",
        );
        write_file(
            &temp.path().join("2026/20260930.md"),
            "- [/] #task Today task ^today-task\n",
        );
        write_file(
            &temp.path().join("done/old.md"),
            "- [x] #task Old kept ^kept\n",
        );
        write_file(
            &temp.path().join("twin.md"),
            concat!(
                "- [ ] #task First twin ^twin\n",
                "- [ ] #task Second twin ^twin\n",
            ),
        );
        write_file(
            &temp.path().join("_templates/t.md"),
            "- [ ] #task Tmpl ^tmpl\n",
        );
        write_file(&temp.path().join(".hidden/h.md"), "- [ ] #task Hid ^hid\n");
        temp
    }

    fn texts<'a>(tasks: &[&'a DependencyTask]) -> Vec<&'a str> {
        tasks.iter().map(|task| task.text.as_str()).collect()
    }

    #[test]
    fn catalog_covers_every_task_bearing_note_kind() {
        let temp = catalog_fixture();
        let discovered = discover(temp.path());
        let ordered = order_for_picker(&discovered.tasks, "", Some("home.md"));
        let all = texts(&ordered);
        // Untyped root, nested, ref, daily, archive, hidden, closed,
        // and ID-less tasks are all present.
        for present in [
            "Buy milk",
            "Cook dinner",
            "No id yet",
            "Hidden chore #hide",
            "Done deed",
            "Alpha next",
            "Beta ref",
            "Today task",
            "Old kept",
            "First twin",
            "Second twin",
        ] {
            assert!(all.contains(&present), "{all:?}");
        }
        // Fenced code, non-task anchors, and excluded directories are
        // never candidates.
        for absent in ["Fenced", "Tmpl", "Hid"] {
            assert!(!all.contains(&absent), "{all:?}");
        }
        assert!(discovered.warnings.is_empty());
    }

    #[test]
    fn empty_query_orders_same_note_lanes_history() {
        let temp = catalog_fixture();
        let discovered = discover(temp.path());
        let ordered = order_for_picker(&discovered.tasks, "", Some("home.md"));
        let all = texts(&ordered);
        // Same-note open tasks in document order come first, even
        // ahead of the In Progress lane elsewhere.
        assert_eq!(
            &all[..4],
            &["Buy milk", "Cook dinner", "No id yet", "Hidden chore #hide"],
            "{all:?}"
        );
        // In Progress, then Next, then other open notes.
        assert_eq!(all[4], "Today task");
        assert_eq!(all[5], "Alpha next");
        // Completed history trails every open task.
        let first_closed = all
            .iter()
            .position(|text| ["Done deed", "Old kept"].contains(text))
            .expect("history listed");
        assert!(first_closed > 6, "{all:?}");
        // Duplicate IDs flag the guard without dropping the rows.
        let twins: Vec<&&DependencyTask> = ordered
            .iter()
            .filter(|task| task.block_id.as_deref() == Some("twin"))
            .collect();
        assert_eq!(twins.len(), 2);
        assert!(twins.iter().all(|task| task.duplicate_id));
    }

    #[test]
    fn ranking_shares_the_tiered_matcher_vectors() {
        let temp = catalog_fixture();
        let discovered = discover(temp.path());
        // Field prefix outranks substring: `mil` matches "Buy milk"
        // at a word prefix, never the unrelated notes.
        let ordered = order_for_picker(&discovered.tasks, "mil", None);
        assert_eq!(texts(&ordered), vec!["Buy milk"]);
        // `locator:block-id` qualifies like the `:` picker's
        // `route:block-id` field.
        let ordered = order_for_picker(&discovered.tasks, "home:mil", None);
        assert_eq!(texts(&ordered), vec!["Buy milk"]);
        // History stays findable through search.
        let ordered = order_for_picker(&discovered.tasks, "kept", None);
        assert_eq!(texts(&ordered), vec!["Old kept"]);
    }

    #[test]
    fn completed_history_ranks_by_score_and_trails_only_on_ties() {
        let temp = vault_fixture();
        write_file(
            &temp.path().join("work.md"),
            concat!(
                "- [ ] #task Polish the widget ^polish\n",
                "- [x] #task Widget launch ^widget-launch\n",
                "- [x] #task Gadget review ^gadget-closed\n",
                "- [ ] #task Gadget review ^gadget-open\n",
            ),
        );
        let discovered = discover(temp.path());
        // A closed field-prefix match outranks an open later-word match.
        let ordered = order_for_picker(&discovered.tasks, "widget", None);
        assert_eq!(texts(&ordered), vec!["Widget launch", "Polish the widget"]);
        // An equal-score open/closed pair still lists the open one first.
        let ordered = order_for_picker(&discovered.tasks, "gadget", None);
        let ids: Vec<Option<&str>> = ordered
            .iter()
            .map(|task| task.block_id.as_deref())
            .collect();
        assert_eq!(ids, vec![Some("gadget-open"), Some("gadget-closed")]);
    }

    #[test]
    fn interleaved_names_walk_in_sorted_order() {
        let temp = vault_fixture();
        write_file(&temp.path().join("a/inner.md"), "- [ ] #task Inner\n");
        write_file(&temp.path().join("a.md"), "- [ ] #task A\n");
        write_file(&temp.path().join("a-b.md"), "- [ ] #task AB\n");
        // `B.md`, not `A.md`: on case-insensitive APFS `A.md` and `a.md`
        // are one file, so the uppercase sibling must not collide with a
        // lowercase name. `B` still sorts before every lowercase name,
        // keeping the uppercase-before-lowercase ordering coverage.
        write_file(&temp.path().join("B.md"), "- [ ] #task Upper\n");
        let root = temp.path();
        let mut paths = Vec::new();
        let mut warnings = Vec::new();
        collect_note_paths(
            root,
            root,
            true,
            &|_| true,
            &mut paths,
            &mut warnings,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let mut sorted = paths.clone();
        sorted.sort();
        // Siblings share a parent, so file-name order equals path order:
        // the depth-first walk already emits component-wise sorted paths.
        assert_eq!(paths, sorted, "{paths:?}");
        assert!(paths.contains(&PathBuf::from("a/inner.md")));
        assert!(paths.contains(&PathBuf::from("a.md")));
        assert!(paths.contains(&PathBuf::from("a-b.md")));
        assert!(paths.contains(&PathBuf::from("B.md")));
    }

    #[test]
    fn groups_follow_the_picker_sections() {
        let temp = catalog_fixture();
        let discovered = discover(temp.path());
        let group = |text: &str| {
            discovered
                .tasks
                .iter()
                .find(|task| task.text == text)
                .map(|task| group_for(task, Some("home.md")))
                .unwrap_or("missing")
        };
        assert_eq!(group("Buy milk"), "in_this_note");
        assert_eq!(group("Cook dinner"), "in_this_note");
        assert_eq!(group("Today task"), "in_progress");
        assert_eq!(group("Alpha next"), "next");
        assert_eq!(group("Beta ref"), "open");
        assert_eq!(group("Done deed"), "completed");
        assert_eq!(group("Old kept"), "completed");
    }

    #[test]
    fn dependency_graph_scales_linearly_from_n_to_4n() {
        fn vault_with_tasks(task_count: usize) -> tempfile::TempDir {
            let temp = vault_fixture();
            let mut contents = String::new();
            for i in 0..task_count {
                let next = (i + 1) % task_count;
                contents.push_str(&format!(
                    "- [ ] #task Task {i} ^t{i}\n  - ⛓️ **DEPENDS ON:** [[#^t{next}]]\n"
                ));
            }
            write_file(&temp.path().join("tasks.md"), &contents);
            temp
        }
        let small = vault_with_tasks(20);
        let large = vault_with_tasks(80);
        let small_discovered = discover(small.path());
        let large_discovered = discover(large.path());
        let mut small_work = 0;
        let small_graph = dependency_graph_counted(
            small.path(),
            &small_discovered,
            &mut small_work,
        );
        let mut large_work = 0;
        let large_graph = dependency_graph_counted(
            large.path(),
            &large_discovered,
            &mut large_work,
        );
        assert_eq!(small_graph.len(), 20);
        assert_eq!(large_graph.len(), 80);
        assert!(
            large_work < small_work * 6,
            "dependency graph work must stay linear: small={small_work} large={large_work}"
        );
    }

    #[test]
    fn vault_note_paths_skips_album_tracks() {
        // Task pickers never see track projections: `<album>/tracks/…`
        // is skipped, while a non-album `tracks/` dir still lists.
        let vault = tempfile::tempdir().expect("vault");
        let root = vault.path();
        fs::create_dir_all(root.join("eat/tracks/status")).expect("tracks");
        fs::create_dir_all(root.join("notes/tracks")).expect("plain tracks");
        fs::write(root.join("eat.md"), "# Eat\n").expect("album");
        fs::write(root.join("eat/liked.md"), "- [ ] #task liked\n")
            .expect("record");
        fs::write(
            root.join("eat/tracks/status/liked.md"),
            "- [ ] #task track task\n",
        )
        .expect("track");
        fs::write(root.join("notes/tracks/other.md"), "- [ ] #task other\n")
            .expect("plain");
        let (paths, _) = super::vault_note_paths(root);
        assert!(
            !paths.iter().any(|path| {
                crate::native::albums::tracks::is_album_tracks_path_in_vault(
                    root, path,
                )
            }),
            "no album track in vault paths: {paths:?}"
        );
        assert!(
            paths.contains(&PathBuf::from("eat/liked.md")),
            "records still list: {paths:?}"
        );
        assert!(
            paths.contains(&PathBuf::from("notes/tracks/other.md")),
            "non-album tracks dirs still list: {paths:?}"
        );
    }

    #[test]
    fn closed_on_prefers_completion_for_done_and_cancelled_otherwise() {
        use super::note_tasks::TaskStatusType;
        assert_eq!(
            closed_on_for(
                TaskStatusType::Done,
                "- [x] #task Done [completion:: 2026-10-03] [cancelled:: 2026-09-01] ^a",
            ),
            Some("2026-10-03".to_string())
        );
        assert_eq!(
            closed_on_for(
                TaskStatusType::Cancelled,
                "- [-] #task Dropped [completion:: 2026-10-03] [cancelled:: 2026-09-20] ^b",
            ),
            Some("2026-09-20".to_string())
        );
        assert_eq!(
            closed_on_for(TaskStatusType::Done, "- [x] #task Undated ^c",),
            None
        );
        assert_eq!(
            closed_on_for(
                TaskStatusType::Done,
                "- [x] #task Bad date [completion:: 2026-13-40] ^d",
            ),
            None
        );
        assert_eq!(
            closed_on_for(
                TaskStatusType::Done,
                "- [x] #task First wins [completion:: 2026-10-02] [completion:: 2026-10-05] ^e",
            ),
            Some("2026-10-02".to_string())
        );
    }

    fn closed_task(
        note_path: &str,
        line: usize,
        closed_on: Option<&str>,
    ) -> DependencyTask {
        DependencyTask {
            note_path: note_path.to_string(),
            locator: note_path
                .strip_suffix(".md")
                .unwrap_or(note_path)
                .to_string(),
            parked: None,
            in_both_notes: None,
            block_id: None,
            block_id_suggestions: Vec::new(),
            status_symbol: 'x',
            status_name: "Done".to_string(),
            status_type: TaskStatusType::Done,
            text: "closed".to_string(),
            section: None,
            depth: 0,
            line,
            task_ref: format!("{line}:deadbeef"),
            hidden: false,
            open: false,
            duplicate_id: false,
            task_kind: None,
            closed_on: closed_on.map(str::to_string),
            closed_at: None,
            dependency_links: Vec::new(),
            relation_links: Vec::new(),
            malformed_relation_links: false,
            scheduled: None,
            recurring: false,
            agent: TaskAgentFacts::default(),
            agent_ids: Vec::new(),
        }
    }

    #[test]
    fn dated_rows_come_before_undated_newest_first() {
        let newest = closed_task("b.md", 1, Some("2026-10-03"));
        let older = closed_task("a.md", 1, Some("2026-09-20"));
        let undated = closed_task("a.md", 2, None);
        assert!(
            closed_order_key(&newest) < closed_order_key(&older),
            "newest date should sort first"
        );
        assert!(
            closed_order_key(&older) < closed_order_key(&undated),
            "dated rows should sort before undated rows"
        );
    }

    fn timed_closed_task(
        note_path: &str,
        line: usize,
        closed_on: &str,
        closed_at: Option<&str>,
    ) -> DependencyTask {
        let mut task = closed_task(note_path, line, Some(closed_on));
        task.closed_at = closed_at.map(str::to_string);
        task
    }

    #[test]
    fn same_day_closes_order_by_closed_at_newest_first() {
        let late = timed_closed_task(
            "z.md",
            9,
            "2026-12-14",
            Some("2026-12-14T19:42"),
        );
        let early = timed_closed_task(
            "a.md",
            1,
            "2026-12-14",
            Some("2026-12-14T08:03"),
        );
        let untimed = closed_task("a.md", 2, Some("2026-12-14"));
        let yesterday = timed_closed_task(
            "a.md",
            3,
            "2026-12-13",
            Some("2026-12-13T23:59"),
        );
        let undated = closed_task("a.md", 4, None);
        let mut rows = [&undated, &yesterday, &untimed, &early, &late];
        rows.sort_by(|left, right| {
            closed_order_key(left).cmp(&closed_order_key(right))
        });
        assert_eq!(
            rows.iter()
                .map(|task| (task.note_path.as_str(), task.line))
                .collect::<Vec<_>>(),
            vec![("z.md", 9), ("a.md", 1), ("a.md", 2), ("a.md", 3), ("a.md", 4)],
            "the minute only breaks same-day ties; untimed rows trail timed ones"
        );
    }

    #[test]
    fn closed_at_is_read_only_beside_its_close_date() {
        let vault = tempfile::tempdir().expect("vault");
        fs::write(
            vault.path().join("work.md"),
            concat!(
                "- [x] #task Timed [closed_at:: 2026-12-14T19:42] [completion:: 2026-12-14] ^timed\n",
                "- [-] #task Canceled [closed_at:: 2026-12-14T08:03] [cancelled:: 2026-12-14] ^dropped\n",
                "- [x] #task Untimed [completion:: 2026-12-14] ^untimed\n",
                "- [x] #task Mismatched [closed_at:: 2026-12-13T19:42] [completion:: 2026-12-14] ^off\n",
                "- [ ] #task Reopened [closed_at:: 2026-12-14T19:42] [created::2026-12-14] ^open\n",
            ),
        )
        .expect("write note");
        let discovered = discover(vault.path());
        let closed_at = |block_id: &str| {
            discovered
                .tasks
                .iter()
                .find(|task| task.block_id.as_deref() == Some(block_id))
                .expect("task")
                .closed_at
                .clone()
        };
        assert_eq!(closed_at("timed").as_deref(), Some("2026-12-14T19:42"));
        assert_eq!(closed_at("dropped").as_deref(), Some("2026-12-14T08:03"));
        assert_eq!(closed_at("untimed"), None);
        assert_eq!(closed_at("off"), None, "a mismatched minute is ignored");
        assert_eq!(closed_at("open"), None, "open rows carry no close minute");
    }

    #[test]
    fn ties_break_by_note_path_then_line() {
        let first = closed_task("a.md", 1, Some("2026-09-20"));
        let second = closed_task("b.md", 1, Some("2026-09-20"));
        let later_line = closed_task("a.md", 2, Some("2026-09-20"));
        assert!(closed_order_key(&first) < closed_order_key(&second));
        assert!(closed_order_key(&first) < closed_order_key(&later_line));
    }

    #[test]
    fn closed_picker_order_is_score_then_hidden_then_date() {
        let mut hidden_newest = closed_task("a.md", 1, Some("2026-10-09"));
        hidden_newest.hidden = true;
        let older = closed_task("a.md", 2, Some("2026-09-20"));
        let newest = closed_task("b.md", 1, Some("2026-10-03"));
        let undated = closed_task("a.md", 3, None);
        let mut best = closed_task("c.md", 1, None);
        best.block_id = Some("gadget".to_string());
        let mut weaker = closed_task("c.md", 2, Some("2026-10-08"));
        weaker.text = "Fix the gadget".to_string();
        let mut open = closed_task("a.md", 4, None);
        open.open = true;
        let mut archived_open = closed_task("done/a.md", 1, None);
        archived_open.open = true;
        let tasks = vec![
            hidden_newest,
            older,
            undated,
            open,
            archived_open,
            newest,
            best,
            weaker,
        ];
        let order = |query: &str| -> Vec<(String, usize)> {
            order_closed_for_picker(&tasks, query)
                .into_iter()
                .map(|task| (task.note_path.clone(), task.line))
                .collect()
        };
        let row = |path: &str, line: usize| (path.to_string(), line);
        assert_eq!(
            order(""),
            vec![
                row("c.md", 2),
                row("b.md", 1),
                row("a.md", 2),
                row("a.md", 3),
                row("c.md", 1),
                row("done/a.md", 1),
                row("a.md", 1),
            ],
            "an open row outside done/ never lists"
        );
        assert_eq!(
            order("gadget"),
            vec![row("c.md", 1), row("c.md", 2)],
            "score outranks the newer date"
        );
    }
}
