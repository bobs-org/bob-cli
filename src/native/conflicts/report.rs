//! The client contract of `bob conflicts` (`docs/conflicts.md`).
//!
//! Bob decides everything a client shows: what kind of conflict it is, which
//! lines to draw, what each choice is called and which one is the default.
//! Clients never read a note or a diff themselves.

use std::path::Path;

use serde::{Deserialize, Serialize};
use similar::{ChangeTag, TextDiff};

use crate::native::{
    agent_tags,
    conflict_journal::{self, ChangeRecord, INTERRUPTED},
    conflicts::{
        apply,
        evidence::{is_object_name, Evidence},
        fold::{self, Change, State},
    },
    kept_versions::sha256_hex,
    note_queue::{
        dispatch,
        operation::{self, Plan},
        reading, Queue,
    },
    ref_tasks, task_todos,
    vault_block_merge::{self, Anchor, BlockUnit, Side},
    vault_sync::SyncHealth,
};

pub(in crate::native) const SCHEMA_VERSION: u32 = 1;
const REVISION_LENGTH: usize = 16;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::native) struct Report {
    pub(in crate::native) ok: bool,
    pub(in crate::native) schema_version: u32,
    pub(in crate::native) counts: Counts,
    pub(in crate::native) sync: SyncHealth,
    /// Changes whenever a listed row, a choice or a note behind one does.
    pub(in crate::native) revision: String,
    pub(in crate::native) undo: Option<Undo>,
    pub(in crate::native) items: Vec<Item>,
    /// Empty unless it was asked for. `counts.removed` is always there.
    pub(in crate::native) removed: Vec<Item>,
    pub(in crate::native) warnings: Vec<String>,
}

/// `open` is the sum of the next three.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::native) struct Counts {
    pub(in crate::native) open: usize,
    pub(in crate::native) tasks: usize,
    pub(in crate::native) edits: usize,
    pub(in crate::native) files: usize,
    pub(in crate::native) removed: usize,
}

/// The last answer given on this machine, while it can be taken back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::native) struct Undo {
    pub(in crate::native) receipt: String,
    pub(in crate::native) label: String,
    pub(in crate::native) at: String,
    pub(in crate::native) ids: Vec<String>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub(in crate::native) enum Kind {
    /// A task that is nowhere in the vault.
    Task,
    /// Both sides changed one thing, and one version is in the note.
    Edit,
    /// One side wanted something gone that is still there.
    Deletion,
    /// A queued change Bob could not safely apply.
    Queue,
    /// A whole version of a file.
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::native) enum LineRole {
    /// `line` is the first line of the block in question.
    Block,
    /// The missing block belongs above `line`.
    Insert,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::native) struct Row {
    /// `+` and `-` are what the set-aside change would add and take out.
    pub(in crate::native) mark: String,
    pub(in crate::native) text: String,
    /// The words that differ, as UTF-8 byte ranges of `text`.
    pub(in crate::native) spans: Vec<Span>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::native) struct Span {
    pub(in crate::native) start: usize,
    pub(in crate::native) end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::native) struct Choice {
    pub(in crate::native) key: String,
    pub(in crate::native) label: String,
    /// It takes something out of the vault, so a client shows it first.
    pub(in crate::native) destructive: bool,
    /// What else choosing it sets off.
    pub(in crate::native) warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::native) struct Item {
    pub(in crate::native) id: String,
    pub(in crate::native) kind: Kind,
    pub(in crate::native) change: String,
    pub(in crate::native) unit: Option<BlockUnit>,
    pub(in crate::native) cause: String,
    pub(in crate::native) label: String,
    pub(in crate::native) path: String,
    pub(in crate::native) title: String,
    #[serde(rename = "where")]
    pub(in crate::native) place: Option<String>,
    /// The task or bullet it is nested under.
    pub(in crate::native) parent: Option<String>,
    pub(in crate::native) line: Option<usize>,
    pub(in crate::native) line_role: Option<LineRole>,
    pub(in crate::native) at: String,
    pub(in crate::native) host: String,
    pub(in crate::native) from: Side,
    pub(in crate::native) kept: Side,
    pub(in crate::native) note_revision: Option<String>,
    pub(in crate::native) copy: Option<String>,
    /// A read-only command that prints the version behind the change.
    pub(in crate::native) inspect: Option<String>,
    pub(in crate::native) bulk_safe: bool,
    pub(in crate::native) rows: Vec<Row>,
    /// The block before either change, in the note now, and as set aside.
    pub(in crate::native) before: Option<String>,
    pub(in crate::native) current: Option<String>,
    pub(in crate::native) set_aside: Option<String>,
    /// Where a move wanted the block.
    pub(in crate::native) set_aside_where: Option<String>,
    pub(in crate::native) linked_from: Vec<String>,
    pub(in crate::native) choices: Vec<Choice>,
    pub(in crate::native) default: String,
    /// Why there is less to choose from than usual.
    pub(in crate::native) reason: Option<String>,
}

