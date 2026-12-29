//! The Agent Log: a task's own record of its finished agent runs
//! (`docs/task-anatomy.md`, "Agent Log").
//!
//! ```text
//! - 🤖 **AGENT LOG**
//! 	- *2026-12-28 13:08* — ✓ Done · [[agents/2026/demo-1|demo-1]] · CSV keeps the dates.
//! 		- **Check:** Open the two samples in the report.
//! 		- **Evidence:** [Report ↗](https://example.org/report)
//! 		- **Run:** Research · 24m
//! 		```sase
//! 		#research_swarm Compare both export formats.
//! 		```
//! ```
//!
//! Entries are newest first, one per agent. This module holds the only
//! renderer and the only parser of an entry. The parser skips a line that is
//! no entry, such as one typed by hand, and no writer changes such a line.
//!
//! **A logged SASE block is history.** Only a direct child of a task can be
//! its recipe (`note_tasks::sase_blocks`), and this fence sits under an entry,
//! so it is never the task's recipe and never makes the task `invalid`.
//!
//! Agent text reaches this module inert: the agent note neutralized it once
//! when it was written, and a second pass would escape the escapes. The
//! renderer only keeps it on one line.

use super::{
    agents::{links::agent_link_spans, model::AgentMode},
    capture::{
        dominant_indent_unit, first_child_indentation,
        first_direct_managed_log_line, leading_spaces_or_tabs_len, line_spans,
        list_item_body, LineSpan, ManagedTaskLogKind,
    },
    markdown::MarkdownIndex,
    note_tasks::sase_blocks::payload_revision,
    sase_opener::{parse_sase_opener, SaseOpener},
    stats::series::format_minutes,
    task_block_layout::{
        insert_lines, render_sase_fence_lines, restore_final_newline,
    },
    task_log_stamp::{parse_task_log_stamp, require_minute_stamp},
};

#[cfg(test)]
mod tests;

/// The header Bob writes. Readers accept every spelling of the managed-log
/// grammar.
pub(crate) const AGENT_LOG_MARKER: &str = "🤖 **AGENT LOG**";

const SEPARATOR: &str = " · ";
const STAMP_END: &str = "* — ";
const RECIPE_NOT_SAVED: &str = "Recipe not saved";

/// How a logged run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunResult {
    Done,
    Partial,
    Declined,
    Failed,
    Stopped,
}

impl RunResult {
    pub(crate) const ALL: [Self; 5] = [
        Self::Done,
        Self::Partial,
        Self::Declined,
        Self::Failed,
        Self::Stopped,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Done => "✓ Done",
            Self::Partial => "◐ Partial",
            Self::Declined => "⊘ Declined",
            Self::Failed => "✕ Failed",
            Self::Stopped => "⊘ Stopped",
        }
    }

    /// The word for JSON.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Partial => "partial",
            Self::Declined => "declined",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }

    pub(crate) fn parse(label: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|result| result.label() == label)
    }

    /// Whether the agent came back with an answer. Only a run that did not
    /// shows how far it got.
    fn returned(self) -> bool {
        matches!(self, Self::Done | Self::Partial | Self::Declined)
    }
}

/// One evidence item: inert text, and the link it opens if it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LogEvidence {
    pub(crate) text: String,
    pub(crate) url: Option<String>,
}

/// The recipe of a run about to be logged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LogRecipe {
    /// The run had none.
    None,
    /// Bob knows that the recipe on the task is not the one that ran.
    NotSaved,
    Block {
        machine: Option<String>,
        text: String,
    },
}

