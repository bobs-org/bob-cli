//! What a task still needs before a capture may tag it `#agent`.
//!
//! Contract: `docs/capture.md` § A home and a name for an agent. An agent
//! gets a task with a home outside the inboxes and a block ID, so that
//! today's note can link it. A dry run says what is missing and where the
//! answer goes in the draft. A real run is refused until it is there.
//!
//! A new task gets its answer in the draft. A task that already sits in an
//! inbox gets it from its `inbox_route` candidate, which is `required`.
//!
//! The grammar has many places for a marker, and a wrong one would change
//! the title, a recipe, or a neighbour. So each [`Place`] is tried first: the
//! draft with the answer in it has to parse to the same items, with nothing
//! but the answer added.

use std::ops::Range;

use super::*;
use crate::native::{
    agent_tags,
    capture_block_ids::{self, BlockIdMarkerRange, BlockIdSplice, UsedBlockId},
    capture_language::{
        before_sase_tail, tokenize_with_spans, SaseBlockIntent, SaseMachine,
    },
    task_todos::{confirm::ArmedTask, is_tagged},
};

/// The refusal of a draft that tags a task which still needs something.
pub(super) const AGENT_HOME_REQUIRED: &str = "agent_home_required";

/// Stands for the home that only Bryan can choose.
const ANY_HOME: &str = "<area-or-project>";
/// Stands for [`ANY_HOME`] while the draft is parsed, which takes a route.
const PROBE_HOME: &str = "area-or-project";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Missing {
    Home,
    BlockId,
}

/// One task of `agent_handoff.needs[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct AgentNeedJson {
    /// 1-based item of the draft, and the line its task starts on.
    pub(super) item: usize,
    pub(super) line: usize,
    pub(super) title: String,
    pub(super) missing: Vec<Missing>,
    /// The route the task has already. Null while its home is missing.
    pub(super) home: Option<String>,
    /// Free block IDs in that home, best first. Empty without a home.
    pub(super) suggestions: Vec<String>,
    /// Where the answer goes: `HOME`, `BLOCK-ID`, or `HOME^BLOCK-ID`, by
    /// what is missing. Null when the draft has no safe place for it.
    pub(super) splice: Option<BlockIdSplice>,
    pub(super) text: &'static str,
    /// The planned item to print this under.
    #[serde(skip)]
    planned: Option<usize>,
    /// The name that messages propose.
    #[serde(skip)]
    name: String,
    /// What to type, as in `@<area-or-project>^fix-nightly-sync`.
    #[serde(skip)]
    typed: String,
    #[serde(skip)]
    target: Option<Target>,
}

impl AgentNeedJson {
    fn lacks(&self, missing: Missing) -> bool {
        self.missing.contains(&missing)
    }
}

/// What the tagged tasks of one capture need.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct AgentNeeds {
    /// Whether the capture newly tags any task.
    tags: bool,
    pub(super) needs: Vec<AgentNeedJson>,
    /// The draft with every answer in it, for the refusal to end with.
    finished: Option<String>,
}

/// The draft, how this capture parses one like it, and what it planned.
pub(super) struct NeedsDraft<'a> {
    pub(super) text: &'a str,
    /// `--route` keeps every marker in the draft as text.
    pub(super) forced_route: Option<&'a str>,
    /// Another flag files the task, so the draft cannot name its home.
    pub(super) has_section: bool,
    /// Its tasks come from a template, so no place in it is one task's own.
    pub(super) is_template: bool,
    /// Only a real run is refused, and has to end with the finished draft.
    pub(super) is_dry_run: bool,
    pub(super) items: &'a [PlannedCaptureItem],
    /// The planned item of each parsed one.
    pub(super) item_at: &'a HashMap<usize, usize>,
    /// Parse a text, with a forced route or without.
    pub(super) parse: ParseDraft<'a>,
}

type ParseDraft<'a> =
    &'a dyn Fn(&str, Option<&str>) -> Option<Vec<ParsedCaptureItem>>;

impl NeedsDraft<'_> {
    fn position_of(&self, planned: usize) -> Option<usize> {
        let mut at = self.item_at.iter();
        at.find(|(_, item)| **item == planned)
            .map(|(position, _)| *position)
    }
}