impl Counts {
    pub(in crate::native) fn of(items: &[Item], removed: usize) -> Self {
        let count = |kinds: &[Kind]| {
            items
                .iter()
                .filter(|item| kinds.contains(&item.kind))
                .count()
        };
        Self {
            open: items.len(),
            tasks: count(&[Kind::Task]),
            edits: count(&[Kind::Edit, Kind::Deletion, Kind::Queue]),
            files: count(&[Kind::File]),
            removed,
        }
    }
}

/// Lost tasks first, then edits, then files, and the newest first.
pub(in crate::native) fn sort(items: &mut [Item]) {
    let group = |kind: Kind| match kind {
        Kind::Task => 0,
        Kind::Edit | Kind::Deletion | Kind::Queue => 1,
        Kind::File => 2,
    };
    let time = |item: &Item| {
        chrono::DateTime::parse_from_rfc3339(&item.at)
            .map_or(0, |at| at.timestamp())
    };
    items.sort_by_cached_key(|item| {
        (
            group(item.kind),
            -time(item),
            item.path.clone(),
            item.line,
            item.id.clone(),
        )
    });
}

/// A name for exactly what is listed, so an answer to an older list is
/// noticed.
pub(in crate::native) fn revision(items: &[Item], removed: &[Item]) -> String {
    let listed = serde_json::to_string(&(items, removed))
        .expect("report rows are plain data");
    sha256_hex(listed.as_bytes())[..REVISION_LENGTH].to_string()
}

pub(in crate::native) fn note_name(path: &str) -> &str {
    path.strip_suffix(".md").unwrap_or(path)
}

pub(in crate::native) const RESTORE: &str = "restore";
pub(in crate::native) const KEEP: &str = "keep";
pub(in crate::native) const DELETE: &str = "delete";
pub(in crate::native) use crate::native::note_queue::{DISMISS, RETRY};

fn choice(key: &str, label: &str) -> Choice {
    Choice {
        key: key.to_string(),
        label: label.to_string(),
        destructive: false,
        warning: None,
    }
}

/// What there is to say about a change that is still open.
struct Draft {
    kind: Kind,
    label: &'static str,
    path: String,
    place: Option<String>,
    parent: Option<String>,
    line: Option<usize>,
    line_role: Option<LineRole>,
    current: Option<String>,
    rows: Vec<Row>,
    choices: Vec<Choice>,
    default: &'static str,
    reason: Option<String>,
    bulk_safe: bool,
}

