//! Making queued changes, inside a vault sync that holds `bob_sync.lock`.
//!
//! [`drain`] runs after every merge with the remote and before every push.
//! Each change lands in one commit with the line that says so, so a crash
//! leaves both or neither, and a second try finds the change in the note.
//! Nothing here takes a lock, syncs, or stops the cycle.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use super::{
    dispatch,
    event::{Delivered, Enrolled},
    installation,
    operation::{self, Operation, Plan},
    reading, Applier, Queue, Queued, State, Streams,
};
use crate::native::{
    config,
    conflict_journal::{self, Reply},
    conflicts::{self, note_name, Change, Evidence},
    lane_facts::check_reads,
    ob::{self, ChildEnv},
    pref_journal::{Namespace, CONFLICTS, NOTE_QUEUE},
    vault_rewrite::{self, FileChange},
};

const UPSTREAM: &str = "refs/remotes/origin/master";

/// Who writes, and when.
#[derive(Debug, Clone, Copy)]
pub(in crate::native) struct Writer<'a> {
    pub(in crate::native) vault: &'a Path,
    pub(in crate::native) child_env: &'a ChildEnv,
    pub(in crate::native) host: &'a str,
    pub(in crate::native) ts: &'a str,
}

/// What one drain did.
#[derive(Debug, Default)]
pub(in crate::native) struct Drained {
    /// Sentences for the log.
    pub(in crate::native) made: Vec<String>,
    /// Sentences for a person: changes that need an answer now.
    pub(in crate::native) held: Vec<String>,
    /// Changes that are still queued and are tried again by the next sync.
    pub(in crate::native) failed: Vec<String>,
    pub(in crate::native) files_committed: usize,
}

/// The enrollment this machine has to write so that the others know what it
/// is and can do. Only a machine somebody enrolled has an ID, and it does not
/// speak up once another one has taken over.
pub(super) fn enrollment(
    streams: &Streams,
    installation: &str,
    host: &str,
    ts: &str,
) -> Option<Enrolled> {
    let operations = operation::supported();
    let after = match streams.applier() {
        Applier::Nobody => Vec::new(),
        Applier::One(known) if known.installation != installation => {
            return None;
        }
        Applier::One(known)
            if known.host == host && known.operations == operations =>
        {
            return None;
        }
        Applier::One(_) => heads(streams),
        Applier::Rivals(_) => return None,
    };
    Some(Enrolled::new(installation, after, operations, host, ts))
}

pub(super) fn heads(streams: &Streams) -> Vec<String> {
    streams
        .standing()
        .iter()
        .map(|enrolled| enrolled.event.clone())
        .collect()
}

/// Bring this machine's enrollment up to date, for this cycle to commit and
/// push. Returns whether it wrote one.
pub(in crate::native) fn publish(writer: Writer<'_>) -> Result<bool, String> {
    let Writer {
        vault, host, ts, ..
    } = writer;
    let Some(installation) = own_installation(vault)? else {
        return Ok(false);
    };
    let streams = read_streams(vault)?;
    let Some(enrolled) = enrollment(&streams, &installation, host, ts) else {
        return Ok(false);
    };
    conflict_journal::append_to(vault, NOTE_QUEUE, host, &[enrolled])
        .map_err(|error| format!("cannot write the note queue: {error}"))?;
    Ok(true)
}

fn own_installation(vault: &Path) -> Result<Option<String>, String> {
    installation::read(vault).map_err(|error| {
        format!("cannot tell whether this machine is enrolled: {error}")
    })
}

