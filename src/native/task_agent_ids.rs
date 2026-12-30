//! The agent IDs of a task, and how a typed term ranks one.
//!
//! An agent ID is a name Bryan could type to mean an agent's work on a task:
//! a bead, an agent name, a note stem, or the bead a run was launched for.
//! Bob collects them from the task's own agent links and from the agent
//! notes whose `task:` names the task. Every searchable task row carries
//! them as `agent_ids`. The contract is "Find a task by its agent" in
//! `docs/agents.md`; `tests/fixtures/task_agent_ids/vectors.json` pins it
//! for bob, bob-plugins, and Bob Mac Capture.

#[cfg(not(test))]
use std::thread;
use std::{
    cell::{OnceCell, RefCell},
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
};

use chrono::DateTime;
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};

use super::{
    agents::{
        links::{agent_link_spans, parse_task_link, AGENT_LINK_GLYPH},
        note::frontmatter_mapping,
    },
    capture_dependency_tasks,
    note_tasks::NoteTaskScan,
    ob, request_scope,
    task_link_marks::picker::current_agents_folder,
    vault_cache,
    vault_links::NoteIndex,
    walks::agents::{exact_file, read_run_from_mapping, Reading, Run},
};

pub(crate) const AGENT_NOTE_NAMESPACE: &str = "agent-note-facts";
const AGENT_NOTE_SCHEMA: u32 = 2;
const AGENT_NOTE_INPUT: &[u8] = b"agent-note-facts-v2";

/// The weakest ID score that outranks every ordinary match.
const STRONG_ID_SCORE: u8 = 4;

#[cfg(test)]
thread_local! {
    static AGENT_NOTE_PARSES: RefCell<Vec<String>> =
        const { RefCell::new(Vec::new()) };
}

/// The agent notes this test thread has parsed since the last call.
#[cfg(test)]
pub(crate) fn take_agent_note_parses() -> Vec<String> {
    AGENT_NOTE_PARSES.with(RefCell::take)
}

// ---------------------------------------------------------------------------
// Facts
// ---------------------------------------------------------------------------

/// One agent link on a task's own line.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct AgentLinkFact {
    /// The linked note's path without `.md`.
    pub(crate) path: String,
    /// The link's alias without its robot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<String>,
}

impl AgentLinkFact {
    pub(crate) fn note_path(&self) -> &str {
        &self.path
    }

    pub(crate) fn stem(&self) -> &str {
        stem(&self.path)
    }
}

pub(crate) fn line_links_in(line: &str, folder: &str) -> Vec<AgentLinkFact> {
    // Cheap, and false for almost every task line.
    if !line.contains(folder) {
        return Vec::new();
    }
    agent_link_spans(line, folder)
        .into_iter()
        .map(|span| AgentLinkFact {
            path: span.note_path().to_string(),
            name: span.name,
        })
        .collect()
}

/// What one agent note says about the task it works on, plus its parsed run
/// state for task marks.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct AgentNoteFact {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bead: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    for_bead: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    task: Option<AgentTaskFact>,
    /// `state_since` in epoch milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    state_since: Option<i64>,
    /// Parsed agent-chip run state for task marks, when frontmatter is a
    /// readable run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    run: Option<Run>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct AgentTaskFact {
    /// The link's note as written, without `.md`.
    note: String,
    block_id: String,
}

fn parse_agent_note_file(
    path: &Path,
    relative: &str,
    bytes: &[u8],
) -> Result<Vec<AgentNoteFact>, vault_cache::CacheError> {
    #[cfg(test)]
    AGENT_NOTE_PARSES.with(|parses| {
        parses.borrow_mut().push(relative.to_string());
    });
    #[cfg(not(test))]
    let _ = relative;
    let contents = std::str::from_utf8(bytes).map_err(|error| {
        vault_cache::CacheError::new(
            path,
            io::Error::new(io::ErrorKind::InvalidData, error),
        )
    })?;
    Ok(parse_agent_note(contents).into_iter().collect())
}

