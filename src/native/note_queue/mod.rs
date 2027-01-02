//! Changes to notes that servers leave for the Mac to make
//! (`docs/vault-git-sync.md`, Note queue).
//!
//! Two machines that edit one note between syncs are what conflicts are made
//! of. A server therefore appends what it wants done to its own stream,
//! `.bob/note-queue/<host>.jsonl`, and one enrolled machine makes the change
//! inside its vault sync, where it holds the lock and has everybody's work.
//!
//! [`event`] has the records and what they say together, [`operation`] what a
//! change is and what making it would do, [`dispatch`] the changes of `bob
//! agents`, [`reading`] the task of a new reference, [`installation`] which
//! machine this is, [`delivery`] the part that
//! writes, [`enqueue`] the part servers use, [`projection`] the notes as they
//! will be, and [`overview`] what a person has to know.
//!
//! A change that cannot be made safely is a conflict with the change's ID, in
//! the conflict journal. There is no second record of it: whether it is held,
//! dropped or free to try again follows from the answer to that conflict.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};

use super::conflicts::{self, Change};

pub(super) mod delivery;
pub(super) mod dispatch;
pub(super) mod enqueue;
mod event;
pub(super) mod installation;
pub(super) mod operation;
pub(super) mod overview;
pub(super) mod projection;
pub(super) mod reading;

pub(super) use event::{Applier, Queued, Streams, Target};

/// The answers to a held change.
pub(super) const RETRY: &str = "retry";
pub(super) const DISMISS: &str = "dismiss";

/// Where a queued change stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum State {
    /// Nothing is in its way.
    Ready,
    /// It follows another change that is not in the notes yet, or that has
    /// not arrived.
    Waiting(String),
    /// It could not be made, and nobody has decided about it.
    Held,
    /// The note has it.
    Delivered,
    /// Somebody dropped it, or a change it follows.
    Dismissed,
}

impl State {
    /// Whether the change can still get into a note.
    pub(super) fn is_pending(&self) -> bool {
        !matches!(self, Self::Delivered | Self::Dismissed)
    }
}

/// The streams of all hosts with the conflicts of held changes.
#[derive(Debug, Default)]
pub(super) struct Queue {
    pub(super) streams: Streams,
    /// By the ID of the queued change.
    holds: BTreeMap<String, Change>,
}

impl Queue {
    pub(super) fn read(vault: &Path) -> io::Result<Self> {
        let streams = Streams::read(vault)?;
        if streams.queued.is_empty() {
            return Ok(Self {
                streams,
                holds: BTreeMap::new(),
            });
        }
        Ok(Self::new(streams, conflicts::read(vault)?.changes))
    }

    pub(super) fn new(streams: Streams, changes: Vec<Change>) -> Self {
        let holds = changes
            .into_iter()
            .filter_map(|change| {
                Some((change.opened.record.operation.clone()?, change))
            })
            .collect();
        Self { streams, holds }
    }

    /// The conflict about a change, answered or not.
    pub(super) fn hold(&self, id: &str) -> Option<&Change> {
        self.holds.get(id)
    }

    /// Whether the change is in its note, as far as anybody knows. A conflict
    /// that somebody touched after the delivery says otherwise.
    pub(super) fn is_delivered(&self, id: &str) -> bool {
        let heads = self
            .hold(id)
            .map(|change| change.heads.as_slice())
            .unwrap_or_default();
        self.streams.delivered.iter().any(|delivered| {
            delivered.id == id
                && heads.iter().all(|head| delivered.after.contains(head))
        })
    }

    fn own_state(&self, id: &str) -> State {
        if self.is_delivered(id) {
            return State::Delivered;
        }
        match self.hold(id) {
            None => State::Ready,
            Some(change) if change.state != conflicts::State::Answered => {
                State::Held
            }
            Some(change) if change.answer.as_deref() == Some(DISMISS) => {
                State::Dismissed
            }
            // To be tried again, or found in the note by sync.
            Some(_) => State::Ready,
        }
    }

