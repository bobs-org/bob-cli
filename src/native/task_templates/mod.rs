//! Task templates: named capture drafts that add only what is missing.
//!
//! A template is a capture draft in `task_templates` of the config. Its date
//! names become real dates when it is used, and a block ID with a date in it
//! means "once": a task that exists is left out of the draft, and links to it
//! point at the task in the vault.
//!
//! [`Planner`] is the one path from a template to that draft. `list`, `show`
//! and `check` report what it finds. Only `add` writes, through capture.

mod add;
mod cli;
mod dates;
mod draft;
mod grammar;
mod lookup;
mod report;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use chrono::{Days, NaiveDate};
use serde::Serialize;

use cli::Failure;
pub(crate) use cli::{
    build_cli_add, build_cli_check, build_cli_list, build_cli_show, run_add,
    run_check, run_list, run_show,
};
use grammar::{Draft, Grammar, Item, LinkKind, LinkTarget, NamedRow};
use lookup::{Existing, Notes, Standing};

use crate::native::{
    agents::waits::WaitRule,
    capture::{route_label, INBOX_FILE},
    capture_language::{
        is_route_token, row_ids::BLOCK_ID_IN_USE, RelationDirection,
    },
    capture_parse::CaptureParseSpan,
    config::TaskTemplate,
    relation_labels::relation_label_key,
};

/// How `waits_for` names an ordinary prerequisite (`&` and `*`).
const DEPENDS_ON: &str = "depends on";

/// Far enough that every date name means something else.
const ANOTHER_DAY: Days = Days::new(1000);

/// One reason a template can't be used, or a warning about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Problem {
    pub(crate) code: &'static str,
    /// One-based line of the template's draft, when one line is at fault.
    pub(crate) line: Option<usize>,
    pub(crate) message: String,
}

impl Problem {
    fn new(
        code: &'static str,
        line: Option<usize>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            line,
            message: message.into(),
        }
    }

    fn at(self, line: usize) -> Self {
        Self {
            line: Some(line),
            ..self
        }
    }
}

/// Whether a task of a template exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TaskState {
    Missing,
    Open,
    Closed,
    Archived,
    /// It has no block ID, so it is new every time.
    Always,
}

impl TaskState {
    /// Whether using the template adds this task.
    pub(crate) fn is_added(self) -> bool {
        matches!(self, Self::Missing | Self::Always)
    }
}

/// One task of a template, on one day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlannedTask {
    pub(crate) title: String,
    pub(crate) block_id: Option<String>,
    /// Null, like `path` and `archive`, while the draft names no note.
    pub(crate) route: Option<String>,
    pub(crate) path: Option<PathBuf>,
    pub(crate) archive: Option<PathBuf>,
    pub(crate) state: TaskState,
    /// Whether adding this task starts an agent.
    pub(crate) agent: bool,
    pub(crate) waits_for: Vec<WaitsFor>,
    existing: Option<Existing>,
}

impl PlannedTask {
    /// Where the vault has this task, if it does.
    fn existing_place(&self) -> Option<TaskPlace> {
        self.existing.as_ref().map(|found| TaskPlace {
            path: found.path.clone(),
            block_id: found.block_id.clone(),
        })
    }
}

/// A task that has to finish first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct WaitsFor {
    /// "depends on", or a label from `relations.agent_wait_labels`.
    pub(crate) label: String,
    /// Null for a task that the draft names only by its place in the vault.
    pub(crate) title: Option<String>,
    pub(crate) route: Option<String>,
    pub(crate) block_id: Option<String>,
}

/// The place of a task in the vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TaskPlace {
    pub(crate) path: PathBuf,
    pub(crate) block_id: String,
}

/// A template on one day: its tasks, and what is wrong with it. Nothing may
/// be added while `problems` has an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TemplatePlan {
    pub(crate) template: TaskTemplate,
    /// Whether any task starts an agent.
    pub(crate) agents: bool,
    pub(crate) tasks: Vec<PlannedTask>,
    pub(crate) problems: Vec<Problem>,
    pub(crate) warnings: Vec<Problem>,
    /// The draft with its dates filled in.
    text: String,
    draft: Draft,
    /// The note for tasks that name none, when the caller chose one.
    into: Option<String>,
}

