//! The references behind today's Task Links, for `bob plan -f json`.
//!
//! Contract: `docs/plan.md` § Daily references. Each row names one library
//! note, the ledger link or snooze that brought it in, and the task that link
//! names. A reference qualifies through its own reading task (or a chapter of
//! its book), or through one relation or dependency between the linked task
//! and a reading task. Everything here is read-only and silent: a target that
//! cannot be resolved is skipped, never linted.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use serde::Serialize;

use super::super::{
    agents, capture_pomodoro_start, capture_pomodoros, markdown,
    note_tasks::{self, BlockIdLookup, NoteTaskScan, NoteTaskSettings},
    ref_library, ref_tasks,
    snooze::state::ClassifiedRow,
    task_dependencies::{
        blocks::{blocks_children_of, BlocksLine},
        is_archive_path,
        parse::dependency_child_of,
        DependencyLine,
    },
    task_relations::{
        parse::{linked_from_children_of, links_children_of},
        LinkedFromLine, LinksLine, RelationEntryKind,
    },
    vault_links::{target_to_markdown_path, VaultLinkResolver},
};

/// How a link leads to its reference. The order is the preference between two
/// links in one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Via {
    ReadingTask,
    Relation,
}

/// Where today's note holds the link, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Place {
    Open,
    Snoozed,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DailyRefTask {
    pub(crate) path: String,
    pub(crate) block_id: String,
    pub(crate) title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DailyRef {
    #[serde(rename = "ref")]
    pub(crate) reference: String,
    pub(crate) via: Via,
    pub(crate) place: Place,
    pub(crate) pomodoro: Option<String>,
    pub(crate) time_range: Option<String>,
    pub(crate) wake_at: Option<String>,
    /// One-based line of the link or the snooze.
    pub(crate) ledger_line: usize,
    pub(crate) task: DailyRefTask,
}

/// One Task Link in today's note, before its task is looked up.
struct Listed {
    place: Place,
    pomodoro: Option<String>,
    time_range: Option<String>,
    wake_at: Option<String>,
    ledger_line: usize,
    path: PathBuf,
    block_id: String,
}

/// Every reference behind today's links, one row each, in display order.
/// `snoozed` holds the rows the snoozed forecast already classified.
pub(crate) fn daily_refs(
    bob_dir: &Path,
    daily_relative: &str,
    contents: &str,
    resolver: &VaultLinkResolver,
    snoozed: &[ClassifiedRow],
) -> Vec<DailyRef> {
    let day_path = Path::new(daily_relative);
    let vault = Vault::new(bob_dir, day_path, contents, resolver);
    let mut rows = Vec::new();
    for listed in listed_tasks(&vault, day_path, contents, snoozed) {
        let Some(task) = vault.task(&listed.path, &listed.block_id) else {
            continue;
        };
        let (via, references) = match task.kind {
            TaskKind::Reading(reference) => {
                (Via::ReadingTask, reference.into_iter().collect())
            }
            TaskKind::Other => (
                Via::Relation,
                vault.related_references(&listed.path, &listed.block_id),
            ),
        };
        for reference in references {
            rows.push(DailyRef {
                reference,
                via,
                place: listed.place,
                pomodoro: listed.pomodoro.clone(),
                time_range: listed.time_range.clone(),
                wake_at: listed.wake_at.clone(),
                ledger_line: listed.ledger_line,
                task: DailyRefTask {
                    path: forward_slashes(&listed.path),
                    block_id: listed.block_id.clone(),
                    title: task.title.clone(),
                },
            });
        }
    }
    one_row_per_reference(rows)
}

/// Keep the best link to each reference, where it stands in the list.
fn one_row_per_reference(rows: Vec<DailyRef>) -> Vec<DailyRef> {
    let mut best: BTreeMap<&str, (Place, Via, usize)> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        let rank = (row.place, row.via, index);
        best.entry(&row.reference)
            .and_modify(|current| *current = rank.min(*current))
            .or_insert(rank);
    }
    let kept: BTreeSet<usize> =
        best.into_values().map(|(_, _, index)| index).collect();
    rows.into_iter()
        .enumerate()
        .filter_map(|(index, row)| kept.contains(&index).then_some(row))
        .collect()
}

