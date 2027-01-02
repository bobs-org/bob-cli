//! What a queued change does, and what making it now would come to.
//!
//! A type of change is a name with versions. The enrolled machine publishes
//! the ones it knows, and leaves any other alone until its Bob is updated.
//! Planning never writes. A change that cannot be made without guessing is
//! held, with a sentence that says why.

use std::{collections::BTreeMap, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    dispatch::{self, AnchorTask, ClaimTask, PlaceTask, RefuseTask},
    reading::{self, InsertReading},
    Queued,
};
use crate::native::{
    capture_block_ids::is_valid_block_id,
    conflict_journal::{Change, ChangeRecord, Version, QUEUE},
    conflicts::{note_name, Evidence},
    note_tasks::NoteTaskSettings,
    pref_journal::NOTE_QUEUE,
    ref_tasks,
    task_status_hooks_write::InputSnapshot,
    vault_block_merge::{self, Anchor, Block, BlockUnit, Edit, Excerpt, Side},
    vault_rewrite,
};

const EDIT_TASK: &str = "edit_task";
const ANCHOR_TASK: &str = "anchor_task";
const CLAIM_TASK: &str = "claim_task";
const REFUSE_TASK: &str = "refuse_task";
pub(in crate::native) const PLACE_TASK: &str = "place_task";
const INSERT_READING: &str = "insert_reading";

/// The types of change this Bob can make.
pub(super) fn supported() -> BTreeMap<String, Vec<u64>> {
    [
        (EDIT_TASK, vec![1]),
        (ANCHOR_TASK, vec![1]),
        (
            CLAIM_TASK,
            vec![dispatch::ASKS_ABOUT_EDITS, dispatch::TAKES_EDITS],
        ),
        (REFUSE_TASK, vec![1]),
        (PLACE_TASK, vec![1]),
        (INSERT_READING, vec![1]),
    ]
    .map(|(kind, versions)| (kind.to_string(), versions))
    .into()
}

/// Turn one version of a task, with everything under it, into another. The
/// first version is also the condition: the change is held when the same
/// words are different by now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::native) struct EditTask {
    pub(in crate::native) before: String,
    pub(in crate::native) after: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native) enum Operation {
    EditTask(EditTask),
    AnchorTask(AnchorTask),
    ClaimTask(ClaimTask),
    RefuseTask(RefuseTask),
    PlaceTask(PlaceTask),
    InsertReading(InsertReading),
}

/// The type and version of a change, also of one this Bob cannot make.
pub(in crate::native) fn kind(operation: &Value) -> (&str, u64) {
    (
        operation["type"].as_str().unwrap_or_default(),
        operation["v"].as_u64().unwrap_or_default(),
    )
}

pub(super) enum Reading {
    Known(Operation),
    /// A later Bob wrote it.
    Newer,
    /// It says it is of a known kind and is not.
    Broken(String),
}

