//! Note and section summary grammar, decode, and validation.
//!
//! Outline, findings, the section model, extract, and inline all call this
//! helper. Nothing else re-implements the grammar.

use std::ops::Range;

use serde::Serialize;

use super::findings::Finding;
use super::scan::{ClassifiedLine, Region};
use crate::native::notebooks::scan::decode_summary;
use crate::native::projects::{
    frontmatter_scalar, frontmatter_top_level_value, parse_frontmatter,
    Frontmatter, FrontmatterScalar,
};

/// Character limit for a one-line summary (characters, not bytes).
pub(crate) const SUMMARY_LIMIT: usize = 140;

/// A decoded frontmatter `summary:` value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoteSummary {
    /// Trimmed decoded YAML string when the key is present.
    pub(crate) raw: Option<String>,
    /// 1-based line of the top-level `summary:` key.
    pub(crate) line: Option<usize>,
}

/// A one-line `[!summary]` callout under a heading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SectionSummary {
    /// 1-based input line of the callout.
    pub(crate) line: usize,
    pub(crate) text: String,
}

impl NoteSummary {
    /// First line of a nonblank summary, trimmed, for outline display.
    pub(crate) fn display(&self) -> Option<&str> {
        let raw = self.raw.as_deref()?.trim();
        if raw.is_empty() {
            return None;
        }
        let first = raw.lines().next().unwrap_or(raw).trim();
        if first.is_empty() {
            None
        } else {
            Some(first)
        }
    }

    /// True when the decoded YAML value spans more than one line, including
    /// block scalars (`|`, `>`) that `decode_summary` does not unroll.
    pub(crate) fn is_multiline(&self) -> bool {
        self.raw.as_deref().is_some_and(|raw| raw.contains('\n'))
    }
}

/// Read the top-level frontmatter `summary:` using the same YAML decode as
/// notebooks.
pub(crate) fn read_note_summary(text: &str) -> NoteSummary {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(frontmatter) = parse_frontmatter(text) else {
        return NoteSummary {
            raw: None,
            line: None,
        };
    };
    let line = frontmatter
        .lines
        .iter()
        .position(|entry| {
            !entry.starts_with([' ', '\t'])
                && entry
                    .strip_prefix("summary")
                    .is_some_and(|rest| rest.starts_with(':'))
        })
        .map(|index| index + 2);
    let raw = match frontmatter_scalar(&frontmatter, "summary") {
        FrontmatterScalar::Absent => None,
        FrontmatterScalar::Blank => Some(String::new()),
        FrontmatterScalar::Value(_) => {
            frontmatter_top_level_value(&frontmatter, "summary")
                .map(|raw| decode_summary(raw).trim().to_string())
        }
        FrontmatterScalar::NonScalar(_) => {
            Some(decode_block_summary(&frontmatter))
        }
    };
    NoteSummary { raw, line }
}

/// Decode a YAML block/collection `summary:` into the string it denotes.
/// Non-string values become a placeholder that still counts as multiline.
fn decode_block_summary(frontmatter: &Frontmatter<'_>) -> String {
    let yaml = frontmatter.lines.join("\n");
    serde_yaml::from_str::<serde_yaml::Value>(&yaml)
        .ok()
        .and_then(|value| value.as_mapping()?.get("summary").cloned())
        .and_then(|value| match value {
            serde_yaml::Value::String(text) => Some(text),
            _ => None,
        })
        .unwrap_or_else(|| "x\ny".to_string())
}

/// Findings for a prose note's frontmatter summary.
pub(crate) fn note_findings(summary: &NoteSummary) -> Vec<Finding> {
    let Some(raw) = summary.raw.as_deref() else {
        return vec![missing_finding(1)];
    };
    if raw.trim().is_empty() {
        return vec![missing_finding(summary.line.unwrap_or(1))];
    }
    let mut findings = Vec::new();
    let line = summary.line.unwrap_or(1);
    if summary.is_multiline() {
        findings.push(Finding::warning(
            "summary-multiline",
            line,
            "summary spans more than one line",
            "Keep `summary:` to one line",
        ));
    }
    let first_line = raw.lines().next().unwrap_or(raw);
    if first_line.chars().count() > SUMMARY_LIMIT {
        findings.push(long_finding(line));
    }
    findings
}

/// `summary-long` when a section summary exceeds 140 characters.
pub(crate) fn section_long_finding(
    summary: &SectionSummary,
) -> Option<Finding> {
    (summary.text.chars().count() > SUMMARY_LIMIT)
        .then(|| long_finding(summary.line))
}

/// The first one-line `[!summary]` callout in `body_range`, if it matches
/// the section-summary grammar.
pub(crate) fn section_summary(
    lines: &[ClassifiedLine<'_>],
    body_range: Range<usize>,
) -> Option<SectionSummary> {
    let mut index = body_range.start;
    while index < body_range.end {
        let line = lines.get(index)?;
        if line.region == Region::Blank {
            index += 1;
            continue;
        }
        if line.region != Region::Quote {
            return None;
        }
        let text = parse_summary_callout(line.content)?;
        if !callout_has_no_body(lines, index, body_range.end) {
            return None;
        }
        return Some(SectionSummary {
            line: line.index + 1,
            text: text.to_string(),
        });
    }
    None
}

/// Canonical callout line written by extract/inline: lowercase type, one
/// space before the text.
pub(crate) fn canonical_callout(text: &str) -> String {
    format!("> [!summary] {text}")
}

fn missing_finding(line: usize) -> Finding {
    Finding::warning(
        "summary-missing",
        line,
        "prose note has no summary",
        "Add a one-line `summary:` to the frontmatter",
    )
}

fn long_finding(line: usize) -> Finding {
    Finding::warning(
        "summary-long",
        line,
        "summary is over 140 characters",
        "Tighten it to 140 characters or fewer",
    )
}

fn callout_has_no_body(
    lines: &[ClassifiedLine<'_>],
    index: usize,
    end: usize,
) -> bool {
    let next_index = index + 1;
    if next_index >= end {
        return true;
    }
    let Some(next) = lines.get(next_index) else {
        return true;
    };
    matches!(
        next.region,
        Region::Blank | Region::AtxHeading | Region::SetextUnderline
    )
}

fn parse_summary_callout(content: &str) -> Option<&str> {
    let spaces = content.bytes().take_while(|&byte| byte == b' ').count();
    if spaces > 3 {
        return None;
    }
    let rest = content[spaces..].strip_prefix('>')?;
    let rest = rest.strip_prefix(' ').unwrap_or(rest);
    let rest = rest.strip_prefix('[')?.strip_prefix('!')?;
    let close = rest.find(']')?;
    let type_part = &rest[..close];
    if type_part.contains('|') {
        return None;
    }
    if !type_part.eq_ignore_ascii_case("summary") {
        return None;
    }
    let after = &rest[close + 1..];
    if after.starts_with('+') || after.starts_with('-') {
        return None;
    }
    let text = after.trim();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_callout_is_lowercase_with_one_space() {
        assert_eq!(canonical_callout("Dek"), "> [!summary] Dek");
    }

    #[test]
    fn yaml_block_scalar_counts_as_multiline() {
        let summary = read_note_summary(
            "---\ntype: \"[[prose]]\"\nsummary: |\n  one\n  two\n---\n\n# Heading\n",
        );
        assert!(summary.is_multiline(), "{summary:?}");
        assert!(
            summary
                .raw
                .as_deref()
                .is_some_and(|raw| raw.contains("one")),
            "{summary:?}"
        );
    }
}
