//! Linked-task resolution and close-plan composition.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
};

use chrono::{NaiveDate, NaiveDateTime, Timelike};

use super::super::event_task::{
    clock_verdict, enrich_event_clocks, events_in_note, ClockReason,
    ClockVerdict, CloseClock, EventKind, EventNoteRow, LinkFact,
};
use super::super::pomodoro_homes::{
    effective_clock, via_clock_note, ClockResolution, HomeResolver, HomeSource,
};
use super::super::task_status_hooks::canonical_daily_date;
use super::super::{
    capture::{
        line_spans, parse_adjustment_range, set_ledger_clock, ClockKind,
    },
    capture_language::CloseLogEntry,
    capture_task_toggle, capture_work_log,
    note_tasks::{
        self, BlockIdLookup, NoteTask, NoteTaskScan, NoteTaskSettings,
        TaskStatusType,
    },
    pomodoro,
    task_complete::tree::{
        line_text_at, normalize_task_metadata_spacing, replace_line,
    },
    task_complete::{
        complete_embedded_trees, EmbeddedTreeRoot, EmbeddedVisitOutcome,
    },
    vault_links::LinkResolution,
};
use super::links::{apply_edits, pomodoro_marker_prefix};
use super::selection::{
    apply_close_selection, apply_close_selection_with_clock, number_task_links,
    number_task_links_with_clock, CloseSelection, CloseSelectionError,
    NumberedTaskLink, TaskLinkOutcome, TaskLinkSource,
};
use super::{
    close_names, close_task_text, find_running_pomodoro,
    plan_ledger_close_with_policy, reset as reset_mod, sub_bullet_range,
    wikilink_tokens, BlockLinkTarget, CloseNaming, FindRunningError,
    LedgerClosePlan, LedgerClosePolicy, LedgerLinkRole, RunningPomodoro,
    WorkLogNode,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseTaskRole {
    Worked,
    Mentioned,
    Deferred,
    Dropped,
    Struck,
    Embedded,
    Subtask,
}

impl CloseTaskRole {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Worked => "worked",
            Self::Mentioned => "mentioned",
            Self::Deferred => "deferred",
            Self::Dropped => "dropped",
            Self::Struck => "struck",
            Self::Embedded => "embedded",
            Self::Subtask => "subtask",
        }
    }
}

impl PomodoroCloseTask {
    /// Absolute vault path this row resolved to, if it resolved. Added
    /// for capture-close successor linking so the batch planner can read
    /// the completed task's `[id::]` identity from staged text without
    /// re-resolving the link.
    pub(crate) fn resolved_path(&self) -> Option<&PathBuf> {
        self.resolved_path.as_ref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PomodoroCloseTask {
    pub role: CloseTaskRole,
    pub block_link: String,
    pub ledger_line: usize,
    pub resolved: bool,
    pub relative_target: Option<String>,
    pub block_id: String,
    pub text: Option<String>,
    pub previous_status_symbol: Option<char>,
    pub previous_status_name: Option<String>,
    pub status_symbol: Option<char>,
    pub status_name: Option<String>,
    pub status_changed: bool,
    pub carried: bool,
    pub work_log: Vec<String>,
    pub work_log_created: bool,
    /// Stamped entries this close's typed Work Log entries produced, in typed
    /// order (a subset of `work_log`).
    pub typed_work_log: Vec<String>,
    /// Detail lines written under each typed entry, aligned 1:1 with
    /// `typed_work_log`; entries without details hold an empty list.
    pub typed_work_log_details: Vec<Vec<String>>,
    pub warning: Option<String>,
    pub index: Option<u32>,
    resolved_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PomodoroCloseSummary {
    pub running: RunningPomodoro,
    /// Zero-based position of the running entry within the Pomodoros section.
    /// Work Log insertion can move the section while keeping this entry's
    /// section-relative identity stable.
    pub pomodoro_section_offset: usize,
    pub ledger: LedgerClosePlan,
    pub tasks: Vec<PomodoroCloseTask>,
    pub task_links: Vec<NumberedTaskLink>,
    /// Typed Work Log entries in typed order with every positional index
    /// resolved, so `bob capture` JSON reports the task each entry logged
    /// to.
    pub log: Vec<CloseLogEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PomodoroClosePlan {
    /// Post-images for changed files only. The day note may also be a task note.
    pub changed_files: BTreeMap<PathBuf, String>,
    pub summary: PomodoroCloseSummary,
    pub warnings: Vec<String>,
    /// Whether the closed row is on the off-clock key.
    pub off_clock: bool,
    /// Shared inherited note when the via rule applies; otherwise none.
    pub clock_note: Option<String>,
    /// Mixed-clock notice for the closed session, when K holds at least
    /// one off-clock link but the verdict is worked.
    pub clock_warning: Option<String>,
    /// Per-link clock diagnostics that decided a counted link's clock.
    pub clock_diagnostics: Vec<(&'static str, String)>,
    /// Pre-close requirement forests for tasks this close moved open →
    /// Done, in close order.
    pub req_owners: Vec<crate::native::task_complete::req_close::ReqCloseOwner>,
    /// Recurring tasks this close completed, in order.
    pub recurring_spawns: Vec<RecurringSpawn>,
}

/// One recurring close in a note. `after` holds the next occurrence on the
/// 0-based `line` where `before` holds the one being closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecurringSpawn {
    pub(crate) path: PathBuf,
    pub(crate) before: String,
    pub(crate) after: String,
    pub(crate) line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PomodoroClosePlanError {
    FindRunning(FindRunningError),
    VaultRead(String),
    Selection(CloseSelectionError),
    Reset(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PomodoroCloseOutcome {
    Close(PomodoroClosePlan),
    Reset(super::reset::ResetPlan),
}

/// Read-only access to the vault view used by a close plan. Implementations
/// resolve against the day file and return the latest staged content, so a
/// batch planner can compose edits without writing any files.
pub(crate) trait CloseVault {
    fn bob_dir(&self) -> &Path;
    fn resolve_target(&self, from_path: &Path, target: &str) -> LinkResolution;
    fn read_latest(&self, path: &Path) -> Result<Option<String>, String>;
}

/// Home-resolver backend over a close vault so unsaved planner state wins
/// over disk when capture stamps a session clock.
pub(crate) struct CloseVaultHomeSource<'a, V: CloseVault + ?Sized> {
    vault: &'a V,
}

impl<'a, V: CloseVault + ?Sized> CloseVaultHomeSource<'a, V> {
    pub(crate) fn new(vault: &'a V) -> Self {
        Self { vault }
    }
}

impl<V: CloseVault + ?Sized> super::super::pomodoro_homes::HomeSource
    for CloseVaultHomeSource<'_, V>
{
    fn resolve(&self, current: &Path, target: &str) -> LinkResolution {
        let from = if current.is_absolute() {
            current.to_path_buf()
        } else {
            self.vault.bob_dir().join(current)
        };
        match self.vault.resolve_target(&from, target) {
            LinkResolution::Found(path) => LinkResolution::Found(
                path.strip_prefix(self.vault.bob_dir())
                    .map(Path::to_path_buf)
                    .unwrap_or(path),
            ),
            other => other,
        }
    }

    fn read_facts(
        &self,
        path: &Path,
    ) -> Option<super::super::pomodoro_homes::NoteFacts> {
        let abs = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.vault.bob_dir().join(path)
        };
        self.vault.read_latest(&abs).ok().flatten().map(|contents| {
            super::super::pomodoro_homes::NoteFacts::parse(&contents)
        })
    }
}

pub(crate) fn clock_resolver<V: CloseVault + ?Sized>(
    vault: &V,
) -> super::super::pomodoro_homes::HomeResolver<CloseVaultHomeSource<'_, V>> {
    super::super::pomodoro_homes::HomeResolver::new(CloseVaultHomeSource::new(
        vault,
    ))
}

type TaskKey = (PathBuf, String);

/// Read-only view of the close planner's staged files layered over the
/// vault, so the shared embedded-tree traversal reads exactly what the
/// close planner would read at this point in planning.
struct PlannerVault<'a, V> {
    inner: &'a V,
    staged: &'a BTreeMap<PathBuf, String>,
}

impl<V: CloseVault> CloseVault for PlannerVault<'_, V> {
    fn bob_dir(&self) -> &Path {
        self.inner.bob_dir()
    }

    fn resolve_target(&self, from_path: &Path, target: &str) -> LinkResolution {
        self.inner.resolve_target(from_path, target)
    }

    fn read_latest(&self, path: &Path) -> Result<Option<String>, String> {
        if let Some(contents) = self.staged.get(path) {
            return Ok(Some(contents.clone()));
        }
        self.inner.read_latest(path)
    }
}

/// Identity of one close task row: where its link was found and how the
/// row reports. Groups the `register_reference` arguments.
struct CloseTaskRef<'a> {
    from_path: &'a Path,
    path_part: &'a str,
    block_id: &'a str,
    role: CloseTaskRole,
    block_link: &'a str,
    ledger_line: usize,
    carried: bool,
}

struct ClosePlanner<'a, V> {
    vault: &'a V,
    day_path: &'a Path,
    settings: NoteTaskSettings,
    all_task_settings: NoteTaskSettings,
    date: String,
    /// The day a worked WIP task is confirmed for: this ledger's own day
    /// when the close happens on it, `None` for any other day's ledger.
    confirms_on: Option<NaiveDate>,
    /// The witnessed close minute shared by every task this close
    /// completes; `None` writes the date alone. The close-field helper
    /// drops it when the ledger day is not the minute's day.
    close_minute: Option<NaiveDateTime>,
    work_log_stamp: String,
    staged: BTreeMap<PathBuf, String>,
    originals: BTreeMap<PathBuf, String>,
    scans: HashMap<(PathBuf, bool), NoteTaskScan>,
    task_indices: BTreeMap<TaskKey, usize>,
    unresolved_indices: BTreeMap<String, usize>,
    tasks: Vec<PomodoroCloseTask>,
    warnings: Vec<String>,
    req_owners: Vec<crate::native::task_complete::req_close::ReqCloseOwner>,
    recurring_spawns: Vec<RecurringSpawn>,
}