impl Operation {
    pub(super) fn kind(&self) -> &'static str {
        match self {
            Self::EditTask(_) => EDIT_TASK,
            Self::AnchorTask(_) => ANCHOR_TASK,
            Self::ClaimTask(_) => CLAIM_TASK,
            Self::RefuseTask(_) => REFUSE_TASK,
            Self::PlaceTask(_) => PLACE_TASK,
            Self::InsertReading(_) => INSERT_READING,
        }
    }

    fn version(&self) -> u64 {
        match self {
            Self::ClaimTask(claim) => claim.version,
            Self::EditTask(_)
            | Self::AnchorTask(_)
            | Self::RefuseTask(_)
            | Self::PlaceTask(_)
            | Self::InsertReading(_) => 1,
        }
    }

    /// The same change in a version of its type that this Bob can make.
    pub(super) fn in_version(mut self, version: u64) -> Self {
        if let Self::ClaimTask(claim) = &mut self {
            claim.version = version;
        }
        self
    }

    pub(super) fn to_value(&self) -> Value {
        let body = match self {
            Self::EditTask(edit) => serde_json::json!(edit),
            Self::AnchorTask(anchor) => serde_json::json!(anchor),
            Self::ClaimTask(claim) => serde_json::json!(claim),
            Self::RefuseTask(refuse) => serde_json::json!(refuse),
            Self::PlaceTask(place) => serde_json::json!(place),
            Self::InsertReading(insert) => serde_json::json!(insert),
        };
        let mut value = serde_json::json!({
            "type": self.kind(), "v": self.version(),
        });
        if let (Value::Object(all), Value::Object(body)) = (&mut value, body) {
            all.extend(body);
        }
        value
    }

    pub(super) fn read(value: &Value) -> Reading {
        let (name, version) = kind(value);
        if name.is_empty() || version == 0 {
            return Reading::Broken("it has no type or version".to_string());
        }
        let is_known = supported()
            .get(name)
            .is_some_and(|versions| versions.contains(&version));
        if !is_known {
            return Reading::Newer;
        }
        let mut body = value.clone();
        if let Value::Object(body) = &mut body {
            body.remove("type");
            body.remove("v");
        }
        let known = match name {
            ANCHOR_TASK => serde_json::from_value(body).map(Self::AnchorTask),
            CLAIM_TASK => serde_json::from_value(body).map(Self::ClaimTask),
            REFUSE_TASK => serde_json::from_value(body).map(Self::RefuseTask),
            PLACE_TASK => serde_json::from_value(body).map(Self::PlaceTask),
            INSERT_READING => {
                serde_json::from_value(body).map(Self::InsertReading)
            }
            _ => serde_json::from_value(body).map(Self::EditTask),
        };
        match known {
            Ok(operation) => Reading::Known(operation.in_version(version)),
            Err(error) => Reading::Broken(error.to_string()),
        }
    }

    /// The task before and after the change, as its writer saw it. A new task
    /// has no version before.
    pub(super) fn versions(&self) -> (Option<&str>, &str) {
        let (before, after) = match self {
            Self::EditTask(edit) => (&edit.before, &edit.after),
            Self::AnchorTask(anchor) => (&anchor.before, &anchor.after),
            Self::ClaimTask(claim) => (&claim.before, &claim.after),
            Self::RefuseTask(refuse) => (&refuse.before, &refuse.after),
            Self::PlaceTask(place) => (&place.before, &place.after),
            Self::InsertReading(insert) => return (None, &insert.block),
        };
        (Some(before), after)
    }
}

/// The change as this Bob understands it.
pub(in crate::native) fn known(change: &Queued) -> Option<Operation> {
    match Operation::read(&change.operation) {
        Reading::Known(operation) => Some(operation),
        Reading::Newer | Reading::Broken(_) => None,
    }
}

/// Whether this Bob can make the change, as far as its type goes.
pub(super) fn is_known(change: &Queued) -> bool {
    !matches!(Operation::read(&change.operation), Reading::Newer)
}

/// Whether a path from another machine is one of a note that people write.
pub(super) fn is_note(path: &str) -> bool {
    path.ends_with(".md")
        // The Mac's file system does not tell `_Conflicts` from `_conflicts`.
        && !path.to_ascii_lowercase().starts_with("_conflicts/")
        && !path.split('/').any(|part| part.starts_with('.'))
}

/// What is wrong with a change that no version of any note could take. Its
/// path and texts come from another machine, so nothing is read before this.
pub(super) fn problem(
    vault: &Path,
    change: &Queued,
    settings: &NoteTaskSettings,
) -> Option<String> {
    let operation = match Operation::read(&change.operation) {
        Reading::Known(operation) => operation,
        Reading::Newer => return None,
        Reading::Broken(error) => return Some(error),
    };
    let path = change.target.path.as_str();
    if !is_note(path) {
        return Some(format!("{path:?} is not a note"));
    }
    if let Err(error) = vault_rewrite::check_path(vault, path) {
        return Some(error);
    }
    let id = change.target.block.as_deref();
    match (id, &operation) {
        (Some(id), _) if !is_valid_block_id('^', id) => {
            return Some(format!("{id:?} is not a block ID"));
        }
        (None, Operation::EditTask(_)) => {
            return Some("it names no task".to_string());
        }
        _ => {}
    }
    let problem = match &operation {
        Operation::InsertReading(insert) => {
            reading::problem(vault, change, insert)
        }
        _ => dispatch::problem(vault, change, &operation),
    };
    if problem.is_some() {
        return problem;
    }
    let (before, after) = operation.versions();
    if before == Some(after) {
        return Some("it changes nothing".to_string());
    }
    (!dispatch::is_one_task(&operation, id, settings)).then(|| match id {
        Some(id) => format!("it is not about one task with the ID ^{id}"),
        None => "it is not about one task".to_string(),
    })
}

