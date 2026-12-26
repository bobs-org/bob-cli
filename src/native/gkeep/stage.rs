//! How far a note for an agent has got.
//!
//! [`Stages`] is the one answer to that, for every command. It reads the
//! vault, never the marks on the notes: a receipt says that a note was handed
//! over, its task says whether an agent may still take it, and the agent's
//! own note says whether it started.
//!
//! A task is found by its block ID and its 💡 link in any vault note, `done/`
//! included, because tasks move. Notes are read with everything queued for
//! them already in, so a claim on a server counts before the Mac has made it.

use std::{collections::BTreeMap, fs, io, ops::ControlFlow, path::Path};

use chrono::{DateTime, Utc};

use super::{
    imports::{self, Handoff, Store, TaskKey},
    ledger::{self, Journal, Ledger},
    model::KeepNote,
    plan::{self, Plan, PlanOptions},
    route::{NoteRoute, Routes},
    tags::{self, TagProblem},
    GkeepError,
};
use crate::native::{
    agent_tags,
    agents::{
        links::agent_link_spans,
        model::{AgentFacts, AgentState},
        note::parse_note,
        refuse::refusal_rows,
        requests::{task_lane, AGENT_REFUSAL_MARKER},
        store::{AgentsError, AgentsVault},
    },
    capture::list_item_body,
    note_tasks::{self, NoteTask, NoteTaskSettings},
    task_warning_row::REASON_FIX_SEPARATOR,
    vault_sync::hostname_slug,
};

/// Where finished tasks are archived. Nothing new is filed there.
const DONE_DIR: &str = "done";

/// The most runs one task is followed back through.
const MAX_RUNS: usize = 16;

/// How far one note has got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Stage {
    /// Its tags work, and no receipt knows it.
    Waiting,
    /// Its tags cannot be used, and no receipt knows it.
    Problem(TagProblem),
    /// It was handed over.
    WithAgent(AgentTask),
}

/// The task of a note that was handed over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AgentTask {
    /// The vault note the task is in, or was written to when it is gone.
    pub(super) note: String,
    /// The vault note that later text of the same Keep note belongs in:
    /// beside the task, or where it was before it went to `done/`. `None`
    /// when neither note is there any more.
    pub(super) home: Option<String>,
    pub(super) handoff: Handoff,
    pub(super) progress: Progress,
}

/// What became of a handed-over task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Progress {
    /// It asks for an agent, or has one that has not started.
    Queued,
    /// Its agent started. Nothing takes that back, not even a redo.
    Launched(Launch),
    /// No agent took it, and the task says why.
    Refused { reason: String, fix: Option<String> },
    /// Nothing started, and nothing will.
    Withdrawn(Withdrawal),
}

/// The start of a task's agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Launch {
    pub(super) agent: String,
    /// Where it ran: a name in `agents.machines`, or else a hostname.
    pub(super) machine: String,
    /// Whether that is this machine.
    pub(super) is_here: bool,
    pub(super) at: DateTime<Utc>,
}

impl Launch {
    /// The machine it ran on, when that is not this one.
    pub(super) fn elsewhere(&self) -> Option<&str> {
        (!self.is_here).then_some(self.machine.as_str())
    }
}

/// Why no agent will start any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Withdrawal {
    Closed,
    Gone,
    Untagged,
}

impl Withdrawal {
    /// A stable code, and the same in a few words.
    pub(super) fn describe(self) -> (&'static str, &'static str) {
        match self {
            Self::Closed => ("closed", "task closed before an agent started"),
            Self::Gone => ("gone", "task removed before an agent started"),
            Self::Untagged => {
                ("untagged", "#agent removed before an agent started")
            }
        }
    }
}

/// Every note's stage, by Keep id.
#[derive(Debug, Default)]
pub(super) struct Stages(BTreeMap<String, Stage>);

