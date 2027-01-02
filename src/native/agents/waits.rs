//! What a tagged task waits for (`docs/task-relations.md` §24).
//!
//! A label in `relations.agent_wait_labels`, such as "starts after", holds
//! the agent of the task it is written on until the linked task's work has
//! landed. This module gives the verdict for each such link. It is a pure
//! function over note text: a [`NoteSource`] finds and reads the other notes,
//! and nothing here writes. Bob Ledger Tools has a twin of the rule, and
//! `tests/fixtures/agent_waits/vectors.json` pins both.
//!
//! A verdict is about the linked *task*, never about one named agent, so
//! redos, plans, and swarms need nothing special.

mod words;

#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    rc::Rc,
};

pub(crate) use crate::native::task_relations::replacements::Place;
use chrono::{DateTime, Utc};
use serde::Serialize;
pub(crate) use words::{chip, launch_sentence, unfinished};

use super::{
    links::agent_link_spans,
    model::{AgentOutcome, AgentState},
    requests::{snapshot_title, stable_key, task_lane, Lane},
    store::AgentsError,
};
use crate::native::{
    agent_log, agent_tags,
    capture::line_spans,
    config::{self, relations::RelationsConfig},
    daily_headline::display_text,
    note_tasks::{self, BlockIdLookup, NoteTaskScan, NoteTaskSettings},
    task_anatomy::{self, AnatomyRole, AnatomyRow},
    task_dependencies::parse::{parse_dependency_line, DependencyLine},
    task_relations::replacements::{follow, End, Link, Replacements},
    task_reqs,
    task_warning_row::WarningKind,
    vault_links::LinkResolution,
    walks::agents::{AgentNotes, Reading, Run},
};

/// The code of every error about the setting itself.
const INVALID_SETTING: &str = "agent_wait_labels_invalid";

/// How far a linked task has come, most urgent first. A task may launch only
/// when everything it waits for is [`State::Finished`].
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize,
)]
#[serde(rename_all = "snake_case")]
pub(crate) enum State {
    /// The waiting task can never start as it is linked.
    Refused,
    /// A run stopped short of `done`.
    NeedsYou,
    /// The linked task is open, and nobody works on it.
    NotStarted,
    Waiting,
    Finished,
}

/// Why a linked task is in its [`State`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[cfg_attr(test, derive(serde::Deserialize))]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reason {
    TaskDone,
    AgentDone,
    AgentActive,
    AgentRequested,
    RedoPending,
    AgentUnreadable,
    NoAgent,
    AgentDropped,
    AgentLogged,
    AgentAsks,
    AgentFailed,
    AgentPartial,
    AgentDeclined,
    AgentUnknown,
    RequestRefused,
    TargetCanceled,
    TargetMissing,
    TargetAmbiguous,
    NotATask,
    Loop,
}

impl Reason {
    pub(crate) fn state(self) -> State {
        match self {
            Self::TaskDone | Self::AgentDone => State::Finished,
            Self::AgentActive
            | Self::AgentRequested
            | Self::RedoPending
            | Self::AgentUnreadable => State::Waiting,
            Self::NoAgent | Self::AgentDropped | Self::AgentLogged => {
                State::NotStarted
            }
            Self::AgentAsks
            | Self::AgentFailed
            | Self::AgentPartial
            | Self::AgentDeclined
            | Self::AgentUnknown
            | Self::RequestRefused => State::NeedsYou,
            Self::TargetCanceled
            | Self::TargetMissing
            | Self::TargetAmbiguous
            | Self::NotATask
            | Self::Loop => State::Refused,
        }
    }

    /// Which of several agents speaks for their task. A run that needs Bryan
    /// comes first, and a finished one only when all of them are.
    fn rank(self) -> u8 {
        match self.state() {
            State::Refused | State::NeedsYou => 0,
            State::Waiting => 1,
            State::NotStarted => 2,
            State::Finished => 3,
        }
    }
}

