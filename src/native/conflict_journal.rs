//! The per-host journal of changes vault sync set aside.
//!
//! `_conflicts/journal/<host>.jsonl` holds one `opened` event per change that
//! a merge left out, a clobber replaced, somebody typed into an unfinished
//! merge, or an edit lost, written before the commit it belongs to and
//! committed with it (`docs/vault-git-sync.md`, Conflict journal). Each event
//! names the exact blobs of both sides and the base, so the change can be shown
//! and restored on any host long after.
//! A `removed` event has the same shape and records a task taken out on
//! purpose. `answered` and `reopened` events say what became of a change, and
//! `applied` and `undone` events what an answer, or taking it back, wrote.
//!
//! This module owns the event shapes, their stable IDs, and the merge of two
//! copies of an append-only record. Deciding what was set aside is up to
//! `vault_block_merge`, `vault_merge_audit` and `vault_task_loss`; what is
//! still open is up to `conflicts`.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs, io,
    io::{Read as _, Seek as _, SeekFrom},
    path::Path,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    kept_versions::sha256_hex,
    pref_journal::{self, Namespace, CONFLICTS, NOTE_QUEUE},
    vault_block_merge::{Anchor, BlockUnit, Excerpt, Side},
};

pub(super) const OPENED: &str = "opened";
pub(super) const REMOVED: &str = "removed";
pub(super) const ANSWERED: &str = "answered";
pub(super) const REOPENED: &str = "reopened";
pub(super) const APPLIED: &str = "applied";
pub(super) const UNDONE: &str = "undone";
/// The answer sync writes when it finds the change in the vault again.
/// Every other answer is a choice somebody made.
pub(super) const FIXED: &str = "fixed";

/// The cause of a queued change that could not be made.
pub(super) const QUEUE: &str = "queue";
/// The cause of text somebody typed into the notes of an unfinished merge.
pub(super) const INTERRUPTED: &str = "interrupted";

const ID_LENGTH: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Change {
    /// Both sides changed the same block; the other wording is in the note.
    Edit,
    /// Both sides moved the block, to different places.
    Move,
    /// The set-aside side wanted the block gone. It is still there.
    Deletion,
    /// Both sides added different content under one name or ID.
    Addition,
    /// A task is not in the merged vault at all.
    Missing,
    /// A whole version of the file, `before` and `proposed` being absent.
    File,
    /// The set-aside side deleted the file. It is still there.
    FileDeletion,
}

/// One version of the file a change belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Version {
    /// `None` for text that was on disk and never committed.
    pub(super) commit: Option<String>,
    pub(super) path: String,
    /// `None` when the file did not exist in `commit`.
    pub(super) blob: Option<String>,
    /// The machine that wrote it, when the commits say so.
    pub(super) host: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Place {
    pub(super) path: String,
    pub(super) line: Option<usize>,
}

/// Everything about one set-aside change except its IDs and envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ChangeRecord {
    /// What set it aside: `merge`, `clobber`, `interrupted`, `task_loss`, or
    /// `queue`.
    pub(super) cause: String,
    /// The note the change belongs in.
    pub(super) path: String,
    pub(super) change: Change,
    /// `None` for a whole file.
    pub(super) unit: Option<BlockUnit>,
    pub(super) title: String,
    pub(super) block_id: Option<String>,
    /// The side whose change is not in the vault, and the side that is.
    pub(super) from: Side,
    pub(super) kept: Side,
    pub(super) base: Version,
    pub(super) local: Version,
    pub(super) remote: Version,
    /// The blob the merge commit holds at `path`.
    pub(super) result: Option<String>,
    /// The block before either change, in the merged note, and as proposed.
    pub(super) before: Option<Excerpt>,
    pub(super) current: Option<Excerpt>,
    pub(super) proposed: Option<Excerpt>,
    pub(super) anchor: Anchor,
    pub(super) proposed_anchor: Option<Anchor>,
    /// A complete copy of the version that was set aside.
    pub(super) copy: Option<String>,
    /// Where the other side moved the task this change was made to.
    pub(super) moved_to: Option<Place>,
    /// The queued change this is about, `q-…`. Only a `queue` cause has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) operation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Opened {
    pub(super) v: u64,
    pub(super) ts: String,
    pub(super) host: String,
    pub(super) kind: String,
    /// This event. A later answer refers to it.
    pub(super) event: String,
    /// The change. It survives retries of the same merge.
    pub(super) id: String,
    /// The merge, shared by everything it set aside.
    pub(super) incident: String,
    #[serde(flatten)]
    pub(super) record: ChangeRecord,
    /// Changes this one replaces: later versions of the same edit.
    #[serde(default)]
    pub(super) supersedes: Vec<String>,
}

