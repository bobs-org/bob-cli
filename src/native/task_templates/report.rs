//! The JSON and the human text of `bob templates`.

use std::path::PathBuf;

use serde::Serialize;

use super::{
    add::Addition, PlannedTask, Problem, TaskPlace, TaskState, TemplatePlan,
    WaitsFor,
};
use crate::native::{
    capture_parse::CaptureParseSpan,
    style::{display_width, pad_right, Styler},
};

const SCHEMA_VERSION: u32 = 1;

/// `bob templates list -f json`.
#[derive(Debug, Serialize)]
pub(super) struct ListJson<'a> {
    ok: bool,
    schema_version: u32,
    today: String,
    warnings: &'a [String],
    templates: Vec<TemplateJson<'a>>,
}

/// `bob templates check -f json`: the list, with its verdict.
#[derive(Debug, Serialize)]
pub(super) struct CheckJson<'a> {
    /// No template is refused and no entry was skipped. Warnings of a
    /// template do not count.
    clean: bool,
    #[serde(flatten)]
    list: ListJson<'a>,
}

/// `bob templates show -f json`.
#[derive(Debug, Serialize)]
pub(super) struct ShowJson<'a> {
    ok: bool,
    schema_version: u32,
    today: String,
    warnings: &'a [String],
    template: ShownTemplateJson<'a>,
}

/// `bob templates add -f json`.
#[derive(Debug, Serialize)]
pub(super) struct AddJson<'a> {
    ok: bool,
    schema_version: u32,
    today: String,
    /// Mistakes in the config block, then what capture warned about.
    warnings: Vec<&'a str>,
    dry_run: bool,
    template: TemplateNameJson<'a>,
    added: Vec<TaskJson<'a>>,
    existing: Vec<TaskJson<'a>>,
    dropped_links: Vec<DroppedLinkJson<'a>>,
    /// The template's last task that exists by now.
    open: Option<TaskPlace>,
}

#[derive(Debug, Serialize)]
struct TemplateNameJson<'a> {
    id: &'a str,
    name: &'a str,
    key: Option<char>,
    agents: bool,
}

#[derive(Debug, Serialize)]
struct DroppedLinkJson<'a> {
    /// The added task that would have had the link.
    title: &'a str,
    block_id: Option<&'a str>,
    link: &'a str,
    to: FinishedTaskJson<'a>,
}

#[derive(Debug, Serialize)]
struct FinishedTaskJson<'a> {
    title: &'a str,
    block_id: Option<&'a str>,
    state: TaskState,
}

#[derive(Debug, Serialize)]
struct TemplateJson<'a> {
    id: &'a str,
    name: &'a str,
    key: Option<char>,
    agents: bool,
    problems: &'a [Problem],
    warnings: &'a [Problem],
    tasks: Vec<TaskJson<'a>>,
}

#[derive(Debug, Serialize)]
struct ShownTemplateJson<'a> {
    #[serde(flatten)]
    template: TemplateJson<'a>,
    draft: &'a str,
    /// How many tasks the draft adds.
    missing: usize,
    spans: Vec<CaptureParseSpan>,
    /// The last task that exists.
    open: Option<TaskPlace>,
}

#[derive(Debug, Serialize)]
struct TaskJson<'a> {
    title: &'a str,
    block_id: Option<&'a str>,
    route: Option<&'a str>,
    path: Option<&'a PathBuf>,
    archive: Option<&'a PathBuf>,
    state: TaskState,
    agent: bool,
    waits_for: &'a [WaitsFor],
}

/// `ok: false` with the refused template's problems, if it has any.
#[derive(Debug, Serialize)]
pub(super) struct ErrorJson<'a> {
    pub(super) ok: bool,
    pub(super) code: &'a str,
    pub(super) error: &'a str,
    #[serde(skip_serializing_if = "<[Problem]>::is_empty")]
    pub(super) problems: &'a [Problem],
}

/// What every report says about the config behind it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Shelf<'a> {
    pub(super) today: chrono::NaiveDate,
    /// Mistakes in the config block itself.
    pub(super) warnings: &'a [String],
}

