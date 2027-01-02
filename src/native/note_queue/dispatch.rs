//! The changes that dispatch queues: a block ID, a claim, a refusal row, and
//! the machine for a task that said `@auto`.
//!
//! `bob agents anchor`, `bind`, `refuse` and `place` plan these against the
//! notes with everything queued before already in them. Making one here is the
//! same edit again, by the same functions, with the block ID, link, time and
//! name that the server gave it. The machine that makes it does not claim
//! anything or pick a machine itself.
//!
//! A task that is closed or belongs to another machine by now is left alone,
//! and so is one that Bob would have to guess. What the request asked for is
//! a condition too, except for a claim. Its agent has been started, and an
//! edit does not make it another task, so the claim goes onto the task as it
//! is. Only the first version of a claim still asks. A picked machine does not
//! depend on the words either, and one that somebody typed meanwhile wins. The
//! agent note is only ever touched to say where a task that moved is now.

use std::{fs, path::Path};

use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};

use super::{
    operation::{self, task, Operation, Plan},
    Queued,
};
use crate::native::{
    agent_tags,
    agents::{
        bind::{self, add_block_id, link_agent, Pickup},
        links::{agent_link_spans, configured_folder},
        note::{parse_note, retarget},
        ownership::MachineRouting,
        refuse,
        requests::{self, intent_digest, task_lane, DIGEST_LEN},
    },
    conflict_journal::ChangeRecord,
    conflicts::{note_name, Evidence},
    idea_notes::home_on_disk,
    note_tasks::{
        self, sase_blocks::SaseBlock, BlockIdLookup, NoteTask, NoteTaskScan,
    },
    sase_opener::{machine_slug, AUTO_MACHINE},
    vault_block_merge::{self, BlockUnit, Excerpt},
    vault_links::NoteIndex,
    vault_rewrite,
};

/// Which one is meant of the tasks in a note that have no ID and ask for the
/// same, down to the letter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::native) struct Twin {
    /// Counts from zero.
    pub(in crate::native) occurrence: usize,
    /// How many there are. With one more or less, nobody can say which is
    /// which.
    pub(in crate::native) of: usize,
}

impl Twin {
    /// What sets `task` apart from others like it.
    pub(in crate::native) fn of(
        contents: &str,
        scan: &NoteTaskScan,
        task: &NoteTask,
        digest: &str,
    ) -> Option<Self> {
        let same = alike(contents, scan, digest);
        let occurrence = same
            .iter()
            .position(|other| other.line_index == task.line_index)?;
        Some(Self {
            occurrence,
            of: same.len(),
        })
    }
}

/// Tasks without an ID that ask for this, in the order of the note.
fn alike<'s>(
    contents: &str,
    scan: &'s NoteTaskScan,
    digest: &str,
) -> Vec<&'s NoteTask> {
    scan.tasks()
        .iter()
        .filter(|task| {
            task.block_id.is_none()
                && intent_digest(contents, task, configured_folder(), scan)
                    == digest
        })
        .collect()
}

/// Give a task the block ID in the target of the change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::native) struct AnchorTask {
    pub(in crate::native) before: String,
    pub(in crate::native) after: String,
    pub(in crate::native) intent_digest: String,
    pub(in crate::native) twin: Twin,
}

/// The version of a claim that is held when its task asks for something else
/// by the time it arrives.
pub(super) const ASKS_ABOUT_EDITS: u64 = 1;
/// The version that goes onto the task whatever it asks for by then.
pub(in crate::native) const TAKES_EDITS: u64 = 2;

/// Link an agent on a task's line in place of the request, raise the lane,
/// and log the pickup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::native) struct ClaimTask {
    /// The `v` of the operation. All versions have the same fields.
    #[serde(skip)]
    pub(in crate::native) version: u64,
    pub(in crate::native) before: String,
    pub(in crate::native) after: String,
    pub(in crate::native) intent_digest: String,
    /// The generation. One request claims one task, once.
    pub(in crate::native) request: String,
    pub(in crate::native) bead: String,
    /// The note the server has written about the agent.
    pub(in crate::native) agent_note: String,
    pub(in crate::native) link: String,
    /// The agent notes the line linked, without `.md`. Their links go.
    pub(in crate::native) replaces: Vec<String>,
    pub(in crate::native) pickup: Pickup,
}

