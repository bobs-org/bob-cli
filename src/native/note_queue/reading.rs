//! The reading task that a server queues when it files a reference.
//!
//! The PDF and the reference note are filed at once, in one commit with the
//! change. Only the task goes into an area or project note, which is not the
//! server's to write. Until the enrolled machine has made the change, the
//! reference already says where its task will be: its `parent:` names the note
//! and its embed the block ID the server reserved. [`pending`] shows the task
//! to everything that looks for one, so nobody files a second.
//!
//! Making the change looks at the notes again. A reading task that turned up
//! in the meantime is taken over. The note may have a new name, and the ID may
//! be taken, and then the reference is changed in the same commit.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::{
    operation::{self, Operation, Plan},
    Queue, Queued, State,
};
use crate::native::{
    capture_block_ids::is_valid_block_id,
    collect_done::ArchivePairIndex,
    conflict_journal::ChangeRecord,
    conflicts::{note_name, Evidence},
    idea_notes::{display, partner_on_disk},
    note_tasks,
    parent_notes::{self, ParentError},
    ref_residence::{self, ResidenceOutcome},
    ref_tasks::{
        self, free_block_id, is_open_mark, reading_block, select_for_ref,
        with_block, LocatedRefTask, ReadingIdentity, RefTaskIndex, Selected,
    },
    task_dependencies::raw_wikilink_spans,
    task_settle::SettleContext,
    vault_block_merge::{self, BlockUnit},
    vault_rewrite,
};

/// Put the reading task of a reference into the note in the target of the
/// change, under the ID in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::native) struct InsertReading {
    /// The task with that ID, when it was born, and everything under it.
    pub(in crate::native) block: String,
    /// The note of the reference.
    pub(in crate::native) reference: String,
    /// Which reading this is of something read before. A new ID says so too.
    pub(in crate::native) reading: Option<ReadingIdentity>,
    /// The ID its reader knows it by, from the last time it was open.
    pub(in crate::native) preferred_id: Option<String>,
    /// It is read again, so its finished readings do not count.
    pub(in crate::native) is_reopened: bool,
    /// There was no such note, as with an inbox nobody has used, so the task
    /// starts one.
    pub(in crate::native) creates_note: bool,
}

impl InsertReading {
    fn line(&self) -> &str {
        self.block.lines().next().unwrap_or_default()
    }

    fn children(&self) -> Vec<String> {
        self.block.lines().skip(1).map(str::to_string).collect()
    }
}

/// What a reading task says while it is only queued.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QueuedReading {
    /// The change, `q-…`.
    pub(crate) change: String,
    pub(crate) host: String,
    /// It needs an answer in `bob conflicts`.
    pub(crate) is_held: bool,
}

/// The change to a reading task that is only queued has to wait. Every command
/// that needs the task in its note says so in these words.
pub(in crate::native) const READING_TASK_QUEUED: &str = "reading_task_queued";

impl QueuedReading {
    pub(in crate::native) fn message(&self, reference: &str) -> String {
        let name = note_name(reference);
        let name = name.rsplit('/').next().unwrap_or(name);
        match self.is_held {
            true => format!(
                "the reading task of {name}, queued by {}, could not be added to its note and needs an answer",
                self.host
            ),
            false => format!(
                "the reading task of {name} is still queued by {}",
                self.host
            ),
        }
    }

    pub(in crate::native) fn hint(&self) -> &'static str {
        match self.is_held {
            true => "answer it first: bob conflicts",
            false => "try again once the enrolled machine has synced; see bob vault-sync status",
        }
    }
}

fn link_target(line: &str) -> Option<&str> {
    let span = raw_wikilink_spans(line).into_iter().next()?;
    let inside = line.get(span.open + 2..span.end - 2)?;
    Some(inside.split(['|', '#']).next()?.trim())
}

