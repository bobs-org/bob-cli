//! Inline exclusions for one physical line.
//!
//! A TODO inside code, a comment, a link, a URL, an inline field, or struck
//! text is not a marker. [`MaskedLine`] keeps the raw line beside a copy of
//! the same length whose excluded bytes are overwritten, so every offset is
//! an offset in the source. The passes and their order are part of the
//! contract (`docs/task-todos.md`), because each plugin twin repeats them.
//!
//! [`crate::native::spelling`] reads lines through the same mask, except that
//! the text of a Markdown link stays visible to it ([`MaskedLine::prose`]).

use std::ops::Range;

use crate::native::{
    collect_done,
    daily_headline::{display_text, markdown_link_span},
};

/// Excluded text that still reads as text: code, links, embeds, and URLs.
const OPAQUE: u8 = 0;
/// Excluded text nobody reads: comments, fields, and the block ID.
const HIDDEN: u8 = 1;
/// A backslash escape. It is ordinary text, but opens and closes nothing.
const INERT: u8 = 2;
/// Struck text.
const STRUCK: u8 = 3;

/// The comment still open at the end of a line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Comment {
    #[default]
    None,
    Percent,
    Html,
}

const PERCENT: &str = "%%";
const HTML_OPEN: &str = "<!--";
const HTML_CLOSE: &str = "-->";

impl Comment {
    fn close(self) -> &'static str {
        match self {
            Self::Html => HTML_CLOSE,
            Self::Percent | Self::None => PERCENT,
        }
    }

    /// Whether `line` can change the comment state, so it must be read even
    /// when none of its own text counts.
    pub(super) fn touches(self, line: &str) -> bool {
        self != Self::None || line.contains(PERCENT) || line.contains(HTML_OPEN)
    }
}

pub(crate) struct MaskedLine<'a> {
    pub(super) line: &'a str,
    /// `line` with excluded bytes overwritten; same length, valid UTF-8.
    work: String,
}

impl<'a> MaskedLine<'a> {
    /// Mask `line`, carrying an open comment in and out through `comment`.
    /// `anchored` lines may end in a block ID; recipe lines may not.
    pub(super) fn new(
        line: &'a str,
        comment: &mut Comment,
        anchored: bool,
    ) -> Self {
        Self::build(line, comment, anchored, false)
    }

    /// Like [`Self::new`], but the text of `[text](url)` stays visible.
    pub(crate) fn prose(
        line: &'a str,
        comment: &mut Comment,
        anchored: bool,
    ) -> Self {
        Self::build(line, comment, anchored, true)
    }

    fn build(
        line: &'a str,
        comment: &mut Comment,
        anchored: bool,
        link_text: bool,
    ) -> Self {
        let mut masked = Self {
            line,
            work: line.to_owned(),
        };
        masked.code_and_comments(comment);
        if anchored
            && let Some(id) = collect_done::trailing_block_id_in_line(line)
        {
            let end = line.trim_end().len();
            masked.fill(end - id.len() - 1..end, HIDDEN);
        }
        masked.wikilinks();
        masked.markdown_links(link_text);
        masked.fields();
        masked.struck();
        masked.urls();
        masked
    }

    /// Overwrite a range. A stronger exclusion is never weakened, so a
    /// comment inside struck text stays hidden.
    fn fill(&mut self, range: Range<usize>, with: u8) {
        let mut bytes = std::mem::take(&mut self.work).into_bytes();
        for byte in &mut bytes[range] {
            let keep = match *byte {
                HIDDEN => true,
                STRUCK => with == OPAQUE,
                _ => false,
            };
            if !keep {
                *byte = with;
            }
        }
        self.work = String::from_utf8(bytes)
            .expect("exclusions start and end on characters");
    }