/// Damaged frontmatter yields no fact, so only this note's facts are lost.
fn parse_agent_note(contents: &str) -> Option<AgentNoteFact> {
    let mapping = frontmatter_mapping(contents).ok()?;
    let run = match read_run_from_mapping(&mapping) {
        Reading::Run(run) => Some(run),
        Reading::NotARun | Reading::Unreadable => None,
    };
    Some(AgentNoteFact {
        agent: scalar(&mapping, "agent"),
        bead: scalar(&mapping, "bead"),
        for_bead: scalar(&mapping, "for_bead"),
        task: scalar(&mapping, "task").and_then(|link| {
            let (note, block_id) = parse_task_link(&link)?;
            Some(AgentTaskFact {
                note: note.to_string(),
                block_id: block_id.to_string(),
            })
        }),
        state_since: scalar(&mapping, "state_since").and_then(|since| {
            DateTime::parse_from_rfc3339(&since)
                .ok()
                .map(|instant| instant.timestamp_millis())
        }),
        run,
    })
}

fn scalar(mapping: &Mapping, key: &str) -> Option<String> {
    let text = match mapping.get(key)? {
        Value::String(text) => text.trim().to_string(),
        Value::Number(number) if !number.is_f64() => number.to_string(),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

// ---------------------------------------------------------------------------
// Index
// ---------------------------------------------------------------------------

/// Every agent note's facts, by path and by the task it names.
#[derive(Debug, Default)]
pub(crate) struct TaskAgentIndex {
    bob_dir: PathBuf,
    folder: String,
    by_path: HashMap<String, AgentNoteFact>,
    /// Agent note paths by the block ID of their `task:`, newest
    /// `state_since` first, then by path; undated notes last.
    by_block_id: HashMap<String, Vec<String>>,
    /// The vault's notes that a bare `task:` name could mean, listed only
    /// when a task needs them.
    notes: OnceCell<NoteIndex>,
}

impl TaskAgentIndex {
    fn load_in(bob_dir: &Path, folder: &str) -> Self {
        let folder = folder.trim_end_matches('/');
        let mut index = Self {
            bob_dir: bob_dir.to_path_buf(),
            folder: folder.to_string(),
            ..Self::default()
        };
        let folder_path = bob_dir.join(folder);
        if !fs::symlink_metadata(&folder_path)
            .is_ok_and(|meta| meta.file_type().is_dir())
        {
            return index;
        }
        let paths = agent_note_paths(&folder_path);
        if paths.is_empty() {
            return index;
        }
        let load = if ob::completion_is_read_only() {
            vault_cache::load_namespace_lenient_read_only
        } else {
            vault_cache::load_namespace_lenient
        };
        // Per-file errors only cost that note its facts: its task keeps the
        // name and stem on its own line.
        let facts: BTreeMap<String, Vec<AgentNoteFact>> = load(
            bob_dir,
            &paths,
            AGENT_NOTE_NAMESPACE,
            AGENT_NOTE_SCHEMA,
            AGENT_NOTE_INPUT,
            parse_agent_note_file,
        )
        .map(|(facts, _)| facts)
        .unwrap_or_default();

        for (relative, facts) in facts {
            let Some(fact) = facts.into_iter().next() else {
                continue;
            };
            let path = without_extension(&relative).to_string();
            if let Some(task) = &fact.task {
                index
                    .by_block_id
                    .entry(task.block_id.clone())
                    .or_default()
                    .push(path.clone());
            }
            index.by_path.insert(path, fact);
        }
        for paths in index.by_block_id.values_mut() {
            paths.sort_by_cached_key(|path| {
                let since = index.by_path[path].state_since;
                (since.is_none(), Reverse(since), path.clone())
            });
        }
        index
    }

    /// Cached run readings for `distinct_notes` (vault-relative paths without
    /// `.md`), read directly from memory with zero filesystem I/O.
    pub(crate) fn readings_for(
        &self,
        distinct_notes: &BTreeSet<String>,
    ) -> HashMap<String, Reading> {
        let mut readings = HashMap::with_capacity(distinct_notes.len());
        for note_path in distinct_notes {
            let reading = self
                .by_path
                .get(note_path)
                .and_then(|fact| fact.run.as_ref())
                .map_or(Reading::Unreadable, |run| Reading::Run(run.clone()));
            readings.insert(note_path.clone(), reading);
        }
        readings
    }

    /// One task's agent IDs, best first. `links` are the agent links on its
    /// line. `vault` is an index of every vault note, when the caller holds
    /// one.
    pub(crate) fn ids_for(
        &self,
        note_path: &str,
        block_id: Option<&str>,
        links: &[AgentLinkFact],
        vault: Option<&NoteIndex>,
    ) -> Vec<String> {
        let mut ids = IdList::default();
        for link in links {
            let fact = self.by_path.get(&link.path);
            ids.push(fact.and_then(|fact| fact.bead.as_deref()));
            ids.push(link.name.as_deref());
            ids.push(Some(stem(&link.path)));
            ids.push(fact.and_then(|fact| fact.for_bead.as_deref()));
        }
        let named = block_id.and_then(|id| self.by_block_id.get(id));
        for path in named.into_iter().flatten() {
            let fact = &self.by_path[path];
            let names_task = fact.task.as_ref().is_some_and(|task| {
                self.names_note(&task.note, note_path, vault)
            });
            if names_task {
                ids.push(fact.bead.as_deref());
                ids.push(fact.agent.as_deref());
                ids.push(Some(stem(path)));
                ids.push(fact.for_bead.as_deref());
            }
        }
        ids.ids
    }

    /// Agent IDs for every task of one scanned note, by zero-based line.
    /// Tasks without any are left out.
    pub(crate) fn ids_by_line(
        &self,
        note_path: &str,
        contents: &str,
        scan: &NoteTaskScan,
    ) -> LineAgentIds {
        let lines: Vec<&str> = contents.lines().collect();
        scan.tasks()
            .iter()
            .filter_map(|task| {
                let line = lines.get(task.line_index).copied()?;
                let ids = self.ids_for(
                    note_path,
                    task.block_id.as_deref(),
                    &line_links_in(line, &self.folder),
                    None,
                );
                (!ids.is_empty()).then_some((task.line_index, ids))
            })
            .collect()
    }

    /// Whether a `task:` link's note is `note_path`. A path names exactly
    /// that note. A bare name resolves as any vault link does, and one that
    /// several notes share names none of them.
    fn names_note(
        &self,
        target: &str,
        note_path: &str,
        vault: Option<&NoteIndex>,
    ) -> bool {
        let note = without_extension(note_path);
        if target == note {
            return true;
        }
        if target.contains('/')
            || target.to_lowercase() != stem(note).to_lowercase()
        {
            return false;
        }
        let notes = vault.unwrap_or_else(|| self.bare_named_notes());
        notes.resolve(None, target).as_deref() == Some(Path::new(note_path))
    }

    /// Every vault note that shares its name with a bare `task:` link.
    fn bare_named_notes(&self) -> &NoteIndex {
        self.notes.get_or_init(|| {
            let names: HashSet<String> = self
                .by_path
                .values()
                .filter_map(|fact| fact.task.as_ref())
                .filter(|task| !task.note.contains('/'))
                .map(|task| task.note.to_lowercase())
                .collect();
            if names.is_empty() {
                return NoteIndex::from_paths([]);
            }
            NoteIndex::from_paths(
                capture_dependency_tasks::vault_note_paths_named(
                    &self.bob_dir,
                    &|name| {
                        Path::new(name)
                            .file_stem()
                            .and_then(OsStr::to_str)
                            .is_some_and(|stem| {
                                names.contains(&stem.to_lowercase())
                            })
                    },
                ),
            )
        })
    }
}

/// Agent IDs by zero-based task line.
pub(crate) type LineAgentIds = HashMap<usize, Vec<String>>;

/// IDs in order, without repeats that differ only in case.
#[derive(Default)]
struct IdList {
    ids: Vec<String>,
    seen: HashSet<String>,
}

impl IdList {
    fn push(&mut self, id: Option<&str>) {
        if let Some(id) = id.map(str::trim).filter(|id| !id.is_empty())
            && self.seen.insert(id.to_lowercase())
        {
            self.ids.push(id.to_string());
        }
    }
}

/// `<folder>/<YYYY>/*.md`, sorted. A directory that cannot be read has no
/// notes.
fn agent_note_paths(folder: &Path) -> Vec<PathBuf> {
    let years = entries(folder, |name, kind| {
        kind.is_dir()
            && name.len() == 4
            && name.bytes().all(|byte| byte.is_ascii_digit())
    });
    years
        .iter()
        .flat_map(|year| {
            entries(year, |name, kind| {
                kind.is_file()
                    && !name.starts_with('.')
                    && name.ends_with(".md")
            })
        })
        .collect()
}

fn entries(
    directory: &Path,
    keep: impl Fn(&str, &fs::FileType) -> bool,
) -> Vec<PathBuf> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            entry
                .file_type()
                .is_ok_and(|kind| keep(&name, &kind))
                .then_some(name)
        })
        .collect();
    names.sort();
    names.iter().map(|name| directory.join(name)).collect()
}