/// `queue` is needed for a queued change that could not be made.
pub(in crate::native) fn item(
    vault: &Path,
    evidence: &Evidence<'_>,
    queue: &Queue,
    change: &Change,
) -> Item {
    let record = &change.opened.record;
    let mut draft = match record.change {
        _ if record.operation.is_some() => held(vault, evidence, queue, record),
        conflict_journal::Change::Missing => missing(evidence, record),
        conflict_journal::Change::File
        | conflict_journal::Change::FileDeletion => {
            whole_file(evidence, record)
        }
        _ => in_note(evidence, record),
    };
    if let State::Disputed(answers) = &change.state {
        let answers = answers
            .iter()
            .map(|(host, answer)| format!("{answer} on {host}"))
            .collect::<Vec<_>>()
            .join(", ");
        draft.default = match draft.kind {
            Kind::Queue => DISMISS,
            _ => KEEP,
        };
        draft.bulk_safe = false;
        draft.reason = Some(format!("Answered differently: {answers}."));
    }
    let text = |at: &Option<vault_block_merge::Excerpt>| {
        at.as_ref().map(|at| at.text.clone())
    };
    Item {
        id: change.opened.id.clone(),
        kind: draft.kind,
        change: serde_json::to_value(record.change)
            .ok()
            .and_then(|value| Some(value.as_str()?.to_string()))
            .unwrap_or_default(),
        unit: record.unit,
        cause: record.cause.clone(),
        label: draft.label.to_string(),
        note_revision: evidence
            .note(&draft.path)
            .map(|note| note.revision.clone()),
        path: draft.path,
        title: record.title.clone(),
        place: draft.place,
        parent: draft.parent,
        line: draft.line,
        line_role: draft.line.and(draft.line_role),
        at: change.opened.ts.clone(),
        // Who recorded a held change is always the enrolled machine.
        host: match draft.kind {
            Kind::Queue => record.side(record.from).host.clone(),
            _ => None,
        }
        .unwrap_or_else(|| change.opened.host.clone()),
        from: record.from,
        kept: record.kept,
        copy: record.copy.clone().filter(|copy| evidence.exists(copy)),
        inspect: inspect(vault, record),
        bulk_safe: draft.bulk_safe,
        rows: draft.rows,
        before: text(&record.before),
        current: draft.current,
        set_aside: text(&record.proposed),
        set_aside_where: (record.change == conflict_journal::Change::Move)
            .then(|| record.proposed_anchor.as_ref().and_then(lane))
            .flatten(),
        linked_from: evidence.links_to(record),
        choices: draft.choices,
        default: draft.default.to_string(),
        reason: draft.reason,
    }
}

/// A row of Recently removed. Nobody has to answer it.
pub(in crate::native) fn removed_item(
    vault: &Path,
    evidence: &Evidence<'_>,
    change: &Change,
) -> Item {
    let mut item = item(vault, evidence, &Queue::default(), change);
    item.label = "Removed task".to_string();
    item.bulk_safe = false;
    item.choices.retain(|choice| choice.key == RESTORE);
    item.default = item
        .choices
        .first()
        .map_or(KEEP.to_string(), |choice| choice.key.clone());
    if item.choices.is_empty() {
        item.choices.push(choice(KEEP, "Leave it out"));
    }
    item
}

fn lane(anchor: &Anchor) -> Option<String> {
    anchor.headings.last().cloned()
}

fn parent(evidence: &Evidence<'_>, anchor: &Anchor) -> Option<String> {
    let line = anchor.parent.as_deref()?;
    vault_block_merge::blocks(line, evidence.settings())
        .into_iter()
        .next()
        .map(|block| block.title)
}