    /// Code spans and comments, whichever opens first, plus backslash
    /// escapes. Only a comment continues on the next line.
    fn code_and_comments(&mut self, comment: &mut Comment) {
        let line = self.line;
        let mut at = 0;
        if *comment != Comment::None {
            let close = comment.close();
            let Some(end) = line.find(close) else {
                self.fill(0..line.len(), HIDDEN);
                return;
            };
            at = end + close.len();
            self.fill(0..at, HIDDEN);
            *comment = Comment::None;
        }
        let bytes = line.as_bytes();
        while at < bytes.len() {
            let rest = &line.as_bytes()[at..];
            if rest[0] == b'\\'
                && rest.get(1).is_some_and(u8::is_ascii_punctuation)
            {
                self.fill(at..at + 2, INERT);
                at += 2;
            } else if rest[0] == b'`' {
                let run = rest.iter().take_while(|b| **b == b'`').count();
                match code_close(bytes, at + run, run) {
                    Some(end) => {
                        self.fill(at..end, OPAQUE);
                        at = end;
                    }
                    None => at += run,
                }
            } else if let Some(opened) =
                [(PERCENT, Comment::Percent), (HTML_OPEN, Comment::Html)]
                    .into_iter()
                    .find(|(open, _)| rest.starts_with(open.as_bytes()))
            {
                let (open, kind) = opened;
                let from = at + open.len();
                let close = kind.close();
                match line[from..].find(close) {
                    Some(end) => {
                        let end = from + end + close.len();
                        self.fill(at..end, HIDDEN);
                        at = end;
                    }
                    None => {
                        self.fill(at..line.len(), HIDDEN);
                        *comment = kind;
                        return;
                    }
                }
            } else {
                at += 1;
            }
        }
    }

    /// `[[target|alias]]` and `![[embed]]`, whole.
    fn wikilinks(&mut self) {
        let mut at = 0;
        while let Some(open) = find(&self.work, at, "[[") {
            let Some(close) = find(&self.work, open + 2, "]]") else {
                return;
            };
            at = close + 2;
            self.fill(self.with_bang(open)..at, OPAQUE);
        }
    }

    /// `[text](url)` and `![alt](url)`, whole. With `keep_text`, only the
    /// brackets and the destination of a link that is not an embed.
    fn markdown_links(&mut self, keep_text: bool) {
        let mut at = 0;
        while let Some(open) = find(&self.work, at, "[") {
            at = open + 1;
            let Some((label_end, end)) = markdown_link_span(&self.work, open)
            else {
                continue;
            };
            let from = self.with_bang(open);
            if keep_text && from == open {
                self.fill(open..open + 1, OPAQUE);
                self.fill(label_end..end, OPAQUE);
            } else {
                self.fill(from..end, OPAQUE);
                at = end;
            }
        }
    }

    /// An embed's `!` belongs to the embed.
    fn with_bang(&self, open: usize) -> usize {
        match open.checked_sub(1) {
            Some(bang) if self.work.as_bytes()[bang] == b'!' => bang,
            _ => open,
        }
    }

    /// `[key:: value]` and `(key:: value)`, with balanced brackets of the
    /// same shape inside the value.
    fn fields(&mut self) {
        let mut at = 0;
        while at < self.work.len() {
            match field_end(self.work.as_bytes(), at) {
                Some(end) => {
                    self.fill(at..end, HIDDEN);
                    at = end;
                }
                None => at += 1,
            }
        }
    }

    /// `~~struck~~`.
    fn struck(&mut self) {
        let mut at = 0;
        while let Some(open) = find(&self.work, at, "~~") {
            let Some(close) = find(&self.work, open + 2, "~~") else {
                return;
            };
            at = close + 2;
            self.fill(open..at, STRUCK);
        }
    }

    /// `scheme://…` up to whitespace or an angle bracket.
    fn urls(&mut self) {
        let mut at = 0;
        while let Some(colon) = find(&self.work, at, "://") {
            at = colon + 3;
            let scheme = self.work.as_bytes()[..colon]
                .iter()
                .rev()
                .take_while(|byte| {
                    byte.is_ascii_alphanumeric()
                        || matches!(byte, b'+' | b'.' | b'-')
                })
                .count();
            let start = colon - scheme;
            if !self.work.as_bytes()[start].is_ascii_alphabetic() {
                continue;
            }
            let end = self.work[at..]
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>'))
                .map_or(self.work.len(), |end| at + end);
            self.fill(start..end, OPAQUE);
            at = end;
        }
    }

    // ------------------------------------------------------------- markers

    /// Every header on the line, in order.
    pub(super) fn headers(&self) -> Vec<Range<usize>> {
        let mut found: Vec<Range<usize>> = Vec::new();
        for (at, _) in self.work.match_indices(super::WORD) {
            if found.last().is_some_and(|last| at < last.end)
                || self.line[..at].chars().next_back().is_some_and(|c| {
                    c.is_alphanumeric() || matches!(c, '_' | '#' | '@')
                })
            {
                continue;
            }
            let Some(colon) = self.word_end(at) else {
                continue;
            };
            if self.work.as_bytes().get(colon) == Some(&b':')
                && self.line.as_bytes().get(colon + 1) != Some(&b':')
            {
                found.push(at..colon + 1);
            }
        }
        found
    }

