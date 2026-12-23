//! The part of the queue that writers of notes use.
//!
//! [`route`] says whether a change to a note is written directly or queued,
//! and [`enqueue`] makes the line that queues it. A caller holds
//! `bob_sync.lock` for both, so nothing can come between them.

use std::path::Path;

use super::{
    dispatch,
    event::{self, Target},
    installation,
    operation::{self, Operation},
    Applier, Queue, Queued, State,
};
use crate::native::{
    config, conflict_journal::short_id, conflicts::note_name,
    pref_journal::NOTE_QUEUE, vault_rewrite::FileChange,
};

/// How a change to a note gets there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native) enum Route {
    /// Write the note.
    Direct,
    /// Leave it for the enrolled machine.
    Queue,
    /// Do neither now. A change to this note is under way that a direct write
    /// would overtake, and this machine may not queue another. The sentence
    /// says what to do.
    Wait(String),
}

/// Decide for a change of this type to the note at `path`.
///
/// A server queues once the enrolled machine has said that it can make this
/// type of change, and goes on queueing even if that machine falls asleep or
/// back to an older Bob. Until then it writes directly.
pub(in crate::native) fn route(
    vault: &Path,
    queue: &Queue,
    host: &str,
    path: &str,
    operation: &Operation,
) -> Result<Route, String> {
    let own = installation::read(vault).map_err(|error| {
        format!("cannot tell whether this machine is enrolled: {error}")
    })?;
    // It has everybody's changes and makes them itself.
    if let (Applier::One(applier), Some(own)) = (queue.streams.applier(), own)
        && applier.installation == own
    {
        return Ok(Route::Direct);
    }
    let servers = config::load_notes_config(&config::config_path())
        .map_err(|error| error.to_string())?
        .servers;
    let value = operation.to_value();
    let (kind, version) = operation::kind(&value);
    let is_queueing = servers.iter().any(|server| server == host)
        && queue
            .streams
            .enrolled
            .iter()
            .any(|enrolled| enrolled.can_make(kind, version));
    if is_queueing {
        return Ok(Route::Queue);
    }
    let in_the_way = queue
        .pending()
        .into_iter()
        .find(|(change, _)| change.target.path == path);
    Ok(match in_the_way {
        None => Route::Direct,
        Some((_, State::Held)) => Route::Wait(format!(
            "a queued change to {} needs an answer first; see bob conflicts",
            note_name(path)
        )),
        Some((change, _)) => Route::Wait(format!(
            "a change to {} from {} is still on its way; try again after the next sync, or see bob vault-sync status",
            note_name(path),
            change.host
        )),
    })
}

/// A change somebody wants queued.
pub(in crate::native) struct Draft<'a> {
    /// What makes this change the same one when its writer tries again, such
    /// as the generation of an agent request.
    pub(in crate::native) key: &'a str,
    pub(in crate::native) target: Target,
    /// Changes that have to be in the notes first. Pending changes to the
    /// same task are added, and to one that could be taken for it.
    pub(in crate::native) after: Vec<String>,
    pub(in crate::native) operation: Operation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native) enum Enqueued {
    /// To be written to the stream of its host.
    New(Queued),
    /// The stream has it from an earlier try.
    Known(Queued),
}

/// The change as `host` queues it.
pub(in crate::native) fn enqueue(
    queue: &Queue,
    host: &str,
    ts: &str,
    draft: Draft<'_>,
) -> Enqueued {
    let operation = draft.operation.to_value();
    let (kind, _) = operation::kind(&operation);
    let id = short_id("q", &format!("{host} {kind} {}", draft.key));
    let queued = &queue.streams.queued;
    if let Some(known) = queued.iter().find(|change| change.event == id) {
        return Enqueued::Known(known.clone());
    }
    let mut after = draft.after;
    after.extend(
        queue
            .pending()
            .into_iter()
            .filter(|(change, _)| {
                change.target.path == draft.target.path
                    && ((change.target.block.is_some()
                        && change.target.block == draft.target.block)
                        || dispatch::are_alike(change, &draft.operation))
            })
            .map(|(change, _)| change.event.clone()),
    );
    after.sort();
    after.dedup();
    let last = queued
        .iter()
        .filter(|change| change.host == host)
        .map(|change| change.seq)
        .max();
    Enqueued::New(Queued {
        v: 1,
        ts: ts.to_string(),
        host: host.to_string(),
        kind: event::QUEUED.to_string(),
        event: id,
        seq: last.unwrap_or_default() + 1,
        after,
        target: draft.target,
        operation,
    })
}

/// The stream of a host with these changes at its end, to be written in one
/// step with whatever else belongs to them.
pub(in crate::native) fn file_change(
    vault: &Path,
    host: &str,
    changes: &[Queued],
) -> std::io::Result<FileChange> {
    let mut lines = String::new();
    for change in changes {
        lines.push_str(
            &serde_json::to_string(change).map_err(std::io::Error::other)?,
        );
        lines.push('\n');
    }
    FileChange::append(
        vault,
        &format!("{}/{host}.jsonl", NOTE_QUEUE.dir),
        &lines,
    )
}