/// The verdict for one link: an entry of `waits_for[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Wait {
    /// The label as the config spells it.
    pub(crate) label: String,
    pub(crate) state: State,
    pub(crate) reason: Reason,
    /// The task that was judged, or `None` when the link finds no task.
    pub(crate) locator: Option<String>,
    /// That task's title as plain text, or the link as it is written.
    pub(crate) title: String,
    /// The replaced tasks between the link and the judged task.
    pub(crate) through: Vec<String>,
    /// The agent that is still working on the judged task.
    #[serde(skip)]
    pub(crate) run: Option<Working>,
}

/// An agent at work, for the words about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Working {
    pub(crate) state: AgentState,
    /// The note's `state_since`, exactly as written.
    pub(crate) since: Option<String>,
}

impl Working {
    /// `running 12m`, or `queued` for an agent that has not started yet.
    pub(crate) fn words(&self, now: DateTime<Utc>) -> String {
        if self.state != AgentState::Running {
            return "queued".to_owned();
        }
        let minutes = self
            .since
            .as_deref()
            .and_then(|since| DateTime::parse_from_rfc3339(since).ok())
            .map(|since| (now - since.with_timezone(&Utc)).num_minutes())
            .filter(|minutes| *minutes >= 0);
        match minutes.map(|minutes| (minutes / 60, minutes % 60)) {
            None => "running".to_owned(),
            Some((0, minutes)) => format!("running {minutes}m"),
            Some((hours, 0)) => format!("running {hours}h"),
            Some((hours, minutes)) => format!("running {hours}h {minutes}m"),
        }
    }
}

impl Wait {
    fn new(label: &str, verdict: Verdict) -> Self {
        Self {
            label: label.to_owned(),
            state: verdict.reason.state(),
            reason: verdict.reason,
            locator: verdict.locator,
            title: verdict.title,
            through: verdict.through,
            run: verdict.run,
        }
    }

    /// The verdict for a link to a task that is not in any note yet, from the
    /// text it is about to get.
    pub(crate) fn on_new_task(label: &str, text: &str, folder: &str) -> Self {
        let reason = if agent_tags::line_tags(text).is_empty() {
            Reason::NoAgent
        } else {
            Reason::AgentRequested
        };
        Self::new(
            label,
            Verdict {
                reason,
                locator: None,
                title: title_of(text, folder),
                through: Vec::new(),
                run: None,
            },
        )
    }
}

/// A task's title as plain text, without its tags and agent links.
pub(crate) fn title_of(description: &str, folder: &str) -> String {
    display_text(&snapshot_title(description, &format!("{folder}/")))
}

/// The setting, in the form the rule needs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct WaitRule {
    /// Label key and configured spelling, in config order.
    labels: Vec<(String, String)>,
    replacements: Replacements,
}

impl WaitRule {
    pub(crate) fn load() -> Result<Self, AgentsError> {
        let relations = config::load_relations_config(&config::config_path())
            .map_err(|error| {
            AgentsError::refused(INVALID_SETTING, error.to_string())
        })?;
        Self::from_config(&relations)
    }

    /// Refuse a list that lost an entry: without it an agent would start too
    /// early.
    pub(crate) fn from_config(
        relations: &RelationsConfig,
    ) -> Result<Self, AgentsError> {
        if let Some(problem) = &relations.agent_wait_error {
            return Err(AgentsError::refused(
                INVALID_SETTING,
                format!("{problem}; fix it before any agent starts"),
            ));
        }
        Ok(Self {
            labels: relations
                .agent_wait_labels
                .iter()
                .map(|label| (label.key.clone(), label.name.clone()))
                .collect(),
            replacements: Replacements::new(relations),
        })
    }

    /// No label holds an agent.
    pub(crate) fn is_empty(&self) -> bool {
        self.labels.is_empty()
    }