/// Show `row` as the only refusal row of a task, or none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::native) struct RefuseTask {
    pub(in crate::native) before: String,
    pub(in crate::native) after: String,
    pub(in crate::native) intent_digest: String,
    /// For a task without an ID.
    pub(in crate::native) twin: Option<Twin>,
    /// What follows the marker.
    pub(in crate::native) row: Option<String>,
}

/// Write the machine that Bob picked where a task's `sase` block says
/// `@auto`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::native) struct PlaceTask {
    pub(in crate::native) before: String,
    pub(in crate::native) after: String,
    /// Before the pick. The name makes it another one.
    pub(in crate::native) intent_digest: String,
    pub(in crate::native) machine: String,
}

/// What a request asked for when a dispatch change was queued.
pub(super) fn asked(operation: &Operation) -> Option<&str> {
    match operation {
        Operation::EditTask(_) | Operation::InsertReading(_) => None,
        Operation::AnchorTask(anchor) => Some(&anchor.intent_digest),
        Operation::ClaimTask(claim) => Some(&claim.intent_digest),
        Operation::RefuseTask(refuse) => Some(&refuse.intent_digest),
        Operation::PlaceTask(place) => Some(&place.intent_digest),
    }
}

/// Whether the change keeps every edit made to its task since.
pub(in crate::native) fn takes_edits(change: &Queued) -> bool {
    match operation::known(change) {
        Some(Operation::ClaimTask(claim)) => claim.version >= TAKES_EDITS,
        Some(Operation::PlaceTask(_)) => true,
        _ => false,
    }
}

pub(super) fn asked_by(change: &Queued) -> Option<String> {
    asked(&operation::known(change)?).map(str::to_string)
}

/// Which of several equal tasks a change is about, when it has to count them.
fn counted(operation: &Operation) -> Option<Twin> {
    match operation {
        Operation::AnchorTask(anchor) => Some(anchor.twin),
        Operation::RefuseTask(refuse) => refuse.twin,
        Operation::EditTask(_)
        | Operation::ClaimTask(_)
        | Operation::PlaceTask(_)
        | Operation::InsertReading(_) => None,
    }
}

/// Whether both changes count the same equal tasks. The second only finds
/// its own once the first is made, because an ID takes a task off the count.
pub(super) fn are_alike(first: &Queued, second: &Operation) -> bool {
    let first = operation::known(first);
    first.is_some_and(|first| {
        counted(&first).is_some()
            && counted(second).is_some()
            && asked(&first) == asked(second)
    })
}

fn is_line(text: &str) -> bool {
    !text.trim().is_empty() && !text.contains(['\n', '\r'])
}