fn without_extension(path: &str) -> &str {
    path.strip_suffix(".md").unwrap_or(path)
}

fn stem(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

thread_local! {
    /// One capture request's index. Served and stored only inside a
    /// `RequestScope`, like the resolver index beside it.
    static REQUEST_INDEX: RefCell<Option<(PathBuf, Rc<TaskAgentIndex>)>> =
        const { RefCell::new(None) };
}

/// Forget the request's index. Called when a request scope opens or closes.
pub(crate) fn clear_request_index() {
    REQUEST_INDEX.with(|slot| *slot.borrow_mut() = None);
}

/// The index for this request, loaded on first use.
pub(crate) fn shared(bob_dir: &Path) -> Rc<TaskAgentIndex> {
    let folder = current_agents_folder();
    held_index(bob_dir, &folder).unwrap_or_else(|| {
        hold_index(bob_dir, TaskAgentIndex::load_in(bob_dir, &folder))
    })
}

/// Run `work` while another thread loads the index, for a reader that has
/// notes to scan first and archived tasks to name. Those need the vault's
/// note names, whose directory walk would otherwise be most of the wait.
pub(crate) fn shared_after<T>(
    bob_dir: &Path,
    work: impl FnOnce() -> T,
) -> (T, Rc<TaskAgentIndex>) {
    let folder = current_agents_folder();
    if let Some(index) = held_index(bob_dir, &folder) {
        return (work(), index);
    }
    #[cfg(test)]
    {
        // Thread-local test overrides (`TestEnvGuard`, read-only guards,
        // cache counters) live on the current thread.
        let done = work();
        let index = TaskAgentIndex::load_in(bob_dir, &folder);
        index.bare_named_notes();
        (done, hold_index(bob_dir, index))
    }
    #[cfg(not(test))]
    {
        let (done, index) = thread::scope(|scope| {
            let folder_ref = &folder;
            let index = scope.spawn(move || {
                let index = TaskAgentIndex::load_in(bob_dir, folder_ref);
                index.bare_named_notes();
                index
            });
            (work(), index.join().unwrap_or_default())
        });
        (done, hold_index(bob_dir, index))
    }
}

/// Load run readings for only `distinct_notes` (vault-relative paths without
/// `.md`) through the shared `agent-note-facts` cache, without walking all
/// agent notes or evicting other cached entries. Reuses a held request index
/// when one is already loaded.
pub(crate) fn load_runs_subset(
    bob_dir: &Path,
    folder: &str,
    distinct_notes: &BTreeSet<String>,
) -> HashMap<String, Reading> {
    if distinct_notes.is_empty() {
        return HashMap::new();
    }
    if let Some(index) = held_index(bob_dir, folder) {
        return index.readings_for(distinct_notes);
    }
    let Ok(canonical_root) = fs::canonicalize(bob_dir) else {
        return HashMap::new();
    };
    let mut valid_paths: Vec<PathBuf> = Vec::new();
    for note_path in distinct_notes {
        let rel = PathBuf::from(format!("{note_path}.md"));
        if exact_file(&canonical_root, &rel).is_some() {
            valid_paths.push(bob_dir.join(rel));
        }
    }
    if valid_paths.is_empty() {
        return HashMap::new();
    }
    valid_paths.sort();
    valid_paths.dedup();

    let (facts_by_path, _errors) = if ob::completion_is_read_only() {
        vault_cache::load_namespace_subset_lenient_read_only(
            bob_dir,
            &valid_paths,
            AGENT_NOTE_NAMESPACE,
            AGENT_NOTE_SCHEMA,
            AGENT_NOTE_INPUT,
            parse_agent_note_file,
        )
    } else {
        vault_cache::load_namespace_subset_lenient(
            bob_dir,
            &valid_paths,
            AGENT_NOTE_NAMESPACE,
            AGENT_NOTE_SCHEMA,
            AGENT_NOTE_INPUT,
            parse_agent_note_file,
        )
    }
    .unwrap_or_else(|_| (Default::default(), Vec::new()));

    let mut readings = HashMap::with_capacity(facts_by_path.len());
    for (relative, mut entries) in facts_by_path {
        let note_key = without_extension(&relative).to_owned();
        let reading = match entries.pop().and_then(|entry| entry.run) {
            Some(run) => Reading::Run(run),
            None => Reading::Unreadable,
        };
        readings.insert(note_key, reading);
    }
    readings
}

fn held_index(bob_dir: &Path, folder: &str) -> Option<Rc<TaskAgentIndex>> {
    let folder = folder.trim_end_matches('/');
    REQUEST_INDEX.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|(root, index)| root == bob_dir && index.folder == folder)
            .map(|(_, index)| Rc::clone(index))
    })
}