/// Whether this line is a reading task of the reference.
fn is_about(line: &str, reference: &str) -> bool {
    let line = ref_tasks::strip_blockquote_prefix(line);
    let name = note_name(reference);
    let stem = name.rsplit('/').next().unwrap_or(name);
    ref_tasks::task_mark(line).is_some()
        && ref_tasks::has_ref_token(line)
        && !ref_tasks::is_embed_task_line(line)
        && link_target(line).is_some_and(|target| {
            target.eq_ignore_ascii_case(name)
                || target.eq_ignore_ascii_case(stem)
        })
}

/// What is wrong with the change, whatever the notes say. Its own path and ID
/// are known to be fine.
pub(super) fn problem(
    vault: &Path,
    change: &Queued,
    insert: &InsertReading,
) -> Option<String> {
    let reference = insert.reference.as_str();
    let is_reference = reference.contains('/')
        && operation::is_note(reference)
        && vault_rewrite::check_path(vault, reference).is_ok();
    if change.target.block.is_none() {
        Some("it names no block ID".to_string())
    } else if change.target.path.contains('/') {
        Some(format!(
            "{:?} is not an area or project note",
            change.target.path
        ))
    } else if !is_reference {
        Some(format!("{reference:?} is not a reference note"))
    } else if !is_about(insert.line(), reference) {
        Some(format!("it is not a reading task of {reference:?}"))
    } else {
        insert
            .preferred_id
            .as_deref()
            .filter(|id| !is_valid_block_id('^', id))
            .map(|id| format!("{id:?} is not a block ID"))
    }
}

/// Making a change comes to this, or cannot go on because of that.
type Step<T> = Result<T, Plan>;

fn hold<T>(reason: String) -> Step<T> {
    Err(Plan::Hold(reason))
}

pub(super) fn plan(
    vault: &Path,
    evidence: &Evidence<'_>,
    change: &Queued,
    record: &ChangeRecord,
    insert: &InsertReading,
) -> Plan {
    match make(vault, evidence, change, record, insert) {
        Ok(plan) | Err(plan) => plan,
    }
}

fn make(
    vault: &Path,
    evidence: &Evidence<'_>,
    change: &Queued,
    record: &ChangeRecord,
    insert: &InsertReading,
) -> Step<Plan> {
    let reserved = change.target.block.as_deref().unwrap_or_default();
    let reference = match evidence.note(&insert.reference) {
        None => {
            return hold(format!(
                "{} no longer exists.",
                note_name(&insert.reference)
            ));
        }
        Some(note) => readable(note.text.clone(), &insert.reference)?,
    };
    if let Some(task) = known_task(vault, evidence, insert)? {
        return Ok(take_over(&reference, reserved, insert, &task));
    }

    let path = home(&reference, change);
    let name = note_name(&path);
    let text = match evidence.note(&path) {
        Some(note) => {
            check_home(vault, name)?;
            Some(readable(note.text.clone(), &path)?)
        }
        None if insert.creates_note && path == change.target.path => None,
        None => return hold(format!("{name} no longer exists.")),
    };
    let id = free_id(vault, change, insert, &path, text.as_deref())?;
    let block = reading_block(insert.line(), &id, &insert.children());
    let staged = evidence.planned_notes().into_iter();
    let settle = SettleContext::with_staged(
        vault,
        staged
            .filter_map(|(path, text)| Some((PathBuf::from(path), text?)))
            .collect(),
    );
    let (after, _) =
        with_block(&settle, vault, &vault.join(&path), text.as_deref(), &block);

    let is_moved = id != reserved || path != change.target.path;
    let mut files = BTreeMap::from([(path.clone(), after)]);
    match ref_residence::apply_residence_projection(
        &reference,
        name,
        &id,
        Some(reserved),
    ) {
        ResidenceOutcome::Updated { contents, .. } => {
            files.insert(insert.reference.clone(), contents);
        }
        ResidenceOutcome::Skipped { .. } if is_moved => {
            return hold(format!(
                "The task would be ^{id} in {name}, and Bob cannot change {} to say so.",
                note_name(&insert.reference)
            ));
        }
        // A scan puts it right once it finds the task.
        ResidenceOutcome::Skipped { .. } | ResidenceOutcome::Unchanged => {}
    }
    if is_moved {
        repoint(evidence, record, insert, &mut files, &path, &id);
    }

    let task = vault_block_merge::blocks(&files[&path], evidence.settings())
        .into_iter()
        .find(|block| {
            block.unit == BlockUnit::Task && block.id.as_ref() == Some(&id)
        });
    let Some(task) = task else {
        return hold(format!("Bob cannot add a task to {name}."));
    };
    Ok(Plan::Make {
        block: task.excerpt.text,
        lines: (None, task.excerpt.line - 1),
        reads: settle.reads(),
        files: files
            .into_iter()
            .map(|(path, text)| (path, text.into_bytes()))
            .collect(),
        path,
    })
}

