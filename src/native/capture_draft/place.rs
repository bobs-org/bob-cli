//! Put a copy in a draft that someone is typing, as one insertion.
use std::path::Path;

use super::{unchanged, Refusal};
use crate::native::{
    capture,
    capture_language::{split_physical_lines, RawLine},
    capture_parse::{DraftReading, ParseConfig},
};

/// Text that goes in at the end of one draft line, before its line break.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Insertion {
    /// One-based, as is `caret_line`.
    pub(super) after_line: usize,
    pub(super) text: String,
    /// The line of the resulting draft that holds the copy's title.
    pub(super) caret_line: usize,
    /// Where `text` goes, and where the copy starts inside it, in bytes.
    pub(super) at: usize,
    pub(super) lead: usize,
}

impl Insertion {
    /// Leave one blank line on each side of the copy, counting those that
    /// are there. A line with only spaces is blank but keeps its spaces, so
    /// the copy starts below it.
    fn new(
        lines: &[RawLine<'_>],
        draft: &str,
        line: usize,
        copy: &str,
    ) -> Self {
        let blank = |at: usize| lines[at].text.trim().is_empty();
        let here = &lines[line];
        let breaks = if here.text.is_empty() {
            usize::from(line > 0 && !blank(line - 1))
        } else {
            1 + usize::from(!blank(line))
        };
        // A `\n` right after a lone `\r` would join it as one CRLF.
        let eol = if draft[..here.start].ends_with('\r') && here.text.is_empty()
        {
            "\r"
        } else {
            "\n"
        };
        let mut text = eol.repeat(breaks);
        let lead = text.len();
        text.push_str(copy);
        if line + 1 < lines.len() && !blank(line + 1) {
            text.push('\n');
        }
        Self {
            after_line: line + 1,
            text,
            caret_line: line + 1 + breaks,
            at: here.end,
            lead,
        }
    }

    pub(super) fn apply(&self, draft: &str) -> String {
        let (before, after) = draft.split_at(self.at);
        [before, &self.text, after].concat()
    }
}

/// The lines an editor shows. Unlike `split_physical_lines`, that counts the
/// empty line of an empty draft and the one after a final line break.
pub(super) fn editor_lines(draft: &str) -> Vec<RawLine<'_>> {
    let mut lines = split_physical_lines(draft);
    if draft.is_empty() || draft.ends_with(['\n', '\r']) {
        lines.push(RawLine {
            text: "",
            start: draft.len(),
            end: draft.len(),
        });
    }
    lines
}

/// Place `copy` for a caret on the zero-based line `caret`, or at the end of
/// the draft when that would change what is typed.
pub(super) fn place(
    draft: &str,
    caret: usize,
    copy: &str,
    vault: &Path,
) -> Result<Insertion, Refusal> {
    let refuse = |message: String| Refusal {
        code: "draft_would_change",
        message,
    };
    let config = ParseConfig::load(false);
    let typed = DraftReading::new(draft, &config, vault);
    if typed.result.template.is_some() {
        return Err(refuse(
            "This draft is a template, so the copy would become a row.".into(),
        ));
    }
    let no_tasks =
        || refuse("This draft's `@@` home does not hold tasks.".into());
    if let Some(home) = &typed.result.global_destination
        && let Some(route) = &home.route
        && capture::route_holds_no_tasks(vault, route)
    {
        return Err(no_tasks());
    }

    let lines = editor_lines(draft);
    let first = block_end(&typed, caret);
    let last = lines.len() - 1;
    let alone = DraftReading::new(copy, &config, vault);
    let mut cause = None;
    for line in [Some(first), (first != last).then_some(last)]
        .into_iter()
        .flatten()
    {
        let insertion = Insertion::new(&lines, draft, line, copy);
        let placed = DraftReading::new(&insertion.apply(draft), &config, vault);
        let proof = unchanged::Proof {
            typed: &typed,
            copy: &alone,
            placed: &placed,
            insertion: &insertion,
            draft,
        };
        match proof.check() {
            Ok(()) => return Ok(insertion),
            Err(change) => cause = Some(change),
        }
    }
    Err(match cause.expect("at least one place was tried") {
        unchanged::Change::Home => no_tasks(),
        unchanged::Change::OpenHome(line) => {
            refuse(format!("Finish the `@@` home on line {line} first."))
        }
        unchanged::Change::Line(line) => refuse(format!(
            "Adding a copy would change line {line} of this draft."
        )),
        unchanged::Change::Copy => {
            refuse("This draft would change what the copy means.".into())
        }
    })
}

/// The last line of the block that holds `caret`, or `caret` itself. Items
/// that share lines, or follow each other without a blank line, are one
/// block. Only a list header starts another one there.
fn block_end(typed: &DraftReading, caret: usize) -> usize {
    let mut blocks: Vec<(usize, usize)> = Vec::new();
    for item in typed.items.iter().flatten() {
        let item = &item.parse;
        let header = item.list.as_ref().map(|list| list.header_line);
        let first =
            header.map_or(item.line_start, |line| line.min(item.line_start));
        match blocks.last_mut() {
            Some((_, last))
                if first <= *last
                    || (first == *last + 1 && header.is_none()) =>
            {
                *last = (*last).max(item.line_end);
            }
            _ => blocks.push((first, item.line_end)),
        }
    }
    let line = caret + 1;
    blocks
        .into_iter()
        .find(|(first, last)| (*first..=*last).contains(&line))
        .map_or(caret, |(_, last)| last - 1)
}