fn hold_index(bob_dir: &Path, index: TaskAgentIndex) -> Rc<TaskAgentIndex> {
    let index = Rc::new(index);
    if request_scope::is_active() {
        REQUEST_INDEX.with(|slot| {
            *slot.borrow_mut() =
                Some((bob_dir.to_path_buf(), Rc::clone(&index)));
        });
    }
    index
}

/// Agent IDs for a capture card's row, from its cleaned `text`, which keeps
/// the line's agent links. `moved_from` is the note a planned move takes the
/// task out of: until that move lands, agent notes still name it.
pub(crate) fn row_ids(
    bob_dir: &Path,
    note_path: &str,
    block_id: &str,
    text: &str,
    moved_from: Option<&str>,
) -> Vec<String> {
    let index = shared(bob_dir);
    let block_id = (!block_id.is_empty()).then_some(block_id);
    let mut ids = IdList::default();
    let links = line_links_in(text, &index.folder);
    for id in index.ids_for(note_path, block_id, &links, None) {
        ids.push(Some(&id));
    }
    if let Some(source) = moved_from {
        for id in index.ids_for(source, block_id, &[], None) {
            ids.push(Some(&id));
        }
    }
    ids.ids
}

// ---------------------------------------------------------------------------
// Rank
// ---------------------------------------------------------------------------

