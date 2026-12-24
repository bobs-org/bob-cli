//! The Keep tag group: `#sase`, `#+name`, and `#@machine` (pure).
//!
//! This is the one reader of those tags. It decides which words are tags,
//! where a note's task ends and its recipe starts, and which notes ask a
//! question instead of filing. It never touches the vault: naming a real
//! note or machine is [`super::route`]'s job.
//!
//! The title, the body, and the checklist items are read as one text, one
//! per line. A *group* is a run of tags with only whitespace between them.
//! Text before the group is the task; text after it is the recipe, copied
//! exactly. A real Keep label counts as the same tag and belongs to the
//! whole note, so labels never have to sit beside anything.
//!
//! Without `#sase` there is no agent, so there is no recipe and no machine:
//! the group is only the `#+name`, a `#@machine` stays ordinary text, and
//! everything around the group is the task.

use std::{borrow::Cow, ops::Range};

use serde_json::{json, Value};

use super::marks::Mark;
use super::model::{AttachmentKind, KeepContent, KeepItem, KeepNote};
use super::render::{is_normalized_blank, strip_bullet_marker};
use crate::native::capture::is_route_token;

/// What one note's tags say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TagRead {
    /// No `#+name`: an ordinary note. The hint names a tag that does
    /// nothing here.
    Plain { agent: bool, hint: Option<String> },
    /// The tags agree; only the names are still unchecked.
    Tagged(NoteTags),
    /// The tags contradict each other.
    Problem { agent: bool, problem: TagProblem },
}

impl TagRead {
    /// Whether the note has `#sase`: it asks for an agent.
    pub(super) fn agent(&self) -> bool {
        match self {
            Self::Plain { agent, .. } | Self::Problem { agent, .. } => *agent,
            Self::Tagged(tags) => tags.agent,
        }
    }
}

/// One note's tags, with the note split around them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NoteTags {
    /// `#sase`: the task is for an agent.
    pub(super) agent: bool,
    /// The `#+name`, as typed.
    pub(super) project: String,
    /// The `#@machine`, as typed. Only with `agent`.
    pub(super) machine: Option<String>,
    /// The note without its tag group and recipe.
    task: KeepContent,
    /// Everything after the group, exactly as typed. Empty without `agent`.
    recipe: String,
    /// The recipe starts below the tags instead of beside them.
    recipe_below: bool,
    /// Labels that are not tags.
    labels: Vec<String>,
    /// Nothing names the task, and no picture stands in for a name.
    pub(super) untitled: bool,
    /// A tag that does nothing here.
    pub(super) hint: Option<String>,
}

impl NoteTags {
    /// `note` as the renderer should see it: without the tag group, the
    /// recipe, or the labels that were tags.
    pub(super) fn task_note(&self, note: &KeepNote) -> KeepNote {
        KeepNote {
            content: self.task.clone(),
            labels: self.labels.clone(),
            ..note.clone()
        }
    }

    /// The recipe, led by `+project` when one is given and the recipe does
    /// not already start with a `+`.
    pub(super) fn recipe(&self, project: Option<&str>) -> String {
        match project {
            Some(project) if !self.recipe.trim_start().starts_with('+') => {
                let gap = match (self.recipe.is_empty(), self.recipe_below) {
                    (true, _) => "",
                    (false, true) => "\n",
                    (false, false) => " ",
                };
                format!("+{project}{gap}{}", self.recipe)
            }
            _ => self.recipe.clone(),
        }
    }
}

/// Why a note's tags cannot be used. The strings are stable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TagProblemKind {
    UnknownProject,
    ClosedProject,
    NotAProject,
    Ambiguous,
    TwoProjects,
    TwoMachines,
    Apart,
    UnknownMachine,
    NoTask,
    /// The tags are fine, but the note was filed before they were added.
    AlreadyTask,
}

impl TagProblemKind {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::UnknownProject => "unknown_project",
            Self::ClosedProject => "closed_project",
            Self::NotAProject => "not_a_project",
            Self::Ambiguous => "ambiguous",
            Self::TwoProjects => "two_projects",
            Self::TwoMachines => "two_machines",
            Self::Apart => "apart",
            Self::UnknownMachine => "unknown_machine",
            Self::NoTask => "no_task",
            Self::AlreadyTask => "already_task",
        }
    }
}

/// A tag problem: `title` is short enough for the note's own title, and
/// `hint` says how to fix it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TagProblem {
    pub(super) kind: TagProblemKind,
    pub(super) title: String,
    pub(super) hint: String,
}

impl TagProblem {
    pub(super) fn new(
        kind: TagProblemKind,
        title: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        let title = title.into();
        debug_assert!(
            Mark::problem(&title).is_some(),
            "{title:?} needs its shape in `marks`"
        );
        Self {
            kind,
            title,
            hint: hint.into(),
        }
    }