fn missing(evidence: &Evidence<'_>, record: &ChangeRecord) -> Draft {
    let name = note_name(&record.path);
    let proposed = record.proposed.as_ref().map(|at| at.text.as_str());
    let mut draft = Draft {
        kind: Kind::Task,
        label: "Lost task",
        path: record.path.clone(),
        place: lane(&record.anchor),
        parent: parent(evidence, &record.anchor),
        line: None,
        line_role: Some(LineRole::Insert),
        current: None,
        rows: proposed
            .map(|text| rows(None, Some(text)))
            .unwrap_or_default(),
        choices: vec![choice(KEEP, "Leave it out")],
        default: KEEP,
        reason: None,
        bulk_safe: false,
    };
    if record.block_id.is_some()
        && let Some((path, block)) = evidence.current(record)
        && block.title == record.title
    {
        // The task is back, without everything the lost version had.
        let now = block.excerpt.text;
        let effect = apply::restore(evidence, record);
        let whole = effect.as_ref().ok().and_then(|it| it.block.clone());
        draft.kind = Kind::Edit;
        draft.label = "Incomplete task";
        draft.rows = rows(Some(&now), whole.as_deref().or(proposed));
        draft.place = lane(&block.anchor);
        draft.parent = parent(evidence, &block.anchor);
        draft.line = Some(block.excerpt.line);
        draft.line_role = Some(LineRole::Block);
        draft.choices = vec![choice(KEEP, "Keep what is there")];
        let mut reason = format!(
            "The task is in {} again, but not everything it had.",
            note_name(&path)
        );
        match effect {
            Ok(_) => draft.choices.insert(
                0,
                Choice {
                    destructive: draft.rows.iter().any(|row| row.mark == "-"),
                    ..choice(RESTORE, "Add what is missing")
                },
            ),
            Err(why) => {
                reason.push(' ');
                reason.push_str(&why);
            }
        }
        draft.reason = Some(reason);
        draft.current = Some(now);
        draft.path = path;
        return draft;
    }
    let effect = match apply::restore(evidence, record) {
        Ok(effect) => effect,
        Err(reason) => {
            draft.reason = Some(reason);
            return draft;
        }
    };
    let text = evidence
        .note(&record.path)
        .and_then(|note| note.text.clone())
        .unwrap_or_default();
    draft.line = evidence
        .spot(record, &text, &record.anchor)
        .map(|spot| spot.line);
    if let Some(below) = draft.line.and_then(|line| text.lines().nth(line - 1))
        && !below.trim().is_empty()
    {
        draft.rows.push(Row {
            mark: " ".to_string(),
            text: below.to_string(),
            spans: Vec::new(),
        });
    }
    let mut restore = choice(RESTORE, "Restore task");
    let twin = evidence.current(record).map(|(_, block)| block);
    let warning = proposed.and_then(|text| {
        agent_warning(evidence, text, "Asks an agent to do it again")
    });
    if warning.is_some() {
        restore.warning = warning;
    } else if let Some(twin) = twin {
        draft.reason = Some(format!(
            "Line {} of {name} has a task with the same title.",
            twin.excerpt.line
        ));
    } else {
        draft.default = RESTORE;
        draft.bulk_safe = !effect.is_rehomed;
    }
    if effect.is_rehomed {
        let place = match &draft.place {
            Some(place) => format!("{name} has no \"{place}\" section now"),
            None => format!("Its old place in {name} is gone"),
        };
        draft.reason =
            Some(format!("{place}, so it goes in with the other tasks."));
    }
    draft.choices.insert(0, restore);
    draft
}

