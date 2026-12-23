//! How Obsidian reads a `[[note#^id]]`: which text of a note is live, and
//! which of its blocks answer to an ID.
//!
//! The capture warning about links that find nothing and the `((` picker's
//! draft rows share both answers, so neither offers a link the other would
//! call broken.

use std::ops::Range;

use super::{
    collect_done::trailing_block_id_in_line,
    markdown::{
        split_line_ending, strictly_closed_frontmatter_end, MarkdownIndex,
    },
    prose::is_escaped,
};

/// Whether two block IDs name the same block. Obsidian ignores their case.
pub(crate) fn same_block_id(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

/// The block IDs a link can open in one note, as spelled and with repeats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoteBlocks {
    Known(Vec<String>),
    /// Unreadable, or an unclosed fence hides part of the note.
    Unknown,
}

impl NoteBlocks {
    pub(crate) fn read(contents: &str) -> Self {
        let index = MarkdownIndex::parse(contents);
        ids_on_lines(contents, &index, |_live| true)
            .map_or(Self::Unknown, Self::Known)
    }

    /// How many blocks answer to `id`. `None` when nothing can be said.
    pub(crate) fn count(&self, id: &str) -> Option<usize> {
        match self {
            Self::Known(ids) => Some(
                ids.iter().filter(|found| same_block_id(found, id)).count(),
            ),
            Self::Unknown => None,
        }
    }
}

/// The IDs `block_ids_in_markdown` leaves out and a link still opens: those
/// on quoted lines. `None` when an unclosed fence hides part of the note.
pub(crate) fn quoted_block_ids(
    contents: &str,
    index: &MarkdownIndex,
) -> Option<Vec<String>> {
    ids_on_lines(contents, index, |live| !live)
}

fn ids_on_lines(
    contents: &str,
    index: &MarkdownIndex,
    wanted: impl Fn(bool) -> bool,
) -> Option<Vec<String>> {
    if index.fences.iter().any(|fence| fence.close_line.is_none()) {
        return None;
    }
    let ids = contents
        .split_inclusive('\n')
        .zip(&index.lines)
        .filter(|(_, info)| info.fence.is_none() && wanted(info.live))
        .filter_map(|(line, _)| trailing_block_id_in_line(line))
        .collect();
    Some(ids)
}

/// Where the live prose of a text is: outside frontmatter, fences, inline
/// code, math, and comments.
pub(crate) struct LiveProse {
    /// Byte ranges that are not live, in order and disjoint.
    protected: Vec<Range<usize>>,
}

impl LiveProse {
    pub(crate) fn read(contents: &str) -> Self {
        let index = MarkdownIndex::parse(contents);
        let lines: Vec<&str> = contents.split_inclusive('\n').collect();
        let body = strictly_closed_frontmatter_end(&lines)
            .map_or(0, |frontmatter| frontmatter + 1);
        let mut protected = Vec::new();
        // The closer of a comment or `$$` block that is still open. It may
        // be many lines down, and fences in between do not end it.
        let mut closer = None;
        let mut next = 0;
        for (number, raw) in lines.iter().enumerate() {
            let start = next;
            next += raw.len();
            if number < body || index.lines[number].fence.is_some() {
                protected.push(start..next);
                continue;
            }
            let line = split_line_ending(raw).0;
            protect_inline(line, &contents[start..], &mut closer, |range| {
                protected.push(start + range.start..start + range.end);
            });
        }
        Self { protected }
    }

    /// Whether the byte at `offset` is live prose.
    pub(crate) fn holds(&self, offset: usize) -> bool {
        let next = self.protected.partition_point(|range| range.end <= offset);
        self.protected
            .get(next)
            .is_none_or(|range| offset < range.start)
    }
}

/// Report the protected ranges of `line`, from left to right so that a
/// marker inside another span opens nothing. `rest` runs from the start of
/// the line to the end of the text.
fn protect_inline(
    line: &str,
    rest: &str,
    closer: &mut Option<&'static str>,
    mut protect: impl FnMut(Range<usize>),
) {
    let bytes = line.as_bytes();
    let mut at = 0;
    loop {
        if let Some(close) = *closer {
            let end = line[at..].find(close).map(|to| at + to + close.len());
            protect(at..end.unwrap_or(line.len()));
            let Some(end) = end else { return };
            *closer = None;
            at = end;
        }
        let Some(marker) = bytes[at..]
            .iter()
            .position(|byte| matches!(byte, b'`' | b'$' | b'%' | b'<'))
        else {
            return;
        };
        at += marker;
        let run = bytes[at..]
            .iter()
            .take_while(|byte| **byte == bytes[at])
            .count();
        let opens = if line[at..].starts_with("<!--") {
            Some(("<!--", "-->"))
        } else if line[at..].starts_with("%%") {
            Some(("%%", "%%"))
        } else if run > 1
            && line[at..].starts_with("$$")
            && !is_escaped(bytes, at)
            && rest[at + 2..].contains("$$")
        {
            Some(("$$", "$$"))
        } else {
            None
        };
        if let Some((open, close)) = opens {
            protect(at..at + open.len());
            at += open.len();
            *closer = Some(close);
            continue;
        }
        let end = match bytes[at] {
            // Neither spans anything, but the next byte may open a marker.
            byte if byte == b'<' || is_escaped(bytes, at) => {
                at += 1;
                continue;
            }
            b'`' => code_end(bytes, at, run),
            b'$' if run == 1 => math_end(bytes, at),
            _ => None,
        };
        if let Some(end) = end {
            protect(at..end);
        }
        at = end.unwrap_or(at + run);
    }
}

