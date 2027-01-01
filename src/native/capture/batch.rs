//! Staged batch planning and shared plan/detail types.
use super::*;
use crate::native::block_ids_in_use::BlockIdsInUse;
use crate::native::idea_notes::{partner_on_disk_with, Partner};
use crate::native::notebooks::VaultSnapshot;
use crate::native::task_settle::SettleContext;
use std::collections::HashSet;

#[derive(Default)]
pub(crate) struct CaptureBatchPlanner {
    /// Commit batches share one lazy archive census. Live previews leave
    /// this note-local and never open done/ for an ID.
    pub(super) id_reservations: collect_done::BlockIdReservations<'static>,
    pub(super) files: Vec<BatchTextFile>,
    pub(super) by_path: HashMap<PathBuf, usize>,
    move_edges: Vec<(PathBuf, PathBuf)>,
    moved_origins: HashMap<(PathBuf, String), MovedOrigin>,
    created_tasks: HashSet<(PathBuf, String)>,
    lineage_steps: Vec<LineageStep>,
    item_pre_day: Option<Option<String>>,
    /// Like `item_pre_day`, while one [`DayStep`] is planned.
    step_pre_day: Option<Option<String>>,
    item_day_steps: Vec<DayStep>,
    item_consumed_links: Vec<ConsumedLinkJson>,
    pub(super) read_guards: BatchReadGuards,
    notebook_snapshot: Option<VaultSnapshot>,
    pub(super) dependent_provenance:
        BTreeMap<(PathBuf, String), BTreeSet<(PathBuf, String)>>,
    /// Headline a last-entry close skipped, keyed by day file. A later
    /// skipping close overwrites it; a same-capture unnamed start may
    /// take it. Never written on its own.
    skipped_continuations: HashMap<PathBuf, String>,
    /// New tasks without a block ID, followed by line through every later
    /// edit of their note.
    followed_tasks: Vec<FollowedTask>,
    /// Every note this planner read from disk, one entry per read.
    #[cfg(test)]
    pub(super) note_opens: Vec<PathBuf>,
}

/// Where a new task without a block ID is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FollowedTask {
    /// Its place in the batch's items.
    pub(super) item: usize,
    pub(super) note: PathBuf,
    /// 0-based line of the task in the note's staged text.
    pub(super) line: usize,
}

/// What one task of an item that creates several did to the day note. Its
/// refs name lines of its own `before` and `after`, exactly as if the task
/// were an item by itself.
pub(super) struct DayStep {
    pub(super) before: String,
    pub(super) after: String,
    pub(super) refs: Vec<PomodoroBlockRef>,
}

/// Inputs consulted during planning even when the batch does not write them.
#[derive(Default)]
pub(super) struct BatchReadGuards {
    files: BTreeMap<PathBuf, Option<String>>,
    scan_paths: Option<Vec<PathBuf>>,
    /// What filing a question's answer read.
    filing: crate::native::host_catalog::ReadDependencies,
}

impl BatchReadGuards {
    pub(super) fn files(&self) -> &BTreeMap<PathBuf, Option<String>> {
        &self.files
    }

    pub(super) fn scan_paths(&self) -> Option<&[PathBuf]> {
        self.scan_paths.as_deref()
    }

    pub(super) fn validate(&self, bob_dir: &Path) -> Result<(), CaptureError> {
        if let Some(expected) = &self.scan_paths {
            let mut current = collect_done::link_repair_markdown_files(bob_dir)
                .map_err(|error| CaptureError::io(error.to_string()))?;
            current.sort();
            if &current != expected {
                return Err(CaptureError::io(
                    "vault Markdown membership changed after merge planning",
                )
                .with_typed(CaptureFailureKind::NoteChanged));
            }
        }
        for (path, expected) in &self.files {
            let current = match fs::read(path) {
                Ok(bytes) => Some(bytes),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => return Err(CaptureError::io(error.to_string())),
            };
            if current.as_deref()
                != expected.as_ref().map(|text| text.as_bytes())
            {
                return Err(CaptureError::io(format!(
                    "read input {} changed on disk after planning",
                    path.display()
                ))
                .with_typed(CaptureFailureKind::NoteChanged));
            }
        }
        self.filing.validate(bob_dir)
    }
}

#[derive(Clone)]
pub(super) struct MovedOrigin {
    pub(super) destination: PathBuf,
    pub(super) item_number: usize,
}

pub(super) struct BatchTextFile {
    pub(super) path: PathBuf,
    pub(super) existed: bool,
    pub(super) present: bool,
    pub(super) original: String,
    pub(super) current: String,
}

#[derive(Debug)]
pub(crate) struct StagedTextFile {
    pub(crate) target: PathBuf,
    pub(crate) target_existed: bool,
    pub(crate) original_target: String,
    pub(crate) updated_target: String,
}

impl CaptureBatchPlanner {
    pub(super) fn guard_merge_scan(
        &mut self,
        mut paths: Vec<PathBuf>,
    ) -> Result<(), CaptureError> {
        paths.sort();
        if self
            .read_guards
            .scan_paths
            .as_ref()
            .is_some_and(|previous| previous != &paths)
        {
            return Err(CaptureError::io(
                "vault Markdown membership changed during merge planning",
            )
            .with_typed(CaptureFailureKind::NoteChanged));
        }
        self.read_guards.scan_paths = Some(paths);
        Ok(())
    }

    pub(super) fn guard_merge_read(
        &mut self,
        path: &Path,
        snapshot: Option<String>,
    ) {
        let original = self
            .by_path
            .get(path)
            .map(|index| {
                let file = &self.files[*index];
                file.existed.then(|| file.original.clone())
            })
            .unwrap_or(snapshot);
        self.read_guards
            .files
            .entry(path.to_path_buf())
            .or_insert(original);
    }

    /// The Markdown notes this capture changes, by absolute path.
    pub(super) fn changed_notes(&self) -> Vec<(PathBuf, String)> {
        self.note_changes()
            .map(|(path, _, current)| (path.to_path_buf(), current.to_string()))
            .collect()
    }