/// Today's links in display order: open Pomodoros in ledger order, snoozes by
/// wake time, then closed Pomodoros from the latest start to the earliest.
fn listed_tasks(
    vault: &Vault<'_>,
    day_path: &Path,
    contents: &str,
    snoozed: &[ClassifiedRow],
) -> Vec<Listed> {
    let scan = capture_pomodoro_start::prepare_session_scan(contents);
    let mut open = Vec::new();
    let mut closed = Vec::new();
    for entry in capture_pomodoros::scan(contents).entries {
        let is_open = entry.state == capture_pomodoros::PomodoroState::Open;
        let place = if is_open { Place::Open } else { Place::Closed };
        let links = capture_pomodoro_start::session_links_from_scan(
            &scan,
            entry.line - 1,
        );
        let listed = links.into_iter().filter_map(|link| {
            Some(Listed {
                place,
                pomodoro: entry.name.clone(),
                time_range: entry.time_range.clone(),
                wake_at: None,
                ledger_line: link.ledger_line,
                path: vault.resolve(day_path, link.path_part.trim())?,
                block_id: link.block_id,
            })
        });
        if is_open {
            open.extend(listed);
        } else {
            closed.extend(listed);
        }
    }
    // Both sorts are stable, so ties keep their order in the note. An untimed
    // session has no start, and `None` sorts below every start.
    closed.sort_by(|left: &Listed, right: &Listed| {
        start_of(right).cmp(&start_of(left))
    });
    let mut asleep: Vec<&ClassifiedRow> =
        snoozed.iter().filter(|row| row.state.is_live()).collect();
    asleep.sort_by_key(|row| row.minutes);
    let asleep = asleep.into_iter().filter_map(|row| {
        let identity = row.identity.clone()?;
        Some(Listed {
            place: Place::Snoozed,
            pomodoro: None,
            time_range: None,
            wake_at: row.hhmm.clone(),
            ledger_line: row.line,
            path: identity.route,
            block_id: identity.block_id,
        })
    });
    open.into_iter().chain(asleep).chain(closed).collect()
}

fn start_of(listed: &Listed) -> Option<&str> {
    let (start, _) = listed.time_range.as_deref()?.split_once('-')?;
    Some(start)
}

fn forward_slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

struct LinkedTask {
    title: String,
    kind: TaskKind,
}

enum TaskKind {
    /// A reading task or a book chapter, with its library note when the link
    /// to it still resolves.
    Reading(Option<String>),
    Other,
}

/// One note this pass touched, read and scanned once.
struct Note {
    text: String,
    scan: NoteTaskScan,
    fenced: BTreeSet<usize>,
    /// Raw link target of each `#ref` task, by zero-based line.
    reading_targets: BTreeMap<usize, Option<String>>,
}

impl Note {
    fn new(text: String, settings: &NoteTaskSettings) -> Self {
        let scan = note_tasks::scan(&text, settings);
        let lines: Vec<&str> = text.lines().collect();
        let fenced = markdown::fenced_lines(&lines, 0..lines.len());
        let reading_targets = ref_tasks::parse_task_file_fact(&text)
            .candidates
            .into_iter()
            .map(|candidate| (candidate.line_index, candidate.target_raw))
            .collect();
        Self {
            text,
            scan,
            fenced,
            reading_targets,
        }
    }

    fn line(&self, index: usize) -> &str {
        self.text.lines().nth(index).unwrap_or("")
    }

    /// Whether the line is this note's own `^ref` tracker.
    fn is_tracker(&self, index: usize) -> bool {
        let line = self.line(index);
        if ref_tasks::parse_tracker_line(line).is_none() {
            return false;
        }
        let lines: Vec<&str> = self.text.lines().collect();
        let body_start = markdown::strictly_closed_frontmatter_end(&lines)
            .map_or(0, |end| end + 1);
        index >= body_start
            && ref_tasks::find_trackers(&lines[body_start..].join("\n"))
                .iter()
                .any(|hit| hit.line == line.trim())
    }
}

/// The two authored lines that generated lines mirror.
#[derive(Clone, Copy)]
enum Authored {
    Links,
    DependsOn,
}

struct Vault<'a> {
    bob_dir: &'a Path,
    ref_dir: PathBuf,
    resolver: &'a VaultLinkResolver,
    settings: NoteTaskSettings,
    notes: RefCell<BTreeMap<PathBuf, Option<Rc<Note>>>>,
}