/// What is wrong with a dispatch change, whatever the notes say. The path and
/// the block ID are known to be fine.
pub(super) fn problem(
    vault: &Path,
    change: &Queued,
    operation: &Operation,
) -> Option<String> {
    let digest = asked(operation)?;
    if digest.len() != DIGEST_LEN
        || !digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Some("it does not say what the task asks for".to_string());
    }
    let has_id = change.target.block.is_some();
    match operation {
        Operation::EditTask(_) | Operation::InsertReading(_) => None,
        Operation::AnchorTask(_) if !has_id => {
            Some("it names no block ID".to_string())
        }
        Operation::AnchorTask(_) => None,
        Operation::RefuseTask(refuse) => {
            if has_id == refuse.twin.is_some() {
                Some("it does not say which task it is about".to_string())
            } else if refuse.row.as_deref().is_some_and(|row| !is_line(row)) {
                Some("its refusal is not one line".to_string())
            } else {
                None
            }
        }
        Operation::ClaimTask(_) | Operation::PlaceTask(_) if !has_id => {
            Some("it names no task".to_string())
        }
        Operation::PlaceTask(place) => {
            let name = place.machine.as_str();
            (name == AUTO_MACHINE
                || machine_slug(name).as_deref() != Some(name))
            .then(|| format!("{name:?} is not a machine"))
        }
        Operation::ClaimTask(claim) => {
            let folder = configured_folder();
            let note = claim.agent_note.as_str();
            let is_agent_note = note.starts_with(&format!("{folder}/"))
                && note.ends_with(".md")
                && vault_rewrite::check_path(vault, note).is_ok();
            let spans = agent_link_spans(&claim.link, folder);
            let is_link = matches!(
                spans.as_slice(),
                [span] if (span.start, span.end) == (0, claim.link.len())
                    && format!("{}.md", span.note_path()) == note
            );
            if !is_agent_note || !is_link {
                Some(format!("{note:?} is not an agent note"))
            } else if !is_line(&claim.request)
                || !is_line(&claim.pickup.entry)
                || NaiveDateTime::parse_from_str(
                    &claim.pickup.stamp,
                    "%Y-%m-%d %H:%M",
                )
                .is_err()
            {
                Some("it does not say who picked the task up".to_string())
            } else {
                None
            }
        }
    }
}

/// The task a change is about, in a note as it is now.
struct Found<'s> {
    path: String,
    text: &'s str,
    scan: &'s NoteTaskScan,
    task: &'s NoteTask,
}

impl Found<'_> {
    fn line(&self) -> &str {
        self.text
            .lines()
            .nth(self.task.line_index)
            .unwrap_or_default()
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
    operation: &Operation,
) -> Plan {
    let path = match operation {
        // The ID is not in the notes yet, and where else the task may have
        // gone is anybody's guess.
        Operation::AnchorTask(_) => record.path.clone(),
        _ if record.block_id.is_none() => record.path.clone(),
        _ => match operation::find(evidence, record) {
            Ok((path, _)) => path,
            Err(plan) => return plan,
        },
    };
    let text = match text_of(evidence, &path) {
        Ok(text) => text,
        Err(plan) => return plan,
    };
    let scan = note_tasks::scan(&text, evidence.settings());
    let made = match operation {
        Operation::AnchorTask(anchor) => {
            anchored(evidence, change, anchor, &path, &text, &scan)
        }
        Operation::ClaimTask(claim) => {
            claimed(vault, evidence, change, claim, &path, &text, &scan)
        }
        Operation::RefuseTask(refuse) => {
            refused(evidence, change, refuse, &path, &text, &scan)
        }
        Operation::PlaceTask(place) => {
            placed(evidence, change, place, &path, &text, &scan)
        }
        Operation::EditTask(_) | Operation::InsertReading(_) => {
            return Plan::Newer;
        }
    };
    match made {
        Ok(plan) | Err(plan) => plan,
    }
}

fn text_of(evidence: &Evidence<'_>, path: &str) -> Step<String> {
    let name = note_name(path);
    match evidence.note(path) {
        None => hold(format!("{name} no longer exists.")),
        Some(note) => match note.text.clone() {
            Some(text) => Ok(text),
            None => hold(format!("{name} is not readable text.")),
        },
    }
}

fn anchored(
    evidence: &Evidence<'_>,
    change: &Queued,
    anchor: &AnchorTask,
    path: &str,
    text: &str,
    scan: &NoteTaskScan,
) -> Step<Plan> {
    let id = change.target.block.as_deref().unwrap_or_default();
    match scan.by_block_id(id) {
        BlockIdLookup::Missing => {}
        BlockIdLookup::Found(task)
            if intent_digest(text, task, configured_folder(), scan)
                == anchor.intent_digest =>
        {
            return Ok(Plan::Done {
                path: path.to_string(),
            });
        }
        _ => {
            return hold(format!(
                "^{id} is taken by something else in {}.",
                note_name(path)
            ));
        }
    }
    let found = Found {
        path: path.to_string(),
        text,
        scan,
        task: twin(
            change,
            path,
            text,
            scan,
            &anchor.intent_digest,
            anchor.twin,
        )?,
    };
    check_owner(change, &found)?;
    let after = add_block_id(text, found.task.line_index, id);
    made(evidence, &found, after, Vec::new(), Touches::Id)
}