    /// The other note of the idea-note pair of the note at `path`, as this
    /// capture leaves it.
    pub(super) fn partner_of(
        &self,
        bob_dir: &Path,
        path: &Path,
        contents: &str,
    ) -> Option<Partner<'static>> {
        let relative = path.strip_prefix(bob_dir).unwrap_or(path);
        partner_on_disk_with(bob_dir, relative, contents, |partner| {
            let partner = bob_dir.join(partner);
            self.peek_text(&partner)
                .or_else(|| fs::read_to_string(partner).ok())
        })
    }

    /// The block IDs that a new row in the note at `path`, with this text,
    /// cannot take.
    pub(super) fn ids_in_use(
        &self,
        bob_dir: &Path,
        path: &Path,
        contents: &str,
    ) -> BlockIdsInUse {
        BlockIdsInUse::in_note(contents)
            .with_partner(self.partner_of(bob_dir, path, contents))
    }

    /// Each changed Markdown note, before and after this capture.
    pub(super) fn note_changes(
        &self,
    ) -> impl Iterator<Item = (&Path, &str, &str)> {
        self.files
            .iter()
            .filter(|file| {
                file.present
                    && file.current != file.original
                    && file
                        .path
                        .extension()
                        .is_some_and(|extension| extension == "md")
            })
            .map(|file| {
                (
                    file.path.as_path(),
                    file.original.as_str(),
                    file.current.as_str(),
                )
            })
    }

    /// Refuse the commit when a file that decided how a note is grouped
    /// changes. One that is not text decided nothing.
    pub(super) fn guard_settle(&mut self, settle: &SettleContext) {
        for read in settle.reads() {
            if let Ok(text) = read.utf8_contents() {
                self.guard_merge_read(&read.path, text);
            }
        }
    }

    /// Refuse the commit when anything a question's filing read changes.
    pub(super) fn guard_filing(
        &mut self,
        reads: crate::native::host_catalog::ReadDependencies,
    ) {
        self.read_guards.filing.extend(reads);
    }

    /// Register a commit-time read guard on a planning input that is not a
    /// batch note (Bob's config, plugin data). The file is read straight
    /// from disk and never enters `files` / `by_path`, so `staged_snapshot()`
    /// and every vault overlay stay note-only.
    pub(super) fn guard_input_file(
        &mut self,
        path: &Path,
    ) -> Result<(), CaptureError> {
        let text = match fs::read_to_string(path) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(fs_error("read input", path, error)),
        };
        self.guard_merge_read(path, text);
        Ok(())
    }

    pub(super) fn set_skipped_continuation(
        &mut self,
        path: &Path,
        headline: String,
    ) {
        self.skipped_continuations
            .insert(path.to_path_buf(), headline);
    }

    pub(super) fn take_skipped_continuation(
        &mut self,
        path: &Path,
    ) -> Option<String> {
        self.skipped_continuations.remove(path)
    }

    pub(super) fn begin_item(&mut self, pre_day: Option<String>) {
        self.item_pre_day = Some(pre_day);
        self.step_pre_day = None;
        self.item_day_steps.clear();
        self.item_consumed_links.clear();
    }

    pub(super) fn item_pre_day(&self, path: &Path) -> Option<String> {
        self.pre_day_or_original(self.item_pre_day.as_ref()?, path)
    }

    fn pre_day_or_original(
        &self,
        pre_day: &Option<String>,
        path: &Path,
    ) -> Option<String> {
        pre_day.clone().or_else(|| {
            self.by_path
                .get(path)
                .map(|index| self.files[*index].original.clone())
        })
    }

    /// Start a [`DayStep`] of the current item.
    pub(super) fn begin_day_step(&mut self, day: &Path) {
        self.step_pre_day = Some(self.peek_text(day));
    }

    /// The day text Pomodoro refs name lines of right now: the current
    /// step's, or the item's outside of one.
    pub(super) fn refs_pre_day(&self, day: &Path) -> Option<String> {
        let pre_day =
            self.step_pre_day.as_ref().or(self.item_pre_day.as_ref())?;
        self.pre_day_or_original(pre_day, day)
    }

    /// Finish the step with the Pomodoros it touched.
    pub(super) fn end_day_step(
        &mut self,
        day: &Path,
        refs: Vec<PomodoroBlockRef>,
    ) {
        let before = self.refs_pre_day(day);
        self.step_pre_day = None;
        let (Some(before), Some(after)) = (before, self.peek_text(day)) else {
            debug_assert!(
                refs.is_empty(),
                "pomodoro block refs without a loaded day file"
            );
            return;
        };
        if before != after || !refs.is_empty() {
            self.item_day_steps.push(DayStep {
                before,
                after,
                refs,
            });
        }
    }

    pub(super) fn take_day_steps(&mut self) -> Vec<DayStep> {
        std::mem::take(&mut self.item_day_steps)
    }

    pub(super) fn record_consumed_links(
        &mut self,
        links: impl IntoIterator<Item = ConsumedLinkJson>,
    ) {
        self.item_consumed_links.extend(links);
    }

    pub(super) fn take_consumed_links(&mut self) -> Vec<ConsumedLinkJson> {
        std::mem::take(&mut self.item_consumed_links)
    }

    pub(super) fn currently_exists(
        &mut self,
        path: &Path,
    ) -> Result<bool, CaptureError> {
        let index = self.ensure_loaded(path)?;
        Ok(self.files[index].present)
    }

    pub(super) fn read_existing(
        &mut self,
        path: &Path,
    ) -> Result<String, CaptureError> {
        let index = self.ensure_loaded(path)?;
        if !self.files[index].present {
            return Err(CaptureError::io(format!(
                "note does not exist: {}",
                path.display()
            )));
        }
        Ok(self.files[index].current.clone())
    }

    /// Load a batch **note** (it joins `staged_snapshot()`); guard non-note
    /// planning inputs with [`Self::guard_input_file`] instead.
    pub(super) fn current_contents(
        &mut self,
        path: &Path,
    ) -> Result<Option<String>, CaptureError> {
        let index = self.ensure_loaded(path)?;
        Ok(self.files[index]
            .present
            .then(|| self.files[index].current.clone()))
    }

    /// Read from the batch byte snapshot through the planner's overlay.
    /// Existing staged content wins; otherwise the captured disk text becomes
    /// the exact preimage for any later staged write, avoiding a second disk
    /// read while preserving the commit-time drift check.
    pub(super) fn current_contents_from_snapshot(
        &mut self,
        path: &Path,
        snapshot: Option<String>,
    ) -> Result<Option<String>, CaptureError> {
        if let Some(index) = self.by_path.get(path).copied() {
            let file = &self.files[index];
            return Ok(file.present.then(|| file.current.clone()));
        }
        let Some(contents) = snapshot else {
            return Ok(None);
        };
        let index = self.files.len();
        self.by_path.insert(path.to_path_buf(), index);
        self.files.push(BatchTextFile {
            path: path.to_path_buf(),
            existed: true,
            present: true,
            original: contents.clone(),
            current: contents.clone(),
        });
        Ok(Some(contents))
    }

    /// Non-loading peek at a file's staged text: `None` when the file
    /// was never touched (so batches that never touch the day file gain
    /// no new error path) or does not exist.
    pub(super) fn peek_text(&self, path: &Path) -> Option<String> {
        let index = *self.by_path.get(path)?;
        let file = &self.files[index];
        file.present.then(|| file.current.clone())
    }

    /// [`peek_text`](Self::peek_text) without a copy.
    pub(super) fn staged_text(&self, path: &Path) -> Option<&str> {
        let file = &self.files[*self.by_path.get(path)?];
        file.present.then_some(file.current.as_str())
    }

    /// Keep track of the new task on `line` of the staged `note`.
    pub(super) fn follow_task(
        &mut self,
        item: usize,
        note: &Path,
        line: usize,
    ) {
        self.followed_tasks.push(FollowedTask {
            item,
            note: note.to_path_buf(),
            line,
        });
    }

    /// The followed tasks whose own line is still as it was written.
    pub(super) fn followed_tasks(&self) -> &[FollowedTask] {
        &self.followed_tasks
    }

    /// Replace a file's staged text, and move the tasks followed in it.
    fn set_staged(&mut self, index: usize, updated: String) {
        let file = &mut self.files[index];
        if file.current != updated
            && self
                .followed_tasks
                .iter()
                .any(|task| task.note == file.path)
        {
            let before: Vec<&str> = file.current.lines().collect();
            let after: Vec<&str> = updated.lines().collect();
            let (old_to_new, _) = line_maps(&before, &after);
            self.followed_tasks.retain_mut(|task| {
                if task.note != file.path {
                    return true;
                }
                let line = old_to_new.get(&task.line);
                task.line = line.copied().unwrap_or_default();
                line.is_some()
            });
        }
        file.present = true;
        file.current = updated;
    }

    /// Original and current text for an already-loaded file that exists.
    pub(super) fn loaded_texts(&self, path: &Path) -> Option<(String, String)> {
        let (original, current) = self.loaded(path)?;
        Some((original.to_owned(), current.to_owned()))
    }

    /// [`loaded_texts`](Self::loaded_texts) without a copy.
    pub(super) fn loaded(&self, path: &Path) -> Option<(&str, &str)> {
        let file = &self.files[*self.by_path.get(path)?];
        file.present
            .then_some((file.original.as_str(), file.current.as_str()))
    }

    pub(super) fn overlay_notebook_snapshot(
        &mut self,
        bob_dir: &Path,
    ) -> Result<VaultSnapshot, CaptureError> {
        if self.notebook_snapshot.is_none() {
            let snapshot = VaultSnapshot::load(bob_dir);
            if let Some(first) = snapshot.io_errors.first() {
                let more = snapshot.io_errors.len() - 1;
                let suffix = if more > 0 {
                    format!(" (+{more} more)")
                } else {
                    String::new()
                };
                return Err(CaptureError::io(format!(
                    "the vault scan was incomplete: {first}{suffix}"
                )));
            }
            self.notebook_snapshot = Some(snapshot);
        }
        let overlay = self.staged_snapshot().into_iter().filter_map(
            |(absolute, contents)| {
                let contents = contents?;
                let relative =
                    absolute.strip_prefix(bob_dir).ok()?.to_path_buf();
                Some((relative, contents))
            },
        );
        Ok(self
            .notebook_snapshot
            .as_ref()
            .expect("notebook snapshot just loaded")
            .with_overlay(overlay))
    }

    /// Every path this batch has loaded, whether or not a file is there.
    pub(super) fn loaded_paths(&self) -> impl Iterator<Item = &Path> {
        self.files.iter().map(|file| file.path.as_path())
    }

    /// Every Markdown note of the vault this batch has loaded and not
    /// removed, by vault-relative path, with its current text.
    pub(super) fn loaded_notes<'a>(
        &'a self,
        bob_dir: &'a Path,
    ) -> impl Iterator<Item = (&'a Path, &'a str)> {
        self.files
            .iter()
            .filter(|file| file.present)
            .filter_map(move |file| {
                let relative = file.path.strip_prefix(bob_dir).ok()?;
                relative
                    .extension()?
                    .eq_ignore_ascii_case("md")
                    .then_some((relative, file.current.as_str()))
            })
    }

    pub(super) fn staged_snapshot(&self) -> BTreeMap<PathBuf, Option<String>> {
        self.files
            .iter()
            .map(|file| {
                (
                    file.path.clone(),
                    file.present.then(|| file.current.clone()),
                )
            })
            .collect()
    }

    pub(super) fn stage(
        &mut self,
        path: &Path,
        updated: String,
    ) -> Result<(), CaptureError> {
        let index = self.ensure_loaded(path)?;
        self.set_staged(index, updated);
        Ok(())
    }

    /// Stage a move-engine postimage bound to the exact snapshot the
    /// planner consumed. Already-staged files keep their original disk
    /// preimage and current overlay; newly staged files adopt the
    /// snapshot's existence/content as their preimage. Any disk drift
    /// from the consumed snapshot is the existing typed `NoteChanged`
    /// refusal, so the commit's preimage guard can never be bypassed
    /// by a second disk read adopting an intervening edit.
    pub(super) fn stage_snapshot_postimage(
        &mut self,
        path: &Path,
        snapshot_contents: Option<String>,
        postimage: String,
    ) -> Result<(), CaptureError> {
        if self.by_path.contains_key(path) {
            let index = self.by_path[path];
            self.set_staged(index, postimage);
            return Ok(());
        }
        match snapshot_contents {
            Some(expected) => {
                let on_disk = match fs::read(path) {
                    Ok(bytes) => match String::from_utf8(bytes) {
                        Ok(text) => Some(text),
                        Err(_) => {
                            return Err(CaptureError::io(format!(
                                "refusing to overwrite {}: note changed on disk after planning",
                                path.display()
                            ))
                            .with_typed(CaptureFailureKind::NoteChanged));
                        }
                    },
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        None
                    }
                    Err(error) => {
                        return Err(CaptureError::io(format!(
                            "failed to read {}: {error}",
                            path.display()
                        )));
                    }
                };
                if on_disk.as_deref() != Some(expected.as_str()) {
                    return Err(CaptureError::io(format!(
                        "refusing to overwrite {}: note changed on disk after planning",
                        path.display()
                    ))
                    .with_typed(CaptureFailureKind::NoteChanged));
                }
                let index = self.files.len();
                self.by_path.insert(path.to_path_buf(), index);
                self.files.push(BatchTextFile {
                    path: path.to_path_buf(),
                    existed: true,
                    present: true,
                    current: postimage,
                    original: expected,
                });
                Ok(())
            }
            None => {
                // No snapshot entry: the file did not exist when the
                // snapshot was built. If it exists now, that is a
                // concurrent creation; otherwise stage it as new.
                match fs::symlink_metadata(path) {
                    Ok(_) => Err(CaptureError::io(format!(
                        "refusing to overwrite {}: note was created on disk after planning",
                        path.display()
                    ))
                    .with_typed(CaptureFailureKind::NoteChanged)),
                    Err(error)
                        if error.kind() == io::ErrorKind::NotFound =>
                    {
                        let index = self.files.len();
                        self.by_path.insert(path.to_path_buf(), index);
                        self.files.push(BatchTextFile {
                            path: path.to_path_buf(),
                            existed: false,
                            present: true,
                            current: postimage.clone(),
                            original: String::new(),
                        });
                        Ok(())
                    }
                    Err(error) => Err(CaptureError::io(format!(
                        "failed to read {}: {error}",
                        path.display()
                    ))),
                }
            }
        }
    }

    pub(super) fn record_move(&mut self, source: &Path, destination: &Path) {
        self.move_edges
            .push((source.to_path_buf(), destination.to_path_buf()));
    }

    pub(super) fn accumulate_dependent_provenance(
        &mut self,
        dep_sources: BTreeMap<(PathBuf, String), BTreeSet<(PathBuf, String)>>,
    ) {
        for (dependent, sources) in dep_sources {
            self.dependent_provenance
                .entry(dependent)
                .or_default()
                .extend(sources);
        }
    }

    pub(super) fn moved_origin(
        &self,
        source: &Path,
        block_id: &str,
    ) -> Option<&MovedOrigin> {
        self.moved_origins
            .get(&(source.to_path_buf(), block_id.to_string()))
    }

    pub(super) fn record_moved_origin(
        &mut self,
        source: &Path,
        block_id: &str,
        destination: &Path,
        item_number: usize,
    ) {
        self.moved_origins.insert(
            (source.to_path_buf(), block_id.to_string()),
            MovedOrigin {
                destination: destination.to_path_buf(),
                item_number,
            },
        );
    }

    /// Record a task that this capture draft created after its canonical
    /// note path and block ID are both known.
    pub(super) fn record_created_task(&mut self, path: &Path, block_id: &str) {
        self.created_tasks
            .insert((path.to_path_buf(), block_id.to_string()));
    }

    pub(super) fn task_was_created(&self, path: &Path, block_id: &str) -> bool {
        self.created_tasks
            .contains(&(path.to_path_buf(), block_id.to_string()))
    }

    /// Whether this capture created a task with this block ID in any note.
    pub(super) fn created_task_named(&self, block_id: &str) -> bool {
        self.created_tasks.iter().any(|(_, id)| id == block_id)
    }

    /// Record an edit that put existing tasks on new lines, so the final
    /// check can still tell them from new ones.
    pub(super) fn record_lineage(&mut self, step: LineageStep) {
        self.lineage_steps.push(step);
    }

    /// Record a recurring close in the note `path`: `after` holds the next
    /// occurrence on the line where `before` holds the one being closed.
    pub(super) fn record_recurring_spawn(
        &mut self,
        path: &Path,
        before: &str,
        after: &str,
        line: usize,
    ) {
        self.record_lineage(LineageStep {
            source: path.to_path_buf(),
            source_text: before.to_owned(),
            destination: path.to_path_buf(),
            destination_text: after.to_owned(),
            roots: vec![(line, line)],
            moved: false,
        });
    }

    /// What is known so far about where tasks came from.
    pub(super) fn task_lineage(&self, draft: &str) -> TaskLineage {
        let steps = self.lineage_steps.clone();
        let touched: BTreeSet<&Path> = steps
            .iter()
            .flat_map(|step| [&step.source, &step.destination])
            .map(PathBuf::as_path)
            .collect();
        let originals = self
            .files
            .iter()
            .filter(|file| touched.contains(file.path.as_path()))
            .map(|file| (file.path.clone(), file.original.clone()))
            .collect();
        TaskLineage {
            steps,
            originals,
            created: self.created_tasks.clone(),
            draft: draft.to_owned(),
        }
    }

    /// Carry capture birth identity through a task move. Existing tasks do
    /// not enter the set merely because their path or block ID changes.
    pub(super) fn remap_created_task(
        &mut self,
        source: &Path,
        old_block_id: &str,
        destination: &Path,
        new_block_id: Option<&str>,
    ) {
        if self
            .created_tasks
            .remove(&(source.to_path_buf(), old_block_id.to_string()))
            && let Some(new_block_id) = new_block_id
        {
            self.record_created_task(destination, new_block_id);
        }
    }

    /// Load a batch **note** into the file table; non-note planning inputs
    /// use [`Self::guard_input_file`] so they never become vault overlays.
    pub(super) fn ensure_loaded(
        &mut self,
        path: &Path,
    ) -> Result<usize, CaptureError> {
        if let Some(index) = self.by_path.get(path) {
            return Ok(*index);
        }

        let present = path.exists();
        let original = if present {
            #[cfg(test)]
            self.note_opens.push(path.to_path_buf());
            read_target(path)?
        } else {
            String::new()
        };
        let index = self.files.len();
        self.by_path.insert(path.to_path_buf(), index);
        self.files.push(BatchTextFile {
            path: path.to_path_buf(),
            existed: present,
            present,
            current: original.clone(),
            original,
        });
        Ok(index)
    }

    pub(super) fn into_staged_files(
        self,
    ) -> Result<Vec<StagedTextFile>, CaptureError> {
        let CaptureBatchPlanner {
            files: staged,
            move_edges,
            ..
        } = self;
        let files: Vec<(usize, StagedTextFile)> = staged
            .into_iter()
            .enumerate()
            .filter(|(_, file)| {
                file.present && (!file.existed || file.current != file.original)
            })
            .map(|(index, file)| {
                (
                    index,
                    StagedTextFile {
                        target: file.path,
                        target_existed: file.existed,
                        original_target: file.original,
                        updated_target: file.current,
                    },
                )
            })
            .collect();
        let ordered = stable_move_write_order(&files, &move_edges)?;
        let mut files: Vec<Option<StagedTextFile>> =
            files.into_iter().map(|(_, file)| Some(file)).collect();
        Ok(ordered
            .into_iter()
            .map(|index| files[index].take().expect("ordered file exists"))
            .collect())
    }

    /// Look up an explicit open `@route+id` task through the batch overlay,
    /// enforcing unique task identity and open status before any tag or SASE edit.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn lookup_open_plus_task(
        &mut self,
        bob_dir: &Path,
        route: &str,
        block_id: &str,
        task_settings: &note_tasks::NoteTaskSettings,
        closed_verb: &str,
        closed_code: &'static str,
        usage_lookup_error: bool,
    ) -> Result<ExistingOpenTask, CaptureError> {
        let relative = super::plan::relative_target(Some(route));
        let target = bob_dir.join(&relative);
        let contents = self.read_existing(&target)?;
        let scan = note_tasks::scan(&contents, task_settings);
        let task =
            scan.lookup_capture_task(route, block_id).map_err(|msg| {
                if usage_lookup_error {
                    CaptureError::usage(msg)
                } else {
                    CaptureError::io(msg)
                }
            })?;
        if !task.status_type.is_open() {
            return Err(CaptureError::usage_code(
                format!(
                    "cannot {closed_verb} `@{route}+{block_id}` because it is closed ({})",
                    task.status_name
                ),
                closed_code,
            ));
        }
        let (_, _, previous_task_line) =
            task_line_slice(&contents, task.line_index, "task")?;
        Ok(ExistingOpenTask {
            target,
            relative,
            line_index: task.line_index,
            status_symbol: task.status_symbol,
            previous_task_line: strip_line_ending(previous_task_line)
                .to_string(),
        })
    }

    /// Apply guarded `%o:<tag>` additions onto an existing task line read via
    /// [`Self::read_existing`], preserving group conflicts and project `#hide`
    /// ownership.
    pub(super) fn apply_guarded_task_line_tags(
        &mut self,
        target: &Path,
        route: &str,
        block_id: &str,
        task_settings: &note_tasks::NoteTaskSettings,
        task_tags: &[capture_language::TaskTagIntent],
        catalog: &crate::native::task_tags::TaskTagCatalog,
    ) -> Result<ExistingTaskTagOutcome, CaptureError> {
        let contents = self.read_existing(target)?;
        let scan = note_tasks::scan(&contents, task_settings);
        let task = scan
            .lookup_capture_task(route, block_id)
            .map_err(CaptureError::io)?;
        let (line_start, line_end, physical) =
            task_line_slice(&contents, task.line_index, "task tag")?;
        let old_line = strip_line_ending(physical);
        if task_tags.is_empty() {
            return Ok(ExistingTaskTagOutcome {
                changed: false,
                current_task_line: old_line.to_string(),
                changed_tags: Vec::new(),
                added_hide: false,
            });
        }
        let mut updated_line = old_line.to_string();
        let target_label = format!("@{route}+{block_id}");
        let mut changed_tags = Vec::new();
        let mut added_hide = false;

        for intent in task_tags {
            let token = intent.token();
            let entry = intent.entry(catalog).ok_or_else(|| {
                CaptureError::usage(format!(
                    "`{token}` names no task tag Bob can write"
                ))
            })?;
            if entry.group
                == Some(crate::native::task_tags::TaskTagGroup::Agent)
                && let Some(retired) =
                    crate::native::agent_tags::first_retired_tag(&updated_line)
            {
                return Err(CaptureError::usage_code(
                    crate::native::agent_tags::retired_capture_message(retired),
                    crate::native::agent_tags::RETIRED_AGENT_TAG,
                ));
            }
            let tags =
                crate::native::task_line_tags::read(&updated_line, catalog);
            let should_add = if let Some(group) = entry.group {
                let members = tags
                    .group_members
                    .iter()
                    .filter(|member| member.group == Some(group))
                    .collect::<Vec<_>>();
                if let Some(member) = members.iter().find(|member| {
                    !member.name.eq_ignore_ascii_case(&entry.name)
                }) {
                    return Err(CaptureError::usage_code(
                        format!(
                            "cannot add `{}` to `{target_label}` while `{}` is in the same {} group; use Task Card Tags to swap it",
                            entry.tag,
                            format!("#{}", member.name),
                            group.as_str(),
                        ),
                        crate::native::capture_language::TAG_CONFLICT_CODE,
                    ));
                }
                members.len() != 1
            } else {
                !tags.present.iter().any(|present| {
                    present.name.eq_ignore_ascii_case(&entry.name)
                })
            };
            if !should_add {
                continue;
            }
            if entry.name.eq_ignore_ascii_case("hide") {
                if let Some(owner) = crate::native::task_line_tags::hide_owner(
                    &contents,
                    task.line_index,
                ) {
                    let ownership = match owner {
                        crate::native::task_line_tags::HideOwner::Prj => {
                            "the open project task owns `#hide`"
                        }
                        crate::native::task_line_tags::HideOwner::DatedProject => {
                            "the scheduled task in this dated project owns `#hide`"
                        }
                    };
                    return Err(CaptureError::usage_code(
                        format!(
                            "cannot add `#hide` to `{target_label}` because {ownership}; change the project schedule first"
                        ),
                        "tag_owned_by_project_sync",
                    ));
                }
                added_hide = true;
            }
            updated_line = crate::native::task_line_tags::apply(
                &updated_line,
                catalog,
                &[crate::native::task_line_tags::TagEdit::add(
                    entry.name.clone(),
                )],
            )
            .map_err(|refusal| {
                CaptureError::usage_code(
                    format!(
                        "cannot add `{}` to `{target_label}`: {} — edit the task line directly",
                        entry.tag, refusal.message
                    ),
                    refusal.code,
                )
            })?;
            changed_tags.push(entry.tag.clone());
        }

        let changed = updated_line != old_line;
        if changed {
            let ending = &physical[old_line.len()..];
            let mut updated_contents = String::with_capacity(
                contents.len()
                    + updated_line.len().saturating_sub(old_line.len()),
            );
            updated_contents.push_str(&contents[..line_start]);
            updated_contents.push_str(&updated_line);
            updated_contents.push_str(ending);
            updated_contents.push_str(&contents[line_end..]);
            self.stage(target, updated_contents)?;
        }
        let current_task_line = strip_line_ending(&updated_line).to_string();
        Ok(ExistingTaskTagOutcome {
            changed,
            current_task_line,
            changed_tags,
            added_hide,
        })
    }

    /// Apply optional `%o:agent` tag edit and Zone 4 SASE block edit in order
    /// against `read_existing`, re-resolving current offsets after the tag edit
    /// and rolling back staged tag changes if the SASE write refuses.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_existing_task_tag_and_sase(
        &mut self,
        target: &Path,
        route: &str,
        block_id: &str,
        dry_run: bool,
        task_settings: &note_tasks::NoteTaskSettings,
        task_tags: &[capture_language::TaskTagIntent],
        catalog: &crate::native::task_tags::TaskTagCatalog,
        sase_intent: &capture_language::SaseBlockIntent,
    ) -> Result<(ExistingTaskTagOutcome, bool, String, usize, bool), CaptureError>
    {
        let checkpoint = self.read_existing(target)?;
        let tag_outcome = self.apply_guarded_task_line_tags(
            target,
            route,
            block_id,
            task_settings,
            task_tags,
            catalog,
        )?;
        let post_tag = self.read_existing(target)?;
        let sase_result: Result<(String, bool), CaptureError> = (|| {
            let scan = note_tasks::scan(&post_tag, task_settings);
            let task = scan
                .lookup_capture_task(route, block_id)
                .map_err(CaptureError::usage)?;
            match sase_intent {
                capture_language::SaseBlockIntent::Clear(_) => {
                    let write = crate::native::task_block_layout::clear_sase_block(
                        &post_tag,
                        task,
                        task_settings,
                    )
                    .map_err(|refusal| {
                        CaptureError::usage_code(refusal.message, refusal.code)
                    })?;
                    Ok((write.updated, false))
                }
                capture_language::SaseBlockIntent::Set(set) => {
                    if set.payload.trim().is_empty() && !set.machine.is_specified() {
                        if dry_run
                            && set.syntax
                                == capture_language::SaseBlockSyntax::InlineTail
                            && set.closed
                        {
                            return Ok((post_tag.clone(), true));
                        }
                        return Err(CaptureError::usage_code(
                            capture_language::empty_sase_block_error(set.syntax),
                            capture_language::INCOMPLETE_SASE_BLOCK_CODE,
                        ));
                    }
                    let existing_machine =
                        scan.sase_block(task.line_index).machine();
                    let existing_payload = match scan.sase_block(task.line_index) {
                        note_tasks::sase_blocks::SaseBlock::Present {
                            text, ..
                        } => text.as_str(),
                        _ => "",
                    };
                    let machine = match set.syntax {
                        capture_language::SaseBlockSyntax::ChildFence => {
                            set.machine.name()
                        }
                        capture_language::SaseBlockSyntax::InlineTail => {
                            set.machine.name().or(existing_machine)
                        }
                    };
                    let payload = if set.syntax
                        == capture_language::SaseBlockSyntax::InlineTail
                        && set.machine.is_specified()
                        && set.payload.trim().is_empty()
                    {
                        existing_payload
                    } else {
                        &set.payload
                    };
                    let write = crate::native::task_block_layout::set_sase_block(
                        &post_tag,
                        task,
                        machine,
                        payload,
                        task_settings,
                    )
                    .map_err(|refusal| {
                        CaptureError::usage_code(refusal.message, refusal.code)
                    })?;
                    Ok((write.updated, false))
                }
                capture_language::SaseBlockIntent::NoEdit => {
                    Err(CaptureError::io(
                        "sase block capture invariant failed: missing SASE edit intent",
                    ))
                }
            }
        })();
        let (updated, preloaded) = match sase_result {
            Ok(outcome) => outcome,
            Err(error) => {
                if tag_outcome.changed {
                    self.stage(target, checkpoint)?;
                }
                return Err(error);
            }
        };
        let sase_changed = updated != post_tag;
        if sase_changed {
            self.stage(target, updated)?;
        }
        let final_contents = self.read_existing(target)?;
        let final_scan = note_tasks::scan(&final_contents, task_settings);
        let final_task = final_scan
            .lookup_capture_task(route, block_id)
            .map_err(CaptureError::usage)?;
        let (_, _, final_physical) =
            task_line_slice(&final_contents, final_task.line_index, "task")?;
        let final_line = strip_line_ending(final_physical).to_string();
        Ok((
            tag_outcome,
            sase_changed,
            final_line,
            final_task.line_index,
            preloaded,
        ))
    }
}

