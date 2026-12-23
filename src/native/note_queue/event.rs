//! The lines of `.bob/note-queue/<host>.jsonl`.
//!
//! Every machine appends to its own stream and reads all of them. `queued` is
//! a change a server wants made, `delivered` says that the note has it, and
//! `enrolled` names the one installation that makes changes.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;

use crate::native::{
    conflict_journal::short_id,
    pref_journal::{self, StoredEvent, NOTE_QUEUE},
};

pub(super) const QUEUED: &str = "queued";
pub(super) const DELIVERED: &str = "delivered";
pub(super) const ENROLLED: &str = "enrolled";

/// The task a change is about, as its writer knew it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::native) struct Target {
    /// Vault-relative note.
    pub(in crate::native) path: String,
    /// `^id` without the caret, or null for a task without one.
    pub(in crate::native) block: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::native) struct Queued {
    pub(in crate::native) v: u64,
    pub(in crate::native) ts: String,
    pub(in crate::native) host: String,
    pub(in crate::native) kind: String,
    /// The change, `q-…`. Queueing the same change again gives the same ID.
    pub(in crate::native) event: String,
    /// Counts the changes of this host. Clocks do not decide the order.
    pub(in crate::native) seq: u64,
    /// Changes that have to be in the notes first.
    pub(in crate::native) after: Vec<String>,
    pub(in crate::native) target: Target,
    /// `type`, `v`, and what that version of the type needs. Kept as written,
    /// because a later Bob may have written it.
    pub(in crate::native) operation: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::native) struct Delivered {
    pub(in crate::native) v: u64,
    pub(in crate::native) ts: String,
    pub(in crate::native) host: String,
    pub(in crate::native) kind: String,
    pub(in crate::native) event: String,
    /// The change that was made.
    pub(in crate::native) id: String,
    /// The last events about its conflict, when it had one. A later event
    /// means that somebody doubts the delivery.
    pub(in crate::native) after: Vec<String>,
    pub(in crate::native) installation: String,
    /// The note it is in, which need not be the one it was meant for.
    pub(in crate::native) path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::native) struct Enrolled {
    pub(in crate::native) v: u64,
    pub(in crate::native) ts: String,
    pub(in crate::native) host: String,
    pub(in crate::native) kind: String,
    pub(in crate::native) event: String,
    pub(in crate::native) installation: String,
    /// The enrollments this one replaces. Two that do not name each other
    /// were made without knowing of each other.
    pub(in crate::native) after: Vec<String>,
    /// The types of change this installation can make, each with its versions.
    pub(in crate::native) operations: BTreeMap<String, Vec<u64>>,
}

impl Delivered {
    pub(super) fn new(
        change: &str,
        after: &[String],
        installation: &str,
        path: &str,
        host: &str,
        ts: &str,
    ) -> Self {
        Self {
            v: 1,
            ts: ts.to_string(),
            host: host.to_string(),
            kind: DELIVERED.to_string(),
            event: short_id(
                "e",
                &format!(
                    "delivered {change} {installation} {}",
                    after.join(" ")
                ),
            ),
            id: change.to_string(),
            after: after.to_vec(),
            installation: installation.to_string(),
            path: path.to_string(),
        }
    }
}

impl Enrolled {
    pub(super) fn new(
        installation: &str,
        after: Vec<String>,
        operations: BTreeMap<String, Vec<u64>>,
        host: &str,
        ts: &str,
    ) -> Self {
        let identity = serde_json::json!([
            "enrolled",
            installation,
            host,
            operations,
            after
        ]);
        Self {
            v: 1,
            ts: ts.to_string(),
            host: host.to_string(),
            kind: ENROLLED.to_string(),
            event: short_id("e", &identity.to_string()),
            installation: installation.to_string(),
            after,
            operations,
        }
    }

    pub(super) fn can_make(&self, kind: &str, version: u64) -> bool {
        self.operations
            .get(kind)
            .is_some_and(|versions| versions.contains(&version))
    }
}

/// Which installation makes the changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native) enum Applier<'s> {
    Nobody,
    One(&'s Enrolled),
    /// Several enrolled without knowing of each other, so none of them may.
    Rivals(Vec<&'s Enrolled>),
}

/// Everything the hosts have written, each event once.
#[derive(Debug, Default)]
pub(in crate::native) struct Streams {
    /// By host, then in the order that host queued them.
    pub(in crate::native) queued: Vec<Queued>,
    pub(in crate::native) delivered: Vec<Delivered>,
    pub(in crate::native) enrolled: Vec<Enrolled>,
    pub(in crate::native) warnings: Vec<String>,
}

impl Streams {
    pub(in crate::native) fn read(vault: &Path) -> io::Result<Self> {
        let (events, warnings) = pref_journal::read_raw(vault, NOTE_QUEUE)?;
        let mut streams = Self {
            warnings,
            ..Self::default()
        };
        let mut seen = BTreeSet::new();
        for event in events {
            // A stream has one writer. Its name becomes a path.
            if event.path != format!("{}.jsonl", event.host) {
                streams.warn(&event, "names another host");
                continue;
            }
            match event.kind.as_str() {
                QUEUED => {
                    if let Some(change) = streams.decode::<Queued>(event)
                        && seen.insert(change.event.clone())
                    {
                        streams.queued.push(change);
                    }
                }
                DELIVERED => {
                    if let Some(delivered) = streams.decode::<Delivered>(event)
                        && seen.insert(delivered.event.clone())
                    {
                        streams.delivered.push(delivered);
                    }
                }
                ENROLLED => {
                    if let Some(enrolled) = streams.decode::<Enrolled>(event)
                        && seen.insert(enrolled.event.clone())
                    {
                        streams.enrolled.push(enrolled);
                    }
                }
                // Written by a later Bob.
                _ => {}
            }
        }
        streams.queued.sort_by(|left, right| {
            (&left.host, left.seq, &left.event).cmp(&(
                &right.host,
                right.seq,
                &right.event,
            ))
        });
        Ok(streams)
    }

    fn decode<T: DeserializeOwned>(&mut self, event: StoredEvent) -> Option<T> {
        match T::deserialize(&event.value) {
            Ok(decoded) => Some(decoded),
            Err(error) => {
                self.warn(&event, &format!("is not readable: {error}"));
                None
            }
        }
    }

    fn warn(&mut self, event: &StoredEvent, problem: &str) {
        self.warnings.push(format!(
            "{}/{}:{} {problem}",
            NOTE_QUEUE.dir, event.path, event.line
        ));
    }

    /// Enrollments that no other one replaces.
    pub(in crate::native) fn standing(&self) -> Vec<&Enrolled> {
        let replaced = self
            .enrolled
            .iter()
            .flat_map(|enrolled| enrolled.after.iter())
            .collect::<BTreeSet<_>>();
        self.enrolled
            .iter()
            .filter(|enrolled| !replaced.contains(&enrolled.event))
            .collect()
    }

    pub(in crate::native) fn applier(&self) -> Applier<'_> {
        let standing = self.standing();
        let machines = standing
            .iter()
            .map(|enrolled| &enrolled.installation)
            .collect::<BTreeSet<_>>();
        match standing.as_slice() {
            [] => Applier::Nobody,
            [.., last] if machines.len() == 1 => Applier::One(last),
            _ => Applier::Rivals(standing),
        }
    }
}