    /// Every change with its state, each host's in the order it wrote them.
    pub(super) fn changes(&self) -> Vec<(&Queued, State)> {
        let by_id = self
            .streams
            .queued
            .iter()
            .map(|change| (change.event.as_str(), change))
            .collect::<BTreeMap<_, _>>();
        let mut known = BTreeMap::new();
        self.streams
            .queued
            .iter()
            .map(|change| {
                let state = self.state_of(
                    change,
                    &by_id,
                    &mut known,
                    &mut BTreeSet::new(),
                );
                (change, state)
            })
            .collect()
    }

    fn state_of<'q>(
        &self,
        change: &'q Queued,
        by_id: &BTreeMap<&str, &'q Queued>,
        known: &mut BTreeMap<&'q str, State>,
        above: &mut BTreeSet<&'q str>,
    ) -> State {
        let id = change.event.as_str();
        if let Some(state) = known.get(id) {
            return state.clone();
        }
        let mut state = self.own_state(id);
        if state == State::Ready {
            above.insert(id);
            for first in &change.after {
                let wait = State::Waiting(first.clone());
                let next = match by_id.get(first.as_str()) {
                    // Changes that wait for each other never move.
                    Some(first) if !above.contains(first.event.as_str()) => {
                        match self.state_of(first, by_id, known, above) {
                            State::Delivered => continue,
                            State::Dismissed => State::Dismissed,
                            _ => wait,
                        }
                    }
                    _ => wait,
                };
                let is_dropped = next == State::Dismissed;
                state = next;
                if is_dropped {
                    break;
                }
            }
            above.remove(id);
        }
        known.insert(id, state.clone());
        state
    }

    /// Changes that are not in a note yet and still can be.
    pub(super) fn pending(&self) -> Vec<(&Queued, State)> {
        let mut changes = self.changes();
        changes.retain(|(_, state)| state.is_pending());
        changes
    }

    /// Can a reader of this one, uniquely resolved disk task ignore the
    /// queue? Evidence follows edits outside their original path only into
    /// files mentioning `^id` (including links). Check the entire note, not
    /// just the requested task: a sibling can change its line or identity.
    /// Reading tasks can be redirected by the reference, and unknown
    /// operations and damaged streams give us no proof.
    pub(super) fn unrelated(&self, path: &str, text: &str) -> bool {
        self.streams.warnings.is_empty()
            && self.pending().iter().all(|(change, _)| {
                let target = &change.target;
                !target.path.eq_ignore_ascii_case(path)
                    && matches!(
                        operation::known(change),
                        Some(
                            operation::Operation::EditTask(_)
                                | operation::Operation::AnchorTask(_)
                                | operation::Operation::ClaimTask(_)
                                | operation::Operation::RefuseTask(_)
                                | operation::Operation::PlaceTask(_)
                        )
                    )
                    && target
                        .block
                        .as_ref()
                        .is_none_or(|id| !text.contains(&format!("^{id}")))
            })
    }

    /// The block IDs that pending changes to a note have or will give out,
    /// except for one change.
    pub(super) fn promised_ids(
        &self,
        path: &str,
        except: Option<&str>,
    ) -> BTreeSet<String> {
        self.pending()
            .into_iter()
            .filter(|(change, _)| {
                change.target.path == path
                    && Some(change.event.as_str()) != except
            })
            .filter_map(|(change, _)| change.target.block.clone())
            .collect()
    }

    /// How many changes wait for this one, directly or not.
    pub(super) fn followers(&self, id: &str) -> usize {
        let mut waiting = BTreeSet::from([id]);
        // A change can only follow one its writer had seen, but streams are
        // not in one order, so look until nothing is added.
        loop {
            let before = waiting.len();
            for change in &self.streams.queued {
                if change.after.iter().any(|it| waiting.contains(it.as_str())) {
                    waiting.insert(&change.event);
                }
            }
            if waiting.len() == before {
                return before - 1;
            }
        }
    }
}

#[cfg(test)]
mod tests;