impl Stages {
    #[cfg(test)]
    pub(super) fn for_tests(
        stages: impl IntoIterator<Item = (&'static str, Stage)>,
    ) -> Self {
        let stages = stages.into_iter();
        Self(stages.map(|(id, stage)| (id.to_string(), stage)).collect())
    }

    /// Work out the stage of every note for an agent. The vault is searched
    /// only when one of them was handed over.
    pub(super) fn read<'a>(
        bob_dir: &Path,
        notes: impl IntoIterator<Item = &'a KeepNote>,
        routes: &Routes,
        store: &Store,
    ) -> Result<Self, GkeepError> {
        let mut stages = BTreeMap::new();
        let mut handed = Vec::new();
        for note in notes {
            // A receipt outranks the tags: they may be gone by now.
            if let Some((entry, handoff)) = imports::handoff_of(store, &note.id)
            {
                handed.push(Handed {
                    id: &note.id,
                    written_to: &entry.path,
                    key: entry.task_key(),
                    handoff,
                });
                continue;
            }
            let stage = match routes.of(&note.id) {
                _ if !tags::read(note).agent() => continue,
                NoteRoute::Plain { .. } => continue,
                NoteRoute::To(_) => Stage::Waiting,
                NoteRoute::Problem(problem) => Stage::Problem(problem.clone()),
            };
            stages.insert(note.id.clone(), stage);
        }
        if !handed.is_empty() {
            let tasks = Tasks::open(bob_dir)?.follow(&handed)?;
            stages.extend(
                tasks
                    .into_iter()
                    .map(|(id, task)| (id.to_string(), Stage::WithAgent(task))),
            );
        }
        Ok(Self(stages))
    }

    /// The stage of the note with this Keep id. `None` when it is not for an
    /// agent.
    pub(super) fn of(&self, id: &str) -> Option<&Stage> {
        self.0.get(id)
    }

    /// The task of the note with this Keep id, when it was handed over.
    pub(super) fn task(&self, id: &str) -> Option<&AgentTask> {
        match self.of(id)? {
            Stage::WithAgent(task) => Some(task),
            Stage::Waiting | Stage::Problem(_) => None,
        }
    }
}

/// A snapshot of Keep, read against everything the vault knows about it.
pub(super) struct Reading {
    pub(super) plan: Plan,
    pub(super) routes: Routes,
    pub(super) stages: Stages,
}

impl Reading {
    /// What a pull with these options would make of `notes`.
    pub(super) fn of(
        bob_dir: &Path,
        notes: &[KeepNote],
        ledger: &Ledger,
        journal: &Journal,
        store: &Store,
        options: &PlanOptions,
    ) -> Result<Self, GkeepError> {
        let routes = Routes::read(bob_dir, notes);
        let live = notes.iter().filter(|note| !note.archived);
        let stages = Stages::read(bob_dir, live, &routes, store)?;
        let plan = plan::classify_with_imports(
            notes, ledger, journal, store, &stages, options,
        );
        Ok(Self {
            plan,
            routes,
            stages,
        })
    }
}

/// What the receipt says about one handed-over note.
struct Handed<'a> {
    id: &'a str,
    written_to: &'a str,
    key: Option<TaskKey<'a>>,
    handoff: &'a Handoff,
}

/// The vault as agents see it.
struct Tasks {
    vault: AgentsVault,
    settings: NoteTaskSettings,
    /// This machine's name, as in [`Launch::machine`].
    here: String,
}

impl Tasks {
    fn open(bob_dir: &Path) -> Result<Self, GkeepError> {
        let vault = AgentsVault::open(bob_dir.to_path_buf())
            .and_then(AgentsVault::with_queue)
            .map_err(agents_error)?;
        let here = vault.machines.name_of(&hostname_slug()).to_string();
        Ok(Self {
            vault,
            settings: note_tasks::read_settings(bob_dir),
            here,
        })
    }

