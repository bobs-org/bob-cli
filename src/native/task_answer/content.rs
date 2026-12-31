//! What an answer bullet says: its lead, text, details, how it ends, and its
//! digest, plus the bytes a writer puts there (`docs/questions.md`).
//!
//! Text written by a caller goes through [`inert_answer_text`] or
//! [`inert_detail_text`] once. Both keep links and code spans as written,
//! and running either on its own output changes nothing, so an answer that
//! was read and sent back is recognized as the same answer.

use std::{collections::HashSet, ops::RangeInclusive, sync::LazyLock};

use regex::Regex;
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{is_answer_text, marker_range, ANSWER_EMOJI, ANSWER_LABEL};
use crate::native::{
    capture::list_item_body,
    note_stamp::{classify_note_text, strip_note_stamp, NoteLead},
    note_tasks::NoteTaskScan,
    task_text_escape::{escape_bullet_start, escape_task_text},
};

/// The alias of the link to the record an answer is filed as. Only Bob
/// writes a link with this alias.
pub(crate) const RECORD_LINK_ALIAS: &str = "❓ record";

/// What stands where the record link would be when Bryan closes a question
/// without one. Only Bob writes it, after a `·`.
const NO_RECORD: &str = "❓ no record";

const DIGEST_PREFIX: &str = "sha256:";

/// What stands after an answer's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnswerEnd<'a> {
    /// Nothing: the question is not settled.
    Open,
    /// The link to its record, as [`render_record_link`] writes it.
    Record(&'a str),
    /// The mark of a question that needs no record.
    NoRecord,
}

impl AnswerEnd<'_> {
    /// The end with the `·` before it.
    fn suffix(self) -> String {
        match self {
            Self::Open => String::new(),
            Self::Record(link) => format!(" · {link}"),
            Self::NoRecord => format!(" · {NO_RECORD}"),
        }
    }
}

/// Fewest hex digits a caller may pass as an answer digest.
const DIGEST_MIN_HEX: usize = 12;

/// The answer a task holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TaskAnswer {
    None,
    One(Answer),
    /// More than one bullet: the zero-based line of each.
    Duplicate(Vec<usize>),
}

/// One answer bullet as read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Answer {
    /// Zero-based physical lines from the bullet through its last detail.
    pub(crate) lines: RangeInclusive<usize>,
    /// `YYYY-MM-DD HH:MM` from the lead.
    pub(crate) stamp: Option<String>,
    /// The agent that signed the lead. `None` means Bryan wrote it.
    pub(crate) signer: Option<String>,
    /// The one-line answer, without its lead, record link, or mark.
    pub(crate) text: String,
    pub(crate) details: Vec<AnswerDetail>,
    /// The record link's bytes, exactly as they are in the note.
    pub(crate) record_link: Option<String>,
    /// It ends in the mark that says it needs no record.
    pub(crate) declined: bool,
    /// `sha256:` over the lead, text, and details ([`digest_matches`]).
    pub(crate) digest: String,
    /// A nested `#task` sits beneath the bullet, so its lines are not only
    /// the answer's.
    pub(crate) holds_task: bool,
}

/// One row beneath an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AnswerDetail {
    /// 1 for a direct child of the answer.
    pub(crate) depth: usize,
    /// The row's text. Lines that continue a row, such as fenced code,
    /// follow it after a line break.
    pub(crate) text: String,
}

impl Answer {
    /// The bullet is there but nobody has written anything in it.
    pub(crate) fn is_blank(&self) -> bool {
        self.text.is_empty() && self.details.is_empty() && !self.holds_task
    }

    /// The note target of the record link, such as `question/pair`.
    pub(crate) fn record_target(&self) -> Option<&str> {
        self.record_link.as_deref().and_then(record_link_target)
    }

    /// Whether this answer already says exactly `text` with `details`,
    /// both already inert. Who wrote it, and when, does not matter.
    pub(crate) fn says(&self, text: &str, details: &[String]) -> bool {
        !self.holds_task
            && self.text == text
            && self.details.len() == details.len()
            && self
                .details
                .iter()
                .zip(details)
                .all(|(held, new)| held.depth == 1 && held.text == *new)
    }
}