fn refused(
    evidence: &Evidence<'_>,
    change: &Queued,
    wanted: &RefuseTask,
    path: &str,
    text: &str,
    scan: &NoteTaskScan,
) -> Step<Plan> {
    let digest = wanted.intent_digest.as_str();
    let task = match wanted.twin {
        Some(which) => twin(change, path, text, scan, digest, which)?,
        None => by_id(change, path, scan)?,
    };
    let found = Found {
        path: path.to_string(),
        text,
        scan,
        task,
    };
    check_open(change, &found)?;
    check_owner(change, &found)?;
    check_intent(change, &found, digest)?;
    let after = refuse::show_row(
        text,
        task,
        evidence.settings(),
        wanted.row.as_deref(),
    );
    made(evidence, &found, after, Vec::new(), Touches::Rows)
}

/// A name in the block is the answer, whoever wrote it. That may be somebody
/// who knew better than the pick.
fn placed(
    evidence: &Evidence<'_>,
    change: &Queued,
    wanted: &PlaceTask,
    path: &str,
    text: &str,
    scan: &NoteTaskScan,
) -> Step<Plan> {
    let found = Found {
        path: path.to_string(),
        text,
        scan,
        task: by_id(change, path, scan)?,
    };
    let line = found.task.line_index;
    if names_machine(scan.sase_block(line)) {
        return Ok(Plan::Done {
            path: path.to_string(),
        });
    }
    check_open(change, &found)?;
    let Some(after) = scan.place_machine(text, line, &wanted.machine) else {
        return hold(format!(
            "The task no longer said @auto when {}'s change arrived.",
            change.host
        ));
    };
    check_owner(change, &found)?;
    let touches = Touches::Machine(&wanted.machine);
    made(evidence, &found, after, Vec::new(), touches)
}

fn names_machine(block: &SaseBlock) -> bool {
    block.machine().is_some_and(|name| name != AUTO_MACHINE)
}

/// Whether the task of a pick names a machine, whatever else was edited in it
/// before or since.
pub(super) fn is_placed(
    evidence: &Evidence<'_>,
    record: &ChangeRecord,
) -> bool {
    operation::find(evidence, record).is_ok_and(|(_, block)| {
        let text = &block.excerpt.text;
        let scan = note_tasks::scan(text, evidence.settings());
        scan.tasks()
            .first()
            .is_some_and(|task| names_machine(scan.sase_block(task.line_index)))
    })
}

fn claimed(
    vault: &Path,
    evidence: &Evidence<'_>,
    change: &Queued,
    claim: &ClaimTask,
    path: &str,
    text: &str,
    scan: &NoteTaskScan,
) -> Step<Plan> {
    let found = Found {
        path: path.to_string(),
        text,
        scan,
        task: by_id(change, path, scan)?,
    };
    let folder = configured_folder();
    let linked = agent_link_spans(found.line(), folder)
        .iter()
        .map(|span| span.note_path().to_string())
        .collect::<Vec<_>>();
    let is_linked = linked
        .iter()
        .any(|note| format!("{note}.md") == claim.agent_note);
    // The agent may be long done, and the task with it.
    if is_linked && path == change.target.path {
        return Ok(Plan::Done {
            path: path.to_string(),
        });
    }
    if !is_linked {
        check_open(change, &found)?;
        check_owner(change, &found)?;
        if claim.version < TAKES_EDITS {
            check_intent(change, &found, &claim.intent_digest)?;
        }
        if linked != claim.replaces {
            return hold(format!(
                "The task got another agent before {}'s change arrived.",
                change.host
            ));
        }
    }
    let agent_text = text_of(evidence, &claim.agent_note)?;
    let names_request = parse_note(&agent_text).is_ok_and(|parsed| {
        parsed.note.facts.request.as_deref() == Some(claim.request.as_str())
    });
    if !names_request {
        return hold(format!(
            "{} is no longer about this request.",
            note_name(&claim.agent_note)
        ));
    }
    let repointed = if path == change.target.path {
        None
    } else {
        repoint(vault, &found, &claim.agent_note, &agent_text)?
    };
    let also = repointed
        .into_iter()
        .map(|text| (claim.agent_note.clone(), text.into_bytes()))
        .collect();
    let after = if is_linked {
        text.to_string()
    } else {
        link_agent(text, found.task, folder, &claim.link, None, &claim.pickup)
            .contents
    };
    made(evidence, &found, after, also, Touches::Rows)
}

