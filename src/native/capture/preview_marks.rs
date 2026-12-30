//! Task Link and task-title marks for `bob capture` previews.
//!
//! Computes `marks` (and `link_range` on dedicated `pomodoro_blocks[].lines[]`
//! Task Links) through [`TaskLinkMarks`], reusing batch-planner staged reads
//! and consulting disk at most once per untouched target, agent, or
//! clock-policy note.

use std::{
    cell::{LazyCell, OnceCell, RefCell},
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use chrono::NaiveDate;
use chrono_tz::Tz;

use super::*;
use crate::native::{
    capture_pomodoro_close::wikilink_tokens,
    config::AgentsConfig,
    env as bob_env, event_task, markdown,
    note_tasks::{BlockIdLookup, NoteTaskScan, NoteTaskSettings},
    pomodoro,
    pomodoro_homes::{
        effective_clock, DiskHomeSource, HomeResolver, HomeSource, NoteFacts,
    },
    snooze,
    task_link_marks::{
        self, EventTime, LedgerLink, Mark, NoteVersion, Row, TaskLinkMarks,
        TaskNote,
    },
    task_todos::{
        confirm::{mentions_agent, mentions_todo},
        display::NoteTodos,
    },
    vault_links::{LinkResolution, VaultLinkResolver},
    walks::agents::{exact_file, AgentNotes},
};

/// Accounting for tests verifying that preview marks never add unbounded reads
/// or scans and cost zero work on plain or irrelevant drafts.
#[cfg(test)]
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct PreviewMarksStats {
    /// Untouched vault notes read from disk by [`PreviewMarks`].
    pub(super) disk_note_reads: Vec<PathBuf>,
    /// Agent notes read from disk (at most one attempt per distinct path).
    pub(super) agent_reads: Vec<PathBuf>,
    /// Clock-policy notes read from disk (at most one per distinct path).
    pub(super) clock_reads: Vec<PathBuf>,
    /// `note_tasks::scan` passes performed inside [`PreviewMarks`].
    pub(super) note_scans: usize,
}

/// One parsed snapshot of a note at a specific [`NoteVersion`].
struct ParsedNote {
    text: String,
    version: NoteVersion,
    /// Byte offsets where each line starts, computed lazily for new-task blocks.
    starts: OnceCell<Vec<usize>>,
    scan: Rc<NoteTaskScan>,
    todos: OnceCell<Rc<NoteTodos>>,
}

impl ParsedNote {
    fn new(
        text: String,
        version: NoteVersion,
        scan: Rc<NoteTaskScan>,
        todos: Option<Rc<NoteTodos>>,
    ) -> Self {
        let cell = OnceCell::new();
        if let Some(todos) = todos {
            let _ = cell.set(todos);
        }
        Self {
            text,
            version,
            starts: OnceCell::new(),
            scan,
            todos: cell,
        }
    }

    fn todos(
        &self,
        settings: &NoteTaskSettings,
        empty: &Rc<NoteTodos>,
    ) -> Rc<NoteTodos> {
        Rc::clone(self.todos.get_or_init(|| {
            if !mentions_todo(&self.text) {
                Rc::clone(empty)
            } else {
                Rc::new(NoteTodos::read(&self.text, Some(&self.scan), settings))
            }
        }))
    }

    fn block_lines(&self, first: usize, end: usize) -> Vec<&str> {
        let starts = self.starts.get_or_init(|| {
            let ends = line_spans(&self.text).into_iter().map(|line| line.end);
            std::iter::once(0).chain(ends).collect()
        });
        let start = starts.get(first).copied();
        let block = start.and_then(|start| self.text.get(start..end));
        block.unwrap_or_default().lines().collect()
    }
}

/// Note-header source for off-clock resolution in previews: checks the batch's
/// staged/read notes first and falls back to disk at most once per path
/// (cached inside [`HomeResolver`]).
struct PreviewHomes {
    bob_dir: PathBuf,
    disk: DiskHomeSource,
    /// Shared map from absolute note path to its latest known text.
    texts: Rc<RefCell<HashMap<PathBuf, Option<String>>>>,
    #[cfg(test)]
    reads: Rc<RefCell<Vec<PathBuf>>>,
}

impl PreviewHomes {
    fn staged_new_target(&self, target: &str) -> Option<PathBuf> {
        let texts = self.texts.borrow();
        let rel_with_ext = if target.ends_with(".md") {
            target.to_owned()
        } else {
            format!("{target}.md")
        };
        let direct = self.bob_dir.join(rel_with_ext);
        if texts.get(&direct).is_some_and(Option::is_some) && !direct.is_file()
        {
            return Some(
                direct
                    .strip_prefix(&self.bob_dir)
                    .unwrap_or(&direct)
                    .to_path_buf(),
            );
        }
        if target.contains('/') || target.contains('\\') {
            return None;
        }
        let mut matches = texts
            .iter()
            .filter(|(path, contents)| {
                contents.is_some()
                    && !path.is_file()
                    && path.file_stem().is_some_and(|stem| stem == target)
            })
            .map(|(path, _)| {
                path.strip_prefix(&self.bob_dir)
                    .unwrap_or(path)
                    .to_path_buf()
            })
            .collect::<Vec<_>>();
        if matches.len() == 1 {
            matches.pop()
        } else {
            None
        }
    }
}

impl HomeSource for PreviewHomes {
    fn resolve(&self, current: &Path, target: &str) -> LinkResolution {
        if let Some(rel) = self.staged_new_target(target) {
            return LinkResolution::Found(rel);
        }
        self.disk.resolve(current, target)
    }

    fn read_facts(&self, path: &Path) -> Option<NoteFacts> {
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.bob_dir.join(path)
        };
        if let Some(known) = self.texts.borrow().get(&absolute) {
            return known.as_deref().map(NoteFacts::parse);
        }
        #[cfg(test)]
        self.reads.borrow_mut().push(path.to_path_buf());
        self.disk.read_facts(path)
    }
}