    /// The labels that hold an agent, as the config spells them.
    pub(crate) fn labels(&self) -> Vec<&str> {
        self.labels.iter().map(|(_, name)| &**name).collect()
    }

    /// The keys of [`Self::labels`].
    pub(crate) fn label_keys(&self) -> BTreeSet<String> {
        self.labels.iter().map(|(key, _)| key.clone()).collect()
    }

    pub(crate) fn holds_label(&self, key: &str) -> bool {
        self.name_of(key).is_some()
    }

    /// The configured spelling of a label that holds an agent.
    pub(crate) fn name_of(&self, key: &str) -> Option<&str> {
        self.labels
            .iter()
            .find(|(held, _)| held == key)
            .map(|(_, name)| &**name)
    }

    /// The configured spelling of a link's label, if it holds an agent.
    fn holds(&self, link: &Link) -> Option<&str> {
        self.name_of(link.label.as_deref()?)
    }
}

/// How the rule finds the other notes.
pub(crate) trait NoteSource {
    /// The note that `name` means in a link of the note at `from`: a live one,
    /// or else one in the `done/` archive.
    fn resolve(&mut self, from: &Path, name: &str) -> LinkResolution;

    /// The text of a note that [`Self::resolve`] found.
    fn read(&mut self, note: &Path) -> Option<String>;
}

/// What the rule needs from one task.
struct Task {
    lane: Lane,
    /// The task line, for its agents and its request tag.
    line: String,
    locator: String,
    title: String,
    links: Vec<Link>,
    depends_on: Vec<Link>,
    /// Dispatch refused the task's own request.
    is_refused: bool,
    /// An earlier run is filed in the task's Agent Log.
    is_logged: bool,
}

/// A note with everything parsed that its tasks share.
struct Note {
    text: String,
    scan: NoteTaskScan,
    anatomy: Vec<AnatomyRow>,
}

impl Note {
    fn new(text: String, settings: &NoteTaskSettings) -> Self {
        let lines = line_spans(&text);
        let scan = note_tasks::scan(&text, settings);
        let reqs = task_reqs::forest_for_note(&lines, &scan, settings);
        let anatomy =
            task_anatomy::anatomy_for_note(&lines, &scan, &reqs, settings);
        Self {
            text,
            scan,
            anatomy,
        }
    }
}

/// A verdict before its label is known.
struct Verdict {
    reason: Reason,
    locator: Option<String>,
    title: String,
    through: Vec<String>,
    run: Option<Working>,
}

/// The rule at work on one vault. Every note is read at most once.
pub(crate) struct Waits<'a> {
    rule: &'a WaitRule,
    settings: &'a NoteTaskSettings,
    agents_folder: &'a str,
    agents: AgentNotes<'a>,
    notes: HashMap<PathBuf, Option<Rc<Note>>>,
}

impl<'a> Waits<'a> {
    pub(crate) fn new(
        rule: &'a WaitRule,
        settings: &'a NoteTaskSettings,
        agents_folder: &'a str,
        agents: AgentNotes<'a>,
    ) -> Self {
        Self {
            rule,
            settings,
            agents_folder,
            agents,
            notes: HashMap::new(),
        }
    }

    /// Everything the open task on the zero-based `line` of the note at `path`
    /// waits for, in the order of its links. A closed task waits for nothing.
    pub(crate) fn waits_for(
        &mut self,
        vault: &mut dyn NoteSource,
        path: &Path,
        contents: &str,
        line: usize,
    ) -> Vec<Wait> {
        // Every spelling of a LINKS line has this, and most notes do not.
        if self.rule.is_empty() || !contents.contains("**LINKS") {
            return Vec::new();
        }
        self.keep(path, contents);
        let source = Place::new(path, line);
        let Some(task) = self.task(&source) else {
            return Vec::new();
        };
        if task.lane.is_closed() {
            return Vec::new();
        }
        let rule = self.rule;
        task.links
            .iter()
            .filter_map(|link| Some((rule.holds(link)?, link)))
            .map(|(label, link)| {
                let target = self
                    .find(vault, path, link)
                    .map_err(|why| (why, link.clone()));
                let verdict = self.judge(vault, target, &source);
                Wait::new(label, verdict)
            })
            .collect()
    }