/// Make this machine the one that makes queued changes, as somebody asked
/// for. Returns `None` when it is already. The caller holds the lock and has
/// recovered an interrupted write.
pub(in crate::native) fn enroll(
    writer: Writer<'_>,
    replace: bool,
) -> Result<Option<Enrolled>, String> {
    let Writer {
        vault, host, ts, ..
    } = writer;
    let servers = config::load_notes_config(&config::config_path())
        .map_err(|error| error.to_string())?
        .servers;
    if servers.iter().any(|server| server == host) {
        return Err(format!(
            "{host} is listed in notes.servers, so it queues changes for another machine to make; enroll that one, which should be the Mac"
        ));
    }
    let own = own_installation(vault)?;
    let streams = read_streams(vault)?;
    let named = |enrolled: &Enrolled| {
        format!("{} [{}]", enrolled.host, enrolled.installation)
    };
    match streams.applier() {
        Applier::One(known) if Some(&known.installation) == own.as_ref() => {
            return Ok(None);
        }
        Applier::One(known) if !replace => {
            return Err(format!(
                "{} has been enrolled since {}; pass --replace to have this machine take over",
                named(known),
                known.ts
            ));
        }
        Applier::Rivals(rivals) if !replace => {
            return Err(format!(
                "{} are enrolled at the same time; pass --replace on the one machine that should make the changes",
                rivals.into_iter().map(named).collect::<Vec<_>>().join(" and ")
            ));
        }
        _ => {}
    }
    let installation = installation::read_or_create(vault)
        .map_err(|error| format!("cannot give this machine an ID: {error}"))?;
    let enrolled = Enrolled::new(
        &installation,
        heads(&streams),
        operation::supported(),
        host,
        ts,
    );
    commit(
        writer,
        NOTE_QUEUE,
        std::slice::from_ref(&enrolled),
        Vec::new(),
        &format!("enroll {host}"),
    )?;
    Ok(Some(enrolled))
}

/// Whether somebody enrolled this machine, now or earlier.
pub(in crate::native) fn is_enrolled_here(vault: &Path) -> bool {
    !matches!(installation::read(vault), Ok(None))
}

fn read_streams(vault: &Path) -> Result<Streams, String> {
    Streams::read(vault)
        .map_err(|error| format!("cannot read the note queue: {error}"))
}

fn read_queue(vault: &Path) -> Result<Queue, String> {
    Queue::read(vault)
        .map_err(|error| format!("cannot read the note queue: {error}"))
}