/// Read the answer of the task at `task_line`. `lines` are the physical
/// lines `scan` was built from.
pub(crate) fn read_answer(
    lines: &[&str],
    scan: &NoteTaskScan,
    task_line: usize,
) -> TaskAnswer {
    let heads: Vec<usize> = lines
        .iter()
        .enumerate()
        .skip(task_line + 1)
        .filter(|(index, line)| {
            is_answer_text(line)
                && scan.markdown.lines.get(*index).is_some_and(|info| {
                    info.live && info.parent == Some(task_line)
                })
        })
        .map(|(index, _)| index)
        .collect();
    match heads.as_slice() {
        [] => TaskAnswer::None,
        [head] => TaskAnswer::One(read_bullet(lines, scan, *head)),
        _ => TaskAnswer::Duplicate(heads),
    }
}

fn read_bullet(lines: &[&str], scan: &NoteTaskScan, head: usize) -> Answer {
    let line = lines[head];
    let marker = marker_range(line).expect("an answer bullet has a marker");
    let (lead_and_text, record_link, declined) =
        split_end(line[marker.end..].trim());
    let (stamp, signer, text) = split_lead(lead_and_text);
    let base = indent_len(line);

    let mut hasher = Sha256::new();
    hasher.update(lead_and_text.as_bytes());
    let mut details: Vec<AnswerDetail> = Vec::new();
    let mut depths = vec![(head, 0)];
    let mut nested = HashSet::new();
    let mut last = head;
    let mut blanks = 0;
    for (index, line) in lines.iter().enumerate().skip(head + 1) {
        let Some(info) = scan.markdown.lines.get(index) else {
            break;
        };
        let opener = info
            .fence
            .map(|fence| scan.markdown.fences[fence].open_line)
            .filter(|opener| *opener != index);
        let owner = info.parent.or(opener);
        let Some(owner) = owner else {
            if line.trim().is_empty() {
                blanks += 1;
                continue;
            }
            break;
        };
        if nested.contains(&owner)
            || (scan.task_at(index).is_some()
                && depths.iter().any(|(line, _)| *line == owner))
        {
            nested.insert(index);
            continue;
        }
        let Some((_, owner_depth)) =
            depths.iter().find(|(line, _)| *line == owner).copied()
        else {
            break;
        };

        for _ in 0..std::mem::take(&mut blanks) {
            hasher.update(b"\n");
        }
        let relative = outdent(line, base).trim_end();
        hasher.update(b"\n");
        hasher.update(relative.as_bytes());
        last = index;

        // A line inside a fence, or one that continues a detail, belongs to
        // the row above it.
        let body = list_item_body(line);
        let continues = opener.is_some()
            || (body.is_none() && info.fence.is_none() && owner != head);
        if continues && let Some(detail) = details.last_mut() {
            detail.text.push('\n');
            detail
                .text
                .push_str(outdent(line, indent_len(lines[owner])).trim_end());
            continue;
        }
        let depth = owner_depth + 1;
        depths.push((index, depth));
        let text = body.unwrap_or(line).trim().to_owned();
        details.push(AnswerDetail { depth, text });
    }
    Answer {
        lines: head..=last,
        stamp,
        signer,
        text: text.to_owned(),
        details,
        record_link: record_link.map(str::to_owned),
        declined,
        digest: format!("{DIGEST_PREFIX}{}", hex::encode(hasher.finalize())),
        holds_task: !nested.is_empty(),
    }
}