impl TemplatePlan {
    /// How many tasks using the template adds.
    pub(crate) fn missing(&self) -> usize {
        self.tasks
            .iter()
            .filter(|task| task.state.is_added())
            .count()
    }

    /// The last task of the template that exists.
    pub(crate) fn last_existing(&self) -> Option<TaskPlace> {
        self.tasks
            .iter()
            .rev()
            .find_map(PlannedTask::existing_place)
    }
}

/// Turns templates into plans, reading the config and each note once.
pub(crate) struct Planner<'a> {
    bob_dir: &'a Path,
    today: NaiveDate,
    grammar: Grammar<'a>,
    notes: Notes<'a>,
    waits: WaitRule,
}

impl<'a> Planner<'a> {
    pub(crate) fn new(bob_dir: &'a Path, today: NaiveDate) -> Self {
        Self {
            bob_dir,
            today,
            grammar: Grammar::load(bob_dir),
            notes: Notes::new(bob_dir),
            // Without the setting no label holds an agent.
            waits: WaitRule::load().unwrap_or_default(),
        }
    }

    /// `template` today. `into` names the note for tasks without a route;
    /// capture's own inbox takes them otherwise.
    pub(crate) fn plan(
        &mut self,
        template: &TaskTemplate,
        into: Option<&str>,
    ) -> TemplatePlan {
        let mut plan = TemplatePlan {
            template: template.clone(),
            agents: false,
            tasks: Vec::new(),
            problems: Vec::new(),
            warnings: Vec::new(),
            text: String::new(),
            draft: Draft::default(),
            into: None,
        };
        match self.read(&template.draft, self.today) {
            Ok((text, draft)) => {
                plan.text = text;
                plan.draft = draft;
            }
            Err(problems) => {
                plan.problems = problems;
                return plan;
            }
        }
        let items = plan.draft.items.clone();
        plan.agents = items.iter().any(|item| item.agent);
        if items.iter().any(|item| item.route.is_none())
            && let Some(note) = into
        {
            match self.route_of_note(note) {
                Ok(route) => plan.into = Some(route),
                Err(problem) => plan.problems.push(problem),
            }
        }
        for item in &items {
            let has_home = item.route.as_deref().is_some_and(|route| {
                !item.agent
                    || !self.notes.is_inbox(Path::new(&route_label(route)))
            });
            plan.problems.extend(item.problems(has_home));
            let task = self.find_task(item, plan.into.as_deref());
            match task {
                Ok(task) => plan.tasks.push(task),
                Err((task, problem)) => {
                    plan.tasks.push(task);
                    plan.problems.push(problem.at(item.line));
                }
            }
        }
        plan.problems.extend(shared_ids(&items, &plan.tasks));
        let taken_rows = self.taken_rows(template, &items, &plan.tasks);
        plan.problems.extend(taken_rows);
        self.add_waits(&items, &mut plan.tasks);
        plan.warnings = self.undated_ids(template, &items);
        plan
    }

    /// [`plan`](Self::plan) with its [`draft`](Self::draft), or why this
    /// template can't be used.
    fn ready_draft(
        &mut self,
        template: &TaskTemplate,
        into: Option<&str>,
    ) -> Result<(TemplatePlan, String), Failure> {
        let plan = self.plan(template, into);
        if !plan.problems.is_empty() {
            return Err(Failure::refused(&plan.template.name, &plan.problems));
        }
        let draft = self.draft(&plan).map_err(|problem| {
            Failure::refused(&plan.template.name, &[problem])
        })?;
        Ok((plan, draft))
    }

    fn read(
        &self,
        draft: &str,
        today: NaiveDate,
    ) -> Result<(String, Draft), Vec<Problem>> {
        let filled = dates::fill_dates(draft, today).map_err(|unknown| {
            unknown
                .iter()
                .map(|name| {
                    Problem::new(
                        "unknown_date_name",
                        Some(name.line),
                        name.message(),
                    )
                })
                .collect::<Vec<_>>()
        })?;
        let text = filled.trim_end().to_owned();
        let draft = self.grammar.read(&text)?;
        Ok((text, draft))
    }