    /// The verdict for a link that `source` does not have yet. `None` when
    /// there is no task at `target`.
    pub(crate) fn would_wait(
        &mut self,
        vault: &mut dyn NoteSource,
        label: &str,
        source: &Place,
        target: Place,
    ) -> Option<Wait> {
        self.note(vault, &target.path)?;
        self.task(&target)?;
        let verdict = self.judge(vault, Ok(target), source);
        Some(Wait::new(label, verdict))
    }

    /// The task with a block ID: where it is, its lane, and its line.
    pub(crate) fn task_with_id(
        &mut self,
        vault: &mut dyn NoteSource,
        path: &Path,
        block_id: &str,
    ) -> Option<(Place, Lane, String)> {
        let note = self.note(vault, path)?;
        let BlockIdLookup::Found(found) = note.scan.by_block_id(block_id)
        else {
            return None;
        };
        let place = Place::new(path, found.line_index);
        let task = self.task(&place)?;
        Some((place, task.lane, task.line))
    }

    /// The lane and the line of the task at a place.
    pub(crate) fn task_at(
        &mut self,
        vault: &mut dyn NoteSource,
        place: &Place,
    ) -> Option<(Lane, String)> {
        self.note(vault, &place.path)?;
        let task = self.task(place)?;
        Some((task.lane, task.line))
    }

    /// Use this text for the note at `path`. A line number of the caller's
    /// belongs to it, and not to an older text that some link has led to.
    fn keep(&mut self, path: &Path, contents: &str) {
        let is_known = self
            .notes
            .get(path)
            .and_then(Option::as_ref)
            .is_some_and(|note| note.text == contents);
        if !is_known {
            let note = Note::new(contents.to_owned(), self.settings);
            self.notes.insert(path.to_path_buf(), Some(Rc::new(note)));
        }
    }

    fn note(
        &mut self,
        vault: &mut dyn NoteSource,
        path: &Path,
    ) -> Option<Rc<Note>> {
        if let Some(known) = self.notes.get(path) {
            return known.clone();
        }
        let note = vault
            .read(path)
            .map(|text| Rc::new(Note::new(text, self.settings)));
        self.notes.insert(path.to_path_buf(), note.clone());
        note
    }

    /// The task a link in the note at `from` leads to, or why there is none.
    fn find(
        &mut self,
        vault: &mut dyn NoteSource,
        from: &Path,
        link: &Link,
    ) -> Result<Place, Reason> {
        let path = match vault.resolve(from, &link.note) {
            LinkResolution::Found(path) => path,
            LinkResolution::Ambiguous => return Err(Reason::TargetAmbiguous),
            LinkResolution::Missing => return Err(Reason::TargetMissing),
        };
        let note = self.note(vault, &path).ok_or(Reason::TargetMissing)?;
        match note.scan.by_block_id(&link.block) {
            BlockIdLookup::Found(task) => Ok(Place {
                path,
                line: task.line_index,
            }),
            BlockIdLookup::NotATask { .. } => Err(Reason::NotATask),
            BlockIdLookup::Duplicate(_) => Err(Reason::TargetAmbiguous),
            BlockIdLookup::Missing => Err(Reason::TargetMissing),
        }
    }