/// What became of a change: `answered` closes it, `reopened` takes an answer
/// back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Reply {
    pub(super) v: u64,
    pub(super) ts: String,
    pub(super) host: String,
    pub(super) kind: String,
    pub(super) event: String,
    /// The change this is about.
    pub(super) id: String,
    /// The events the writer had seen last. Two replies that do not name each
    /// other were written without knowing of each other.
    pub(super) after: Vec<String>,
    /// [`FIXED`] or the key of the choice. Always there on `answered`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) answer: Option<String>,
}

impl Reply {
    pub(super) fn answered(
        id: &str,
        after: &[String],
        answer: &str,
        host: &str,
        ts: &str,
    ) -> Self {
        let mut after = after.to_vec();
        after.sort();
        Self {
            v: 1,
            ts: ts.to_string(),
            host: host.to_string(),
            kind: ANSWERED.to_string(),
            event: short_id(
                "e",
                &format!("answered {id} {answer} {host} {}", after.join(" ")),
            ),
            id: id.to_string(),
            after,
            answer: Some(answer.to_string()),
        }
    }

    pub(super) fn reopened(
        id: &str,
        after: &[String],
        host: &str,
        ts: &str,
    ) -> Self {
        let answered = Self::answered(id, after, "", host, ts);
        Self {
            kind: REOPENED.to_string(),
            event: short_id(
                "e",
                &format!("reopened {id} {host} {}", answered.after.join(" ")),
            ),
            answer: None,
            ..answered
        }
    }
}

/// What one answer wrote, a whole batch included, with enough to take it
/// back. An `undone` event has the receipt of the answer it took back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Applied {
    pub(super) v: u64,
    pub(super) ts: String,
    pub(super) host: String,
    pub(super) kind: String,
    pub(super) event: String,
    /// The receipt, `r-…`.
    pub(super) id: String,
    pub(super) label: String,
    /// The changes this is about, and the reply each one got.
    pub(super) changes: Vec<Settled>,
    /// Empty when the answer left every note as it was.
    pub(super) files: Vec<Written>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Settled {
    pub(super) id: String,
    /// The `answered` or `reopened` event.
    pub(super) event: String,
}

/// One file an answer wrote. A blob is null when there was no file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Written {
    pub(super) path: String,
    pub(super) before: Option<String>,
    pub(super) after: Option<String>,
    /// Turns `after` back into `before`. `before` can hold edits that no
    /// commit has, and Git drops such a blob in time. Null for a whole file,
    /// whose old version is in the history.
    pub(super) back: Option<Vec<Splice>>,
    /// Block IDs of the tasks this took out, so that nobody reports them as
    /// lost.
    pub(super) took_out: Vec<String>,
}

/// Replace `len` bytes at `at` of the text as it is, with `text`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Splice {
    pub(super) at: usize,
    pub(super) len: usize,
    pub(super) text: String,
}

