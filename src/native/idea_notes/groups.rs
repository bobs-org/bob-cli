//! The groups under `## Tasks` in an idea note: `Due today`, then one per
//! priority level, each soonest first.
//!
//! Text in, text out. Only the mover calls this, so rows never jump while
//! Bryan reads the note.

use std::collections::{BTreeMap, BTreeSet};

use super::place::{scheduled, top_tasks, TopTask};
use crate::native::{
    markdown::{self, split_line_ending},
    task_move::transplant::document_line_ending,
};

const TASKS: &str = "Tasks";
pub(crate) const DUE_TODAY: &str = "Due today";

/// Group the tasks of an idea note. `labels` are the priority labels in
/// order. `group_of` gives a task's group, 0 for due today and then one per
/// label, or `None` for a task that stays above the groups.
///
/// `None` when the note is grouped already, whatever its blank lines look
/// like. An error says why the note was left alone.
pub(crate) fn regroup(
    contents: &str,
    labels: &[String],
    group_of: &dyn Fn(&TopTask) -> Option<usize>,
) -> Result<Option<String>, String> {
    let titles: Vec<&str> = std::iter::once(DUE_TODAY)
        .chain(labels.iter().map(String::as_str))
        .collect();
    let note = Note::read(contents);
    if note.tasks.values().any(|task| task.is_torn) {
        return Err("a task ends inside a code block or comment".to_string());
    }
    let after = note.grouped(&titles, group_of);
    if solid_lines(contents).eq(solid_lines(&after)) {
        return Ok(None);
    }
    let adds_tasks = note.section.is_none();
    let authored = |text: &str, adds_tasks: bool| {
        let mut lines: Vec<String> = solid_lines(text)
            .filter(|line| {
                !matches!(
                    markdown::atx_heading(line),
                    Some((3, title)) if titles.contains(&title)
                )
            })
            .map(str::to_string)
            .collect();
        if adds_tasks {
            lines.push(format!("## {TASKS}"));
        }
        lines.sort_unstable();
        lines
    };
    if authored(contents, adds_tasks) != authored(&after, false) {
        return Err("grouping would have changed its text".to_string());
    }
    Ok(Some(after))
}

fn solid_lines(text: &str) -> impl Iterator<Item = &str> {
    text.split_inclusive('\n')
        .map(|line| split_line_ending(line).0)
        .filter(|line| !line.trim().is_empty())
}

struct Note<'a> {
    lines: Vec<&'a str>,
    hidden: BTreeSet<usize>,
    /// By first line.
    tasks: BTreeMap<usize, TopTask>,
    /// The line of `## Tasks`, and one past the last line of its section.
    section: Option<(usize, usize)>,
    newline: &'static str,
}

/// What a part of the `## Tasks` section holds.
#[derive(Default)]
struct Part {
    /// Runs of lines that belong to no task.
    prose: Vec<String>,
    /// Everything from a deeper heading on, which stays as it is.
    tail: Option<String>,
}

impl<'a> Note<'a> {
    fn read(contents: &'a str) -> Self {
        let lines: Vec<&str> = contents.split_inclusive('\n').collect();
        let hidden = markdown::non_content_line_indexes(&lines);
        let tasks = top_tasks(contents)
            .into_iter()
            .map(|task| (task.line, task))
            .collect();
        let mut note = Self {
            lines,
            hidden,
            tasks,
            section: None,
            newline: document_line_ending(contents),
        };
        note.section = (0..note.lines.len())
            .find(|line| note.atx(*line) == Some((2, TASKS)))
            .map(|start| {
                let end = (start + 1..note.lines.len())
                    .find(|line| {
                        note.level(*line).is_some_and(|level| level <= 2)
                    })
                    .unwrap_or(note.lines.len());
                (start, end)
            });
        note
    }

