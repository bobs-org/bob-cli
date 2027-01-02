//! The notes as they will be once everything queued is in them.
//!
//! A queued change can take days to reach a note, while the Mac sleeps. Until
//! then dispatch has to go by what it has already done, or it would ask for
//! the same thing again. [`Projection::read`] makes every queued change in
//! memory, on whatever host reads it, by the rules of the Mac. Nothing of it
//! is ever written, because a note holds more than one task and is not one
//! writer's to replace.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use similar::{capture_diff_slices, Algorithm, DiffOp};

use super::{
    dispatch,
    operation::{self, Operation, Plan},
    Queue, Queued, State,
};
use crate::native::{conflicts::Evidence, ob::ChildEnv};

/// A note with queued changes in it.
#[derive(Debug)]
struct Projected {
    /// The file, as it was read.
    file: String,
    text: String,
    /// Per line, the line of the file it comes from. Both count from zero.
    origins: Vec<Option<usize>>,
    /// The lines of the tasks that changed.
    changed: BTreeSet<usize>,
}

/// A queued change that is not in the notes, not even in memory.
#[derive(Debug)]
pub(in crate::native) struct Stuck {
    pub(in crate::native) change: Queued,
    /// A sentence.
    pub(in crate::native) reason: String,
    /// Somebody has to decide about it.
    pub(in crate::native) is_held: bool,
}

#[derive(Debug, Default)]
pub(in crate::native) struct Projection {
    pub(in crate::native) queue: Queue,
    notes: BTreeMap<String, Projected>,
    pub(in crate::native) stuck: Vec<Stuck>,
    pub(in crate::native) warnings: Vec<String>,
}

impl Projection {
    /// Without a queue this costs one missing folder.
    pub(in crate::native) fn read(
        vault: &Path,
        child_env: &ChildEnv,
    ) -> Result<Self, String> {
        let queue = Queue::read(vault)
            .map_err(|error| format!("cannot read the note queue: {error}"))?;
        Ok(Self::from_queue(vault, child_env, queue))
    }

    /// Draft waits read only projected text. If no change can run, there
    /// can be no such text. In particular, explaining a hold requires a
    /// search for moved tasks, but a held change never edits a note. It can
    /// take a shell to build `child_env`, so an empty queue never asks for it.
    pub(in crate::native) fn for_draft(
        vault: &Path,
        child_env: impl FnOnce() -> ChildEnv,
    ) -> Option<Self> {
        let queue = Queue::read(vault).ok()?;
        let pending = queue.pending();
        if pending.iter().all(|(_, state)| *state == State::Held) {
            return None;
        }
        let child_env = &child_env();

        // A single dispatch change cannot depend on an earlier edit
        // moving its task. Evidence::target always prefers a candidate
        // in the original note, before considering any other clue. If
        // that note still identifies the task, a vault-wide search can
        // add no information to the draft. Run the usual plan anyway,
        // including ownership, intent and hold checks, on those bytes.
        if queue.streams.warnings.is_empty()
            && let [(change, State::Ready)] = pending.as_slice()
            && change.target.block.is_some()
            && matches!(
                operation::known(change),
                Some(
                    Operation::RefuseTask(_)
                        | Operation::ClaimTask(_)
                        | Operation::PlaceTask(_)
                )
            )
        {
            let local = Evidence::gather(vault, child_env, std::iter::empty());
            let record = operation::record(vault, change, local.settings());
            if let Ok(Some((path, _))) = local.target(&record)
                && path == change.target.path
            {
                let mut projection = Self::default();
                projection.apply(vault, &queue, &pending, local);
                projection.queue = queue;
                return Some(projection);
            }
        }
        Some(Self::from_queue(vault, child_env, queue))
    }

    pub(in crate::native) fn from_queue(
        vault: &Path,
        child_env: &ChildEnv,
        queue: Queue,
    ) -> Self {
        let mut projection = Self {
            warnings: queue.streams.warnings.clone(),
            ..Self::default()
        };
        let pending = queue.pending();
        if !pending.is_empty() {
            projection.make(vault, child_env, &queue, &pending);
        }
        projection.queue = queue;
        projection
    }

    /// Make the changes in the order their writers relied on.
    fn make(
        &mut self,
        vault: &Path,
        child_env: &ChildEnv,
        queue: &Queue,
        pending: &[(&Queued, State)],
    ) {
        let settings = crate::native::note_tasks::read_settings(vault);
        let records = pending
            .iter()
            .map(|(change, _)| operation::record(vault, change, &settings))
            .collect::<Vec<_>>();
        let evidence = Evidence::gather(vault, child_env, records.iter());
        self.warnings.extend(evidence.warnings.iter().cloned());
        self.apply(vault, queue, pending, evidence);
    }

