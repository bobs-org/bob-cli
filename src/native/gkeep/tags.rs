//! The Keep tags: `##`, `#+name`, and `#@machine` (pure).
//!
//! This is the one reader of those tags. It decides which words are tags,
//! where a note's task ends and its recipe starts, and which notes ask a
//! question instead of filing. It never touches the vault: naming a real
//! note or machine is [`super::route`]'s job.
//!
//! `##` says *whether* an agent runs, and the first `#+name` says *where* the
//! recipe starts. The title, the body, and the checklist items are read as one
//! text, one per line. What comes before the `#+name` is the task, and what
//! comes after it is the recipe, both without Bob's own tags. A real Keep label
//! counts as the same tag. Keep names a label after its hashtag without the
//! first `#`, so `##` is the label `#`.
//!
//! A typed tag only *counts* at the end of its line or beside another
//! `#word`, so a pasted `## Goals` starts nothing. Where a `##` could mean
//! either, the note asks.
//!
//! SASE's macros stay SASE's business. Bob knows the shape of a macro's name
//! and never which macros there are: he only sees to it that one typed beside
//! his tags, or set as a label, reaches the recipe.
//!
//! Without `##` there is no agent, but a macro right after the first `#+name`
//! starts a recipe all the same: the note is split as above, for an agent that
//! somebody else starts. Nothing can start by accident there, so a `#@machine`
//! that does not count is ordinary text instead of a question. With neither,
//! there is no recipe and no machine, and everything around the `#+name` is
//! the task.

use std::{borrow::Cow, ops::Range};

use serde_json::{json, Value};

use super::marks::Mark;
use super::model::{AttachmentKind, KeepContent, KeepItem, KeepNote};
use super::render::{is_normalized_blank, strip_bullet_marker};
use crate::native::{
    capture::is_route_token,
    markdown::{closes_fence, fence_marker},
};

/// What one note's tags say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TagRead {
    /// No `#+name`: an ordinary note. The hint names a tag that does
    /// nothing here.
    Plain { agent: bool, hint: Option<String> },
    /// The tags agree; only the names are still unchecked.
    Tagged(NoteTags),
    /// The tags contradict each other, or could mean two things. `agent` is
    /// also set when it is unclear whether the note asks for one.
    Problem { agent: bool, problem: TagProblem },
}

impl TagRead {
    /// Whether the note asks for an agent, or may be meant to.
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
    /// `##`: the task is for an agent.
    pub(super) agent: bool,
    /// The note is split into a task and a recipe: it has `##`, or a macro
    /// right after its `#+name`.
    pub(super) has_recipe: bool,
    /// The `#+name`, as typed.
    pub(super) project: String,
    /// The `#@machine`, as typed. Only with `has_recipe`.
    pub(super) machine: Option<String>,
    /// The note without its tags and recipe.
    task: KeepContent,
    /// Everything after the `#+name` but Bob's tags, as typed. Empty without
    /// `has_recipe`.
    recipe: String,
    /// The recipe starts below the `#+name` instead of beside it.
    recipe_below: bool,
    /// Macros from in front of the `#+name` and from labels. They lead the
    /// recipe.
    macros: Vec<String>,
    /// Labels that are neither tags nor in the recipe.
    labels: Vec<String>,
    /// Nothing names the task, and no picture stands in for a name.
    pub(super) untitled: bool,
    /// A tag that does nothing here.
    pub(super) hint: Option<String>,
}

impl NoteTags {
    /// `note` as the renderer should see it: without the tags, the recipe, or
    /// the labels that say the same.
    pub(super) fn task_note(&self, note: &KeepNote) -> KeepNote {
        KeepNote {
            content: self.task.clone(),
            labels: self.labels.clone(),
            ..note.clone()
        }
    }

    /// The recipe. A `+project` leads it, because SASE takes one nowhere
    /// else: the one that was typed there, or `project`. The macros from
    /// elsewhere in the note come next.
    pub(super) fn recipe(&self, project: Option<&str>) -> String {
        let (typed, rest) = self.recipe.split_at(leading_project(&self.recipe));
        let mut lead = match project {
            Some(project) if typed.is_empty() => format!("+{project}"),
            _ => typed.to_string(),
        };
        for name in &self.macros {
            if !lead.is_empty() {
                lead.push(' ');
            }
            lead.push_str(name);
        }
        let gap = match (typed.is_empty(), self.recipe_below) {
            // What follows a typed `+project` still has its own gap.
            (false, _) => "",
            _ if lead.is_empty() || rest.is_empty() => "",
            (true, true) => "\n",
            (true, false) => " ",
        };
        format!("{lead}{gap}{rest}")
    }
}

/// Where the `+project` that leads `recipe` ends, or 0 without one.
fn leading_project(recipe: &str) -> usize {
    let word = recipe.trim_start_matches(is_gap);
    let start = recipe.len() - word.len();
    let end = word.find(is_gap).unwrap_or(word.len());
    if end > 1 && word.starts_with('+') {
        start + end
    } else {
        0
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
    /// `##grill`, which SASE does not read as the macro `#grill`.
    DoubleHash,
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
            Self::DoubleHash => "double_hash",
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

/// One of Bob's tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tag<'a> {
    /// `##`: start an agent.
    Launch,
    Project(&'a str),
    Machine(&'a str),
}

impl<'a> Tag<'a> {
    /// The tag `word` is, when the whole word is one.
    fn parse(word: &'a str) -> Option<Self> {
        Self::without_hash(word.strip_prefix('#')?)
    }

    /// The tag a Keep label is, with or without its leading `#`.
    fn from_label(label: &'a str) -> Option<Self> {
        let label = label.trim();
        Self::parse(label).or_else(|| Self::without_hash(label))
    }

    fn without_hash(rest: &'a str) -> Option<Self> {
        if rest == "#" {
            return Some(Self::Launch);
        }
        let named = |sigil| {
            rest.strip_prefix(sigil).filter(|name| is_route_token(name))
        };
        named('+')
            .map(Self::Project)
            .or_else(|| named('@').map(Self::Machine))
    }

    fn project(self) -> Option<&'a str> {
        match self {
            Self::Project(name) => Some(name),
            Self::Launch | Self::Machine(_) => None,
        }
    }

    fn machine(self) -> Option<&'a str> {
        match self {
            Self::Machine(name) => Some(name),
            Self::Launch | Self::Project(_) => None,
        }
    }
}

/// What a word can be to Bob. All but `Text` are a `#word`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape<'a> {
    Tag(Tag<'a>),
    /// `#name` or `#!name`, with or without arguments. Holds the name.
    Macro(&'a str),
    /// `##name`, `##+name`, or `##@name`. Holds it without the hashes and
    /// arguments.
    Doubled(&'a str),
    Text,
}

impl<'a> Shape<'a> {
    fn parse(word: &'a str) -> Self {
        let tag = Tag::parse(word).map(Self::Tag);
        tag.or_else(|| doubled_name(word).map(Self::Doubled))
            .or_else(|| {
                let rest = word.strip_prefix('#')?;
                let name = macro_name(rest.strip_prefix('!').unwrap_or(rest));
                (!name.is_empty()).then_some(Self::Macro(name))
            })
            .unwrap_or(Self::Text)
    }
}

/// `grill` in `##grill(deep)`, and `+bob` in `##+bob`.
fn doubled_name(word: &str) -> Option<&str> {
    let rest = word.strip_prefix("##")?;
    let name = rest.strip_prefix(['+', '@']).unwrap_or(rest);
    let sigil = rest.len() - name.len();
    let length = if sigil == 0 {
        macro_name(name).len()
    } else {
        let is_name = |character: char| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-')
        };
        name.find(|character| !is_name(character))
            .unwrap_or(name.len())
    };
    (length > 0).then(|| &rest[..sigil + length])
}

/// The macro name that `text` starts with: SASE's `[A-Za-z_][A-Za-z0-9_]*`,
/// with `/` between parts. Empty when there is none.
fn macro_name(text: &str) -> &str {
    let mut end = 0;
    let mut part = 0;
    loop {
        let rest = &text.as_bytes()[part..];
        let starts = rest
            .first()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_');
        if !starts {
            return &text[..end];
        }
        let name = |byte: &&u8| byte.is_ascii_alphanumeric() || **byte == b'_';
        end = part + rest.iter().take_while(name).count();
        if text.as_bytes().get(end) != Some(&b'/') {
            return &text[..end];
        }
        part = end + 1;
    }
}

/// The macro a Keep label stands for: a label named `plan` is `#plan`.
/// `Work` and `to do` are only labels.
fn label_macro(label: &str) -> Option<&str> {
    let label = label.trim();
    let is_macro = !label.is_empty()
        && macro_name(label) == label
        && !label.contains(|character: char| character.is_ascii_uppercase());
    is_macro.then_some(label)
}

/// The macro that a label was meant to be when `##grill` was typed: Keep
/// names it `#grill`.
fn doubled_label(label: &str) -> Option<&str> {
    let name = label.trim().strip_prefix('#')?;
    (!name.is_empty() && macro_name(name) == name).then_some(name)
}

/// One word of the joined text.
#[derive(Debug)]
struct Word<'a> {
    range: Range<usize>,
    line: usize,
    /// It opens its line.
    first: bool,
    /// It ends its line.
    last: bool,
    shape: Shape<'a>,
    /// It is a tag in a place where Bob takes it for one.
    counts: bool,
    /// It is in an unbroken run of `#words` with a tag that counts.
    beside: bool,
}

impl<'a> Word<'a> {
    fn tag(&self) -> Option<Tag<'a>> {
        match self.shape {
            Shape::Tag(tag) => Some(tag),
            Shape::Macro(_) | Shape::Doubled(_) | Shape::Text => None,
        }
    }

    fn project(&self) -> Option<&'a str> {
        self.tag().and_then(Tag::project)
    }
}

