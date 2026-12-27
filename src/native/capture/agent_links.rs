//! The link in today's note that a task gets when a capture tags it `#agent`.
//!
//! Contract: `docs/agents.md` § Today links. [`today::plan`] decides whether
//! and where. This side finds the tasks, tells the planner what holds them,
//! and stages the outcome with the rest of the draft, so a preview and its
//! capture write the same bytes. Tagging a task here is a pull by hand: a
//! linked task is raised to Next and confirmed like one you link yourself.
//!
//! Nothing here may fail a capture. A task that cannot be linked now keeps
//! its tag, and `bob agents today` looks again when its agent starts.

use std::cell::LazyCell;

use super::{
    agent_needs::{AgentNeedJson, AgentNeeds},
    *,
};
use crate::native::{
    agents::{
        requests::has_open_id,
        today::{self, Candidate, DayLink, Outcome, Standing, TodayInput},
        today_cli::{locator, MULTIPLE_RUNNING_WARNING},
        today_receipt::{self, Recorder},
    },
    snooze::{cli as snooze_cli, state::TaskIdentity},
    style::pad_right,
    task_complete::{
        is_inbox_note, req_writes::ReqWritePlan,
        successors::inbox_note_index_free_result,
    },
    task_log_stamp::task_log_stamp,
    task_todos::{
        card::ArmGesture,
        confirm::{ArmedTask, TaskOrigin},
    },
};

/// Where the plan count starts on a link's line.
const PLAN_COLUMN: usize = 40;

/// What the capture did about today for the tasks it newly tags.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct AgentLinks {
    /// The day the links were planned for.
    day: Option<NaiveDate>,
    links: Vec<AgentLink>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AgentLink {
    link: DayLink,
    /// The item that wrote or edited the task, when one item stands for it.
    item: Option<usize>,
}

impl AgentLinks {
    fn linked(&self) -> impl Iterator<Item = &AgentLink> {
        self.links
            .iter()
            .filter(|link| link.link.outcome == Outcome::Linked)
    }

    pub(super) fn changed_day(&self) -> bool {
        self.linked().next().is_some()
    }
}

/// One task that the staged notes newly tag `#agent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TaggedTask {
    pub(super) armed: ArmedTask,
    /// The draft adds the tag. Otherwise it reopens or splits a task that
    /// had it.
    pub(super) by_draft: bool,
    /// The task ends up in an inbox, where no agent may take it from.
    pub(super) in_inbox: bool,
    /// An `inbox_route` candidate asks for its new home.
    pub(super) has_route: bool,
}

impl TaggedTask {
    pub(super) fn is_new(&self) -> bool {
        matches!(self.armed.origin, TaskOrigin::New { .. })
    }

    /// What a link in today's note can name, once nothing is missing.
    fn linkable(self) -> Option<TaskIdentity> {
        if self.by_draft && self.in_inbox {
            return None;
        }
        Some(TaskIdentity {
            route: PathBuf::from(self.armed.path),
            block_id: self.armed.block_id?,
        })
    }
}

/// `agent_handoff` on every success.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct AgentHandoffJson {
    pub(super) supported: bool,
    /// What a tagged task still has to be given.
    pub(super) needs: Vec<AgentNeedJson>,
    pub(super) day_links: Vec<AgentDayLinkJson>,
}

/// What today's note says, or will say, about one newly tagged task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct AgentDayLinkJson {
    /// `note:block-id`, for `bob agents today -t`.
    pub(super) task: String,
    pub(super) outcome: &'static str,
    /// The Pomodoro the link is under; null when it has no name.
    pub(super) pomodoro: Option<String>,
    /// Whether this capture adds that Pomodoro too.
    pub(super) created: bool,
    pub(super) text: Option<String>,
    #[serde(skip)]
    kind: Outcome,
    #[serde(skip)]
    item: Option<usize>,
}

impl AgentHandoffJson {
    pub(super) fn new(
        needs: &AgentNeeds,
        links: &AgentLinks,
        dry_run: bool,
    ) -> Self {
        let day_links = links
            .links
            .iter()
            .map(|AgentLink { link, item }| AgentDayLinkJson {
                task: locator(&link.identity),
                outcome: link.outcome.as_str(),
                pomodoro: link.pomodoro.clone(),
                created: link.created,
                text: link.text(!dry_run),
                kind: link.outcome,
                item: *item,
            })
            .collect();
        Self {
            supported: true,
            needs: needs.needs.clone(),
            day_links,
        }
    }
}

