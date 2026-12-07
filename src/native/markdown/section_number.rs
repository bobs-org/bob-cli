//! Shared prose-style section-number grammar for bob-owned pages.
//!
//! Prose notes own the token shape; track pages borrow the grammar and look
//! only. Both callers share the regex, strip helper, number formatter, and
//! the one-backslash token escape for literal leading numbers.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;

static SECTION_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(\d{1,3}\.|\d{1,3}(?:\.\d{1,3})+\.?)(?:[ \t]+|$)")
        .expect("section number token")
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StrippedNumber<'a> {
    pub(crate) token: Option<&'a str>,
    pub(crate) rest: &'a str,
}

/// Remove exactly one leading house-style number token from a heading title.
pub(crate) fn strip_section_number(title: &str) -> StrippedNumber<'_> {
    let Some(caps) = SECTION_NUMBER.captures(title) else {
        return StrippedNumber {
            token: None,
            rest: title,
        };
    };
    let token = caps.get(1).map(|m| m.as_str());
    let rest = title[caps.get(0).map(|m| m.end()).unwrap_or(0)..].trim_start();
    StrippedNumber { token, rest }
}

/// Format a prose-style section number from 1-based counters.
/// Depth 1 renders `1.`; deeper depths join with `.` (`1.1`, `1.1.1`).
pub(crate) fn format_number(counters: &[usize], depth: usize) -> String {
    let parts: Vec<String> = (1..=depth)
        .map(|d| counters.get(d).copied().unwrap_or(0).to_string())
        .collect();
    if depth <= 1 {
        format!("{}.", parts.first().map_or("1", String::as_str))
    } else {
        parts.join(".")
    }
}

/// Page-local outline counter for one numbered track page.
///
/// Counters restart at `1.` on every stored page and structured edition
/// (N-T5). Depth is heading level minus one (H2 -> depth 1), matching the
/// prose token grammar via [`format_number`]. Past-H6 bold fallbacks never
/// consume a number (N-T6); callers check the stored H6 cutoff before
/// calling [`SectionCounter::next`].
pub(crate) struct SectionCounter {
    counters: [usize; 8],
}

impl SectionCounter {
    pub(crate) fn new() -> Self {
        Self { counters: [0; 8] }
    }

    pub(crate) fn next(&mut self, depth: usize) -> String {
        if depth < self.counters.len() {
            self.counters[depth] += 1;
            for counter in self.counters.iter_mut().skip(depth + 1) {
                *counter = 0;
            }
        }
        format_number(&self.counters, depth)
    }
}

/// Escape a literal leading section-number token so a later strip-once
/// recovers the exact source title.
///
/// On a numbered page, any generated outline heading title whose leading text
/// `strip_section_number` recognizes gets a backslash before the token's
/// first `.` (`1. Introduction` -> `1\. Introduction`,
/// `1.5 million users` -> `1\.5 million users`). Titles `strip_section_number`
/// does not recognize (`9`, `30 Burger`, `787 Coffee`, `2024 taxes`) are
/// returned untouched. Already-escaped titles (`1\.5 million`) never match,
/// so they are never double-escaped.
pub(crate) fn escape_leading_section_number(title: &str) -> Cow<'_, str> {
    if strip_section_number(title).token.is_none() {
        return Cow::Borrowed(title);
    }
    let Some(dot) = title.find('.') else {
        return Cow::Borrowed(title);
    };
    let mut out = String::with_capacity(title.len() + 1);
    out.push_str(&title[..dot]);
    out.push('\\');
    out.push_str(&title[dot..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_leaves_bare_numbers_untouched() {
        assert_eq!(escape_leading_section_number("2024 taxes"), "2024 taxes");
        assert_eq!(escape_leading_section_number("30 Burger"), "30 Burger");
        assert_eq!(escape_leading_section_number("9"), "9");
        assert_eq!(escape_leading_section_number("787 Coffee"), "787 Coffee");
        assert_eq!(
            escape_leading_section_number("1950s originals"),
            "1950s originals"
        );
        assert_eq!(escape_leading_section_number(""), "");
    }

    #[test]
    fn escape_adds_one_backslash_before_first_dot() {
        assert_eq!(
            escape_leading_section_number("1. Introduction"),
            "1\\. Introduction"
        );
        assert_eq!(
            escape_leading_section_number("1.5 million users"),
            "1\\.5 million users"
        );
        assert_eq!(
            escape_leading_section_number("1.16.0 changelog"),
            "1\\.16.0 changelog"
        );
        // Already escaped titles never match, so no double escape.
        assert_eq!(
            escape_leading_section_number("1\\.5 million"),
            "1\\.5 million"
        );
        // Strip-once plus unescape recovers the source title.
        for source in ["1. Introduction", "1.5 million users", "3. Title"] {
            let escaped = escape_leading_section_number(source).into_owned();
            let stripped = strip_section_number(&escaped);
            assert_eq!(stripped.token, None, "{source}");
            assert_eq!(stripped.rest, escaped.as_str(), "{source}");
            let unescaped = escaped.replacen("\\.", ".", 1);
            assert_eq!(unescaped, source, "{source}");
        }
    }

    #[test]
    fn format_matches_prose_grammar() {
        assert_eq!(format_number(&[0, 1, 0, 0], 1), "1.");
        assert_eq!(format_number(&[0, 1, 2, 0], 2), "1.2");
        assert_eq!(format_number(&[0, 1, 2, 3], 3), "1.2.3");
    }

    #[test]
    fn counter_restarts_deeper_slots_and_formats_depth_one_with_dot() {
        let mut counter = SectionCounter::new();
        assert_eq!(counter.next(1), "1.");
        assert_eq!(counter.next(2), "1.1");
        assert_eq!(counter.next(2), "1.2");
        assert_eq!(counter.next(1), "2.");
        assert_eq!(counter.next(2), "2.1");
    }
}
