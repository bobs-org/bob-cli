//! The agent mark: a robot for the run that has a task, and the machine it is
//! on. A task that only waits for dispatch shows the machine alone.
//!
//! `docs/reference/plugins/agent-chips.md`, "Task link agent marks", has the
//! rules.

use chrono::{DateTime, TimeDelta};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use super::{
    instant, without_field_marks, Badge, Glyph, Mark, MarkKind, Style, Then,
    Tone,
};
use crate::native::{
    agents::{
        model::{AgentOrigin, AgentState},
        ownership::MachineRouting,
        requests::Lane,
    },
    config::AgentMachine,
    note_tasks::sase_blocks::SaseBlock,
    sase_opener::AUTO_MACHINE,
    task_agent_ids::{line_links_in, AgentLinkFact},
    task_todos::is_tagged,
    walks::agents::{has_task_tag, AgentNotes, Reading, Run},
    writer_pin::host_slug,
};

/// Live `#agent` request fact from a task line and its direct SASE block.
/// Absent when the task is not tagged `#agent` or its SASE block is invalid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AgentRequestFact {
    /// Named machine on a valid SASE block, or `None` for the default machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) machine: Option<String>,
}

/// Cached or live note-local inputs for a task's agent mark.
/// Machine resolution and time-sensitive pips run at response time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TaskAgentFacts {
    /// Exact `#task` token outside inline code.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) has_task_tag: bool,
    /// Non-embed agent links on the raw task line, in line order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) links: Vec<AgentLinkFact>,
    /// Present when tagged `#agent` with a valid (or absent) SASE block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) request: Option<AgentRequestFact>,
}

impl TaskAgentFacts {
    /// Extract note-local agent facts from a live task line and its direct
    /// SASE block.
    pub(crate) fn from_line(
        line: &str,
        recipe: &SaseBlock,
        folder: &str,
    ) -> Self {
        let links = line_links_in(line, folder);
        Self::from_line_with_links(line, recipe, links)
    }

    /// Build note-local agent facts from a live task line when the caller
    /// already extracted its [`AgentLinkFact`] list.
    pub(crate) fn from_line_with_links(
        line: &str,
        recipe: &SaseBlock,
        links: Vec<AgentLinkFact>,
    ) -> Self {
        let has_task_tag = has_task_tag(line);
        let request = if has_task_tag
            && is_tagged(line)
            && !matches!(recipe, SaseBlock::Invalid { .. })
        {
            Some(AgentRequestFact {
                machine: recipe.machine().map(str::to_owned),
            })
        } else {
            None
        };
        Self {
            has_task_tag,
            links,
            request,
        }
    }

    /// True when this task could produce an agent mark (before consulting
    /// agent notes or machine config).
    pub(crate) fn may_have_mark(&self, lane: Lane) -> bool {
        !lane.is_closed()
            && self.has_task_tag
            && (!self.links.is_empty() || self.request.is_some())
    }
}

/// A run that a host saw alive within this window is working. After it, Bob is
/// only checking.
const CHECKING_AFTER: TimeDelta = TimeDelta::minutes(25);

/// How far ahead another host's clock can be before its sighting means nothing.
const CLOCK_SKEW: TimeDelta = TimeDelta::minutes(5);

/// Longest name of an unknown machine that a mark shows.
const MACHINE_MAX: usize = 24;

/// The mark for the open task on `line`, if an agent has it or will get it.
pub(super) fn mark(
    line: &str,
    lane: Lane,
    recipe: &SaseBlock,
    routing: &MachineRouting,
    agents: &mut AgentNotes<'_>,
    now: DateTime<Tz>,
) -> Option<Mark> {
    if lane.is_closed() {
        return None;
    }
    let facts = TaskAgentFacts::from_line(line, recipe, agents.folder());
    mark_from_facts(&facts, lane, routing, agents, now)
}