/// A change to something the note still has, or had until lately.
fn in_note(evidence: &Evidence<'_>, record: &ChangeRecord) -> Draft {
    use conflict_journal::Change;

    let proposed = record.proposed.as_ref().map(|at| at.text.as_str());
    let current = evidence.current(record);
    let is_deletion = record.change == Change::Deletion;
    let label = match (record.change, record.unit) {
        (Change::Move, _) => "Competing move",
        (Change::Deletion, _) => "Proposed deletion",
        (Change::Addition, _) => "Competing addition",
        _ => "Competing edit",
    };
    let mut draft = Draft {
        kind: if is_deletion {
            Kind::Deletion
        } else {
            Kind::Edit
        },
        label,
        path: record.path.clone(),
        place: lane(&record.anchor),
        parent: parent(evidence, &record.anchor),
        line: None,
        line_role: Some(LineRole::Block),
        current: None,
        rows: Vec::new(),
        choices: vec![choice(
            KEEP,
            if is_deletion {
                "Keep it"
            } else if record.change == Change::Move {
                "Leave it here"
            } else {
                "Keep what is there"
            },
        )],
        default: KEEP,
        reason: None,
        bulk_safe: false,
    };
    let Some((path, block)) = current else {
        draft.rows = rows(None, proposed);
        draft.reason =
            Some(format!("It is no longer in {}.", note_name(&record.path)));
        return draft;
    };
    let now = block.excerpt.text;
    draft.path = path;
    draft.place = lane(&block.anchor);
    draft.parent = parent(evidence, &block.anchor);
    draft.line = Some(block.excerpt.line);
    let effect = if is_deletion {
        apply::delete(evidence, record)
    } else {
        apply::restore(evidence, record)
    };
    let after = effect.as_ref().ok().and_then(|it| it.block.as_deref());
    draft.rows = match record.change {
        Change::Move => rows(Some(&now), Some(&now)),
        Change::Deletion => rows(Some(&now), None),
        _ => rows(Some(&now), after.or(proposed)),
    };
    match (record.change, &effect) {
        (_, Err(reason)) => draft.reason = Some(reason.clone()),
        (Change::Deletion, _) => draft.choices.insert(
            0,
            Choice {
                destructive: true,
                ..choice(DELETE, "Delete it")
            },
        ),
        (Change::Move, _) => draft.choices.insert(
            0,
            match record.proposed_anchor.as_ref().and_then(lane) {
                Some(place) if Some(&place) != draft.place.as_ref() => {
                    choice(RESTORE, &format!("Move it to {place}"))
                }
                _ => choice(RESTORE, "Move it back"),
            },
        ),
        _ => {
            // Taking the other version undoes whatever the note has instead.
            let before = record.before.as_ref().map(|at| at.text.as_str());
            let mut restore = Choice {
                destructive: Some(now.as_str()) != before,
                ..choice(RESTORE, "Use the other version")
            };
            restore.warning = new_agent_warning(evidence, Some(&now), after);
            draft.choices.insert(0, restore);
        }
    }
    draft.current = Some(now);
    draft
}

/// A queued change that could not be made. The note is as if nobody had asked
/// for it, so there is nothing to put back or to keep.
fn held(
    vault: &Path,
    evidence: &Evidence<'_>,
    queue: &Queue,
    record: &ChangeRecord,
) -> Draft {
    let id = record.operation.as_deref().unwrap_or_default();
    let followers = queue.followers(id);
    let queued = queue.streams.queued.iter().find(|it| it.event == id);
    let plan = queued.map(|it| operation::plan(vault, evidence, it));
    // Another task can have got the ID that a new one was to have.
    let current = evidence.current(record).filter(|(_, block)| {
        record.change != conflict_journal::Change::Missing
            || block.title == record.title
    });
    let mut draft = Draft {
        kind: Kind::Queue,
        label: "Held change",
        path: record.path.clone(),
        place: None,
        parent: None,
        line: None,
        line_role: Some(LineRole::Block),
        current: None,
        rows: Vec::new(),
        choices: vec![choice(
            DISMISS,
            &match followers {
                0 => "Drop this change".to_string(),
                1 => "Drop it and the change after it".to_string(),
                many => format!("Drop it and the {many} changes after it"),
            },
        )],
        default: DISMISS,
        reason: None,
        bulk_safe: false,
    };
    if let Some((path, block)) = current {
        draft.path = path;
        draft.place = lane(&block.anchor);
        draft.parent = parent(evidence, &block.anchor);
        draft.line = Some(block.excerpt.line);
        draft.current = Some(block.excerpt.text);
    }
    match queued.map(|it| reading::settle(vault, evidence, it)) {
        Some(Ok(Some(settled))) => {
            draft.choices[0].label = "Do without the reading task".to_string();
            draft.choices[0].warning = settled.after.map(|_| {
                format!(
                    "{} becomes {}, so no scan adds the task again.",
                    note_name(&settled.reference),
                    settled.status
                )
            });
        }
        Some(Err(reason)) => draft.choices[0].warning = Some(reason),
        Some(Ok(None)) | None => {}
    }
    let now = draft.current.as_deref();
    let after = match &plan {
        Some(Plan::Make { block, .. }) => Some(block.as_str()),
        _ => record.proposed.as_ref().map(|at| at.text.as_str()),
    };
    let is_held = matches!(plan, Some(Plan::Hold(_) | Plan::Blocked(_)));
    let old = if is_held && queued.is_some_and(dispatch::takes_edits) {
        // Set against the task now, it would seem to take back every edit
        // made since, and it keeps them all.
        record.before.as_ref().map(|at| at.text.as_str())
    } else {
        now
    };
    draft.rows = rows(old, after);
    let mut reason = match &plan {
        None => "The change itself has not arrived here yet.".to_string(),
        Some(Plan::Newer) => {
            "It takes a newer Bob than this one to make it.".to_string()
        }
        Some(Plan::Hold(reason)) => reason.clone(),
        Some(Plan::Blocked(reason)) => format!("{reason}."),
        Some(Plan::Make { .. } | Plan::Done { .. }) => {
            draft.default = RETRY;
            draft.choices.insert(
                0,
                Choice {
                    warning: new_agent_warning(evidence, now, after),
                    ..choice(RETRY, "Try again")
                },
            );
            "The change can be made now.".to_string()
        }
    };
    match followers {
        0 => {}
        1 => reason.push_str(" 1 later change waits for it."),
        many => {
            reason.push_str(&format!(" {many} later changes wait for it."));
        }
    }
    draft.reason = Some(reason);
    draft
}