/// The parsed item that writes a task, or the bullet of it that does.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    position: usize,
    /// The place of the bullet among the item's own, for a task in a new
    /// project or a subtask.
    row: Option<usize>,
}

/// What is missing, filled in.
#[derive(Debug, Clone, Copy)]
struct Answer<'a> {
    home: Option<&'a str>,
    block_id: Option<&'a str>,
}

impl Answer<'_> {
    fn text(self) -> String {
        match (self.home, self.block_id) {
            (Some(home), Some(id)) => format!("{home}^{id}"),
            (home, id) => home.or(id).unwrap_or_default().to_owned(),
        }
    }
}

/// One place for an answer: it replaces `range`, between two fixed texts.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    range: Range<usize>,
    before: String,
    after: String,
}

impl Place {
    fn new(range: Range<usize>, before: &str, after: &str) -> Self {
        Self {
            range,
            before: before.to_owned(),
            after: after.to_owned(),
        }
    }

    fn moved(mut self, by: usize) -> Self {
        self.range = self.range.start + by..self.range.end + by;
        self
    }

    fn fill(&self, text: &str, answer: &str) -> String {
        [
            &text[..self.range.start],
            &self.before,
            answer,
            &self.after,
            &text[self.range.end..],
        ]
        .concat()
    }
}

impl From<Place> for BlockIdSplice {
    fn from(place: Place) -> Self {
        Self {
            range: BlockIdMarkerRange {
                start: place.range.start,
                end: place.range.end,
            },
            before: place.before,
            after: place.after,
        }
    }
}

/// Compare the draft's request (including `Auto`) before any capacity pick.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum RecipeShape {
    NoEdit,
    Clear,
    Set(SaseMachine, String),
}

/// What a parsed item says, without where it says it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Shape {
    route: Option<String>,
    kind: String,
    block_id: Option<String>,
    body: String,
    tags: Vec<String>,
    /// Level, text, and block ID of each bullet.
    rows: Vec<(u8, String, Option<String>)>,
    recipe: RecipeShape,
    day_offset: Option<u64>,
    priority: Option<u64>,
    markers: [usize; 8],
}

impl Shape {
    fn of(item: &ParsedCaptureItem) -> Self {
        let parsed = &item.parsed;
        let (kind, block_id) = match &parsed.kind {
            // Naming a task is what tells these two apart.
            CaptureKind::Task => ("task".to_owned(), None),
            CaptureKind::TaskWithBlockId { block_id } => {
                ("task".to_owned(), Some(block_id.clone()))
            }
            kind => {
                let id = match kind {
                    CaptureKind::Pomodoro { block_id, .. }
                    | CaptureKind::ProjectNote { block_id, .. } => {
                        Some(block_id.clone())
                    }
                    _ => None,
                };
                (format!("{:?}", std::mem::discriminant(kind)), id)
            }
        };
        let rows = parsed.sub_bullets.iter().map(|bullet| {
            let id = bullet.task_id.as_ref().map(|id| id.block_id.clone());
            let level = bullet.depth.level();
            // Outside a new project the ID of a bullet is part of its text.
            match collect_done::trailing_block_id_in_line(&bullet.body) {
                Some(typed) if id.is_none() => {
                    let body = bullet.body.trim_end();
                    let end = body.len().saturating_sub(typed.len() + 1);
                    (level, body[..end].trim_end().to_owned(), Some(typed))
                }
                _ => (level, bullet.body.clone(), id),
            }
        });
        Self {
            route: parsed.route.clone(),
            kind,
            block_id,
            body: parsed.body.clone(),
            tags: parsed
                .task_tags
                .iter()
                .map(|tag| format!("{:?}", tag.name))
                .collect(),
            rows: rows.collect(),
            recipe: match &parsed.sase_block {
                SaseBlockIntent::NoEdit => RecipeShape::NoEdit,
                SaseBlockIntent::Clear(_) => RecipeShape::Clear,
                SaseBlockIntent::Set(set) => {
                    RecipeShape::Set(set.machine.clone(), set.payload.clone())
                }
            },
            day_offset: parsed.scheduled_offset,
            priority: parsed.priority_level,
            markers: [
                parsed.dependencies.len(),
                parsed.blocked_tasks.len(),
                parsed.relations.len(),
                usize::from(parsed.type_marker.is_some()),
                usize::from(parsed.snooze.is_some()),
                usize::from(parsed.clip.is_some()),
                usize::from(parsed.fresh.is_some()),
                usize::from(parsed.merge_in.is_some()),
            ],
        }
    }

