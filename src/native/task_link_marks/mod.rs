//! The marks a row about one task wears: which agent has it, how many TODOs
//! it still holds, whether it is off the clock.
//!
//! Obsidian draws these beside a link to a task. Bob decides them here and
//! sends them as data, so a client only draws. `docs/task-link-marks.md`,
//! "In the capture panel", is the contract. `tests/fixtures/task_link_marks/`
//! holds the catalog and the vectors that the plugin shares.
//!
//! A mark that cannot be decided is left out, and takes no other mark with it.

mod agent;
pub(crate) mod picker;
pub(crate) mod planning;

pub(crate) use agent::TaskAgentFacts;

use std::{
    cell::OnceCell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    rc::Rc,
};

use chrono::{offset::LocalResult, DateTime, SecondsFormat, TimeZone, Utc};
use chrono_tz::Tz;
use serde::Serialize;

use super::{
    agents::{
        ownership::MachineRouting,
        requests::{task_lane, Lane},
    },
    clock_tags::{self, line_tag_spelling},
    config::AgentsConfig,
    env as bob_env,
    note_tasks::NoteTaskScan,
    pomodoro_homes::{
        clock_note_stem, effective_clock, ClockSource, HomeResolver, HomeSource,
    },
    task_todos::display::{NoteTodos, TodoPill},
    vault_sync::hostname_slug,
    walks::agents::AgentNotes,
};

// ------------------------------------------------------------- the payload

/// One mark, as a client draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Mark {
    kind: MarkKind,
    place: Place,
    order: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    glyph: Option<Glyph>,
    #[serde(skip_serializing_if = "Option::is_none")]
    badge: Option<Badge>,
    #[serde(skip_serializing_if = "Option::is_none")]
    symbol: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hue: Option<&'static str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    text_warning: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    tone: Option<Tone>,
    #[serde(skip_serializing_if = "Option::is_none")]
    badge_tone: Option<Tone>,
    #[serde(skip_serializing_if = "Option::is_none")]
    style: Option<Style>,
    /// Hover and VoiceOver text. Times are clock times, so the same facts give
    /// the same bytes a minute later.
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    then: Option<Then>,
}

impl Mark {
    fn new(kind: MarkKind, label: String) -> Self {
        Self {
            kind,
            place: kind.place(),
            order: kind.order(),
            glyph: None,
            badge: None,
            symbol: None,
            text: None,
            hue: None,
            text_warning: false,
            tone: None,
            badge_tone: None,
            style: None,
            label: without_field_marks(label),
            then: None,
        }
    }
}

/// What a mark changes to by itself. A field that is left out stays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Then {
    /// The first RFC 3339 instant at which it holds.
    at: String,
    badge: Badge,
    label: String,
}

/// The marks that bob computes. The catalog fixture lists every mark that
/// Obsidian draws, and says where the others come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MarkKind {
    EventTime,
    InProgress,
    Agent,
    Todo,
    Unblocked,
    Frees,
    OffClock,
}

impl MarkKind {
    /// The draw order that every report shares.
    fn order(self) -> u32 {
        match self {
            Self::EventTime => 10,
            Self::InProgress => 30,
            Self::Agent => 40,
            Self::Todo => 50,
            Self::Unblocked => 60,
            Self::Frees => 70,
            Self::OffClock => 90,
        }
    }

    fn place(self) -> Place {
        match self {
            Self::EventTime | Self::InProgress => Place::Before,
            Self::Agent
            | Self::Todo
            | Self::Unblocked
            | Self::Frees
            | Self::OffClock => Place::After,
        }
    }
}

/// Which side of a link a mark is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Place {
    Before,
    After,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Glyph {
    Robot,
    InProgress,
}