pub(super) struct ExistingOpenTask {
    pub(super) target: PathBuf,
    pub(super) relative: PathBuf,
    pub(super) line_index: usize,
    pub(super) status_symbol: char,
    pub(super) previous_task_line: String,
}

pub(super) struct ExistingTaskTagOutcome {
    pub(super) changed: bool,
    pub(super) current_task_line: String,
    pub(super) changed_tags: Vec<String>,
    pub(super) added_hide: bool,
}

fn strip_line_ending(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

fn task_line_slice<'a>(
    contents: &'a str,
    line_index: usize,
    context: &str,
) -> Result<(usize, usize, &'a str), CaptureError> {
    let lines = line_spans(contents);
    let line_span = lines.get(line_index).ok_or_else(|| {
        CaptureError::io(format!(
            "{context} capture invariant failed: line is missing"
        ))
    })?;
    let line_start = if line_index == 0 {
        0
    } else {
        lines[line_index - 1].end
    };
    let physical =
        contents.get(line_start..line_span.end).ok_or_else(|| {
            CaptureError::io(format!(
                "{context} capture invariant failed: line range is invalid"
            ))
        })?;
    Ok((line_start, line_span.end, physical))
}

fn stable_move_write_order(
    files: &[(usize, StagedTextFile)],
    move_edges: &[(PathBuf, PathBuf)],
) -> Result<Vec<usize>, CaptureError> {
    let by_path: HashMap<&Path, usize> = files
        .iter()
        .enumerate()
        .map(|(index, (_, file))| (file.target.as_path(), index))
        .collect();
    let mut outgoing = vec![BTreeSet::new(); files.len()];
    let mut indegree = vec![0usize; files.len()];
    for (source, destination) in move_edges {
        let (Some(&source), Some(&destination)) = (
            by_path.get(source.as_path()),
            by_path.get(destination.as_path()),
        ) else {
            continue;
        };
        if source != destination && outgoing[destination].insert(source) {
            indegree[source] += 1;
        }
    }

    // Ready nodes are ordered by original first-touch index. Newly freed
    // nodes re-enter at their original position, making this Kahn traversal
    // stable while honoring every destination-before-source edge.
    let mut ready = BTreeSet::new();
    for (node, degree) in indegree.iter().enumerate() {
        if *degree == 0 {
            ready.insert((files[node].0, node));
        }
    }
    let mut order = Vec::with_capacity(files.len());
    while let Some((_, node)) = ready.pop_first() {
        order.push(node);
        for next in outgoing[node].iter().copied() {
            indegree[next] -= 1;
            if indegree[next] == 0 {
                ready.insert((files[next].0, next));
            }
        }
    }
    if order.len() != files.len() {
        return Err(CaptureError::io(
            "capture move write ordering contains a cycle",
        ));
    }
    Ok(order)
}