/// How well a typed term names an agent ID, 6 best, or `None` for a miss.
///
/// 6 is the ID, 5 the ID plus a child or role suffix, 4 a start that
/// reaches the number, 3 the number, 2 its start, and 1 a start of the
/// project part.
pub(crate) fn id_score(id: &str, term: &str) -> Option<u8> {
    let id = id.to_lowercase();
    let term = term.to_lowercase();
    if term.is_empty() {
        return None;
    }
    if term == id {
        return Some(6);
    }
    if let Some(rest) = term.strip_prefix(id.as_str())
        && (rest.starts_with('.') || rest.starts_with("--") || rest == "-")
    {
        return Some(5);
    }
    // Where the number starts: 0 for an ID that is only a number.
    let head = id.find('.').into_iter().chain(id.find("--")).min();
    let number_start = id[..head.unwrap_or(id.len())]
        .rfind('-')
        .map_or(0, |dash| dash + 1);
    let number = &id[number_start..];
    if number_start > 0 && term.len() > number_start && id.starts_with(&term) {
        return Some(4);
    }
    if number == term {
        return Some(3);
    }
    if number.starts_with(&term) {
        return Some(2);
    }
    id[..number_start].starts_with(&term).then_some(1)
}

/// The best score any of a task's IDs gives `term`.
pub(crate) fn best_id_score(ids: &[String], term: &str) -> Option<u8> {
    ids.iter().filter_map(|id| id_score(id, term)).max()
}

