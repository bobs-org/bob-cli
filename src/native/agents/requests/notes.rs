//! The notes as requests are read from them.
//!
//! On a server a claim can be days ahead of the note it is for, because the
//! change waits in the note queue until the Mac wakes up. [`Notes`] is the
//! vault with everything queued already in it, so a task that was claimed is
//! claimed, whoever looks. Writers that have nothing to do with the queue
//! pass a plain path and see the files.
//!
//! Line numbers are the exception. People and editors use them to find a line,
//! so they always count the lines of the file.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use super::{slash_path, ParsedLocator, Request, RequestError};
use crate::native::note_queue::{
    dispatch::Twin,
    operation::{self, Operation},
    projection::Projection,
    Queued,
};

/// A queued change is in the way, or the thing asked for exists only in one.
/// Trying again later can help, so it exits 1.
pub(crate) const NOTE_QUEUE_PENDING: &str = "note_queue_pending";

#[derive(Debug, Clone, Copy)]
pub(crate) struct Notes<'a> {
    pub(super) root: &'a Path,
    pub(super) queued: Option<&'a Projection>,
    /// What a writer is about to put into its notes, by vault-relative path.
    /// Such a text wins over the queue: it is the one that will be written.
    pub(super) staged: Option<&'a BTreeMap<String, String>>,
}

impl<'a> From<&'a Path> for Notes<'a> {
    fn from(root: &'a Path) -> Self {
        Self::with(root, None)
    }
}

impl<'a> From<&'a PathBuf> for Notes<'a> {
    fn from(root: &'a PathBuf) -> Self {
        Self::from(root.as_path())
    }
}

/// A request that dispatch has answered, though its note does not say so.
struct Answered<'a> {
    path: &'a str,
    block: &'a str,
    digest: String,
    twin: Option<Twin>,
    /// Why the answer is not in the note, unless somebody dropped it.
    reason: Option<String>,
}

impl<'a> Notes<'a> {
    pub(in crate::native) fn with(
        root: &'a Path,
        queued: Option<&'a Projection>,
    ) -> Self {
        Self {
            root,
            queued,
            staged: None,
        }
    }

    pub(super) fn root(self) -> &'a Path {
        self.root
    }

    pub(super) fn read(self, relative: &Path) -> io::Result<String> {
        self.read_at(relative, &self.root.join(relative))
    }

    /// Read a note whose file the caller has already found and checked.
    pub(in crate::native) fn read_at(
        self,
        relative: &Path,
        file: &Path,
    ) -> io::Result<String> {
        let path = slash_path(relative);
        let staged = self.staged.and_then(|staged| staged.get(&path));
        match staged
            .map(String::as_str)
            .or_else(|| self.queued.and_then(|queued| queued.text(&path)))
        {
            Some(text) => Ok(text.to_owned()),
            None => fs::read_to_string(file),
        }
    }

    /// The notes that something queued or staged changes, as they will be. A
    /// staged text comes after a queued one for the same note.
    pub(in crate::native) fn changed(
        self,
    ) -> impl Iterator<Item = (&'a str, &'a str)> {
        let staged = self
            .staged
            .into_iter()
            .flatten()
            .map(|(path, text)| (&**path, &**text));
        self.queued
            .into_iter()
            .flat_map(Projection::notes)
            .chain(staged)
    }

    /// Where a line is in the file. Lines count from zero.
    pub(super) fn file_line(self, relative: &Path, line: usize) -> usize {
        self.queued.map_or(line, |queued| {
            queued.line_in_file(&slash_path(relative), line)
        })
    }

    /// Where a line of the file is by now. Lines count from zero.
    pub(super) fn line_from_file(
        self,
        relative: &Path,
        line: usize,
    ) -> Option<usize> {
        match self.queued {
            Some(queued) => queued.line_from_file(&slash_path(relative), line),
            None => Some(line),
        }
    }

    /// Say whether a record is ahead of its file, and turn its line numbers
    /// into those of the file.
    pub(super) fn locate_in_file(self, relative: &Path, request: &mut Request) {
        let Some(queued) = self.queued else {
            return;
        };
        let path = slash_path(relative);
        request.queued = queued.changes(&path, request.line - 1);
        let to_file = |line: &mut usize| {
            *line = queued.line_in_file(&path, line.saturating_sub(1)) + 1;
        };
        to_file(&mut request.line);
        request.sase_block.line.as_mut().map(to_file);
        for diagnostic in &mut request.sase_block.diagnostics {
            to_file(&mut diagnostic.line);
        }
        for todo in &mut request.todos {
            to_file(&mut todo.line);
        }
        for row in &mut request.snapshot.rows {
            to_file(&mut row.line);
        }
    }

    /// Why a locator finds nothing, when its task has its block ID only in a
    /// change that could not be made. The writer of that change was told that
    /// the ID is there, and must not take the task for deleted.
    pub(super) fn explain(
        self,
        locator: &ParsedLocator,
        error: RequestError,
    ) -> RequestError {
        let (Some(queued), ParsedLocator::Block { note, block_id }) =
            (self.queued, locator)
        else {
            return error;
        };
        if error.code != "task_not_found" {
            return error;
        }
        let note = note.strip_suffix(".md").unwrap_or(note);
        let stuck = queued.stuck.iter().find(|stuck| {
            let target = &stuck.change.target;
            let path = target.path.strip_suffix(".md").unwrap_or(&target.path);
            target.block.as_deref() == Some(block_id)
                && (path == note || path.ends_with(&format!("/{note}")))
        });
        match stuck {
            Some(stuck) => RequestError {
                code: NOTE_QUEUE_PENDING,
                message: waiting(&stuck.reason, stuck.is_held),
                exit_code: 1,
            },
            None => error,
        }
    }

    /// Take out the requests that an anchor or a claim has already answered,
    /// where that change could not be made or was dropped. Only the request
    /// it was about goes. Once somebody edits the task, it asks for something
    /// else and is listed again.
    pub(super) fn leave_out_answered(
        self,
        requests: &mut Vec<Request>,
        warnings: &mut Vec<String>,
    ) {
        let Some(queued) = self.queued else {
            return;
        };
        warnings.extend(queued.warnings.iter().cloned());
        let mut answered = BTreeMap::new();
        for stuck in &queued.stuck {
            let reason = waiting(&stuck.reason, stuck.is_held);
            note_answer(&mut answered, &stuck.change, Some(reason));
        }
        for change in queued.dismissed() {
            note_answer(&mut answered, change, None);
        }
        for answer in answered.into_values() {
            let Some(at) = answered_request(requests, &answer) else {
                continue;
            };
            let request = requests.remove(at);
            if let Some(reason) = answer.reason {
                warnings.push(format!("{}: {reason}", request.locator));
            }
        }
    }
}