/// Batch-scoped marks engine for `bob capture`.
pub(super) struct PreviewMarks {
    bob_dir: PathBuf,
    settings: NoteTaskSettings,
    agents_config: AgentsConfig,
    /// Built lazily on the first row that can actually carry marks.
    engine: Option<TaskLinkMarks<'static, PreviewHomes>>,
    home_texts: Rc<RefCell<HashMap<PathBuf, Option<String>>>>,
    resolver: Option<VaultLinkResolver>,
    disk_notes: HashMap<PathBuf, Option<String>>,
    parsed: HashMap<(PathBuf, NoteVersion), Rc<ParsedNote>>,
    empty_todos: Rc<NoteTodos>,
    #[cfg(test)]
    disk_note_reads: Vec<PathBuf>,
    #[cfg(test)]
    agent_reads: Rc<RefCell<Vec<PathBuf>>>,
    #[cfg(test)]
    clock_reads: Rc<RefCell<Vec<PathBuf>>>,
    #[cfg(test)]
    note_scans: usize,
}

impl PreviewMarks {
    pub(super) fn new(
        bob_dir: &Path,
        settings: NoteTaskSettings,
        agents_config: AgentsConfig,
    ) -> Self {
        Self {
            bob_dir: bob_dir.to_path_buf(),
            settings,
            agents_config,
            engine: None,
            home_texts: Rc::new(RefCell::new(HashMap::new())),
            resolver: None,
            disk_notes: HashMap::new(),
            parsed: HashMap::new(),
            empty_todos: Rc::new(NoteTodos::default()),
            #[cfg(test)]
            disk_note_reads: Vec::new(),
            #[cfg(test)]
            agent_reads: Rc::new(RefCell::new(Vec::new())),
            #[cfg(test)]
            clock_reads: Rc::new(RefCell::new(Vec::new())),
            #[cfg(test)]
            note_scans: 0,
        }
    }

    #[cfg(test)]
    pub(super) fn stats(&self) -> PreviewMarksStats {
        PreviewMarksStats {
            disk_note_reads: self.disk_note_reads.clone(),
            agent_reads: self.agent_reads.borrow().clone(),
            clock_reads: self.clock_reads.borrow().clone(),
            note_scans: self.note_scans,
        }
    }