impl<'a> Vault<'a> {
    fn new(
        bob_dir: &'a Path,
        day_path: &Path,
        day: &str,
        resolver: &'a VaultLinkResolver,
    ) -> Self {
        let settings = note_tasks::read_settings(bob_dir);
        let day = Rc::new(Note::new(day.to_string(), &settings));
        Self {
            bob_dir,
            ref_dir: ref_library::configured_ref_dir(bob_dir),
            resolver,
            settings,
            notes: RefCell::new(BTreeMap::from([(
                day_path.to_path_buf(),
                Some(day),
            )])),
        }
    }

    fn note(&self, path: &Path) -> Option<Rc<Note>> {
        if let Some(known) = self.notes.borrow().get(path) {
            return known.clone();
        }
        let note = fs::read_to_string(self.bob_dir.join(path))
            .ok()
            .map(|text| Rc::new(Note::new(text, &self.settings)));
        self.notes
            .borrow_mut()
            .insert(path.to_path_buf(), note.clone());
        note
    }

    /// The note a link target names. An explicit archive path never falls
    /// back to a note with the same name elsewhere.
    fn resolve(&self, from: &Path, target: &str) -> Option<PathBuf> {
        if !target.is_empty() {
            let candidate = target_to_markdown_path(target)?;
            if is_archive_path(&candidate) {
                return self
                    .bob_dir
                    .join(&candidate)
                    .is_file()
                    .then_some(candidate);
            }
        }
        self.resolver
            .resolve(from, target)
            .path()
            .map(Path::to_path_buf)
    }

    /// The task with this block ID, unless the ID is missing or repeated.
    fn task(&self, path: &Path, block_id: &str) -> Option<LinkedTask> {
        let note = self.note(path)?;
        let (line, description) = match note.scan.by_block_id(block_id) {
            BlockIdLookup::Found(task) => {
                (task.line_index, task.description.clone())
            }
            // An old tracker can lack `#task`.
            BlockIdLookup::NotATask { line_index, .. }
                if note.is_tracker(line_index) =>
            {
                let line = note.line(line_index);
                let body = line.split_once("] ").map_or("", |(_, body)| body);
                let description =
                    note_tasks::clean_description(body, "", Some(block_id));
                (line_index, description)
            }
            BlockIdLookup::NotATask { .. }
            | BlockIdLookup::Duplicate(_)
            | BlockIdLookup::Missing => return None,
        };
        Some(LinkedTask {
            title: agents::waits::title_of(
                &description,
                agents::links::configured_folder(),
            ),
            kind: self.kind(path, &note, line),
        })
    }

    fn kind(&self, path: &Path, note: &Note, line: usize) -> TaskKind {
        if let Some(target) = note.reading_targets.get(&line) {
            return TaskKind::Reading(
                target.as_deref().and_then(|raw| self.library_note(raw)),
            );
        }
        if note.is_tracker(line) {
            if let Some(reference) = self.member(path) {
                return TaskKind::Reading(Some(reference));
            }
        } else if note
            .line(line)
            .split_whitespace()
            .any(|token| token.eq_ignore_ascii_case("#chapter"))
            && let BlockIdLookup::Found(book) = note.scan.by_block_id("prj")
            && let Some(target) = note.reading_targets.get(&book.line_index)
        {
            return TaskKind::Reading(
                target.as_deref().and_then(|raw| self.library_note(raw)),
            );
        }
        TaskKind::Other
    }

    /// The library note a reading task's raw link names, by path or by a
    /// unique file stem.
    fn library_note(&self, target: &str) -> Option<String> {
        if target.is_empty() {
            return None;
        }
        if !target.contains(['/', '\\']) {
            let mut members = self
                .resolver
                .note_index()
                .basename_candidates(target)
                .into_iter()
                .filter_map(|path| self.member(&path));
            let only = members.next()?;
            return members.next().is_none().then_some(only);
        }
        let path = target_to_markdown_path(target)?;
        self.member(&path).or_else(|| {
            let wanted = forward_slashes(&path).to_lowercase();
            self.resolver
                .note_index()
                .basename_candidates(target)
                .into_iter()
                .filter(|path| forward_slashes(path).to_lowercase() == wanted)
                .find_map(|path| self.member(&path))
        })
    }