    fn apply(
        &mut self,
        vault: &Path,
        queue: &Queue,
        pending: &[(&Queued, State)],
        evidence: Evidence<'_>,
    ) {
        let mut made = BTreeSet::new();
        let mut reasons = BTreeMap::new();
        loop {
            let next = pending.iter().find(|(change, state)| {
                let id = change.event.as_str();
                *state != State::Held
                    && !made.contains(id)
                    && !reasons.contains_key(id)
                    && change.after.iter().all(|first| {
                        made.contains(first.as_str())
                            || queue.is_delivered(first)
                    })
            });
            let Some((change, _)) = next else {
                break;
            };
            let id = change.event.as_str();
            let reason = match operation::plan(vault, &evidence, change) {
                Plan::Done { .. } => None,
                Plan::Make {
                    path, files, lines, ..
                } => {
                    for (file, bytes) in files {
                        if file == path {
                            let before = evidence.note(&path);
                            let before = before
                                .as_ref()
                                .and_then(|note| note.text.as_deref());
                            self.follow(&path, before, &bytes, lines);
                        }
                        evidence.plan(&file, Some(bytes));
                    }
                    None
                }
                Plan::Newer => {
                    Some("It takes a newer Bob than this one.".to_string())
                }
                Plan::Blocked(reason) => Some(format!("{reason}.")),
                Plan::Hold(reason) => Some(reason),
            };
            match reason {
                None => {
                    made.insert(id);
                }
                Some(reason) => {
                    reasons.insert(id, reason);
                }
            }
        }

        for (change, state) in pending {
            let id = change.event.as_str();
            if made.contains(id) {
                continue;
            }
            let is_held = *state == State::Held;
            let reason = reasons.remove(id).unwrap_or_else(|| {
                if is_held {
                    match operation::plan(vault, &evidence, change) {
                        Plan::Hold(reason) => reason,
                        _ => "It needs an answer.".to_string(),
                    }
                } else {
                    "It waits for an earlier change.".to_string()
                }
            });
            self.stuck.push(Stuck {
                change: (*change).clone(),
                reason,
                is_held,
            });
        }
    }

    /// Take over what one change made of a note, which it may have started.
    /// `lines` are the lines of its task before and after.
    fn follow(
        &mut self,
        path: &str,
        before: Option<&str>,
        after: &[u8],
        lines: (Option<usize>, usize),
    ) {
        let Ok(after) = std::str::from_utf8(after) else {
            return;
        };
        let before = before.unwrap_or_default();
        let from = sources(before, after, lines);
        let known = self.notes.remove(path);
        let file = match &known {
            Some(known) => known.file.clone(),
            None => before.to_string(),
        };
        let origins = from
            .iter()
            .map(|&line| match &known {
                Some(known) => known.origins.get(line?).copied().flatten(),
                None => line,
            })
            .collect();
        let changed = from
            .iter()
            .enumerate()
            .filter(|(at, line)| {
                *at == lines.1
                    || line.is_some_and(|line| {
                        known
                            .as_ref()
                            .is_some_and(|known| known.changed.contains(&line))
                    })
            })
            .map(|(at, _)| at)
            .collect();
        self.notes.insert(
            path.to_string(),
            Projected {
                file,
                text: after.to_string(),
                origins,
                changed,
            },
        );
    }

    /// The note with everything queued, if anything queued changes it.
    pub(in crate::native) fn text(&self, path: &str) -> Option<&str> {
        self.notes.get(path).map(|note| note.text.as_str())
    }

    /// The file behind a note that something queued changes, and where one of
    /// the note's lines is in it, if it is there yet. Only the file's own
    /// text may be written back.
    pub(in crate::native) fn in_file(
        &self,
        path: &str,
        line: usize,
    ) -> Option<(&str, Option<usize>)> {
        let note = self.notes.get(path)?;
        let line = note.origins.get(line).copied().flatten();
        Some((&note.file, line))
    }

    /// The notes something queued changes.
    pub(in crate::native) fn notes(
        &self,
    ) -> impl Iterator<Item = (&str, &str)> {
        self.notes
            .iter()
            .map(|(path, note)| (path.as_str(), note.text.as_str()))
    }

    /// Where a line of the note is in its file. A line that is not in the file
    /// yet is where the one above it is.
    pub(in crate::native) fn line_in_file(
        &self,
        path: &str,
        line: usize,
    ) -> usize {
        let Some(note) = self.notes.get(path) else {
            return line;
        };
        note.origins
            .iter()
            .take(line + 1)
            .rev()
            .find_map(|origin| *origin)
            .unwrap_or(line)
    }