    /// The problem as every JSON report has it.
    pub(super) fn json(&self) -> Value {
        json!({
            "kind": self.kind.as_str(),
            "title": self.title,
            "hint": self.hint,
        })
    }
}

/// One tag word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tag<'a> {
    Sase,
    Project(&'a str),
    Machine(&'a str),
}

impl<'a> Tag<'a> {
    /// The tag `word` is, when the whole word is one.
    fn parse(word: &'a str) -> Option<Self> {
        let rest = word.strip_prefix('#')?;
        if rest.eq_ignore_ascii_case("sase") {
            return Some(Self::Sase);
        }
        let named = |sigil| {
            rest.strip_prefix(sigil).filter(|name| is_route_token(name))
        };
        named('+')
            .map(Self::Project)
            .or_else(|| named('@').map(Self::Machine))
    }

    /// The tag a Keep label is, with or without its leading `#`.
    fn from_label(label: &'a str) -> Option<Self> {
        let label = label.trim();
        Self::parse(label).or_else(|| {
            if label.eq_ignore_ascii_case("sase") {
                return Some(Self::Sase);
            }
            let named = |sigil| {
                label
                    .strip_prefix(sigil)
                    .filter(|name| is_route_token(name))
            };
            named('+')
                .map(Self::Project)
                .or_else(|| named('@').map(Self::Machine))
        })
    }

    fn kind(self) -> Kind {
        match self {
            Self::Sase => Kind::Sase,
            Self::Project(_) => Kind::Project,
            Self::Machine(_) => Kind::Machine,
        }
    }
}

/// The three kinds of tag, in the order a message names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Sase,
    Project,
    Machine,
}

const KINDS: [Kind; 3] = [Kind::Sase, Kind::Project, Kind::Machine];

/// A run of tags and its place in the joined text.
#[derive(Debug)]
struct Group<'a> {
    range: Range<usize>,
    tags: Vec<Tag<'a>>,
}

impl Group<'_> {
    fn holds(&self, kinds: &[Kind]) -> bool {
        kinds
            .iter()
            .all(|kind| self.tags.iter().any(|tag| tag.kind() == *kind))
    }
}

/// Read one note's tags.
pub(super) fn read(note: &KeepNote) -> TagRead {
    let text = Joined::new(&note.content);
    let labels: Vec<Tag> = note
        .labels
        .iter()
        .filter_map(|label| Tag::from_label(label))
        .collect();
    let words = tag_words(&text.text);
    let every = || words.iter().map(|(_, tag)| *tag).chain(labels.clone());

    let agent = every().any(|tag| tag == Tag::Sase);
    let machines = distinct(every().filter_map(|tag| match tag {
        Tag::Machine(name) => Some(name),
        _ => None,
    }));
    let idle_machine = machines
        .first()
        .filter(|_| !agent)
        .map(|name| format!("#@{name} needs #sase"));
    let projects = distinct(every().filter_map(|tag| match tag {
        Tag::Project(name) => Some(name),
        _ => None,
    }));
    let problem = |problem| TagRead::Problem { agent, problem };
    let Some(project) = projects.first() else {
        let hint = if agent {
            Some("#sase needs #+project".to_string())
        } else {
            idle_machine
        };
        return TagRead::Plain { agent, hint };
    };
    if projects.len() > 1 {
        return problem(TagProblem::new(
            TagProblemKind::TwoProjects,
            "Two projects",
            format!("keep one of {}", listed("#+", &projects)),
        ));
    }
    if agent && machines.len() > 1 {
        return problem(TagProblem::new(
            TagProblemKind::TwoMachines,
            "Two machines",
            format!("keep one of {}", listed("#@", &machines)),
        ));
    }

    // Only an agent needs a machine, so without `#sase` it is just text.
    let is_tag = |tag: &Tag| agent || tag.kind() == Kind::Project;
    let groups = tag_groups(&text.text, &words, is_tag);
    let labeled = |kind: Kind| labels.iter().any(|tag| tag.kind() == kind);
    let group = match main_group(&groups, labeled) {
        Ok(group) => group.map(|group| group.range.clone()),
        Err((left, right)) => {
            let spell = |kind| match kind {
                Kind::Sase => "#sase".to_string(),
                Kind::Project => format!("#+{project}"),
                Kind::Machine => {
                    format!("#@{}", machines.first().unwrap_or(&""))
                }
            };
            return problem(TagProblem::new(
                TagProblemKind::Apart,
                format!("Put {} and {} together", spell(left), spell(right)),
                "put the tags side by side, or make them Keep labels",
            ));
        }
    };

    let mut task;
    let mut recipe = String::new();
    let mut recipe_below = false;
    match &group {
        None => task = note.content.clone(),
        Some(group) if agent => {
            task = text.before(group.start);
            (recipe, recipe_below) = text.after(group.end);
            if is_blank(&task) {
                task = KeepContent {
                    title: recipe_name(&recipe).unwrap_or_default(),
                    text: String::new(),
                    items: Vec::new(),
                };
            }
        }
        Some(group) => task = text.without(group),
    }
    let untitled = is_blank(&task)
        && !note.attachments.iter().any(|attachment| {
            matches!(
                attachment.kind,
                AttachmentKind::Image | AttachmentKind::Drawing
            )
        });
    TagRead::Tagged(NoteTags {
        agent,
        project: (*project).to_string(),
        machine: machines
            .first()
            .filter(|_| agent)
            .map(|name| (*name).to_string()),
        task,
        recipe,
        recipe_below,
        labels: note
            .labels
            .iter()
            .filter(|label| !Tag::from_label(label).is_some_and(|t| is_tag(&t)))
            .cloned()
            .collect(),
        untitled,
        hint: idle_machine,
    })
}