    /// Look one task up. A lookup that fails still reports the task.
    fn find_task(
        &mut self,
        item: &Item,
        into: Option<&str>,
    ) -> Result<PlannedTask, (PlannedTask, Problem)> {
        let route = item.route.as_deref().or(into);
        let named = route.map(|route| PathBuf::from(route_label(route)));
        let archive = named
            .as_deref()
            .and_then(|path| self.notes.archive_of(path));
        let mut task = PlannedTask {
            title: item.title.clone(),
            block_id: item.block_id.clone(),
            route: route.map(str::to_owned),
            path: named.clone(),
            archive,
            state: TaskState::Always,
            agent: item.agent,
            waits_for: Vec::new(),
            existing: None,
        };
        let Some(block_id) = &item.block_id else {
            return Ok(task);
        };
        let path = named.unwrap_or_else(|| PathBuf::from(INBOX_FILE));
        task.state = TaskState::Missing;
        match self.notes.find(&path, block_id) {
            Ok(Some(found)) => {
                task.state = match found.standing {
                    Standing::Open => TaskState::Open,
                    Standing::Closed => TaskState::Closed,
                    Standing::Archived => TaskState::Archived,
                };
                task.existing = Some(found);
                Ok(task)
            }
            Ok(None) => Ok(task),
            Err(problem) => Err((task, problem)),
        }
    }

    /// Rows of tasks to add whose ID a line of the note has already. A task
    /// that exists keeps its rows, so theirs are not looked up.
    fn taken_rows(
        &mut self,
        template: &TaskTemplate,
        items: &[Item],
        tasks: &[PlannedTask],
    ) -> Vec<Problem> {
        let mut problems = Vec::new();
        for (item, task) in items.iter().zip(tasks) {
            if !task.state.is_added() {
                continue;
            }
            let path = task.path.as_deref().unwrap_or(Path::new(INBOX_FILE));
            for row in &item.rows {
                let id = &row.block_id;
                let Some(line) = self.notes.line_with(path, id) else {
                    continue;
                };
                // The name is for the config, so it never holds a date.
                let free_name = match self.dated_name(&template.draft, row) {
                    Some(name) => {
                        let number = (2..).find(|number| {
                            let other = format!("{id}-{number}");
                            self.notes.line_with(path, &other).is_none()
                        });
                        format!("{name}-{}", number.unwrap_or(2))
                    }
                    None => format!("{id}-{{today}}"),
                };
                problems.push(Problem::new(
                    BLOCK_ID_IN_USE,
                    Some(row.line),
                    format!(
                        "`^{id}` is already used on line {line} of {}; try \
                         `^{free_name}`",
                        path.display(),
                    ),
                ));
            }
        }
        problems
    }