/// Every word in `text`. Nothing inside a closed code fence is a `#word`.
fn read_words(text: &str) -> Vec<Word<'_>> {
    let lines: Vec<&str> = text.split('\n').collect();
    let fenced = closed_fences(&lines);
    let mut words: Vec<Word> = Vec::new();
    for (number, line) in lines.iter().enumerate() {
        let in_fence = fenced.iter().any(|fence| fence.contains(&number));
        let opens = words.len();
        for word in line.split(is_gap).filter(|word| !word.is_empty()) {
            let start = word.as_ptr() as usize - text.as_ptr() as usize;
            words.push(Word {
                range: start..start + word.len(),
                line: number,
                first: words.len() == opens,
                last: false,
                shape: if in_fence {
                    Shape::Text
                } else {
                    Shape::parse(word)
                },
                counts: false,
                beside: false,
            });
        }
        if let Some(word) = words[opens..].last_mut() {
            word.last = true;
        }
    }

    // The first `#+name` counts wherever it is. Any other tag counts at the
    // end of its line or beside another `#word`.
    if let Some(word) = words.iter_mut().find(|word| word.project().is_some()) {
        word.counts = true;
    }
    for run in words.chunk_by_mut(|left, right| {
        left.line == right.line
            && left.shape != Shape::Text
            && right.shape != Shape::Text
    }) {
        let together = run.len() > 1;
        for word in &mut *run {
            word.counts |= word.tag().is_some() && (together || word.last);
        }
        let beside = run.iter().any(|word| word.counts);
        for word in run {
            word.beside = beside;
        }
    }
    words
}

/// The lines of every closed code fence, its marker lines included. A fence
/// that nothing closes is ordinary text.
fn closed_fences(lines: &[&str]) -> Vec<Range<usize>> {
    let mut fences: Vec<Range<usize>> = Vec::new();
    let mut number = 0;
    while number < lines.len() {
        let close = fence_marker(lines[number]).and_then(|open| {
            (number + 1..lines.len())
                .find(|later| closes_fence(lines[*later], open))
        });
        let next = close.unwrap_or(number) + 1;
        if close.is_some() {
            fences.push(number..next);
        }
        number = next;
    }
    fences
}

/// Read one note's tags.
pub(super) fn read(note: &KeepNote) -> TagRead {
    let text = Joined::new(&note.content);
    let words = read_words(&text.text);
    let labels: Vec<Tag> = note
        .labels
        .iter()
        .filter_map(|label| Tag::from_label(label))
        .collect();
    let every = || {
        words
            .iter()
            .filter_map(Word::tag)
            .chain(labels.iter().copied())
    };
    let counting = || {
        let typed = words.iter().filter(|word| word.counts);
        typed.filter_map(Word::tag).chain(labels.iter().copied())
    };

    let agent = counting().any(|tag| tag == Tag::Launch);
    let has_recipe = agent || macro_follows_project(&words);
    // Only an agent makes a `#@machine` in prose worth a question.
    let machines = if has_recipe && !agent {
        distinct(counting().filter_map(Tag::machine))
    } else {
        distinct(every().filter_map(Tag::machine))
    };
    let idle_machine = machines
        .first()
        .filter(|_| !has_recipe)
        .map(|name| format!("#@{name} needs ##"));
    let projects = distinct(every().filter_map(Tag::project));
    let Some(project) = projects.first() else {
        let hint = if agent {
            Some("## needs #+project".to_string())
        } else {
            idle_machine
        };
        return TagRead::Plain { agent, hint };
    };

    let unclear = !agent && words.iter().any(|word| is_unclear(word, &words));
    let problem = |kind, title: String, hint: String| TagRead::Problem {
        agent: agent || unclear,
        problem: TagProblem::new(kind, title, hint),
    };
    if projects.len() > 1 {
        return problem(
            TagProblemKind::TwoProjects,
            "Two projects".to_string(),
            format!("keep one of {}", listed("#+", &projects)),
        );
    }
    if unclear {
        return problem(
            TagProblemKind::Apart,
            format!("Put ## and #+{project} together"),
            "to start an agent, end a line with ## or add the Keep label #"
                .to_string(),
        );
    }
    if has_recipe && machines.len() > 1 {
        return problem(
            TagProblemKind::TwoMachines,
            "Two machines".to_string(),
            format!("keep one of {}", listed("#@", &machines)),
        );
    }
    if let Some(machine) = machines.first()
        && agent
        && !counting().any(|tag| tag.machine().is_some())
    {
        return problem(
            TagProblemKind::Apart,
            format!("Put ## and #@{machine} together"),
            format!(
                "end a line with #@{machine}, or add the Keep label @{machine}"
            ),
        );
    }
    if has_recipe && let Some((title, hint)) = double_hash(&words, &note.labels)
    {
        return problem(TagProblemKind::DoubleHash, title, hint);
    }

    let parts = if has_recipe {
        Parts::with_recipe(note, &text, &words)
    } else {
        Parts {
            task: match project_run(&words) {
                Some(run) => text.without(&run),
                None => note.content.clone(),
            },
            ..Parts::default()
        }
    };
    let untitled = is_blank(&parts.task)
        && !note.attachments.iter().any(|attachment| {
            matches!(
                attachment.kind,
                AttachmentKind::Image | AttachmentKind::Drawing
            )
        });
    let is_used = |label: &str| match Tag::from_label(label) {
        Some(tag) => has_recipe || tag.project().is_some(),
        None => has_recipe && label_macro(label).is_some(),
    };
    TagRead::Tagged(NoteTags {
        agent,
        has_recipe,
        project: (*project).to_string(),
        machine: machines
            .first()
            .filter(|_| has_recipe)
            .map(|name| (*name).to_string()),
        task: parts.task,
        recipe: parts.recipe,
        recipe_below: parts.recipe_below,
        macros: parts.macros,
        labels: note
            .labels
            .iter()
            .filter(|label| !is_used(label))
            .cloned()
            .collect(),
        untitled,
        hint: idle_machine,
    })
}

