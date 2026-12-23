//! What a person has to know about the queue: who makes the changes, what is
//! still on its way, and what to do when nothing moves.

use std::{collections::BTreeMap, path::Path};

use chrono::{DateTime, FixedOffset, TimeDelta};
use serde::{Deserialize, Serialize};

use super::{
    delivery, event::Enrolled, installation, operation, Applier, Queue, Queued,
    State,
};
use crate::native::{
    config,
    ob::{self, ChildEnv},
    pref_journal::NOTE_QUEUE,
};

/// How long the enrolled machine may take over a change it has seen.
const SLOW: TimeDelta = TimeDelta::minutes(30);
/// How long it may be asleep before anybody is told.
const ASLEEP: TimeDelta = TimeDelta::hours(24);

/// What keeps this machine from making changes, and since when. It stays in
/// the status record of the machine until a sync gets through all of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::native) struct Trouble {
    pub(in crate::native) message: String,
    pub(in crate::native) since: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::native) enum Enrollment {
    /// No machine is enrolled. Every machine writes notes directly.
    None,
    /// This machine is, but its enrollment has not been to the remote yet.
    Publishing,
    Active,
    /// Several machines are, so none of them makes changes.
    Competing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(in crate::native) struct Machine {
    pub(in crate::native) host: String,
    pub(in crate::native) installation: String,
    pub(in crate::native) enrolled_at: String,
    /// The types of change it can make, each with its versions.
    pub(in crate::native) operations: BTreeMap<String, Vec<u64>>,
    pub(in crate::native) is_this_machine: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::native) enum Stage {
    /// The next sync of the enrolled machine makes it.
    Queued,
    /// It follows a change that is not in its note yet.
    Waiting,
    /// It needs an answer in `bob conflicts`.
    Held,
    /// The enrolled machine needs a newer Bob for it.
    Unsupported,
}

/// A change that is not in its note yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(in crate::native) struct Pending {
    pub(in crate::native) id: String,
    pub(in crate::native) host: String,
    pub(in crate::native) at: String,
    pub(in crate::native) path: String,
    pub(in crate::native) block: Option<String>,
    pub(in crate::native) operation: String,
    pub(in crate::native) version: u64,
    pub(in crate::native) stage: Stage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(in crate::native) struct Overview {
    pub(in crate::native) enrollment: Enrollment,
    /// The enrolled machine, or all that compete.
    pub(in crate::native) machines: Vec<Machine>,
    pub(in crate::native) pending: usize,
    pub(in crate::native) held: usize,
    /// When the oldest pending change was queued, by its writer's clock.
    pub(in crate::native) oldest_at: Option<String>,
    pub(in crate::native) last_delivered_at: Option<String>,
    pub(in crate::native) last_error: Option<Trouble>,
    pub(in crate::native) changes: Vec<Pending>,
    /// What is wrong, each with what to do about it.
    pub(in crate::native) warnings: Vec<String>,
}

fn time(text: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(text).ok()
}

fn stage(applier: &Applier<'_>, change: &Queued, state: &State) -> Stage {
    let (kind, version) = operation::kind(&change.operation);
    match state {
        State::Held => Stage::Held,
        State::Waiting(_) => Stage::Waiting,
        _ => match applier {
            Applier::One(machine) if !machine.can_make(kind, version) => {
                Stage::Unsupported
            }
            _ => Stage::Queued,
        },
    }
}

pub(in crate::native) fn read(
    vault: &Path,
    child_env: &ChildEnv,
    trouble: Option<&Trouble>,
    now: DateTime<FixedOffset>,
) -> Result<Overview, String> {
    let queue = Queue::read(vault)
        .map_err(|error| format!("cannot read the note queue: {error}"))?;
    let own = installation::read(vault).map_err(|error| {
        format!("cannot tell whether this machine is enrolled: {error}")
    })?;
    let applier = queue.streams.applier();
    let machine = |enrolled: &Enrolled| Machine {
        host: enrolled.host.clone(),
        installation: enrolled.installation.clone(),
        enrolled_at: enrolled.ts.clone(),
        operations: enrolled.operations.clone(),
        is_this_machine: own.as_ref() == Some(&enrolled.installation),
    };
    let (enrollment, machines) = match &applier {
        Applier::Nobody => (Enrollment::None, Vec::new()),
        Applier::One(enrolled) => {
            let machine = machine(enrolled);
            let state = if machine.is_this_machine
                && !delivery::is_published(vault, child_env, enrolled)?
            {
                Enrollment::Publishing
            } else {
                Enrollment::Active
            };
            (state, vec![machine])
        }
        Applier::Rivals(rivals) => (
            Enrollment::Competing,
            rivals.iter().map(|rival| machine(rival)).collect(),
        ),
    };
    let mut changes = queue
        .pending()
        .into_iter()
        .map(|(change, state)| {
            let (kind, version) = operation::kind(&change.operation);
            Pending {
                id: change.event.clone(),
                host: change.host.clone(),
                at: change.ts.clone(),
                path: change.target.path.clone(),
                block: change.target.block.clone(),
                operation: kind.to_string(),
                version,
                stage: stage(&applier, change, &state),
            }
        })
        .collect::<Vec<_>>();
    changes.sort_by_key(|change| time(&change.at));
    let mut overview = Overview {
        enrollment,
        machines,
        pending: changes.len(),
        held: changes
            .iter()
            .filter(|change| change.stage == Stage::Held)
            .count(),
        oldest_at: changes.first().map(|change| change.at.clone()),
        last_delivered_at: queue
            .streams
            .delivered
            .iter()
            .max_by_key(|delivered| time(&delivered.ts))
            .map(|delivered| delivered.ts.clone()),
        last_error: trouble.cloned(),
        changes,
        warnings: Vec::new(),
    };
    let mut warnings = problems(&overview);
    warnings.extend(asleep(vault, child_env, &overview, now));
    if let (Enrollment::Active | Enrollment::Publishing, [machine]) =
        (overview.enrollment, overview.machines.as_slice())
        && config::load_notes_config(&config::config_path())
            .is_ok_and(|notes| notes.servers.contains(&machine.host))
    {
        warnings.push(format!(
            "{0} is enrolled to make changes but notes.servers lists it as a server; take {0} off that list",
            machine.host
        ));
    }
    warnings.extend(queue.streams.warnings);
    overview.warnings = warnings;
    Ok(overview)
}

fn counted(count: usize) -> String {
    match count {
        1 => "1 change".to_string(),
        _ => format!("{count} changes"),
    }
}

/// What is wrong whatever the time is.
fn problems(overview: &Overview) -> Vec<String> {
    let mut problems = Vec::new();
    let on = |stage: Stage| {
        overview
            .changes
            .iter()
            .filter(|change| change.stage == stage)
            .collect::<Vec<_>>()
    };
    match overview.enrollment {
        Enrollment::None if !on(Stage::Queued).is_empty() => {
            problems.push(format!(
                "no machine is enrolled to make {}; run bob vault-sync enroll on the Mac",
                counted(on(Stage::Queued).len())
            ));
        }
        Enrollment::Competing => {
            let hosts = overview
                .machines
                .iter()
                .map(|machine| machine.host.as_str())
                .collect::<Vec<_>>()
                .join(" and ");
            problems.push(format!(
                "{hosts} are enrolled at the same time, so none of them makes queued changes; run bob vault-sync enroll --replace on the one that should"
            ));
        }
        _ => {}
    }
    let unsupported = on(Stage::Unsupported);
    if let (Some(first), [machine]) =
        (unsupported.first(), overview.machines.as_slice())
    {
        problems.push(format!(
            "Bob on {} is too old for {} ({} version {}); update it there",
            machine.host,
            counted(unsupported.len()),
            first.operation,
            first.version
        ));
    }
    problems
}

/// Whether the enrolled machine has stopped making changes, as far as another
/// machine can tell. This one knows from its own errors.
fn asleep(
    vault: &Path,
    child_env: &ChildEnv,
    overview: &Overview,
    now: DateTime<FixedOffset>,
) -> Option<String> {
    let [machine] = overview.machines.as_slice() else {
        return None;
    };
    let mut queued = overview
        .changes
        .iter()
        .filter(|change| change.stage == Stage::Queued)
        .filter_map(|change| Some((change, now - time(&change.at)?)));
    let (oldest, age) = queued.next()?;
    if machine.is_this_machine || age < SLOW {
        return None;
    }
    // Clocks differ, so what counts is that a sync from there has the change
    // and yet did not make it.
    if has_seen(vault, child_env, &machine.host, oldest) {
        return Some(format!(
            "{0} has synced since {1} queued a change to {2}, but did not make it; run bob vault-sync status on {0}, and update Bob there if it says nothing about the note queue",
            machine.host,
            oldest.host,
            crate::native::conflicts::note_name(&oldest.path),
        ));
    }
    (age >= ASLEEP).then(|| {
        format!(
            "{} has not picked up a change that {} queued {} ago; wake it, or run bob vault-sync there",
            machine.host,
            oldest.host,
            match age.num_days() {
                1 => "a day".to_string(),
                days => format!("{days} days"),
            }
        )
    })
}

/// Whether the last commit a sync made on `host` has this change in it.
fn has_seen(
    vault: &Path,
    child_env: &ChildEnv,
    host: &str,
    change: &Pending,
) -> bool {
    let git = |args: &[&str]| {
        ob::git_command(vault, child_env)
            .args(args)
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| output.stdout)
    };
    let subject = format!("--grep=vault({host}): ");
    let last = git(&["log", "-1", "--format=%H", "-F", &subject, "HEAD"])
        .and_then(|sha| String::from_utf8(sha).ok())
        .unwrap_or_default();
    let last = last.trim();
    if last.is_empty() {
        return false;
    }
    let stream = format!("{last}:{}/{}.jsonl", NOTE_QUEUE.dir, change.host);
    git(&["cat-file", "blob", &stream]).is_some_and(|stream| {
        String::from_utf8_lossy(&stream).contains(&change.id)
    })
}

/// What the enrolled machine itself has to bring up, with a key that stays
/// the same while nothing changes.
pub(in crate::native) fn stall(
    overview: &Overview,
    now: DateTime<FixedOffset>,
) -> Option<(&'static str, String)> {
    if !overview
        .machines
        .iter()
        .any(|machine| machine.is_this_machine)
    {
        return None;
    }
    if let Some(problem) = problems(overview).into_iter().next() {
        let key = match overview.enrollment {
            Enrollment::Competing => "note-queue-competing",
            _ => "note-queue-unsupported",
        };
        return Some((key, problem));
    }
    let trouble = overview.last_error.as_ref()?;
    let is_old = time(&trouble.since).is_none_or(|since| now - since >= SLOW);
    is_old.then(|| ("note-queue-error", trouble.message.clone()))
}