fn readable(text: Option<String>, path: &str) -> Step<String> {
    text.ok_or_else(|| {
        Plan::Hold(format!("{} is not readable text.", note_name(path)))
    })
}

/// The reading task somebody has added already, if there is one.
fn known_task(
    vault: &Path,
    evidence: &Evidence<'_>,
    insert: &InsertReading,
) -> Step<Option<LocatedRefTask>> {
    let tasks = reading_tasks(vault, evidence, &insert.reference);
    let name = note_name(&insert.reference);
    let places = |tasks: &[&LocatedRefTask]| {
        let paths = tasks.iter().map(|task| note_name(&task.path));
        paths.collect::<Vec<_>>().join(" and ")
    };
    let (archived, open) = tasks
        .iter()
        .filter(|task| is_open_mark(task.mark))
        .partition::<Vec<_>, _>(|task| task.archived);
    if !archived.is_empty() {
        return hold(format!(
            "An open reading task of {name} is in the archive {}.",
            places(&archived)
        ));
    }
    match open.as_slice() {
        [] if insert.is_reopened => Ok(None),
        [] | [_] => Ok(select_for_ref(&tasks, &[], None)
            .task
            .map(|Selected::V2(task)| task)),
        _ => hold(format!(
            "{name} has {} open reading tasks already, in {}.",
            open.len(),
            places(&open)
        )),
    }
}

/// The reading tasks of a reference that are in the notes, or will be once
/// what is planned so far is made.
fn reading_tasks(
    vault: &Path,
    evidence: &Evidence<'_>,
    reference: &str,
) -> Vec<LocatedRefTask> {
    let mut tasks = in_notes(vault, reference);
    for (path, text) in evidence.planned_notes() {
        tasks.retain(|task| task.path != path);
        let is_archived =
            crate::native::done_archive::is_archive_path(Path::new(&path));
        let text = text.unwrap_or_default();
        let found = text
            .lines()
            .enumerate()
            .filter(|(_, line)| is_about(line, reference));
        tasks.extend(found.map(|(line_index, line)| {
            located(&path, line_index, line, is_archived)
        }));
    }
    tasks
}

fn in_notes(vault: &Path, reference: &str) -> Vec<LocatedRefTask> {
    let folder = reference.split('/').next().unwrap_or_default();
    RefTaskIndex::build_without_queue(vault, &vault.join(folder))
        .candidates(reference)
        .to_vec()
}

fn located(
    path: &str,
    line_index: usize,
    line: &str,
    archived: bool,
) -> LocatedRefTask {
    let bare = ref_tasks::strip_blockquote_prefix(line);
    LocatedRefTask {
        path: path.to_string(),
        line_index,
        line: line.to_string(),
        mark: ref_tasks::task_mark(bare).unwrap_or(' '),
        block_id: crate::native::collect_done::trailing_block_id_in_line(line),
        archived,
        residence: (!archived && !path.contains('/'))
            .then(|| note_name(path).to_string()),
        closed_on: ref_tasks::close_date(line),
        in_capture_target: !archived && !path.contains('/'),
        queued: None,
    }
}

/// Whether the reference has its reading task in the notes.
pub(super) fn is_made(vault: &Path, insert: &InsertReading) -> bool {
    in_notes(vault, &insert.reference)
        .iter()
        .any(|task| !insert.is_reopened || is_open_mark(task.mark))
}