/// Link every one of the `tagged` tasks that has all it needs.
///
/// Runs once every task is in its final note, so that its type and its link
/// come from there.
#[allow(clippy::too_many_arguments)]
pub(super) fn link_tagged_tasks(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    tagged: Vec<TaggedTask>,
    routed: &[RoutedTaskMove],
    ctx: &DependencyContext,
    themes: &mut CaptureTaskThemeContext,
    day_file: &Path,
    now: chrono::NaiveDateTime,
    items: &mut [PlannedCaptureItem],
    warnings: &mut Vec<CaptureWarning>,
) -> AgentLinks {
    let tagged: Vec<TaskIdentity> = tagged
        .into_iter()
        .filter_map(TaggedTask::linkable)
        .collect();
    if tagged.is_empty() {
        return AgentLinks::default();
    }
    let today = now.date();
    // Without the plan settings a link could end up under the wrong type.
    // They have to be read before any task's type is.
    let exempt = themes.exempt_types(warnings);
    let tasks: Vec<Candidate> = tagged
        .into_iter()
        .map(|task| {
            candidate(task, planner, bob_dir, day_file, ctx, themes, today)
        })
        .collect();
    let day_path = day_file.strip_prefix(bob_dir).unwrap_or(day_file);
    let day = exempt
        .is_some()
        .then(|| todays_note(planner, day_file, today))
        .flatten();
    let plan = today::plan(&TodayInput {
        day_path,
        day: day.as_deref(),
        notes: &super::dependencies::staged_note_index(ctx, planner, bob_dir),
        exempt: &exempt.unwrap_or_default(),
        had: &today_receipt::had(bob_dir, today),
        tasks: &tasks,
    });
    let mut links = plan.links;
    if let Some(updated) = plan.day.filter(|text| day.as_ref() != Some(text))
        && planner.stage(day_file, updated).is_err()
    {
        for link in &mut links {
            if link.outcome == Outcome::Linked {
                *link = link.deferred("note_missing");
            }
        }
    }
    if links
        .iter()
        .any(|link| link.reason == Some("multiple_open_timed"))
    {
        warnings.push(MULTIPLE_RUNNING_WARNING.to_owned().into());
    }
    let links = links
        .into_iter()
        .map(|link| {
            let item = items
                .iter()
                .position(|item| stands_for(&item.result, &link, routed));
            if link.outcome == Outcome::Linked {
                raise(&link.identity, planner, bob_dir, ctx, now);
                if let Some(item) = item {
                    refresh(
                        &mut items[item].result,
                        &link.identity,
                        planner,
                        bob_dir,
                        ctx,
                    );
                }
            }
            AgentLink { link, item }
        })
        .collect();
    AgentLinks {
        day: Some(today),
        links,
    }
}

/// The type agreement renamed a Pomodoro. Report each link under the name
/// that its Pomodoro ends up with.
pub(super) fn follow_renames(
    links: &mut AgentLinks,
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    day_file: &Path,
    ctx: &DependencyContext,
) {
    if links.links.is_empty() {
        return;
    }
    if let Some(day) = planner.peek_text(day_file) {
        today::follow_renames(
            links.links.iter_mut().map(|link| &mut link.link),
            &day,
            day_file.strip_prefix(bob_dir).unwrap_or(day_file),
            &super::dependencies::staged_note_index(ctx, planner, bob_dir),
        );
    }
}

