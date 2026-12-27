//! The one rule for an agent task's link in today's note: whether it goes
//! in, where, and what every surface says about it.
//!
//! Contract: `docs/agents.md` § Today links. The planner takes the notes as
//! text and returns the daily note as text. It reads and writes no files and
//! never edits a task, so `bob agents today`, capture, and the shared vectors
//! in `tests/fixtures/agent_today/` all get the same answer.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use chrono::NaiveDate;

use crate::native::{
    capture::line_spans,
    capture_dependency_tasks::has_prj_is_blocked_tag,
    capture_pomodoro_start::{prepare_session_scan, session_links_from_scan},
    capture_pomodoros::{self, PomodoroState},
    capture_task_toggle::{insert_subtree_into_entry, SubtreeInsert},
    gcal::sync::WaitingReason,
    snooze::{
        parse::{self, SnoozeRowKind},
        plan::{ledger_subtree, resolve_or_create_destination},
        state::TaskIdentity,
        when::format_hhmm,
    },
    style::Styler,
    vault_links::{LinkResolution, NoteIndex},
};

use super::requests::hold_inputs;

/// What the task itself allows, before anybody looks at today's note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Standing {
    /// No single task has this block ID.
    Missing,
    /// Done or cancelled.
    Closed,
    /// Held by its status, a date, a prerequisite, or its project.
    Blocked,
    Open,
}

impl Standing {
    /// Read a task line. `status` is its checkbox, with any custom done
    /// status given as `x`. `is_open` says whether a prerequisite's ID
    /// belongs to an open task.
    pub(crate) fn of(
        status: char,
        line: &str,
        block_id: &str,
        today: NaiveDate,
        mut is_open: impl FnMut(&str) -> bool,
    ) -> Self {
        if matches!(status, 'x' | 'X' | '-') {
            return Self::Closed;
        }
        let (depends_on, scheduled) = hold_inputs(line, Some(block_id));
        let is_held = status == '?'
            || has_prj_is_blocked_tag(line)
            || scheduled.is_some_and(|date| date > today)
            || depends_on.iter().any(|id| is_open(id));
        if is_held {
            Self::Blocked
        } else {
            Self::Open
        }
    }
}

/// One agent task to look for in today's note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub(crate) identity: TaskIdentity,
    pub(crate) standing: Standing,
    /// The wikilink a new Task Link is written with.
    pub(crate) link_text: String,
    pub(crate) type_key: Option<String>,
    pub(crate) type_name: Option<String>,
}

pub(crate) struct TodayInput<'a> {
    /// Vault-relative path of today's note.
    pub(crate) day_path: &'a Path,
    /// Today's note, or `None` while it does not exist.
    pub(crate) day: Option<&'a str>,
    pub(crate) notes: &'a NoteIndex,
    pub(crate) exempt: &'a [String],
    /// The tasks that today has already had, from the receipt.
    pub(crate) had: &'a BTreeSet<TaskIdentity>,
    /// Each task once. Links go in in this order.
    pub(crate) tasks: &'a [Candidate],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The plan adds a link.
    Linked,
    /// Today has the task already.
    Present,
    /// The task is held, so nothing goes in yet.
    Blocked,
    /// Today's note cannot take a link yet.
    Deferred,
    /// Today had the task, and somebody took it out.
    Settled,
    Closed,
    Missing,
}

impl Outcome {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Linked => "linked",
            Self::Present => "present",
            Self::Blocked => "blocked",
            Self::Deferred => "deferred",
            Self::Settled => "settled",
            Self::Closed => "closed",
            Self::Missing => "missing",
        }
    }

    /// `text` in the color of this outcome.
    pub(crate) fn paint(self, text: &str, styler: &Styler) -> String {
        match self {
            Self::Linked => styler.green(text),
            Self::Present => styler.cyan(text),
            Self::Blocked | Self::Deferred => styler.yellow(text),
            Self::Settled | Self::Closed | Self::Missing => styler.dim(text),
        }
    }
}