/// Whether the task of a claim has the link and the pickup, whatever else was
/// edited in it before or since.
pub(super) fn is_claimed(
    evidence: &Evidence<'_>,
    record: &ChangeRecord,
    claim: &ClaimTask,
) -> bool {
    let Ok((_, block)) = operation::find(evidence, record) else {
        return false;
    };
    let mut lines = block.excerpt.text.lines();
    let line = lines.next().unwrap_or_default();
    let is_linked = agent_link_spans(line, configured_folder())
        .iter()
        .any(|span| format!("{}.md", span.note_path()) == claim.agent_note);
    is_linked && lines.any(|line| claim.pickup.is_on(line))
}

/// The agent note with its links to the note its task has moved to.
fn repoint(
    vault: &Path,
    found: &Found<'_>,
    agent_note: &str,
    agent_text: &str,
) -> Step<Option<String>> {
    let notes = requests::live_notes(vault)
        .map_err(|error| Plan::Blocked(error.message))?;
    let index =
        NoteIndex::from_paths(notes.iter().map(|path| {
            path.strip_prefix(vault).unwrap_or(path).to_path_buf()
        }));
    let path = Path::new(&found.path);
    let target = bind::link_target(path, &index);
    let text = fs::read_to_string(vault.join(path)).unwrap_or_default();
    let home = home_on_disk(vault, path, &text);
    let parent = bind::link_target(&home, &index);
    let id = found.task.block_id.as_deref().unwrap_or_default();
    retarget(
        agent_text,
        &format!("[[{parent}]]"),
        &format!("[[{target}#^{id}]]"),
    )
    .map_err(|damage| {
        Plan::Hold(format!(
            "{} is damaged: {}.",
            note_name(agent_note),
            damage.reason
        ))
    })
}

fn by_id<'s>(
    change: &Queued,
    path: &str,
    scan: &'s NoteTaskScan,
) -> Step<&'s NoteTask> {
    let id = change.target.block.as_deref().unwrap_or_default();
    let name = note_name(path);
    match scan.by_block_id(id) {
        BlockIdLookup::Found(task) => Ok(task),
        BlockIdLookup::NotATask { .. } => {
            hold(format!("^{id} in {name} is not a task."))
        }
        BlockIdLookup::Duplicate(count) => {
            hold(format!("{count} blocks in {name} have the ID ^{id}."))
        }
        BlockIdLookup::Missing => {
            hold(format!("The task is no longer in {name}."))
        }
    }
}

fn twin<'s>(
    change: &Queued,
    path: &str,
    text: &str,
    scan: &'s NoteTaskScan,
    digest: &str,
    which: Twin,
) -> Step<&'s NoteTask> {
    let name = note_name(path);
    let same = alike(text, scan, digest);
    if same.is_empty() {
        return hold(format!(
            "The task in {name} was changed, closed or moved before {}'s change arrived.",
            change.host
        ));
    }
    match same.get(which.occurrence) {
        Some(task) if same.len() == which.of => Ok(task),
        _ => hold(format!(
            "{name} has {} such tasks where {} had {}, so Bob cannot tell which one is meant.",
            same.len(),
            change.host,
            which.of
        )),
    }
}