pub(crate) fn waiting(reason: &str, is_held: bool) -> String {
    if is_held {
        format!(
            "a queued change to this task needs an answer first; see bob conflicts. {reason}"
        )
    } else {
        format!(
            "a queued change to this task is still on its way; see bob vault-sync status. {reason}"
        )
    }
}

/// An anchor and the claim after it are one answer. The anchor knows which of
/// several equal tasks it was.
fn note_answer<'a>(
    answered: &mut BTreeMap<(&'a str, &'a str), Answered<'a>>,
    change: &'a Queued,
    reason: Option<String>,
) {
    let Some(block) = change.target.block.as_deref() else {
        return;
    };
    let path = change.target.path.as_str();
    let (digest, twin) = match operation::known(change) {
        Some(Operation::AnchorTask(it)) => (it.intent_digest, Some(it.twin)),
        Some(Operation::ClaimTask(it)) => (it.intent_digest, None),
        _ => return,
    };
    let answer = answered.entry((path, block)).or_insert(Answered {
        path,
        block,
        digest: digest.clone(),
        twin: None,
        reason: None,
    });
    if twin.is_none() {
        answer.digest = digest;
    }
    answer.twin = answer.twin.or(twin);
    answer.reason = answer.reason.take().or(reason);
}

fn answered_request(
    requests: &[Request],
    answer: &Answered<'_>,
) -> Option<usize> {
    let has_id =
        |request: &Request| request.block_id.as_deref() == Some(answer.block);
    let here = |request: &Request| request.residence == answer.path;
    let known = requests
        .iter()
        .enumerate()
        .filter(|(_, request)| has_id(request))
        .max_by_key(|(_, request)| {
            (here(request), request.intent_digest == answer.digest)
        });
    if let Some((at, request)) = known {
        // The task is there, and asks for this or for something else.
        return (request.intent_digest == answer.digest).then_some(at);
    }
    let same = requests
        .iter()
        .enumerate()
        .filter(|(_, request)| request.intent_digest == answer.digest)
        .collect::<Vec<_>>();
    let without_id = same
        .iter()
        .filter(|(_, request)| here(request) && request.block_id.is_none())
        .collect::<Vec<_>>();
    let which = match answer.twin {
        Some(twin) if twin.of == without_id.len() => twin.occurrence,
        _ => 0,
    };
    if let Some((at, _)) = without_id.get(which) {
        return Some(*at);
    }
    // Somebody gave it another ID, or moved it.
    if let Some((at, _)) = same.iter().find(|(_, request)| here(request)) {
        return Some(*at);
    }
    let mut elsewhere = same
        .iter()
        .filter(|(_, request)| request.block_id.is_none());
    match (elsewhere.next(), elsewhere.next()) {
        (Some((at, _)), None) => Some(*at),
        _ => None,
    }
}