    /// The end of `TODO` or `TODO(owner)` at `at`, whose word is unmasked.
    fn word_end(&self, at: usize) -> Option<usize> {
        let work = self.work.as_bytes();
        let end = at + super::WORD.len();
        if work.get(end) != Some(&b'(') {
            return Some(end);
        }
        let owner = end + 1;
        let close = owner + self.line[owner..].find(['(', ')'])?;
        (close > owner && work[close] == b')').then_some(close + 1)
    }

    /// The marker of a row whose whole text, from byte `from`, is `TODO` or
    /// `TODO(owner)` with at most one closing `.`, `!`, `?`, or `…`.
    pub(super) fn stub(&self, from: usize) -> Option<Range<usize>> {
        let text = self.trim(from..self.line.len());
        if !self.work[text.clone()].starts_with(super::WORD) {
            return None;
        }
        let end = self.word_end(text.start)?;
        matches!(self.work.get(end..text.end)?, "" | "." | "!" | "?" | "…")
            .then_some(text.start..end)
    }

    // ---------------------------------------------------------------- text

    /// `range` without the whitespace and hidden text around it. An empty
    /// result sits at the start of `range`.
    pub(super) fn trim(&self, range: Range<usize>) -> Range<usize> {
        let blank = |c: char| c.is_whitespace() || c == char::from(HIDDEN);
        let text = &self.work[range.clone()];
        let kept = text.trim_end_matches(blank);
        let start = kept.len() - kept.trim_start_matches(blank).len();
        if start == kept.len() {
            return range.start..range.start;
        }
        range.start + start..range.start + kept.len()
    }

    /// The unmasked runs of `range`, each without surrounding whitespace.
    pub(crate) fn paint(&self, range: Range<usize>) -> Vec<Range<usize>> {
        let masked = |c: char| {
            [OPAQUE, HIDDEN, STRUCK]
                .into_iter()
                .any(|byte| c == char::from(byte))
        };
        let mut start = range.start;
        self.work[range]
            .split_inclusive(masked)
            .filter_map(|run| {
                let at = start;
                start += run.len();
                let run = run.strip_suffix(masked).unwrap_or(run);
                let lead = run.len() - run.trim_start().len();
                let text = run.trim();
                (!text.is_empty()).then(|| at + lead..at + lead + text.len())
            })
            .collect()
    }

    /// `range` as plain text: hidden and struck text dropped, links shown
    /// by their alias or name, emphasis and code marks removed (with any
    /// `*` or `_` left over at either end), whitespace collapsed.
    pub(super) fn plain_text(&self, range: Range<usize>) -> String {
        let mut kept = String::new();
        for (at, c) in self.line[range.clone()].char_indices() {
            let byte = self.work.as_bytes()[range.start + at];
            kept.push(if matches!(byte, HIDDEN | STRUCK) {
                ' '
            } else {
                c
            });
        }
        display_text(&kept)
            .trim_matches(|c: char| c.is_whitespace() || matches!(c, '*' | '_'))
            .to_owned()
    }
}

fn find(text: &str, from: usize, needle: &str) -> Option<usize> {
    Some(from + text.get(from..)?.find(needle)?)
}

/// The end of the next backtick run of exactly `width`, from `at`.
fn code_close(bytes: &[u8], mut at: usize, width: usize) -> Option<usize> {
    while at < bytes.len() {
        let run = bytes[at..].iter().take_while(|b| **b == b'`').count();
        if run == width {
            return Some(at + run);
        }
        at += run.max(1);
    }
    None
}

/// The end of the inline field that opens at `at`, if one does.
fn field_end(bytes: &[u8], at: usize) -> Option<usize> {
    let (open, close) = match bytes[at] {
        b'[' => (b'[', b']'),
        b'(' => (b'(', b')'),
        _ => return None,
    };
    let key = at + 1;
    if !bytes.get(key)?.is_ascii_alphabetic() {
        return None;
    }
    let mut cursor = key
        + bytes[key..]
            .iter()
            .take_while(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
            })
            .count();
    if !bytes[cursor..].starts_with(b"::") {
        return None;
    }
    let mut depth = 0usize;
    while let Some(&byte) = bytes.get(cursor) {
        cursor += 1;
        if byte == open {
            depth += 1;
        } else if byte == close {
            if depth == 0 {
                return Some(cursor);
            }
            depth -= 1;
        }
    }
    None
}