fn whole_file(evidence: &Evidence<'_>, record: &ChangeRecord) -> Draft {
    let is_deletion = record.change == conflict_journal::Change::FileDeletion;
    let mut draft = Draft {
        kind: Kind::File,
        label: match (is_deletion, record.cause.as_str()) {
            (true, _) => "Proposed file deletion",
            (_, "clobber") => "Overwritten note",
            (_, INTERRUPTED) => "Text saved during a merge",
            _ => "Other version of a file",
        },
        path: record.path.clone(),
        place: None,
        parent: None,
        line: None,
        line_role: None,
        current: None,
        rows: Vec::new(),
        choices: vec![choice(KEEP, "Keep the file as it is")],
        default: KEEP,
        reason: None,
        bulk_safe: false,
    };
    let is_there = evidence.exists(&record.path);
    if record.cause == INTERRUPTED {
        // The text can have conflict markers in it, and the note has work of
        // the other machine that the text never had.
        let why = "Bob cannot tell which lines were typed. Compare the two and copy what you want.";
        draft.reason = Some(if is_there {
            why.to_string()
        } else {
            format!("{} no longer exists. {why}", note_name(&record.path))
        });
        return draft;
    }
    let effect = if is_deletion {
        apply::delete(evidence, record)
    } else {
        apply::restore(evidence, record)
    };
    match effect {
        Err(reason) => draft.reason = Some(reason),
        Ok(_) if is_deletion => draft.choices.insert(
            0,
            Choice {
                destructive: true,
                ..choice(DELETE, "Delete the file")
            },
        ),
        Ok(_) => draft.choices.insert(
            0,
            Choice {
                destructive: is_there,
                ..choice(
                    RESTORE,
                    if is_there {
                        "Replace the whole file"
                    } else {
                        "Bring the file back"
                    },
                )
            },
        ),
    }
    if !is_there && draft.reason.is_none() {
        draft.reason =
            Some(format!("{} no longer exists.", note_name(&record.path)));
    }
    draft
}

/// The open tasks in this text that ask for an agent, one block each.
fn agent_requests(evidence: &Evidence<'_>, text: &str) -> Vec<String> {
    vault_block_merge::census(text, evidence.settings())
        .tasks
        .into_iter()
        .map(|task| task.excerpt.text)
        .filter(|block| {
            let line = block.lines().next().unwrap_or_default();
            let is_open = ref_tasks::task_mark(line)
                .is_some_and(|mark| !matches!(mark, 'x' | 'X' | '-'));
            is_open && agent_tags::request_mode(line).is_some()
        })
        .collect()
}