fn indent_len(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

/// `line` without its first `width` bytes of indentation.
fn outdent(line: &str, width: usize) -> &str {
    &line[indent_len(line).min(width)..]
}

/// Split `lead — text` into its stamp, signer, and text. Text with no valid
/// lead is all text.
fn split_lead(text: &str) -> (Option<String>, Option<String>, &str) {
    let lead = |text: &str| match classify_note_text(text) {
        Some(NoteLead::Canonical { signer }) => {
            Some((text.get(1..17).map(str::to_owned), signer))
        }
        _ => None,
    };
    if let Some((stamp, signer)) = lead(text) {
        return (stamp, signer, strip_note_stamp(text).trim());
    }
    // A lead without text is still a lead, with or without its dash.
    let bare = text.strip_suffix(" —").unwrap_or(text);
    if let Some((stamp, signer)) = lead(&format!("{bare} — x")) {
        return (stamp, signer, "");
    }
    (None, None, text)
}

/// Split the record link and the no-record mark off an answer's text. A
/// bullet edited by hand can have both, in any order.
fn split_end(text: &str) -> (&str, Option<&str>, bool) {
    let (mut text, mut link, mut declined) = (text, None, false);
    loop {
        if !declined && let Some(before) = split_no_record(text) {
            (text, declined) = (before, true);
        } else if link.is_none()
            && let (before, Some(found)) = split_record_link(text)
        {
            (text, link) = (before, Some(found));
        } else {
            return (text, link, declined);
        }
    }
}

/// The text before a trailing `· ❓ no record`. Without the `·` those words
/// are part of the answer.
fn split_no_record(text: &str) -> Option<&str> {
    let before = text.strip_suffix(NO_RECORD)?.trim_end();
    before.strip_suffix('·').map(str::trim_end)
}

/// Split a trailing `· [[target|❓ record]]` off an answer's text.
fn split_record_link(text: &str) -> (&str, Option<&str>) {
    let Some(open) = text.rfind("[[") else {
        return (text, None);
    };
    let link = &text[open..];
    // An embed is never the record link.
    if record_link_target(link).is_none() || text[..open].ends_with('!') {
        return (text, None);
    }
    let before = text[..open].trim_end();
    let before = before.strip_suffix('·').unwrap_or(before).trim_end();
    (before, Some(link))
}

fn record_link_target(link: &str) -> Option<&str> {
    let inner = link.strip_prefix("[[")?.strip_suffix("]]")?;
    let (target, alias) = inner.split_once('|')?;
    let target = target.trim();
    (alias.trim() == RECORD_LINK_ALIAS && !target.is_empty()).then_some(target)
}

/// A caller's answer digest in the form [`digest_matches`] compares: at
/// least [`DIGEST_MIN_HEX`] hex digits, with or without `sha256:`.
pub(crate) fn parse_answer_digest(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_lowercase();
    let hex = value.strip_prefix(DIGEST_PREFIX).unwrap_or(&value);
    ((DIGEST_MIN_HEX..=64).contains(&hex.len())
        && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
    .then(|| hex.to_owned())
}

/// Whether `expected`, from [`parse_answer_digest`], names `digest`.
pub(crate) fn digest_matches(digest: &str, expected: &str) -> bool {
    digest
        .strip_prefix(DIGEST_PREFIX)
        .unwrap_or(digest)
        .starts_with(expected)
}

/// The bullet and its details, with no indentation on the first line.
/// `text` and `details` are already inert, and `unit` indents a detail. The
/// lead of an answer without text has no dash.
pub(crate) fn render_answer(
    minute: &str,
    signer: Option<&str>,
    text: &str,
    details: &[String],
    end: AnswerEnd<'_>,
    unit: &str,
) -> String {
    let signer = signer
        .map(|name| format!(" · 🤖 {name}"))
        .unwrap_or_default();
    // The lead is written here, never through the backdating stamp writer:
    // an answer such as `2027-01-05: the release` is text, not a date.
    let mut block =
        format!("- {ANSWER_EMOJI}\u{FE0F} {ANSWER_LABEL} *{minute}{signer}*");
    if !text.is_empty() {
        block.push_str(&format!(" — {text}"));
    }
    block.push_str(&end.suffix());
    for detail in details {
        block.push_str(&format!("\n{unit}- {detail}"));
    }
    block
}

/// The link from an answer to the record at `target`, such as
/// `question/pair`.
pub(crate) fn render_record_link(target: &str) -> String {
    format!("[[{target}|{RECORD_LINK_ALIAS}]]")
}

/// The answer bullet `line` with `end` in place of its record link and its
/// mark. The lead and the text keep their bytes. Any other line comes back
/// unchanged.
pub(crate) fn with_end(line: &str, end: AnswerEnd<'_>) -> String {
    let Some(marker) = marker_range(line) else {
        return line.to_owned();
    };
    let (text, ..) = split_end(line[marker.end..].trim());
    let (head, text) = match split_lead(text) {
        // Nothing follows the lead, so its dash goes.
        (Some(_), _, "") => {
            (&line[..marker.end], text.strip_suffix(" —").unwrap_or(text))
        }
        _ if text.is_empty() => (line[..marker.end].trim_end(), ""),
        _ => (&line[..marker.end], text),
    };
    format!("{head}{text}{}", end.suffix())
}

/// An answer or detail as a person reads it, for places that are not
/// Markdown: the escapes that keep it inert in a note are gone, and code
/// spans and links stay as written.
pub(crate) fn readable_text(inert: &str) -> String {
    let mut out = String::with_capacity(inert.len());
    let mut rest = 0;
    let plain = |text: &str, out: &mut String| {
        let mut chars = text.chars().peekable();
        while let Some(current) = chars.next() {
            let escapes = current == '\\'
                && chars.peek().is_some_and(char::is_ascii_punctuation);
            out.push(if escapes {
                chars.next().expect("peeked")
            } else {
                current
            });
        }
    };
    for span in VERBATIM_RE.find_iter(inert) {
        plain(&inert[rest..span.start()], &mut out);
        out.push_str(span.as_str());
        rest = span.end();
    }
    plain(&inert[rest..], &mut out);
    out.replace("&lt;!--", "<!--").replace("%&#37;", "%%")
}

/// Why a caller's line cannot be an answer or a detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineProblem {
    Blank,
    SeveralLines,
}

/// Links and code spans, which stay exactly as written: a code span, a
/// wikilink or embed, a Markdown link's destination, or a bare URL.
static VERBATIM_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?x)
        ``[^`]+(?:`[^`]+)*``
        | `[^`]+`
        | !?\[\[[^\[\]]+\]\]
        | \]\((?:[^()\s]|\([^()\s]*\))+(?:\s+"[^"]*")?\)
        | [A-Za-z][A-Za-z0-9+.-]*://[^\s<>\[\]`]+
        "#,
    )
    .expect("valid verbatim span regex")
});