    fn answered(mut self, row: Option<usize>, answer: Answer<'_>) -> Self {
        if let Some(home) = answer.home {
            self.route = Some(home.to_owned());
        }
        if let Some(id) = answer.block_id {
            let id = Some(id.to_owned());
            match row.and_then(|row| self.rows.get_mut(row)) {
                Some(row) => row.2 = id,
                None => self.block_id = id,
            }
        }
        self
    }
}

/// Whether a parsed item tags a task `#agent` itself, as text or `%o:agent`.
pub(crate) fn tags_agent(item: &ParsedCaptureItem) -> bool {
    let parsed = &item.parsed;
    is_tagged(&parsed.body)
        || parsed.sub_bullets.iter().any(|row| is_tagged(&row.body))
        || parsed
            .task_tags
            .iter()
            .any(|tag| agent_tags::AGENT_TAG[1..] == *tag.name.as_str())
}

/// What the tasks in `tagged` need. `created` finds the new ones in the
/// staged notes; it is asked only when something is missing.
pub(super) fn find_agent_needs(
    tagged: &[TaggedTask],
    draft: &NeedsDraft<'_>,
    created: impl FnOnce() -> Vec<NewTask>,
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
) -> AgentNeeds {
    let mut found = AgentNeeds {
        tags: !tagged.is_empty(),
        ..AgentNeeds::default()
    };
    let lacking: Vec<(&TaggedTask, Vec<Missing>)> = tagged
        .iter()
        .filter(|task| task.by_draft)
        .filter_map(|task| {
            let home = task.in_inbox && !task.has_route;
            let name = task.armed.block_id.is_none();
            let missing: Vec<Missing> = home
                .then_some(Missing::Home)
                .into_iter()
                .chain(name.then_some(Missing::BlockId))
                .collect();
            (!missing.is_empty()).then_some((task, missing))
        })
        .collect();
    if lacking.is_empty() {
        return found;
    }
    let created = created();
    let parsed = (draft.parse)(draft.text, draft.forced_route);
    let parsed = parsed.unwrap_or_default();
    // Names already promised: by note, or without one while the task has no
    // home yet.
    let mut taken: Vec<(Option<&str>, String)> = parsed
        .iter()
        .filter_map(|item| Shape::of(item).block_id)
        .map(|id| (None, id))
        .collect();
    for (task, missing) in lacking {
        let armed = &task.armed;
        let text = planner.peek_text(&bob_dir.join(&armed.path));
        let text = text.unwrap_or_default();
        let owner = owner_of(armed, &created, draft.items, &text, bob_dir, ctx);
        let planned = owner.map(|(item, _)| item);
        let position = planned.and_then(|item| draft.position_of(item));
        let item = position.and_then(|position| parsed.get(position));
        if task.is_new() && item.is_some_and(|item| !tags_agent(item)) {
            // Split off a task that had the tag already.
            continue;
        }
        let is_own = owner.is_some_and(|(_, is_own)| is_own);
        let row = item
            .filter(|_| !is_own)
            .and_then(|item| tagged_row(item, &armed.title));
        // Only a new task gets its answer in the draft.
        let target = position
            .filter(|_| task.is_new() && (is_own || row.is_some()))
            .map(|position| Target { position, row });

        let no_home = missing.contains(&Missing::Home);
        let no_name = missing.contains(&Missing::BlockId);
        let note = (!no_home).then_some(armed.path.as_str());
        let mut used: Vec<String> = taken
            .iter()
            .filter(|(home, _)| note.is_none() || *home == note)
            .map(|(_, id)| id.clone())
            .collect();
        if note.is_some() {
            let ids = capture_block_ids::collect_used(&text, ctx.settings());
            used.extend(ids.into_iter().map(|UsedBlockId { id, .. }| id));
        }
        let mut names =
            capture_block_ids::suggest_ids(&armed.title, '^', &used);
        if names.is_empty() {
            let used = used.iter().map(String::as_str).collect();
            names.push(capture_block_ids::mint_block_id(&armed.title, &used));
        }
        let name = names[0].clone();
        if no_name {
            taken.push((note, name.clone()));
        }
        let answer = Answer {
            home: no_home.then_some(PROBE_HOME),
            block_id: no_name.then_some(name.as_str()),
        };
        let place =
            target
                .as_ref()
                .filter(|_| !draft.is_template)
                .and_then(|target| {
                    let parse =
                        |text: &str| (draft.parse)(text, draft.forced_route);
                    place(draft.text, &parsed, target, answer, &parse)
                });
        let home = note.map(route_of);
        // Under `--route` a name is text, unless the draft has the home too.
        let typed_home = if no_home {
            Some(ANY_HOME)
        } else {
            draft.forced_route.and(home.as_deref())
        };
        let typed = Answer {
            home: typed_home,
            block_id: answer.block_id,
        };
        let sigil = if typed_home.is_some() { "@" } else { "^" };
        found.needs.push(AgentNeedJson {
            item: item.map_or(1, |item| item.index + 1),
            line: item.map_or(1, |item| line_of(draft.text, item, row)),
            title: armed.title.clone(),
            typed: format!("{sigil}{}", typed.text()),
            suggestions: if no_name && !no_home {
                names
            } else {
                Vec::new()
            },
            home,
            splice: place.map(Into::into),
            text: match (no_home, no_name) {
                (true, true) => "🤖 Needs a home and a name",
                (true, false) => "🤖 Needs a home",
                _ => "🤖 Needs a name",
            },
            missing,
            planned,
            name,
            target,
        });
    }
    if !draft.is_dry_run {
        found.finished = finished_draft(draft, &found.needs);
    }
    found
}