/// The task is there already, so only the reference may have to change.
fn take_over(
    reference: &str,
    reserved: &str,
    insert: &InsertReading,
    task: &LocatedRefTask,
) -> Plan {
    let route = note_name(&task.path);
    let outcome = task.block_id.as_deref().map(|id| {
        ref_residence::apply_residence_projection_routes(
            reference,
            task.residence.as_deref().unwrap_or(route),
            route,
            id,
            Some(reserved),
        )
    });
    match outcome {
        Some(ResidenceOutcome::Updated { contents, .. }) => Plan::Make {
            path: task.path.clone(),
            files: vec![(insert.reference.clone(), contents.into_bytes())],
            block: task.line.clone(),
            lines: (Some(task.line_index), task.line_index),
            reads: Vec::new(),
        },
        _ => Plan::Done {
            path: task.path.clone(),
        },
    }
}

/// The note the task goes into. Obsidian changes both links of the reference
/// when somebody renames the note, so where they agree they are right.
fn home(reference: &str, change: &Queued) -> String {
    let said = ref_residence::stated_residence(reference);
    let reserved = change.target.block.as_deref();
    match (said.parent, said.embed) {
        (Some(parent), Some(embed))
            if parent == embed.target
                && Some(embed.block_id.as_str()) == reserved
                && !parent.contains('/') =>
        {
            format!("{parent}.md")
        }
        _ => change.target.path.clone(),
    }
}

/// A note can have stopped being one that takes tasks.
fn check_home(vault: &Path, name: &str) -> Step<()> {
    match parent_notes::resolve_parent(vault, name) {
        Ok(parent) if parent.route.eq_ignore_ascii_case(name) => Ok(()),
        Err(ParentError::Terminal { status, .. }) => {
            hold(format!("{name} is {status}, so it takes no new tasks."))
        }
        _ => hold(format!("{name} is no longer an area or project note.")),
    }
}

/// The reserved ID, or another one when something else in the note or its
/// archive has got it.
fn free_id(
    vault: &Path,
    change: &Queued,
    insert: &InsertReading,
    path: &str,
    text: Option<&str>,
) -> Step<String> {
    let blocked = |error: String| {
        Plan::Blocked(format!("cannot find a free block ID: {error}"))
    };
    let pairs = ArchivePairIndex::read_vault(vault)
        .map_err(|error| blocked(error.to_string()))?;
    let free = |promised: &BTreeSet<String>, preferred: Option<&str>| {
        free_block_id(
            vault,
            &vault.join(path),
            text.unwrap_or_default(),
            &pairs,
            promised,
            insert.line(),
            preferred,
            insert.reading.as_ref(),
        )
        .map_err(blocked)
    };
    let reserved = change.target.block.as_deref();
    let id = free(&BTreeSet::new(), reserved)?;
    if Some(id.as_str()) == reserved {
        return Ok(id);
    }
    // Others may still get the IDs they reserved, in either note of a pair.
    let queue =
        Queue::read(vault).map_err(|error| blocked(error.to_string()))?;
    let mut promised = queue.promised_ids(path, Some(&change.event));
    if let Some(partner) =
        partner_on_disk(vault, Path::new(path), text.unwrap_or_default())
    {
        promised.extend(queue.promised_ids(&display(&partner.path), None));
    }
    free(&promised, insert.preferred_id.as_deref())
}