/// The mark for an open task from cached or live [`TaskAgentFacts`].
pub(super) fn mark_from_facts(
    facts: &TaskAgentFacts,
    lane: Lane,
    routing: &MachineRouting,
    agents: &mut AgentNotes<'_>,
    now: DateTime<Tz>,
) -> Option<Mark> {
    if !facts.may_have_mark(lane) {
        return None;
    }
    let request = facts
        .request
        .as_ref()
        .and_then(|req| Request::from_fact(req, lane, routing));
    let mut winner: Option<(Rank, String, Run)> = None;
    let mut active = 0;
    for link in &facts.links {
        let Reading::Run(run) = agents.reading_note_path(link.note_path())
        else {
            continue;
        };
        let Some(rank) = Rank::of(run) else {
            continue;
        };
        active += 1;
        if winner.as_ref().is_none_or(|(best, ..)| rank <= *best) {
            let name =
                run.name.clone().unwrap_or_else(|| link.stem().to_owned());
            winner = Some((rank, name, run.clone()));
        }
    }
    match winner {
        Some((_, name, run)) => Some(run_mark(
            &name,
            &run,
            active - 1,
            request.as_ref(),
            routing,
            now,
        )),
        None => request.map(|request| request.mark()),
    }
}

/// How urgent an active run is, most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    NeedsYou,
    Failed,
    Review,
    Held,
    Working,
}

impl Rank {
    /// `None` for a run that no mark follows: a newer one took over, or it is
    /// settled. A run that Bryan sent back still has its robot.
    fn of(run: &Run) -> Option<Self> {
        if run.superseded {
            return None;
        }
        match run.state {
            AgentState::NeedsYou => Some(Self::NeedsYou),
            AgentState::Failed => Some(Self::Failed),
            AgentState::Review | AgentState::ReviewThin => Some(Self::Review),
            AgentState::Held => Some(Self::Held),
            AgentState::Running | AgentState::Claimed | AgentState::Queued => {
                Some(Self::Working)
            }
            AgentState::Declined
            | AgentState::Unknown
            | AgentState::Accepted
            | AgentState::Dropped => None,
        }
    }
}

// --------------------------------------------------------------- machines