    /// Find every task and see what became of it.
    fn follow<'a>(
        &self,
        handed: &[Handed<'a>],
    ) -> Result<BTreeMap<&'a str, AgentTask>, GkeepError> {
        let mut found: BTreeMap<&'a str, AgentTask> = BTreeMap::new();
        // Most tasks are where they were written.
        for one in handed {
            let path = self.vault.root.join(one.written_to);
            match self.text(&path) {
                Ok(text) => {
                    self.look_in(one.written_to, &text, [one], &mut found)?;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(read_error(&path, &error)),
            }
        }
        // The others moved, or Bryan went on with a copy.
        let missing: Vec<&Handed> = handed
            .iter()
            .filter(|one| {
                one.key.is_some()
                    && found.get(one.id).is_none_or(|task| {
                        matches!(task.progress, Progress::Withdrawn(_))
                    })
            })
            .collect();
        if !missing.is_empty() {
            let mut failure = None;
            let _ = ledger::visit_notes(&self.vault.root, &mut |path| {
                // A note that cannot be read may have the task, and a task
                // nobody finds counts as removed.
                let looked = self
                    .text(path)
                    .map_err(|error| read_error(path, &error))
                    .and_then(|text| {
                        let relative = self.relative(path);
                        let wanted = missing.iter().copied();
                        self.look_in(&relative, &text, wanted, &mut found)
                    });
                Ok(match looked {
                    Ok(()) => ControlFlow::Continue(()),
                    Err(error) => {
                        failure = Some(error);
                        ControlFlow::Break(())
                    }
                })
            })
            .map_err(|error| read_error(&self.vault.root, &error))?;
            if let Some(error) = failure {
                return Err(error);
            }
        }
        for one in handed {
            let task = found.entry(one.id).or_insert_with(|| AgentTask {
                note: one.written_to.to_string(),
                home: None,
                handoff: one.handoff.clone(),
                progress: Progress::Withdrawn(Withdrawal::Gone),
            });
            task.home = [task.note.as_str(), one.written_to]
                .into_iter()
                .filter(|note| !Path::new(note).starts_with(DONE_DIR))
                .find(|note| self.vault.root.join(note).is_file())
                .map(str::to_string);
        }
        Ok(found)
    }

    /// Record every wanted task that is in this note. When a copy of a task
    /// is somewhere else, the one that got further counts.
    fn look_in<'a, 'h>(
        &self,
        relative: &str,
        text: &str,
        wanted: impl IntoIterator<Item = &'h Handed<'a>>,
        found: &mut BTreeMap<&'a str, AgentTask>,
    ) -> Result<(), GkeepError>
    where
        'a: 'h,
    {
        let mut scan = None;
        for one in wanted {
            let Some(key) = &one.key else {
                continue;
            };
            for (index, line) in
                text.lines().enumerate().filter(|(_, line)| key.is_on(line))
            {
                let scan = scan.get_or_insert_with(|| {
                    note_tasks::scan(text, &self.settings)
                });
                // A line that is no task any more asks for nothing.
                let progress = match scan.task_at(index) {
                    Some(task) => {
                        self.progress(text, line, task, one.handoff)?
                    }
                    None => Progress::Withdrawn(Withdrawal::Gone),
                };
                if found
                    .get(one.id)
                    .is_none_or(|known| known.progress.rank() < progress.rank())
                {
                    let task = AgentTask {
                        note: relative.to_string(),
                        home: None,
                        handoff: one.handoff.clone(),
                        progress,
                    };
                    found.insert(one.id, task);
                }
            }
        }
        Ok(())
    }

    fn progress(
        &self,
        text: &str,
        line: &str,
        task: &NoteTask,
        handoff: &Handoff,
    ) -> Result<Progress, GkeepError> {
        // An agent that is not readable yet has not started, as far as
        // anybody here can tell.
        let runs: Vec<(String, AgentFacts)> =
            agent_link_spans(line, &self.vault.folder)
                .iter()
                .filter_map(|link| {
                    let path = format!("{}.md", link.note_path());
                    let facts = self.facts(&self.vault.root.join(path))?;
                    Some((link.stem().to_string(), facts))
                })
                .collect();
        for (stem, facts) in &runs {
            let launch = match self.launch(facts, handoff) {
                Some(launch) => Some(launch),
                None => self.earlier_launch(stem, handoff)?,
            };
            if let Some(launch) = launch {
                return Ok(Progress::Launched(launch));
            }
        }
        if task_lane(task).is_closed() {
            return Ok(Progress::Withdrawn(Withdrawal::Closed));
        }
        if let Some(refused) = self.refusal(text, task) {
            return Ok(refused);
        }
        if let Some((_, facts)) = runs.last() {
            return Ok(match facts.state {
                AgentState::Failed
                | AgentState::Declined
                | AgentState::Unknown => Progress::Refused {
                    reason: facts.reason.as_deref().map_or_else(
                        || "no agent started".to_string(),
                        unescape,
                    ),
                    fix: None,
                },
                AgentState::Dropped => {
                    Progress::Withdrawn(Withdrawal::Untagged)
                }
                _ => Progress::Queued,
            });
        }
        let has_agent = !agent_link_spans(line, &self.vault.folder).is_empty();
        Ok(if has_agent || agent_tags::request_mode(line).is_some() {
            Progress::Queued
        } else {
            Progress::Withdrawn(Withdrawal::Untagged)
        })
    }