/// The note a link clip is read from: without its tags, which name the
/// clip's parent. `None` for a `#sase` note, which is always a task.
pub(super) fn link_note(note: &KeepNote) -> Option<Cow<'_, KeepNote>> {
    match read(note) {
        TagRead::Tagged(tags) => {
            (!tags.agent).then(|| Cow::Owned(tags.task_note(note)))
        }
        TagRead::Plain { agent, .. } | TagRead::Problem { agent, .. } => {
            (!agent).then_some(Cow::Borrowed(note))
        }
    }
}

/// The group that splits the note: the first one holding every kind of tag
/// typed in it. A kind that is also a real label may sit elsewhere, so
/// labels settle what the typed tags leave apart. `None` means the labels
/// say it all and the whole text is the task. The error names the first
/// two kinds that sit apart.
fn main_group<'g, 'a>(
    groups: &'g [Group<'a>],
    labeled: impl Fn(Kind) -> bool,
) -> Result<Option<&'g Group<'a>>, (Kind, Kind)> {
    let together =
        |kinds: &[Kind]| groups.iter().find(|group| group.holds(kinds));
    let typed: Vec<Kind> = KINDS
        .into_iter()
        .filter(|kind| together(&[*kind]).is_some())
        .collect();
    if typed.is_empty() {
        return Ok(None);
    }
    if let Some(group) = together(&typed) {
        return Ok(Some(group));
    }
    let unlabeled: Vec<Kind> =
        typed.into_iter().filter(|kind| !labeled(*kind)).collect();
    if unlabeled.is_empty() {
        return Ok(None);
    }
    if let Some(group) = together(&unlabeled) {
        return Ok(Some(group));
    }
    let pairs = unlabeled.iter().enumerate().flat_map(|(index, left)| {
        unlabeled[index + 1..]
            .iter()
            .map(move |right| (*left, *right))
    });
    let mut pairs = pairs.collect::<Vec<_>>();
    // Three kinds can sit together two by two and still never all at once.
    let apart = pairs
        .iter()
        .position(|(left, right)| together(&[*left, *right]).is_none())
        .unwrap_or(0);
    Err(pairs.swap_remove(apart))
}

/// Every tag word in `text` with its place.
fn tag_words(text: &str) -> Vec<(Range<usize>, Tag<'_>)> {
    text.split(is_gap)
        .filter_map(|word| {
            let start = word.as_ptr() as usize - text.as_ptr() as usize;
            Some((start..start + word.len(), Tag::parse(word)?))
        })
        .collect()
}

/// Runs of accepted tags with nothing but gaps between them.
fn tag_groups<'a>(
    text: &str,
    words: &[(Range<usize>, Tag<'a>)],
    is_tag: impl Fn(&Tag) -> bool,
) -> Vec<Group<'a>> {
    let mut groups: Vec<Group<'a>> = Vec::new();
    for (range, tag) in words.iter().filter(|(_, tag)| is_tag(tag)) {
        match groups.last_mut() {
            Some(group)
                if text[group.range.end..range.start].chars().all(is_gap) =>
            {
                group.range.end = range.end;
                group.tags.push(*tag);
            }
            _ => groups.push(Group {
                range: range.clone(),
                tags: vec![*tag],
            }),
        }
    }
    groups
}

/// Whitespace, or a zero-width character the renderer drops.
fn is_gap(character: char) -> bool {
    character.is_whitespace()
        || matches!(character, '\u{200B}'..='\u{200D}' | '\u{FEFF}')
}