impl Splice {
    /// What turns `from` into `to`, line by line and in order.
    pub(super) fn between(from: &str, to: &str) -> Vec<Self> {
        let offsets = |text: &str| {
            let mut at = 0;
            let mut offsets = vec![0];
            for line in text.split_inclusive('\n') {
                at += line.len();
                offsets.push(at);
            }
            offsets
        };
        let lines = |text: &str| {
            text.split_inclusive('\n')
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        let (old, new) = (offsets(from), offsets(to));
        similar::capture_diff_slices(
            similar::Algorithm::Myers,
            &lines(from),
            &lines(to),
        )
        .iter()
        .filter(|change| change.tag() != similar::DiffTag::Equal)
        .map(|change| {
            let (from, wanted) = (change.old_range(), change.new_range());
            Self {
                at: old[from.start],
                len: old[from.end] - old[from.start],
                text: to[new[wanted.start]..new[wanted.end]].to_string(),
            }
        })
        .collect()
    }

    /// `None` when the splices are not about this text.
    pub(super) fn apply(splices: &[Self], text: &str) -> Option<String> {
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        for splice in splices {
            out.push_str(text.get(at..splice.at)?);
            out.push_str(&splice.text);
            at = splice.at.checked_add(splice.len)?;
        }
        out.push_str(text.get(at..)?);
        Some(out)
    }
}

impl Applied {
    pub(super) fn new(
        label: String,
        replies: &[Reply],
        files: Vec<Written>,
        host: &str,
        ts: &str,
    ) -> Self {
        let events = replies
            .iter()
            .map(|reply| reply.event.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        Self {
            v: 1,
            ts: ts.to_string(),
            host: host.to_string(),
            kind: APPLIED.to_string(),
            event: short_id("e", &format!("applied {events}")),
            id: short_id("r", &events),
            label,
            changes: replies
                .iter()
                .map(|reply| Settled {
                    id: reply.id.clone(),
                    event: reply.event.clone(),
                })
                .collect(),
            files,
        }
    }

    /// The event that takes this answer back.
    pub(super) fn undone(
        &self,
        replies: &[Reply],
        files: Vec<Written>,
        host: &str,
        ts: &str,
    ) -> Self {
        Self {
            kind: UNDONE.to_string(),
            event: short_id("e", &format!("undone {}", self.id)),
            id: self.id.clone(),
            ..Self::new(self.label.clone(), replies, files, host, ts)
        }
    }
}

/// One readable line of a journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Entry {
    /// An `opened` or `removed` event.
    Change(Box<Opened>),
    Reply(Reply),
    /// An `applied` or `undone` event.
    Applied(Box<Applied>),
}

impl Entry {
    /// `None` for a kind this version of Bob does not know.
    fn read(event: pref_journal::StoredEvent) -> Result<Option<Self>, String> {
        let failed = |error: serde_json::Error| error.to_string();
        Ok(Some(match event.kind.as_str() {
            OPENED | REMOVED => Self::Change(Box::new(
                serde_json::from_value(event.value).map_err(failed)?,
            )),
            ANSWERED | REOPENED => {
                let reply: Reply =
                    serde_json::from_value(event.value).map_err(failed)?;
                if reply.kind == ANSWERED && reply.answer.is_none() {
                    return Err("missing field `answer`".to_string());
                }
                Self::Reply(reply)
            }
            APPLIED | UNDONE => Self::Applied(Box::new(
                serde_json::from_value(event.value).map_err(failed)?,
            )),
            _ => return Ok(None),
        }))
    }
}

/// Read one journal file, each entry with its exact line. Unreadable lines are
/// returned as warnings and stay in the file.
pub(super) fn read_entries<'a>(
    path: &str,
    bytes: &'a [u8],
) -> (Vec<(Entry, &'a [u8])>, Vec<String>) {
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    for (index, line) in bytes.split(|byte| *byte == b'\n').enumerate() {
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let number = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let unreadable =
            format!("{path}:{number} is not a readable conflict record");
        let event = std::str::from_utf8(line)
            .ok()
            .and_then(|line| pref_journal::parse_envelope(line, path, number));
        match event.map(Entry::read) {
            Some(Ok(Some(entry))) => entries.push((entry, line)),
            Some(Ok(None)) => {}
            Some(Err(error)) => warnings.push(format!("{unreadable}: {error}")),
            None => warnings.push(unreadable),
        }
    }
    (entries, warnings)
}

impl ChangeRecord {
    /// The parts that make this change the same one on a retry. The side
    /// commits are left out because a retried merge can have new ones.
    fn identity(&self) -> String {
        // A queued change has a name of its own, on every host.
        if let Some(operation) = &self.operation {
            return format!("operation {operation}");
        }
        let text = |excerpt: &Option<Excerpt>| {
            excerpt.as_ref().map(|excerpt| excerpt.text.clone())
        };
        serde_json::json!([
            self.base.commit,
            self.path,
            self.change,
            self.block_id,
            self.title,
            self.from,
            text(&self.before),
            text(&self.proposed),
            // A whole file is told apart by the version that was set aside.
            self.unit
                .is_none()
                .then(|| self.side(self.from).blob.clone()),
        ])
        .to_string()
    }

    /// The same change as another host records it. When two hosts merge the
    /// same commits before either has pushed, what is local to one is remote
    /// to the other.
    pub(super) fn seen_from_anywhere(&self) -> String {
        Self {
            from: Side::Local,
            local: self.side(self.from).clone(),
            ..self.clone()
        }
        .identity()
    }

    pub(super) fn side(&self, side: Side) -> &Version {
        match side {
            Side::Local => &self.local,
            Side::Remote => &self.remote,
        }
    }

    fn is_same_block(&self, other: &Self) -> bool {
        self.path == other.path
            && self.unit == other.unit
            && match (&self.block_id, &other.block_id) {
                (Some(left), Some(right)) => left == right,
                (None, None) => self.title == other.title,
                _ => false,
            }
    }
}

/// The events of every host, as far as opening new ones needs them.
#[derive(Debug, Default)]
pub(super) struct Journal {
    by_id: HashMap<String, ChangeRecord>,
    /// Opened since the commit both sides of the merge started from.
    recent: Vec<Opened>,
    /// What answers since then took out, by receipt: note and block ID.
    /// Taking an answer back replaces what it took out.
    taken_out: BTreeMap<String, BTreeSet<(String, String)>>,
}

impl Journal {
    /// Read one journal file. `published` is its content in the common base,
    /// whose events are settled history to this merge. Unreadable lines are
    /// returned as warnings and stay in the file.
    pub(super) fn read(
        &mut self,
        path: &str,
        bytes: &[u8],
        published: &[u8],
    ) -> Vec<String> {
        let old = published
            .split(|byte| *byte == b'\n')
            .collect::<BTreeSet<_>>();
        let (entries, warnings) = read_entries(path, bytes);
        for (entry, line) in entries {
            let is_new = !old.contains(line);
            match entry {
                Entry::Change(opened) => {
                    self.by_id.insert(opened.id.clone(), opened.record.clone());
                    if is_new {
                        self.recent.push(*opened);
                    }
                }
                Entry::Applied(applied) if is_new => {
                    let tasks = applied.files.into_iter().flat_map(|file| {
                        let path = file.path;
                        file.took_out
                            .into_iter()
                            .map(move |id| (path.clone(), id))
                    });
                    self.taken_out.insert(applied.id, tasks.collect());
                }
                Entry::Applied(_) | Entry::Reply(_) => {}
            }
        }
        warnings
    }

    /// The copy a change on record was saved to, if this one is that change.
    pub(super) fn known_copy(&self, record: &ChangeRecord) -> Option<&str> {
        self.by_id
            .values()
            .find(|known| known.is_retry_of(record))
            .and_then(|known| known.copy.as_deref())
    }

    /// Whether an unpublished event already explains why this task is gone:
    /// it is a conflict of its own, or an answer took it out.
    pub(super) fn explains(&self, path: &str, id: &str) -> bool {
        self.recent.iter().any(|event| {
            event.record.operation.is_none()
                && event.record.path == path
                && event.record.block_id.as_deref() == Some(id)
        }) || self
            .taken_out
            .values()
            .flatten()
            .any(|(note, task)| note == path && task == id)
    }

    /// Turn one merge's changes into events. A change that is on record
    /// already is left out, so a retried merge adds nothing twice.
    pub(super) fn open(
        &mut self,
        records: Vec<ChangeRecord>,
        incident: &str,
        host: &str,
        ts: &str,
    ) -> Vec<Opened> {
        let mut opened = Vec::new();
        for record in records {
            // The block is gone from one side only because an earlier merge
            // set it aside there. Nobody asked for it to be deleted, and
            // keeping it settles the earlier conflict.
            let set_aside_before = self.recent.iter().any(|event| {
                event.kind == OPENED
                    && event.record.operation.is_none()
                    && event.record.is_same_block(&record)
                    && event.record.from != record.from
                    && !matches!(
                        event.record.change,
                        Change::Deletion | Change::FileDeletion
                    )
            });
            if record.change == Change::Deletion && set_aside_before {
                continue;
            }
            let Some(id) = self.free_id(&record) else {
                continue;
            };
            let supersedes = self
                .recent
                .iter()
                .filter(|event| {
                    event.kind == OPENED
                        && event.record.operation.is_none()
                        && event.host == host
                        && event.record.is_same_block(&record)
                        && event.record.from == record.from
                        && event.record.change != Change::Deletion
                        && record.change != Change::Deletion
                        && record.unit.is_some()
                })
                .map(|event| event.id.clone())
                .collect();
            self.by_id.insert(id.clone(), record.clone());
            opened.push(Opened {
                v: 1,
                ts: ts.to_string(),
                host: host.to_string(),
                kind: OPENED.to_string(),
                event: short_id("e", &format!("opened {incident} {id} {host}")),
                id,
                incident: incident.to_string(),
                record,
                supersedes,
            });
        }
        self.recent.extend(opened.iter().cloned());
        opened
    }

    /// Events for tasks that were taken out on purpose.
    pub(super) fn remove(
        &mut self,
        records: Vec<ChangeRecord>,
        incident: &str,
        host: &str,
        ts: &str,
    ) -> Vec<Opened> {
        let mut removed = Vec::new();
        for record in records {
            let Some(id) = self.free_id(&record) else {
                continue;
            };
            self.by_id.insert(id.clone(), record.clone());
            removed.push(Opened {
                v: 1,
                ts: ts.to_string(),
                host: host.to_string(),
                kind: REMOVED.to_string(),
                event: short_id(
                    "e",
                    &format!("removed {incident} {id} {host}"),
                ),
                id,
                incident: incident.to_string(),
                record,
                supersedes: Vec::new(),
            });
        }
        self.recent.extend(removed.iter().cloned());
        removed
    }

    /// The change's ID, or `None` when it is on record. Two different changes
    /// that would share an ID, such as edits to identical blocks, are numbered.
    fn free_id(&self, record: &ChangeRecord) -> Option<String> {
        let identity = record.identity();
        (0..).find_map(|copy| {
            let id = short_id("c", &format!("{identity} {copy}"));
            match self.by_id.get(&id) {
                None => Some(Some(id)),
                Some(known) if known.is_retry_of(record) => Some(None),
                Some(_) => None,
            }
        })?
    }
}

impl ChangeRecord {
    fn is_retry_of(&self, other: &Self) -> bool {
        let line =
            |excerpt: &Option<Excerpt>| excerpt.as_ref().map(|at| at.line);
        self.identity() == other.identity()
            && line(&self.before) == line(&other.before)
            && line(&self.proposed) == line(&other.proposed)
    }
}

/// The event for a queued change that could not be made. Its ID follows from
/// the change alone, so a second try finds the first one's conflict.
pub(super) fn held(record: ChangeRecord, host: &str, ts: &str) -> Opened {
    let identity = record.identity();
    let id = short_id("c", &identity);
    Opened {
        v: 1,
        ts: ts.to_string(),
        host: host.to_string(),
        kind: OPENED.to_string(),
        event: short_id("e", &format!("opened {id} {host}")),
        incident: short_id("m", &identity),
        id,
        record,
        supersedes: Vec::new(),
    }
}

pub(super) fn incident_id(
    base: &str,
    local_host: &str,
    remote: &str,
) -> String {
    short_id("m", &format!("{base} {local_host} {remote}"))
}

pub(super) fn short_id(prefix: &str, of: &str) -> String {
    format!("{prefix}-{}", &sha256_hex(of.as_bytes())[..ID_LENGTH])
}

/// Append events to this journal.
pub(super) fn append<T: Serialize>(
    vault: &Path,
    host: &str,
    events: &[T],
) -> io::Result<()> {
    append_to(vault, CONFLICTS, host, events)
}

/// Append events with one write. A line that an earlier crash cut short is
/// closed first, so it cannot swallow the new ones.
pub(super) fn append_to<T: Serialize>(
    vault: &Path,
    namespace: Namespace,
    host: &str,
    events: &[T],
) -> io::Result<()> {
    let lines = events
        .iter()
        .map(serde_json::to_string)
        .collect::<Result<Vec<_>, _>>()
        .map_err(io::Error::other)?;
    append_lines(vault, namespace, host, &lines)
}

/// Append events that are written out already, each on a line of its own.
pub(super) fn append_lines(
    vault: &Path,
    namespace: Namespace,
    host: &str,
    lines: &[String],
) -> io::Result<()> {
    let path = pref_journal::host_journal_path(vault, namespace, host);
    let mut text = String::new();
    if !ends_with_newline(&path)? {
        text.push('\n');
    }
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    pref_journal::append_line(vault, namespace, host, &text)?;
    fs::File::open(&path)?.sync_all()
}

fn ends_with_newline(path: &Path) -> io::Result<bool> {
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(true);
        }
        Err(error) => return Err(error),
    };
    if file.metadata()?.len() == 0 {
        return Ok(true);
    }
    file.seek(SeekFrom::End(-1))?;
    let mut last = [0];
    file.read_exact(&mut last)?;
    Ok(last == *b"\n")
}