/// The pip in a glyph's corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Badge {
    Ask,
    Cross,
    Check,
    Ring,
    Dot,
    Dashed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Tone {
    Accent,
    Good,
    Warn,
    Bad,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Style {
    Pill,
    Dashed,
    Todo,
    TodoArmed,
}

// ------------------------------------------------------------------- rows

/// The row that wears the marks. It decides which of a task's marks show.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)] // The dry run and the pickers send marks next.
pub(crate) enum Row {
    /// An agenda row that stands for a Task Link.
    AgendaLink,
    /// A subtask below one. It has no clock of its own: the session counts
    /// the task it links.
    AgendaSubtask,
    /// A task's title on a preview card, in a task block, or in a new task.
    PreviewTitle,
    /// A Task Link line in a preview of the ledger.
    LedgerLink(LedgerLink),
    /// A picker candidate or a similar task.
    Picker,
}

/// What the ledger itself says about one of its Task Link lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LedgerLink {
    /// The meeting span, when the link is to one of the note's Event Tasks.
    pub(crate) event: Option<EventTime>,
    /// The link is unstruck and under an open Pomodoro of today's note.
    pub(crate) is_live: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EventTime {
    /// The span as the note writes it, such as `1830-1900`.
    pub(crate) range: String,
    pub(crate) off_clock: bool,
}

/// One version of the note that a task is in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TaskNote<'n> {
    /// Vault-relative.
    pub(crate) path: &'n Path,
    pub(crate) version: NoteVersion,
    pub(crate) text: &'n str,
    /// The scan of `text` under the vault's own task filter.
    pub(crate) scan: &'n NoteTaskScan,
    pub(crate) todos: &'n NoteTodos,
}

/// Tells two texts of one note apart, so facts read before an edit never
/// answer for the text after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct NoteVersion(u64);

impl NoteVersion {
    pub(crate) fn of(text: &str) -> Self {
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        Self(hasher.finish())
    }
}

// ------------------------------------------------------------------ facts

/// What one version of a task line says, whichever rows show it.
#[derive(Debug, Default)]
struct TaskFacts {
    line: String,
    is_in_progress: bool,
    agent: Option<Mark>,
    todo: Option<TodoPill>,
    /// Read when a row first shows it, because it can cost note reads.
    off_clock: OnceCell<Option<Mark>>,
}

/// Decides marks for one report. Each linked agent note and each clock-policy
/// note is read at most once.
pub(crate) struct TaskLinkMarks<'a, S> {
    now: DateTime<Tz>,
    routing: MachineRouting,
    agents: AgentNotes<'a>,
    homes: HomeResolver<S>,
    facts: HashMap<(PathBuf, NoteVersion, usize), Rc<TaskFacts>>,
}

impl<'a, S: HomeSource> TaskLinkMarks<'a, S> {
    pub(crate) fn new(
        now: DateTime<Tz>,
        config: &AgentsConfig,
        agents: AgentNotes<'a>,
        homes: HomeResolver<S>,
    ) -> Self {
        Self {
            now,
            routing: MachineRouting::from_config(config, hostname_slug()),
            agents,
            homes,
            facts: HashMap::new(),
        }
    }

    /// The resolver behind the off-clock mark, for a report that asks it more.
    pub(crate) fn homes(&mut self) -> &mut HomeResolver<S> {
        &mut self.homes
    }

    /// The marks of `row` about the checkbox on `line_index` of `note`, in
    /// draw order.
    pub(crate) fn marks(
        &mut self,
        note: &TaskNote<'_>,
        line_index: usize,
        row: &Row,
    ) -> Vec<Mark> {
        let facts = self.facts_of(note, line_index);
        let mut marks = Vec::new();
        if let Row::LedgerLink(link) = row {
            marks.extend(link.event.as_ref().map(event_mark));
            if link.is_live && facts.is_in_progress {
                marks.push(in_progress_mark());
            }
        }
        marks.extend(facts.agent.clone());
        if !matches!(row, Row::Picker) {
            // A link's pill never warns: the warning belongs on the task.
            let can_warn = !matches!(row, Row::LedgerLink(_));
            marks.extend(facts.todo.map(|pill| todo_mark(pill, can_warn)));
        }
        if matches!(row, Row::AgendaLink | Row::LedgerLink(_)) {
            let mark = facts
                .off_clock
                .get_or_init(|| self.off_clock(note.path, &facts.line));
            marks.extend(mark.clone());
        }
        marks
    }