/// Names that differ in more than case, in reading order.
fn distinct<'a>(names: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut seen: Vec<&str> = Vec::new();
    for name in names {
        if !seen.iter().any(|known| known.eq_ignore_ascii_case(name)) {
            seen.push(name);
        }
    }
    seen
}

fn listed(sigil: &str, names: &[&str]) -> String {
    names
        .iter()
        .map(|name| format!("{sigil}{name}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn is_blank(content: &KeepContent) -> bool {
    is_normalized_blank(&content.title)
        && is_normalized_blank(&content.text)
        && content
            .items
            .iter()
            .all(|item| is_normalized_blank(&item.text))
}

/// A note as one text: the title, the body, then each checklist item, one
/// newline apart. The ranges lead back to the fields.
struct Joined<'a> {
    text: String,
    title: Range<usize>,
    body: Range<usize>,
    items: Vec<(Range<usize>, &'a KeepItem)>,
}

impl<'a> Joined<'a> {
    fn new(content: &'a KeepContent) -> Self {
        let mut text = content.title.clone();
        let title = 0..text.len();
        let mut push = |field: &str| {
            text.push('\n');
            let start = text.len();
            text.push_str(field);
            start..text.len()
        };
        let body = push(&content.text);
        let items = content
            .items
            .iter()
            .map(|item| (push(&item.text), item))
            .collect();
        Self {
            text,
            title,
            body,
            items,
        }
    }

    /// `field` clipped to `kept`.
    fn clip(&self, field: &Range<usize>, kept: &Range<usize>) -> &str {
        let start = field.start.clamp(kept.start, kept.end);
        let end = field.end.clamp(start, kept.end.max(start));
        &self.text[start..end]
    }

    /// The note's fields up to `end`, without items that end up blank.
    fn before(&self, end: usize) -> KeepContent {
        let kept = 0..end;
        KeepContent {
            title: trim_end(self.clip(&self.title, &kept)).to_string(),
            text: trim_end(self.clip(&self.body, &kept)).to_string(),
            items: self
                .items
                .iter()
                .map(|(range, item)| KeepItem {
                    text: trim_end(self.clip(range, &kept)).to_string(),
                    ..(*item).clone()
                })
                .filter(|item| !is_normalized_blank(&item.text))
                .collect(),
        }
    }

    /// The recipe from `start` on, and whether it starts on a later line.
    /// Items that begin after `start` become checklist lines.
    fn after(&self, start: usize) -> (String, bool) {
        let kept = start..self.text.len();
        let mut pieces = Vec::new();
        for field in [&self.title, &self.body] {
            let text = self.clip(field, &kept);
            let holds_start = field.start <= start && start <= field.end;
            if holds_start || !is_normalized_blank(text) {
                pieces.push(text.to_string());
            }
        }
        for (range, item) in &self.items {
            let text = self.clip(range, &kept);
            if range.start < start {
                if range.end >= start {
                    pieces.push(text.to_string());
                }
            } else if !is_normalized_blank(text) {
                pieces.push(format!(
                    "{}- [{}] {text}",
                    if item.indented { "  " } else { "" },
                    if item.checked { 'x' } else { ' ' },
                ));
            }
        }
        let joined = pieces.join("\n");
        let recipe = trim_end(&joined);
        let text_start = recipe.len() - recipe.trim_start_matches(is_gap).len();
        // Beside the tags, the gap is a separator. Below them, a line's own
        // indentation is part of what was typed.
        match recipe[..text_start].rfind('\n') {
            Some(newline) => (recipe[newline + 1..].to_string(), true),
            None => (recipe[text_start..].to_string(), false),
        }
    }

    /// The note's fields with `group` cut out of them.
    fn without(&self, group: &Range<usize>) -> KeepContent {
        let cut = |field: &Range<usize>| {
            if field.end < group.start || group.end < field.start {
                return self.text[field.clone()].to_string();
            }
            close_gap(
                self.clip(field, &(0..group.start)),
                self.clip(field, &(group.end..self.text.len())),
            )
        };
        KeepContent {
            title: cut(&self.title),
            text: cut(&self.body),
            items: self
                .items
                .iter()
                .map(|(range, item)| KeepItem {
                    text: cut(range),
                    ..(*item).clone()
                })
                .filter(|item| !is_normalized_blank(&item.text))
                .collect(),
        }
    }
}

fn trim_end(text: &str) -> &str {
    text.trim_end_matches(is_gap)
}

/// Join what surrounded a removed group with at most one space.
fn close_gap(before: &str, after: &str) -> String {
    let spaces = |character: char| character != '\n' && is_gap(character);
    if after.is_empty() {
        return before.trim_end_matches(spaces).to_string();
    }
    if before.is_empty() {
        return after.trim_start_matches(spaces).to_string();
    }
    let before = before.trim_end_matches(spaces);
    let after = after.trim_start_matches(spaces);
    let gap = if before.is_empty()
        || after.is_empty()
        || before.ends_with('\n')
        || after.starts_with('\n')
    {
        ""
    } else {
        " "
    };
    format!("{before}{gap}{after}")
}

/// The recipe's first line of prose, without the `#macro`, `%directive`, and
/// `+project` words that lead it.
fn recipe_name(recipe: &str) -> Option<String> {
    recipe.lines().find_map(|line| {
        let line = strip_bullet_marker(line.trim_matches(is_gap));
        let line = ["[ ] ", "[x] "]
            .iter()
            .find_map(|mark| line.strip_prefix(mark))
            .unwrap_or(line);
        let prose = skip_directives(line);
        let heading = prose.trim_start_matches('#');
        let prose = if heading.starts_with(is_gap) {
            heading.trim_start_matches(is_gap)
        } else {
            prose
        };
        prose
            .chars()
            .any(char::is_alphanumeric)
            .then(|| prose.to_string())
    })
}

/// `line` past its leading `#macro`, `%directive`, `+project`, and tag words.
/// Arguments in brackets belong to their word: `%model(opus, sonnet)`.
fn skip_directives(line: &str) -> &str {
    let mut rest = line;
    loop {
        let mut chars = rest.chars();
        let directive = match (chars.next(), chars.next()) {
            (Some('#'), Some('!' | '+' | '@')) => true,
            (Some('%'), Some('{')) => true,
            (Some('#' | '%' | '+'), Some(next)) => next.is_alphabetic(),
            _ => false,
        };
        if !directive {
            return rest;
        }
        rest = rest[directive_end(rest)..].trim_start_matches(is_gap);
    }
}

/// Where the leading word ends, counting whitespace inside `(…)` and `{…}`
/// as part of it. Unclosed brackets end at the first gap.
fn directive_end(text: &str) -> usize {
    let mut depth = 0usize;
    for (index, character) in text.char_indices() {
        match character {
            '(' | '{' => depth += 1,
            ')' | '}' => depth = depth.saturating_sub(1),
            gap if depth == 0 && is_gap(gap) => return index,
            _ => {}
        }
    }
    if depth == 0 {
        text.len()
    } else {
        text.find(is_gap).unwrap_or(text.len())
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::super::model::{Attachment, KeepNoteKind};
    use super::*;

    fn note(title: &str, text: &str) -> KeepNote {
        KeepNote {
            id: "note-1".to_string(),
            server_id: None,
            kind: KeepNoteKind::Note,
            content: KeepContent {
                title: title.to_string(),
                text: text.to_string(),
                items: Vec::new(),
            },
            pinned: false,
            archived: false,
            shared: false,
            labels: Vec::new(),
            attachments: Vec::new(),
            links: Vec::new(),
            created: "2026-12-23T21:14:03Z".to_string(),
            edited: "2026-12-23T21:14:03Z".to_string(),
            url: None,
            marked: None,
        }
    }

    fn labeled(title: &str, text: &str, labels: &[&str]) -> KeepNote {
        let mut note = note(title, text);
        note.labels = labels.iter().map(|label| label.to_string()).collect();
        note
    }

    fn item(text: &str, checked: bool, indented: bool) -> KeepItem {
        KeepItem {
            text: text.to_string(),
            checked,
            indented,
        }
    }

    fn list(title: &str, items: Vec<KeepItem>) -> KeepNote {
        let mut note = note(title, "");
        note.kind = KeepNoteKind::List;
        note.content.items = items;
        note
    }

    #[track_caller]
    fn tagged(note: &KeepNote) -> NoteTags {
        match read(note) {
            TagRead::Tagged(tags) => tags,
            other => panic!("expected tags, got {other:?}"),
        }
    }

    #[track_caller]
    fn problem(note: &KeepNote) -> (TagProblemKind, String) {
        match read(note) {
            TagRead::Problem { problem, .. } => {
                assert!(!problem.hint.is_empty());
                (problem.kind, problem.title)
            }
            other => panic!("expected a problem, got {other:?}"),
        }
    }

    /// One agent note: `(title, body)`, then the task's title and text, the
    /// machine, and the recipe.
    type AgentCase = (
        (&'static str, &'static str),
        (&'static str, &'static str),
        Option<&'static str>,
        &'static str,
    );

    #[test]
    fn agent_notes_split_into_a_task_and_a_recipe() {
        let cases: &[AgentCase] = &[
            // The plan's own example.
            (
                (
                    "",
                    "Rotate the relay key\nLast done in June.\n#sase #+bob #@apollo #plan Check the runbook first.",
                ),
                ("", "Rotate the relay key\nLast done in June."),
                Some("apollo"),
                "#plan Check the runbook first.",
            ),
            // Any order, any case, any whitespace, several lines.
            (
                ("Fix it", "#+bob\n#@Apollo\t#SASE"),
                ("Fix it", ""),
                Some("Apollo"),
                "",
            ),
            // The title and the body are one text.
            (("Fix it #sase", "#+bob go"), ("Fix it", ""), None, "go"),
            (
                ("Fix it #sase #+bob #plan", "Then ship it."),
                ("Fix it", ""),
                None,
                "#plan\nThen ship it.",
            ),
            // The recipe keeps its lines, blanks, and indentation.
            (
                ("Fix it", "#sase #+bob\n\n    code\n\n  more \n"),
                ("Fix it", ""),
                None,
                "    code\n\n  more",
            ),
            // A repeated tag changes nothing.
            (
                ("Fix it", "#sase #+bob #+BOB #sase go"),
                ("Fix it", ""),
                None,
                "go",
            ),
            // A lone tag in prose does not hide the group that has them all.
            (
                ("Make #sase notes faster", "#sase #+bob go"),
                ("Make #sase notes faster", ""),
                None,
                "go",
            ),
            // The first full group splits the note; the recipe is opaque.
            (
                ("Fix it", "#sase #+bob Test #sase #+bob again"),
                ("Fix it", ""),
                None,
                "Test #sase #+bob again",
            ),
            // Nothing before the group: the recipe's first prose names it.
            (
                ("", "#sase #+bob #plan Speed up the import.\nMore."),
                ("Speed up the import.", ""),
                None,
                "#plan Speed up the import.\nMore.",
            ),
            (
                ("#sase #+bob", "%model(opus, sonnet) #!go\n# Speed it up"),
                ("Speed it up", ""),
                None,
                "%model(opus, sonnet) #!go\n# Speed it up",
            ),
            (
                ("", "#sase #+bob +sase - see #123 first"),
                ("- see #123 first", ""),
                None,
                "+sase - see #123 first",
            ),
            (
                ("", "#sase #+bob\n- #plan\n- Speed it up"),
                ("Speed it up", ""),
                None,
                "- #plan\n- Speed it up",
            ),
            // A zero-width character is not part of a tag.
            (
                ("Fix it", "\u{200B}#sase\u{FEFF} #+bob go"),
                ("Fix it", ""),
                None,
                "go",
            ),
        ];
        for ((title, text), task, machine, recipe) in cases {
            let tags = tagged(&note(title, text));
            let label = format!("{title:?} / {text:?}");
            assert!(tags.agent, "{label}");
            assert_eq!(tags.project.to_ascii_lowercase(), "bob", "{label}");
            assert_eq!(tags.machine.as_deref(), *machine, "{label}");
            assert_eq!(
                (tags.task.title.as_str(), tags.task.text.as_str()),
                *task,
                "{label}"
            );
            assert_eq!(tags.recipe(None), *recipe, "{label}");
            assert!(!tags.untitled, "{label}");
            assert_eq!(tags.hint, None, "{label}");
        }
    }

    #[test]
    fn a_project_alone_files_the_whole_note() {
        for ((title, text), task) in [
            (("Buy wood screws", "#+dev"), ("Buy wood screws", "")),
            (("Buy #+dev screws", "M4"), ("Buy screws", "M4")),
            (("#+dev", "Buy screws\n  M4"), ("", "Buy screws\n  M4")),
            (("", "One\n#+dev\nTwo"), ("", "One\n\nTwo")),
            // Without `#sase` there is no recipe to split off.
            (("Buy", "#+dev #plan it"), ("Buy", "#plan it")),
        ] {
            let tags = tagged(&note(title, text));
            assert!(!tags.agent);
            assert_eq!(tags.project, "dev");
            assert_eq!(tags.recipe(None), "");
            assert_eq!(
                (tags.task.title.as_str(), tags.task.text.as_str()),
                task,
                "{title:?} / {text:?}"
            );
        }
    }

    #[test]
    fn a_machine_without_an_agent_stays_in_the_text() {
        let tags = tagged(&note("Buy screws", "#+dev #@apollo"));
        assert_eq!(tags.machine, None);
        assert_eq!(tags.task.text, "#@apollo");
        assert_eq!(tags.hint.as_deref(), Some("#@apollo needs #sase"));
        // Two machines are no problem when nothing runs.
        let tags = tagged(&note("Compare #@apollo and #@athena", "#+dev"));
        assert_eq!(tags.task.title, "Compare #@apollo and #@athena");
    }

    #[test]
    fn a_link_is_read_without_its_tags_and_never_beside_sase() {
        let link = "https://example.com/post";
        let read = |note: &KeepNote| {
            link_note(note).map(|note| note.content.text.clone())
        };
        for text in [link.to_string(), format!("{link} #+dev")] {
            assert_eq!(read(&note("", &text)).as_deref(), Some(link));
        }
        assert_eq!(read(&labeled("", link, &["+dev"])).as_deref(), Some(link));
        // Contradicting tags stay where they are.
        let two = format!("{link} #+dev #+bob");
        assert_eq!(read(&note("", &two)), Some(two.clone()));
        for agent in [
            note("", &format!("{link} #sase #+dev")),
            labeled("", link, &["sase"]),
            labeled("", link, &["sase", "+dev", "+bob"]),
        ] {
            assert_eq!(read(&agent), None, "{agent:?}");
        }
    }

    #[test]
    fn notes_without_a_project_are_plain() {
        for (title, text, hint) in [
            ("Buy milk", "", None),
            ("Tell #sase to hurry", "", Some("#sase needs #+project")),
            ("Go", "#sase #@apollo", Some("#sase needs #+project")),
            ("Reboot #@apollo", "", Some("#@apollo needs #sase")),
            // Words that only look like tags.
            ("Write about `#sase` and #sase:", "", None),
            ("Use #+bob. or (#+bob) or #+", "#+a/b #@", None),
            ("Mail#sase #sase_bob #agent", "x#+bob", None),
        ] {
            assert_eq!(
                read(&note(title, text)),
                TagRead::Plain {
                    agent: hint.is_some_and(|hint| hint.starts_with("#sase")),
                    hint: hint.map(str::to_string)
                },
                "{title:?} / {text:?}"
            );
        }
    }

    #[test]
    fn contradicting_tags_are_problems() {
        use TagProblemKind::{Apart, TwoMachines, TwoProjects};
        for (title, text, kind, words) in [
            ("Fix", "#+bob #+dev", TwoProjects, "Two projects"),
            ("Fix", "#sase #+bob Like #+dev", TwoProjects, "Two projects"),
            (
                "Fix",
                "#sase #+bob #@athena #@apollo",
                TwoMachines,
                "Two machines",
            ),
            (
                "Explain #sase",
                "to people using #+bob",
                Apart,
                "Put #sase and #+bob together",
            ),
            (
                "Reboot #@Apollo first",
                "#sase #+bob",
                Apart,
                "Put #sase and #@Apollo together",
            ),
            (
                "Fix #+bob now",
                "#sase #@apollo",
                Apart,
                "Put #sase and #+bob together",
            ),
        ] {
            assert_eq!(
                problem(&note(title, text)),
                (kind, words.to_string()),
                "{title:?} / {text:?}"
            );
        }
        assert_eq!(TwoProjects.as_str(), "two_projects");
    }

    #[test]
    fn labels_are_tags_for_the_whole_note() {
        // With labels only, all the text is the task.
        for labels in [["#sase", "#+bob", "home"], ["Sase", "+bob", "home"]] {
            let source = labeled("Fix it", "#plan Soon.", &labels);
            let tags = tagged(&source);
            assert!(tags.agent);
            assert_eq!(tags.task, source.content);
            assert_eq!(tags.recipe(None), "");
            assert_eq!(tags.task_note(&source).labels, ["home"]);
        }
        // A label never has to sit beside a typed tag.
        let tags = tagged(&labeled("Fix it", "#+bob go", &["sase", "@apollo"]));
        assert_eq!(tags.machine.as_deref(), Some("apollo"));
        assert_eq!(tags.recipe(None), "go");
        // Keep leaves a picked label's hashtag in the text.
        let both = &["sase", "+bob"];
        let tags = tagged(&labeled("Fix it", "#sase #+bob go", both));
        assert_eq!((&*tags.task.title, &*tags.recipe(None)), ("Fix it", "go"));
        let source = labeled("Fix #sase", "for #+bob", both);
        assert_eq!(tagged(&source).task, source.content);
        // Two kinds that are only typed still have to meet.
        assert_eq!(
            problem(&labeled("Fix #+bob", "on #@apollo", &["sase"])),
            (
                TagProblemKind::Apart,
                "Put #+bob and #@apollo together".to_string()
            )
        );
        assert_eq!(
            problem(&labeled("Fix", "#+bob", &["+dev"])).0,
            TagProblemKind::TwoProjects
        );
        // Labels that do nothing keep their place on the 🏷 line.
        let source = labeled("Fix", "#+bob", &["@apollo", "bob", "+x y"]);
        assert_eq!(
            tagged(&source).task_note(&source).labels,
            ["@apollo", "bob", "+x y"]
        );
    }

    #[test]
    fn checklist_items_split_like_lines() {
        let tags = tagged(&list(
            "Fix it",
            vec![
                item("first", true, false),
                item("second #sase #+bob go", false, false),
                item("third", false, false),
                item("", false, false),
                item("fourth", true, true),
            ],
        ));
        assert_eq!(
            tags.task.items,
            [item("first", true, false), item("second", false, false)]
        );
        assert_eq!(tags.recipe(None), "go\n- [ ] third\n  - [x] fourth");

        let tags = tagged(&list(
            "#sase #+tailnet",
            vec![item("one", false, false), item("two", true, false)],
        ));
        assert_eq!(tags.task.title, "one");
        assert_eq!(
            tags.recipe(Some("tailnet")),
            "+tailnet\n- [ ] one\n- [x] two"
        );

        let tags = tagged(&list(
            "Buy",
            vec![item("nails", false, false), item("#+dev", false, false)],
        ));
        assert_eq!(tags.task.items, [item("nails", false, false)]);
    }

    #[test]
    fn an_alias_leads_the_recipe_once() {
        for (text, recipe) in [
            ("#sase #+tailnet #plan Go", "+tailnet #plan Go"),
            ("#sase #+tailnet\nGo", "+tailnet\nGo"),
            ("#sase #+tailnet", "+tailnet"),
            ("#sase #+tailnet +sase Go", "+sase Go"),
        ] {
            let tags = tagged(&note("Fix it", text));
            assert_eq!(tags.recipe(Some("tailnet")), recipe, "{text:?}");
        }
    }

    #[test]
    fn a_note_needs_words_or_a_picture() {
        for text in ["#sase #+bob", "#+bob", "#sase #+bob #plan %fast"] {
            let mut source = note("", text);
            assert!(tagged(&source).untitled, "{text:?}");
            source.attachments = vec![Attachment {
                kind: AttachmentKind::Audio,
                ..Attachment::default()
            }];
            assert!(tagged(&source).untitled, "{text:?}");
            source.attachments[0].kind = AttachmentKind::Image;
            assert!(!tagged(&source).untitled, "{text:?}");
        }
    }

    fn words(text: &str) -> Vec<String> {
        text.split(is_gap)
            .filter(|word| !word.is_empty())
            .map(str::to_string)
            .collect()
    }

    fn content_words(content: &KeepContent) -> Vec<String> {
        let fields = [&content.title, &content.text];
        fields
            .into_iter()
            .chain(content.items.iter().map(|item| &item.text))
            .flat_map(|field| words(field))
            .collect()
    }

    fn field() -> impl Strategy<Value = String> {
        let word = prop::sample::select(vec![
            "#sase", "#SASE", "#+bob", "#+Bob", "#@apollo", "#plan", "%fast",
            "+sase", "`#sase`", "#+bob.", "relay", "key", "🔑",
        ]);
        let gap = prop::sample::select(vec![" ", "  ", "\t", "\n", "\n\n"]);
        prop::collection::vec((word, gap), 0..6).prop_map(|pairs| {
            pairs
                .into_iter()
                .flat_map(|(word, gap)| [word, gap])
                .collect()
        })
    }

    proptest! {
        /// The text before the group, the tags, and the recipe rebuild the
        /// note: no word is lost, added, or moved.
        #[test]
        fn nothing_is_lost(
            title in field(),
            text in field(),
            items in prop::collection::vec((field(), any::<bool>()), 0..3),
        ) {
            let mut source = note(&title, &text);
            source.content.items = items
                .into_iter()
                .map(|(text, checked)| item(&text, checked, false))
                .collect();
            let TagRead::Tagged(tags) = read(&source) else {
                return Ok(());
            };
            let all = content_words(&source.content);
            let task = content_words(&tags.task);
            let recipe: Vec<String> = words(&tags.recipe)
                .into_iter()
                .filter(|word| !matches!(&**word, "-" | "[" | "]" | "[x]"))
                .collect();
            if tags.agent {
                let tail = all.len() - recipe.len();
                prop_assert_eq!(&all[tail..], &recipe[..]);
                // A task named by its recipe had nothing before the tags.
                let head = if all.starts_with(&task) && task.len() < tail {
                    task.len()
                } else {
                    0
                };
                prop_assert!(head < tail);
                for word in &all[head..tail] {
                    prop_assert!(Tag::parse(word).is_some(), "lost {word}");
                }
            } else {
                let cut = all.len() - task.len();
                prop_assert!(cut > 0);
                let whole = (0..=task.len()).any(|at| {
                    all[..at] == task[..at]
                        && all[at + cut..] == task[at..]
                        && all[at..at + cut].iter().all(|word| {
                            matches!(Tag::parse(word), Some(Tag::Project(_)))
                        })
                });
                prop_assert!(whole, "{all:?} became {task:?}");
            }
        }
    }
}