/// The bullet of `item` that writes the tagged task `title`.
fn tagged_row(item: &ParsedCaptureItem, title: &str) -> Option<usize> {
    let rows = item.parsed.sub_bullets.iter().enumerate();
    let mut tagged = rows.filter(|(_, row)| is_tagged(&row.body));
    let first = tagged.next()?;
    let mut rest = tagged.peekable();
    if rest.peek().is_none() {
        return Some(first.0);
    }
    std::iter::once(first)
        .chain(rest)
        .find(|(_, row)| row.body.contains(title))
        .map(|(index, _)| index)
}

fn route_of(note: &str) -> String {
    note.strip_suffix(".md").unwrap_or(note).to_owned()
}

/// The planned item that wrote `armed`, and whether the task is the item's
/// own. A task in a new project or a subtask is a bullet of the item.
fn owner_of(
    armed: &ArmedTask,
    created: &[NewTask],
    items: &[PlannedCaptureItem],
    text: &str,
    bob_dir: &Path,
    ctx: &DependencyContext,
) -> Option<(usize, bool)> {
    let note = bob_dir.join(&armed.path);
    let scan = note_tasks::scan(text, ctx.settings());
    let lines: Vec<(usize, usize)> = created
        .iter()
        .filter(|task| task.note == note)
        .filter_map(|task| Some((task.line_in(&scan)?, task.item)))
        .collect();
    let own = lines.iter().find(|(line, _)| *line == armed.line_index);
    if let Some((_, item)) = own {
        return Some((*item, true));
    }
    let above = lines.iter().filter(|(line, _)| *line < armed.line_index);
    let parent = above.max_by_key(|(line, _)| *line).map(|(_, item)| *item);
    parent
        .or_else(|| {
            items
                .iter()
                .position(|item| item.result.relative_target == armed.path)
        })
        .map(|item| (item, false))
}

/// The line of the draft that a task starts on.
fn line_of(text: &str, item: &ParsedCaptureItem, row: Option<usize>) -> usize {
    if let Some(row) = &item.template_row {
        return row.line;
    }
    let body = row.and_then(|row| item.parsed.sub_bullets.get(row));
    body.and_then(|row| row_lines(text, item, &row.body).next())
        .map_or(item.line_start, |line| {
            text[..line.start].matches('\n').count() + 1
        })
}