/// Everything one entry can show. Every part but the first four is optional.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentLogEntry {
    /// `YYYY-MM-DD HH:MM`.
    pub(crate) stamp: String,
    pub(crate) result: RunResult,
    /// The agent note without `.md`, such as `agents/2026/demo-1`.
    pub(crate) note: String,
    /// The agent's name, shown as the link's alias.
    pub(crate) name: String,
    /// The run's one-line summary, or its reason.
    pub(crate) summary: Option<String>,
    pub(crate) check: Option<String>,
    pub(crate) evidence: Vec<LogEvidence>,
    pub(crate) mode: Option<AgentMode>,
    pub(crate) minutes: Option<u32>,
    /// The last progress seen, such as `2/4`.
    pub(crate) progress: Option<String>,
    /// How many of your edits the run returned without.
    pub(crate) missed: u32,
    pub(crate) recipe: LogRecipe,
}

/// The recipe an entry holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LoggedBlock {
    /// The entry has no readable block.
    None,
    /// The entry says that the recipe was not saved.
    NotSaved,
    Saved {
        machine: Option<String>,
        /// The exact text, with the note's own line endings.
        text: String,
        /// The same revision a task's own block with this text has.
        revision: String,
    },
}

/// One entry read back from a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LoggedRun {
    /// 0-based entry line.
    pub(crate) line: usize,
    /// 0-based last line of the entry's details, inclusive.
    pub(crate) last_line: usize,
    pub(crate) stamp: String,
    pub(crate) result: RunResult,
    /// The linked agent note without `.md`.
    pub(crate) note: String,
    pub(crate) block: LoggedBlock,
}

impl LoggedRun {
    /// The agent note's name, which identifies the run.
    pub(crate) fn stem(&self) -> &str {
        note_stem(&self.note)
    }
}

/// The last segment of a note path.
fn note_stem(note: &str) -> &str {
    note.rsplit('/').next().unwrap_or(note)
}

/// What the first line of an entry says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EntryHead {
    pub(crate) stamp: String,
    pub(crate) result: RunResult,
    pub(crate) note: String,
}

impl EntryHead {
    pub(crate) fn stem(&self) -> &str {
        note_stem(&self.note)
    }
}

/// Read an entry's first line: `- *STAMP* — RESULT · [[NOTE|NAME]]`, then
/// nothing or ` · SUMMARY`. `None` for any other line. `folder` is the
/// configured `agents.folder`.
pub(crate) fn parse_entry_head(line: &str, folder: &str) -> Option<EntryHead> {
    let body = list_item_body(line)?.trim_end();
    let (stamp, rest) = body.strip_prefix('*')?.split_once(STAMP_END)?;
    parse_task_log_stamp(stamp)?.1?;
    let (result, rest) = rest.split_once(SEPARATOR)?;
    let result = RunResult::parse(result)?;
    let link = agent_link_spans(rest, folder)
        .into_iter()
        .next()
        .filter(|link| link.start == 0)?;
    let after = &rest[link.end..];
    (after.is_empty() || after.starts_with(SEPARATOR)).then(|| EntryHead {
        stamp: stamp.to_string(),
        result,
        note: link.note_path().to_string(),
    })
}

/// Every entry in the Agent Log of the task at `task_line`, in the order they
/// stand. Lines that are no entry are skipped.
pub(crate) fn logged_runs(
    contents: &str,
    task_line: usize,
    folder: &str,
) -> Vec<LoggedRun> {
    let lines = line_spans(contents);
    let index = MarkdownIndex::parse(contents);
    runs_of(contents, &lines, &index, task_line, folder)
}