/// What today's note says, or will say, about one task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DayLink {
    pub(crate) identity: TaskIdentity,
    pub(crate) outcome: Outcome,
    /// The Pomodoro the link is under. `None` when it has no name.
    pub(crate) pomodoro: Option<String>,
    /// Whether the plan adds that Pomodoro too.
    pub(crate) created: bool,
    /// `HH:MM`, for a task that waits in `## Snoozed`.
    pub(crate) snoozed_until: Option<String>,
    /// Why the outcome is `deferred`.
    pub(crate) reason: Option<&'static str>,
}

impl DayLink {
    fn new(identity: &TaskIdentity, outcome: Outcome) -> Self {
        Self {
            identity: identity.clone(),
            outcome,
            pomodoro: None,
            created: false,
            snoozed_until: None,
            reason: None,
        }
    }

    /// Whether today has the task once the plan is written.
    pub(crate) fn is_in_today(&self) -> bool {
        matches!(self.outcome, Outcome::Linked | Outcome::Present)
    }

    /// The same task, when its link could not be written after all.
    pub(crate) fn deferred(&self, reason: &'static str) -> Self {
        Self {
            reason: Some(reason),
            ..Self::new(&self.identity, Outcome::Deferred)
        }
    }

    /// The line every client shows, or `None` when there is nothing to say.
    pub(crate) fn text(&self, written: bool) -> Option<String> {
        let under = self.pomodoro.as_deref().unwrap_or("an unnamed Pomodoro");
        match self.outcome {
            Outcome::Linked if written => {
                Some(format!("🍅 linked under {under}"))
            }
            Outcome::Linked => Some(format!("🍅 links under {under}")),
            Outcome::Present => Some(match &self.snoozed_until {
                Some(time) => format!("⏰ later today · {time}"),
                None => format!("🍅 already under {under}"),
            }),
            Outcome::Blocked => {
                Some("🍅 links in when the agent starts".to_owned())
            }
            Outcome::Deferred => {
                Some("🍅 links in once today's note is ready".to_owned())
            }
            Outcome::Settled | Outcome::Closed | Outcome::Missing => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TodayPlan {
    /// Today's note with the new links in it, or `None` without a note.
    pub(crate) day: Option<String>,
    /// One for each task, in the order they came in.
    pub(crate) links: Vec<DayLink>,
}

impl TodayPlan {
    /// The tasks that today has once this plan is written.
    pub(crate) fn had(&self) -> impl Iterator<Item = &DayLink> {
        self.links.iter().filter(|link| link.is_in_today())
    }
}

/// Decide every task, and add the links that are missing.
pub(crate) fn plan(input: &TodayInput<'_>) -> TodayPlan {
    let waiting = match input.day {
        None => Some(WaitingReason::NoteMissing),
        Some(day) => WaitingReason::of_contents(day),
    };
    let places = match (input.day, &waiting) {
        (Some(day), None) => places_in(day, input.day_path, input.notes),
        _ => BTreeMap::new(),
    };
    let mut day = input.day.map(str::to_owned);
    let links = input
        .tasks
        .iter()
        .map(|task| decide(task, input, waiting.as_ref(), &places, &mut day))
        .collect();
    TodayPlan { day, links }
}

/// Name the Pomodoro of each link as `day` has it now. Capture may rename one
/// after the link went in, so that its name fits its tasks.
pub(crate) fn follow_renames<'a>(
    links: impl IntoIterator<Item = &'a mut DayLink>,
    day: &str,
    day_path: &Path,
    notes: &NoteIndex,
) {
    let places = places_in(day, day_path, notes);
    for link in links {
        if let Some(Place::Pomodoro { name, .. }) = places.get(&link.identity)
            && link.is_in_today()
        {
            link.pomodoro.clone_from(name);
        }
    }
}

fn decide(
    task: &Candidate,
    input: &TodayInput<'_>,
    waiting: Option<&WaitingReason>,
    places: &BTreeMap<TaskIdentity, Place>,
    day: &mut Option<String>,
) -> DayLink {
    let link = DayLink::new(&task.identity, Outcome::Linked);
    let with = |outcome| DayLink {
        outcome,
        ..link.clone()
    };
    match task.standing {
        Standing::Missing => return with(Outcome::Missing),
        Standing::Closed => return with(Outcome::Closed),
        Standing::Blocked | Standing::Open => {}
    }
    match places.get(&task.identity) {
        Some(Place::Pomodoro { name, .. }) => {
            return DayLink {
                pomodoro: name.clone(),
                ..with(Outcome::Present)
            };
        }
        Some(Place::Snoozed(minutes)) => {
            let hhmm = format_hhmm(*minutes);
            return DayLink {
                snoozed_until: Some(format!("{}:{}", &hhmm[..2], &hhmm[2..])),
                ..with(Outcome::Present)
            };
        }
        None => {}
    }
    if waiting.is_none() && input.had.contains(&task.identity) {
        return with(Outcome::Settled);
    }
    // Nothing below may see a held task: a link would end the hold.
    if task.standing == Standing::Blocked {
        return with(Outcome::Blocked);
    }
    if let Some(waiting) = waiting {
        return link.deferred(waiting.code());
    }
    let Some(contents) = day.as_deref() else {
        return link.deferred(WaitingReason::NoteMissing.code());
    };
    match add_link(contents, task, input.exempt) {
        Ok((updated, pomodoro, created)) => {
            *day = Some(updated);
            DayLink {
                pomodoro,
                created,
                ..link
            }
        }
        Err(reason) => link.deferred(reason),
    }
}

/// Put one Task Link last under the Pomodoro of its type. A running session
/// is never the one.
fn add_link(
    day: &str,
    task: &Candidate,
    exempt: &[String],
) -> Result<(String, Option<String>, bool), &'static str> {
    let (day, destination, created) = resolve_or_create_destination(
        day,
        task.type_key.as_deref(),
        task.type_name.as_deref(),
        exempt,
    )
    .map_err(|refusal| refusal.as_str())?;
    let entry = destination.line.saturating_sub(1);
    let row = format!("- {}", task.link_text);
    let lines = ledger_subtree(&day, entry, &task.link_text, &row);
    let (day, _) =
        insert_subtree_into_entry(&day, entry, &lines, SubtreeInsert::Append)
            .map_err(|_| "no_pomodoros")?;
    Ok((day, destination.name, created))
}

/// Where today's note has a task already.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    Pomodoro {
        name: Option<String>,
        open: bool,
    },
    /// Minutes since midnight.
    Snoozed(u16),
}