impl<'a, V: CloseVault> ClosePlanner<'a, V> {
    fn new(
        vault: &'a V,
        day_path: &'a Path,
        day_contents: &str,
        initial_ledger: &LedgerClosePlan,
        now: NaiveDateTime,
        work_log_at: NaiveDateTime,
        close_minute: Option<NaiveDateTime>,
    ) -> Self {
        let settings = note_tasks::read_settings(vault.bob_dir());
        let mut all_task_settings = settings.clone();
        all_task_settings.global_filter.clear();
        let mut staged = BTreeMap::new();
        staged.insert(day_path.to_path_buf(), initial_ledger.contents.clone());
        let mut originals = BTreeMap::new();
        originals.insert(day_path.to_path_buf(), day_contents.to_string());
        let ledger_day = day_path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(pomodoro::parse_day_file_date)
            .unwrap_or_else(|| now.date());
        let date = ledger_day.format("%Y-%m-%d").to_string();
        let work_log_stamp = capture_work_log::work_log_stamp(work_log_at);
        Self {
            vault,
            day_path,
            settings,
            all_task_settings,
            date,
            confirms_on: (ledger_day == now.date()).then_some(ledger_day),
            close_minute,
            work_log_stamp,
            staged,
            originals,
            scans: HashMap::new(),
            task_indices: BTreeMap::new(),
            unresolved_indices: BTreeMap::new(),
            tasks: Vec::new(),
            warnings: Vec::new(),
            req_owners: Vec::new(),
            recurring_spawns: Vec::new(),
        }
    }

    fn read_file(
        &mut self,
        path: &Path,
    ) -> Result<Option<String>, PomodoroClosePlanError> {
        if let Some(contents) = self.staged.get(path) {
            return Ok(Some(contents.clone()));
        }
        let contents = self
            .vault
            .read_latest(path)
            .map_err(PomodoroClosePlanError::VaultRead)?;
        if let Some(contents) = contents {
            self.originals.insert(path.to_path_buf(), contents.clone());
            self.staged.insert(path.to_path_buf(), contents.clone());
            Ok(Some(contents))
        } else {
            Ok(None)
        }
    }

    fn save_file(&mut self, path: &Path, contents: String) {
        self.staged.insert(path.to_path_buf(), contents);
        self.scans.remove(&(path.to_path_buf(), false));
        self.scans.remove(&(path.to_path_buf(), true));
    }

    fn lookup_cached(
        &mut self,
        path: &Path,
        allow_non_task: bool,
        block_id: &str,
    ) -> Result<Option<Result<NoteTask, String>>, PomodoroClosePlanError> {
        let key = (path.to_path_buf(), allow_non_task);
        if !self.scans.contains_key(&key) {
            let Some(contents) = self.read_file(path)? else {
                return Ok(None);
            };
            let settings = if allow_non_task {
                &self.all_task_settings
            } else {
                &self.settings
            };
            self.scans
                .insert(key.clone(), note_tasks::scan(&contents, settings));
        }
        Ok(Some(lookup_task_in_scan(&self.scans[&key], block_id)))
    }

    fn warn(&mut self, message: String) {
        if !self.warnings.contains(&message) {
            self.warnings.push(message);
        }
    }

    fn row_warning(&mut self, index: usize, message: String) {
        self.warn(message.clone());
        if let Some(task) = self.tasks.get_mut(index)
            && task.warning.is_none()
        {
            task.warning = Some(message);
        }
    }