/// Whether `word` is a `##` that does not count and could still be meant as
/// a tag. One that opens a line is a heading, unless a `#+name` is on it.
fn is_unclear(word: &Word, words: &[Word]) -> bool {
    let named = |line| {
        words
            .iter()
            .any(|word| word.line == line && word.project().is_some())
    };
    word.tag() == Some(Tag::Launch)
        && !word.counts
        && !(word.first && !named(word.line))
}

/// Where the first typed `#+name` is. It splits the note.
fn split_word<'w, 'a>(words: &'w [Word<'a>]) -> Option<&'w Word<'a>> {
    words.iter().find(|word| word.project().is_some())
}

/// Whether a macro stands in the unbroken row of `#words` right after the
/// first typed `#+name`. It starts a recipe, as `##` does.
fn macro_follows_project(words: &[Word]) -> bool {
    let Some(at) = words.iter().position(|word| word.project().is_some())
    else {
        return false;
    };
    words[at + 1..]
        .iter()
        .take_while(|word| {
            word.line == words[at].line && word.shape != Shape::Text
        })
        .any(|word| matches!(word.shape, Shape::Macro(_)))
}

/// The first `#+name`, and every repeat of it that follows right after.
fn project_run(words: &[Word]) -> Option<Range<usize>> {
    let from = words.iter().position(|word| word.project().is_some())?;
    let repeats = words[from..].iter();
    let last = repeats.take_while(|word| word.project().is_some()).last()?;
    Some(words[from].range.start..last.range.end)
}

/// The title and hint for a `##name` where a macro was meant: in the recipe,
/// beside Bob's tags, or as a Keep label.
fn double_hash(words: &[Word], labels: &[String]) -> Option<(String, String)> {
    let split = split_word(words).map(|word| word.range.start);
    let typed = words.iter().find_map(|word| match word.shape {
        Shape::Doubled(name)
            if word.beside
                || split.is_some_and(|split| split < word.range.start) =>
        {
            Some(name)
        }
        _ => None,
    });
    let labels: Vec<&str> = labels
        .iter()
        .filter_map(|label| doubled_label(label))
        .collect();
    let name = typed.or(labels.first().copied())?;
    let hint = match (typed.is_some(), labels.contains(&name)) {
        (true, false) => "take one # off".to_string(),
        (true, true) => {
            format!("take one # off, and rename the Keep label to {name}")
        }
        (false, _) => format!("rename the Keep label to {name}"),
    };
    Some((format!("Write #{name}, not ##{name}"), hint))
}

/// A tagged note, taken apart. Only a note with a recipe has more than a task.
#[derive(Debug, Default)]
struct Parts {
    task: KeepContent,
    recipe: String,
    recipe_below: bool,
    macros: Vec<String>,
}

impl Parts {
    /// Split a note at its first `#+name`, and leave Bob's tags out on both
    /// sides. When `#+name` is only a label, all the text is the task.
    fn with_recipe(note: &KeepNote, text: &Joined, words: &[Word]) -> Self {
        let split = split_word(words).map(|word| word.range.clone());
        let task_end = split.as_ref().map_or(text.text.len(), |at| at.start);
        let leads = |word: &&Word| {
            matches!(word.shape, Shape::Macro(_))
                && word.beside
                && word.range.start < task_end
        };
        let mut macros: Vec<String> = words
            .iter()
            .filter(leads)
            .map(|word| text.text[word.range.clone()].to_string())
            .collect();
        let known: Vec<&str> = words
            .iter()
            .filter(|word| leads(word) || word.range.start > task_end)
            .filter_map(|word| match word.shape {
                Shape::Macro(name) => Some(name),
                _ => None,
            })
            .collect();
        macros.extend(
            note.labels
                .iter()
                .filter_map(|label| label_macro(label))
                .filter(|name| !known.contains(name))
                .map(|name| format!("#{name}")),
        );

        let cuts: Vec<Range<usize>> = words
            .iter()
            .filter(|word| word.counts || leads(word))
            .map(|word| word.range.clone())
            .collect();
        let mut task = if cuts.is_empty() {
            note.content.clone()
        } else {
            text.before(task_end, &cuts)
        };
        let (recipe, recipe_below) =
            split.map_or_else(Default::default, |at| text.after(at.end, &cuts));
        if is_blank(&task) {
            task = KeepContent {
                title: recipe_name(&recipe).unwrap_or_default(),
                ..KeepContent::default()
            };
        }
        Self {
            task,
            recipe,
            recipe_below,
            macros,
        }
    }
}