    fn member(&self, path: &Path) -> Option<String> {
        ref_library::is_library_member_path(
            &self.ref_dir,
            &self.bob_dir.join(path),
        )
        .then(|| forward_slashes(path))
    }

    /// References whose reading task is one relation or dependency away from
    /// this task, in either direction, sorted.
    fn related_references(
        &self,
        path: &Path,
        block_id: &str,
    ) -> BTreeSet<String> {
        let mut references = BTreeSet::new();
        let Some(note) = self.note(path) else {
            return references;
        };
        let BlockIdLookup::Found(task) = note.scan.by_block_id(block_id) else {
            return references;
        };
        let line = task.line_index;
        for authored in [Authored::Links, Authored::DependsOn] {
            for (target, id) in authored_links(&note, line, authored) {
                if let Some((_, reference)) =
                    self.reading_task(path, &target, &id)
                {
                    references.insert(reference);
                }
            }
            for (target, id) in generated_links(&note, line, authored) {
                let Some((source, reference)) =
                    self.reading_task(path, &target, &id)
                else {
                    continue;
                };
                // A generated line can be stale, so the reading task's own
                // line has to link back to this task.
                if self.links_back(&source, &id, authored, (path, block_id)) {
                    references.insert(reference);
                }
            }
        }
        references
    }

    fn reading_task(
        &self,
        from: &Path,
        target: &str,
        block_id: &str,
    ) -> Option<(PathBuf, String)> {
        let path = self.resolve(from, target)?;
        let TaskKind::Reading(reference) = self.task(&path, block_id)?.kind
        else {
            return None;
        };
        Some((path, reference?))
    }

    fn links_back(
        &self,
        source: &Path,
        source_id: &str,
        authored: Authored,
        (path, block_id): (&Path, &str),
    ) -> bool {
        let Some(note) = self.note(source) else {
            return false;
        };
        let BlockIdLookup::Found(task) = note.scan.by_block_id(source_id)
        else {
            return false;
        };
        authored_links(&note, task.line_index, authored)
            .into_iter()
            .any(|(target, id)| {
                id == block_id
                    && self.resolve(source, &target).as_deref() == Some(path)
            })
    }
}

/// The task's own LINKS or DEPENDS ON targets as `(target, block ID)`.
fn authored_links(
    note: &Note,
    line: usize,
    authored: Authored,
) -> Vec<(String, String)> {
    let lines: Vec<&str> = note.text.lines().collect();
    match authored {
        Authored::Links => links_children_of(&lines, &note.fenced, line)
            .into_iter()
            .filter_map(|child| match child.parsed {
                LinksLine::Accepted { entries, .. } => Some(entries),
                _ => None,
            })
            .flatten()
            .map(|entry| (entry.target, entry.block_id))
            .collect(),
        Authored::DependsOn => {
            match dependency_child_of(&lines, &note.fenced, line)
                .map(|child| child.parsed)
            {
                Some(DependencyLine::Accepted { links, .. }) => links
                    .into_iter()
                    .map(|link| (link.target, link.block_id))
                    .collect(),
                _ => Vec::new(),
            }
        }
    }
}

/// The generated LINKED FROM or BLOCKS targets that mirror `authored`,
/// without text mentions.
fn generated_links(
    note: &Note,
    line: usize,
    authored: Authored,
) -> Vec<(String, String)> {
    let lines: Vec<&str> = note.text.lines().collect();
    match authored {
        Authored::Links => linked_from_children_of(&lines, &note.fenced, line)
            .into_iter()
            .filter_map(|child| match child.parsed {
                LinkedFromLine::Accepted { entries, .. } => Some(entries),
                _ => None,
            })
            .flatten()
            .filter(|entry| entry.kind == RelationEntryKind::Relation)
            .map(|entry| (entry.target, entry.block_id))
            .collect(),
        Authored::DependsOn => blocks_children_of(&lines, &note.fenced, line)
            .into_iter()
            .filter_map(|child| match child.parsed {
                BlocksLine::Accepted { links, .. } => Some(links),
                _ => None,
            })
            .flatten()
            .map(|link| (link.target, link.block_id))
            .collect(),
    }
}