    /// Where a line of the file is in the note.
    pub(in crate::native) fn line_from_file(
        &self,
        path: &str,
        line: usize,
    ) -> Option<usize> {
        match self.notes.get(path) {
            Some(note) => {
                note.origins.iter().position(|origin| *origin == Some(line))
            }
            None => Some(line),
        }
    }

    /// Whether something queued changes the task on this line of the note.
    pub(in crate::native) fn changes(&self, path: &str, line: usize) -> bool {
        self.notes
            .get(path)
            .is_some_and(|note| note.changed.contains(&line))
    }

    /// A change to this task that is not in the note. A task without an ID is
    /// known by what it asks for.
    pub(in crate::native) fn stuck_on(
        &self,
        path: &str,
        block: Option<&str>,
        digest: &str,
    ) -> Option<&Stuck> {
        let edits = self.stuck.iter().filter(|stuck| {
            // A new task cannot be this one, even if both want its ID.
            !matches!(
                operation::known(&stuck.change),
                Some(Operation::InsertReading(_))
            )
        });
        edits.into_iter().find(|stuck| {
            let target = &stuck.change.target;
            let asks_the_same = dispatch::asked_by(&stuck.change)
                .is_some_and(|asked| asked == digest);
            if block.is_some() && target.block.as_deref() == block {
                target.path == path || asks_the_same
            } else {
                target.path == path
                    && asks_the_same
                    && (block.is_none() || target.block.is_none())
            }
        })
    }

    /// Changes that somebody dropped.
    pub(in crate::native) fn dismissed(&self) -> Vec<&Queued> {
        self.queue
            .changes()
            .into_iter()
            .filter(|(_, state)| *state == State::Dismissed)
            .map(|(change, _)| change)
            .collect()
    }
}

/// Per line of `after`, the line of `before` it was. The task itself keeps its
/// place in this however much of its line changed, and a new one has none.
fn sources(
    before: &str,
    after: &str,
    lines: (Option<usize>, usize),
) -> Vec<Option<usize>> {
    let old = before.lines().collect::<Vec<_>>();
    let new = after.lines().collect::<Vec<_>>();
    let mut from = vec![None; new.len()];
    for op in capture_diff_slices(Algorithm::Myers, &old, &new) {
        if let DiffOp::Equal {
            old_index,
            new_index,
            len,
        } = op
        {
            for at in 0..len {
                from[new_index + at] = Some(old_index + at);
            }
        }
    }
    for source in &mut from {
        if lines.0.is_some() && *source == lines.0 {
            *source = None;
        }
    }
    if let Some(source) = from.get_mut(lines.1) {
        *source = lines.0;
    }
    from
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_followed_past_its_twin() {
        // The second of two equal tasks stays the second.
        let before = "- [ ] a\n- [ ] a\n";
        let after = "- [/] a [[x]]\n  - log\n- [ ] a\n";
        assert_eq!(
            sources(before, after, (Some(0), 0)),
            [Some(0), None, Some(1)]
        );
        let after = "- [ ] a\n- [/] a [[x]]\n  - log\n";
        assert_eq!(
            sources(before, after, (Some(1), 1)),
            [Some(0), Some(1), None]
        );
        // A row under the first, whose own line does not change.
        let after = "- [ ] a\n  - row\n- [ ] a\n";
        assert_eq!(
            sources(before, after, (Some(0), 0)),
            [Some(0), None, Some(1)]
        );
    }

    #[test]
    fn a_line_that_is_only_queued_has_no_line_of_its_own() {
        let mut projection = Projection::default();
        let file = "one\n- [ ] a\ntwo\n- [ ] b\n";
        let first = "one\n- [/] a\n  - log\ntwo\n- [ ] b\n";
        projection.follow("n.md", Some(file), first.as_bytes(), (Some(1), 1));
        let second = "one\n- [/] a\n  - log\ntwo\n- [ ] b\n  - row\n";
        projection.follow("n.md", Some(first), second.as_bytes(), (Some(4), 4));
        let in_file = |line| projection.line_in_file("n.md", line);
        assert_eq!([0, 1, 2, 3, 4, 5].map(in_file), [0, 1, 1, 2, 3, 3]);
        assert_eq!(projection.line_from_file("n.md", 3), Some(4));
        assert_eq!(projection.line_from_file("other.md", 3), Some(3));
        let changes = |line| projection.changes("n.md", line);
        assert_eq!(
            [0, 1, 2, 3, 4, 5].map(changes),
            [false, true, false, false, true, false]
        );
        assert_eq!(projection.text("n.md"), Some(second));
    }
}
