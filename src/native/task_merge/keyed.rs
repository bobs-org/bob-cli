//! Sources that have no block ID, named by their stable key.
//!
//! The planner follows a source by its block ID from the first check to the
//! last report. So a keyed source gets a temporary ID in the in-memory
//! snapshot, the planner runs as it does for any other source, and
//! [`KeyedSources::finish`] takes the ID out of the plan before anything is
//! settled, written, or reported. Only merges into a note can work this way:
//! a merge into a task links back to its source, which needs a real ID.

use std::{collections::BTreeMap, path::PathBuf};

use super::{
    super::{
        agents::requests::{stable_key, TaskKey},
        note_tasks::{self, NoteTask, NoteTaskScan},
        task_locator::{LocatedTask, TaskLocator},
        task_move::VaultSnapshot,
        vault_links::LinkResolution,
    },
    note_place::{note_place, route},
    plan::carry_draft_digests,
    retirement::section_log_matches,
    types::{
        format_merge_origin, MergeContainer, MergeContext, MergeError,
        MergePlan,
    },
};

/// Every temporary ID starts with this. The planner never returns it.
pub(super) const TEMPORARY_ID: &str = "bob-merge-source";

/// How the command line names one source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SourceName {
    Id(TaskLocator),
    Key(TaskKey),
}

impl SourceName {
    /// A key comes first, as `bob agents` reads it: no block ID holds an `@`.
    pub(super) fn parse(raw: &str) -> Option<Self> {
        TaskKey::parse(raw)
            .map(Self::Key)
            .or_else(|| TaskLocator::parse(raw).map(Self::Id))
    }
}

/// The keyed sources of one merge, while its plan carries temporary IDs.
#[derive(Debug, Default)]
pub(super) struct KeyedSources {
    /// The real text of each note that holds one.
    originals: BTreeMap<PathBuf, String>,
    rows: Vec<KeyedRow>,
}

#[derive(Debug)]
struct KeyedRow {
    path: PathBuf,
    line_index: usize,
    /// The temporary ID.
    block_id: String,
    key: String,
    title: String,
}

impl KeyedSources {
    /// Find each source and give the ones without an ID a temporary one in
    /// `snapshot`. The locators come back in typed order.
    pub(super) fn plant(
        snapshot: &mut VaultSnapshot,
        names: &[SourceName],
        target: &MergeContainer,
        context: &MergeContext<'_>,
    ) -> Result<(Vec<TaskLocator>, Self), MergeError> {
        let mut keyed = Self::default();
        let mut prefix = String::new();
        if names.iter().any(|name| matches!(name, SourceName::Key(_))) {
            // A destination that can take no merge says so before any source
            // does.
            note_place(snapshot, target, context)?;
            prefix = unused_prefix(snapshot);
        }
        let mut locators = Vec::with_capacity(names.len());
        for name in names {
            locators.push(match name {
                SourceName::Id(locator) => locator.clone(),
                SourceName::Key(key) => {
                    keyed.locate(snapshot, key, &prefix, target, context)?
                }
            });
        }
        // Keys count the tasks without an ID, so every one is read before
        // the first ID is planted.
        for row in &keyed.rows {
            let text = snapshot.notes.get_mut(&row.path).ok_or_else(|| {
                MergeError::new(
                    "task_not_found",
                    format!("no note matches `{}`", row.path.display()),
                )
            })?;
            keyed
                .originals
                .entry(row.path.clone())
                .or_insert_with(|| text.clone());
            *text = with_block_id(text, row.line_index, &row.block_id);
        }
        Ok((locators, keyed))
    }

    fn locate(
        &mut self,
        snapshot: &VaultSnapshot,
        key: &TaskKey,
        prefix: &str,
        target: &MergeContainer,
        context: &MergeContext<'_>,
    ) -> Result<TaskLocator, MergeError> {
        let path = match context.note_index.resolve_detailed(None, &key.note) {
            LinkResolution::Found(path) => path,
            LinkResolution::Ambiguous => {
                return Err(MergeError::new(
                    "ambiguous_note",
                    format!("`{}` matches more than one note", key.note),
                ));
            }
            LinkResolution::Missing => {
                return Err(MergeError::new(
                    "task_not_found",
                    format!("no note matches `{}`", key.note),
                ));
            }
        };
        let settings = context.task_settings;
        let contents = snapshot.notes.get(&path).map_or("", String::as_str);
        let scan = note_tasks::scan(contents, settings);
        let task = key.find(&path, &scan, settings).ok_or_else(|| {
            MergeError::new(
                "task_not_found",
                key.missing(&path.to_string_lossy()),
            )
        })?;
        let title = note_tasks::clean_title(
            &task.description,
            &settings.global_filter,
            None,
        );
        if !target.is_note() {
            return Err(MergeError::new(
                "merge_source_needs_id",
                format!(
                    "“{title}” has no block ID for the task to link back to; add one, or merge it into a note"
                ),
            ));
        }
        if task.status_type.is_open()
            && has_filed_twin(snapshot, &path, &scan, task, target, context)
        {
            return Err(MergeError::new(
                "merge_source_twin_filed",
                format!(
                    "another “{title}” in {} is already merged there; add a block ID to merge this one too",
                    path.display()
                ),
            ));
        }
        let planted = self
            .rows
            .iter()
            .find(|row| row.path == path && row.line_index == task.line_index);
        let block_id = match planted {
            // The planner refuses a source that is named twice.
            Some(row) => row.block_id.clone(),
            None => {
                // The closing `x` keeps one ID from starting another.
                let block_id = format!("{prefix}-{}x", self.rows.len());
                self.rows.push(KeyedRow {
                    line_index: task.line_index,
                    block_id: block_id.clone(),
                    key: stable_key(&path, &scan, task, settings),
                    title,
                    path: path.clone(),
                });
                block_id
            }
        };
        Ok(TaskLocator {
            note: route(&path),
            block_id,
        })
    }