/// What [`plan_capture_to_target`] wrote.
pub(super) struct TargetWrite {
    pub(super) plan: CaptureWritePlan,
    /// Title of the `##` section a bullet capture creates there, if any.
    pub(super) created_section: Option<String>,
    /// 0-based line of a new task in the staged note.
    pub(super) task_line: Option<usize>,
}

/// Plan `capture_block` into `target`.
pub(super) fn plan_capture_to_target(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    target: &Path,
    capture_block: &str,
    kind: &CaptureKind,
) -> Result<TargetWrite, CaptureError> {
    let note_label = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| target.display().to_string());
    if !planner.currently_exists(target)? {
        validate_target_parent(target)?;
        let (updated_target, created_section, task_line) = match kind {
            // A new note has no heading to match, so a named section is
            // always created (or refused) here too.
            CaptureKind::Bullet {
                section_prefix: Some(selector),
                exact,
                ..
            } => {
                let insertion = plan_bullet_insertion(
                    "",
                    capture_block,
                    Some(selector),
                    *exact,
                    &note_label,
                )?;
                (insertion.updated, insertion.created_section, None)
            }
            _ => (format!("{capture_block}\n"), None, Some(0)),
        };
        planner.stage(target, updated_target)?;
        let plan = CaptureWritePlan {
            placement: Placement::Created,
            pomodoro: None,
            sub_bullet: None,
            pomodoro_note: None,
            toggle: None,
            pomodoro_link: None,
            pomodoro_refs: Vec::new(),
        };
        return Ok(TargetWrite {
            plan,
            created_section,
            task_line,
        });
    }

    let contents = planner.read_existing(target)?;
    if let CaptureKind::TaskWithBlockId { block_id }
    | CaptureKind::Bullet {
        block_id: Some(block_id),
        ..
    } = kind
    {
        let in_use = planner.ids_in_use(bob_dir, target, &contents);
        reject_duplicate_block_id(&in_use, block_id, target)?;
    }
    let mut created_section = None;
    let mut task_line = None;
    let (updated, placement) = match kind {
        CaptureKind::Task
        | CaptureKind::TaskWithBlockId { .. }
        | CaptureKind::Pomodoro { .. } => {
            let insertion = insert_task_block(&contents, capture_block);
            task_line = Some(insertion.line);
            (insertion.updated, insertion.placement)
        }
        CaptureKind::Bullet {
            section_prefix,
            exact,
            ..
        } => {
            let insertion = plan_bullet_insertion(
                &contents,
                capture_block,
                section_prefix.as_deref(),
                *exact,
                &note_label,
            )?;
            created_section = insertion.created_section;
            (insertion.updated, insertion.placement)
        }
        CaptureKind::ProjectNote { .. } => {
            return Err(CaptureError::io(
                "project-note capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::SubBullet { .. } => {
            return Err(CaptureError::io(
                "sub-bullet capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::PomodoroNote => {
            return Err(CaptureError::io(
                "pomodoro-note capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::TaskToggle { .. } => {
            return Err(CaptureError::io(
                "task toggle capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::TaskTag { .. } => {
            return Err(CaptureError::io(
                "task tag capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::TaskSaseBlock { .. } => {
            return Err(CaptureError::io(
                "sase block capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::Transfer { .. } => {
            return Err(CaptureError::io(
                "transfer capture invariant failed: execution was not rejected before planning",
            ));
        }
        CaptureKind::PomodoroAdjust { .. } => {
            return Err(CaptureError::io(
                "pomodoro adjustment capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::PomodoroShift { .. } => {
            return Err(CaptureError::io(
                "pomodoro shift capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::PomodoroSplit { .. } => {
            return Err(CaptureError::io(
                "pomodoro split capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::PomodoroMerge { .. } => {
            return Err(CaptureError::io(
                "pomodoro merge capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::PomodoroLink { .. } => {
            return Err(CaptureError::io(
                "pomodoro link capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::PomodoroClose { .. } => {
            return Err(CaptureError::io(
                "pomodoro close capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::PomodoroStart { .. } => {
            return Err(CaptureError::io(
                "pomodoro start capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::PomodoroPast { .. } => {
            return Err(CaptureError::io(
                "pomodoro past capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::TaskComplete { .. } => {
            return Err(CaptureError::io(
                "task complete capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::Ref(_) => {
            return Err(CaptureError::io(
                "reference capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::NotePull { .. } => {
            return Err(CaptureError::io(
                "note-pull capture is planned by plan_note_pull_item",
            ));
        }
        CaptureKind::RecordNote { .. } => {
            return Err(CaptureError::io(
                "record-note capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::RecordUpdate { .. } => {
            return Err(CaptureError::io(
                "record update was not refused before the write planner",
            ));
        }
        CaptureKind::NotebookNote { .. }
        | CaptureKind::NotebookSubNote { .. } => {
            return Err(CaptureError::io(
                "notebook-note capture invariant failed: wrong write planner",
            ));
        }
        CaptureKind::NotebookCreate { .. } => {
            return Err(CaptureError::io(
                "notebook-create capture invariant failed: wrong write planner",
            ));
        }
    };
    planner.stage(target, updated)?;
    let plan = CaptureWritePlan {
        placement,
        pomodoro: None,
        sub_bullet: None,
        pomodoro_note: None,
        toggle: None,
        pomodoro_link: None,
        pomodoro_refs: Vec::new(),
    };
    Ok(TargetWrite {
        plan,
        created_section,
        task_line,
    })
}

#[derive(Debug)]
pub(super) struct CaptureWritePlan {
    pub(super) placement: Placement,
    pub(super) pomodoro: Option<PlannedPomodoroEdit>,
    pub(super) sub_bullet: Option<SubBulletCaptureDetails>,
    pub(super) pomodoro_note: Option<PomodoroNoteDetails>,
    pub(super) toggle: Option<TaskToggleCaptureDetails>,
    pub(super) pomodoro_link: Option<PomodoroLinkCaptureDetails>,
    /// Pomodoro block touches the batch loop feeds to the block tracker.
    /// Empty for captures that never touch the day file; link-presence
    /// toggles, Pomodoro notes, and project notes stay empty and rely on
    /// auto-detection instead.
    pub(super) pomodoro_refs: Vec<PomodoroBlockRef>,
}

#[derive(Debug)]
pub(super) struct PomodoroLinkCaptureDetails {
    pub(super) previous_task_line: String,
    pub(super) task_line: String,
    pub(super) task_description: String,
    pub(super) previous_status_symbol: char,
    pub(super) previous_status_name: String,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
    pub(super) block_id: String,
    pub(super) day_file: String,
    pub(super) block_link: String,
    pub(super) pomodoro_link_placement: Option<Placement>,
    pub(super) pomodoro_name: Option<String>,
    pub(super) creates_pomodoro: bool,
    pub(super) pomodoro_link_action: &'static str,
    pub(super) pomodoro_link_source: Option<PomodoroLinkEndpoint>,
    pub(super) pomodoro_link_destination: Option<PomodoroLinkEndpoint>,
    pub(super) removed_scheduled: Option<String>,
    pub(super) schedule_log: Option<capture_schedule_log::ScheduleLog>,
    pub(super) status_changed: bool,
    pub(super) pomodoro_start: Option<PomodoroStartSummary>,
    pub(super) dropped_dependencies: Vec<DroppedDependencyJson>,
    pub(super) task_block_ref: Option<TaskBlockRef>,
    pub(super) blocks_updates: Vec<BlocksLineUpdateJson>,
}

#[derive(Debug)]
pub(super) struct SubBulletCaptureDetails {
    pub(super) block_id: Option<String>,
    pub(super) parent_line: usize,
    pub(super) parent_text: String,
    pub(super) drawer: Option<DrawerJson>,
    pub(super) parent_status_symbol: char,
    pub(super) parent_status_name: String,
}

#[derive(Debug)]
pub(super) struct PlannedPomodoroEdit {
    pub(super) details: PomodoroCaptureDetails,
    pub(super) start: Option<PomodoroStartSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PomodoroStartSummary {
    pub(super) start: String,
    pub(super) end: String,
    pub(super) duration_minutes: u64,
    pub(super) offset_units: u64,
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub(super) later_units: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pomodoro_name: Option<String>,
    pub(super) pomodoro_line: usize,
    pub(super) created_pomodoro: bool,
    pub(super) time_range: String,
    /// Queued Task Link rows for a whole-item start only. `None` (omitted)
    /// for link and task starts, which stay byte-stable; whole-item starts
    /// always report it, possibly empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) tasks: Option<Vec<PomodoroStartTaskJson>>,
    /// The typed `~<K>` list, ascending, omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) drop: Vec<u32>,
    /// Rows removed by `~<K>`, omitted when empty. Dropped rows stay out of
    /// `tasks`, so an older client's "N queued tasks" stays truthful.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) dropped: Vec<PomodoroStartTaskJson>,
    /// Override outcome, present only when a start restarted or swapped a
    /// running session. Idle starts omit it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) r#override: Option<PomodoroStartOverrideJson>,
    /// Deprecated f6 field, retained for one release train. Omitted when true.
    #[serde(skip_serializing_if = "is_true")]
    pub(super) tracked: bool,
    /// Whether this session is off the work clock. Omitted when false.
    #[serde(skip_serializing_if = "is_false")]
    pub(super) off_clock: bool,
    /// Shared inherited note when the via rule applies. Omitted otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) clock_note: Option<String>,
    /// The event run a MEET start followed or overrode, omitted when the
    /// session is not a MEET with open lineup Event Tasks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) event_run: Option<EventRunJson>,
    /// Default-length non-MEET start fitted before its next event.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) default_fit: Option<DefaultFitJson>,
    /// Non-MEET start that newly crosses an open Event Task. Omitted when
    /// the session is MEET or the span does not newly cross an event.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) event_conflict: Option<EventConflictJson>,
    /// Non-MEET start whose written start sits strictly inside an open
    /// Event Task's meeting. Omitted when the session is MEET or S is
    /// not inside a meeting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) event_in_progress: Option<EventInProgressJson>,
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Override outcome for a restart or swap. `demoted` is swaps only;
/// restarts omit it. `close_first` is the draft that closes the running
/// session first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PomodoroStartOverrideJson {
    pub(super) action: &'static str,
    pub(super) ledger: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) previous: Option<PomodoroStartPreviousJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) demoted: Option<PomodoroStartDemotedJson>,
    pub(super) close_first: String,
}

fn overdue_is_false(value: &bool) -> bool {
    !*value
}

/// The running session in the pre-image: name (omitted when unnamed),
/// 1-based line, and its `HHMM` range plus duration. `overdue` is true
/// when `now` is at or after the session's end (start on today plus
/// duration); omitted when false. `homes` is the derived R9 object for
/// unnamed sessions only; named sessions do no resolution and omit it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PomodoroStartPreviousJson {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pomodoro_name: Option<String>,
    pub(super) pomodoro_line: usize,
    pub(super) start: String,
    pub(super) end: String,
    pub(super) duration_minutes: u64,
    pub(super) time_range: String,
    #[serde(skip_serializing_if = "overdue_is_false")]
    pub(super) overdue: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) homes: Option<crate::native::pomodoro_homes::Homes>,
}

/// The swapped-out session in the post-image: swaps only. `homes` follows
/// the same unnamed-only rule as `previous`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PomodoroStartDemotedJson {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pomodoro_name: Option<String>,
    pub(super) pomodoro_line: usize,
    pub(super) entry_line: String,
    pub(super) task_links: usize,
    pub(super) has_notes: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) homes: Option<crate::native::pomodoro_homes::Homes>,
}

/// One queued Task Link row on a started Pomodoro, following the close
/// row's explicit-null convention: unresolved rows carry `None` fields and
/// a `warning` instead of failing the start. Kept rows hold their pre-image
/// lineup number (so a drop leaves gaps like 1, 3); dropped rows carry the
/// pre-image ledger line plus the removed nested-line count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PomodoroStartTaskJson {
    pub(super) index: u32,
    pub(super) block_link: String,
    pub(super) embedded: bool,
    pub(super) ledger_line: usize,
    pub(super) resolved: bool,
    pub(super) relative_target: Option<String>,
    pub(super) block_id: String,
    pub(super) text: Option<String>,
    pub(super) status_symbol: Option<char>,
    pub(super) status_name: Option<String>,
    pub(super) warning: Option<String>,
    /// Non-blank descendant lines removed with a dropped link, omitted
    /// when 0 (always 0 on kept rows).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(super) nested_lines: u32,
    /// Pre-start task-title marks in draw order (`docs/task-link-marks.md`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) marks: Vec<crate::native::task_link_marks::Mark>,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PomodoroAdjustSummary {
    pub(super) direction: &'static str,
    pub(super) requested_units: u64,
    pub(super) requested_minutes: i64,
    pub(super) delta_minutes: i64,
    pub(super) before_start: String,
    pub(super) before_end: String,
    pub(super) before_duration_minutes: u64,
    pub(super) after_start: String,
    pub(super) after_end: String,
    pub(super) after_duration_minutes: u64,
    pub(super) pomodoro_line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pomodoro_name: Option<String>,
    pub(super) time_range: String,
    pub(super) clamped: bool,
    /// Non-MEET `+N` that newly crosses an open Event Task. Omitted when
    /// the session is MEET, the operator is `-N`, or nothing new is crossed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) event_conflict: Option<EventConflictJson>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PomodoroShiftSummary {
    pub(super) direction: &'static str,
    pub(super) requested_units: u64,
    pub(super) delta_minutes: i64,
    pub(super) before_start: String,
    pub(super) before_end: String,
    pub(super) after_start: String,
    pub(super) after_end: String,
    pub(super) duration_minutes: u64,
    pub(super) pomodoro_line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pomodoro_name: Option<String>,
    pub(super) time_range: String,
    /// Non-MEET `++N`/`--N` that newly crosses an open Event Task.
    /// Omitted when the session is MEET or nothing new is crossed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) event_conflict: Option<EventConflictJson>,
}

/// One new planned entry created by a `=/` split, with its type pill and
/// moved-link count. `line` is one-based in the post-image day file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PomodoroSplitCreated {
    #[serde(rename = "type")]
    pub(super) type_ref: crate::native::pomodoro_themes::ThemeRef,
    pub(super) line: usize,
    pub(super) name: String,
    pub(super) moved_links: usize,
}

/// `=/` split report: the source entry before/after, its base pill, every
/// created entry in source-name order (including zero-link entries), and
/// the count of source Task Links left behind (including unresolved and
/// untyped ones; nested lines never inflate counts).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PomodoroSplitSummary {
    pub(super) path: String,
    pub(super) entry_line: usize,
    pub(super) before: String,
    pub(super) after: String,
    pub(super) base: crate::native::pomodoro_themes::ThemeRef,
    pub(super) created: Vec<PomodoroSplitCreated>,
    pub(super) stayed_links: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PomodoroMergeAbsorbedRole {
    Named,
    Next,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PomodoroMergeSourceRole {
    Current,
    NextUp,
    Named,
}

/// One absorbed dest entry from a `=*` merge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PomodoroMergeAbsorbed {
    pub(super) name: String,
    pub(super) role: PomodoroMergeAbsorbedRole,
    pub(super) from_line: usize,
    pub(super) moved_lines: usize,
    pub(super) dropped_duplicates: usize,
}

/// `=*` merge report: the survivor before/after and every absorbed dest
/// in selector order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PomodoroMergeSummary {
    pub(super) path: String,
    pub(super) entry_line: usize,
    pub(super) before: String,
    pub(super) after: String,
    pub(super) source_role: PomodoroMergeSourceRole,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) explicit: Option<String>,
    pub(super) absorbed: Vec<PomodoroMergeAbsorbed>,
    /// Task Links actually moved onto the survivor; used by human output.
    #[serde(skip)]
    pub(super) moved_links: usize,
}

#[derive(Debug)]
pub(super) struct PomodoroCaptureDetails {
    pub(super) block_id: String,
    pub(super) day_file: String,
    pub(super) block_link: String,
    pub(super) pomodoro_link_placement: Placement,
    /// Canonical destination name for `<text> @route:id[#NAME]`
    /// Pomodoro-task captures (`None` for legacy callers).
    pub(super) pomodoro_name: Option<String>,
    /// True when the capture created the destination entry.
    pub(super) creates_pomodoro: bool,
    /// Post-image destination endpoint (with the plan-budget `role`).
    pub(super) pomodoro_link_destination: Option<PomodoroLinkEndpoint>,
}

#[derive(Debug)]
pub(super) struct PomodoroNoteDetails {
    pub(super) day_file: String,
    pub(super) pomodoro_line: usize,
    pub(super) pomodoro_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TaskToggleDirection {
    Next,
    Link,
    Unlink,
}

impl TaskToggleDirection {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Next => "next",
            Self::Link => "link",
            Self::Unlink => "unlink",
        }
    }
}

#[derive(Debug)]
pub(super) struct TaskToggleCaptureDetails {
    pub(super) direction: TaskToggleDirection,
    pub(super) previous_task_line: String,
    pub(super) task_line: String,
    pub(super) task_description: String,
    pub(super) previous_status_symbol: char,
    pub(super) previous_status_name: String,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
    pub(super) block_id: String,
    pub(super) day_file: String,
    pub(super) block_link: String,
    pub(super) pomodoro_link_placement: Option<Placement>,
    pub(super) pomodoro_name: Option<String>,
    pub(super) creates_pomodoro: bool,
    pub(super) pomodoro_already_linked: bool,
    pub(super) removed_pomodoro_links: usize,
    pub(super) removed_scheduled: Option<String>,
    pub(super) schedule_log: Option<capture_schedule_log::ScheduleLog>,
    pub(super) pomodoro_selector_unused: bool,
    pub(super) toggle_behavior: Option<&'static str>,
    pub(super) status_changed: Option<bool>,
    pub(super) pomodoro_link_action: Option<&'static str>,
    pub(super) pomodoro_link_source: Option<PomodoroLinkEndpoint>,
    pub(super) pomodoro_link_destination: Option<PomodoroLinkEndpoint>,
    pub(super) dropped_dependencies: Vec<DroppedDependencyJson>,
    pub(super) task_block_ref: Option<TaskBlockRef>,
    pub(super) blocks_updates: Vec<BlocksLineUpdateJson>,
    /// Item-level relation successor plan for an `@route+id!` unlink of a
    /// Pending task. Empty on every other toggle path.
    pub(super) relation: ToggleRelationPlan,
}

/// Relation-successor rows raised by a Pending unlink (`docs/task-dependencies.md`
/// §12.18 SA31). Default is silence.
#[derive(Debug, Default)]
pub(super) struct ToggleRelationPlan {
    pub(super) successors: Vec<TaskCompleteUnblockedJson>,
    pub(super) held: Vec<RelationHeldJson>,
    pub(super) check: Option<&'static str>,
    pub(super) groups: Vec<crate::native::task_complete::RelationOfferGroup>,
    pub(super) task_block_refs: Vec<TaskBlockRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PomodoroLinkEndpoint {
    pub(super) line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) time_range: Option<String>,
    /// How the destination entry was chosen: `current` (the running
    /// timed entry), `next_up` (implicitly chosen and not running),
    /// `named` (an existing entry matched by `#NAME`), or `created`
    /// (a new entry). Sources leave this unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) role: Option<&'static str>,
    /// The task's effective type when Bob placed the link by type (D7):
    /// the theme ref, the cascade source, and the human label. Set only
    /// on destinations Bob placed by type; legacy and named destinations
    /// leave this unset.
    #[serde(skip_serializing_if = "Option::is_none", rename = "type")]
    pub(super) placed_type: Option<PlacedType>,
    /// A merged-Pomodoro landing (R2): the destination gained the task's
    /// type. Additive: omitted when the landing was consistent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) merged: Option<MergedPomodoro>,
}

/// Additive R2 merge record on a link destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct MergedPomodoro {
    pub(super) before: String,
    pub(super) after: String,
    pub(super) added: Vec<super::super::pomodoro_themes::ThemeRef>,
}

/// Additive D7 typed-placement record on a link destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PlacedType {
    pub(super) theme: super::super::pomodoro_themes::ThemeRef,
    pub(super) source: super::super::pomodoro_themes::suggest::SuggestionSource,
    pub(super) label: String,
}

/// Resolve a link-destination role for the plan-budget contract: a
/// created entry is `created`, an explicit `#NAME` match is `named`,
/// otherwise a timed destination is the running `current` entry and
/// an untimed one is `next_up`.
pub(super) fn destination_role(
    creates_pomodoro: bool,
    selector: Option<&str>,
    time_range: Option<&str>,
) -> &'static str {
    if creates_pomodoro {
        "created"
    } else if selector.is_some() {
        "named"
    } else if time_range.is_some() {
        "current"
    } else {
        "next_up"
    }
}

#[cfg(test)]
mod move_order_tests {
    use super::*;
    use std::fs;

    #[test]
    fn replacement_order_is_stable_and_destinations_precede_sources() {
        let dir = tempfile::tempdir().expect("temp vault");
        let source = dir.path().join("cash.md");
        let middle = dir.path().join("cash_x.md");
        let unrelated = dir.path().join("repair.md");
        let destination = dir.path().join("cash_x_y.md");
        for path in [&source, &middle, &unrelated, &destination] {
            fs::write(path, "before\n").expect("write note");
        }
        let mut planner = CaptureBatchPlanner::default();
        for path in [&source, &middle, &unrelated, &destination] {
            planner
                .stage(path, "after\n".to_string())
                .expect("stage note");
        }
        planner.record_move(&source, &middle);
        planner.record_move(&middle, &destination);

        let order = planner
            .into_staged_files()
            .expect("topologically order staged files")
            .into_iter()
            .map(|file| {
                file.target
                    .file_name()
                    .expect("filename")
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>();
        assert_eq!(order, ["repair.md", "cash_x_y.md", "cash_x.md", "cash.md"]);
    }

    #[test]
    fn cyclic_move_order_refuses_before_returning_staged_files() {
        let dir = tempfile::tempdir().expect("temp vault");
        let first = dir.path().join("first.md");
        let second = dir.path().join("second.md");
        for path in [&first, &second] {
            fs::write(path, "before\n").expect("write note");
        }
        let mut planner = CaptureBatchPlanner::default();
        planner
            .stage(&first, "after\n".to_string())
            .expect("stage first");
        planner
            .stage(&second, "after\n".to_string())
            .expect("stage second");
        planner.record_move(&first, &second);
        planner.record_move(&second, &first);

        let error = planner
            .into_staged_files()
            .expect_err("cyclic move ordering refuses");
        assert!(error.message.contains("ordering contains a cycle"));
    }

    /// Settling reads the section switch and the linked agent notes, so the
    /// commit refuses once one of them has changed.
    #[test]
    fn settle_guards_refuse_changed_lane_facts() {
        const SPLIT: &str = "plan:\n  split_lane_sections: true\n";
        let dir = tempfile::tempdir().expect("temp vault");
        let config = dir.path().join("config.yml");
        let _env = crate::native::env::TestEnvGuard::set(&[(
            "BOB_CONFIG_FILE",
            Some(config.as_os_str()),
        )]);
        let agent = dir.path().join("agents/2026/k1.md");
        fs::create_dir_all(agent.parent().unwrap()).unwrap();
        let note = concat!(
            "---\ntype: \"[[area]]\"\n---\n## Tasks\n\n",
            "- [/] #task Check [[agents/2026/k1|🤖 k1]] ^check\n",
        );
        for (path, changed) in [(&config, "plan: {}\n"), (&agent, "gone\n")] {
            fs::write(&config, SPLIT).unwrap();
            fs::write(&agent, "no run\n").unwrap();
            let settle = SettleContext::for_vault(dir.path());
            settle.settle_written_note(Path::new("plants.md"), note);
            let mut planner = CaptureBatchPlanner::default();
            planner.guard_settle(&settle);
            let guards = &planner.read_guards;
            guards.validate(dir.path()).expect("nothing changed");
            fs::write(path, changed).unwrap();
            let error = guards.validate(dir.path()).expect_err("it changed");
            assert_eq!(error.typed, Some(CaptureFailureKind::NoteChanged));
        }
    }

    #[test]
    fn read_guard_rejects_metadata_drift_after_classification() {
        let dir = tempfile::tempdir().expect("temp vault");
        let notebook = dir.path().join("notes.md");
        let owner = dir.path().join("area.md");
        fs::write(&notebook, "type: notebook\n").expect("write notebook");
        fs::write(&owner, "type: area\n").expect("write owner");
        for (path, before, after) in [
            (&notebook, "type: notebook\n", "type: project\n"),
            (&owner, "type: area\n", "type: project\n"),
        ] {
            let mut planner = CaptureBatchPlanner::default();
            planner.guard_merge_read(path, Some(before.to_string()));
            fs::write(path, after).expect("mutate metadata");
            let error = planner
                .read_guards
                .validate(dir.path())
                .expect_err("metadata drift refuses commit");
            assert_eq!(error.typed, Some(CaptureFailureKind::NoteChanged));
            fs::write(path, before).expect("restore metadata");
        }
    }
}