    fn engine_mut(&mut self) -> &mut TaskLinkMarks<'static, PreviewHomes> {
        if self.engine.is_none() {
            let zone = bob_env::configured_timezone()
                .or_else(snooze::host_timezone)
                .unwrap_or(Tz::UTC);
            let now = task_link_marks::now_in(zone);
            let root = fs::canonicalize(&self.bob_dir).ok();
            #[cfg(test)]
            let agent_reads = Rc::clone(&self.agent_reads);
            let agent_notes = AgentNotes::reading_with(
                &self.agents_config.folder,
                move |note: &Path| {
                    #[cfg(test)]
                    agent_reads.borrow_mut().push(note.to_path_buf());
                    fs::read_to_string(exact_file(root.as_ref()?, note)?).ok()
                },
            );
            let homes = HomeResolver::new(PreviewHomes {
                bob_dir: self.bob_dir.clone(),
                disk: DiskHomeSource::new(&self.bob_dir),
                texts: Rc::clone(&self.home_texts),
                #[cfg(test)]
                reads: Rc::clone(&self.clock_reads),
            });
            self.engine = Some(TaskLinkMarks::new(
                now,
                &self.agents_config,
                agent_notes,
                homes,
            ));
        }
        self.engine.as_mut().expect("engine initialized")
    }

    fn relative_path(&self, abs_path: &Path) -> PathBuf {
        abs_path
            .strip_prefix(&self.bob_dir)
            .unwrap_or(abs_path)
            .to_path_buf()
    }

    fn abs_path(&self, path: &Path) -> PathBuf {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.bob_dir.join(path)
        }
    }

    /// Read note text from `planner` if loaded, else read once from disk and
    /// cache it without touching `planner`.
    fn read_note_text(
        &mut self,
        planner: &CaptureBatchPlanner,
        abs_path: &Path,
    ) -> Option<String> {
        if let Some(staged) = planner.staged_text(abs_path) {
            return Some(staged.to_owned());
        }
        if let Some(cached) = self.disk_notes.get(abs_path) {
            return cached.clone();
        }
        #[cfg(test)]
        self.disk_note_reads.push(abs_path.to_path_buf());
        let text = fs::read_to_string(abs_path).ok();
        self.disk_notes.insert(abs_path.to_path_buf(), text.clone());
        self.home_texts
            .borrow_mut()
            .insert(abs_path.to_path_buf(), text.clone());
        text
    }

    /// Seed an already-computed scan (and optional `NoteTodos`) so later steps
    /// never scan the same `(path, text)` again.
    fn seed_note(
        &mut self,
        abs_path: &Path,
        text: &str,
        scan: Rc<NoteTaskScan>,
        todos: Option<Rc<NoteTodos>>,
    ) -> Rc<ParsedNote> {
        let version = NoteVersion::of(text);
        let key = (abs_path.to_path_buf(), version);
        if let Some(existing) = self.parsed.get(&key) {
            if let Some(todos) = todos {
                let _ = existing.todos.set(todos);
            }
            return Rc::clone(existing);
        }
        let parsed =
            Rc::new(ParsedNote::new(text.to_owned(), version, scan, todos));
        self.parsed.insert(key, Rc::clone(&parsed));
        parsed
    }

    fn parsed_note(&mut self, abs_path: &Path, text: &str) -> Rc<ParsedNote> {
        let version = NoteVersion::of(text);
        let key = (abs_path.to_path_buf(), version);
        if let Some(existing) = self.parsed.get(&key) {
            return Rc::clone(existing);
        }
        #[cfg(test)]
        {
            self.note_scans += 1;
        }
        let scan = Rc::new(note_tasks::scan(text, &self.settings));
        let parsed =
            Rc::new(ParsedNote::new(text.to_owned(), version, scan, None));
        self.parsed.insert(key, Rc::clone(&parsed));
        parsed
    }

    fn marks_for_parsed(
        &mut self,
        abs_path: &Path,
        parsed: &ParsedNote,
        line_index: usize,
        row: &Row,
    ) -> Vec<Mark> {
        let rel = self.relative_path(abs_path);
        let todos = parsed.todos(&self.settings, &self.empty_todos);
        let note = TaskNote {
            path: &rel,
            version: parsed.version,
            text: &parsed.text,
            scan: &parsed.scan,
            todos: &todos,
        };
        self.engine_mut().marks(&note, line_index, row)
    }

    // ------------------------------------------------- pre-change single rows

    /// Pre-change `Row::PreviewTitle` marks for `line_index` using an already
    /// computed scan (zero extra scans).
    pub(super) fn title_marks_with_scan(
        &mut self,
        abs_path: &Path,
        text: &str,
        scan: Rc<NoteTaskScan>,
        line_index: usize,
    ) -> Vec<Mark> {
        let Some(line) = text.lines().nth(line_index) else {
            return Vec::new();
        };
        if !line_may_have_title_marks(line, mentions_todo(text)) {
            return Vec::new();
        }
        let parsed = self.seed_note(abs_path, text, scan, None);
        self.marks_for_parsed(abs_path, &parsed, line_index, &Row::PreviewTitle)
    }

    /// Pre-change `Row::PreviewTitle` marks for `line_index` in `abs_path`
    /// read from `planner` (or disk if untouched).
    pub(super) fn title_marks_at_line(
        &mut self,
        planner: &CaptureBatchPlanner,
        abs_path: &Path,
        line_index: usize,
    ) -> Vec<Mark> {
        let Some(text) = self.read_note_text(planner, abs_path) else {
            return Vec::new();
        };
        let Some(line) = text.lines().nth(line_index) else {
            return Vec::new();
        };
        if !line_may_have_title_marks(line, mentions_todo(&text)) {
            return Vec::new();
        }
        let parsed = self.parsed_note(abs_path, &text);
        self.marks_for_parsed(abs_path, &parsed, line_index, &Row::PreviewTitle)
    }

    /// Pre-change `Row::PreviewTitle` marks for `block_id` in `abs_path`,
    /// loading `abs_path` through `planner.current_contents` when the caller
    /// is about to mutate that same note (zero duplicate opens).
    pub(super) fn title_marks_for_mutating_block_id(
        &mut self,
        planner: &mut CaptureBatchPlanner,
        abs_path: &Path,
        block_id: &str,
    ) -> Vec<Mark> {
        let Ok(Some(text)) = planner.current_contents(abs_path) else {
            return Vec::new();
        };
        self.title_marks_for_block_id_in_text(abs_path, &text, block_id, None)
    }

    fn title_marks_for_block_id_in_text(
        &mut self,
        abs_path: &Path,
        text: &str,
        block_id: &str,
        fallback_line: Option<usize>,
    ) -> Vec<Mark> {
        if !text_may_have_title_marks(text) {
            return Vec::new();
        }
        let parsed = self.parsed_note(abs_path, text);
        let line_index = if !block_id.is_empty() {
            match parsed.scan.by_block_id(block_id) {
                BlockIdLookup::Found(task) => Some(task.line_index),
                _ => fallback_line
                    .filter(|line| parsed.scan.task_at(*line).is_some()),
            }
        } else {
            fallback_line.filter(|line| parsed.scan.task_at(*line).is_some())
        };
        let Some(line_index) = line_index else {
            return Vec::new();
        };
        let Some(line) = text.lines().nth(line_index) else {
            return Vec::new();
        };
        if !line_may_have_title_marks(line, mentions_todo(text)) {
            return Vec::new();
        }
        self.marks_for_parsed(abs_path, &parsed, line_index, &Row::PreviewTitle)
    }

    fn title_marks_for_row(
        &mut self,
        planner: &CaptureBatchPlanner,
        note_path: &str,
        block_id: &str,
        fallback_line: Option<usize>,
    ) -> Vec<Mark> {
        if note_path.is_empty() {
            return Vec::new();
        }
        let abs = self.abs_path(Path::new(note_path));
        let Some(text) = self.read_note_text(planner, &abs) else {
            return Vec::new();
        };
        self.title_marks_for_block_id_in_text(
            &abs,
            &text,
            block_id,
            fallback_line,
        )
    }

    // --------------------------------------------------- close & start cards

    /// Attach pre-close `Row::PreviewTitle` marks to every resolved task row
    /// on a Pomodoro close card, before `stage_close_plan` mutates the tasks.
    pub(super) fn mark_close_tasks(
        &mut self,
        tasks: &mut [PomodoroCloseTaskJson],
        planner: &CaptureBatchPlanner,
    ) {
        for task in tasks {
            if !task.resolved {
                continue;
            }
            let Some(rel) = task.relative_target.as_deref() else {
                continue;
            };
            task.marks =
                self.title_marks_for_row(planner, rel, &task.block_id, None);
        }
    }

    /// Attach pre-start `Row::PreviewTitle` marks to every resolved queued or
    /// dropped task row on a Pomodoro start card.
    pub(super) fn mark_start_tasks(
        &mut self,
        tasks: &mut [PomodoroStartTaskJson],
        planner: &CaptureBatchPlanner,
    ) {
        for task in tasks {
            if !task.resolved {
                continue;
            }
            let Some(rel) = task.relative_target.as_deref() else {
                continue;
            };
            task.marks =
                self.title_marks_for_row(planner, rel, &task.block_id, None);
        }
    }

    // ------------------------------------- unblocked, still-blocked & offers

    /// Attach `Row::PreviewTitle` marks to every unblocked, keep-moving,
    /// relation-successor, offer, still-blocked, and relation-held row across
    /// the batch, after settle and `close_after` and BEFORE offer verdicts
    /// (`-x` / `-X`) mutate any offered task.
    pub(super) fn mark_offer_and_unblocked_rows(
        &mut self,
        items: &mut [PlannedCaptureItem],
        planner: &CaptureBatchPlanner,
    ) {
        for item in items {
            let result = &mut item.result;
            if let Some(complete) = result.task_complete.as_mut() {
                self.mark_unblocked_rows(&mut complete.unblocked, planner);
                self.mark_unblocked_rows(&mut complete.keep_moving, planner);
                self.mark_unblocked_rows(
                    &mut complete.relation_successors,
                    planner,
                );
                self.mark_still_blocked_rows(
                    &mut complete.still_blocked,
                    planner,
                );
                self.mark_relation_held_rows(
                    &mut complete.relation_held,
                    planner,
                );
            }
            if let Some(close) = result.pomodoro_close.as_mut() {
                self.mark_unblocked_rows(&mut close.unblocked, planner);
                self.mark_unblocked_rows(&mut close.keep_moving, planner);
                self.mark_unblocked_rows(
                    &mut close.relation_successors,
                    planner,
                );
                self.mark_still_blocked_rows(&mut close.still_blocked, planner);
                self.mark_relation_held_rows(&mut close.relation_held, planner);
            }
            if let Some(past) = result.pomodoro_past.as_mut() {
                self.mark_unblocked_rows(&mut past.close.unblocked, planner);
                self.mark_unblocked_rows(&mut past.close.keep_moving, planner);
                self.mark_unblocked_rows(
                    &mut past.close.relation_successors,
                    planner,
                );
                self.mark_still_blocked_rows(
                    &mut past.close.still_blocked,
                    planner,
                );
                self.mark_relation_held_rows(
                    &mut past.close.relation_held,
                    planner,
                );
            }
            for complete in &mut result.relation_completes {
                self.mark_unblocked_rows(
                    &mut complete.task_complete.unblocked,
                    planner,
                );
                self.mark_unblocked_rows(
                    &mut complete.task_complete.keep_moving,
                    planner,
                );
                self.mark_unblocked_rows(
                    &mut complete.task_complete.relation_successors,
                    planner,
                );
                self.mark_still_blocked_rows(
                    &mut complete.task_complete.still_blocked,
                    planner,
                );
                self.mark_relation_held_rows(
                    &mut complete.task_complete.relation_held,
                    planner,
                );
            }
            if let Some(project) = result.project_note.as_mut()
                && let Some(successors) = project.successors.as_mut()
            {
                self.mark_unblocked_rows(successors, planner);
            }
            if let Some(pull) = result.note_pull.as_mut() {
                self.mark_unblocked_rows(&mut pull.successors, planner);
            }
            self.mark_unblocked_rows(&mut result.relation_successors, planner);
            self.mark_relation_held_rows(&mut result.relation_held, planner);
            self.mark_unblocked_rows(
                &mut result.relation_merge_output.offer_rows,
                planner,
            );
        }
    }

    fn mark_unblocked_rows(
        &mut self,
        rows: &mut [TaskCompleteUnblockedJson],
        planner: &CaptureBatchPlanner,
    ) {
        for row in rows {
            if row
                .offer
                .as_ref()
                .is_some_and(|offer| offer.verdict.is_some())
            {
                continue;
            }
            row.marks = self.title_marks_for_row(
                planner,
                &row.note_path,
                &row.block_id,
                row.line.checked_sub(1),
            );
        }
    }

    fn mark_still_blocked_rows(
        &mut self,
        rows: &mut [TaskCompleteStillBlockedJson],
        planner: &CaptureBatchPlanner,
    ) {
        for row in rows {
            row.marks = self.title_marks_for_row(
                planner,
                &row.note_path,
                &row.block_id,
                row.line.checked_sub(1),
            );
        }
    }

    fn mark_relation_held_rows(
        &mut self,
        rows: &mut [RelationHeldJson],
        planner: &CaptureBatchPlanner,
    ) {
        for row in rows {
            row.marks = self.title_marks_for_row(
                planner,
                &row.note_path,
                &row.block_id,
                row.line.checked_sub(1),
            );
        }
    }

    // --------------------------------------------------------- project links

    /// Attach `Row::PreviewTitle` marks to `project_note.task_links` and
    /// `project_note.moved_tasks` from the final staged project note, after
    /// `refresh_project_links`.
    pub(super) fn mark_project_links(
        &mut self,
        items: &mut [PlannedCaptureItem],
        planner: &CaptureBatchPlanner,
    ) {
        for item in items {
            let Some(project) = item.result.project_note.as_mut() else {
                continue;
            };
            if project.task_links.is_empty() && project.moved_tasks.is_empty() {
                continue;
            }
            let abs = self.bob_dir.join(&project.basename);
            let Some(text) = self.read_note_text(planner, &abs) else {
                continue;
            };
            if !text_may_have_title_marks(&text) {
                continue;
            }
            for link in &mut project.task_links {
                link.marks = self.title_marks_for_block_id_in_text(
                    &abs,
                    &text,
                    &link.block_id,
                    None,
                );
            }
            for moved in &mut project.moved_tasks {
                let marks = self.title_marks_for_block_id_in_text(
                    &abs,
                    &text,
                    &moved.block_id,
                    moved.line.checked_sub(1),
                );
                moved.marks = marks.clone();
                if let Some(link) = moved.link.as_mut() {
                    link.marks = marks;
                }
            }
        }
    }

    // --------------------------------------------- final staged task_blocks

    /// Attach `Row::PreviewTitle` marks to the final (non-removed) task rows of
    /// `blocks` in `abs_path`, reusing the already-computed `scan` and any
    /// `NoteTodos` that [`StagedTodos`] already ran.
    pub(super) fn mark_task_blocks<'a>(
        &mut self,
        abs_path: &Path,
        final_text: &str,
        scan: Rc<NoteTaskScan>,
        cached_todos: Option<Rc<NoteTodos>>,
        blocks: impl Iterator<Item = &'a mut TaskBlockJson>,
    ) {
        // Seed the final scan unconditionally (zero cost) so later new-task or
        // pomodoro-block marking reuses it without rescanning.
        let parsed = self.seed_note(abs_path, final_text, scan, cached_todos);
        let blocks: Vec<_> = blocks
            .filter(|block| {
                block.lines.iter().filter(|row| is_final(row)).any(|row| {
                    row.todo.is_some()
                        || mentions_agent(&row.text)
                        || row.text.contains("[[")
                })
            })
            .collect();
        if blocks.is_empty() {
            return;
        }
        for block in blocks {
            let rows = block.lines.iter_mut().filter(|row| is_final(row));
            for (line, row) in (block.line - 1..).zip(rows) {
                if row.todo.is_none()
                    && !mentions_agent(&row.text)
                    && !row.text.contains("[[")
                {
                    continue;
                }
                if parsed.scan.task_at(line).is_none() {
                    continue;
                }
                row.marks = self.marks_for_parsed(
                    abs_path,
                    &parsed,
                    line,
                    &Row::PreviewTitle,
                );
            }
        }
    }

    // ------------------------------ final staged preview_rows & task_line

    /// Attach `Row::PreviewTitle` marks to newly created tasks' `preview_rows`
    /// and item-level `task_line` fallbacks, following [`todo_rows`] for
    /// placement and `task_blocks` deduplication.
    pub(super) fn mark_new_tasks(
        &mut self,
        tasks: &[NewTask],
        items: &mut [PlannedCaptureItem],
        blocks: &[TaskBlockJson],
        planner: &CaptureBatchPlanner,
        staged_todos: &StagedTodos,
    ) {
        if tasks.is_empty() {
            return;
        }
        let mut by_note: BTreeMap<PathBuf, Vec<&NewTask>> = BTreeMap::new();
        for task in tasks {
            by_note.entry(task.note.clone()).or_default().push(task);
        }
        let bob_dir = self.bob_dir.clone();
        let carded = LazyCell::new(|| carded_lines(blocks, &bob_dir));
        for (path, mut group) in by_note {
            let Some(text) = planner.staged_text(&path) else {
                continue;
            };
            group.retain(|task| {
                let result = &items[task.item].result;
                if result.preview_rows.is_empty() {
                    result.task_line_todos.pill.is_some()
                        || mentions_agent(&result.task_line)
                        || result.task_line.contains("[[")
                } else {
                    result.preview_rows.iter().any(|row| {
                        row.todo.is_some()
                            || mentions_agent(&row.text)
                            || row.text.contains("[[")
                    })
                }
            });
            if group.is_empty() {
                continue;
            }
            let parsed = if let Some((scan, todos)) =
                staged_todos.cached_note(&path, text)
            {
                self.seed_note(&path, text, scan, Some(todos))
            } else {
                self.parsed_note(&path, text)
            };
            let note_carded = carded.get(&path);
            for task in group {
                let result = &mut items[task.item].result;
                let found = match &task.found_by {
                    FoundBy::BlockId(id) => match parsed.scan.by_block_id(id) {
                        BlockIdLookup::Found(found) => Some(found),
                        _ => None,
                    },
                    FoundBy::Line(line) => parsed.scan.task_at(*line),
                };
                let Some(found) = found else {
                    continue;
                };
                let first = found.line_index;
                let block = parsed.block_lines(first, found.block_end);
                let is_carded = |line: usize| {
                    note_carded.is_some_and(|lines| lines.contains(&line))
                };
                if result.preview_rows.is_empty() {
                    if !is_carded(first)
                        && block.first() == Some(&result.task_line.as_str())
                    {
                        result.marks = self.marks_for_parsed(
                            &path,
                            &parsed,
                            first,
                            &Row::PreviewTitle,
                        );
                    }
                    continue;
                }
                let shown: Vec<&str> = result
                    .preview_rows
                    .iter()
                    .map(|row| row.text.as_str())
                    .collect();
                let lines = matching_lines(&shown, &block);
                for (row, line) in result.preview_rows.iter_mut().zip(lines) {
                    let Some(line) = line.map(|offset| first + offset) else {
                        continue;
                    };
                    if is_carded(line) || parsed.scan.task_at(line).is_none() {
                        continue;
                    }
                    if row.todo.is_none()
                        && !mentions_agent(&row.text)
                        && !row.text.contains("[[")
                    {
                        continue;
                    }
                    row.marks = self.marks_for_parsed(
                        &path,
                        &parsed,
                        line,
                        &Row::PreviewTitle,
                    );
                }
            }
        }
    }

    // ----------------------------------------- final staged pomodoro_blocks

    /// Attach `marks` and `link_range` to dedicated `pomodoro_blocks[].lines[]`
    /// Task Links from the final settled staged notes.
    pub(super) fn mark_pomodoro_blocks(
        &mut self,
        blocks: &mut [PomodoroBlockJson],
        final_day: Option<&str>,
        day_file: &Path,
        today: NaiveDate,
        planner: &CaptureBatchPlanner,
    ) {
        let Some(final_day) = final_day else {
            return;
        };
        if blocks.is_empty() {
            return;
        }
        let has_candidate = blocks.iter().any(|block| {
            !block.removed
                && block.lines.iter().any(|row| {
                    is_final(row)
                        && row.depth == 1
                        && parse_dedicated_ledger_link(&row.text).is_some()
                })
        });
        if !has_candidate {
            return;
        }

        // Sync every planner-loaded note into `home_texts` so off-clock
        // inheritance reads staged notes without touching disk.
        {
            let mut texts = self.home_texts.borrow_mut();
            for (rel_path, text) in planner.loaded_notes(&self.bob_dir) {
                texts
                    .insert(self.bob_dir.join(rel_path), Some(text.to_owned()));
            }
            texts.insert(day_file.to_path_buf(), Some(final_day.to_owned()));
        }

        let day_lines: Vec<&str> = final_day.lines().collect();
        let fm_end = markdown::strictly_closed_frontmatter_end(&day_lines);
        let day_fences =
            if final_day.contains("```") || final_day.contains("~~~") {
                let day_parsed = self.parsed_note(day_file, final_day);
                Some(day_parsed)
            } else {
                None
            };
        let comment_lines = if final_day.contains("%%") {
            obsidian_comment_lines(&day_lines, fm_end, |line| {
                day_fences
                    .as_ref()
                    .and_then(|parsed| parsed.scan.markdown.lines.get(line))
                    .is_some_and(|info| info.fence.is_some())
            })
        } else {
            HashSet::new()
        };
        let is_non_content = |line_idx: usize| -> bool {
            fm_end.is_some_and(|end| line_idx <= end)
                || comment_lines.contains(&line_idx)
                || day_fences
                    .as_ref()
                    .and_then(|parsed| parsed.scan.markdown.lines.get(line_idx))
                    .is_some_and(|info| info.fence.is_some())
        };

        let day_relative = self.relative_path(day_file);
        let day_date = day_file
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(pomodoro::parse_day_file_date);
        let is_today = day_date.is_none_or(|date| date == today);

        // Parse `## Events` lazily on the first same-note link.
        let day_events: OnceCell<HashMap<String, (usize, String, String)>> =
            OnceCell::new();
        let mut event_off_clock_cache: HashMap<usize, bool> = HashMap::new();

        for block in blocks.iter_mut() {
            if block.removed {
                continue;
            }
            let block_open = block.status != PomodoroBlockStatus::Completed;
            let mut final_offset = 0usize;
            for row in block.lines.iter_mut() {
                if !is_final(row) {
                    continue;
                }
                let final_line_idx =
                    block.line.saturating_sub(1) + final_offset;
                final_offset += 1;
                if row.depth != 1 || is_non_content(final_line_idx) {
                    continue;
                }
                let Some(link) = parse_dedicated_ledger_link(&row.text) else {
                    continue;
                };
                let target_abs = if link.path_part.is_empty() {
                    day_file.to_path_buf()
                } else {
                    let Some(resolved) =
                        self.resolve_link(day_file, &link.path_part, planner)
                    else {
                        continue;
                    };
                    resolved
                };
                let is_same_note = target_abs == day_file
                    || self.relative_path(&target_abs) == day_relative;
                let parsed = if is_same_note {
                    self.parsed_note(day_file, final_day)
                } else {
                    let Some(target_text) =
                        self.read_note_text(planner, &target_abs)
                    else {
                        continue;
                    };
                    self.parsed_note(&target_abs, &target_text)
                };

                let events = if is_same_note && day_date.is_some() {
                    Some(day_events.get_or_init(|| {
                        unique_event_tasks(&day_lines, is_non_content)
                    }))
                } else {
                    None
                };

                let (line_index, event) = match parsed
                    .scan
                    .by_block_id(&link.block_id)
                {
                    BlockIdLookup::Found(task) => {
                        let event = events
                            .and_then(|map| map.get(&link.block_id))
                            .filter(|(evt_line, ..)| {
                                *evt_line == task.line_index
                            })
                            .map(|(evt_line, range, raw_line)| {
                                let off_clock = *event_off_clock_cache
                                    .entry(*evt_line)
                                    .or_insert_with(|| {
                                        effective_clock(
                                            self.engine_mut().homes(),
                                            &day_relative,
                                            raw_line,
                                        )
                                        .off_clock
                                    });
                                EventTime {
                                    range: range.clone(),
                                    off_clock,
                                }
                            });
                        (task.line_index, event)
                    }
                    BlockIdLookup::NotATask { line_index, .. }
                        if is_same_note =>
                    {
                        let Some((evt_line, range, raw_line)) = events
                            .and_then(|map| map.get(&link.block_id))
                            .filter(|(evt_line, ..)| *evt_line == line_index)
                        else {
                            continue;
                        };
                        let off_clock = *event_off_clock_cache
                            .entry(*evt_line)
                            .or_insert_with(|| {
                                effective_clock(
                                    self.engine_mut().homes(),
                                    &day_relative,
                                    raw_line,
                                )
                                .off_clock
                            });
                        (
                            line_index,
                            Some(EventTime {
                                range: range.clone(),
                                off_clock,
                            }),
                        )
                    }
                    _ => continue,
                };

                let is_live = !link.struck && block_open && is_today;
                let marks = self.marks_for_parsed(
                    if is_same_note { day_file } else { &target_abs },
                    &parsed,
                    line_index,
                    &Row::LedgerLink(LedgerLink { event, is_live }),
                );
                if !marks.is_empty() {
                    row.marks = marks;
                    row.link_range = Some(link.link_range);
                }
            }
        }
    }

    fn resolve_link(
        &mut self,
        from_abs: &Path,
        target: &str,
        planner: &CaptureBatchPlanner,
    ) -> Option<PathBuf> {
        // Staged-new note created in this batch (absent on disk).
        let rel_with_ext = if target.ends_with(".md") {
            target.to_owned()
        } else {
            format!("{target}.md")
        };
        let direct = self.bob_dir.join(rel_with_ext);
        if planner.staged_text(&direct).is_some() && !direct.is_file() {
            return Some(direct);
        }
        if !target.contains('/') && !target.contains('\\') {
            let mut staged_matches: Vec<PathBuf> = planner
                .loaded_paths()
                .filter(|path| {
                    planner.staged_text(path).is_some()
                        && !path.is_file()
                        && path.file_stem().is_some_and(|stem| stem == target)
                })
                .map(Path::to_path_buf)
                .collect();
            if staged_matches.len() == 1 {
                return staged_matches.pop();
            }
        }
        let resolver = self
            .resolver
            .get_or_insert_with(|| VaultLinkResolver::new(&self.bob_dir));
        match resolver.resolve(from_abs, target) {
            LinkResolution::Found(path) => Some(self.abs_path(&path)),
            LinkResolution::Ambiguous | LinkResolution::Missing => None,
        }
    }
}