/// The tasks that the staged notes newly tag, in note and line order. A
/// requirement that was tagged before it became a task is not one.
/// `is_typed` says whether the draft adds the tag anywhere.
pub(super) fn tagged_tasks(
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    draft: &str,
    is_typed: bool,
    req_writes: &ReqWritePlan,
    ctx: &DependencyContext,
) -> Vec<TaggedTask> {
    let edits: Vec<NoteEdit<'_>> = planner
        .files
        .iter()
        .filter(|file| file.present && file.current != file.original)
        .map(|file| NoteEdit {
            path: &file.path,
            before: &file.original,
            after: &file.current,
        })
        .filter(|edit| edit.mentions_agent() && edit.adds_agent_line())
        .collect();
    if edits.is_empty() {
        return Vec::new();
    }
    let index = LazyCell::new(|| {
        super::dependencies::staged_note_index(ctx, planner, bob_dir)
    });
    let is_inbox = |note: &str| {
        let relative = Path::new(note);
        let text = planner.peek_text(&bob_dir.join(relative));
        let text = text.unwrap_or_default();
        note == INBOX_FILE
            || inbox_note_index_free_result(relative, &text)
                .unwrap_or_else(|| is_inbox_note(relative, &text, &index))
    };
    newly_armed(
        &edits,
        &planner.task_lineage(draft),
        req_writes,
        bob_dir,
        ctx.settings(),
    )
    .into_iter()
    .filter(|task| task.gesture == ArmGesture::Arm)
    .map(|armed| TaggedTask {
        by_draft: is_typed
            && !matches!(
                armed.origin,
                TaskOrigin::Existing { tagged: true, .. }
            ),
        in_inbox: is_inbox(&armed.path),
        has_route: false,
        armed,
    })
    .collect()
}

/// What the planner has to know about one task, read from the staged notes.
fn candidate(
    identity: TaskIdentity,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    day_file: &Path,
    ctx: &DependencyContext,
    themes: &mut CaptureTaskThemeContext,
    today: NaiveDate,
) -> Candidate {
    let path = bob_dir.join(&identity.route);
    let text = planner.peek_text(&path).unwrap_or_default();
    let scan = note_tasks::scan(&text, ctx.settings());
    let found = match scan.by_block_id(&identity.block_id) {
        BlockIdLookup::Found(task) => text
            .lines()
            .nth(task.line_index)
            .map(|line| (task.status_symbol, line)),
        _ => None,
    };
    let Some((status, line)) = found else {
        return Candidate {
            identity,
            standing: Standing::Missing,
            link_text: String::new(),
            type_key: None,
            type_name: None,
        };
    };
    let standing = |is_open: &dyn Fn(&str) -> bool| {
        Standing::of(status, line, &identity.block_id, today, is_open)
    };
    // The link guard reads prerequisite links and projects, own and
    // inherited, from the notes as this draft leaves them. It loads every
    // note when the task waits for others, so their IDs can be looked up.
    let own = standing(&|_| false);
    let is_held = own == Standing::Open
        && (!matches!(
            assess_link_target(
                ctx,
                planner,
                bob_dir,
                &identity.route,
                &identity.block_id,
                today,
            ),
            Ok(LinkGuardVerdict::Link)
        ) || standing(&|id| {
            planner
                .loaded_notes(bob_dir)
                .any(|(_, note)| has_open_id(note, ctx.settings(), id))
        }) == Standing::Blocked);
    let (type_key, type_name) =
        themes.link_type(planner, &identity.route, line).unzip();
    let target = if path == day_file {
        String::new()
    } else {
        snooze_cli::route_target(&identity.route)
    };
    Candidate {
        link_text: format!("[[{target}#^{}]]", identity.block_id),
        standing: if is_held { Standing::Blocked } else { own },
        identity,
        type_key,
        type_name,
    }
}

/// Today's note as staged, or `None` while there is none for `today`.
fn todays_note(
    planner: &mut CaptureBatchPlanner,
    day_file: &Path,
    today: NaiveDate,
) -> Option<String> {
    let is_other_day = day_file
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(pomodoro::parse_day_file_date)
        .is_some_and(|date| date != today);
    if is_other_day {
        return None;
    }
    planner.current_contents(day_file).ok().flatten()
}

/// Make the task Next and confirm it, as a link you type does.
fn raise(
    task: &TaskIdentity,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
    now: chrono::NaiveDateTime,
) {
    let path = bob_dir.join(&task.route);
    let Some(text) = planner.peek_text(&path) else {
        return;
    };
    let scan = note_tasks::scan(&text, ctx.settings());
    let BlockIdLookup::Found(found) = scan.by_block_id(&task.block_id) else {
        return;
    };
    let plan = capture_task_toggle::plan_task_link(
        &text,
        &task.route,
        found.line_index,
        now.date(),
        &task_log_stamp(now),
    );
    if let Some(plan) = plan {
        // The note is staged already, so this cannot fail to load it.
        let _ = planner.stage(&path, plan.content);
    }
}