/// The task `text` consists of, when it is one task with this ID, or without
/// any for `None`.
pub(super) fn task(
    text: &str,
    id: Option<&str>,
    settings: &NoteTaskSettings,
) -> Option<Block> {
    let indent = text.len() - text.trim_start_matches([' ', '\t']).len();
    let prefix = &text[..indent];
    let flat = text
        .lines()
        .map(|line| line.strip_prefix(prefix).unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    let block = vault_block_merge::blocks(&flat, settings)
        .into_iter()
        .next()?;
    (block.unit == BlockUnit::Task
        && block.id.as_deref() == id
        && block.excerpt.line == 1
        && block.excerpt.text.trim_end() == flat.trim_end())
    .then_some(block)
}

/// The change as a conflict would record it.
pub(in crate::native) fn record(
    vault: &Path,
    change: &Queued,
    settings: &NoteTaskSettings,
) -> ChangeRecord {
    let readable =
        known(change).filter(|_| problem(vault, change, settings).is_none());
    let is_anchor = matches!(readable, Some(Operation::AnchorTask(_)));
    let versions = readable.as_ref().map(Operation::versions);
    // Nothing in a change that makes no sense is used as a path.
    let path = match readable {
        Some(_) => change.target.path.clone(),
        None => format!("{}/{}.jsonl", NOTE_QUEUE.dir, change.host),
    };
    let version = |host: Option<&str>| Version {
        commit: None,
        path: path.clone(),
        blob: None,
        host: host.map(str::to_string),
    };
    let excerpt = |text: &str| Excerpt {
        line: 1,
        text: text.to_string(),
    };
    let block = versions.and_then(|(before, after)| {
        let id = change.target.block.as_deref().filter(|_| !is_anchor);
        task(before.unwrap_or(after), id, settings)
    });
    let is_new = versions.is_some_and(|(before, _)| before.is_none());
    ChangeRecord {
        cause: QUEUE.to_string(),
        change: match is_new {
            true => Change::Missing,
            false => Change::Edit,
        },
        unit: readable.is_some().then_some(BlockUnit::Task),
        title: block.map_or_else(
            || format!("A change from {}", change.host),
            |block| block.title,
        ),
        block_id: readable.as_ref().and_then(|_| change.target.block.clone()),
        from: Side::Remote,
        kept: Side::Local,
        base: version(None),
        local: version(None),
        remote: version(Some(&change.host)),
        result: None,
        before: versions.and_then(|(before, _)| before.map(excerpt)),
        // Until it has its ID, the task has to be known without.
        current: versions
            .filter(|_| is_anchor)
            .and_then(|(before, _)| before.map(excerpt)),
        proposed: versions.map(|(_, after)| excerpt(after)),
        anchor: Anchor::default(),
        proposed_anchor: None,
        copy: None,
        moved_to: None,
        operation: Some(change.event.clone()),
        path,
    }
}

/// What making a change now comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native) enum Plan {
    Make {
        /// The note with the task.
        path: String,
        /// Every file that changes, as it is afterwards.
        files: Vec<(String, Vec<u8>)>,
        /// The task afterwards.
        block: String,
        /// The zero-based line of the task before, unless it is new, and
        /// after.
        lines: (Option<usize>, usize),
        /// Files outside the change that decided how its note is grouped.
        reads: Vec<InputSnapshot>,
    },
    /// The note has it already: somebody made it by hand, or it was queued
    /// or delivered twice.
    Done {
        path: String,
    },
    /// Only a later Bob can make it.
    Newer,
    /// Something here has to be put right first, and it is no question for
    /// whoever asked for the change. It stays queued.
    Blocked(String),
    Hold(String),
}