/// The end of the code span that `run` backticks open at `open`. Only a run
/// of the same length closes it.
fn code_end(bytes: &[u8], open: usize, run: usize) -> Option<usize> {
    let mut at = open + run;
    while at < bytes.len() {
        let ticks =
            bytes[at..].iter().take_while(|byte| **byte == b'`').count();
        if ticks == run {
            return Some(at + ticks);
        }
        at += ticks.max(1);
    }
    None
}

/// The end of the inline math a single `$` opens at `open`. As in Obsidian,
/// neither `$` has a space on its inner side, so `$5 or $6` is two prices.
fn math_end(bytes: &[u8], open: usize) -> Option<usize> {
    let spaced =
        |at: usize| bytes.get(at).is_none_or(|byte| byte.is_ascii_whitespace());
    if spaced(open + 1) {
        return None;
    }
    (open + 2..bytes.len())
        .find(|at| {
            bytes[*at] == b'$'
                && bytes[at - 1] != b'$'
                && bytes.get(at + 1) != Some(&b'$')
                && !spaced(at - 1)
                && !is_escaped(bytes, *at)
        })
        .map(|close| close + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` with every byte that is not live prose replaced by `.`.
    fn live(text: &str) -> String {
        let prose = LiveProse::read(text);
        text.char_indices()
            .map(|(at, found)| match found {
                '\n' => '\n',
                _ if prose.holds(at) => found,
                _ => '.',
            })
            .collect()
    }

    #[test]
    fn comments_code_and_math_are_not_live() {
        for (text, expected) in [
            ("a <!-- b --> c", "a .......... c"),
            ("a %%b%% c", "a ..... c"),
            ("a `b` ``c ` d`` e", "a ... ......... e"),
            ("a $b$ $$c$$ d", "a ... ..... d"),
            ("☕ %%☕%% é", "☕ ..... é"),
            // Whichever opens first wins.
            ("`%%` a `<!--` b", ".... a ...... b"),
            ("%% ` %% a `", "....... a `"),
            // A marker that never closes on its line is text.
            ("a ` b $c", "a ` b $c"),
            ("a `` b `c` d", "a `` b ... d"),
            // Escaped, or prices.
            (r"\`a\` \$b\$ \$$b$", r"\`a\` \$b\$ \$..."),
            ("$5 a or $6", "$5 a or $6"),
            ("$ a $ b", "$ a $ b"),
            ("50% a < b <<!-- c -->", "50% a < b <.........."),
        ] {
            assert_eq!(live(text), expected, "{text}");
        }
    }

    #[test]
    fn comments_and_math_blocks_run_over_lines() {
        for (text, expected) in [
            ("a <!-- b\nc\nd --> e", "a ......\n.\n..... e"),
            ("a %%b\n\nc%% d %%e", "a ...\n\n... d ..."),
            ("a %%b%% c %%d\ne", "a ..... c ...\n."),
            ("$$\na\n$$ b", "..\n.\n.. b"),
            // `$$` that nothing closes is text, an open comment is not.
            ("a $$\nb", "a $$\nb"),
            ("a <!--\nb", "a ....\n."),
        ] {
            assert_eq!(live(text), expected, "{text}");
        }
    }

    #[test]
    fn frontmatter_and_fences_are_not_live() {
        assert_eq!(
            live("---\nk: v\n---\na\n```\n%%\n```\nb"),
            "...\n....\n...\na\n...\n..\n...\nb"
        );
    }

    #[test]
    fn every_block_a_link_opens_is_counted_whatever_its_case() {
        let note = concat!(
            "- [ ] #task One ^one\n  - Child ^ONE\n\n> Quote ^quote\n\n",
            "Text\n^para\n\n```\ncode ^one\n```\n",
        );
        let blocks = NoteBlocks::read(note);
        for (id, count) in [("one", 2), ("Quote", 1), ("PARA", 1), ("no", 0)] {
            assert_eq!(blocks.count(id), Some(count), "{id}");
        }
        let index = MarkdownIndex::parse(note);
        assert_eq!(
            quoted_block_ids(note, &index),
            Some(vec!["quote".to_string()])
        );
    }

    #[test]
    fn an_unclosed_fence_leaves_the_blocks_unknown() {
        let note = "- One ^one\n\n```\n> code ^two\n";
        assert_eq!(NoteBlocks::read(note).count("one"), None);
        let index = MarkdownIndex::parse(note);
        assert_eq!(quoted_block_ids(note, &index), None);
    }
}