/// `raw` as one inert line of answer text: its tags, inline fields, block
/// IDs, and comments become plain text.
pub(crate) fn inert_answer_text(raw: &str) -> Result<String, LineProblem> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(LineProblem::Blank);
    }
    if raw.contains(['\n', '\r']) {
        return Err(LineProblem::SeveralLines);
    }
    let raw: String = raw
        .chars()
        .map(|c| match c {
            '\u{2028}' | '\u{2029}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let mut inert = String::with_capacity(raw.len());
    let mut rest = 0;
    for span in VERBATIM_RE.find_iter(&raw) {
        let text = span.as_str();
        // Only filing writes a record link, so this one loses its alias.
        let link = record_link_target(text)
            .map_or_else(|| text.to_owned(), |target| format!("[[{target}]]"));
        inert.push_str(&inert_plain(&raw[rest..span.start()]));
        // `[[key:: value]]` is a field in brackets, not a link.
        if link.contains("[[") && !link.starts_with('`') && link.contains("::")
        {
            inert.push_str(&inert_plain(&link));
        } else {
            inert.push_str(&link);
        }
        rest = span.end();
    }
    inert.push_str(&inert_plain(&raw[rest..]));
    // Only Bob writes the no-record mark, so this one loses its `·`.
    while let Some(before) = split_no_record(&inert) {
        inert = format!("{before} {NO_RECORD}").trim_start().to_owned();
    }
    Ok(inert)
}

/// [`inert_answer_text`] for a line that starts its own bullet, so an
/// opening checkbox, list marker, heading, or drawer title is text too.
pub(crate) fn inert_detail_text(raw: &str) -> Result<String, LineProblem> {
    inert_answer_text(raw).map(|text| escape_bullet_start(&text))
}

fn inert_plain(text: &str) -> String {
    escape_tags(&escape_task_text(&text.replace("<!--", "&lt;!--")))
}

/// `\#` before every tag Obsidian or Bob would read. `C#`, `#123`, and an
/// already escaped `\#` stay as they are.
fn escape_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut previous = None;
    for (index, current) in text.char_indices() {
        if current == '#'
            && !previous.is_some_and(|c: char| {
                c.is_alphanumeric() || matches!(c, '\\' | '#' | '&' | '_')
            })
        {
            let mut name = text[index + 1..].chars().take_while(|c| {
                c.is_alphanumeric() || matches!(c, '_' | '-' | '/')
            });
            if name.any(|c| !c.is_ascii_digit()) {
                out.push('\\');
            }
        }
        out.push(current);
        previous = Some(current);
    }
    out
}

#[cfg(test)]
mod tests;