/// Follow-up tasks from the annotations of the reference link its reading
/// task. Point them at where it really goes.
fn repoint(
    evidence: &Evidence<'_>,
    record: &ChangeRecord,
    insert: &InsertReading,
    files: &mut BTreeMap<String, String>,
    path: &str,
    id: &str,
) {
    let reserved = record.block_id.as_deref().unwrap_or_default();
    let own = note_name(&insert.reference);
    let stem = own.rsplit('/').next().unwrap_or(own);
    for note in evidence.links_to(record) {
        if note == insert.reference {
            continue;
        }
        let text = files.get(&note).cloned().or_else(|| {
            evidence.note(&note).and_then(|note| note.text.clone())
        });
        let Some(mut text) = text else {
            continue;
        };
        let before = text.clone();
        let old = format!("[[{}#^{reserved}", note_name(&record.path));
        let old_here = format!("[[#^{reserved}");
        let new = match note == path {
            true => format!("[[#^{id}"),
            false => format!("[[{}#^{id}", note_name(path)),
        };
        let blocks = vault_block_merge::blocks(&text, evidence.settings());
        for block in blocks.iter().rev() {
            let first = block.excerpt.text.lines().next().unwrap_or_default();
            let is_follow_up = block.unit == BlockUnit::Task
                && [own, stem]
                    .iter()
                    .any(|name| first.contains(&format!("[[{name}#^h-")));
            if !is_follow_up {
                continue;
            }
            let mut wanted = block.excerpt.text.clone();
            for end in ["]]", "|"] {
                wanted = wanted
                    .replace(&format!("{old}{end}"), &format!("{new}{end}"));
                if note == record.path {
                    wanted = wanted.replace(
                        &format!("{old_here}{end}"),
                        &format!("{new}{end}"),
                    );
                }
            }
            if wanted != block.excerpt.text {
                text =
                    vault_block_merge::replace(&text, &block.excerpt, &wanted);
            }
        }
        if text != before {
            files.insert(note, text);
        }
    }
}

/// The reading tasks that are only queued, by the path of their reference.
pub(in crate::native) fn pending(
    vault: &Path,
    queue: &Queue,
) -> Vec<(String, LocatedRefTask, bool)> {
    let pending = queue.pending();
    if pending.is_empty() {
        return Vec::new();
    }
    let settings = note_tasks::read_settings(vault);
    pending
        .into_iter()
        .filter_map(|(change, state)| {
            let Some(Operation::InsertReading(insert)) =
                operation::known(change)
            else {
                return None;
            };
            if operation::problem(vault, change, &settings).is_some() {
                return None;
            }
            let reference = fs::read_to_string(vault.join(&insert.reference));
            let path = match reference {
                Ok(reference) => home(&reference, change),
                Err(_) => change.target.path.clone(),
            };
            let mut task = located(&path, 0, insert.line(), false);
            task.queued = Some(QueuedReading {
                change: change.event.clone(),
                host: change.host.clone(),
                is_held: state == State::Held,
            });
            Some((insert.reference, task, insert.is_reopened))
        })
        .collect()
}

/// What is left of a reference when its queued reading task is dropped. It has
/// none, so it cannot stay on the reading list, and a scan would add another
/// to one that is to be read again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native) struct Settled {
    pub(in crate::native) reference: String,
    /// The status it gets.
    pub(in crate::native) status: &'static str,
    /// The note with it, or `None` when there is nothing to change.
    pub(in crate::native) after: Option<String>,
}

pub(in crate::native) fn settle(
    vault: &Path,
    evidence: &Evidence<'_>,
    change: &Queued,
) -> Result<Option<Settled>, String> {
    let Some(Operation::InsertReading(insert)) = operation::known(change)
    else {
        return Ok(None);
    };
    if operation::problem(vault, change, evidence.settings()).is_some() {
        return Ok(None);
    }
    let Some(note) = evidence.note(&insert.reference) else {
        return Ok(None);
    };
    let tasks = reading_tasks(vault, evidence, &insert.reference);
    if tasks.iter().any(|task| is_open_mark(task.mark)) {
        // Another task is the reading task, and the scan goes by it.
        return Ok(None);
    }
    let status = match select_for_ref(&tasks, &[], None).task {
        Some(Selected::V2(task)) if task.mark != '-' => "read",
        _ => "abandoned",
    };
    let by_hand = || {
        format!(
            "Bob cannot set the status of {} to {status}; do that by hand first.",
            note_name(&insert.reference)
        )
    };
    let text = note.text.as_deref().ok_or_else(by_hand)?;
    let after = match ref_residence::with_status(text, status) {
        Some(after) => (after != text).then_some(after),
        None => return Err(by_hand()),
    };
    Ok(Some(Settled {
        reference: insert.reference,
        status,
        after,
    }))
}

#[cfg(test)]
#[path = "reading_tests.rs"]
mod tests;