    /// The ID of `row` as `draft` spells it, if it has a date name.
    fn dated_name<'d>(
        &self,
        draft: &'d str,
        row: &NamedRow,
    ) -> Option<&'d str> {
        let line = draft.lines().nth(row.line - 1)?;
        let ids = line
            .split_whitespace()
            .filter_map(|word| word.strip_prefix('^'));
        ids.filter(|id| *id != row.block_id).find(|id| {
            dates::fill_dates(id, self.today)
                .is_ok_and(|filled| filled == row.block_id)
        })
    }

    /// The route of a note given as `gtd`, `gtd.md`, or a path in the vault.
    /// Capture writes only to notes at the top of the vault.
    fn route_of_note(&self, note: &str) -> Result<String, Problem> {
        let given = Path::new(note.trim());
        let relative = given.strip_prefix(self.bob_dir).unwrap_or(given);
        let name = relative.to_string_lossy();
        let stem = name.strip_suffix(".md").unwrap_or(&name);
        let route = stem.trim_start_matches("./").to_ascii_lowercase();
        let is_note = is_route_token(&route)
            && self.bob_dir.join(route_label(&route)).is_file();
        if is_note {
            return Ok(route);
        }
        Err(Problem::new(
            "into_not_a_home",
            None,
            format!(
                "{note:?} can't take these tasks; it is not a note at the top \
                 of the vault"
            ),
        ))
    }

    fn add_waits(&self, items: &[Item], tasks: &mut [PlannedTask]) {
        for (index, item) in items.iter().enumerate() {
            for link in &item.links {
                let (label, is_reversed) = match &link.kind {
                    LinkKind::WaitsOn => (DEPENDS_ON, false),
                    LinkKind::Blocks => (DEPENDS_ON, true),
                    LinkKind::Relation { direction, label } => {
                        let key = label.as_deref().map(relation_label_key);
                        let held = key.and_then(|key| self.waits.name_of(&key));
                        let Some(label) = held else {
                            continue;
                        };
                        (label, *direction == RelationDirection::From)
                    }
                };
                let task_end = |at: usize, tasks: &[PlannedTask]| WaitsFor {
                    label: label.to_owned(),
                    title: Some(tasks[at].title.clone()),
                    route: tasks[at].route.clone(),
                    block_id: tasks[at].block_id.clone(),
                };
                match &link.target {
                    LinkTarget::InDraft(id) => {
                        let Some(other) = item_named(items, id) else {
                            continue;
                        };
                        let (waiting, first) = if is_reversed {
                            (other, index)
                        } else {
                            (index, other)
                        };
                        let first = task_end(first, tasks);
                        tasks[waiting].waits_for.push(first);
                    }
                    LinkTarget::InVault { note, block_id } if !is_reversed => {
                        tasks[index].waits_for.push(WaitsFor {
                            label: label.to_owned(),
                            title: None,
                            route: Some(note.clone()),
                            block_id: Some(block_id.clone()),
                        });
                    }
                    LinkTarget::InVault { .. } | LinkTarget::Previous => {}
                }
            }
        }
    }

    /// Tasks can be added only once when their ID, or the ID of one of their
    /// rows, is the same on another day.
    fn undated_ids(
        &self,
        template: &TaskTemplate,
        items: &[Item],
    ) -> Vec<Problem> {
        let has_id =
            |item: &Item| item.block_id.is_some() || !item.rows.is_empty();
        if !items.iter().any(has_id) {
            return Vec::new();
        }
        let another = self.today.checked_add_days(ANOTHER_DAY);
        let read = another.and_then(|day| self.read(&template.draft, day).ok());
        let Some((_, draft)) = read else {
            return Vec::new();
        };
        let undated = |id: &str, line, task| {
            Problem::new(
                "id_without_date",
                Some(line),
                format!(
                    "`^{id}` has no date in it, so {task} can be added only \
                     once, ever"
                ),
            )
        };
        let mut warnings = Vec::new();
        for (item, later) in items.iter().zip(&draft.items) {
            if let Some(id) = &item.block_id
                && later.block_id.as_ref() == Some(id)
            {
                warnings.push(undated(id, item.line, "this task"));
            }
            for (row, later) in item.rows.iter().zip(&later.rows) {
                if row.block_id == later.block_id {
                    let task = "the task with this row";
                    warnings.push(undated(&row.block_id, row.line, task));
                }
            }
        }
        warnings
    }

    /// The draft that adds what `plan` misses, empty when that is nothing.
    pub(crate) fn draft(&self, plan: &TemplatePlan) -> Result<String, Problem> {
        draft::remaining(&self.grammar, plan)
    }

    /// The spans `bob capture-parse` reports for a draft.
    pub(crate) fn spans(&self, draft: &str) -> Vec<CaptureParseSpan> {
        self.grammar.spans(draft)
    }
}

/// The item whose task has the ID `id`.
fn item_named(items: &[Item], id: &str) -> Option<usize> {
    items.iter().position(|item| {
        let own = item.block_id.as_deref();
        own.is_some_and(|own| own.eq_ignore_ascii_case(id))
    })
}

/// Two tasks of one template under one ID in one note.
fn shared_ids(items: &[Item], tasks: &[PlannedTask]) -> Vec<Problem> {
    let same = |a: &PlannedTask, b: &PlannedTask| {
        a.path == b.path
            && match (&a.block_id, &b.block_id) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                _ => false,
            }
    };
    tasks
        .iter()
        .enumerate()
        .filter(|(at, task)| tasks[..*at].iter().any(|other| same(other, task)))
        .map(|(at, task)| {
            Problem::new(
                "duplicate_id",
                Some(items[at].line),
                format!(
                    "another task of this template is `^{}` too",
                    task.block_id.as_deref().unwrap_or_default()
                ),
            )
        })
        .collect()
}