    /// What the `⚠️ AGENT:` row under the task says.
    fn refusal(&self, text: &str, task: &NoteTask) -> Option<Progress> {
        let row = *refusal_rows(text, task, &self.settings).first()?;
        let body = list_item_body(text.lines().nth(row)?)?;
        let body = body.strip_prefix(AGENT_REFUSAL_MARKER)?.trim();
        let (reason, fix) = match body.split_once(REASON_FIX_SEPARATOR) {
            Some((reason, fix)) => (reason, Some(unescape(fix))),
            None => (body, None),
        };
        Some(Progress::Refused {
            reason: unescape(reason),
            fix,
        })
    }

    /// The launch of a run that the one with this stem replaced. A redo links
    /// its own run on the task before that run starts.
    fn earlier_launch(
        &self,
        stem: &str,
        handoff: &Handoff,
    ) -> Result<Option<Launch>, GkeepError> {
        let runs: Vec<(String, AgentFacts)> = self
            .vault
            .scan()
            .map_err(agents_error)?
            .into_iter()
            .filter_map(|note| {
                let facts = self.facts(&note.absolute)?;
                facts.next.is_some().then_some((note.stem, facts))
            })
            .collect();
        let mut stem = stem;
        for _ in 0..MAX_RUNS {
            let Some((earlier, facts)) = runs
                .iter()
                .find(|(_, facts)| facts.next.as_deref() == Some(stem))
            else {
                break;
            };
            if let Some(launch) = self.launch(facts, handoff) {
                return Ok(Some(launch));
            }
            stem = earlier;
        }
        Ok(None)
    }

    /// When and where a run started, if it did.
    fn launch(&self, facts: &AgentFacts, handoff: &Handoff) -> Option<Launch> {
        let at = facts.launched_at.as_deref()?;
        let at = DateTime::parse_from_rfc3339(at.trim()).ok()?;
        // The note has the hostname of the computer the agent ran on.
        let host = facts.host.as_ref().or(facts.dispatch_host.as_ref());
        let host = host.unwrap_or(&handoff.machine);
        let machine = self.vault.machines.name_of(host).to_string();
        Some(Launch {
            agent: facts.agent.clone(),
            is_here: machine.eq_ignore_ascii_case(&self.here),
            machine,
            at: at.with_timezone(&Utc),
        })
    }

    fn facts(&self, path: &Path) -> Option<AgentFacts> {
        let text = self.text(path).ok()?;
        Some(parse_note(&text).ok()?.note.facts)
    }

    /// The note at `path` with everything queued for it already in.
    fn text(&self, path: &Path) -> io::Result<String> {
        let relative = path.strip_prefix(&self.vault.root).unwrap_or(path);
        match self.vault.notes().read_at(relative, path) {
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                let bytes = fs::read(path)?;
                Ok(String::from_utf8_lossy(&bytes).into_owned())
            }
            text => text,
        }
    }

    fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.vault.root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }
}

impl Progress {
    /// Orders copies of one task: the higher says more about its agent.
    fn rank(&self) -> u8 {
        match self {
            Self::Withdrawn(_) => 0,
            Self::Refused { .. } => 1,
            Self::Queued => 2,
            Self::Launched(_) => 3,
        }
    }
}

/// Text from a vault note as somebody would say it: without the backslashes
/// that keep it from being Markdown.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        let escapes = character == '\\'
            && chars.peek().is_some_and(char::is_ascii_punctuation);
        if !escapes {
            out.push(character);
        } else if let Some(escaped) = chars.next() {
            out.push(escaped);
        }
    }
    out
}

fn agents_error(error: AgentsError) -> GkeepError {
    if error.exit_code == 2 {
        GkeepError::setup("config", error.message)
    } else {
        GkeepError::runtime("vault", error.message)
    }
}

fn read_error(path: &Path, error: &io::Error) -> GkeepError {
    GkeepError::runtime("vault", format!("read {}: {error}", path.display()))
}