    fn facts_of(
        &mut self,
        note: &TaskNote<'_>,
        line_index: usize,
    ) -> Rc<TaskFacts> {
        let key = (note.path.to_path_buf(), note.version, line_index);
        if let Some(facts) = self.facts.get(&key) {
            return Rc::clone(facts);
        }
        let line = note.text.lines().nth(line_index).unwrap_or_default();
        let mut facts = TaskFacts {
            line: line.to_owned(),
            ..TaskFacts::default()
        };
        if let Some(task) = note.scan.task_at(line_index) {
            let lane = task_lane(task);
            facts.is_in_progress = lane == Lane::InProgress;
            facts.todo = note.todos.pill(line_index);
            facts.agent = agent::mark(
                line,
                lane,
                note.scan.sase_block(line_index),
                &self.routing,
                &mut self.agents,
                self.now,
            );
        }
        let facts = Rc::new(facts);
        self.facts.insert(key, Rc::clone(&facts));
        facts
    }

    fn off_clock(&mut self, path: &Path, line: &str) -> Option<Mark> {
        let clock = effective_clock(&mut self.homes, path, line);
        if !clock.off_clock {
            return None;
        }
        let source = match clock.source {
            ClockSource::OffTag => {
                let tag = [clock_tags::OFF_TAG]
                    .iter()
                    .chain(clock_tags::DEPRECATED_OFF_TAGS)
                    .find_map(|tag| line_tag_spelling(line, tag));
                format!("tagged {}", tag.unwrap_or(clock_tags::OFF_TAG))
            }
            _ => {
                let stem = clock.note.as_deref().and_then(clock_note_stem);
                format!("from {}", stem.unwrap_or("its note"))
            }
        };
        Some(Mark {
            text: Some("off".to_owned()),
            style: Some(Style::Dashed),
            ..Mark::new(MarkKind::OffClock, format!("Off-clock · {source}"))
        })
    }
}

/// The instant a report is made at, on Bob's clock in `zone`. An hour that
/// occurs twice means the one that is happening now.
pub(crate) fn now_in(zone: Tz) -> DateTime<Tz> {
    let wall = bob_env::current_datetime();
    let real = Utc::now().with_timezone(&zone);
    match zone.from_local_datetime(&wall) {
        LocalResult::Single(now) => now,
        LocalResult::Ambiguous(first, second) => {
            if (first - real).abs() <= (second - real).abs() {
                first
            } else {
                second
            }
        }
        LocalResult::None => bob_env::local_datetime_to_utc(wall)
            .map_or(real, |now| now.with_timezone(&zone)),
    }
}

fn event_mark(event: &EventTime) -> Mark {
    let off = if event.off_clock { " · off-clock" } else { "" };
    let style = if event.off_clock {
        Style::Dashed
    } else {
        Style::Pill
    };
    Mark {
        text: Some(event.range.clone()),
        style: Some(style),
        ..Mark::new(
            MarkKind::EventTime,
            format!("Event · {}{off}", event.range),
        )
    }
}

fn in_progress_mark() -> Mark {
    Mark {
        glyph: Some(Glyph::InProgress),
        symbol: Some("circle.lefthalf.filled"),
        tone: Some(Tone::Warn),
        ..Mark::new(MarkKind::InProgress, "In progress".to_owned())
    }
}

fn todo_mark(pill: TodoPill, can_warn: bool) -> Mark {
    let count = pill.count;
    let noun = if count == 1 { "TODO" } else { "TODOs" };
    let (text, style) = if pill.armed && can_warn {
        (format!("⚠ TODO {count}"), Style::TodoArmed)
    } else {
        (format!("TODO {count}"), Style::Todo)
    };
    Mark {
        text: Some(text),
        style: Some(style),
        ..Mark::new(MarkKind::Todo, format!("{count} {noun}"))
    }
}

/// `text` with each run of colons as one. Dataview reads `::` as a field, so
/// no Obsidian tooltip holds one either.
fn without_field_marks(mut text: String) -> String {
    while text.contains("::") {
        text = text.replace("::", ":");
    }
    text
}

/// `at` as RFC 3339 with milliseconds.
fn instant(at: DateTime<Tz>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, false)
}

#[cfg(test)]
mod tests;
