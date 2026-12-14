//! Prose note outline fields and report-only word counts.

use std::path::Path;

use serde::Serialize;

use super::scan::{classify, ClassifiedLine, Document, Region};
use super::sections::PlannedHeading;
use super::summary::{self, SectionSummary};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ProseOutline {
    pub(crate) title: String,
    pub(crate) summary: Option<String>,
    pub(crate) numbering: bool,
    pub(crate) words: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) snapshots: Option<super::snapshots::SnapshotData>,
    pub(crate) preamble: ProsePreamble,
    pub(crate) sections: Vec<OutlineSection>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ProsePreamble {
    pub(crate) line: usize,
    pub(crate) words: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct OutlineSection {
    pub(crate) number: Option<String>,
    pub(crate) written: Option<String>,
    pub(crate) stale: bool,
    pub(crate) depth: usize,
    pub(crate) level: usize,
    pub(crate) title: String,
    pub(crate) line: usize,
    pub(crate) end_line: usize,
    pub(crate) output_line: usize,
    pub(crate) words: usize,
    pub(crate) stub: bool,
    pub(crate) summary: Option<SectionSummary>,
}

pub(crate) fn build(
    input: &Document<'_>,
    headings: &[PlannedHeading],
    output: &str,
    title: Option<&str>,
    numbering: bool,
    path: &Path,
    summary: Option<&str>,
) -> ProseOutline {
    let display_title = title
        .filter(|title| !title.trim().is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_default()
                .to_owned()
        });
    let first_heading = headings
        .first()
        .map_or(input.lines.len(), |heading| heading.line);
    let words = document_words(input);
    let preamble_line = first_body_line(&input.lines);
    let preamble = ProsePreamble {
        line: preamble_line,
        words: count_range(
            &input.lines,
            0,
            first_heading.min(input.lines.len()),
        ),
    };

    let output_doc = classify(output);
    let output_heading_lines = headings
        .iter()
        .scan(0_usize, |cursor, heading| {
            let found = output_doc
                .lines
                .iter()
                .enumerate()
                .skip(*cursor)
                .find(|(_, line)| {
                    line.region == Region::AtxHeading
                        && line.content == heading.rewritten
                })
                .map(|(index, _)| index);
            if let Some(index) = found {
                *cursor = index + 1;
            }
            Some(found.map_or(0, |index| index + 1))
        })
        .collect::<Vec<_>>();

    let sections = headings
        .iter()
        .enumerate()
        .map(|(index, heading)| {
            let end = headings
                .get(index + 1)
                .map_or(input.lines.len(), |next| next.line);
            let body_start = heading.line.saturating_add(1).min(end);
            let summary_start = section_body_start(heading, end);
            let section_summary =
                summary::section_summary(&input.lines, summary_start..end);
            let output_line = output_heading_lines
                .get(index)
                .copied()
                .unwrap_or(heading.line + 1);
            OutlineSection {
                number: heading.number.clone(),
                written: heading.written.clone(),
                stale: heading.written != heading.number,
                depth: heading.depth,
                level: heading.new_level,
                title: heading.title.clone(),
                line: heading.line + 1,
                end_line: end,
                output_line,
                words: count_range(&input.lines, body_start, end),
                stub: is_stub(
                    &input.lines,
                    summary_start,
                    end,
                    section_summary.as_ref(),
                ),
                summary: section_summary,
            }
        })
        .collect();

    ProseOutline {
        title: display_title,
        summary: summary
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(ToOwned::to_owned),
        numbering,
        words,
        snapshots: None,
        preamble,
        sections,
    }
}

/// The whole note's word count, as the Prose Card shows it. A note the
/// formatter refuses still has one, so a snapshot can always record it.
pub(super) fn document_words(document: &Document<'_>) -> usize {
    count_range(&document.lines, 0, document.lines.len())
}

pub(crate) fn empty_outline(path: &Path, numbering: bool) -> ProseOutline {
    ProseOutline {
        title: path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_owned(),
        summary: None,
        numbering,
        words: 0,
        snapshots: None,
        preamble: ProsePreamble { line: 1, words: 0 },
        sections: Vec::new(),
    }
}

fn section_body_start(heading: &PlannedHeading, end: usize) -> usize {
    let after_title = heading.line.saturating_add(1);
    if heading.setext {
        heading
            .underline
            .map_or(after_title, |underline| underline.saturating_add(1))
            .min(end)
    } else {
        after_title.min(end)
    }
}

pub(super) fn first_body_line(lines: &[ClassifiedLine<'_>]) -> usize {
    lines
        .iter()
        .find(|line| {
            line.region != Region::Frontmatter
                && line.region != Region::Blank
                && !is_non_prose(line.region)
        })
        .map_or_else(
            || {
                lines
                    .iter()
                    .find(|line| line.region != Region::Frontmatter)
                    .map_or(1, |line| line.index + 1)
            },
            |line| line.index + 1,
        )
}

fn count_range(
    lines: &[ClassifiedLine<'_>],
    start: usize,
    end: usize,
) -> usize {
    lines
        .iter()
        .take(end)
        .skip(start)
        .filter(|line| !is_non_prose(line.region))
        .map(|line| super::marker::mask_inline_spans(line.content))
        .map(|line| line.split_whitespace().count())
        .sum()
}

fn is_non_prose(region: Region) -> bool {
    matches!(
        region,
        Region::Frontmatter
            | Region::Fence
            | Region::UnclosedFence
            | Region::Math
            | Region::PercentComment
            | Region::HtmlComment
            | Region::HtmlBlock
    )
}

fn is_stub(
    lines: &[ClassifiedLine<'_>],
    start: usize,
    end: usize,
    summary: Option<&SectionSummary>,
) -> bool {
    let summary_line = summary.map(|summary| summary.line);
    for line in lines
        .iter()
        .take(end)
        .skip(start)
        .filter(|line| !is_non_prose(line.region))
    {
        if summary_line == Some(line.index + 1) {
            continue;
        }
        let text = super::marker::mask_inline_spans(line.content);
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        if !todo_marker(text) {
            return false;
        }
    }
    true
}

fn todo_marker(text: &str) -> bool {
    let mut text = text.trim();
    loop {
        let stripped = text
            .strip_prefix("- [ ] ")
            .or_else(|| text.strip_prefix("- [x] "))
            .or_else(|| text.strip_prefix("* [ ] "))
            .or_else(|| text.strip_prefix("* [x] "))
            .or_else(|| text.strip_prefix("+ [ ] "))
            .or_else(|| text.strip_prefix("+ [x] "))
            .or_else(|| text.strip_prefix("- "))
            .or_else(|| text.strip_prefix("* "))
            .or_else(|| text.strip_prefix("+ "));
        let Some(stripped) = stripped else { break };
        text = stripped.trim_start();
    }
    let text = text
        .trim_matches('`')
        .trim_start_matches(['[', ' '])
        .trim_end_matches([']', ' ']);
    ["TODO", "TBD"].iter().any(|marker| {
        text.get(..marker.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(marker))
            && text.get(marker.len()..).is_none_or(|tail| {
                tail.is_empty()
                    || tail.starts_with([':', '.', '!', '?', ' ', '…'])
            })
    })
}