/// A picker query's terms. A lone robot is dropped, so a pasted
/// `🤖 sase-281` searches for `sase-281`.
pub(crate) fn query_terms(query: &str) -> impl Iterator<Item = &str> {
    query
        .split_whitespace()
        .filter(|term| *term != AGENT_LINK_GLYPH)
}

/// A task's place among a query's matches. A higher value is better:
/// the strongest ID score of 4 to 6 decides first, then the term total.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct TaskScore {
    strong_id: u8,
    total: u32,
}

impl TaskScore {
    /// Count one term, which must match an ID or an ordinary field.
    pub(crate) fn add_term(
        &mut self,
        id: Option<u8>,
        field: Option<u32>,
    ) -> Option<()> {
        self.strong_id = self.strong_id.max(strong(id));
        self.total += field.max(id.map(u32::from))?;
        Some(())
    }

    /// The strongest ID score of 4 to 6, or 0. Pickers with an order of
    /// their own put this ahead of it.
    pub(crate) fn strong_id(self) -> u8 {
        self.strong_id
    }
}

fn strong(id: Option<u8>) -> u8 {
    id.filter(|score| *score >= STRONG_ID_SCORE).unwrap_or(0)
}

/// A match in a picker that compares the whole query with each field.
/// Lower is better: the strongest ID match, then the picker's own `rank`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct WholeQueryMatch {
    pub(crate) strong_id: Reverse<u8>,
    pub(crate) rank: u8,
}

impl WholeQueryMatch {
    /// How every task matches an empty query. Callers check for one before
    /// they build search fields.
    pub(crate) const ANY: Self = Self {
        strong_id: Reverse(0),
        rank: 0,
    };
}

/// Rank one task for a picker that searches for its whole query. `field`
/// ranks a lowercase text against the task's fields, 0 best, and `weak_id`
/// says where an ID score of 1 to 3 belongs on that scale.
///
/// A query that names an ID is read term by term instead, and every term
/// must match. Other queries keep the picker's own answer.
pub(crate) fn match_whole_query(
    query: &str,
    ids: &[String],
    field: impl Fn(&str) -> Option<u8>,
    weak_id: impl Fn(u8) -> u8,
) -> Option<WholeQueryMatch> {
    let query = query.to_lowercase();
    let whole = if query.contains(AGENT_LINK_GLYPH) {
        query_terms(&query).collect::<Vec<_>>().join(" ")
    } else {
        query.clone()
    };
    let plain = field(&whole).map(|rank| WholeQueryMatch {
        strong_id: Reverse(0),
        rank,
    });
    by_id(&query, ids, field, weak_id)
        .into_iter()
        .chain(plain)
        .min()
}

/// [`match_whole_query`] for a picker that lists prefix matches ahead of
/// substring matches. A weak ID match joins the prefix matches.
pub(crate) fn match_prefix_or_substring(
    query: &str,
    ids: &[String],
    fields: &[String],
) -> Option<WholeQueryMatch> {
    let fields: Vec<String> =
        fields.iter().map(|field| field.to_lowercase()).collect();
    let rank = |text: &str| {
        if fields.iter().any(|field| field.starts_with(text)) {
            Some(0)
        } else {
            fields.iter().any(|field| field.contains(text)).then_some(1)
        }
    };
    match_whole_query(query, ids, rank, |_| 0)
}

/// The match when at least one term names an ID and every term matches.
fn by_id(
    query: &str,
    ids: &[String],
    field: impl Fn(&str) -> Option<u8>,
    weak_id: impl Fn(u8) -> u8,
) -> Option<WholeQueryMatch> {
    if ids.is_empty() {
        return None;
    }
    let mut strongest = 0;
    let mut rank = 0;
    let mut names_id = false;
    for term in query_terms(query) {
        let id = best_id_score(ids, term);
        names_id |= id.is_some();
        strongest = strongest.max(strong(id));
        let by_id = id.map(|score| weak_id(score.min(3)));
        rank = rank.max(by_id.into_iter().chain(field(term)).min()?);
    }
    names_id.then_some(WholeQueryMatch {
        strong_id: Reverse(strongest),
        rank,
    })
}

#[cfg(test)]
mod tests;