/// Vault-relative path of a file whose every line is an event with an ID.
pub(super) fn is_event_log(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == "jsonl")
        && path.parent().is_some_and(|parent| {
            [CONFLICTS, NOTE_QUEUE]
                .iter()
                .any(|journal| parent == Path::new(journal.dir))
        })
}

/// Merge two copies of an append-only event log: the shared history, then
/// what each side appended. A line that cannot be read, a shared record that
/// one side changed, or one ID with two contents is an error, because
/// dropping either version would lose an event.
pub(super) fn merge_event_logs(
    base: &[u8],
    local: &[u8],
    remote: &[u8],
) -> Result<Vec<u8>, String> {
    let base = event_lines("base", base)?;
    let local = event_lines("local", local)?;
    let remote = event_lines("remote", remote)?;
    for (label, side) in [("local", &local), ("remote", &remote)] {
        for (id, line) in &base {
            if !side.iter().any(|(_, kept)| kept == line) {
                return Err(format!(
                    "the {label} copy changed or removed event {id}"
                ));
            }
        }
    }
    let mut seen = BTreeMap::new();
    let mut merged = Vec::new();
    for (id, line) in base.into_iter().chain(local).chain(remote) {
        match seen.get(&id) {
            None => {
                seen.insert(id, line);
                merged.extend_from_slice(line.as_bytes());
                merged.push(b'\n');
            }
            Some(known) if *known == line => {}
            Some(_) => {
                return Err(format!("event {id} has two different records"));
            }
        }
    }
    Ok(merged)
}