/// A machine as a mark names it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Machine {
    name: String,
    kind: MachineKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MachineKind {
    /// Configured, with its color.
    Known(&'static str),
    /// Nothing in the settings has this name.
    Unknown,
    /// `@auto`: Bob picks the machine once the agent can start.
    Auto,
}

impl Machine {
    fn known(row: &AgentMachine) -> Self {
        Self {
            name: row.name.clone(),
            kind: MachineKind::Known(row.color.name()),
        }
    }

    fn auto() -> Self {
        Self {
            name: AUTO_MACHINE.to_owned(),
            kind: MachineKind::Auto,
        }
    }

    fn unknown(name: &str) -> Self {
        let mut shown = name.to_owned();
        if name.chars().count() > MACHINE_MAX {
            shown = name.chars().take(MACHINE_MAX - 1).collect();
            shown.push('…');
        }
        Self {
            name: shown,
            kind: MachineKind::Unknown,
        }
    }

    fn named(machines: &[AgentMachine], name: &str) -> Self {
        AgentMachine::written_as(machines, name)
            .map_or_else(|| Self::unknown(name), Self::known)
    }

    /// The machine a run is on. A dispatch run belongs to the machine that
    /// claimed it, else to the default one. Any computer can bind a run by
    /// hand, so a host without a row is nobody's mistake and names nothing.
    fn of_run(run: &Run, routing: &MachineRouting) -> Option<Self> {
        let machines = routing.nameable()?;
        let slug = |host: &Option<String>| {
            host.as_deref()
                .map(host_slug)
                .filter(|slug| !slug.is_empty())
        };
        match run.origin? {
            AgentOrigin::Dispatch => slug(&run.dispatch_host)
                .or_else(|| routing.record.default.clone())
                .map(|name| Self::named(machines, &name)),
            AgentOrigin::Bind => slug(&run.host)
                .and_then(|name| AgentMachine::written_as(machines, &name))
                .map(Self::known),
        }
    }

    fn is_unknown(&self) -> bool {
        self.kind == MachineKind::Unknown
    }

    fn paint(&self, mark: Mark) -> Mark {
        Mark {
            text: Some(format!("@{}", self.name)),
            hue: match self.kind {
                MachineKind::Known(hue) => Some(hue),
                MachineKind::Unknown | MachineKind::Auto => None,
            },
            text_warning: self.is_unknown(),
            ..mark
        }
    }
}

// --------------------------------------------------------------- requests

/// A live `#agent` and the machine it asks for.
struct Request {
    machine: Machine,
    /// The sentence after `Armed for SASE dispatch`.
    clause: String,
}

impl Request {
    /// `None` when no machine can be named.
    fn from_fact(
        fact: &AgentRequestFact,
        lane: Lane,
        routing: &MachineRouting,
    ) -> Option<Self> {
        let machines = routing.nameable()?;
        let asked = fact.machine.as_deref();
        let machine = match asked {
            Some(AUTO_MACHINE) => Machine::auto(),
            _ => Machine::named(
                machines,
                asked.or(routing.record.default.as_deref())?,
            ),
        };
        let name = &machine.name;
        let blocked = if lane == Lane::Blocked {
            " once unblocked"
        } else {
            ""
        };
        let clause = match machine.kind {
            MachineKind::Unknown => format!(
                "unknown machine \"{name}\", fix the name on the sase block"
            ),
            MachineKind::Auto => format!("Bob will pick a machine{blocked}"),
            MachineKind::Known(_) => {
                let default = if asked.is_none() {
                    " (default machine)"
                } else {
                    ""
                };
                format!("will run on {name}{default}{blocked}")
            }
        };
        Some(Self { machine, clause })
    }

    fn mark(self) -> Mark {
        let label = format!("Armed for SASE dispatch · {}", self.clause);
        self.machine.paint(Mark::new(MarkKind::Agent, label))
    }
}

// ------------------------------------------------------------------- runs

/// What Bob knows about a run that should be working.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sighting {
    /// No host reports on this run, so it counts as working.
    None,
    Fresh(DateTime<Tz>),
    /// `None` when the time cannot be true.
    Stale(Option<DateTime<Tz>>),
}

impl Sighting {
    fn of(run: &Run, now: DateTime<Tz>) -> Self {
        let Some(written) = &run.observed_at else {
            return Self::None;
        };
        let seen = parse(written, now.timezone())
            .filter(|seen| *seen - now <= CLOCK_SKEW);
        match seen {
            Some(seen) if now - seen <= CHECKING_AFTER => Self::Fresh(seen),
            seen => Self::Stale(seen),
        }
    }
}

/// A written instant, cut to the millisecond like the plugin's.
fn parse(written: &str, zone: Tz) -> Option<DateTime<Tz>> {
    let at = DateTime::parse_from_rfc3339(written.trim()).ok()?;
    DateTime::from_timestamp_millis(at.timestamp_millis())
        .map(|at| at.with_timezone(&zone))
}

/// `22:31`, or `2026-12-28 22:31` for another day than `today`'s.
fn clock(at: DateTime<Tz>, today: DateTime<Tz>) -> String {
    let format = if at.date_naive() == today.date_naive() {
        "%H:%M"
    } else {
        "%Y-%m-%d %H:%M"
    };
    at.format(format).to_string()
}