    fn text(&self, line: usize) -> &'a str {
        split_line_ending(self.lines[line]).0
    }

    /// The live `#` heading on a line. One inside a task's block is part of
    /// the task.
    fn atx(&self, line: usize) -> Option<(usize, &'a str)> {
        let is_in_task = self
            .tasks
            .range(..=line)
            .next_back()
            .is_some_and(|(_, task)| task.holds(line));
        if is_in_task || self.hidden.contains(&line) {
            return None;
        }
        markdown::atx_heading(self.text(line))
    }

    /// The level of a heading on this line, underlined ones included.
    fn level(&self, line: usize) -> Option<usize> {
        if let Some((level, _)) = self.atx(line) {
            return Some(level);
        }
        let text = self.text(line);
        let is_paragraph = !self.hidden.contains(&line)
            && !text.trim().is_empty()
            && !text.starts_with([' ', '\t', '-', '*', '+', '>', '|']);
        let below = line + 1;
        (is_paragraph
            && below < self.lines.len()
            && !self.hidden.contains(&below))
        .then(|| markdown::setext_underline(self.text(below)))
        .flatten()
    }

    fn raw(&self, start: usize, end: usize) -> String {
        self.lines[start..end].concat()
    }

    fn grouped(
        &self,
        titles: &[&str],
        group_of: &dyn Fn(&TopTask) -> Option<usize>,
    ) -> String {
        let mut groups: Vec<Vec<&TopTask>> = vec![Vec::new(); titles.len()];
        let mut above = Vec::new();

        // Tasks before the first heading have no section of their own.
        let body = (0..self.lines.len())
            .find(|line| self.level(*line).is_some())
            .unwrap_or(self.lines.len());
        let mut gathered = BTreeSet::new();
        for task in self.tasks.range(..body).map(|(_, task)| task) {
            if let Some(group) = group_of(task) {
                groups[group].push(task);
                gathered.extend(task.line..task.end);
            }
        }

        let (start, end) =
            self.section.unwrap_or((self.lines.len(), self.lines.len()));
        let mut cuts: Vec<usize> = (start + 1..end)
            .filter(|line| self.atx(*line).is_some_and(|(level, _)| level == 3))
            .collect();
        cuts.push(end);
        let mut intake = Part::default();
        let mut parts: Vec<Part> = Vec::new();
        parts.resize_with(titles.len(), Part::default);
        let mut before = Vec::new();
        let mut after = Vec::new();
        let mut has_own_group = false;
        let mut take = |part: &mut Part, from: usize, to: usize| {
            for task in self.read_part(part, from, to) {
                match group_of(task) {
                    Some(group) => groups[group].push(task),
                    None => above.push(task),
                }
            }
        };
        if self.section.is_some() {
            take(&mut intake, start + 1, cuts[0]);
        }
        for cut in cuts.windows(2) {
            let (from, to) = (cut[0], cut[1]);
            let title = self.atx(from).map_or("", |(_, title)| title);
            match titles.iter().position(|own| *own == title) {
                Some(own) => {
                    has_own_group = true;
                    take(&mut parts[own], from + 1, to);
                }
                None if has_own_group => after.push(self.raw(from, to)),
                None => before.push(self.raw(from, to)),
            }
        }
        // Without a group of its own yet, the note gets them right below the
        // tasks that have none.
        if !has_own_group {
            after.append(&mut before);
        }

        let mut out = Blocks::new(self.newline);
        let head = start.saturating_add(1).min(self.lines.len());
        let kept: String = (0..head)
            .filter(|line| !gathered.contains(line))
            .map(|line| self.lines[line])
            .collect();
        out.start_with(&kept);
        let has_tasks =
            !above.is_empty() || groups.iter().any(|group| !group.is_empty());
        if self.section.is_none() && has_tasks && !gathered.is_empty() {
            out.push(&format!("## {TASKS}"));
        }
        for prose in &intake.prose {
            out.push(prose);
        }
        self.push_tasks(&mut out, &above);
        if let Some(tail) = &intake.tail {
            out.push(tail);
        }
        for authored in &before {
            out.push(authored);
        }
        for ((title, part), mut tasks) in titles.iter().zip(&parts).zip(groups)
        {
            if tasks.is_empty() && part.prose.is_empty() && part.tail.is_none()
            {
                continue;
            }
            // A stable sort: equal dates keep their order.
            tasks.sort_by_key(|task| {
                let date = scheduled(&task.text);
                (date.is_none(), date)
            });
            out.push(&format!("### {title}"));
            for prose in &part.prose {
                out.push(prose);
            }
            self.push_tasks(&mut out, &tasks);
            if let Some(tail) = &part.tail {
                out.push(tail);
            }
        }
        for authored in &after {
            out.push(authored);
        }
        out.push(&self.raw(end, self.lines.len()));
        out.text
    }

    /// Split the lines of a part into its tasks, which are returned, and what
    /// else it holds.
    fn read_part(
        &self,
        part: &mut Part,
        from: usize,
        to: usize,
    ) -> Vec<&TopTask> {
        let mut tasks = Vec::new();
        let mut line = from;
        let mut prose_from = from;
        let keep = |part: &mut Part, from: usize, to: usize| {
            let prose = self.raw(from, to);
            if !prose.trim().is_empty() {
                part.prose.push(prose);
            }
        };
        while line < to {
            if let Some(task) = self.tasks.get(&line) {
                keep(part, prose_from, line);
                tasks.push(task);
                line = task.end;
                prose_from = line;
            } else if self.atx(line).is_some() {
                keep(part, prose_from, line);
                let tail = self.raw(line, to);
                part.tail = Some(match part.tail.take() {
                    Some(before) => format!("{before}{tail}"),
                    None => tail,
                });
                return tasks;
            } else {
                line += 1;
            }
        }
        keep(part, prose_from.min(to), to);
        tasks
    }

    fn push_tasks(&self, out: &mut Blocks, tasks: &[&TopTask]) {
        let rows: Vec<String> = tasks
            .iter()
            .map(|task| {
                let raw = self.raw(task.line, task.end);
                trim_blank_edges(&raw).to_string()
            })
            .collect();
        out.push(&rows.join(self.newline));
    }
}

/// `text` without blank lines at its edges and without its last line ending.
/// Spaces at the end of a line can mean a line break, so they stay.
fn trim_blank_edges(text: &str) -> &str {
    let mut start = None;
    let mut end = 0;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if !line.trim().is_empty() {
            start.get_or_insert(at);
            end = at + split_line_ending(line).0.len();
        }
        at += line.len();
    }
    start.map_or("", |start| &text[start..end])
}

/// Blocks of text with one blank line between them.
struct Blocks {
    text: String,
    newline: &'static str,
}

impl Blocks {
    fn new(newline: &'static str) -> Self {
        Self {
            text: String::new(),
            newline,
        }
    }

    /// Take the top of the note as it is.
    fn start_with(&mut self, text: &str) {
        self.text.push_str(text);
    }

    fn push(&mut self, block: &str) {
        let block = trim_blank_edges(block);
        if block.is_empty() {
            return;
        }
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push_str(self.newline);
        }
        let ends_blank = self
            .text
            .split_inclusive('\n')
            .next_back()
            .is_none_or(|line| line.trim().is_empty());
        if !ends_blank {
            self.text.push_str(self.newline);
        }
        self.text.push_str(block);
        self.text.push_str(self.newline);
    }
}