    /// Say what a refusal means without the temporary IDs.
    pub(super) fn explain(&self, error: MergeError) -> MergeError {
        let mut message = error.message;
        for row in &self.rows {
            if error.code == "notebook_holds_no_tasks"
                && message.contains(&row.block_id)
            {
                // `bob task move -t` takes no key.
                let note = route(&row.path);
                message = format!(
                    "{note} is a notebook and holds no tasks; move “{}” out first with `bob task move {note} NOTE -m TEXT`",
                    row.title
                );
            }
            message = message.replace(
                &format!("^{}", row.block_id),
                &format!("“{}”", row.title),
            );
        }
        MergeError {
            code: error.code,
            message,
        }
    }

    /// Take the temporary IDs out of a finished plan.
    pub(super) fn finish(
        &self,
        mut plan: MergePlan,
    ) -> Result<MergePlan, MergeError> {
        for (path, original) in &self.originals {
            let Some(text) = plan.postimages.get(path) else {
                continue;
            };
            let real = self.rows.iter().fold(text.clone(), |text, row| {
                text.replace(&format!(" ^{}", row.block_id), "")
            });
            // The planner compared this note's drafts with the planted text.
            let real = carry_draft_digests(path, original, &real)?;
            if real == *original {
                plan.postimages.remove(path);
                plan.write_order.retain(|written| written != path);
            } else {
                plan.postimages.insert(path.clone(), real);
            }
        }
        for row in &self.rows {
            for record in &mut plan.records {
                if record.source.block_id == row.block_id {
                    record.source.block_id.clear();
                    record.source.key = Some(row.key.clone());
                }
            }
            let origin = format_merge_origin(&row.path, &row.block_id);
            for line in &mut plan.merge_line_origins {
                if line.origin == origin {
                    line.origin.clone_from(&row.key);
                }
            }
        }
        // A temporary ID in the vault would be a broken anchor for good.
        let leaks = |text: &str| {
            self.rows.iter().any(|row| text.contains(&row.block_id))
        };
        if !self.rows.is_empty()
            && (plan.postimages.values().any(|text| leaks(text))
                || leaks(&format!("{:?}{:?}", plan.records, plan.warnings)))
        {
            return Err(MergeError::new(
                "merge_source_needs_id",
                "Bob could not plan this merge without a block ID; add one to the task",
            ));
        }
        Ok(plan)
    }
}

/// Whether another task with the same text and no ID is already merged into
/// this place. Cancelling the first of two equal tasks can hand its key to
/// the second, so a repeat of the same command would file that one as well.
fn has_filed_twin(
    snapshot: &VaultSnapshot,
    path: &PathBuf,
    scan: &NoteTaskScan,
    task: &NoteTask,
    target: &MergeContainer,
    context: &MergeContext<'_>,
) -> bool {
    scan.tasks()
        .iter()
        .filter(|twin| {
            twin.block_id.is_none()
                && twin.description == task.description
                && twin.status_type == note_tasks::TaskStatusType::Cancelled
        })
        .any(|twin| {
            let twin = LocatedTask {
                path: path.clone(),
                line: twin.line_index + 1,
                task: twin.clone(),
            };
            section_log_matches(snapshot, &twin, target, context)
        })
}

/// A prefix for temporary IDs that no note holds.
fn unused_prefix(snapshot: &VaultSnapshot) -> String {
    let mut prefix = TEMPORARY_ID.to_string();
    let mut attempt = 0;
    while snapshot.notes.values().any(|text| text.contains(&prefix)) {
        attempt += 1;
        prefix = format!("{TEMPORARY_ID}-{attempt}n");
    }
    prefix
}

/// `contents` with ` ^block_id` at the end of one zero-based line.
fn with_block_id(contents: &str, line_index: usize, block_id: &str) -> String {
    contents
        .split_inclusive('\n')
        .enumerate()
        .map(|(index, line)| {
            if index != line_index {
                return line.to_string();
            }
            let text = line.trim_end_matches(['\n', '\r']);
            format!("{text} ^{block_id}{}", &line[text.len()..])
        })
        .collect()
}