/// Every task with a dedicated link in a Pomodoro, open or closed, struck or
/// not, or with a waiting row in `## Snoozed`. An open Pomodoro wins over a
/// closed one, a later closed one over an earlier, and both over a snooze.
fn places_in(
    day: &str,
    day_path: &Path,
    notes: &NoteIndex,
) -> BTreeMap<TaskIdentity, Place> {
    let resolve = |target: &str, block_id: &str| match notes
        .resolve_detailed(Some(day_path), target)
    {
        LinkResolution::Found(route) => Some(TaskIdentity {
            route,
            block_id: block_id.to_owned(),
        }),
        LinkResolution::Ambiguous | LinkResolution::Missing => None,
    };
    let mut places = BTreeMap::new();
    let lines: Vec<&str> =
        line_spans(day).into_iter().map(|line| line.text).collect();
    let rows = parse::parse_section(&lines)
        .map(|section| section.rows)
        .unwrap_or_default();
    for row in rows {
        if let (SnoozeRowKind::Active, Some(minutes), Some(id)) =
            (row.kind, row.minutes, row.block_id.as_deref())
            && let Some(identity) =
                resolve(row.target.as_deref().unwrap_or(""), id)
        {
            let place =
                places.entry(identity).or_insert(Place::Snoozed(minutes));
            if let Place::Snoozed(earliest) = place {
                *earliest = minutes.min(*earliest);
            }
        }
    }
    let scan = prepare_session_scan(day);
    for entry in capture_pomodoros::scan(day).entries {
        let open = entry.state == PomodoroState::Open;
        for link in session_links_from_scan(&scan, entry.line - 1) {
            let Some(identity) = resolve(&link.path_part, &link.block_id)
            else {
                continue;
            };
            let has_open_one = matches!(
                places.get(&identity),
                Some(Place::Pomodoro { open: true, .. })
            );
            if !has_open_one {
                let name = entry.name.clone();
                places.insert(identity, Place::Pomodoro { name, open });
            }
        }
    }
    places
}