pub(in crate::native) fn plan(
    vault: &Path,
    evidence: &Evidence<'_>,
    change: &Queued,
) -> Plan {
    let settings = evidence.settings();
    let operation = match Operation::read(&change.operation) {
        Reading::Newer => return Plan::Newer,
        Reading::Known(operation) => Some(operation),
        Reading::Broken(_) => None,
    };
    if let Some(problem) = problem(vault, change, settings) {
        return Plan::Hold(format!(
            "Bob cannot use this change from {}: {problem}.",
            change.host
        ));
    }
    let record = record(vault, change, settings);
    match operation {
        Some(Operation::InsertReading(insert)) => {
            return reading::plan(vault, evidence, change, &record, &insert);
        }
        Some(Operation::EditTask(_)) | None => {}
        Some(operation) => {
            return dispatch::plan(
                vault, evidence, change, &record, &operation,
            );
        }
    }
    let (path, block) = match find(evidence, &record) {
        Ok(found) => found,
        Err(plan) => return plan,
    };
    if evidence.is_settled(&record) {
        return Plan::Done { path };
    }
    let Some(text) = evidence.note(&path).and_then(|note| note.text.clone())
    else {
        return Plan::Hold(format!(
            "{} is not readable text.",
            note_name(&path)
        ));
    };
    let (Some(before), Some(after)) = (&record.before, &record.proposed) else {
        return Plan::Hold("The change is not on record.".to_string());
    };
    let now = &block.excerpt.text;
    if is_open(&before.text) && is_open(&after.text) && !is_open(now) {
        let what = match ref_tasks::task_mark(now) {
            Some('-') => "cancelled",
            _ => "completed",
        };
        return Plan::Hold(format!(
            "The task was {what} before {}'s change arrived.",
            change.host
        ));
    }
    let edit = Edit {
        unit: BlockUnit::Task,
        parent: block.anchor.parent.as_deref(),
        before: Some(&before.text),
        kept: None,
        proposed: &after.text,
    };
    let Some(wanted) = vault_block_merge::reapply(&edit, now, settings) else {
        return Plan::Hold(format!(
            "The same words were edited before {}'s change arrived.",
            change.host
        ));
    };
    let note = vault_block_merge::replace(&text, &block.excerpt, &wanted);
    let note = vault_block_merge::refresh_groups(&text, note, settings);
    if note == text {
        return Plan::Done { path };
    }
    let was = block.excerpt.line - 1;
    let line = vault_block_merge::blocks(&note, settings)
        .iter()
        .find(|after| after.unit == block.unit && after.id == block.id)
        .map_or(was, |after| after.excerpt.line - 1);
    Plan::Make {
        files: vec![(path.clone(), note.into_bytes())],
        path,
        block: wanted,
        lines: (Some(was), line),
        reads: Vec::new(),
    }
}

/// The block with the ID of a change, wherever it is now.
pub(super) fn find(
    evidence: &Evidence<'_>,
    record: &ChangeRecord,
) -> Result<(String, Block), Plan> {
    let name = note_name(&record.path);
    Err(Plan::Hold(match evidence.target(record) {
        Ok(Some(found)) => return Ok(found),
        Ok(None) if !evidence.exists(&record.path) => {
            format!("{name} no longer exists.")
        }
        Ok(None) => format!("The task is no longer in {name}."),
        Err(count) => format!("{count} tasks in {name} have its ID."),
    }))
}

fn is_open(task: &str) -> bool {
    ref_tasks::task_mark(task.lines().next().unwrap_or_default())
        .is_some_and(|mark| !matches!(mark, 'x' | 'X' | '-'))
}