    /// The task at a place in a note that is already read.
    fn task(&self, place: &Place) -> Option<Task> {
        let note = self.notes.get(&place.path)?.as_ref()?;
        let task = note.scan.task_at(place.line)?;
        let lines = line_spans(&note.text);
        let line = |at: usize| lines.get(at).map_or("", |line| line.text);
        let mut found = Task {
            lane: task_lane(task),
            line: line(place.line).to_owned(),
            locator: stable_key(&place.path, &note.scan, task, self.settings),
            title: title_of(&task.description, self.agents_folder),
            links: Vec::new(),
            depends_on: Vec::new(),
            is_refused: false,
            is_logged: false,
        };
        let children = note
            .anatomy
            .iter()
            .filter(|row| row.owner_line == place.line && row.depth == 1);
        for row in children {
            match (row.role, row.kind) {
                (AnatomyRole::Link, Some("links")) => {
                    found.links.extend(Link::on_line(line(row.line_index)));
                }
                (AnatomyRole::Link, Some("depends-on")) => {
                    found
                        .depends_on
                        .extend(prerequisites_of(line(row.line_index)));
                }
                (AnatomyRole::Warning, Some(kind)) => {
                    found.is_refused |= kind == WarningKind::Agent.name();
                }
                (AnatomyRole::LogHeader, Some("agent")) => {
                    found.is_logged = !agent_log::runs_of(
                        &note.text,
                        &lines,
                        &note.scan.markdown,
                        place.line,
                        self.agents_folder,
                    )
                    .is_empty();
                }
                _ => {}
            }
        }
        Some(found)
    }

    /// The first of the most urgent verdicts across all replacements.
    fn judge(
        &mut self,
        vault: &mut dyn NoteSource,
        target: Result<Place, (Reason, Link)>,
        source: &Place,
    ) -> Verdict {
        let rule = self.rule;
        let branches = follow(source, target, |place| {
            let task = self.task(place).expect("resolved task");
            rule.replacements
                .links(task.lane, &task.links)
                .map(|link| {
                    self.find(vault, &place.path, link)
                        .map_err(|why| (why, link.clone()))
                })
                .collect()
        });
        branches
            .into_iter()
            .map(|branch| {
                let through = branch
                    .through
                    .iter()
                    .filter_map(|place| self.task(place))
                    .map(|task| task.locator)
                    .collect();
                let (place, is_loop) = match branch.end {
                    End::Missing((reason, link)) => {
                        return Verdict {
                            reason,
                            locator: None,
                            title: format!("{}#^{}", link.note, link.block),
                            through,
                            run: None,
                        }
                    }
                    End::Loop(place) => (place, true),
                    End::Task(place) => (place, false),
                };
                let task = self.task(&place).expect("resolved task");
                let (reason, run) = if is_loop
                    || (self.is_unfinished(&task)
                        && self.leads_back(vault, place, source))
                {
                    (Reason::Loop, None)
                } else {
                    self.standing(&task)
                };
                Verdict {
                    reason,
                    locator: Some(task.locator),
                    title: task.title,
                    through,
                    run,
                }
            })
            .min_by_key(|verdict| verdict.reason.state())
            .expect("every link has a verdict")
    }

    /// How far one task has come, whatever it waits for itself, and the agent
    /// that still works on it.
    fn standing(&mut self, task: &Task) -> (Reason, Option<Working>) {
        match task.lane {
            Lane::Done => return (Reason::TaskDone, None),
            Lane::Cancelled => return (Reason::TargetCanceled, None),
            // A checkbox that the vault says is no task.
            lane if lane.is_closed() => return (Reason::NotATask, None),
            _ => {}
        }
        let is_tagged = !agent_tags::line_tags(&task.line).is_empty();
        if is_tagged && task.is_refused {
            return (Reason::RequestRefused, None);
        }
        let mut speaks: Option<(Reason, Option<Working>)> = None;
        for link in agent_link_spans(&task.line, self.agents_folder) {
            let (reason, run) = match self.agents.reading(&link) {
                Reading::Run(run) if run.superseded => continue,
                Reading::NotARun => continue,
                Reading::Run(run) => (run_reason(run), Some(run)),
                Reading::Unreadable => (Reason::AgentUnreadable, None),
            };
            // The tag asks for a new run, so only one that is still going
            // counts.
            if is_tagged
                && !matches!(reason, Reason::AgentActive | Reason::AgentAsks)
            {
                continue;
            }
            // The later link wins a tie, as on the agent walk.
            if speaks
                .as_ref()
                .is_none_or(|(best, _)| reason.rank() <= best.rank())
            {
                let working = run
                    .filter(|_| reason == Reason::AgentActive)
                    .map(|run| Working {
                        state: run.state,
                        since: run.since.clone(),
                    });
                speaks = Some((reason, working));
            }
        }
        let without_agent = if is_tagged {
            Reason::AgentRequested
        } else if task.is_logged {
            Reason::AgentLogged
        } else {
            Reason::NoAgent
        };
        speaks.unwrap_or((without_agent, None))
    }

