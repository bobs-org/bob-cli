//! Where a task of a pair belongs, from its line alone.
//!
//! The rules are in `docs/idea-notes.md`, "Where a task lives". Nothing here
//! reads the vault, the clock, or a config.

use chrono::NaiveDate;

use crate::native::{
    agent_tags,
    collect_done::{
        has_task_tag, split_line_ending, task_block_end,
        trailing_block_id_in_line,
    },
    config::PriorityProperty,
    freshness::placement::read_freshness,
    markdown,
    note_tasks::{clean_description, is_ref_task_kind},
    task_complete::is_recurring_task_line,
    task_dependencies::inline_code_spans,
    task_fields::inline_fields,
    task_status_hooks::task_metadata,
};

const GLOBAL_FILTER: &str = "#task";

/// One note of a pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Half {
    /// The owner.
    Main,
    Idea,
}

/// Where a task belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    MainNote,
    /// Parked, at this index of the configured priority levels.
    IdeaNote(usize),
    /// Stays in the idea note until it is answered or the day ends.
    DueToday,
    /// Stays wherever it is.
    Unsure(Doubt),
}

/// Why Bob cannot place a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Doubt {
    TwoPriorities,
}

impl Doubt {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::TwoPriorities => "two_priorities",
        }
    }

    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::TwoPriorities => "it has more than one priority",
        }
    }
}

/// What placing depends on besides the line.
pub(crate) struct Rules<'a> {
    /// The day reconcile settles with.
    pub(crate) today: NaiveDate,
    pub(crate) priority: &'a PriorityProperty,
}

impl Rules<'_> {
    /// Where the top-level task on `line`, which is in `half`, belongs. The
    /// first rule that matches wins.
    pub(crate) fn place(&self, half: Half, line: &str) -> Place {
        let line = without_code(line);
        if trailing_block_id_in_line(&line).as_deref() == Some("prj")
            || is_recurring_task_line(&line)
            || !agent_tags::line_tags(&line).is_empty()
            || is_ref_task_kind(&line, GLOBAL_FILTER)
        {
            return Place::MainNote;
        }
        let priorities = inline_fields(&line, self.priority.name());
        if priorities.len() > 1 {
            return Place::Unsure(Doubt::TwoPriorities);
        }
        let status = checkbox(&line);
        if status == Some('?')
            && let Some(level) = priorities.first().and_then(|field| {
                let found = self.priority.level_for_value(&field.value)?;
                self.priority
                    .levels()
                    .iter()
                    .position(|level| level == found)
            })
        {
            return Place::IdeaNote(level);
        }
        if half == Half::Idea
            && status == Some(' ')
            && scheduled(&line) == Some(self.today)
            && read_freshness(&line, self.today).fresh != Some(self.today)
        {
            return Place::DueToday;
        }
        Place::MainNote
    }
}

/// `line` with inline code blanked, every other byte in its place.
fn without_code(line: &str) -> String {
    let mut out = line.to_string();
    for span in inline_code_spans(line) {
        let blank = " ".repeat(span.len());
        out.replace_range(span, &blank);
    }
    out
}

/// The status of a `- [c]` row at the start of a line, the only form the move
/// engine carries.
fn checkbox(line: &str) -> Option<char> {
    let rest = line.strip_prefix("- [")?;
    let status = rest.chars().next()?;
    let after = rest[status.len_utf8()..].strip_prefix(']')?;
    (after.is_empty() || after.starts_with(char::is_whitespace))
        .then_some(status)
}

/// The scheduled date, read the way the schedule settle reads it.
pub(super) fn scheduled(line: &str) -> Option<NaiveDate> {
    let line = without_code(line);
    let body = line.split_once(']')?.1.trim();
    let block_id = trailing_block_id_in_line(&line);
    task_metadata(body, block_id.as_deref()).scheduled
}

/// A task at the start of a line, with everything that moves with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TopTask {
    /// Zero-based.
    pub(crate) line: usize,
    /// One past its last line. At the end of a note this covers blank lines.
    pub(crate) end: usize,
    /// The task line, without its ending.
    pub(crate) text: String,
    /// The block ends inside a code fence or comment, so nobody can tell
    /// where the task ends.
    pub(crate) is_torn: bool,
}

impl TopTask {
    pub(crate) fn block_id(&self) -> Option<String> {
        trailing_block_id_in_line(&self.text)
    }

    pub(crate) fn status(&self) -> Option<char> {
        checkbox(&self.text)
    }

    pub(crate) fn title(&self) -> String {
        let body = self.text.split_once(']').map_or("", |(_, body)| body);
        clean_description(
            body.trim_start(),
            GLOBAL_FILTER,
            self.block_id().as_deref(),
        )
    }

    pub(crate) fn holds(&self, line: usize) -> bool {
        (self.line..self.end).contains(&line)
    }
}

/// Every live top-level task of a note, in any section. Tasks in
/// frontmatter, code, and comments are not live.
pub(crate) fn top_tasks(contents: &str) -> Vec<TopTask> {
    let lines: Vec<&str> = contents.split_inclusive('\n').collect();
    let hidden = markdown::non_content_line_indexes(&lines);
    let mut tasks = Vec::new();
    for (line, raw) in lines.iter().enumerate() {
        let text = split_line_ending(raw).0;
        if hidden.contains(&line)
            || checkbox(text).is_none()
            || !has_task_tag(&without_code(text))
        {
            continue;
        }
        let end = task_block_end(&lines, line, 0);
        tasks.push(TopTask {
            line,
            end,
            text: text.to_string(),
            is_torn: hidden.contains(&end) && hidden.contains(&(end - 1)),
        });
    }
    tasks
}