/// The bullets of an item that hold `body`, as ranges of the draft.
fn row_lines<'a>(
    text: &'a str,
    item: &ParsedCaptureItem,
    body: &'a str,
) -> impl Iterator<Item = Range<usize>> + 'a {
    let mut start = item.start;
    text.get(item.start..item.end)
        .unwrap_or_default()
        .split_inclusive('\n')
        .map(move |line| {
            let at = start;
            start += line.len();
            at..at + line.trim_end().len()
        })
        .skip(1)
        .filter(move |line| text[line.clone()].contains(body))
}

/// The first place where `answer` changes nothing but its own task.
fn place(
    text: &str,
    items: &[ParsedCaptureItem],
    target: &Target,
    answer: Answer<'_>,
    parse: &dyn Fn(&str) -> Option<Vec<ParsedCaptureItem>>,
) -> Option<Place> {
    let item = items.get(target.position)?;
    let mut wanted: Vec<Shape> = items.iter().map(Shape::of).collect();
    wanted[target.position] =
        wanted[target.position].clone().answered(target.row, answer);
    wanted.sort();
    let row = target.row.and_then(|row| item.parsed.sub_bullets.get(row));
    let places = match (row, answer.home) {
        (Some(row), None) => row_lines(text, item, &row.body)
            .map(|line| Place::new(line.end..line.end, " ^", ""))
            .collect(),
        // The item names the home of its bullets, and it has more of them.
        (Some(_), Some(_)) => Vec::new(),
        _ => match item.list.as_ref().filter(|_| answer.home.is_some()) {
            Some(list) => list_places(text, items, item, list, answer),
            None => {
                let start = item.start
                    + item
                        .list
                        .as_ref()
                        .map_or(0, |_| bullet_len(&text[item.start..]));
                let route = item.parsed.route.as_deref();
                head_places(&text[start..item.end], route, answer)
                    .into_iter()
                    .map(|place| place.moved(start))
                    .collect()
            }
        },
    };
    places.into_iter().find(|place| {
        parse(&place.fill(text, &answer.text())).is_some_and(|items| {
            let mut found: Vec<Shape> = items.iter().map(Shape::of).collect();
            found.sort();
            found == wanted
        })
    })
}

/// Places on the first line of `item`, best first: the marker that is there
/// already, then the end of the line, before a recipe, then its start.
fn head_places(
    item: &str,
    route: Option<&str>,
    answer: Answer<'_>,
) -> Vec<Place> {
    let route = route.unwrap_or(plan::inbox_route());
    let line = item.lines().next().unwrap_or_default();
    let head = before_sase_tail(line).trim_end();
    let mut places = Vec::new();
    for token in tokenize_with_spans(head) {
        let sigils =
            token.text.len() - token.text.trim_start_matches('@').len();
        let end = sigils + route.len();
        let names_route = token
            .text
            .get(sigils..end)
            .is_some_and(|name| name.eq_ignore_ascii_case(route));
        let rest = token.text.get(end..).filter(|_| names_route);
        let name = token.start + sigils..token.start + end;
        places.extend(match (answer.home, sigils, rest) {
            (Some(_), 0, _) => {
                let is_name = token.text.starts_with('^');
                (is_name && answer.block_id.is_none())
                    .then(|| Place::new(token.start..token.start, "@", ""))
            }
            (Some(_), 1, Some(rest)) => (rest.is_empty()
                || answer.block_id.is_none() && rest.starts_with(['^', ':']))
            .then(|| Place::new(name, "", "")),
            (Some(_), 2, Some("")) => {
                Some(Place::new(token.start..token.end, "@", ""))
            }
            (None, 1, Some("")) => {
                Some(Place::new(token.end..token.end, "^", ""))
            }
            _ => None,
        });
    }
    let end = head.len()..head.len();
    if answer.home.is_some() {
        places.push(Place::new(end, " @", ""));
        places.push(Place::new(0..0, "@", " "));
    } else {
        places.push(Place::new(end, " ^", ""));
    }
    places
}

/// The length of a list bullet's marker.
fn bullet_len(line: &str) -> usize {
    let body = line.trim_start_matches(['-', '*', '+']).trim_start();
    line.len() - body.len()
}