fn event_lines<'a>(
    label: &str,
    bytes: &'a [u8],
) -> Result<Vec<(String, &'a str)>, String> {
    let mut events = Vec::new();
    for (index, line) in bytes.split(|byte| *byte == b'\n').enumerate() {
        let unreadable =
            || format!("line {} of the {label} copy is unreadable", index + 1);
        let line = std::str::from_utf8(line).map_err(|_| unreadable())?.trim();
        if line.is_empty() {
            continue;
        }
        let value: Value =
            serde_json::from_str(line).map_err(|_| unreadable())?;
        let id = ["event", "id"]
            .iter()
            .find_map(|key| value.get(key).and_then(Value::as_str))
            .ok_or_else(unreadable)?;
        events.push((id.to_string(), line));
    }
    Ok(events)
}

/// Merge two copies of the readable `sync_conflicts.md` log: everything local
/// has, then the lines only remote added.
pub(super) fn merge_text_logs(
    base: &[u8],
    local: &[u8],
    remote: &[u8],
) -> Vec<u8> {
    let split = |bytes: &[u8]| {
        bytes
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(<[u8]>::to_vec)
            .collect::<Vec<_>>()
    };
    let mut known = split(base).into_iter().collect::<BTreeSet<_>>();
    known.extend(split(local));
    let mut merged = local.to_vec();
    if !merged.is_empty() && !merged.ends_with(b"\n") {
        merged.push(b'\n');
    }
    for line in split(remote) {
        if !known.contains(&line) {
            merged.extend_from_slice(&line);
            merged.push(b'\n');
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(commit: &str) -> Version {
        Version {
            commit: Some(commit.to_string()),
            path: "garden.md".to_string(),
            blob: Some(format!("{commit}-blob")),
            host: None,
        }
    }

    fn excerpt(text: &str) -> Option<Excerpt> {
        Some(Excerpt {
            line: 3,
            text: text.to_string(),
        })
    }

    fn record(change: Change, from: Side, proposed: &str) -> ChangeRecord {
        ChangeRecord {
            cause: "merge".to_string(),
            path: "garden.md".to_string(),
            change,
            unit: Some(BlockUnit::Task),
            title: "Water the beds".to_string(),
            block_id: Some("water-beds".to_string()),
            from,
            kept: from.across(),
            base: version("base"),
            local: version("local"),
            remote: version("remote"),
            result: None,
            before: excerpt("- [ ] #task Water the beds ^water-beds"),
            current: None,
            proposed: excerpt(proposed),
            anchor: Anchor::default(),
            proposed_anchor: None,
            copy: None,
            moved_to: None,
            operation: None,
        }
    }

    fn open(journal: &mut Journal, records: Vec<ChangeRecord>) -> Vec<Opened> {
        journal.open(records, "m-1", "athena", "2026-12-22T09:32:09-05:00")
    }

    fn written(events: &[Opened]) -> Vec<u8> {
        events
            .iter()
            .flat_map(|event| {
                let mut line = serde_json::to_vec(event).unwrap();
                line.push(b'\n');
                line
            })
            .collect()
    }

    #[test]
    fn an_event_reads_back_as_it_was_written() {
        let events = open(
            &mut Journal::default(),
            vec![record(Change::Edit, Side::Local, "- [x] mine")],
        );
        let value: Value = serde_json::from_slice(&written(&events)).unwrap();
        assert_eq!(value["v"], 1);
        assert_eq!(value["kind"], "opened");
        assert_eq!(value["change"], "edit");
        assert_eq!(value["unit"], "task");
        assert_eq!(value["from"], "local");
        assert_eq!(value["kept"], "remote");
        assert_eq!(value["proposed"]["text"], "- [x] mine");
        assert!(value["id"].as_str().unwrap().starts_with("c-"));
        assert!(value["event"].as_str().unwrap().starts_with("e-"));

        let mut journal = Journal::default();
        assert!(journal.read("a.jsonl", &written(&events), b"").is_empty());
        assert_eq!(journal.recent, events);
        assert!(journal.explains("garden.md", "water-beds"));
        assert!(!journal.explains("shed.md", "water-beds"));
    }

    /// The first try wrote its events and was interrupted. By the retry the
    /// local commit and the remote have moved on.
    #[test]
    fn a_retried_merge_opens_nothing_twice() {
        let change = record(Change::Edit, Side::Local, "- [x] mine");
        let first = open(&mut Journal::default(), vec![change.clone()]);
        let mut journal = Journal::default();
        journal.read("a.jsonl", &written(&first), b"");
        let mut again = change.clone();
        again.local = version("local-2");
        again.remote = version("remote-2");
        assert_eq!(open(&mut journal, vec![again.clone()]), []);

        // From another base it is a new disagreement.
        again.base = version("base-2");
        assert_eq!(open(&mut journal, vec![again]).len(), 1);
    }

    #[test]
    fn the_same_edit_to_two_identical_blocks_opens_two_changes() {
        let mut first = record(Change::Edit, Side::Local, "- [x] mine");
        first.block_id = None;
        let mut second = first.clone();
        second.before.as_mut().unwrap().line = 9;
        let events = open(&mut Journal::default(), vec![first, second]);
        assert_eq!(events.len(), 2);
        assert_ne!(events[0].id, events[1].id);
    }

    /// The push was rejected, and the newer remote changed the block again.
    #[test]
    fn a_later_version_of_an_unpublished_edit_replaces_it() {
        let mut journal = Journal::default();
        let first = open(
            &mut journal,
            vec![record(Change::Edit, Side::Remote, "- [x] one")],
        );
        let mut later = record(Change::Edit, Side::Remote, "- [x] two");
        later.base = version("remote");
        let second = open(&mut journal, vec![later.clone()]);
        assert_eq!(second[0].supersedes, [first[0].id.clone()]);

        let mut settled = Journal::default();
        settled.read("a.jsonl", &written(&first), &written(&first));
        assert_eq!(
            open(&mut settled, vec![later])[0].supersedes,
            Vec::<String>::new(),
            "a published conflict stays its own"
        );
    }

    #[test]
    fn what_a_merge_left_out_is_not_a_proposed_deletion() {
        let mut journal = Journal::default();
        open(
            &mut journal,
            vec![record(Change::Missing, Side::Remote, "- [ ] theirs")],
        );
        let gone = record(Change::Deletion, Side::Local, "");
        assert_eq!(open(&mut journal, vec![gone.clone()]), []);
        assert_eq!(open(&mut Journal::default(), vec![gone]).len(), 1);
    }

    #[test]
    fn unreadable_records_are_reported_and_skipped() {
        let mut journal = Journal::default();
        let good = open(
            &mut Journal::default(),
            vec![record(Change::Edit, Side::Local, "- [x] mine")],
        );
        let mut bytes = b"{\"v\":1,\"kind\":\"ope\n".to_vec();
        bytes.extend(written(&good));
        bytes.extend(b"{\"v\":1,\"ts\":\"2026-12-22T09:32:09-05:00\",\"host\":\"a\",\"kind\":\"opened\"}\n");
        // A kind of a later version, and an answer to nothing in particular.
        bytes.extend(b"{\"v\":1,\"ts\":\"2026-12-22T09:32:09-05:00\",\"host\":\"a\",\"kind\":\"merged\"}\n");
        bytes.extend(b"{\"v\":1,\"ts\":\"2026-12-22T09:32:09-05:00\",\"host\":\"a\",\"kind\":\"answered\"}\n");
        let warnings = journal.read("a.jsonl", &bytes, b"");
        assert_eq!(warnings.len(), 3, "{warnings:?}");
        assert!(warnings[0].starts_with("a.jsonl:1 "), "{warnings:?}");
        assert!(warnings[1].starts_with("a.jsonl:3 "), "{warnings:?}");
        assert!(warnings[2].starts_with("a.jsonl:5 "), "{warnings:?}");
        assert_eq!(journal.recent, good);
    }

    #[test]
    fn appending_closes_a_line_a_crash_cut_short() {
        let vault = tempfile::tempdir().unwrap();
        let events = open(
            &mut Journal::default(),
            vec![record(Change::Edit, Side::Local, "- [x] mine")],
        );
        append(vault.path(), "athena", &events).unwrap();
        let path =
            pref_journal::host_journal_path(vault.path(), CONFLICTS, "athena");
        assert_eq!(fs::read(&path).unwrap(), written(&events));
        fs::write(&path, "{\"v\":1").unwrap();
        append(vault.path(), "athena", &events).unwrap();
        let mut expected = b"{\"v\":1\n".to_vec();
        expected.extend(written(&events));
        assert_eq!(fs::read(&path).unwrap(), expected);
    }

    #[test]
    fn event_logs_join_what_each_side_appended() {
        let base = b"{\"event\":\"e-1\"}\n";
        let local =
            b"{\"event\":\"e-1\"}\n{\"event\":\"e-2\"}\n{\"id\":\"q\"}\n";
        let remote =
            b"{\"event\":\"e-1\"}\n{\"id\":\"q\"}\n{\"event\":\"e-3\"}";
        assert_eq!(
            merge_event_logs(base, local, remote).unwrap(),
            b"{\"event\":\"e-1\"}\n{\"event\":\"e-2\"}\n{\"id\":\"q\"}\n{\"event\":\"e-3\"}\n"
        );
    }

    #[test]
    fn event_logs_that_disagree_are_refused() {
        let one = b"{\"event\":\"e-1\",\"n\":1}\n".as_slice();
        let two = b"{\"event\":\"e-1\",\"n\":2}\n".as_slice();
        for (base, local, remote, reason) in [
            (b"".as_slice(), one, two, "two different records"),
            (one, one, two, "changed or removed event e-1"),
            (one, b"", one, "changed or removed event e-1"),
            (b"", one, b"nonsense\n", "line 1 of the remote copy"),
            (b"", b"{\"n\":1}\n", one, "line 1 of the local copy"),
        ] {
            let error = merge_event_logs(base, local, remote).unwrap_err();
            assert!(error.contains(reason), "{error}");
        }
    }

    #[test]
    fn text_logs_keep_every_line_once() {
        assert_eq!(
            merge_text_logs(b"- a\n", b"- a\n- b", b"- a\n- c\n- b\n"),
            b"- a\n- b\n- c\n"
        );
        assert_eq!(merge_text_logs(b"", b"", b"- c\n"), b"- c\n");
    }

    #[test]
    fn event_logs_are_known_by_directory() {
        for (path, expected) in [
            ("_conflicts/journal/athena.jsonl", true),
            (".bob/note-queue/athena.jsonl", true),
            (".bob/themes/athena.jsonl", false),
            ("_conflicts/journal/notes.md", false),
            ("_conflicts/journal/old/athena.jsonl", false),
        ] {
            assert_eq!(is_event_log(Path::new(path)), expected, "{path}");
        }
    }
    #[test]
    fn splices_turn_a_note_back_byte_for_byte() {
        for (before, after) in [
            ("a\nb\nc\n", "a\nx\nc\ny\n"),
            ("a\r\nb", "a\r\nb\r\nc"),
            ("", "a\n"),
            ("über\n\n", "\nüber"),
            ("same\n", "same\n"),
        ] {
            let back = Splice::between(after, before);
            assert_eq!(Splice::apply(&back, after).as_deref(), Some(before));
        }
        assert_eq!(Splice::between("a\nb\n", "a\nb\n"), []);
        let past_the_end = Splice {
            at: 9,
            len: 1,
            text: String::new(),
        };
        assert_eq!(Splice::apply(&[past_the_end], "short"), None);
    }

    #[test]
    fn an_answer_explains_what_it_took_out_until_it_is_published() {
        let ts = "2026-12-22T10:00:00-05:00";
        let reply =
            Reply::answered("c-1", &["e-1".to_string()], "delete", "mac", ts);
        let file = |took_out: &[&str]| Written {
            path: "garden.md".to_string(),
            before: None,
            after: None,
            back: None,
            took_out: took_out.iter().map(|id| id.to_string()).collect(),
        };
        let applied = Applied::new(
            "Deleted".to_string(),
            std::slice::from_ref(&reply),
            vec![file(&["water-beds"])],
            "mac",
            ts,
        );
        let line = |event: &Applied| {
            format!("{}\n", serde_json::to_string(event).unwrap())
        };
        let explains = |lines: &str, published: &str| {
            let mut journal = Journal::default();
            let warnings =
                journal.read("a.jsonl", lines.as_bytes(), published.as_bytes());
            assert_eq!(warnings, [""; 0]);
            journal.explains("garden.md", "water-beds")
        };
        let deleted = line(&applied);
        assert!(explains(&deleted, ""));
        assert!(!explains(&deleted, &deleted), "published");

        let reopened = Reply::reopened(
            "c-1",
            std::slice::from_ref(&reply.event),
            "mac",
            ts,
        );
        assert_ne!(reopened.event, reply.event);
        let undone = applied.undone(&[reopened], vec![file(&[])], "mac", ts);
        assert_eq!(undone.id, applied.id);
        assert_ne!(undone.event, applied.event);
        assert!(!explains(&format!("{deleted}{}", line(&undone)), ""));
    }
}