/// The warning on a change that turns `now` into `after`, when only `after`
/// asks for an agent.
fn new_agent_warning(
    evidence: &Evidence<'_>,
    now: Option<&str>,
    after: Option<&str>,
) -> Option<String> {
    let asks_now =
        now.is_some_and(|now| !agent_requests(evidence, now).is_empty());
    after
        .filter(|_| !asks_now)
        .and_then(|it| agent_warning(evidence, it, "Asks an agent to do it"))
}

/// `asks`, and how many TODOs the agent would find in those tasks. `None`
/// when nothing in this text asks for an agent.
fn agent_warning(
    evidence: &Evidence<'_>,
    text: &str,
    asks: &str,
) -> Option<String> {
    let requests = agent_requests(evidence, text);
    if requests.is_empty() {
        return None;
    }
    let todos: Option<usize> = requests
        .iter()
        .map(|block| {
            task_todos::block_todo_count(&outdented(block), evidence.settings())
        })
        .sum();
    Some(match todos {
        None | Some(0) => asks.to_string(),
        Some(1) => format!("{asks}, with 1 TODO"),
        Some(count) => format!("{asks}, with {count} TODOs"),
    })
}

fn inspect(vault: &Path, record: &ChangeRecord) -> Option<String> {
    let side = record.side(record.from);
    // A deletion has nothing to print but what it would delete.
    let version = if side.blob.is_some() {
        side
    } else {
        &record.base
    };
    let blob = version.blob.as_deref()?;
    is_object_name(blob).then(|| {
        format!(
            "git -C '{}' cat-file blob {blob}",
            vault.to_string_lossy().replace('\'', "'\\''")
        )
    })
}

/// What a whole note becomes, with two lines around each change.
pub(in crate::native) fn note_rows(old: &str, new: &str) -> Vec<Row> {
    let all = rows(Some(old), Some(new));
    let is_near = |at: usize| {
        let near = at.saturating_sub(2)..(at + 3).min(all.len());
        all[near].iter().any(|row| row.mark != " ")
    };
    (0..all.len())
        .filter(|&at| is_near(at))
        .map(|at| all[at].clone())
        .collect()
}

/// A block as if it were not nested.
fn outdented(block: &str) -> String {
    let first = block.lines().next().unwrap_or_default();
    let indent = &first[..first.len() - first.trim_start().len()];
    block
        .lines()
        .map(|line| format!("{}\n", line.strip_prefix(indent).unwrap_or(line)))
        .collect()
}

/// The lines of a block as `proposed` would change them. Both are drawn as
/// if they were not nested.
fn rows(current: Option<&str>, proposed: Option<&str>) -> Vec<Row> {
    let read = |text: Option<&str>| outdented(text.unwrap_or_default());
    let (old, new) = (read(current), read(proposed));
    let diff = TextDiff::from_lines(&old, &new);
    let mut rows = Vec::new();
    for operation in diff.ops() {
        let mut taken = Vec::new();
        let mut added = Vec::new();
        for change in diff.iter_changes(operation) {
            let row = Row {
                mark: match change.tag() {
                    ChangeTag::Delete => "-",
                    ChangeTag::Insert => "+",
                    ChangeTag::Equal => " ",
                }
                .to_string(),
                text: change.value().trim_end_matches('\n').to_string(),
                spans: Vec::new(),
            };
            match change.tag() {
                ChangeTag::Delete => taken.push(row),
                ChangeTag::Insert => added.push(row),
                ChangeTag::Equal => rows.push(row),
            }
        }
        for (old, new) in taken.iter_mut().zip(&mut added) {
            (old.spans, new.spans) = changed_words(&old.text, &new.text);
        }
        rows.append(&mut taken);
        rows.append(&mut added);
    }
    rows
}