/// Places for the home of a task in a list. The header files every bullet,
/// so the task leaves the list and becomes an item of its own after it.
fn list_places(
    text: &str,
    items: &[ParsedCaptureItem],
    item: &ParsedCaptureItem,
    list: &ListContext,
    answer: Answer<'_>,
) -> Vec<Place> {
    let siblings = || {
        items.iter().filter(|other| {
            other
                .list
                .as_ref()
                .is_some_and(|other| other.header_start == list.header_start)
        })
    };
    let end = siblings().map(|other| other.end).max().unwrap_or(item.end);
    let block = list.header_start..end;
    if text[block.clone()].contains("```")
        || text[block.clone()].contains("~~~")
    {
        return Vec::new();
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let own: String = text[item.start..item.end]
        .split_inclusive('\n')
        .enumerate()
        .map(|(index, line)| match index {
            0 => &line[bullet_len(line)..],
            _ => line.strip_prefix("  ").unwrap_or(line),
        })
        .collect();
    let above = &text[..block.start];
    let is_alone = above
        .lines()
        .next_back()
        .is_none_or(|line| line.trim().is_empty());
    let lead = if siblings().nth(1).is_some() {
        let first = text[block.start..item.start].trim_end();
        let rest = &text[item.end..block.end];
        [first, rest, newline, newline].concat()
    } else if is_alone {
        String::new()
    } else {
        newline.to_owned()
    };
    head_places(&own, item.parsed.route.as_deref(), answer)
        .into_iter()
        .map(|place| Place {
            range: block.clone(),
            before: [&lead, &own[..place.range.start], &place.before].concat(),
            after: [&place.after, &own[place.range.end..]].concat(),
        })
        .collect()
}

/// The draft with every answer in it, or `None` when one has no place. It
/// names its homes itself, so it takes no `--route`.
fn finished_draft(
    draft: &NeedsDraft<'_>,
    needs: &[AgentNeedJson],
) -> Option<String> {
    if draft.is_template || draft.has_section {
        return None;
    }
    let mut probe = PROBE_HOME.to_owned();
    while draft.text.contains(&probe) {
        probe.push_str("-x");
    }
    let parse = |text: &str| (draft.parse)(text, None);
    let first = parse(draft.text)?;
    if draft.forced_route.is_some() && first.len() > 1 {
        // The other items need that route too.
        return None;
    }
    let mut text = draft.text.to_owned();
    for need in needs {
        let target = need.target.as_ref()?;
        let shape = Shape::of(first.get(target.position)?);
        // An answer can move an item, so look for it again each time.
        let items = parse(&text)?;
        let position =
            items.iter().position(|item| Shape::of(item) == shape)?;
        // Without `--route` a name that was text can be one already.
        let is_named = shape.block_id.is_some() && target.row.is_none();
        let forced = draft.forced_route.and(need.home.as_deref());
        let answer = Answer {
            home: if need.lacks(Missing::Home) {
                Some(probe.as_str())
            } else {
                forced
            },
            block_id: (need.lacks(Missing::BlockId) && !is_named)
                .then_some(need.name.as_str()),
        };
        let target = Target {
            position,
            row: target.row,
        };
        let place = place(&text, &items, &target, answer, &parse)?;
        text = place.fill(&text, &answer.text());
    }
    Some(text.replace(&format!("@{probe}"), &format!("@{ANY_HOME}")))
}

/// Refuse a draft whose agent task may not be tagged as it is. Runs before
/// any card is asked for, since an answer here can change those.
///
/// A dry run only reports, except that keeping a task in its inbox is no
/// answer for either.
pub(super) fn gate_agent_needs(
    request: &CaptureRequest,
    batch: &PlannedCaptureBatch,
) -> Result<(), CaptureError> {
    if batch.agent_needs.tags {
        // No answer helps an agent, which may not tag a task at all.
        let settings = crate::native::task_status_hooks::read_tasks_settings(
            &request.bob_dir,
        );
        refuse_agent_requests(batch, &settings)?;
    }
    let report = &batch.inbox_route;
    let required = || report.candidates.iter().filter(|task| task.required);
    if let Some(kept) = required().find(|task| task.outcome == "kept") {
        let mut report = report.clone();
        for task in &mut report.candidates {
            if task.required && task.outcome == "kept" {
                task.answer = None;
                task.outcome = "pending";
                report.kept_count -= 1;
            }
        }
        return Err(CaptureError::inbox_route_refused(
            &report,
            kept,
            kept.note_path.clone(),
            format!(
                "\"{}\" goes to an agent, so it cannot stay in {} — pass `-i {}={ANY_HOME}`",
                kept.text, kept.inbox, kept.n
            ),
        ));
    }
    let needs = &batch.agent_needs.needs;
    let pending: Vec<&InboxRouteCandidate> =
        required().filter(|task| task.answer.is_none()).collect();
    // That guard asks for the inbox tasks itself, after this.
    let asks_inbox = !request.require_inbox_route_choice && !pending.is_empty();
    if request.dry_run || (needs.is_empty() && !asks_inbox) {
        return Ok(());
    }
    let mut extra = serde_json::Map::new();
    extra.insert(
        AGENT_HOME_REQUIRED.to_owned(),
        serde_json::json!({ "items": needs }),
    );
    if asks_inbox {
        extra.insert(
            "inbox_route".to_owned(),
            serde_json::to_value(report).expect("serialize inbox_route"),
        );
    }
    let pending = if asks_inbox { pending } else { Vec::new() };
    let message = refusal_message(request, &batch.agent_needs, &pending);
    Err(CaptureError::usage_code(message, AGENT_HOME_REQUIRED)
        .with_extra(extra))
}

fn refusal_message(
    request: &CaptureRequest,
    found: &AgentNeeds,
    inbox: &[&InboxRouteCandidate],
) -> String {
    let what = |need: &AgentNeedJson| match need.missing.as_slice() {
        [Missing::Home] => "a home",
        [Missing::BlockId] => "a name",
        _ => "a home and a name",
    };
    let leave =
        |task: &InboxRouteCandidate| format!("`-i {}={ANY_HOME}`", task.n);
    let mut lines = match (found.needs.as_slice(), inbox) {
        ([need], []) => vec![format!(
            "\"{}\" needs {} before an agent can take it — add `{}`",
            need.title,
            what(need),
            need.typed
        )],
        ([], [task]) => vec![format!(
            "\"{}\" is still in {}, and an agent can take it only from an area or a project — add {}",
            task.text,
            task.inbox,
            leave(task)
        )],
        (needs, inbox) => {
            let mut lines = vec![format!(
                "{} tasks need a home or a name before an agent can take them:",
                needs.len() + inbox.len()
            )];
            lines.extend(needs.iter().map(|need| {
                format!(
                    "  item {}: \"{}\" (line {}) needs {} — add `{}`",
                    need.item,
                    need.title,
                    need.line,
                    what(need),
                    need.typed
                )
            }));
            lines.extend(inbox.iter().map(|task| {
                format!(
                    "  \"{}\" is still in {} — add {}",
                    task.text,
                    task.inbox,
                    leave(task)
                )
            }));
            lines
        }
    };
    let draft = if found.needs.is_empty() {
        Some(request.raw_text.clone())
    } else {
        found.finished.clone()
    };
    match draft {
        Some(draft) => {
            let mut rerun = request.clone();
            if !found.needs.is_empty() {
                // The finished draft names every home itself.
                rerun.forced_route = None;
            }
            rerun.raw_text = draft;
            rerun.inbox_routes.extend(inbox.iter().map(|task| {
                InboxRoutePick::Answer {
                    selector: task.n.to_string(),
                    destination: Some(ANY_HOME.to_owned()),
                }
            }));
            // The digest of a TODO question covers the home, so it is stale.
            lines.push(confirmation_command(
                &rerun,
                Approvals {
                    mail_close: request.mail_close.as_deref(),
                    agent_todos: None,
                },
            ));
        }
        None if request.forced_destination_flags.is_empty() => lines.push(
            "Bob has no safe place for it in this draft, so type it with the task yourself"
                .to_owned(),
        ),
        None => lines.push(format!(
            "Type it with the task, and leave out {}",
            request.forced_destination_flags.join(" and ")
        )),
    }
    lines.join("\n")
}

/// Print what the tasks of one item still need, or with `None` the tasks
/// that no item stands for.
pub(super) fn print_agent_needs(result: &CaptureResult, item: Option<usize>) {
    let styler = Styler::detect();
    for need in &result.agent_handoff.needs {
        if need.planned == item {
            let add = styler.dim(&format!("add {}", need.typed));
            println!("  {} · {add}", styler.yellow(need.text));
        }
    }
}