impl<'a> ListJson<'a> {
    pub(super) fn new(shelf: Shelf<'a>, plans: &'a [TemplatePlan]) -> Self {
        Self {
            ok: true,
            schema_version: SCHEMA_VERSION,
            today: shelf.today.to_string(),
            warnings: shelf.warnings,
            templates: plans.iter().map(TemplateJson::new).collect(),
        }
    }
}

impl<'a> CheckJson<'a> {
    pub(super) fn new(shelf: Shelf<'a>, plans: &'a [TemplatePlan]) -> Self {
        Self {
            clean: is_clean(shelf, plans),
            list: ListJson::new(shelf, plans),
        }
    }
}

impl<'a> ShowJson<'a> {
    pub(super) fn new(
        shelf: Shelf<'a>,
        plan: &'a TemplatePlan,
        draft: &'a str,
        spans: Vec<CaptureParseSpan>,
    ) -> Self {
        Self {
            ok: true,
            schema_version: SCHEMA_VERSION,
            today: shelf.today.to_string(),
            warnings: shelf.warnings,
            template: ShownTemplateJson {
                template: TemplateJson::new(plan),
                draft,
                missing: plan.missing(),
                spans,
                open: plan.last_existing(),
            },
        }
    }
}

impl<'a> AddJson<'a> {
    pub(super) fn new(shelf: Shelf<'a>, addition: &'a Addition) -> Self {
        let Addition { plan, .. } = addition;
        let template = &plan.template;
        let warnings = shelf.warnings.iter().chain(&addition.warnings);
        let (added, existing): (Vec<_>, Vec<_>) =
            plan.tasks.iter().partition(|task| task.state.is_added());
        let added_task = |task: &'a PlannedTask| {
            let row = TaskJson::new(task);
            if addition.is_dry_run {
                return row;
            }
            TaskJson {
                state: TaskState::Open,
                ..row
            }
        };
        Self {
            ok: true,
            schema_version: SCHEMA_VERSION,
            today: shelf.today.to_string(),
            warnings: warnings.map(String::as_str).collect(),
            dry_run: addition.is_dry_run,
            template: TemplateNameJson {
                id: &template.id,
                name: &template.name,
                key: template.key,
                agents: plan.agents,
            },
            added: added.into_iter().map(added_task).collect(),
            existing: existing.into_iter().map(TaskJson::new).collect(),
            dropped_links: addition
                .dropped_links
                .iter()
                .map(|link| {
                    let task = &plan.tasks[link.task];
                    let target = &plan.tasks[link.target];
                    DroppedLinkJson {
                        title: &task.title,
                        block_id: task.block_id.as_deref(),
                        link: &link.marker,
                        to: FinishedTaskJson {
                            title: &target.title,
                            block_id: target.block_id.as_deref(),
                            state: target.state,
                        },
                    }
                })
                .collect(),
            open: addition.open(),
        }
    }
}

impl<'a> TemplateJson<'a> {
    fn new(plan: &'a TemplatePlan) -> Self {
        Self {
            id: &plan.template.id,
            name: &plan.template.name,
            key: plan.template.key,
            agents: plan.agents,
            problems: &plan.problems,
            warnings: &plan.warnings,
            tasks: plan.tasks.iter().map(TaskJson::new).collect(),
        }
    }
}

impl<'a> TaskJson<'a> {
    fn new(task: &'a PlannedTask) -> Self {
        Self {
            title: &task.title,
            block_id: task.block_id.as_deref(),
            route: task.route.as_deref(),
            path: task.path.as_ref(),
            archive: task.archive.as_ref(),
            state: task.state,
            agent: task.agent,
            waits_for: &task.waits_for,
        }
    }
}

pub(super) fn is_clean(shelf: Shelf<'_>, plans: &[TemplatePlan]) -> bool {
    shelf.warnings.is_empty()
        && plans.iter().all(|plan| plan.problems.is_empty())
}

/// `＋ 2`, `＋ 1 of 2`, `✓ already added` or `⊘ can't add`.
fn state_text(plan: &TemplatePlan, styler: &Styler) -> String {
    let (missing, all) = (plan.missing(), plan.tasks.len());
    if !plan.problems.is_empty() {
        styler.red("⊘ can't add")
    } else if missing == 0 {
        styler.green("✓ already added")
    } else if missing == all {
        styler.cyan(&format!("＋ {missing}"))
    } else {
        styler.cyan(&format!("＋ {missing} of {all}"))
    }
}

