//! Sections, levels, numbering, the ownership token, and identity.

use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use super::findings::Finding;
use super::plan::{ChangeCounts, ReplacedToken};
use super::scan::{setext_span, ClassifiedLine, Region};
use crate::native::markdown::{
    atx_heading, section_number::format_number, setext_underline,
};

pub(crate) use crate::native::markdown::section_number::strip_section_number;

pub(crate) fn heading_identity(title: &str) -> String {
    normalize_identity(strip_section_number(title).rest)
}

pub(crate) fn heading_plain_identity(title: &str) -> String {
    normalize_identity(&strip_inline_markup(strip_section_number(title).rest))
}

pub(crate) fn normalize_identity(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

static LINK_OR_FOOTNOTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[\^[^\]]*\]|\[([^\[\]]*)\]\([^)]*\)")
        .expect("inline link or footnote")
});

static TRAILING_BLOCK_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[ \t]\^[A-Za-z0-9-]+[ \t]*$").expect("trailing block id")
});

/// The words of a heading or a label, and nothing else: no section number,
/// inline markup, emoji, punctuation, or case. Two titles name the same
/// section exactly when their words match. Empty when there are no words.
pub(crate) fn heading_words(title: &str) -> String {
    let title = strip_section_number(title.trim()).rest;
    let title = TRAILING_BLOCK_ID.replace(title, "");
    let title = LINK_OR_FOOTNOTE.replace_all(&title, "$1");
    let plain = strip_inline_markup(&title);
    let mut words = String::with_capacity(plain.len());
    let mut chars = plain.nfc().peekable();
    while let Some(character) = chars.next() {
        // A variation selector or keycap mark makes the character before it
        // an emoji, even when that character is a digit or a letter.
        let emoji = chars
            .peek()
            .is_some_and(|next| matches!(next, '\u{fe0f}' | '\u{20e3}'));
        if !emoji && is_apostrophe(character) {
            continue;
        }
        if emoji || !character.is_alphanumeric() {
            words.push(' ');
        } else {
            words.extend(character.to_lowercase());
        }
    }
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A heading as a section choice's label: what a reader sees, without its
/// section number, trailing block id, link targets, or inline markup. Case,
/// punctuation, and emoji stay, so its words are the heading's words.
pub(crate) fn heading_label(title: &str) -> String {
    let title = strip_section_number(title.trim()).rest;
    let title = TRAILING_BLOCK_ID.replace(title, "");
    let title = LINK_OR_FOOTNOTE.replace_all(&title, "$1");
    strip_inline_markup(&title)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Apostrophes join a word ("what's") instead of splitting it.
fn is_apostrophe(character: char) -> bool {
    matches!(character, '\'' | '\u{2018}' | '\u{2019}' | '\u{02bc}')
}

fn strip_inline_markup(text: &str) -> String {
    let without_links = replace_wikilinks(text);
    let mut out = String::with_capacity(without_links.len());
    let chars: Vec<char> = without_links.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '`' {
            let ticks = chars[i..].iter().take_while(|c| **c == '`').count();
            let rest = &chars[i + ticks..];
            if let Some(rel) = rest
                .windows(ticks)
                .position(|window| window.iter().all(|c| *c == '`'))
            {
                let inner = &rest[..rel];
                out.extend(inner.iter().copied());
                i += ticks + rel + ticks;
                continue;
            }
        }
        if (chars[i] == '*' || chars[i] == '_')
            && chars.get(i + 1) == Some(&chars[i])
        {
            i += 2;
            continue;
        }
        if chars[i] == '*' || chars[i] == '_' {
            i += 1;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn replace_wikilinks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("[[") {
        out.push_str(&rest[..start]);
        rest = &rest[start + 2..];
        let Some(end) = rest.find("]]") else {
            out.push_str("[[");
            out.push_str(rest);
            return out;
        };
        let inner = &rest[..end];
        let display = inner.rsplit_once('|').map_or(inner, |(_, alias)| alias);
        out.push_str(display);
        rest = &rest[end + 2..];
    }
    out.push_str(rest);
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlannedHeading {
    pub(crate) line: usize,
    pub(crate) original_level: usize,
    pub(crate) new_level: usize,
    pub(crate) depth: usize,
    pub(crate) title: String,
    pub(crate) written: Option<String>,
    pub(crate) number: Option<String>,
    pub(crate) rewritten: String,
    pub(crate) setext: bool,
    pub(crate) setext_multiline: bool,
    pub(crate) underline: Option<usize>,
}

pub(crate) struct Numbering {
    pub(crate) headings: Vec<PlannedHeading>,
    pub(crate) findings: Vec<Finding>,
    pub(crate) replaced: Vec<ReplacedToken>,
    pub(crate) changes: ChangeCounts,
}

pub(crate) fn plan_headings(
    lines: &[ClassifiedLine<'_>],
    numbering: bool,
) -> Numbering {
    let mut findings = Vec::new();
    let mut raw = collect_headings(lines);
    raw.retain(|heading| {
        if heading.setext_multiline {
            findings.push(Finding::warning(
                "setext-multiline",
                heading.underline.map_or(heading.line + 1, |u| u + 1),
                "multi-line Setext heading left unchanged",
                "Convert it by hand",
            ));
            false
        } else {
            true
        }
    });
    if raw.is_empty() {
        return Numbering {
            headings: Vec::new(),
            findings,
            replaced: Vec::new(),
            changes: ChangeCounts::default(),
        };
    }
    let base = raw.iter().map(|h| h.original_level).min().unwrap_or(1);
    for index in 0..raw.len() {
        let mut new_level = base;
        for earlier in (0..index).rev() {
            if raw[earlier].original_level < raw[index].original_level {
                new_level = raw[earlier].new_level.saturating_add(1);
                break;
            }
        }
        if new_level > raw[index].original_level {
            new_level = raw[index].original_level;
        }
        raw[index].new_level = new_level;
    }

    let mut headings = Vec::new();
    let mut replaced = Vec::new();
    let mut changes = ChangeCounts::default();
    let mut counters = [0_usize; 8];

    for raw_heading in &raw {
        let new_level = raw_heading.new_level;
        if new_level < raw_heading.original_level {
            changes.promoted += 1;
        }
        let depth = new_level.saturating_sub(base).saturating_add(1);
        if depth > 4 {
            findings.push(Finding::info(
                "deep-section",
                raw_heading.line + 1,
                format!("section is depth {depth} (beyond 4)"),
                "Consider flattening",
            ));
        }
        if depth < counters.len() {
            counters[depth] += 1;
            for counter in counters.iter_mut().skip(depth + 1) {
                *counter = 0;
            }
        }
        let number = numbering.then(|| format_number(&counters, depth));
        if let Some(token) = raw_heading.written.as_deref()
            && let Some(number) = number.as_deref()
            && token_mismatch_depth(token, depth)
        {
            findings.push(Finding::warning(
                "number-replaced",
                raw_heading.line + 1,
                format!("replaced {token} with {number}"),
                "Escape it, as in `1\\.5`, if it was text",
            ));
        }
        if let Some(token) = raw_heading.written.as_deref() {
            let written_number = number.clone().unwrap_or_default();
            if !numbering || Some(token) != number.as_deref() {
                replaced.push(ReplacedToken {
                    line: raw_heading.line + 1,
                    token: token.to_string(),
                    number: written_number,
                });
            }
        }
        if numbering {
            match raw_heading.written.as_deref() {
                None => changes.numbered += 1,
                Some(token) if Some(token) != number.as_deref() => {
                    changes.renumbered += 1;
                }
                Some(_) => {}
            }
        } else if raw_heading.written.is_some() {
            changes.unnumbered += 1;
        }
        if raw_heading.setext && !raw_heading.setext_multiline {
            changes.setext += 1;
        }
        let rewritten = if raw_heading.setext_multiline {
            String::new()
        } else {
            rewrite_heading(new_level, number.as_deref(), &raw_heading.title)
        };
        headings.push(PlannedHeading {
            line: raw_heading.line,
            original_level: raw_heading.original_level,
            new_level,
            depth,
            title: raw_heading.title.clone(),
            written: raw_heading.written.clone(),
            number,
            rewritten,
            setext: raw_heading.setext,
            setext_multiline: raw_heading.setext_multiline,
            underline: raw_heading.underline,
        });
    }

    Numbering {
        headings,
        findings,
        replaced,
        changes,
    }
}

struct RawHeading {
    line: usize,
    original_level: usize,
    new_level: usize,
    title: String,
    written: Option<String>,
    setext: bool,
    setext_multiline: bool,
    underline: Option<usize>,
}

fn collect_headings(lines: &[ClassifiedLine<'_>]) -> Vec<RawHeading> {
    let mut headings = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        match line.region {
            Region::AtxHeading => {
                let Some((level, title)) = atx_heading(line.content) else {
                    continue;
                };
                let stripped = strip_section_number(title);
                headings.push(RawHeading {
                    line: index,
                    original_level: level,
                    new_level: level,
                    title: stripped.rest.to_string(),
                    written: stripped.token.map(ToOwned::to_owned),
                    setext: false,
                    setext_multiline: false,
                    underline: None,
                });
            }
            Region::SetextUnderline => {
                let Some((start, count)) = setext_span(lines, index) else {
                    continue;
                };
                let level = setext_underline(line.content).unwrap_or(1);
                let multiline = count > 1;
                let title_line = lines[start].content.trim_end();
                let stripped = strip_section_number(title_line.trim_start());
                headings.push(RawHeading {
                    line: start,
                    original_level: level,
                    new_level: level,
                    title: stripped.rest.to_string(),
                    written: stripped.token.map(ToOwned::to_owned),
                    setext: true,
                    setext_multiline: multiline,
                    underline: Some(index),
                });
            }
            _ => {}
        }
    }
    headings
}

fn token_mismatch_depth(token: &str, depth: usize) -> bool {
    token_part_count(token) != depth
}

fn token_part_count(token: &str) -> usize {
    token
        .trim_end_matches('.')
        .split('.')
        .filter(|part| !part.is_empty())
        .count()
}

fn rewrite_heading(level: usize, number: Option<&str>, title: &str) -> String {
    let hashes = "#".repeat(level.clamp(1, 6));
    match (number, title.is_empty()) {
        (Some(number), false) => format!("{hashes} {number} {title}"),
        (Some(number), true) => format!("{hashes} {number}"),
        (None, false) => format!("{hashes} {title}"),
        (None, true) => hashes,
    }
}

#[cfg(test)]
mod heading_words_tests {
    use super::{heading_label, heading_words};

    /// bob-plugins copies this fixture byte for byte and asserts its own
    /// heading words against it, so both sides pair headings alike.
    #[test]
    fn shared_heading_words_fixture_matches() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/prose/heading_words.json"
        ))
        .expect("heading words fixture");
        assert_eq!(fixture["version"], 1);
        assert_eq!(
            fixture["source"],
            "tests/fixtures/prose/heading_words.json"
        );
        let cases = fixture["cases"].as_array().expect("cases");
        assert!(cases.len() >= 30);
        let mismatches = cases
            .iter()
            .filter_map(|case| {
                let input = case["input"].as_str().expect("input");
                let actual = heading_words(input);
                (case["words"].as_str() != Some(actual.as_str())).then(|| {
                    format!("{}: {input:?} -> {actual:?}", case["name"])
                })
            })
            .collect::<Vec<_>>();
        assert!(mismatches.is_empty(), "{mismatches:#?}");
    }

    #[test]
    fn a_label_keeps_what_a_reader_sees_and_its_words() {
        for (title, label) in [
            ("2. Why *now*?", "Why now?"),
            ("3.1 Prompt language (macros)", "Prompt language (macros)"),
            ("See [[a_note|The Note]] ^id", "See The Note"),
            ("🧠  Memory[^1]", "🧠 Memory"),
            ("Use `code`", "Use code"),
        ] {
            assert_eq!(heading_label(title), label, "{title:?}");
            assert_eq!(heading_words(label), heading_words(title), "{title:?}");
        }
    }

    #[test]
    fn words_ignore_number_markup_emoji_punctuation_and_case() {
        for (title, words) in [
            ("3.2 Memory", "memory"),
            ("🧠 Memory", "memory"),
            ("### not markdown here", "not markdown here"),
            (
                "3.3 Turn < Session < Clan < Tribe",
                "turn session clan tribe",
            ),
            ("🔁 Turn, Session, Clan, Tribe", "turn session clan tribe"),
            ("6. What's left?", "whats left"),
            ("👷 What\u{2019}s left?", "whats left"),
            ("**Bold** _and_ `code`", "bold and code"),
            ("See [[a_note|The Note]]", "see the note"),
            (
                "See [the docs](https://example.com/a_b)[^1]",
                "see the docs",
            ),
            ("Ends with an id ^my-id", "ends with an id"),
            ("1\u{fe0f}\u{20e3} First", "first"),
            ("\u{2139}\u{fe0f} About", "about"),
            ("Cafe\u{301}", "caf\u{e9}"),
            ("C++ & Rust", "c rust"),
            ("🎉", ""),
            ("", ""),
        ] {
            assert_eq!(heading_words(title), words, "{title:?}");
        }
    }
}