    fn relative_target(&self, path: &Path) -> String {
        path.strip_prefix(self.vault.bob_dir())
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    fn register_reference(
        &mut self,
        target: CloseTaskRef<'_>,
        allow_non_task: bool,
    ) -> Result<Option<TaskKey>, PomodoroClosePlanError> {
        let path = match self
            .vault
            .resolve_target(target.from_path, target.path_part)
        {
            LinkResolution::Found(path) => path,
            LinkResolution::Ambiguous => {
                let warning = format!(
                        "{} has an ambiguous note basename; the target was left unchanged",
                        target.block_link
                    );
                self.register_unresolved(
                    target.path_part,
                    target.block_id,
                    target.role,
                    target.block_link,
                    target.ledger_line,
                    target.carried,
                    None,
                    warning,
                );
                return Ok(None);
            }
            LinkResolution::Missing => {
                let warning = format!(
                        "{} does not resolve to a vault note; the target was left unchanged",
                        target.block_link
                    );
                self.register_unresolved(
                    target.path_part,
                    target.block_id,
                    target.role,
                    target.block_link,
                    target.ledger_line,
                    target.carried,
                    None,
                    warning,
                );
                return Ok(None);
            }
        };
        let key = (path.clone(), target.block_id.to_string());
        if let Some(index) = self.task_indices.get(&key).copied() {
            if let Some(task) = self.tasks.get_mut(index) {
                task.carried |= target.carried;
            }
            return Ok(self.tasks[index].resolved.then_some(key));
        }

        let relative_target = self.relative_target(&path);
        let Some(lookup) =
            self.lookup_cached(&path, allow_non_task, target.block_id)?
        else {
            let warning = format!(
                "{} resolves to {relative_target}, which cannot be read; the target was left unchanged",
                target.block_link
            );
            self.register_unresolved(
                target.path_part,
                target.block_id,
                target.role,
                target.block_link,
                target.ledger_line,
                target.carried,
                Some(path),
                warning,
            );
            return Ok(None);
        };
        match lookup {
            Ok(note_task) => {
                let index = self.tasks.len();
                self.tasks.push(PomodoroCloseTask {
                    role: target.role,
                    block_link: target.block_link.to_string(),
                    ledger_line: target.ledger_line,
                    resolved: true,
                    relative_target: Some(relative_target),
                    block_id: target.block_id.to_string(),
                    text: Some(close_task_text(&note_task.description)),
                    previous_status_symbol: Some(note_task.status_symbol),
                    previous_status_name: Some(note_task.status_name.clone()),
                    status_symbol: Some(note_task.status_symbol),
                    status_name: Some(note_task.status_name.clone()),
                    status_changed: false,
                    carried: target.carried,
                    work_log: Vec::new(),
                    work_log_created: false,
                    typed_work_log: Vec::new(),
                    typed_work_log_details: Vec::new(),
                    warning: None,
                    index: None,
                    resolved_path: Some(path.clone()),
                });
                self.task_indices.insert(key.clone(), index);
                Ok(Some(key))
            }
            Err(reason) => {
                let warning = format!(
                    "{} in {relative_target} {reason}; the target was left unchanged",
                    target.block_link
                );
                let index = self.tasks.len();
                self.tasks.push(PomodoroCloseTask {
                    role: target.role,
                    block_link: target.block_link.to_string(),
                    ledger_line: target.ledger_line,
                    resolved: false,
                    relative_target: Some(relative_target),
                    block_id: target.block_id.to_string(),
                    text: None,
                    previous_status_symbol: None,
                    previous_status_name: None,
                    status_symbol: None,
                    status_name: None,
                    status_changed: false,
                    carried: target.carried,
                    work_log: Vec::new(),
                    work_log_created: false,
                    typed_work_log: Vec::new(),
                    typed_work_log_details: Vec::new(),
                    warning: Some(warning.clone()),
                    index: None,
                    resolved_path: Some(path.clone()),
                });
                self.task_indices.insert(key, index);
                self.warn(warning);
                Ok(None)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn register_unresolved(
        &mut self,
        path_part: &str,
        block_id: &str,
        role: CloseTaskRole,
        block_link: &str,
        ledger_line: usize,
        carried: bool,
        resolved_path: Option<PathBuf>,
        warning: String,
    ) {
        let key = format!("{path_part}#^{block_id}");
        if let Some(index) = self.unresolved_indices.get(&key).copied() {
            if let Some(task) = self.tasks.get_mut(index) {
                task.carried |= carried;
            }
            return;
        }
        let index = self.tasks.len();
        self.tasks.push(PomodoroCloseTask {
            role,
            block_link: block_link.to_string(),
            ledger_line,
            resolved: false,
            relative_target: resolved_path
                .as_deref()
                .map(|path| self.relative_target(path)),
            block_id: block_id.to_string(),
            text: None,
            previous_status_symbol: None,
            previous_status_name: None,
            status_symbol: None,
            status_name: None,
            status_changed: false,
            carried,
            work_log: Vec::new(),
            work_log_created: false,
            typed_work_log: Vec::new(),
            typed_work_log_details: Vec::new(),
            warning: Some(warning.clone()),
            index: None,
            resolved_path,
        });
        self.unresolved_indices.insert(key, index);
        self.warn(warning);
    }

    fn task_for_key(
        &mut self,
        key: &TaskKey,
        allow_non_task: bool,
    ) -> Result<Option<NoteTask>, PomodoroClosePlanError> {
        Ok(self
            .lookup_cached(&key.0, allow_non_task, &key.1)?
            .and_then(Result::ok))
    }

    fn replace_task_line(
        &mut self,
        key: &TaskKey,
        task: &NoteTask,
        replacement: String,
    ) -> Result<bool, PomodoroClosePlanError> {
        let Some(contents) = self.read_file(&key.0)? else {
            return Ok(false);
        };
        let Some(updated) =
            replace_line(&contents, task.line_index, &replacement)
        else {
            return Ok(false);
        };
        if contents == updated {
            return Ok(false);
        }
        self.staged.insert(key.0.clone(), updated);
        for allow_non_task in [false, true] {
            let cache_key = (key.0.clone(), allow_non_task);
            let settings = if allow_non_task {
                &self.all_task_settings
            } else {
                &self.settings
            };
            if let Some(scan) = self.scans.get_mut(&cache_key)
                && !scan.update_task_line_in_place(
                    task.line_index,
                    &replacement,
                    settings,
                )
            {
                self.scans.remove(&cache_key);
            }
        }
        Ok(true)
    }

    fn refresh_task_row(
        &mut self,
        key: &TaskKey,
        allow_non_task: bool,
    ) -> Result<(), PomodoroClosePlanError> {
        let task = self.task_for_key(key, allow_non_task)?;
        let Some(index) = self.task_indices.get(key).copied() else {
            return Ok(());
        };
        let Some(task) = task else {
            return Ok(());
        };
        if let Some(row) = self.tasks.get_mut(index) {
            row.resolved = true;
            row.text = Some(close_task_text(&task.description));
            row.status_symbol = Some(task.status_symbol);
            row.status_name = Some(task.status_name.clone());
            row.status_changed =
                row.previous_status_symbol != row.status_symbol;
        }
        Ok(())
    }

    fn apply_startable(
        &mut self,
        target: &BlockLinkTarget,
        carried: bool,
    ) -> Result<(), PomodoroClosePlanError> {
        let link = &target.wikilink;
        let Some(key) = self.register_reference(
            CloseTaskRef {
                from_path: self.day_path,
                path_part: &target.path_part,
                block_id: &target.block_id,
                role: CloseTaskRole::Worked,
                block_link: link,
                ledger_line: target.line,
                carried,
            },
            false,
        )?
        else {
            return Ok(());
        };
        let Some(task) = self.task_for_key(&key, false)? else {
            return Ok(());
        };
        if !matches!(task.status_symbol, ' ' | '*' | '/') {
            return Ok(());
        }
        let Some(line) = line_text_at(&self.staged[&key.0], task.line_index)
        else {
            return Ok(());
        };
        if task.status_symbol == '/' {
            // Already WIP: working it confirms it and changes nothing
            // else, so the row keeps reporting an unchanged status.
            let relative =
                key.0.strip_prefix(self.vault.bob_dir()).unwrap_or(&key.0);
            if let Some(today) = self.confirms_on {
                let confirmed = super::super::freshness::confirm_today_link(
                    line, relative, today,
                );
                self.replace_task_line(&key, &task, confirmed)?;
            }
            return Ok(());
        }
        let Some(updated) =
            capture_task_toggle::set_task_line_status(line, '/')
        else {
            return Ok(());
        };
        let updated = normalize_task_metadata_spacing(&updated);
        // Freshness: stamp the `[/]` close as the last transformation.
        // A refusal (recurring/closed) leaves the line as it is.
        let updated =
            match chrono::NaiveDate::parse_from_str(&self.date, "%Y-%m-%d") {
                Ok(close_date) => {
                    let stamped = super::super::freshness::stamp_fresh(
                        &updated, close_date,
                    );
                    if stamped.refused.is_none() {
                        stamped.line
                    } else {
                        updated
                    }
                }
                Err(_) => updated,
            };
        if self.replace_task_line(&key, &task, updated)? {
            self.refresh_task_row(&key, false)?;
        }
        Ok(())
    }

    /// Close every `x` embedded tree through the shared completion
    /// engine and replay its visit log to rebuild this plan's task rows.
    /// The depth cap, the target cap, the Depends-On skip, and the gate
    /// all live in `task_complete::tree` now; this method runs no
    /// recursion of its own. Recurring roots go through the recurrence
    /// planner (Done) before the tree runs; recurring descendants stay
    /// open with reason `recurring` under both policies (C2).
    fn apply_embedded_trees(
        &mut self,
        targets: &[BlockLinkTarget],
    ) -> Result<(), PomodoroClosePlanError> {
        if targets.is_empty() {
            return Ok(());
        }
        // Route recurring roots through the planner first. The tree
        // leaves every recurring line open, so without this step a
        // recurring `x` root would never spawn its next occurrence.
        let mut recurring_closed: Vec<TaskKey> = Vec::new();
        let mut plain_targets: Vec<BlockLinkTarget> = Vec::new();
        for target in targets {
            if self.is_recurring_target(target)? {
                if let Some(key) = self.apply_recurring_root(target)? {
                    recurring_closed.push(key);
                }
                continue;
            }
            plain_targets.push(target.clone());
        }
        let outcome = {
            let adapter = PlannerVault {
                inner: self.vault,
                staged: &self.staged,
            };
            let roots: Vec<EmbeddedTreeRoot<'_>> = plain_targets
                .iter()
                .map(|target| EmbeddedTreeRoot {
                    from_path: self.day_path,
                    target,
                })
                .collect();
            complete_embedded_trees(
                &adapter,
                &roots,
                &self.date,
                self.close_minute,
            )
            .map_err(PomodoroClosePlanError::VaultRead)?
        };
        // Replay the visit log in order. Reads still see pre-close staged
        // text here, exactly as the old recursion's registers did, so
        // every row keeps its pre-close previous status.
        let mut closed: Vec<TaskKey> = Vec::new();
        for visit in &outcome.visits {
            if let EmbeddedVisitOutcome::DepthCapped { warning } =
                &visit.outcome
            {
                self.warn(warning.clone());
                continue;
            }
            let key = self.register_reference(
                CloseTaskRef {
                    from_path: visit.from_path.as_path(),
                    path_part: &visit.path_part,
                    block_id: &visit.block_id,
                    role: if visit.is_root {
                        CloseTaskRole::Embedded
                    } else {
                        CloseTaskRole::Subtask
                    },
                    block_link: &visit.wikilink,
                    ledger_line: visit.ledger_line,
                    carried: false,
                },
                true,
            )?;
            match &visit.outcome {
                EmbeddedVisitOutcome::Resolved { closed: was_closed } => {
                    if *was_closed && let Some(key) = key {
                        closed.push(key);
                    }
                }
                EmbeddedVisitOutcome::TargetCapped { warning } => {
                    self.warn(warning.clone());
                }
                EmbeddedVisitOutcome::Unresolved
                | EmbeddedVisitOutcome::DepthCapped { .. } => {}
            }
        }
        self.req_owners.extend(outcome.req_owners);
        for (path, contents) in &outcome.changed_files {
            self.save_file(path, contents.clone());
        }
        for key in &closed {
            self.refresh_task_row(key, true)?;
        }
        for key in &recurring_closed {
            self.refresh_task_row(key, true)?;
        }
        Ok(())
    }

    /// Whether a Pomodoro `x` root is a recurring task line.
    fn is_recurring_target(
        &mut self,
        target: &BlockLinkTarget,
    ) -> Result<bool, PomodoroClosePlanError> {
        let path =
            match self.vault.resolve_target(self.day_path, &target.path_part) {
                LinkResolution::Found(path) => path,
                LinkResolution::Ambiguous | LinkResolution::Missing => {
                    return Ok(false);
                }
            };
        let Some(Ok(task)) =
            self.lookup_cached(&path, true, &target.block_id)?
        else {
            return Ok(false);
        };
        let Some(contents) = self.read_file(&path)? else {
            return Ok(false);
        };
        let Some(line) = crate::native::task_complete::tree::line_text_at(
            &contents,
            task.line_index,
        ) else {
            return Ok(false);
        };
        Ok(crate::native::task_complete::is_recurring_task_line(line))
    }

    /// Close one recurring Pomodoro root through the recurrence planner.
    fn apply_recurring_root(
        &mut self,
        target: &BlockLinkTarget,
    ) -> Result<Option<TaskKey>, PomodoroClosePlanError> {
        let path =
            match self.vault.resolve_target(self.day_path, &target.path_part) {
                LinkResolution::Found(path) => path,
                LinkResolution::Ambiguous | LinkResolution::Missing => {
                    return Ok(None);
                }
            };
        let Some(lookup) = self.lookup_cached(&path, true, &target.block_id)?
        else {
            return Ok(None);
        };
        let task = lookup.map_err(|_| {
            PomodoroClosePlanError::VaultRead(format!(
                "recurring Pomodoro target #^{} went missing",
                target.block_id
            ))
        })?;
        let Some(contents) = self.read_file(&path)? else {
            return Ok(None);
        };
        let key = self.register_reference(
            CloseTaskRef {
                from_path: self.day_path,
                path_part: &target.path_part,
                block_id: &target.block_id,
                role: CloseTaskRole::Embedded,
                block_link: &target.wikilink,
                ledger_line: target.line,
                carried: false,
            },
            true,
        )?;
        let Some(key) = key else {
            return Ok(None);
        };
        let plan = plan_pomodoro_recurring_close(
            self.vault.bob_dir(),
            &contents,
            &path,
            task.line_index,
            self.close_minute,
            &self.date,
        )
        .map_err(PomodoroClosePlanError::VaultRead)?;
        self.recurring_spawns.push(RecurringSpawn {
            path: path.clone(),
            before: contents,
            after: plan.postimage.clone(),
            line: task.line_index,
        });
        self.save_file(&path, plan.postimage);
        Ok(Some(key))
    }

    fn write_logs(
        &mut self,
        ledger: &LedgerClosePlan,
        log_lines: &BTreeMap<usize, usize>,
        log_entries: &[CloseLogEntry],
    ) -> Result<BTreeSet<usize>, PomodoroClosePlanError> {
        let mut groups: Vec<(
            TaskKey,
            usize,
            Vec<Vec<capture_work_log::WorkLogNode>>,
        )> = Vec::new();
        let mut group_indices = BTreeMap::<TaskKey, usize>::new();
        for group in &ledger.work_log_groups {
            let block_link =
                format!("[[{}#^{}]]", group.path_part, group.block_id);
            let (role, carried) = ledger
                .classified_links
                .iter()
                .find(|link| {
                    link.line == group.source_line
                        && link.path_part == group.path_part
                        && link.block_id == group.block_id
                })
                .map(|link| (close_role(link.role), link.carried))
                .unwrap_or((CloseTaskRole::Mentioned, false));
            // Dropped links take no task effect: no start and no Work Log.
            if role == CloseTaskRole::Dropped {
                continue;
            }
            let Some(key) = self.register_reference(
                CloseTaskRef {
                    from_path: self.day_path,
                    path_part: &group.path_part,
                    block_id: &group.block_id,
                    role,
                    block_link: &block_link,
                    ledger_line: group.source_line,
                    carried,
                },
                false,
            )?
            else {
                continue;
            };
            let index =
                *group_indices.entry(key.clone()).or_insert_with(|| {
                    let index = groups.len();
                    groups.push((key.clone(), group.source_line, Vec::new()));
                    index
                });
            groups[index].2.push(
                group.descendant_roots.iter().map(work_log_node).collect(),
            );
        }

        let mut landed = BTreeSet::new();
        let mut typed_by_row: BTreeMap<usize, Vec<(usize, String)>> =
            BTreeMap::new();
        for (key, _first_source_line, note_groups) in groups {
            let mut cursor = None;
            for note_roots in note_groups {
                let Some(task) = self.task_for_key(&key, false)? else {
                    continue;
                };
                let Some(contents) = self.read_file(&key.0)? else {
                    continue;
                };
                let Some(write) = capture_work_log::write_work_log_group(
                    &contents,
                    task.line_index,
                    &note_roots,
                    &self.work_log_stamp,
                    cursor.as_ref(),
                ) else {
                    continue;
                };
                self.save_file(&key.0, write.contents);
                if let Some(index) = self.task_indices.get(&key).copied()
                    && let Some(row) = self.tasks.get_mut(index)
                {
                    for (stamped, source) in
                        write.entries.iter().zip(write.entry_sources.iter())
                    {
                        row.work_log.push(stamped.clone());
                        if let Some(source) = source
                            && let Some(ordinal) = log_lines.get(source)
                        {
                            typed_by_row
                                .entry(index)
                                .or_default()
                                .push((*ordinal, stamped.clone()));
                            landed.insert(*ordinal);
                        }
                    }
                    row.work_log_created = true;
                }
                cursor = Some(write.next_cursor);
            }
        }
        for (index, mut pairs) in typed_by_row {
            pairs.sort();
            if let Some(row) = self.tasks.get_mut(index) {
                // The descendants written under an inserted entry are
                // exactly its typed details: the line after the insertion
                // point is never deeper than the link.
                row.typed_work_log_details = pairs
                    .iter()
                    .map(|(ordinal, _)| {
                        log_entries
                            .get(*ordinal)
                            .map(|entry| entry.details.clone())
                            .unwrap_or_default()
                    })
                    .collect();
                row.typed_work_log =
                    pairs.into_iter().map(|(_, stamped)| stamped).collect();
            }
        }
        Ok(landed)
    }

    fn warn_missing_typed_logs(
        &mut self,
        entries: &[CloseLogEntry],
        task_links: &[NumberedTaskLink],
        link_rows: &BTreeMap<u32, usize>,
        landed: &BTreeSet<usize>,
    ) {
        let by_index: BTreeMap<u32, &NumberedTaskLink> =
            task_links.iter().map(|link| (link.index, link)).collect();
        for (ordinal, entry) in entries.iter().enumerate() {
            if landed.contains(&ordinal) {
                continue;
            }
            // Entries resolve before planning, so every index is `Some`.
            let Some(index) = entry.index else {
                continue;
            };
            let block = by_index
                .get(&index)
                .map(|link| link.block_link.as_str())
                .unwrap_or("?");
            let message = format!(
                "task {index} `{block}` has no task line, so its Work Log entry stays only in the Pomodoro",
            );
            if let Some(row) = link_rows.get(&index).copied() {
                self.row_warning(row, message);
            } else {
                self.warn(message);
            }
        }
    }

    fn retire_closed_embeds(
        &mut self,
        ledger: &LedgerClosePlan,
        entry_line_index: usize,
    ) -> Result<(), PomodoroClosePlanError> {
        let Some(closed_entry_line) =
            line_text_at(&ledger.contents, entry_line_index)
        else {
            return Ok(());
        };
        let current_day = self.read_file(self.day_path)?.unwrap_or_default();
        let day_spans = line_spans(&current_day);
        let entry_index = day_spans
            .iter()
            .position(|line| line.text == closed_entry_line);
        let Some(entry_index) = entry_index else {
            return Ok(());
        };
        let day_lines =
            day_spans.iter().map(|line| line.text).collect::<Vec<_>>();
        let range = sub_bullet_range(&day_lines, entry_index);
        let mut retired_by_line =
            BTreeMap::<usize, BTreeSet<(PathBuf, String)>>::new();
        for line_index in range.clone() {
            for token in wikilink_tokens(day_lines[line_index])
                .into_iter()
                .filter(|token| token.embedded)
            {
                let LinkResolution::Found(path) =
                    self.vault.resolve_target(self.day_path, &token.path_part)
                else {
                    continue;
                };
                let key = (path.clone(), token.block_id.clone());
                let Some(task) = self.task_for_key(&key, true)? else {
                    continue;
                };
                if task.status_type == TaskStatusType::Done
                    || task.status_symbol == 'x'
                {
                    retired_by_line.entry(line_index).or_default().insert(key);
                }
            }
        }
        if retired_by_line.is_empty() {
            return Ok(());
        }

        let mut updated = current_day;
        for (line_index, closed_targets) in retired_by_line {
            let Some(line) = line_text_at(&updated, line_index) else {
                continue;
            };
            let rewritten = retire_embedded_links(
                line,
                &closed_targets,
                self.vault,
                self.day_path,
            );
            if rewritten != line
                && let Some(next) =
                    replace_line(&updated, line_index, &rewritten)
            {
                updated = next;
            }
        }
        self.save_file(self.day_path, updated);
        Ok(())
    }
}

/// Shared reset-versus-close decision. Validates the selection, then
/// branches before ledger rewriting and task effects. Note-bearing `x0`
/// and every explicit-modifier selection fall through to the preserved
/// close planner unchanged. `close_minute` is the witnessed
/// `[closed_at::]` minute every task the close completes shares (`None`
/// writes the date alone); a reset completes nothing.
pub(crate) fn plan_pomodoro_close_outcome<V: CloseVault>(
    day_path: &Path,
    day_contents: &str,
    now: NaiveDateTime,
    close_minute: Option<NaiveDateTime>,
    vault: &V,
    selection: Option<&CloseSelection>,
    naming: Option<&CloseNaming>,
) -> Result<PomodoroCloseOutcome, PomodoroClosePlanError> {
    let running = find_running_pomodoro(day_contents)
        .map_err(PomodoroClosePlanError::FindRunning)?;
    if let Some(sel) = selection
        && reset_mod::is_reset_selection(sel)
    {
        apply_close_selection(day_contents, &running, sel)
            .map_err(PomodoroClosePlanError::Selection)?;
        if !reset_mod::has_standalone_note(day_contents, running.line) {
            let reset = reset_mod::plan_reset(day_contents, &running)
                .map_err(PomodoroClosePlanError::Reset)?;
            return Ok(PomodoroCloseOutcome::Reset(reset));
        }
    }
    plan_pomodoro_close(
        day_path,
        day_contents,
        now,
        close_minute,
        vault,
        selection,
        naming,
    )
    .map(PomodoroCloseOutcome::Close)
}

/// Close the running entry at `now`. `close_minute` is the witnessed
/// `[closed_at::]` minute every task the close completes shares (`None`
/// writes the date alone).
pub(crate) fn plan_pomodoro_close<V: CloseVault>(
    day_path: &Path,
    day_contents: &str,
    now: NaiveDateTime,
    close_minute: Option<NaiveDateTime>,
    vault: &V,
    selection: Option<&CloseSelection>,
    naming: Option<&CloseNaming>,
) -> Result<PomodoroClosePlan, PomodoroClosePlanError> {
    let running = find_running_pomodoro(day_contents)
        .map_err(PomodoroClosePlanError::FindRunning)?;
    plan_pomodoro_close_for_entry(
        day_path,
        day_contents,
        &running,
        now,
        close_minute,
        vault,
        selection,
        naming,
        LedgerClosePolicy::Ordinary,
    )
}

/// Explicit-entry close: the caller already resolved `entry` and its
/// close clock `now`. Shares the task-effect implementation below entry
/// resolution; the record path passes `LedgerClosePolicy::Record` to
/// suppress the empty continuation and MEET last-placement, bypassing
/// the reset branch entirely (even for `x==0`). `close_minute` is the
/// witnessed `[closed_at::]` minute for the tasks it completes.
pub(crate) fn plan_pomodoro_close_for_entry<V: CloseVault>(
    day_path: &Path,
    day_contents: &str,
    entry: &RunningPomodoro,
    now: NaiveDateTime,
    close_minute: Option<NaiveDateTime>,
    vault: &V,
    selection: Option<&CloseSelection>,
    naming: Option<&CloseNaming>,
    policy: LedgerClosePolicy,
) -> Result<PomodoroClosePlan, PomodoroClosePlanError> {
    plan_pomodoro_close_for_entry_at(
        day_path,
        day_contents,
        entry,
        now,
        now,
        close_minute,
        vault,
        selection,
        naming,
        policy,
    )
}

/// Explicit-entry close where the ledger close time and Work Log write time
/// differ. Past recording closes a historical interval but writes its task
/// Work Log now. `close_minute` is the witnessed `[closed_at::]` minute
/// every task this close completes shares (`None` writes the date alone).
pub(crate) fn plan_pomodoro_close_for_entry_at<V: CloseVault>(
    day_path: &Path,
    day_contents: &str,
    entry: &RunningPomodoro,
    now: NaiveDateTime,
    work_log_at: NaiveDateTime,
    close_minute: Option<NaiveDateTime>,
    vault: &V,
    selection: Option<&CloseSelection>,
    naming: Option<&CloseNaming>,
    policy: LedgerClosePolicy,
) -> Result<PomodoroClosePlan, PomodoroClosePlanError> {
    let running = entry.clone();
    let close_clock =
        build_close_clock(day_path, day_contents, &running, now, vault);
    let has_clocked_event = close_clock.as_ref().is_some_and(|clock| {
        number_task_links_with_clock(day_contents, &running, Some(clock))
            .iter()
            .any(|link| link.clock.is_some())
    });
    let (working_contents, task_links, inserted_lines, resolved_log) =
        match selection {
            Some(sel) => {
                let applied = apply_close_selection_with_clock(
                    day_contents,
                    &running,
                    sel,
                    close_clock.as_ref(),
                )
                .map_err(PomodoroClosePlanError::Selection)?;
                (
                    applied.contents,
                    applied.lineup,
                    applied.inserted_lines,
                    applied.log,
                )
            }
            None if has_clocked_event => {
                let default = CloseSelection::new(
                    None,
                    BTreeSet::new(),
                    BTreeSet::new(),
                    BTreeSet::new(),
                    "",
                );
                let applied = apply_close_selection_with_clock(
                    day_contents,
                    &running,
                    &default,
                    close_clock.as_ref(),
                )
                .map_err(PomodoroClosePlanError::Selection)?;
                (
                    applied.contents,
                    applied.lineup,
                    applied.inserted_lines,
                    applied.log,
                )
            }
            None => (
                day_contents.to_string(),
                number_task_links(day_contents, &running),
                Vec::new(),
                Vec::new(),
            ),
        };
    let log_lines: BTreeMap<usize, usize> = inserted_lines
        .iter()
        .enumerate()
        .map(|(ordinal, line)| (*line, ordinal))
        .collect();
    let log_entries: Vec<CloseLogEntry> = resolved_log.clone();
    // Parked source lines after Work Log insertion: explicit carry metadata.
    // Only selected parked lines are suppressed; other independently carried
    // references keep their effects.
    let parked_lines: BTreeSet<usize> = task_links
        .iter()
        .filter(|link| link.outcome == TaskLinkOutcome::Parked)
        .map(|link| link.line)
        .collect();
    check_resolved_park_conflicts(vault, day_path, &task_links)?;
    // R6: the closed session is named after the work done and the
    // continuation after the work still planned, from each numbered link's
    // pre-close type and its outcome.
    let names = naming
        .zip(running.name.as_deref())
        .map(|(naming, name)| close_names(name, &task_links, naming));
    let mut ledger = plan_ledger_close_with_policy(
        &working_contents,
        &running,
        now,
        &parked_lines,
        names.as_ref(),
        policy,
    );
    let closed_clock = stamp_closed_session_clock(
        &mut ledger,
        vault,
        day_path,
        &working_contents,
        &running,
    );
    let mut planner = ClosePlanner::new(
        vault,
        day_path,
        day_contents,
        &ledger,
        now,
        work_log_at,
        close_minute,
    );

    for link in &ledger.classified_links {
        let allow_non_task = link.role == LedgerLinkRole::Embedded;
        let _ = planner.register_reference(
            CloseTaskRef {
                from_path: day_path,
                path_part: &link.path_part,
                block_id: &link.block_id,
                role: close_role(link.role),
                block_link: &link.raw_target,
                ledger_line: link.line,
                carried: link.carried,
            },
            allow_non_task,
        )?;
    }
    for target in &ledger.startable_targets {
        let carried = !parked_lines.contains(&target.line);
        planner.apply_startable(target, carried)?;
    }
    planner.apply_embedded_trees(&ledger.embedded_targets)?;
    let landed = planner.write_logs(&ledger, &log_lines, &log_entries)?;
    planner.retire_closed_embeds(&ledger, running.line.saturating_sub(1))?;
    let link_rows = link_row_mapping(
        planner.vault,
        planner.day_path,
        &planner.task_indices,
        &planner.unresolved_indices,
        &task_links,
    );
    assign_task_indices(&mut planner.tasks, &task_links, &link_rows);
    emit_listed_status_warnings(&mut planner, &task_links, &link_rows);
    planner.warn_missing_typed_logs(
        &log_entries,
        &task_links,
        &link_rows,
        &landed,
    );

    if let Some(contents) = planner.staged.get(day_path) {
        ledger.contents = contents.clone();
    }
    let changed_files = planner
        .staged
        .iter()
        .filter(|(path, contents)| {
            planner.originals.get(*path) != Some(*contents)
        })
        .map(|(path, contents)| (path.clone(), contents.clone()))
        .collect();
    let original_lines = line_spans(day_contents);
    let original_line_text = original_lines
        .iter()
        .map(|line| line.text)
        .collect::<Vec<_>>();
    let original_section =
        pomodoro::pomodoros_section_range(&original_line_text)
            .expect("running Pomodoro has a Pomodoros section");
    let pomodoro_section_offset = running
        .line
        .saturating_sub(1)
        .saturating_sub(original_section.start);
    Ok(PomodoroClosePlan {
        changed_files,
        summary: PomodoroCloseSummary {
            running,
            pomodoro_section_offset,
            ledger,
            tasks: planner.tasks,
            task_links,
            log: log_entries,
        },
        warnings: planner.warnings,
        off_clock: closed_clock.off_clock,
        clock_note: closed_clock.clock_note,
        clock_warning: closed_clock.clock_warning,
        clock_diagnostics: closed_clock.diagnostics,
        req_owners: planner.req_owners,
        recurring_spawns: planner.recurring_spawns,
    })
}

struct CloseClockFact {
    fact: LinkFact,
    block_link: String,
    text: Option<String>,
    resolution: Option<ClockResolution>,
}

struct ClosedSessionClock {
    off_clock: bool,
    clock_note: Option<String>,
    clock_warning: Option<String>,
    diagnostics: Vec<(&'static str, String)>,
}

/// Stamp `[t::]` / `[off::]` on the closed headline from the counted
/// Task Links the closed entry keeps. Deferred and dropped lines are
/// already gone; a worked link that is also carried still counts.
fn stamp_closed_session_clock<V: CloseVault>(
    ledger: &mut LedgerClosePlan,
    vault: &V,
    day_path: &Path,
    working_contents: &str,
    running: &RunningPomodoro,
) -> ClosedSessionClock {
    let facts =
        remaining_close_clock_facts(ledger, vault, day_path, working_contents);
    let verdict =
        clock_verdict(&facts.iter().map(|link| link.fact).collect::<Vec<_>>());
    let off_clock = matches!(verdict, ClockVerdict::OffClock);
    let session_name =
        ledger.closed_name.as_deref().or(running.name.as_deref());
    let clock_warning =
        mixed_close_clock_warning(session_name, &facts, verdict);
    let clock_note = via_clock_note(
        off_clock,
        facts.iter().filter_map(|link| link.resolution.as_ref()),
    );
    let diagnostics = close_clock_diagnostics(&facts);
    let entry_index = running.line.saturating_sub(1);
    let Some(headline) = ledger.contents.lines().nth(entry_index) else {
        return ClosedSessionClock {
            off_clock,
            clock_note,
            clock_warning,
            diagnostics,
        };
    };
    let clock = if off_clock {
        ClockKind::OffClock
    } else {
        ClockKind::Worked
    };
    let stamped = set_ledger_clock(headline, clock);
    if stamped != headline
        && let Some(updated) =
            replace_line(&ledger.contents, entry_index, &stamped)
    {
        ledger.contents = updated;
    }
    ClosedSessionClock {
        off_clock,
        clock_note,
        clock_warning,
        diagnostics,
    }
}

fn remaining_close_clock_facts<V: CloseVault>(
    ledger: &LedgerClosePlan,
    vault: &V,
    day_path: &Path,
    working_contents: &str,
) -> Vec<CloseClockFact> {
    let settings = note_tasks::read_settings(vault.bob_dir());
    let mut all_settings = settings.clone();
    all_settings.global_filter.clear();
    let day_relative =
        day_path.strip_prefix(vault.bob_dir()).unwrap_or(day_path);
    let mut event_rows = canonical_daily_date(day_relative)
        .map(|date| events_in_note(working_contents, date))
        .unwrap_or_default();
    let mut resolver = clock_resolver(vault);
    enrich_event_clocks(
        day_relative,
        working_contents,
        &mut event_rows,
        &mut resolver,
    );
    let mut same_note_scans: [Option<NoteTaskScan>; 2] = [None, None];
    let mut note_scans: HashMap<
        (PathBuf, bool),
        Option<(String, NoteTaskScan)>,
    > = HashMap::new();
    ledger
        .classified_links
        .iter()
        .filter(|link| {
            !matches!(
                link.role,
                LedgerLinkRole::Deferred
                    | LedgerLinkRole::Dropped
                    | LedgerLinkRole::Mentioned
            )
        })
        .map(|link| {
            resolve_close_clock_fact(
                vault,
                &mut resolver,
                &event_rows,
                day_path,
                day_relative,
                working_contents,
                link,
                &settings,
                &all_settings,
                &mut same_note_scans,
                &mut note_scans,
            )
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn resolve_close_clock_fact<V: CloseVault, S: HomeSource>(
    vault: &V,
    resolver: &mut HomeResolver<S>,
    events: &[EventNoteRow],
    day_path: &Path,
    day_relative: &Path,
    contents: &str,
    link: &super::ledger::ClassifiedLink,
    settings: &NoteTaskSettings,
    all_settings: &NoteTaskSettings,
    same_note_scans: &mut [Option<NoteTaskScan>; 2],
    note_scans: &mut HashMap<(PathBuf, bool), Option<(String, NoteTaskScan)>>,
) -> CloseClockFact {
    let unresolved = CloseClockFact {
        fact: LinkFact { off_clock: None },
        block_link: link.raw_target.clone(),
        text: None,
        resolution: None,
    };
    let embedded = link.role == LedgerLinkRole::Embedded;
    let lookup_settings = if embedded { all_settings } else { settings };
    if link.path_part.is_empty() {
        if let Some(event) = close_event_row_by_id(events, &link.block_id) {
            return close_fact_from_event(event, &link.raw_target);
        }
        let scan = same_note_scans[usize::from(embedded)]
            .get_or_insert_with(|| note_tasks::scan(contents, lookup_settings));
        return match lookup_task_in_scan(scan, &link.block_id) {
            Ok(task) => close_fact_from_task(
                resolver,
                day_relative,
                contents,
                task.line_index,
                &task.description,
                &link.raw_target,
            ),
            Err(_) => unresolved,
        };
    }
    let path = match vault.resolve_target(day_path, &link.path_part) {
        LinkResolution::Found(path) => path,
        LinkResolution::Ambiguous | LinkResolution::Missing => {
            return unresolved;
        }
    };
    let cache_key = (path.clone(), embedded);
    let entry = note_scans.entry(cache_key).or_insert_with(|| {
        let note = vault.read_latest(&path).ok()??;
        let scan = note_tasks::scan(&note, lookup_settings);
        Some((note, scan))
    });
    let Some((note, scan)) = entry.as_ref() else {
        return unresolved;
    };
    match lookup_task_in_scan(scan, &link.block_id) {
        Ok(task) => {
            let residence = path.strip_prefix(vault.bob_dir()).unwrap_or(&path);
            close_fact_from_task(
                resolver,
                residence,
                note,
                task.line_index,
                &task.description,
                &link.raw_target,
            )
        }
        Err(_) => unresolved,
    }
}

fn close_event_row_by_id<'a>(
    events: &'a [EventNoteRow],
    block_id: &str,
) -> Option<&'a EventNoteRow> {
    let mut found = None;
    for event in events {
        if event.kind != EventKind::Task {
            continue;
        }
        if event.block_id.as_deref() != Some(block_id) {
            continue;
        }
        if found.replace(event).is_some() {
            return None;
        }
    }
    found
}

fn close_fact_from_event(
    event: &EventNoteRow,
    block_link: &str,
) -> CloseClockFact {
    let resolution = ClockResolution {
        off_clock: event.off_clock,
        source: event.clock_source,
        note: event.clock_note.clone(),
        conflict: matches!(
            event.clock_tag,
            super::super::clock_tags::ClockTag::Conflict { .. }
        ),
        key: event.clock_key.clone(),
    };
    CloseClockFact {
        fact: LinkFact {
            off_clock: Some(resolution.off_clock),
        },
        block_link: block_link.to_string(),
        text: Some(event.title.clone()),
        resolution: Some(resolution),
    }
}

fn close_fact_from_task<S: HomeSource>(
    resolver: &mut HomeResolver<S>,
    residence_path: &Path,
    contents: &str,
    line_index: usize,
    description: &str,
    block_link: &str,
) -> CloseClockFact {
    let line = contents.lines().nth(line_index).unwrap_or("");
    let resolution = effective_clock(resolver, residence_path, line);
    CloseClockFact {
        fact: LinkFact {
            off_clock: Some(resolution.off_clock),
        },
        block_link: block_link.to_string(),
        text: Some(close_task_text(description)),
        resolution: Some(resolution),
    }
}

fn close_clock_diagnostics(
    links: &[CloseClockFact],
) -> Vec<(&'static str, String)> {
    let mut diagnostics = Vec::new();
    let mut seen = BTreeSet::new();
    for link in links {
        let Some(resolution) = link.resolution.as_ref() else {
            continue;
        };
        let Some(code) = resolution.capture_warning_code() else {
            continue;
        };
        if !seen.insert((code, link.block_link.clone())) {
            continue;
        }
        let message = match code {
            "clock_tag_conflict" => {
                let label = link
                    .text
                    .as_deref()
                    .map(close_clock_link_label)
                    .filter(|label| !label.is_empty());
                match label {
                    Some(label) => {
                        format!("◌ {label} has both #on and #off; #on wins")
                    }
                    None => format!(
                        "◌ {} has both #on and #off; #on wins",
                        link.block_link
                    ),
                }
            }
            "note_offclock_invalid" => {
                let note = resolution.note.as_deref().unwrap_or("a note");
                let key = resolution.key.as_deref().unwrap_or("offclock");
                format!(
                    "◌ {note} has an invalid {key}: value; that task stays on the clock"
                )
            }
            _ => continue,
        };
        diagnostics.push((code, message));
    }
    diagnostics
}

fn mixed_close_clock_warning(
    session_name: Option<&str>,
    links: &[CloseClockFact],
    verdict: ClockVerdict,
) -> Option<String> {
    let has_off_clock =
        links.iter().any(|link| link.fact.off_clock == Some(true));
    if !has_off_clock || matches!(verdict, ClockVerdict::OffClock) {
        return None;
    }
    let name = session_name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("the session");
    let detail = match verdict {
        ClockVerdict::Worked {
            reason: ClockReason::Unresolved { first },
        } => {
            let link = links
                .get(first)
                .map(|link| link.block_link.as_str())
                .unwrap_or("a Task Link");
            format!("{link} does not resolve")
        }
        ClockVerdict::Worked {
            reason: ClockReason::Mixed { first_on_clock },
        } => {
            let label = links
                .get(first_on_clock)
                .and_then(|link| link.text.as_deref())
                .map(close_clock_link_label)
                .filter(|label| !label.is_empty());
            match label {
                Some(label) => format!("it also links {label}"),
                None => {
                    let link = links
                        .get(first_on_clock)
                        .map(|link| link.block_link.as_str())
                        .unwrap_or("another task");
                    format!("it also links {link}")
                }
            }
        }
        _ => return None,
    };
    Some(format!("◌ {name} stays on the clock: {detail}"))
}

fn close_clock_link_label(text: &str) -> String {
    text.split_whitespace()
        .filter(|token| {
            !token.starts_with('#')
                && !token.starts_with('[')
                && !token.starts_with('^')
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn build_close_clock<V: CloseVault>(
    day_path: &Path,
    day_contents: &str,
    running: &RunningPomodoro,
    now: NaiveDateTime,
    vault: &V,
) -> Option<CloseClock> {
    let day_relative =
        day_path.strip_prefix(vault.bob_dir()).unwrap_or(day_path);
    let entry_line = day_contents.lines().nth(running.line.checked_sub(1)?)?;
    close_clock_for_entry(day_relative, entry_line, now)
}

fn close_clock_for_entry(
    day_relative: &Path,
    entry_line: &str,
    now: NaiveDateTime,
) -> Option<CloseClock> {
    super::super::task_status_hooks::canonical_daily_date(day_relative)?;
    let session_start_min =
        u16::try_from(parse_adjustment_range(entry_line)?.start_minutes)
            .ok()?;
    let close_at_min = u16::try_from(now.hour() * 60 + now.minute()).ok()?;
    Some(CloseClock {
        day_relative: day_relative.to_path_buf(),
        session_start_min,
        close_at_min,
    })
}

/// Map every numbered link to the task row that owns its task, by task
/// identity rather than the row's first ledger line. A task gets one row,
/// registered from the first ledger line that mentions it, so an earlier
/// unnumbered (mentioned or struck) line can own the row while a later
/// numbered line carries the task's number.
fn link_row_mapping<V: CloseVault>(
    vault: &V,
    day_path: &Path,
    task_indices: &BTreeMap<TaskKey, usize>,
    unresolved_indices: &BTreeMap<String, usize>,
    task_links: &[NumberedTaskLink],
) -> BTreeMap<u32, usize> {
    let mut mapping = BTreeMap::new();
    for link in task_links {
        let row = match vault.resolve_target(day_path, &link.path_part) {
            LinkResolution::Found(path) => {
                task_indices.get(&(path, link.block_id.clone())).copied()
            }
            LinkResolution::Missing | LinkResolution::Ambiguous => {
                let key = format!("{}#^{}", link.path_part, link.block_id);
                unresolved_indices.get(&key).copied()
            }
        };
        if let Some(row) = row {
            mapping.insert(link.index, row);
        }
    }
    mapping
}

fn assign_task_indices(
    tasks: &mut [PomodoroCloseTask],
    task_links: &[NumberedTaskLink],
    link_rows: &BTreeMap<u32, usize>,
) {
    let mut best_by_row: BTreeMap<usize, u32> = BTreeMap::new();
    for link in task_links {
        if let Some(row) = link_rows.get(&link.index).copied()
            && let Some(current) = best_by_row.get(&row).copied()
        {
            if link.index < current {
                best_by_row.insert(row, link.index);
            }
        } else if let Some(row) = link_rows.get(&link.index).copied() {
            best_by_row.insert(row, link.index);
        }
    }
    for (row, task) in tasks.iter_mut().enumerate() {
        if task.role == CloseTaskRole::Subtask {
            task.index = None;
            continue;
        }
        task.index = best_by_row.get(&row).copied();
    }
}

fn emit_listed_status_warnings<V: CloseVault>(
    planner: &mut ClosePlanner<'_, V>,
    task_links: &[NumberedTaskLink],
    link_rows: &BTreeMap<u32, usize>,
) {
    let mut by_link: BTreeMap<u32, &NumberedTaskLink> = BTreeMap::new();
    for link in task_links {
        if link.source == TaskLinkSource::Listed {
            by_link.insert(link.index, link);
        }
    }
    // Group listed links by row; warn at most once per row using the lowest
    // listed number on that row.
    let mut listed_by_row: BTreeMap<usize, Vec<&NumberedTaskLink>> =
        BTreeMap::new();
    for link in by_link.values() {
        if let Some(row) = link_rows.get(&link.index).copied() {
            listed_by_row.entry(row).or_default().push(*link);
        }
    }
    for (row, links) in listed_by_row {
        let (resolved, resolved_path, block_id, row_status_name) =
            match planner.tasks.get(row) {
                Some(task) => (
                    task.resolved,
                    task.resolved_path.clone(),
                    task.block_id.clone(),
                    task.status_name.clone(),
                ),
                None => continue,
            };
        if !resolved {
            continue;
        }
        let Some(first) = links.iter().min_by_key(|link| link.index) else {
            continue;
        };
        let number = first.index;
        let Some(resolved_path) = resolved_path else {
            continue;
        };
        let key = (resolved_path, block_id);
        let Ok(Some(note_task)) = planner.task_for_key(&key, true) else {
            continue;
        };
        let status_name =
            row_status_name.unwrap_or_else(|| note_task.status_name.clone());
        // Fall back to the refreshed row name when the lookup has none.
        let status_name = if status_name.is_empty() {
            note_task.status_name.clone()
        } else {
            status_name
        };
        match first.outcome {
            super::selection::TaskLinkOutcome::InProgress
            | super::selection::TaskLinkOutcome::Parked
                if note_task.status_type != TaskStatusType::InProgress =>
            {
                planner.row_warning(
                    row,
                    format!(
                        "task {number} `{}` is {status_name}, so it was not started",
                        first.block_link
                    ),
                );
            }
            super::selection::TaskLinkOutcome::Complete
                if note_task.status_type != TaskStatusType::Done
                    && note_task.status_symbol != 'x' =>
            {
                planner.row_warning(
                    row,
                    format!(
                        "task {number} `{}` is {status_name}, so it was not completed",
                        first.block_link
                    ),
                );
            }
            _ => {}
        }
    }
}

/// Resolved-identity duplicate guard for parking: two numbered links that
/// resolve to the same vault task must agree on the entire outcome including
/// carry. Ordinary worked and parked conflict; two parked occurrences are
/// allowed. Only runs when parking is involved, so unrelated existing
/// selections keep their historical merging behavior.
fn check_resolved_park_conflicts<V: CloseVault>(
    vault: &V,
    day_path: &Path,
    task_links: &[NumberedTaskLink],
) -> Result<(), PomodoroClosePlanError> {
    if !task_links
        .iter()
        .any(|link| link.outcome == TaskLinkOutcome::Parked)
    {
        return Ok(());
    }
    let mut by_key: BTreeMap<TaskKey, Vec<&NumberedTaskLink>> = BTreeMap::new();
    for link in task_links {
        let LinkResolution::Found(path) =
            vault.resolve_target(day_path, &link.path_part)
        else {
            continue;
        };
        by_key
            .entry((path, link.block_id.clone()))
            .or_default()
            .push(link);
    }
    for links in by_key.values() {
        if links.len() < 2 {
            continue;
        }
        let first_outcome = links[0].outcome;
        if links.iter().any(|link| link.outcome != first_outcome) {
            let mut indices: Vec<u32> =
                links.iter().map(|link| link.index).collect();
            indices.sort_unstable();
            return Err(PomodoroClosePlanError::Selection(
                CloseSelectionError::ConflictingDuplicate {
                    indices,
                    block_link: links[0].block_link.clone(),
                },
            ));
        }
    }
    Ok(())
}

fn close_role(role: LedgerLinkRole) -> CloseTaskRole {
    match role {
        LedgerLinkRole::Worked => CloseTaskRole::Worked,
        LedgerLinkRole::Mentioned => CloseTaskRole::Mentioned,
        LedgerLinkRole::Deferred => CloseTaskRole::Deferred,
        LedgerLinkRole::Dropped => CloseTaskRole::Dropped,
        LedgerLinkRole::Struck => CloseTaskRole::Struck,
        LedgerLinkRole::Embedded => CloseTaskRole::Embedded,
    }
}

pub(crate) fn lookup_task(
    contents: &str,
    settings: &NoteTaskSettings,
    block_id: &str,
) -> Result<NoteTask, String> {
    let scan = note_tasks::scan(contents, settings);
    lookup_task_in_scan(&scan, block_id)
}

pub(crate) fn lookup_task_in_scan(
    scan: &NoteTaskScan,
    block_id: &str,
) -> Result<NoteTask, String> {
    match scan.by_block_id(block_id) {
        BlockIdLookup::Found(task) => Ok(task.clone()),
        BlockIdLookup::NotATask {
            line_index,
            excerpt,
        } => Err(format!(
            "contains ^{block_id} on a non-task line {} ({excerpt})",
            line_index + 1
        )),
        BlockIdLookup::Duplicate(count) => Err(format!(
            "contains duplicate ^{block_id} IDs ({count} lines)"
        )),
        BlockIdLookup::Missing => {
            Err(format!("has no task with block ID ^{block_id}"))
        }
    }
}

fn work_log_node(node: &WorkLogNode) -> capture_work_log::WorkLogNode {
    capture_work_log::WorkLogNode {
        marker: node.marker.clone(),
        body_text: node.body_text.clone(),
        children: node.children.iter().map(work_log_node).collect(),
        source_line: node.source_line,
    }
}

fn retire_embedded_links(
    line: &str,
    targets: &BTreeSet<TaskKey>,
    vault: &impl CloseVault,
    day_path: &Path,
) -> String {
    let tokens = wikilink_tokens(line);
    let mut edits = Vec::new();
    for token in tokens.iter().filter(|token| token.embedded) {
        let LinkResolution::Found(path) =
            vault.resolve_target(day_path, &token.path_part)
        else {
            continue;
        };
        if !targets.contains(&(path, token.block_id.clone())) {
            continue;
        }
        let prefix = pomodoro_marker_prefix(line, token.start);
        edits.push((prefix.start, token.end, format!("~~{}~~", token.token)));
    }
    apply_edits(line, edits)
}

/// Plan a Pomodoro `x` recurring root through the recurrence planner.
fn plan_pomodoro_recurring_close(
    bob_dir: &Path,
    contents: &str,
    note_path: &Path,
    task_line: usize,
    close_minute: Option<NaiveDateTime>,
    date: &str,
) -> Result<crate::native::task_recur::RecurClosePlan, String> {
    use std::collections::HashSet;

    use crate::native::{collect_done as done, task_recur};
    let mut used = HashSet::new();
    for id in done::block_ids_in_markdown(contents) {
        used.insert(id);
    }
    // Pair the note with its `done/` archive for occurrence minting.
    // The frontmatter override wins; otherwise use the canonical path.
    let relative = note_path
        .strip_prefix(bob_dir)
        .unwrap_or(note_path)
        .to_path_buf();
    used.extend(done::partner_ids_on_disk(bob_dir, &relative, contents));
    let archive_relative =
        done::done_tasks_archive_path(contents).or_else(|| {
            crate::native::collect_done::pair::canonical_archive_path(&relative)
        });
    if let Some(archive_rel) = archive_relative {
        let archive_abs = bob_dir.join(&archive_rel);
        if let Ok(text) = std::fs::read_to_string(&archive_abs) {
            for id in done::block_ids_in_markdown(&text) {
                used.insert(id);
            }
        }
    }
    let auto_link = crate::native::config::recur::load_recur_config(
        &crate::native::config::config_path(),
    )
    .map(|config| config.auto_link)
    .unwrap_or_default();
    let tasks_settings =
        crate::native::task_status_hooks::read_tasks_settings(bob_dir);
    // The witnessed minute when the close carries one; otherwise the
    // completion date at midnight, so next-date math still counts from
    // the gesture day.
    let at = close_minute.unwrap_or_else(|| {
        chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .ok()
            .and_then(|day| day.and_hms_opt(0, 0, 0))
            .unwrap_or_else(|| chrono::Local::now().naive_local())
    });
    task_recur::plan_recurring_close(task_recur::RecurCloseInput {
        contents,
        note_path,
        task_line,
        kind: task_recur::CloseKind::Done,
        clock: task_recur::GestureClock { at },
        auto_link,
        used_ids: &used,
        settings: &tasks_settings,
    })
    .map_err(|refusal| refusal.message)
}

#[cfg(test)]
mod clock_tests {
    use super::*;

    fn at(hour: u32, minute: u32) -> NaiveDateTime {
        chrono::NaiveDate::from_ymd_opt(2026, 10, 29)
            .expect("date")
            .and_hms_opt(hour, minute, 0)
            .expect("time")
    }

    #[test]
    fn only_canonical_daily_timed_entries_supply_a_close_clock() {
        let day = Path::new("2026/20261029.md");
        assert!(
            close_clock_for_entry(day, "- [ ] () — MEET", at(9, 0)).is_none()
        );
        assert!(close_clock_for_entry(
            Path::new("20261029.md"),
            "- [ ] (**0800-0900** [t:: 60m]) — MEET",
            at(9, 0),
        )
        .is_none());

        let clock = close_clock_for_entry(
            day,
            "- [ ] (**0800-0900** [t:: 60m]) — MEET",
            at(8, 30),
        )
        .expect("timed daily entry clock");
        assert_eq!(clock.session_start_min, 480);
        assert_eq!(clock.close_at_min, 510);
    }
}