/// Whether a note text could produce any `Row::PreviewTitle` mark at all.
fn text_may_have_title_marks(text: &str) -> bool {
    mentions_todo(text) || mentions_agent(text) || text.contains("[[")
}

/// Whether one task line could produce any `Row::PreviewTitle` mark.
fn line_may_have_title_marks(line: &str, note_has_todo: bool) -> bool {
    note_has_todo || mentions_agent(line) || line.contains("[[")
}

/// Parsed dedicated Task Link on a `pomodoro_blocks[].lines[]` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DedicatedLedgerLink {
    pub(super) path_part: String,
    pub(super) block_id: String,
    pub(super) struck: bool,
    /// Half-open UTF-8 byte range in the original row text: includes
    /// surrounding `~~`, excludes `🍅 ` and trailing ` #`.
    pub(super) link_range: [usize; 2],
}

/// Parse a dedicated Task Link bullet directly against its raw `text` so byte
/// offsets are exact UTF-8 indices into `text`.
///
/// Accepts plain `[[path#^id]]`, aliases, same-note `[[#^id]]`, optional
/// leading `🍅 ` markers, optional surrounding `~~…~~`, and one optional
/// trailing `#` (with or without leading spaces/tabs). Rejects embeds
/// (`![[…]]`), prose, multiple links, and non-block links.
pub(super) fn parse_dedicated_ledger_link(
    line: &str,
) -> Option<DedicatedLedgerLink> {
    let indent = leading_spaces_or_tabs_len(line);
    let after_indent = &line[indent..];
    let marker_len = list_marker_len(after_indent)?;
    let after_marker = &after_indent[marker_len..];
    let ws = leading_spaces_or_tabs_len(after_marker);
    if ws == 0 {
        return None;
    }
    let mut start = indent + marker_len + ws;
    let mut end = line.len();
    while end > start && matches!(line.as_bytes()[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    while start < end && matches!(line.as_bytes()[start], b' ' | b'\t') {
        start += 1;
    }
    // Skip zero or more `🍅` + horizontal-whitespace prefixes.
    while let Some(rest) = line[start..end].strip_prefix("🍅") {
        let prefix_ws = leading_spaces_or_tabs_len(rest);
        if prefix_ws == 0 {
            break;
        }
        start += "🍅".len() + prefix_ws;
    }
    if start >= end {
        return None;
    }
    // Strip one optional trailing `#` and any horizontal whitespace before it.
    if line.as_bytes()[end - 1] == b'#' {
        end -= 1;
        while end > start && matches!(line.as_bytes()[end - 1], b' ' | b'\t') {
            end -= 1;
        }
    }
    if start >= end {
        return None;
    }
    let link_range = [start, end];
    let struck = end - start >= 4
        && line[start..].starts_with("~~")
        && line[..end].ends_with("~~");
    let (inner_start, inner_end) = if struck {
        let mut s = start + 2;
        let mut e = end - 2;
        while e > s && matches!(line.as_bytes()[e - 1], b' ' | b'\t') {
            e -= 1;
        }
        while s < e && matches!(line.as_bytes()[s], b' ' | b'\t') {
            s += 1;
        }
        (s, e)
    } else {
        (start, end)
    };
    if inner_start >= inner_end {
        return None;
    }
    let inner = &line[inner_start..inner_end];
    let mut tokens = wikilink_tokens(inner);
    if tokens.len() != 1 {
        return None;
    }
    let token = tokens.pop()?;
    if token.embedded || token.start != 0 || token.end != inner.len() {
        return None;
    }
    Some(DedicatedLedgerLink {
        path_part: token.path_part,
        block_id: token.block_id,
        struck,
        link_range,
    })
}

/// Unique timed checkbox Event Tasks in `## Events` of a daily note (with
/// `#task` optional, matching `docs/event-link-times.md` EL7), keyed by
/// `block_id`. Duplicate IDs within `## Events` are dropped.
fn unique_event_tasks(
    day_lines: &[&str],
    is_non_content: impl Fn(usize) -> bool,
) -> HashMap<String, (usize, String, String)> {
    let Some(section) = event_task::events_section_range(day_lines) else {
        return HashMap::new();
    };
    let mut events = HashMap::new();
    let mut duplicates = HashSet::new();
    for line_index in section {
        if is_non_content(line_index) {
            continue;
        }
        let Some(raw_line) = day_lines.get(line_index).copied() else {
            continue;
        };
        let Some(span) = event_task::parse_checkbox_event_span(raw_line) else {
            continue;
        };
        let Some(block_id) = collect_done::trailing_block_id_in_line(raw_line)
        else {
            continue;
        };
        if duplicates.contains(&block_id) {
            continue;
        }
        if events
            .insert(
                block_id.clone(),
                (line_index, span.text(), raw_line.to_owned()),
            )
            .is_some()
        {
            events.remove(&block_id);
            duplicates.insert(block_id);
        }
    }
    events
}

/// 0-based line indices inside Obsidian `%% … %%` comments (outside
/// frontmatter and fenced code blocks).
fn obsidian_comment_lines(
    lines: &[&str],
    fm_end: Option<usize>,
    is_fenced: impl Fn(usize) -> bool,
) -> HashSet<usize> {
    let mut commented = HashSet::new();
    let mut in_comment = false;
    for (idx, line) in lines.iter().enumerate() {
        if fm_end.is_some_and(|end| idx <= end) || is_fenced(idx) {
            continue;
        }
        if in_comment {
            commented.insert(idx);
        }
        let bytes = line.as_bytes();
        let mut i = 0;
        let mut in_code = false;
        while i < bytes.len() {
            if !in_comment && bytes[i] == b'`' {
                in_code = !in_code;
                i += 1;
                continue;
            }
            if !in_code
                && i + 1 < bytes.len()
                && bytes[i] == b'%'
                && bytes[i + 1] == b'%'
            {
                in_comment = !in_comment;
                i += 2;
                continue;
            }
            i += 1;
        }
    }
    commented
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_dedicated_ledger_link_ranges_and_filters() {
        let plain = "\t- [[bob#^fix]]";
        let got = parse_dedicated_ledger_link(plain).expect("plain");
        assert_eq!(
            &plain[got.link_range[0]..got.link_range[1]],
            "[[bob#^fix]]"
        );
        assert!(!got.struck);
        assert_eq!(got.path_part, "bob");
        assert_eq!(got.block_id, "fix");

        let alias = "\t- [[bob#^fix|Fix café]]";
        let got = parse_dedicated_ledger_link(alias).expect("alias");
        assert_eq!(
            &alias[got.link_range[0]..got.link_range[1]],
            "[[bob#^fix|Fix café]]"
        );
        assert_eq!(got.path_part, "bob");
        assert_eq!(got.block_id, "fix");

        let same_note = "\t- [[#^evt]]";
        let got = parse_dedicated_ledger_link(same_note).expect("same note");
        assert_eq!(
            &same_note[got.link_range[0]..got.link_range[1]],
            "[[#^evt]]"
        );
        assert_eq!(got.path_part, "");
        assert_eq!(got.block_id, "evt");

        let tomato_struck_hash = "\t- 🍅 ~~[[bob#^fix]]~~ #";
        let got =
            parse_dedicated_ledger_link(tomato_struck_hash).expect("full");
        assert_eq!(
            &tomato_struck_hash[got.link_range[0]..got.link_range[1]],
            "~~[[bob#^fix]]~~"
        );
        assert!(got.struck);

        let trailing_hash = "\t- [[bob#^fix]] #";
        let got = parse_dedicated_ledger_link(trailing_hash).expect("hash");
        assert_eq!(
            &trailing_hash[got.link_range[0]..got.link_range[1]],
            "[[bob#^fix]]"
        );
        assert!(!got.struck);

        // Skips embeds, prose, multiple links, non-block links.
        assert!(parse_dedicated_ledger_link("\t- ![[bob#^fix]]").is_none());
        assert!(parse_dedicated_ledger_link("\t- See [[bob#^fix]]").is_none());
        assert!(
            parse_dedicated_ledger_link("\t- [[bob#^a]] [[bob#^b]]").is_none()
        );
        assert!(parse_dedicated_ledger_link("\t- [[bob]]").is_none());
        assert!(parse_dedicated_ledger_link("\t- [[bob#^fix]] #tag").is_none());
    }
}