/// The human list.
pub(super) fn list_text(
    shelf: Shelf<'_>,
    plans: &[TemplatePlan],
    styler: &Styler,
) -> String {
    let mut lines = vec![heading("Task templates", shelf, styler)];
    if plans.is_empty() {
        lines.push(String::new());
        lines.push(
            "No templates yet. Add one to that file, for example:".into(),
        );
        lines.push(String::new());
        lines.extend(EXAMPLE.lines().map(|line| styler.dim(line)));
        return finish(lines);
    }
    let width = plans
        .iter()
        .map(|plan| display_width(&plan.template.name))
        .max()
        .unwrap_or_default();
    for plan in plans {
        lines.push(String::new());
        let key = plan.template.key.unwrap_or(' ');
        lines.push(format!(
            "  {}  {}  {}  {}",
            styler.yellow(&key.to_string()),
            styler.bold(&pad_right(&plan.template.name, width)),
            state_text(plan, styler),
            styler.dim(&plan.template.id),
        ));
        lines.extend(task_lines(plan, styler));
        lines.extend(problem_lines(plan, styler));
    }
    finish(lines)
}

/// The human check: every template with what is wrong with it.
pub(super) fn check_text(
    shelf: Shelf<'_>,
    plans: &[TemplatePlan],
    styler: &Styler,
) -> String {
    let mut lines = vec![heading("Task templates", shelf, styler)];
    lines.push(String::new());
    for plan in plans {
        let mark = if !plan.problems.is_empty() {
            styler.red("⊘")
        } else if !plan.warnings.is_empty() {
            styler.yellow("!")
        } else {
            styler.green("✓")
        };
        lines.push(format!(
            "  {mark} {}  {}",
            styler.bold(&plan.template.name),
            styler.dim(&plan.template.id)
        ));
        lines.extend(problem_lines(plan, styler));
    }
    let refused = plans
        .iter()
        .filter(|plan| !plan.problems.is_empty())
        .count();
    let warned: usize = plans.iter().map(|plan| plan.warnings.len()).sum();
    let mut counts = vec![counted(plans.len(), "template")];
    if refused > 0 {
        counts.push(format!("{refused} refused"));
    }
    if !shelf.warnings.is_empty() {
        counts.push(counted(shelf.warnings.len(), "config mistake"));
    }
    if warned > 0 {
        counts.push(counted(warned, "warning"));
    }
    if !plans.is_empty() {
        lines.push(String::new());
    }
    let verdict = if is_clean(shelf, plans) {
        styler.green("✓")
    } else {
        styler.red("✗")
    };
    let joint = format!(" {} ", styler.separator());
    lines.push(format!("{verdict} {}", counts.join(&joint)));
    finish(lines)
}

/// What `add` did: `✓ Week review · added 1 of 2 · starts an agent`, and each
/// task under it.
pub(super) fn add_text(addition: &Addition, styler: &Styler) -> String {
    let plan = &addition.plan;
    let (missing, all) = (plan.missing(), plan.tasks.len());
    let mut facts = Vec::new();
    if missing == 0 {
        facts.push("already added".to_owned());
    } else {
        let verb = if addition.is_dry_run {
            "would add"
        } else {
            "added"
        };
        facts.push(if missing == all {
            format!("{verb} {missing}")
        } else {
            format!("{verb} {missing} of {all}")
        });
    }
    match addition.agents() {
        0 => {}
        1 => facts.push("starts an agent".to_owned()),
        agents => facts.push(format!("starts {agents} agents")),
    }
    let mark = if addition.is_dry_run && missing > 0 {
        styler.cyan("＋")
    } else {
        styler.green("✓")
    };
    let dot = styler.separator();
    let mut lines = vec![format!(
        "{mark} {} {}",
        styler.bold(&plan.template.name),
        styler.dim(&format!("{dot} {}", facts.join(&format!(" {dot} "))))
    )];
    lines.extend(task_lines(plan, styler));
    for link in &addition.dropped_links {
        let target = &plan.tasks[link.target];
        let state = if target.state == TaskState::Archived {
            "archived"
        } else {
            "closed"
        };
        lines.push(styler.dim(&format!(
            "     {} has no link to {}, which is {state}",
            plan.tasks[link.task].title, target.title
        )));
    }
    let mut day_links: Vec<&String> = addition.day_links.iter().collect();
    day_links.dedup();
    lines.extend(
        day_links
            .into_iter()
            .map(|link| styler.dim(&format!("     {link}"))),
    );
    finish(lines)
}