/// Whether `item` is about the task of `link`, wherever it was moved.
fn stands_for(
    item: &CaptureItemResult,
    link: &DayLink,
    routed: &[RoutedTaskMove],
) -> bool {
    let (note, block_id) = match super::open_notes::routed_landing(routed, item)
    {
        Some(landing) => {
            (&landing.dest_relative, landing.new_block_id.as_ref())
        }
        None => (&item.relative_target, item.block_id.as_ref()),
    };
    block_id == Some(&link.identity.block_id)
        && Path::new(note) == link.identity.route
}

/// Show the raised task on the item that edits it. The items that create a
/// task are refreshed with every other created task.
fn refresh(
    item: &mut CaptureItemResult,
    task: &TaskIdentity,
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
) {
    let Some(text) = planner.peek_text(&bob_dir.join(&task.route)) else {
        return;
    };
    let scan = note_tasks::scan(&text, ctx.settings());
    let BlockIdLookup::Found(task) = scan.by_block_id(&task.block_id) else {
        return;
    };
    match item.kind {
        "task_tag" | "task_sase_block" => {
            item.task_line = text
                .lines()
                .nth(task.line_index)
                .unwrap_or_default()
                .to_owned();
        }
        "sub_bullet" => {
            item.parent_status_symbol = Some(task.status_symbol);
            item.parent_status_name = Some(task.status_name.clone());
        }
        _ => {}
    }
}

/// Today's note is written. Remember which tasks it has, so that a link
/// somebody removes stays removed. Returns the warning when that fails.
pub(super) fn remember(
    bob_dir: &Path,
    links: &AgentLinks,
) -> Option<CaptureWarning> {
    let day = links.day?;
    let had: Vec<&TaskIdentity> = links
        .links
        .iter()
        .map(|link| &link.link)
        .filter(|link| link.is_in_today())
        .map(|link| &link.identity)
        .collect();
    if had.is_empty() {
        return None;
    }
    let now = match snooze_cli::clock_now() {
        Ok(now) => now.rfc3339,
        Err(error) => return Some(error.message.into()),
    };
    today_receipt::record(bob_dir, day, &now, Recorder::Capture, had)
        .err()
        .map(CaptureWarning::from)
}

/// Print what today's note says about the tasks of one item, or with `None`
/// about the tasks that no item stands for.
pub(super) fn print_day_links(result: &CaptureResult, item: Option<usize>) {
    let styler = Styler::detect();
    for (index, link) in result.agent_handoff.day_links.iter().enumerate() {
        let Some(text) = link.text.as_deref().filter(|_| link.item == item)
        else {
            continue;
        };
        if is_said_by_item(result, link) {
            continue;
        }
        let count = plan_count(result)
            .filter(|_| last_linked(result) == Some(index))
            .map(|(count, is_over)| {
                let gap = pad_right(text, PLAN_COLUMN);
                let gap = " ".repeat(gap.len().saturating_sub(text.len()));
                let count = if is_over {
                    styler.yellow(&count)
                } else {
                    styler.dim(&count)
                };
                format!("{gap}  {count}")
            })
            .unwrap_or_default();
        let task = match item {
            Some(_) => String::new(),
            None => format!("{}  ", styler.dim(&link.task)),
        };
        println!("  {task}{}{count}", link.kind.paint(text, &styler));
    }
}

/// Whether the item's own lines already say where the task is in today.
fn is_said_by_item(result: &CaptureResult, link: &AgentDayLinkJson) -> bool {
    let items = result.items();
    link.kind == Outcome::Present
        && link
            .item
            .and_then(|item| items.get(item))
            .is_some_and(|item| {
                item.pomodoro_link_destination.is_some()
                    || item.snooze.is_some()
            })
}

fn last_linked(result: &CaptureResult) -> Option<usize> {
    result
        .agent_handoff
        .day_links
        .iter()
        .rposition(|link| link.kind == Outcome::Linked)
}

/// The change to the plan's link count, once an agent link made one, and
/// whether it is over the limit. It takes the place of the `plan` line.
pub(super) fn plan_count(result: &CaptureResult) -> Option<(String, bool)> {
    last_linked(result)?;
    let links = &result.plan_budget.as_ref()?.links;
    (links.count != links.before).then(|| {
        (
            format!("plan {} → {} of {}", links.before, links.count, links.cap),
            links.over,
        )
    })
}