fn run_mark(
    name: &str,
    run: &Run,
    others: usize,
    request: Option<&Request>,
    routing: &MachineRouting,
    now: DateTime<Tz>,
) -> Mark {
    let machine = Machine::of_run(run, routing);
    let label = |sighting: Sighting, at: DateTime<Tz>| {
        let mut parts = vec![name.to_owned()];
        parts.extend(state_words(run, machine.as_ref(), sighting, at));
        if let Some(machine) = machine.as_ref().filter(|it| it.is_unknown()) {
            parts.push(format!("{} is not a configured machine", machine.name));
        }
        match others {
            0 => {}
            1 => parts.push("+1 more agent on this task".to_owned()),
            _ => parts.push(format!("+{others} more agents on this task")),
        }
        if let Some(request) = request {
            parts.push(format!("Armed again, {}", request.clause));
        }
        parts.join(" · ")
    };
    let sighting = match run.state {
        AgentState::Running => Sighting::of(run, now),
        _ => Sighting::None,
    };
    let (badge, tone) = match run.state {
        AgentState::NeedsYou => (Badge::Ask, Some(Tone::Accent)),
        AgentState::Failed => (Badge::Cross, Some(Tone::Bad)),
        AgentState::Review | AgentState::ReviewThin => {
            (Badge::Check, Some(Tone::Good))
        }
        AgentState::Running => match sighting {
            Sighting::Stale(_) => (Badge::Dashed, None),
            Sighting::None | Sighting::Fresh(_) => (Badge::Dot, None),
        },
        _ => (Badge::Ring, None),
    };
    let is_thin = run.state == AgentState::ReviewThin
        || (run.state == AgentState::Review && run.missed_changes.is_some());
    let then = match sighting {
        Sighting::Fresh(seen) => {
            let at = seen + CHECKING_AFTER + TimeDelta::milliseconds(1);
            Some(Then {
                at: instant(at),
                badge: Badge::Dashed,
                label: without_field_marks(label(
                    Sighting::Stale(Some(seen)),
                    at,
                )),
            })
        }
        Sighting::None | Sighting::Stale(_) => None,
    };
    let mark = Mark {
        glyph: Some(Glyph::Robot),
        badge: Some(badge),
        tone,
        badge_tone: is_thin.then_some(Tone::Warn),
        style: (run.state == AgentState::NeedsYou).then_some(Style::Pill),
        then,
        ..Mark::new(MarkKind::Agent, label(sighting, now))
    };
    match &machine {
        Some(machine) => machine.paint(mark),
        None => mark,
    }
}

/// The parts of a label that say how the run is doing.
fn state_words(
    run: &Run,
    machine: Option<&Machine>,
    sighting: Sighting,
    now: DateTime<Tz>,
) -> Vec<String> {
    let is_checking = matches!(sighting, Sighting::Stale(_));
    let (word, join) = match run.state {
        AgentState::Running if is_checking => ("Checking", " "),
        AgentState::Running => ("Running", " on "),
        AgentState::Claimed | AgentState::Queued => ("Queued", " for "),
        AgentState::Held => ("Held", " · "),
        AgentState::NeedsYou => ("Needs you", " · "),
        AgentState::Failed => ("Failed", " · "),
        _ => ("Ready for review", " · "),
    };
    let mut parts = vec![match machine {
        Some(machine) => format!("{word}{join}{}", machine.name),
        None => word.to_owned(),
    }];
    match sighting {
        Sighting::Stale(Some(seen)) => {
            parts.push(format!("last seen {}", clock(seen, now)));
        }
        Sighting::Stale(None) => {
            parts.push("last seen time unreadable".to_owned());
        }
        Sighting::None | Sighting::Fresh(_) => {
            let since = run
                .since
                .as_deref()
                .filter(|_| run.state == AgentState::Running)
                .and_then(|since| parse(since, now.timezone()))
                .filter(|since| *since - now <= CLOCK_SKEW);
            if let Some(since) = since {
                parts.push(format!("since {}", clock(since, now)));
            }
        }
    }
    parts.extend(run.reason.clone());
    match (run.state, run.evidence) {
        (AgentState::ReviewThin, _) => parts.push("no evidence".to_owned()),
        (AgentState::Review, 0) => {}
        (AgentState::Review, 1) => parts.push("1 evidence item".to_owned()),
        (AgentState::Review, count) => {
            parts.push(format!("{count} evidence items"));
        }
        _ => {}
    }
    match run.missed_changes {
        None => {}
        Some(0) => parts.push("task changes missed by this run".to_owned()),
        Some(1) => parts.push("1 task change missed by this run".to_owned()),
        Some(count) => {
            parts.push(format!("{count} task changes missed by this run"));
        }
    }
    parts
}