/// The note a link clip is read from: without its tags, which name the
/// clip's parent. `None` for a note that has a recipe, or asks for an agent,
/// or may: it is always a task.
pub(super) fn link_note(note: &KeepNote) -> Option<Cow<'_, KeepNote>> {
    match read(note) {
        TagRead::Tagged(tags) => {
            (!tags.has_recipe).then(|| Cow::Owned(tags.task_note(note)))
        }
        TagRead::Plain { agent, .. } | TagRead::Problem { agent, .. } => {
            (!agent).then_some(Cow::Borrowed(note))
        }
    }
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

    /// `field` clipped to `kept`, without the `cuts` in it. A line that held
    /// nothing but cuts goes with them. The line that `kept` starts on stays,
    /// so what comes after it is still seen to be below it.
    fn cut(
        &self,
        field: &Range<usize>,
        kept: &Range<usize>,
        cuts: &[Range<usize>],
    ) -> String {
        let mut start = field.start.clamp(kept.start, kept.end);
        let mut lines = Vec::new();
        for line in self.clip(field, kept).split('\n') {
            let end = start + line.len();
            let mut left: Option<String> = None;
            let mut from = start;
            for cut in cuts
                .iter()
                .filter(|cut| start <= cut.start && cut.end <= end)
            {
                let piece = &self.text[from..cut.start];
                left = Some(close_cut(left, piece));
                from = cut.end;
            }
            if left.is_none() {
                lines.push(line.to_string());
            } else {
                let line = close_cut(left, &self.text[from..end]);
                if start == kept.start || !is_normalized_blank(&line) {
                    lines.push(line);
                }
            }
            start = end + 1;
        }
        lines.join("\n")
    }

    /// The note's fields up to `end` without the `cuts`, and without items
    /// that end up blank.
    fn before(&self, end: usize, cuts: &[Range<usize>]) -> KeepContent {
        let kept = 0..end;
        let cut = |field| trim_end(&self.cut(field, &kept, cuts)).to_string();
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

    /// The recipe from `start` on without the `cuts`, and whether it starts
    /// on a later line. Items that begin after `start` become checklist lines.
    fn after(&self, start: usize, cuts: &[Range<usize>]) -> (String, bool) {
        let kept = start..self.text.len();
        let mut pieces = Vec::new();
        for field in [&self.title, &self.body] {
            let text = self.cut(field, &kept, cuts);
            let holds_start = field.start <= start && start <= field.end;
            if holds_start || !is_normalized_blank(&text) {
                pieces.push(text);
            }
        }
        for (range, item) in &self.items {
            let text = self.cut(range, &kept, cuts);
            if range.start < start {
                if range.end >= start {
                    pieces.push(text);
                }
            } else if !is_normalized_blank(&text) {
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
        // Beside the tag, the gap is a separator. Below it, a line's own
        // indentation is part of what was typed.
        match recipe[..text_start].rfind('\n') {
            Some(newline) => (recipe[newline + 1..].to_string(), true),
            None => (recipe[text_start..].to_string(), false),
        }
    }

    /// The note's fields with one run of `#+name` cut out of them.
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

/// Join what is left of a line with the text behind the next cut, at most one
/// space apart. The line keeps its indentation.
fn close_cut(left: Option<String>, piece: &str) -> String {
    let Some(left) = left else {
        return piece.to_string();
    };
    let before = trim_end(&left);
    let after = piece.trim_start_matches(is_gap);
    match (before.is_empty(), after.is_empty()) {
        (true, _) => format!("{left}{after}"),
        (false, true) => before.to_string(),
        (false, false) => format!("{before} {after}"),
    }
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
            updated: None,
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

    /// A note as the plan's tables write it: the first line is the title.
    fn keep(text: &str, labels: &[&str]) -> KeepNote {
        let (title, body) = text.split_once('\n').unwrap_or((text, ""));
        labeled(title, body, labels)
    }

    /// What Bob makes of a note, in a few words.
    #[derive(Debug, PartialEq, Eq)]
    enum Outcome {
        /// `(project, machine, task, recipe)`.
        Agent(String, Option<String>, String, String),
        /// The same without `##`: nobody asked for the agent.
        Draft(String, Option<String>, String, String),
        /// `(project, task)`.
        Filed(String, String),
        Asks(String),
        Plain(Option<String>),
    }

    fn agent(project: &str, task: &str, recipe: &str) -> Outcome {
        Outcome::Agent(project.into(), None, task.into(), recipe.into())
    }

    fn on(machine: &str, project: &str, task: &str, recipe: &str) -> Outcome {
        let machine = Some(machine.to_string());
        Outcome::Agent(project.into(), machine, task.into(), recipe.into())
    }

    fn draft(project: &str, task: &str, recipe: &str) -> Outcome {
        Outcome::Draft(project.into(), None, task.into(), recipe.into())
    }

    fn draft_on(
        machine: &str,
        project: &str,
        task: &str,
        recipe: &str,
    ) -> Outcome {
        let machine = Some(machine.to_string());
        Outcome::Draft(project.into(), machine, task.into(), recipe.into())
    }

    fn filed(project: &str, task: &str) -> Outcome {
        Outcome::Filed(project.into(), task.into())
    }

    fn asks(title: &str) -> Outcome {
        Outcome::Asks(title.into())
    }

    /// The task's title and text, one line apart, without the blank end that
    /// a filed note keeps.
    fn task_text(tags: &NoteTags) -> String {
        let KeepContent { title, text, .. } = &tags.task;
        let fields = [title.as_str(), text.as_str()];
        let fields = fields.into_iter().filter(|field| !field.is_empty());
        fields.collect::<Vec<_>>().join("\n").trim_end().to_string()
    }

    fn outcome(note: &KeepNote) -> Outcome {
        match read(note) {
            TagRead::Tagged(tags) if tags.agent => Outcome::Agent(
                tags.project.clone(),
                tags.machine.clone(),
                task_text(&tags),
                tags.recipe(None),
            ),
            TagRead::Tagged(tags) if tags.has_recipe => {
                assert_eq!(tags.hint, None);
                Outcome::Draft(
                    tags.project.clone(),
                    tags.machine.clone(),
                    task_text(&tags),
                    tags.recipe(None),
                )
            }
            TagRead::Tagged(tags) => {
                assert_eq!((&tags.machine, &*tags.recipe(None)), (&None, ""));
                Outcome::Filed(tags.project.clone(), task_text(&tags))
            }
            TagRead::Problem { problem, .. } => {
                assert!(!problem.hint.is_empty());
                Outcome::Asks(problem.title)
            }
            TagRead::Plain { hint, .. } => Outcome::Plain(hint),
        }
    }

    /// The labels Keep makes of `foobar`'s hashtags.
    const FOUR: &[&str] = &["#", "+sase", "grill", "plan"];

    /// With macros between the tags, no run of words holds them all. Labels
    /// for every tag must not turn that into an empty recipe.
    #[test]
    fn macros_between_the_tags_reach_the_recipe() {
        let task = "foobar\n- Some note..";
        let first = format!("{task}\n\n#+sase #grill #plan ##");
        let second = format!("{task}\n\n#+sase #grill #plan");
        for (text, labels) in [
            (first.as_str(), FOUR),
            (first.as_str(), &[]),
            (second.as_str(), FOUR),
            (task, FOUR),
        ] {
            let note = keep(text, labels);
            assert_eq!(
                outcome(&note),
                agent("sase", task, "#grill #plan"),
                "{text:?} {labels:?}"
            );
            assert!(tagged(&note).task_note(&note).labels.is_empty());
        }
        // Without the label `#`, nobody asked for an agent. The split stays.
        for labels in [&FOUR[1..], &[]] {
            let note = keep(&second, labels);
            assert_eq!(outcome(&note), draft("sase", task, "#grill #plan"));
            assert!(tagged(&note).task_note(&note).labels.is_empty());
        }
    }

    /// The note that Bryan reported.
    #[test]
    fn macros_after_the_project_make_a_recipe_without_an_agent() {
        let task = "Add a sase-telegram /capacity command that shows useful information about a machine's capacity!";
        let text = format!("{task}\n#+sase #beau #grill #plan");
        for labels in [&["+sase", "beau", "grill", "plan"][..], &[]] {
            let note = keep(&text, labels);
            assert_eq!(
                outcome(&note),
                draft("sase", task, "#beau #grill #plan"),
                "{labels:?}"
            );
            assert!(!read(&note).agent());
            assert!(tagged(&note).task_note(&note).labels.is_empty());
        }
    }

    #[test]
    fn a_macro_right_after_the_project_starts_a_recipe() {
        let fence = "```\n#+dev #plan\n```";
        let fenced = format!("Fix\n{fence}\n#+bob");
        let cases: &[(&str, &[&str], Outcome)] = &[
            // The machine, wherever it is typed.
            (
                "Fix\n#+bob #@apollo #grill #plan",
                &[],
                draft_on("apollo", "bob", "Fix", "#grill #plan"),
            ),
            (
                "Fix\n#+bob #grill #@apollo #plan",
                &[],
                draft_on("apollo", "bob", "Fix", "#grill #plan"),
            ),
            (
                "Fix\n#@apollo #+bob #grill #plan",
                &[],
                draft_on("apollo", "bob", "Fix", "#grill #plan"),
            ),
            (
                "Fix\n#+bob #plan\nGo on. #@apollo",
                &[],
                draft_on("apollo", "bob", "Fix", "#plan\nGo on."),
            ),
            (
                "Fix\n#+bob #plan",
                &["@apollo"],
                draft_on("apollo", "bob", "Fix", "#plan"),
            ),
            // In prose it is a word, on either side.
            (
                "Move #@apollo off\n#+bob #plan\nAsk #@athena first",
                &[],
                draft("bob", "Move #@apollo off", "#plan\nAsk #@athena first"),
            ),
            (
                "Move #@athena off\n#+bob #plan #@apollo",
                &[],
                draft_on("apollo", "bob", "Move #@athena off", "#plan"),
            ),
            (
                "Fix\n#+bob #plan #@apollo #@athena",
                &[],
                asks("Two machines"),
            ),
            (
                "Fix\n#+bob #plan #@apollo",
                &["@athena"],
                asks("Two machines"),
            ),
            // Macros from in front and from labels lead.
            (
                "Fix\n#grill #+bob #plan",
                &["research"],
                draft("bob", "Fix", "#grill #research #plan"),
            ),
            (
                "Fix\n#+bob #plan:big(a) Check first.\n\nThen  go.",
                &["plan"],
                draft("bob", "Fix", "#plan:big(a) Check first.\n\nThen  go."),
            ),
            // Bob knows a macro's shape, not SASE's list.
            (
                "Buy screws #+dev #errands",
                &[],
                draft("dev", "Buy screws", "#errands"),
            ),
            ("Fix #+bob #!go now", &[], draft("bob", "Fix", "#!go now")),
            // Nothing in front: the recipe names the task.
            (
                "#+bob #plan Speed it up.",
                &[],
                draft("bob", "Speed it up.", "#plan Speed it up."),
            ),
            // No macro right after the `#+name`.
            ("Fix\n#+dev M4 #plan", &[], filed("dev", "Fix\nM4 #plan")),
            ("Fix\n#plan #+dev", &[], filed("dev", "Fix\n#plan")),
            ("Fix\n#+dev #123", &[], filed("dev", "Fix\n#123")),
            ("Fix\n#+dev\n#plan", &[], filed("dev", "Fix\n\n#plan")),
            // Labels alone start none either.
            ("Fix", &["+dev", "plan"], filed("dev", "Fix")),
            (&fenced, &[], filed("bob", &format!("Fix\n{fence}"))),
            // `##plan` is text, until a macro makes a recipe of it.
            ("Fix\n#+dev ##plan", &[], filed("dev", "Fix\n##plan")),
            (
                "Fix\n#+dev ##plan #grill",
                &[],
                asks("Write #plan, not ##plan"),
            ),
            (
                "Fix\n#+dev #plan ##grill",
                &[],
                asks("Write #grill, not ##grill"),
            ),
            // An unclear `##` still asks first.
            (
                "Use ## here\n#+dev #plan",
                &[],
                asks("Put ## and #+dev together"),
            ),
        ];
        for (text, labels, expected) in cases {
            let label = format!("{text:?} {labels:?}");
            assert_eq!(&outcome(&keep(text, labels)), expected, "{label}");
        }
        // Only a sync can put a title on a note, and only on an agent's.
        let agent = |text: &str| read(&keep(text, &[])).agent();
        assert!(!agent("Fix\n#+dev #plan ##grill"));
        assert!(!agent("Fix\n#+bob #plan #@apollo #@athena"));
        assert!(agent("Use ## here\n#+dev #plan"));
    }

    /// Every other row of the plan's table, in its order.
    #[test]
    fn the_rules_read_every_example_of_the_plan() {
        let cases: &[(&str, &[&str], Outcome)] = &[
            (
                "Fix\n## #+tailnet #@apollo #plan Check first.",
                &[],
                on("apollo", "tailnet", "Fix", "#plan Check first."),
            ),
            (
                "Fix\n#+sase #plan #@apollo ##",
                &[],
                on("apollo", "sase", "Fix", "#plan"),
            ),
            (
                "Fix ##\nIt pages twice.\n#+sase #plan",
                &[],
                agent("sase", "Fix\nIt pages twice.", "#plan"),
            ),
            (
                "Fix\n#+sase #plan\n##\nGo on.",
                &[],
                agent("sase", "Fix", "#plan\nGo on."),
            ),
            (
                "Fix\n#+sase #plan\n## Details\nCheck X",
                &["#"],
                agent("sase", "Fix", "#plan\n## Details\nCheck X"),
            ),
            (
                "Design\n## Goals\nShip it\n#+bob",
                &[],
                filed("bob", "Design\n## Goals\nShip it"),
            ),
            (
                "Use ## instead of the old tag\n#+sase",
                &[],
                asks("Put ## and #+sase together"),
            ),
            (
                "Use ## instead of the old tag\n#+sase",
                &["#"],
                agent("sase", "Use ## instead of the old tag", ""),
            ),
            (
                "## Fix the pager #+sase",
                &[],
                asks("Put ## and #+sase together"),
            ),
            (
                "Rename\n#+bob-cli ##grill ##plan",
                &["#", "+bob-cli", "#grill", "#plan"],
                asks("Write #grill, not ##grill"),
            ),
            (
                "Fix\n#grill #plan #+sase ##",
                &[],
                agent("sase", "Fix", "#grill #plan"),
            ),
            (
                "Fix\n#grill #plan #+sase ##",
                FOUR,
                agent("sase", "Fix", "#grill #plan"),
            ),
            ("Fix\n#plan ##", &["+sase"], agent("sase", "Fix", "#plan")),
            (
                "Reboot #@Apollo first\n#+bob ##",
                &[],
                asks("Put ## and #@Apollo together"),
            ),
            (
                "Fix\n#+bob +sase Go ##",
                &["plan"],
                agent("bob", "Fix", "+sase #plan Go"),
            ),
            (
                "Fix\n#+bob #research_swarm:: look into this ##",
                &["research_swarm"],
                agent("bob", "Fix", "#research_swarm:: look into this"),
            ),
            (
                "Fix\n#+bob go ##",
                &["Work", "to do", "plan"],
                agent("bob", "Fix", "#plan go"),
            ),
            (
                "#+bob #plan Speed up the import. ##",
                &[],
                agent(
                    "bob",
                    "Speed up the import.",
                    "#plan Speed up the import.",
                ),
            ),
            (
                "Fix\n#sase #+bob #plan",
                &[],
                draft("bob", "Fix", "#sase #plan"),
            ),
            (
                "Tell them ##",
                &[],
                Outcome::Plain(Some("## needs #+project".into())),
            ),
            // The one false alarm: the price of "anywhere".
            (
                "Explain ##\nto people using #+bob",
                &[],
                agent("bob", "Explain\nto people using", ""),
            ),
        ];
        for (text, labels, expected) in cases {
            let label = format!("{text:?} {labels:?}");
            assert_eq!(&outcome(&keep(text, labels)), expected, "{label}");
        }
        let note = keep("Fix\n#+bob go ##", &["Work", "to do", "plan"]);
        assert_eq!(tagged(&note).task_note(&note).labels, ["Work", "to do"]);
    }

    #[test]
    fn a_typed_tag_counts_by_its_place() {
        for (text, expected) in [
            // At the end of a line, or beside any `#word`.
            ("Fix #+bob\nGo ##", agent("bob", "Fix", "Go")),
            ("Fix #+bob\n## #!go now", agent("bob", "Fix", "#!go now")),
            (
                "Fix #+bob\nSee #ideas ## now",
                agent("bob", "Fix", "See #ideas now"),
            ),
            // `#123` and ordinary words are not `#words`.
            (
                "Fix #+bob\nSee #123 ## now",
                asks("Put ## and #+bob together"),
            ),
            (
                "Fix #+bob\nSee this ## now",
                asks("Put ## and #+bob together"),
            ),
            // Punctuation and code make it ordinary text.
            (
                "Fix #+bob\nSee `##` ##. ###",
                filed("bob", "Fix\nSee `##` ##. ###"),
            ),
            // A heading is only that, unless the `#+name` is on its line.
            ("Fix #+bob\n  ## Goals", filed("bob", "Fix\n  ## Goals")),
            ("Fix\n## Go to #+bob now", asks("Put ## and #+bob together")),
            // Once one `##` asks for an agent, the others are text.
            (
                "Fix the ## tag\n#+bob go ##",
                agent("bob", "Fix the ## tag", "go"),
            ),
            // The first `#+name` counts anywhere, a repeat where `##` would.
            (
                "Fix\nin #+bob now\nand #+BOB too\n#+bob ##",
                agent("bob", "Fix\nin", "now\nand #+BOB too"),
            ),
            // One machine that counts is enough.
            (
                "Move #@apollo off\n#+bob ## #@apollo",
                on("apollo", "bob", "Move #@apollo off", ""),
            ),
            // Any case, any whitespace, and no zero-width characters.
            ("Fix\n#@Apollo\t#+bob\t##", on("Apollo", "bob", "Fix", "")),
            (
                "Fix\n\u{200B}##\u{FEFF} #+bob go",
                agent("bob", "Fix", "go"),
            ),
            ("Fix\n#+bob go\u{200B}##", agent("bob", "Fix", "go")),
        ] {
            assert_eq!(outcome(&keep(text, &[])), expected, "{text:?}");
        }
    }

    #[test]
    fn the_rest_of_the_note_is_copied_exactly() {
        for (text, task, recipe) in [
            // The recipe keeps its lines, blanks, and indentation.
            (
                "Fix\n## #+bob\n\n    code\n\n  more \n",
                "Fix",
                "    code\n\n  more",
            ),
            ("Fix\n#+bob ##\n\tcode", "Fix", "\tcode"),
            ("Fix\n#+bob\n##\n  code", "Fix", "  code"),
            (
                "Fix\n#+bob\n  #@apollo #plan\n  go ##",
                "Fix",
                "  #plan\n  go",
            ),
            // A gap closes to one space, and a line of tags goes as a whole.
            (
                "Fix  it #ideas ##  now\n\n#@apollo ##\nPlease\n#+bob",
                "Fix  it now\n\nPlease",
                "#ideas",
            ),
            (
                "Fix\n#+bob a  b #ideas ##\t#@apollo c\n## #@apollo\n\nd",
                "Fix",
                "a  b #ideas c\n\nd",
            ),
            // Macros in front of the tags keep their arguments.
            (
                "Fix\n#gh:me/repo #model+ #+bob ##\nGo",
                "Fix",
                "#gh:me/repo #model+\nGo",
            ),
            // Away from the tags they are words of the task.
            ("Fix #plan b\n#+bob ##", "Fix #plan b", ""),
        ] {
            let tags = tagged(&keep(text, &[]));
            assert!(tags.agent, "{text:?}");
            // An empty line in the title would hide a line that was lost.
            let task_text = format!("{}\n{}", tags.task.title, tags.task.text);
            assert_eq!(task_text.trim_end(), task, "{text:?}");
            assert_eq!(tags.recipe(None), recipe, "{text:?}");
        }
        // With no typed `#+name`, all of the note is the task.
        let source = labeled("Fix", " It pages. \n\n", &["#", "+bob"]);
        assert_eq!(tagged(&source).task, source.content);
    }

    #[test]
    fn nothing_in_a_closed_code_fence_is_a_tag() {
        let fence = "```\n#@apollo ##\n##grill #+dev\n```";
        for (text, expected) in [
            (
                format!("Fix\n{fence}\n#+bob ##"),
                agent("bob", &format!("Fix\n{fence}"), ""),
            ),
            (
                format!("Fix\n#+bob ##\n{fence}"),
                agent("bob", "Fix", fence),
            ),
            (
                format!("Fix\n{fence}\n#+bob"),
                filed("bob", &format!("Fix\n{fence}")),
            ),
            (format!("Fix\n{fence}"), Outcome::Plain(None)),
            // A label names the macro even when a fence shows it.
            (
                "Fix\n~~~ ##\n#plan\n~~~\n#+bob ##".to_string(),
                agent("bob", "Fix\n~~~ ##\n#plan\n~~~", "#plan"),
            ),
            // Nothing closes this one, so it is ordinary text.
            (
                "Fix\n#+bob go\n```\n#@apollo ##".to_string(),
                on("apollo", "bob", "Fix", "go\n```"),
            ),
        ] {
            let labels: &[&str] =
                if text.contains("~~~") { &["plan"] } else { &[] };
            assert_eq!(outcome(&keep(&text, labels)), expected, "{text}");
        }
    }

    #[test]
    fn a_project_alone_files_the_whole_note() {
        for ((title, text), task) in [
            (("Buy wood screws", "#+dev"), ("Buy wood screws", "")),
            (("Buy #+dev screws", "M4"), ("Buy screws", "M4")),
            (("#+dev", "Buy screws\n  M4"), ("", "Buy screws\n  M4")),
            (("", "One\n#+dev\nTwo"), ("", "One\n\nTwo")),
            (("", "One #+dev \n #+DEV\nTwo"), ("", "One\nTwo")),
            // Without `##` or a macro there is no recipe to split off.
            (("Buy", "#+dev now #plan it"), ("Buy", "now #plan it")),
            (("Buy", "#+dev ##plan"), ("Buy", "##plan")),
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
        assert_eq!(tags.hint.as_deref(), Some("#@apollo needs ##"));
        // Two machines are no problem when nothing runs.
        let tags = tagged(&note("Compare #@apollo and #@athena", "#+dev"));
        assert_eq!(tags.task.title, "Compare #@apollo and #@athena");
    }

    #[test]
    fn a_link_is_read_without_its_tags_and_never_with_a_recipe() {
        let link = "https://example.com/post";
        let read = |note: &KeepNote| {
            link_note(note).map(|note| note.content.text.clone())
        };
        for text in [link.to_string(), format!("{link} #+dev")] {
            assert_eq!(read(&note("", &text)).as_deref(), Some(link));
        }
        // Labels alone make no recipe, so this is still a link.
        for labels in [&["+dev"][..], &["+dev", "errands"]] {
            assert_eq!(read(&labeled("", link, labels)).as_deref(), Some(link));
        }
        // Contradicting tags stay where they are.
        let two = format!("{link} #+dev #+bob");
        assert_eq!(read(&note("", &two)), Some(two.clone()));
        for agent in [
            note("", &format!("{link} ## #+dev")),
            note("", &format!("{link} ## maybe #+dev")),
            // A clip has no place for a recipe.
            note("", &format!("{link} #+dev #plan")),
            labeled("", link, &["#"]),
            labeled("", link, &["#", "+dev", "+bob"]),
        ] {
            assert_eq!(read(&agent), None, "{agent:?}");
        }
    }

    #[test]
    fn notes_without_a_project_are_plain() {
        for (title, text, hint) in [
            ("Buy milk", "", None),
            ("Go", "## #@apollo", Some("## needs #+project")),
            ("Tell them ##", "", Some("## needs #+project")),
            ("Reboot #@apollo", "", Some("#@apollo needs ##")),
            // A `##` that does not count asks nothing.
            ("Tell ## to hurry", "## Why", None),
            // Words that only look like tags.
            ("Write about `##` and ##:", "", None),
            ("Use #+bob. or (#+bob) or #+", "#+a/b #@", None),
            ("Mail## ##_ ##agent #sase", "x#+bob", None),
        ] {
            assert_eq!(
                read(&note(title, text)),
                TagRead::Plain {
                    agent: hint.is_some_and(|hint| hint.starts_with("## ")),
                    hint: hint.map(str::to_string)
                },
                "{title:?} / {text:?}"
            );
        }
    }

    #[test]
    fn contradicting_tags_are_problems() {
        use TagProblemKind::{Apart, DoubleHash, TwoMachines, TwoProjects};
        for (title, text, kind, words) in [
            ("Fix", "#+bob #+dev", TwoProjects, "Two projects"),
            ("Fix", "## #+bob Like #+dev", TwoProjects, "Two projects"),
            (
                "Fix",
                "## #+bob #@athena #@apollo",
                TwoMachines,
                "Two machines",
            ),
            (
                "Compare #@athena with it",
                "#+bob #@apollo ##",
                TwoMachines,
                "Two machines",
            ),
            (
                "Explain ## to people",
                "using #+bob",
                Apart,
                "Put ## and #+bob together",
            ),
            (
                "Fix",
                "#+bob ## Check #@Apollo first",
                Apart,
                "Put ## and #@Apollo together",
            ),
            (
                "Fix",
                "#+bob ##\nThen ##grill(deep) it",
                DoubleHash,
                "Write #grill, not ##grill",
            ),
            (
                "Fix",
                "##plan:big ## #+bob",
                DoubleHash,
                "Write #plan, not ##plan",
            ),
            (
                "Fix",
                "##+bob-cli, #+bob ##",
                DoubleHash,
                "Write #+bob-cli, not ##+bob-cli",
            ),
            (
                "Fix",
                "#+bob ## ##@apollo",
                DoubleHash,
                "Write #@apollo, not ##@apollo",
            ),
        ] {
            assert_eq!(
                problem(&note(title, text)),
                (kind, words.to_string()),
                "{title:?} / {text:?}"
            );
        }
        assert_eq!(TwoProjects.as_str(), "two_projects");
        assert_eq!(DoubleHash.as_str(), "double_hash");
        // Only a sync can put a title on a note that may want an agent.
        let agent = |text: &str| read(&note("Fix", text)).agent();
        assert!(!agent("#+bob #+dev"));
        assert!(agent("Use ## in #+bob now"));
        assert!(agent("Use ## in #+bob or #+dev now"));
    }

    #[test]
    fn a_double_hash_away_from_the_tags_is_text() {
        let tags = tagged(&note("Explain ##grill there", "#+bob ##"));
        assert_eq!(tags.task.title, "Explain ##grill there");
    }

    #[test]
    fn hints_say_how_to_fix_the_note() {
        let hint = |text: &str, labels: &[&str]| match read(&keep(text, labels))
        {
            TagRead::Problem { problem, .. } => problem.hint,
            other => panic!("expected a problem, got {other:?}"),
        };
        for (text, labels, expected) in [
            (
                "Use ## here\n#+bob",
                &[][..],
                "to start an agent, end a line with ## or add the Keep label #",
            ),
            (
                "On #@apollo first\n#+bob ##",
                &[],
                "end a line with #@apollo, or add the Keep label @apollo",
            ),
            ("Fix\n#+bob ##grill ##", &[], "take one # off"),
            (
                "Fix\n#+bob ##grill ##",
                &["#", "#plan", "#grill"],
                "take one # off, and rename the Keep label to grill",
            ),
            ("Fix\n#+bob ##", &["#plan"], "rename the Keep label to plan"),
        ] {
            assert_eq!(hint(text, labels), expected, "{text:?}");
        }
    }

    #[test]
    fn labels_are_tags_for_the_whole_note() {
        // With labels only, all the text is the task.
        for labels in [["##", "#+bob", "Home"], ["#", "+bob", "Home"]] {
            let source = labeled("Fix it", "Tell #plan soon.", &labels);
            let tags = tagged(&source);
            assert!(tags.agent);
            assert_eq!(tags.task, source.content);
            assert_eq!(tags.recipe(None), "");
            assert_eq!(tags.task_note(&source).labels, ["Home"]);
        }
        // A label never has to sit beside a typed tag.
        let tags = tagged(&labeled("Fix it", "#+bob go", &["#", "@apollo"]));
        assert_eq!(tags.machine.as_deref(), Some("apollo"));
        assert_eq!(tags.recipe(None), "go");
        // It settles a typed tag that does not count, which stays as text.
        let source = labeled("On #@apollo now", "#+bob ##", &["@apollo"]);
        let tags = tagged(&source);
        assert_eq!(tags.machine.as_deref(), Some("apollo"));
        assert_eq!(tags.task.title, "On #@apollo now");
        assert_eq!(
            problem(&labeled("Fix", "#+bob", &["+dev"])).0,
            TagProblemKind::TwoProjects
        );
        // Without an agent, all but the project keep their place on the 🏷
        // line.
        let labels = ["@apollo", "bob", "+x y", "sase", "#plan"];
        let source = labeled("Fix", "#+bob", &labels);
        assert_eq!(tagged(&source).task_note(&source).labels, labels);
    }

    #[test]
    fn a_macro_that_is_only_a_label_joins_the_recipe() {
        for (text, labels, recipe) in [
            ("Fix\n#+bob ##", &["plan"][..], "#plan"),
            (
                "Fix\n#+bob ## go",
                &["plan", "sase/x_1"],
                "#plan #sase/x_1 go",
            ),
            ("Fix\n#+bob ##\n  go", &["plan"], "#plan\n  go"),
            // Typed macros from in front come first.
            (
                "Fix\n#grill #+bob ## go",
                &["plan", "grill"],
                "#grill #plan go",
            ),
            // A macro that is there already, with or without arguments.
            ("Fix\n#+bob #plan:big ##", &["plan"], "#plan:big"),
            ("Fix\n#+bob #!plan(a, b) ##", &["plan"], "#!plan(a, b)"),
            // In the task it is a word, and its label still counts.
            ("Fix #plan b\n#+bob ##", &["plan"], "#plan"),
            // `+project` stays in front, wherever the recipe starts.
            ("Fix\n#+bob ##\n+sase\nGo", &["plan"], "+sase #plan\nGo"),
            ("Fix\n#+bob ##\n+ Go", &["plan"], "#plan\n+ Go"),
            // Not shaped like a macro.
            (
                "Fix\n#+bob go ##",
                &["Plan", "a-b", "1st", "a/", "/a"],
                "go",
            ),
        ] {
            let tags = tagged(&keep(text, labels));
            assert_eq!(tags.recipe(None), recipe, "{text:?} {labels:?}");
        }
    }

    #[test]
    fn checklist_items_split_like_lines() {
        let tags = tagged(&list(
            "Fix it",
            vec![
                item("first", true, false),
                item("second ## #+bob go", false, false),
                item("third", false, false),
                item("", false, false),
                item("fourth #@apollo", true, true),
                item("##", false, false),
            ],
        ));
        assert_eq!(
            tags.task.items,
            [item("first", true, false), item("second", false, false)]
        );
        assert_eq!(tags.recipe(None), "go\n- [ ] third\n  - [x] fourth");
        assert_eq!(tags.machine.as_deref(), Some("apollo"));

        let tags = tagged(&list(
            "## #+tailnet",
            vec![item("one", false, false), item("two", true, false)],
        ));
        assert_eq!(tags.task.title, "one");
        assert_eq!(
            tags.recipe(Some("tailnet")),
            "+tailnet\n- [ ] one\n- [x] two"
        );

        // Labels only: an item that held nothing but tags goes.
        let mut source = list(
            "Fix it",
            vec![item("first", false, false), item("#plan ##", false, false)],
        );
        source.labels = vec!["+bob".to_string()];
        let tags = tagged(&source);
        assert_eq!(tags.task.items, [item("first", false, false)]);
        assert_eq!(tags.recipe(None), "#plan");

        let tags = tagged(&list(
            "Buy",
            vec![item("nails", false, false), item("#+dev", false, false)],
        ));
        assert_eq!(tags.task.items, [item("nails", false, false)]);
    }

    #[test]
    fn an_alias_leads_the_recipe_once() {
        for (text, labels, recipe) in [
            ("## #+tailnet #plan Go", &[][..], "+tailnet #plan Go"),
            ("## #+tailnet\nGo", &[], "+tailnet\nGo"),
            ("## #+tailnet", &[], "+tailnet"),
            ("## #+tailnet +sase Go", &[], "+sase Go"),
            ("#+tailnet Go ##", &["plan"], "+tailnet #plan Go"),
            ("#+tailnet ##\nGo", &["plan"], "+tailnet #plan\nGo"),
            ("#+tailnet +sase Go ##", &["plan"], "+sase #plan Go"),
        ] {
            let tags = tagged(&labeled("Fix it", text, labels));
            assert_eq!(tags.recipe(Some("tailnet")), recipe, "{text:?}");
        }
    }

    #[test]
    fn a_note_with_nothing_in_front_is_named_by_its_recipe() {
        for (title, text, name) in [
            (
                "",
                "## #+bob #plan Speed up the import.\nMore.",
                "Speed up the import.",
            ),
            (
                "## #+bob",
                "%model(opus, sonnet) #!go\n# Speed it up",
                "Speed it up",
            ),
            ("", "## #+bob +sase - see #123 first", "- see #123 first"),
            ("", "## #+bob\n- #plan\n- Speed it up", "Speed it up"),
        ] {
            let tags = tagged(&note(title, text));
            assert_eq!(tags.task.title, name, "{text:?}");
            assert_eq!(tags.task.text, "", "{text:?}");
            assert!(!tags.untitled, "{text:?}");
        }
    }

    #[test]
    fn a_note_needs_words_or_a_picture() {
        for text in ["## #+bob", "#+bob", "## #+bob #plan %fast"] {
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
            "##",
            "#+bob",
            "#+Bob",
            "#@apollo",
            "#plan",
            "#grill:big",
            "%fast",
            "+sase",
            "`##`",
            "#+bob.",
            "#123",
            "relay",
            "key",
            "🔑",
        ]);
        let gap = prop::sample::select(vec![
            " ", " ", "  ", "\t", "\u{200B}", "\n", "\n\n", "\n```\n",
        ]);
        prop::collection::vec((word, gap), 0..8).prop_map(|pairs| {
            pairs
                .into_iter()
                .flat_map(|(word, gap)| [word, gap])
                .collect()
        })
    }

    fn some_labels() -> impl Strategy<Value = Vec<String>> {
        prop::sample::subsequence(
            vec!["#", "+bob", "@apollo", "plan", "research", "Work"],
            0..=6,
        )
        .prop_map(|labels| labels.into_iter().map(str::to_string).collect())
    }

    /// Take the words of `part` out of `all`, in order, and return the rest
    /// of `all`. `None` when `part` is not in it that way.
    fn without_words(all: &[String], part: &[String]) -> Option<Vec<String>> {
        let mut wanted = part.iter().peekable();
        let rest = all
            .iter()
            .filter(|word| wanted.next_if_eq(word).is_none())
            .cloned()
            .collect();
        wanted.peek().is_none().then_some(rest)
    }

    proptest! {
        /// Every word of the note is in the task, in the recipe, or is one of
        /// Bob's tags. Both keep the words' order, apart from macros that
        /// moved to the front of the recipe. A word that is not in the note
        /// comes from a label.
        #[test]
        fn nothing_is_lost(
            title in field(),
            text in field(),
            items in prop::collection::vec((field(), any::<bool>()), 0..3),
            labels in some_labels(),
        ) {
            let mut source = note(&title, &text);
            source.labels = labels;
            source.content.items = items
                .into_iter()
                .map(|(text, checked)| item(&text, checked, false))
                .collect();
            let TagRead::Tagged(tags) = read(&source) else {
                return Ok(());
            };
            let all = content_words(&source.content);
            let task = content_words(&tags.task);
            if !tags.has_recipe {
                let cut = all.len() - task.len();
                let whole = (0..=task.len()).any(|at| {
                    all[..at] == task[..at]
                        && all[at + cut..] == task[at..]
                        && all[at..at + cut].iter().all(|word| {
                            Tag::parse(word).is_some_and(|tag| {
                                tag.project().is_some()
                            })
                        })
                });
                prop_assert!(whole, "{all:?} became {task:?}");
                return Ok(());
            }

            let recipe: Vec<String> = words(&tags.recipe)
                .into_iter()
                .filter(|word| !matches!(&**word, "-" | "[" | "]" | "[x]"))
                .collect();
            // The recipe is the end of the note, but for Bob's tags.
            let reversed = |words: &[String]| -> Vec<String> {
                words.iter().rev().cloned().collect()
            };
            let rest = without_words(&reversed(&all), &reversed(&recipe));
            prop_assert!(rest.is_some(), "{all:?} became {recipe:?}");
            let mut rest = reversed(&rest.unwrap());
            // A task that its recipe names had nothing in front of the tags.
            let task_words = without_words(&rest, &task);
            let named_by_recipe = task_words.is_none();
            prop_assert!(!named_by_recipe || tags.task.text.is_empty());
            rest = task_words.unwrap_or(rest);
            for word in &tags.macros {
                if let Some(at) = rest.iter().position(|left| left == word) {
                    rest.remove(at);
                } else {
                    let label = word.trim_start_matches('#').to_string();
                    prop_assert!(source.labels.contains(&label), "{word}");
                }
            }
            for word in &rest {
                prop_assert!(Tag::parse(word).is_some(), "lost {word}");
            }
            // No tag that would count is left in the recipe. Checklist items
            // are lines of their own there, which can move a code fence.
            if source.content.items.is_empty() {
                for word in read_words(&tags.recipe) {
                    let left = word.tag().is_some() && word.last;
                    prop_assert!(!left, "{:?}", tags.recipe);
                }
            }
        }
    }
}