/// The queue events the remote has, as of the last fetch or push.
fn upstream_events(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<BTreeSet<String>, String> {
    let failed = |error: String| {
        format!("cannot compare the note queue with the remote: {error}")
    };
    let known = ob::git_command(vault, child_env)
        .args(["rev-parse", "--verify", "--quiet", UPSTREAM])
        .output()
        .map_err(|error| failed(error.to_string()))?;
    if known.status.code() == Some(1) {
        // Nothing was ever pushed or fetched.
        return Ok(BTreeSet::new());
    }
    let output = ob::git_command(vault, child_env)
        .args(["grep", "-a", "-h", "-F", "--no-color"])
        .args(["--no-line-number", "--no-column", "-e", "\"event\""])
        .args([UPSTREAM, "--", NOTE_QUEUE.dir])
        .output()
        .map_err(|error| failed(error.to_string()))?;
    match output.status.code() {
        Some(0) => {}
        Some(1) => return Ok(BTreeSet::new()),
        _ => {
            return Err(failed(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
    }
    Ok(output
        .stdout
        .split(|byte| *byte == b'\n')
        .filter_map(|line| {
            serde_json::from_slice::<serde_json::Value>(line).ok()
        })
        .filter_map(|event| Some(event["event"].as_str()?.to_string()))
        .collect())
}

/// This machine's ID, if the changes are its to make: it is the one enrolled
/// machine, and its enrollment has been to the remote and back, so every
/// machine that syncs can know of it.
fn applier(
    vault: &Path,
    child_env: &ChildEnv,
    streams: &Streams,
) -> Result<Option<String>, String> {
    let Some(own) = own_installation(vault)? else {
        return Ok(None);
    };
    let Applier::One(enrolled) = streams.applier() else {
        return Ok(None);
    };
    if enrolled.installation != own {
        return Ok(None);
    }
    Ok(is_published(vault, child_env, enrolled)?.then_some(own))
}

pub(super) fn is_published(
    vault: &Path,
    child_env: &ChildEnv,
    enrolled: &Enrolled,
) -> Result<bool, String> {
    Ok(upstream_events(vault, child_env)?.contains(&enrolled.event))
}

/// Changes that nothing keeps from being made now.
fn ready(queue: &Queue) -> Vec<&Queued> {
    queue
        .changes()
        .into_iter()
        .filter(|(change, state)| {
            *state == State::Ready && operation::is_known(change)
        })
        .map(|(change, _)| change)
        .collect()
}

/// Whether a sync has something to do here although nothing else changed.
/// Costs one missing file on every machine that is not enrolled.
pub(in crate::native) fn needs_cycle(
    vault: &Path,
    child_env: &ChildEnv,
    host: &str,
) -> Result<bool, String> {
    let Some(own) = own_installation(vault)? else {
        return Ok(false);
    };
    let queue = read_queue(vault)?;
    if enrollment(&queue.streams, &own, host, "").is_some() {
        return Ok(true);
    }
    Ok(!ready(&queue).is_empty()
        && applier(vault, child_env, &queue.streams)?.is_some())
}

/// How many changes a sync would try to make now.
pub(in crate::native) fn would_make(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<usize, String> {
    if own_installation(vault)?.is_none() {
        return Ok(0);
    }
    let queue = read_queue(vault)?;
    Ok(match applier(vault, child_env, &queue.streams)? {
        Some(_) => ready(&queue).len(),
        None => 0,
    })
}

/// Make every queued change whose turn it is.
pub(in crate::native) fn drain(writer: Writer<'_>) -> Result<Drained, String> {
    let Writer {
        vault, child_env, ..
    } = writer;
    let mut drained = Drained::default();
    if own_installation(vault)?.is_none() {
        return Ok(drained);
    }
    let mut queue = read_queue(vault)?;
    if ready(&queue).is_empty() {
        return Ok(drained);
    }
    let Some(own) = applier(vault, child_env, &queue.streams)? else {
        return Ok(drained);
    };
    let settings = crate::native::note_tasks::read_settings(vault);
    let records = queue
        .pending()
        .into_iter()
        .map(|(change, _)| operation::record(vault, change, &settings))
        .collect::<Vec<_>>();
    let evidence = Evidence::gather(vault, child_env, records.iter());
    if let Some(warning) = evidence.warnings.first() {
        // A task that moved would look like one that is gone.
        return Err(warning.clone());
    }
    let mut tried = BTreeSet::new();
    loop {
        // A change that was made lets others go ahead.
        let next = ready(&queue)
            .into_iter()
            .find(|change| !tried.contains(&change.event))
            .cloned();
        let Some(change) = next else {
            break;
        };
        tried.insert(change.event.clone());
        let record = operation::record(vault, &change, &settings);
        let title = &record.title;
        let from = &change.host;
        let failure = |error: String| {
            format!("the change to \"{title}\" from {from} is still queued: {error}")
        };
        let plan = operation::plan(vault, &evidence, &change);
        let looked_at = match &plan {
            Plan::Make { path, files, .. } => {
                let files = files.iter().map(|(file, _)| file);
                files.chain([path]).collect::<BTreeSet<_>>()
            }
            Plan::Done { path } => BTreeSet::from([path]),
            _ => BTreeSet::from([&record.path]),
        };
        // An edit saved since this sync looked has to pass its guards first,
        // and may not be finished.
        if let Some(error) = looked_at
            .into_iter()
            .find_map(|path| check_committed(writer, path).err())
        {
            drained.failed.push(failure(error));
            continue;
        }
        let (path, files) = match plan {
            Plan::Newer => continue,
            Plan::Blocked(reason) => {
                drained.failed.push(failure(reason));
                continue;
            }
            Plan::Hold(reason) => {
                match hold(writer, &queue, &change) {
                    Ok(files) => {
                        drained.files_committed += files;
                        drained.held.push(format!(
                            "a change to \"{title}\" from {from} needs an answer; see bob conflicts: {reason}"
                        ));
                    }
                    Err(error) => drained.failed.push(failure(error)),
                }
                continue;
            }
            Plan::Done { path } => (path, Vec::new()),
            Plan::Make {
                path, files, reads, ..
            } => {
                if let Err(error) = check_reads(&reads) {
                    drained.failed.push(failure(error.message));
                    continue;
                }
                (path, files)
            }
        };
        let seen = queue
            .hold(&change.event)
            .map(|hold| hold.heads.clone())
            .unwrap_or_default();
        let delivered = Delivered::new(
            &change.event,
            &seen,
            &own,
            &path,
            writer.host,
            writer.ts,
        );
        let is_new = !files.is_empty();
        match deliver(writer, &evidence, &path, files, &delivered) {
            Ok(files) => {
                drained.files_committed += files;
                drained.made.push(format!(
                    "{} \"{title}\" in {}, from {from}",
                    if is_new { "changed" } else { "already had" },
                    note_name(&path)
                ));
                queue.streams.delivered.push(delivered);
            }
            Err(error) => drained.failed.push(failure(error)),
        }
    }
    Ok(drained)
}

fn deliver(
    writer: Writer<'_>,
    evidence: &Evidence<'_>,
    path: &str,
    files: Vec<(String, Vec<u8>)>,
    delivered: &Delivered,
) -> Result<usize, String> {
    let changes = files
        .iter()
        .map(|(path, after)| FileChange {
            path: path.clone(),
            before: evidence.note(path).map(|note| note.bytes.clone()),
            after: Some(after.clone()),
            force_add: false,
        })
        .collect();
    let verb = if files.is_empty() { "note" } else { "change" };
    let count = commit(
        writer,
        NOTE_QUEUE,
        std::slice::from_ref(delivered),
        changes,
        &format!("{verb} {} for {}", note_name(path), delivered.id),
    )?;
    for (path, after) in files {
        evidence.plan(&path, Some(after));
    }
    Ok(count)
}

/// Say in the conflict journal that a change needs an answer.
fn hold(
    writer: Writer<'_>,
    queue: &Queue,
    change: &Queued,
) -> Result<usize, String> {
    let message = format!("hold {} from {}", change.event, change.host);
    match queue.hold(&change.event) {
        // It was to be tried again, and cannot be made any better now.
        Some(known) => commit(
            writer,
            CONFLICTS,
            &[Reply::reopened(
                &known.opened.id,
                &known.heads,
                writer.host,
                writer.ts,
            )],
            Vec::new(),
            &message,
        ),
        None => {
            let settings =
                crate::native::note_tasks::read_settings(writer.vault);
            let record = operation::record(writer.vault, change, &settings);
            commit(
                writer,
                CONFLICTS,
                &[conflict_journal::held(record, writer.host, writer.ts)],
                Vec::new(),
                &message,
            )
        }
    }
}

/// Commit these events with the files they are about. Returns how many files
/// that were.
fn commit<T: serde::Serialize>(
    writer: Writer<'_>,
    namespace: Namespace,
    events: &[T],
    mut files: Vec<FileChange>,
    message: &str,
) -> Result<usize, String> {
    let mut lines = String::new();
    for event in events {
        lines.push_str(
            &serde_json::to_string(event).map_err(|error| error.to_string())?,
        );
        lines.push('\n');
    }
    let journal = format!("{}/{}.jsonl", namespace.dir, writer.host);
    files.push(
        FileChange::append(writer.vault, &journal, &lines)
            .map_err(|error| format!("{journal}: {error}"))?,
    );
    let count = files.len();
    vault_rewrite::commit_locked(
        writer.vault,
        writer.child_env,
        &format!("queue({}): {message}", writer.host),
        files,
    )
    .map_err(|failure| failure.message)?;
    Ok(count)
}

/// Refuse to go by a note that Git has not seen as it is.
fn check_committed(writer: Writer<'_>, path: &str) -> Result<(), String> {
    let failed =
        |error: String| format!("cannot compare {path} with Git: {error}");
    let output = ob::git_command(writer.vault, writer.child_env)
        .args(["--literal-pathspecs", "status", "--porcelain"])
        .args(["--untracked-files=all", "--", path])
        .output()
        .map_err(|error| failed(error.to_string()))?;
    if !output.status.success() {
        return Err(failed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    if output.stdout.is_empty() {
        Ok(())
    } else {
        Err(format!("{} was just edited", note_name(path)))
    }
}

/// A change that is in a note.
#[derive(Debug, Clone)]
pub(in crate::native) struct Made {
    change: Queued,
    /// The note it is in.
    path: String,
}

/// Changes this machine has made that the remote does not have yet. A merge
/// must not lose them.
pub(in crate::native) fn unpublished(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<Vec<Made>, String> {
    if own_installation(vault)?.is_none() {
        return Ok(Vec::new());
    }
    let queue = read_queue(vault)?;
    if queue.streams.delivered.is_empty() {
        return Ok(Vec::new());
    }
    let upstream = upstream_events(vault, child_env)?;
    let mine = queue
        .streams
        .delivered
        .iter()
        .filter(|delivered| !upstream.contains(&delivered.event))
        .map(|delivered| (delivered.id.as_str(), &delivered.path))
        .collect::<BTreeMap<_, _>>();
    let made = queue
        .streams
        .queued
        .iter()
        .filter(|change| queue.is_delivered(&change.event))
        .filter_map(|change| {
            Some(Made {
                path: (*mine.get(change.event.as_str())?).clone(),
                change: change.clone(),
            })
        })
        .collect::<Vec<_>>();
    // One that somebody has edited away since is not the merge's doing.
    Ok(split_by_effect(vault, child_env, made)?.0)
}

/// Open a conflict for each of these changes that a merge took out of its
/// note without saying so. Returns sentences for a person.
pub(in crate::native) fn keep(
    writer: Writer<'_>,
    made: Vec<Made>,
) -> Result<Vec<String>, String> {
    let lost = split_by_effect(writer.vault, writer.child_env, made)?.1;
    if lost.is_empty() {
        return Ok(Vec::new());
    }
    let queue = read_queue(writer.vault)?;
    let open = conflicts::read(writer.vault)
        .map_err(|error| format!("cannot read the conflicts: {error}"))?
        .changes;
    let mut said = Vec::new();
    for made in lost {
        if open.iter().any(|conflict| is_about(conflict, &made)) {
            continue;
        }
        hold(writer, &queue, &made.change)?;
        said.push(format!(
            "the change to {} from {} was lost in a merge and needs an answer; see bob conflicts",
            note_name(&made.path),
            made.change.host
        ));
    }
    Ok(said)
}

/// Whether a merge has set aside something about the same task or its whole
/// note. That conflict is where the change can be got back from.
fn is_about(conflict: &Change, made: &Made) -> bool {
    let record = &conflict.opened.record;
    conflict.state != conflicts::State::Answered
        && record.operation.is_none()
        && [&made.path, &made.change.target.path].contains(&&record.path)
        && (record.unit.is_none()
            || record.block_id == made.change.target.block)
}

/// The changes the notes have, and the ones they do not.
fn split_by_effect(
    vault: &Path,
    child_env: &ChildEnv,
    all: Vec<Made>,
) -> Result<(Vec<Made>, Vec<Made>), String> {
    if all.is_empty() {
        return Ok((all, Vec::new()));
    }
    let settings = crate::native::note_tasks::read_settings(vault);
    let records = all
        .iter()
        .map(|made| {
            let record = operation::record(vault, &made.change, &settings);
            (made.change.event.clone(), record)
        })
        .collect::<BTreeMap<_, _>>();
    let evidence = Evidence::gather(vault, child_env, records.values());
    if let Some(warning) = evidence.warnings.first() {
        return Err(warning.clone());
    }
    Ok(all.into_iter().partition(|made| {
        match operation::known(&made.change) {
            // It may have got another ID, or been there before.
            Some(Operation::InsertReading(insert)) => {
                reading::is_made(vault, &insert)
            }
            // It may have gone onto other words than its writer knew.
            Some(Operation::ClaimTask(claim)) => dispatch::is_claimed(
                &evidence,
                &records[&made.change.event],
                &claim,
            ),
            // The name may be one that somebody typed.
            Some(Operation::PlaceTask(_)) => {
                dispatch::is_placed(&evidence, &records[&made.change.event])
            }
            _ => evidence.is_settled(&records[&made.change.event]),
        }
    }))
}