/// The words two versions of a line do not share. Lines with little in common
/// get none, because marking everything marks nothing.
fn changed_words(old: &str, new: &str) -> (Vec<Span>, Vec<Span>) {
    let diff = TextDiff::from_words(old, new);
    if diff.ratio() < 0.4 {
        return Default::default();
    }
    let mut spans = (Vec::<Span>::new(), Vec::<Span>::new());
    let mut at = (0, 0);
    // Words next to each other are one change.
    let mark = |spans: &mut Vec<Span>, text: &str, start: usize, end: usize| {
        match spans.last_mut() {
            Some(last) if text[last.end..start].trim().is_empty() => {
                last.end = end;
            }
            _ => spans.push(Span { start, end }),
        }
    };
    for change in diff.iter_all_changes() {
        let length = change.value().len();
        match change.tag() {
            ChangeTag::Equal => {
                at.0 += length;
                at.1 += length;
            }
            ChangeTag::Delete => {
                mark(&mut spans.0, old, at.0, at.0 + length);
                at.0 += length;
            }
            ChangeTag::Insert => {
                mark(&mut spans.1, new, at.1, at.1 + length);
                at.1 += length;
            }
        }
    }
    spans
}

/// Whether a removal is recent enough to be offered back.
pub(in crate::native) fn is_recent(
    change: &Change,
    now: chrono::DateTime<chrono::FixedOffset>,
) -> bool {
    fold::time_of(&change.opened)
        .is_some_and(|at| now - at <= chrono::TimeDelta::days(14))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(current: Option<&str>, proposed: Option<&str>) -> Vec<String> {
        rows(current, proposed)
            .iter()
            .map(|row| {
                let marked = row
                    .spans
                    .iter()
                    .map(|span| &row.text[span.start..span.end])
                    .collect::<Vec<_>>();
                format!("{}{} {marked:?}", row.mark, row.text)
            })
            .collect()
    }

    #[test]
    fn rows_show_what_the_set_aside_change_would_do() {
        assert_eq!(
            drawn(
                Some("\t- [ ] #task Water the hérb beds\n\t\t- Early"),
                Some("- [ ] #task Water the raised beds\n\t- Early\n\t- Late"),
            ),
            [
                "-- [ ] #task Water the hérb beds [\"hérb\"]",
                "+- [ ] #task Water the raised beds [\"raised\"]",
                " \t- Early []",
                "+\t- Late []",
            ]
        );
        assert_eq!(drawn(None, Some("- a")), ["+- a []"]);
        assert_eq!(drawn(Some("- a"), None), ["-- a []"]);
        assert_eq!(
            drawn(Some("one two"), Some("three four")),
            ["-one two []", "+three four []"],
            "nothing in common"
        );
    }

    #[test]
    fn shared_fixtures_have_exactly_the_documented_shape() {
        let mut kinds = Vec::new();
        for entry in std::fs::read_dir("tests/fixtures/conflicts").unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_stem().unwrap().to_str().unwrap();
            if path.extension().is_none_or(|kind| kind != "json")
                || name == "error"
            {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let report: Report = serde_json::from_str(&text)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(
                serde_json::to_value(&report).unwrap(),
                serde_json::from_str::<serde_json::Value>(&text).unwrap(),
                "{name} spells out every field"
            );
            assert_eq!(
                report.counts,
                Counts::of(&report.items, report.counts.removed),
                "{name}"
            );
            for item in report.items.iter().chain(&report.removed) {
                assert!(
                    item.choices
                        .iter()
                        .any(|choice| choice.key == item.default),
                    "{name}: {} has its default choice",
                    item.id
                );
                for row in &item.rows {
                    for span in &row.spans {
                        assert!(
                            row.text.get(span.start..span.end).is_some(),
                            "{name}: {span:?} in {:?}",
                            row.text
                        );
                    }
                }
                kinds.push(item.kind);
            }
        }
        kinds.sort();
        kinds.dedup();
        assert_eq!(kinds.len(), 5, "every kind has an example: {kinds:?}");
    }

    #[test]
    fn note_names_drop_only_the_markdown_suffix() {
        assert_eq!(note_name("2026/20261222.md"), "2026/20261222");
        assert_eq!(note_name("board.canvas"), "board.canvas");
    }
}