/// What the empty list tells people to write.
pub(super) const EXAMPLE: &str = "  task_templates:
    - id: walk
      name: Take a walk
      key: w
      draft: Take a walk @health^walk-{today}";

fn heading(title: &str, shelf: Shelf<'_>, styler: &Styler) -> String {
    let dot = styler.separator();
    let today = shelf.today;
    let config = crate::native::config::display_config_path();
    format!(
        "{} {}",
        styler.bold(title),
        styler.dim(&format!("{dot} {today} {dot} {config}"))
    )
}

fn task_lines(plan: &TemplatePlan, styler: &Styler) -> Vec<String> {
    let width = plan
        .tasks
        .iter()
        .map(|task| display_width(&task.title))
        .max()
        .unwrap_or_default();
    let dot = styler.separator();
    let task_line = |task: &PlannedTask| {
        let mark = if task.state.is_added() {
            styler.cyan("＋")
        } else {
            // As wide as the full-width plus.
            styler.green("✓ ")
        };
        let mut facts = vec![task.route.clone().unwrap_or("inbox".into())];
        match task.state {
            TaskState::Closed => facts.push("closed".into()),
            TaskState::Archived => facts.push("archived".into()),
            TaskState::Always => facts.push("new every time".into()),
            TaskState::Missing | TaskState::Open => {}
        }
        facts.extend(task.waits_for.iter().map(wait_text));
        format!(
            "     {mark} {}  {}",
            pad_right(&task.title, width),
            styler.dim(&facts.join(&format!(" {dot} ")))
        )
    };
    plan.tasks.iter().map(task_line).collect()
}

/// `starts after Summarize 2026-12-27`.
fn wait_text(wait: &WaitsFor) -> String {
    let place = || {
        let route = wait.route.as_deref().unwrap_or_default();
        let id = wait.block_id.as_deref().unwrap_or_default();
        format!("{route}:{id}")
    };
    let title = wait.title.clone().unwrap_or_else(place);
    format!("{} {title}", wait.label)
}

pub(super) fn problem_lines(
    plan: &TemplatePlan,
    styler: &Styler,
) -> Vec<String> {
    let line_of = |problem: &Problem| match problem.line {
        Some(line) => format!("line {line}: {}", problem.message),
        None => problem.message.clone(),
    };
    let problems = plan
        .problems
        .iter()
        .map(|found| format!("     {} {}", styler.red("⊘"), line_of(found)));
    let warnings = plan
        .warnings
        .iter()
        .map(|found| format!("     {} {}", styler.yellow("!"), line_of(found)));
    problems.chain(warnings).collect()
}

/// A draft as text, with its markers colored where the terminal has color.
pub(super) fn draft_text(
    draft: &str,
    spans: &[CaptureParseSpan],
    styler: &Styler,
) -> String {
    if draft.is_empty() {
        return String::new();
    }
    let mut text = String::with_capacity(draft.len() + 1);
    let mut at = 0;
    for span in spans {
        if span.start < at {
            continue;
        }
        let Some(token) = draft.get(span.start..span.end) else {
            continue;
        };
        text.push_str(&draft[at..span.start]);
        text.push_str(&paint(span.kind.label(), token, styler));
        at = span.end;
    }
    text.push_str(&draft[at..]);
    text.push('\n');
    text
}

fn paint(kind: &str, token: &str, styler: &Styler) -> String {
    if kind.ends_with("route") {
        styler.cyan(token)
    } else if kind.ends_with("block_id") {
        styler.yellow(token)
    } else if kind == "sase_block_payload" {
        styler.dim(token)
    } else {
        styler.blue(token)
    }
}

fn counted(count: usize, noun: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{plural}")
}

fn finish(lines: Vec<String>) -> String {
    let mut text = lines.join("\n");
    text.push('\n');
    text
}