/// [`logged_runs`] for a caller that has already parsed the note.
pub(crate) fn runs_of(
    contents: &str,
    lines: &[LineSpan<'_>],
    index: &MarkdownIndex,
    task_line: usize,
    folder: &str,
) -> Vec<LoggedRun> {
    let Some(header) = agent_log_line(lines, index, task_line) else {
        return Vec::new();
    };
    // A copied task can hold the header twice; both lists count.
    (header + 1..=last_line_of(lines, index, task_line))
        .filter(|&line| {
            index.lines[line].live
                && index.lines[line].parent.is_some_and(|parent| {
                    index.is_child_of(parent, task_line)
                        && is_agent_log(lines[parent].text)
                })
        })
        .filter_map(|line| {
            let head = parse_entry_head(lines[line].text, folder)?;
            Some(LoggedRun {
                line,
                last_line: last_line_of(lines, index, line),
                stamp: head.stamp,
                result: head.result,
                note: head.note,
                block: logged_block(contents, lines, index, line),
            })
        })
        .collect()
}

fn is_agent_log(line: &str) -> bool {
    super::capture::parse_managed_task_log_marker(line)
        == Some(ManagedTaskLogKind::Agent)
}

fn agent_log_line(
    lines: &[LineSpan<'_>],
    index: &MarkdownIndex,
    task_line: usize,
) -> Option<usize> {
    first_direct_managed_log_line(
        lines,
        index,
        task_line,
        index.lines.get(task_line)?.block_end,
        Some(ManagedTaskLogKind::Agent),
    )
}

/// The last nonblank line of a list item's block.
fn last_line_of(
    lines: &[LineSpan<'_>],
    index: &MarkdownIndex,
    item: usize,
) -> usize {
    let end = index.lines[item].block_end;
    let mut last = lines
        .partition_point(|line| line.end < end)
        .min(lines.len() - 1)
        .max(item);
    while last > item && lines[last].text.trim().is_empty() {
        last -= 1;
    }
    last
}

fn logged_block(
    contents: &str,
    lines: &[LineSpan<'_>],
    index: &MarkdownIndex,
    entry: usize,
) -> LoggedBlock {
    let saved = index.fences.iter().find_map(|fence| {
        if index.lines[fence.open_line].parent != Some(entry) {
            return None;
        }
        let SaseOpener::Valid { machine } = parse_sase_opener(&fence.info)
        else {
            return None;
        };
        let text = fence.payload(contents)?;
        Some(LoggedBlock::Saved {
            machine,
            revision: payload_revision(&text),
            text,
        })
    });
    saved.unwrap_or_else(|| {
        let not_saved =
            (entry + 1..=last_line_of(lines, index, entry)).any(|line| {
                index.is_child_of(line, entry)
                    && list_item_body(lines[line].text).map(str::trim)
                        == Some(RECIPE_NOT_SAVED)
            });
        if not_saved {
            LoggedBlock::NotSaved
        } else {
            LoggedBlock::None
        }
    })
}

/// The lines of one entry, without line endings. `indent` is the entry's own
/// indentation and `unit` one more level.
pub(crate) fn render_entry(
    entry: &AgentLogEntry,
    indent: &str,
    unit: &str,
) -> Vec<String> {
    let mut head = format!(
        "{indent}- *{}{STAMP_END}{}{SEPARATOR}[[{}|{}]]",
        require_minute_stamp(&entry.stamp),
        entry.result.label(),
        entry.note,
        one_line(&entry.name),
    );
    if let Some(summary) = present(entry.summary.as_deref()) {
        head.push_str(SEPARATOR);
        head.push_str(&summary);
    }
    let inner = format!("{indent}{unit}");
    let mut lines = vec![head];
    let mut detail = |label: &str, text: String| {
        lines.push(format!("{inner}- **{label}:** {text}"));
    };
    if let Some(check) = present(entry.check.as_deref()) {
        detail("Check", check);
    }
    let evidence: Vec<String> =
        entry.evidence.iter().filter_map(render_evidence).collect();
    if !evidence.is_empty() {
        detail("Evidence", evidence.join(SEPARATOR));
    }
    let run = render_run(entry);
    if !run.is_empty() {
        detail("Run", run.join(SEPARATOR));
    }
    if entry.missed > 0 {
        detail("Missed", format!("{} of your edits", entry.missed));
    }
    match &entry.recipe {
        LogRecipe::None => {}
        LogRecipe::NotSaved => {
            lines.push(format!("{inner}- {RECIPE_NOT_SAVED}"));
        }
        LogRecipe::Block { machine, text } => {
            lines.extend(render_sase_fence_lines(
                &inner,
                machine.as_deref(),
                text,
            ));
        }
    }
    lines
}

fn render_evidence(item: &LogEvidence) -> Option<String> {
    let text = present(Some(&item.text))?;
    Some(match present(item.url.as_deref()) {
        Some(url) => format!("[{text} ↗]({})", link_url(&url)),
        None => text,
    })
}

/// Encode what would end a Markdown link early.
fn link_url(url: &str) -> String {
    url.replace(' ', "%20")
        .replace('(', "%28")
        .replace(')', "%29")
}

fn render_run(entry: &AgentLogEntry) -> Vec<String> {
    let mode = entry.mode.map(|mode| {
        match mode {
            AgentMode::Direct => "Direct",
            AgentMode::Plan => "Plan",
            AgentMode::Research => "Research",
            AgentMode::Manual => "Manual",
        }
        .to_string()
    });
    let duration = entry
        .minutes
        .map(|minutes| format_minutes(i64::from(minutes)));
    let progress = present(entry.progress.as_deref())
        .filter(|_| !entry.result.returned())
        .map(|progress| format!("stopped at {progress}"));
    [mode, duration, progress].into_iter().flatten().collect()
}

fn present(text: Option<&str>) -> Option<String> {
    text.map(one_line).filter(|text| !text.is_empty())
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `contents` with `entry` in the Agent Log of the task at `task_line`,
/// newest first. The log is created as the task's last child when it has
/// none. An agent that already has an entry gets no second one, and then the
/// text comes back unchanged.
pub(crate) fn insert_entry(
    contents: &str,
    task_line: usize,
    entry: &AgentLogEntry,
    folder: &str,
) -> String {
    let lines = line_spans(contents);
    let index = MarkdownIndex::parse(contents);
    if index.lines.get(task_line).is_none() {
        return contents.to_string();
    }
    let runs = runs_of(contents, &lines, &index, task_line, folder);
    if runs.iter().any(|run| run.stem() == note_stem(&entry.note)) {
        return contents.to_string();
    }
    let unit = dominant_indent_unit(&lines).unwrap_or("\t");
    let child_indent = |parent: usize| {
        let text = lines[parent].text;
        let own = &text[..leading_spaces_or_tabs_len(text)];
        first_child_indentation(
            &lines,
            parent,
            index.lines[parent].block_end,
            own,
        )
        .unwrap_or_else(|| format!("{own}{unit}"))
    };

    let Some(header) = agent_log_line(&lines, &index, task_line) else {
        let indent = child_indent(task_line);
        let mut block = vec![format!("{indent}- {AGENT_LOG_MARKER}")];
        block.extend(render_entry(entry, &format!("{indent}{unit}"), unit));
        let last = last_line_of(&lines, &index, task_line);
        // Text after an open fence would belong to it, so go before one.
        let at = open_fence_at(&index, last).unwrap_or(last + 1);
        return insert_before(contents, &lines, at, &block);
    };

    let mut own_runs = runs
        .iter()
        .filter(|run| index.is_child_of(run.line, header))
        .peekable();
    let oldest = own_runs.clone().next_back();
    let at = match own_runs.find(|run| run.stamp <= entry.stamp) {
        Some(older) => older.line,
        None => oldest
            .filter(|run| open_fence_at(&index, run.last_line).is_none())
            .map_or(header + 1, |run| run.last_line + 1),
    };
    let block = render_entry(entry, &child_indent(header), unit);
    insert_before(contents, &lines, at, &block)
}

/// The opening line of the unclosed fence that holds `line`.
fn open_fence_at(index: &MarkdownIndex, line: usize) -> Option<usize> {
    let fence = &index.fences[index.lines[line].fence?];
    fence.close_line.is_none().then_some(fence.open_line)
}

fn insert_before(
    contents: &str,
    lines: &[LineSpan<'_>],
    line: usize,
    block: &[String],
) -> String {
    let offset = lines[line - 1].end;
    restore_final_newline(contents, insert_lines(contents, offset, block))
}