fn check_open(change: &Queued, found: &Found<'_>) -> Step<()> {
    let lane = task_lane(found.task);
    if !lane.is_closed() {
        return Ok(());
    }
    hold(format!(
        "The task was {} before {}'s change arrived.",
        match lane {
            requests::Lane::Cancelled => "cancelled",
            _ => "completed",
        },
        change.host
    ))
}

/// The machine that queued a change has to be the one the request belongs to
/// now. Which one that is comes from the task and from this machine's config,
/// and so does the name of the machine that queued it: a change only has its
/// hostname.
fn check_owner(change: &Queued, found: &Found<'_>) -> Step<()> {
    let routing =
        MachineRouting::load().map_err(|error| Plan::Blocked(error.message))?;
    let owner = routing
        .owner_of(found.scan.sase_block(found.task.line_index))
        .map_err(Plan::Blocked)?;
    if owner == routing.name_of(&change.host) {
        return Ok(());
    }
    hold(format!(
        "The request went to {owner} before {}'s change arrived.",
        change.host
    ))
}

fn check_intent(change: &Queued, found: &Found<'_>, digest: &str) -> Step<()> {
    let now =
        intent_digest(found.text, found.task, configured_folder(), found.scan);
    if now == digest {
        return Ok(());
    }
    hold(format!(
        "The task was edited before {}'s change arrived.",
        change.host
    ))
}

/// What a change may do around the `sase` block of its task. Every other block
/// stays as it is, and so does this one, but for a picked machine.
enum Touches<'a> {
    /// The task line and the rows under it.
    Rows,
    /// The line gets its block ID.
    Id,
    /// This name takes the place of `@auto`.
    Machine(&'a str),
}

fn made(
    evidence: &Evidence<'_>,
    found: &Found<'_>,
    after: String,
    mut files: Vec<(String, Vec<u8>)>,
    touches: Touches<'_>,
) -> Step<Plan> {
    let line = found.task.line_index;
    if after != found.text {
        let settings = evidence.settings();
        match touches {
            Touches::Machine(machine) => {
                agent_tags::check_sase_block_preservation_with_machine(
                    found.text, &after, line, machine, settings,
                )
            }
            Touches::Rows | Touches::Id => {
                agent_tags::check_sase_block_preservation_with_anchor(
                    found.text,
                    &after,
                    matches!(touches, Touches::Id).then_some(line),
                    settings,
                )
            }
        }
        .map_err(Plan::Hold)?;
        files.insert(0, (found.path.clone(), after.clone().into_bytes()));
    }
    if files.is_empty() {
        return Ok(Plan::Done {
            path: found.path.clone(),
        });
    }
    Ok(Plan::Make {
        path: found.path.clone(),
        block: task_at(&after, line, evidence.settings())
            .map(|task| task.text)
            .unwrap_or_default(),
        files,
        lines: (Some(line), line),
        reads: Vec::new(),
    })
}

/// The task on this zero-based line, with everything under it.
pub(in crate::native) fn task_at(
    text: &str,
    line: usize,
    settings: &note_tasks::NoteTaskSettings,
) -> Option<Excerpt> {
    vault_block_merge::blocks(text, settings)
        .into_iter()
        .find(|block| {
            block.unit == BlockUnit::Task && block.excerpt.line == line + 1
        })
        .map(|block| block.excerpt)
}

/// Whether both versions of the task are one task each, with the ID it has
/// before and after the change.
pub(super) fn is_one_task(
    operation: &Operation,
    id: Option<&str>,
    settings: &note_tasks::NoteTaskSettings,
) -> bool {
    let (before, after) = operation.versions();
    let id_before = match operation {
        Operation::AnchorTask(_) => None,
        _ => id,
    };
    before.is_none_or(|before| task(before, id_before, settings).is_some())
        && task(after, id, settings).is_some()
}

#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod tests;