    fn is_unfinished(&mut self, task: &Task) -> bool {
        !task.lane.is_closed()
            && self.standing(task).0.state() != State::Finished
    }

    /// Whether what the task at `start` needs leads to `source`, so that
    /// neither can ever start. Wait labels and Depends On both count.
    fn leads_back(
        &mut self,
        vault: &mut dyn NoteSource,
        start: Place,
        source: &Place,
    ) -> bool {
        let mut seen = BTreeSet::from([start.clone()]);
        let mut open = vec![start];
        while let Some(place) = open.pop() {
            for next in self.needs(vault, &place) {
                if next == *source {
                    return true;
                }
                if seen.insert(next.clone()) {
                    open.push(next);
                }
            }
        }
        false
    }

    /// The tasks that have to finish before the one at `place` can. A finished
    /// task needs nothing. A replaced one stands for its replacements, but
    /// only behind a wait label: a Depends On link to a closed task is met.
    fn needs(
        &mut self,
        vault: &mut dyn NoteSource,
        place: &Place,
    ) -> Vec<Place> {
        let Some(task) = self.task(place) else {
            return Vec::new();
        };
        let mut links: Vec<_> = self
            .rule
            .replacements
            .links(task.lane, &task.links)
            .cloned()
            .collect();
        let mut prerequisites = Vec::new();
        if self.is_unfinished(&task) {
            links = task.links;
            links.retain(|link| self.rule.holds(link).is_some());
            prerequisites = task.depends_on;
        }
        let mut places = Vec::new();
        for link in &links {
            places.extend(self.find(vault, &place.path, link));
        }
        for link in &prerequisites {
            let found = self.find(vault, &place.path, link).ok();
            places.extend(found.filter(|place| {
                self.task(place).is_some_and(|task| !task.lane.is_closed())
            }));
        }
        places
    }
}

/// What one agent run says about its task.
fn run_reason(run: &Run) -> Reason {
    if run.logged {
        return Reason::AgentLogged;
    }
    if run.redo_pending {
        return Reason::RedoPending;
    }
    match run.state {
        AgentState::Claimed
        | AgentState::Queued
        | AgentState::Held
        | AgentState::Running => Reason::AgentActive,
        AgentState::NeedsYou => Reason::AgentAsks,
        AgentState::Review | AgentState::ReviewThin | AgentState::Accepted => {
            match run.outcome {
                Some(AgentOutcome::Done) => Reason::AgentDone,
                Some(AgentOutcome::Partial) => Reason::AgentPartial,
                Some(AgentOutcome::Declined) => Reason::AgentDeclined,
                None => Reason::AgentUnknown,
            }
        }
        AgentState::Declined => Reason::AgentDeclined,
        AgentState::Failed => Reason::AgentFailed,
        AgentState::Unknown => Reason::AgentUnknown,
        AgentState::Dropped => Reason::AgentDropped,
    }
}

fn prerequisites_of(line: &str) -> Vec<Link> {
    let DependencyLine::Accepted { links, .. } = parse_dependency_line(line)
    else {
        return Vec::new();
    };
    links
        .into_iter()
        .map(|link| Link {
            label: None,
            note: link.target,
            block: link.block_id,
        })
        .collect()
}
