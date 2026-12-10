//! Authored `-c FILE` outline grammar.
//!
//! One chapter per line; `# Title` starts a part; an optional
//! ` | p. 27` or ` | 18:48` locator. `-` reads stdin (the caller
//! supplies the text). Malformed lines refuse with the line number.

use crate::native::books::outline::{
    classify_role, display_title_for, is_closing_unit, is_part_container,
    BookOutline, ChapterRole, ClassifyHints, Length, Locator, OutlineEntry,
    OutlineSource,
};

/// Parse an authored outline. `Err` names the 1-based line number.
pub(crate) fn parse_authored(text: &str) -> Result<BookOutline, String> {
    let mut raw = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line_no = index + 1;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        raw.push(parse_line(line_no, trimmed)?);
    }
    if raw.is_empty() {
        return Ok(BookOutline::new(OutlineSource::Authored, Vec::new()));
    }
    let total = raw.len();
    let mut current_part = None;
    let mut entries = Vec::new();
    for (index, item) in raw.into_iter().enumerate() {
        let role = if item.is_part {
            ChapterRole::Part
        } else {
            classify_role(
                &item.title,
                ClassifyHints {
                    nested: false,
                    length_ms: None,
                    index,
                    total,
                },
            )
        };
        if role == ChapterRole::Part {
            current_part = Some(item.title.clone());
        }
        // A top-level closing unit ends the current flat part.
        if role == ChapterRole::Chapter && is_closing_unit(&item.title) {
            current_part = None;
        }
        let part = if role == ChapterRole::Chapter {
            current_part.clone()
        } else {
            None
        };
        // Audio locators are start offsets, not lengths: lengths
        // derive from consecutive starts below, like page spans.
        let length = None;
        let level = if role == ChapterRole::Part || part.is_none() {
            1
        } else {
            2
        };
        entries.push(OutlineEntry {
            block_id: None,
            display_title: display_title_for(&item.title),
            title: item.title,
            role,
            level,
            part,
            locator: item.locator,
            length,
        });
    }
    fill_authored_page_lengths(&mut entries);
    Ok(BookOutline::new(OutlineSource::Authored, entries))
}

struct AuthoredLine {
    title: String,
    is_part: bool,
    locator: Option<Locator>,
}

fn parse_line(line_no: usize, line: &str) -> Result<AuthoredLine, String> {
    let fail = |detail: String| -> Result<AuthoredLine, String> {
        Err(format!("authored outline: line {line_no}: {detail}"))
    };
    let (body, locator) = match line.split_once(" | ") {
        Some((body, loc)) => {
            let locator = parse_locator(loc.trim()).map_err(|detail| {
                format!("authored outline: line {line_no}: {detail}")
            })?;
            (body.trim(), Some(locator))
        }
        None => {
            if line.contains(" |") || line.contains("| ") {
                return fail(
                    "locator must use ` | ` (space, pipe, space)".to_string(),
                );
            }
            (line, None)
        }
    };
    if body.is_empty() {
        return fail("missing title".to_string());
    }
    let (is_part, title) = if let Some(rest) = body.strip_prefix('#') {
        let title = rest.trim();
        if title.is_empty() {
            return fail("missing part title".to_string());
        }
        (true, title.to_string())
    } else {
        (false, body.to_string())
    };
    let is_part = is_part || is_part_container(&title, false, None);
    Ok(AuthoredLine {
        title,
        is_part,
        locator,
    })
}

fn parse_locator(raw: &str) -> Result<Locator, String> {
    if let Some(page) = parse_page(raw) {
        return Ok(Locator::PdfPage { value: page });
    }
    if let Some(ms) = parse_timestamp(raw) {
        return Ok(Locator::AudioMs { value: ms });
    }
    Err(format!("unrecognized locator `{raw}`"))
}

fn parse_page(raw: &str) -> Option<u32> {
    let folded = raw.trim().to_ascii_lowercase();
    let rest = folded
        .strip_prefix("p.")
        .or_else(|| folded.strip_prefix("p "))
        .or_else(|| folded.strip_prefix("page "))
        .unwrap_or(&folded);
    let rest = rest.trim().trim_start_matches('.');
    rest.parse().ok().filter(|page| *page > 0)
}

fn parse_timestamp(raw: &str) -> Option<u64> {
    let parts: Vec<&str> = raw.split(':').collect();
    let numbers: Option<Vec<u64>> =
        parts.iter().map(|part| part.parse().ok()).collect();
    let numbers = numbers?;
    match numbers.as_slice() {
        [minutes, seconds] if *seconds < 60 => {
            Some((*minutes * 60 + *seconds) * 1000)
        }
        [hours, minutes, seconds] if *minutes < 60 && *seconds < 60 => {
            Some((*hours * 3600 + *minutes * 60 + *seconds) * 1000)
        }
        _ => None,
    }
}

fn fill_authored_page_lengths(entries: &mut [OutlineEntry]) {
    let pages: Vec<Option<u32>> = entries
        .iter()
        .map(|entry| match entry.locator {
            Some(Locator::PdfPage { value }) => Some(value),
            _ => None,
        })
        .collect();
    for index in 0..entries.len() {
        let Some(start) = pages[index] else {
            continue;
        };
        let next = pages[index + 1..].iter().copied().flatten().next();
        if let Some(end) = next {
            let span = end.saturating_sub(start);
            if span > 0 {
                entries[index].length = Some(Length::Pages { value: span });
            }
        }
    }
    fill_authored_audio_lengths(entries);
}

fn fill_authored_audio_lengths(entries: &mut [OutlineEntry]) {
    let starts: Vec<Option<u64>> = entries
        .iter()
        .map(|entry| match entry.locator {
            Some(Locator::AudioMs { value }) => Some(value),
            _ => None,
        })
        .collect();
    for index in 0..entries.len() {
        let Some(start) = starts[index] else {
            continue;
        };
        let next = starts[index + 1..].iter().copied().flatten().next();
        if let Some(end) = next
            && end > start
        {
            let span = end.saturating_sub(start);
            if span >= 60_000 {
                entries[index].length = Some(Length::Minutes {
                    value: crate::native::books::outline::minutes_from_ms(span),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_parts_pages_and_timestamps() {
        let text = "\
# Part I: Choosing to Choose
Introduction: In the Long Run, We're All Dead | 18:48
1. The Limit-Embracing Life | p. 27
2. The Efficiency Trap | p. 51
";
        let outline = parse_authored(text).expect("parse");
        assert_eq!(outline.source, OutlineSource::Authored);
        assert_eq!(outline.entries[0].role, ChapterRole::Part);
        assert_eq!(outline.entries[0].title, "Part I: Choosing to Choose");
        assert_eq!(outline.entries[1].block_id.as_deref(), Some("ch-intro"));
        assert_eq!(
            outline.entries[1].locator,
            Some(Locator::AudioMs {
                value: (18 * 60 + 48) * 1000
            })
        );
        assert_eq!(outline.entries[2].block_id.as_deref(), Some("ch-01"));
        assert_eq!(
            outline.entries[2].locator,
            Some(Locator::PdfPage { value: 27 })
        );
        assert_eq!(
            outline.entries[2].length,
            Some(Length::Pages { value: 24 })
        );
        assert_eq!(
            outline.entries[2].part.as_deref(),
            Some("Part I: Choosing to Choose")
        );
    }

    #[test]
    fn audio_lengths_derive_from_consecutive_starts() {
        let outline = parse_authored(
            "Intro | 00:00\nChapter One | 10:00\nChapter Two | 25:00\n",
        )
        .expect("parse");
        assert_eq!(
            outline.entries[0].locator,
            Some(Locator::AudioMs { value: 0 })
        );
        assert_eq!(
            outline.entries[0].length,
            Some(Length::Minutes { value: 10 })
        );
        assert_eq!(
            outline.entries[1].length,
            Some(Length::Minutes { value: 15 })
        );
        // The last timed chapter gets no length but keeps its locator.
        assert_eq!(
            outline.entries[2].locator,
            Some(Locator::AudioMs {
                value: 25 * 60 * 1000
            })
        );
        assert_eq!(outline.entries[2].length, None);
    }

    #[test]
    fn audio_lengths_ignore_non_monotonic_offsets() {
        let outline =
            parse_authored("One | 10:00\nTwo | 05:00\nThree | 20:00\n")
                .expect("parse");
        assert_eq!(outline.entries[0].length, None);
        assert_eq!(
            outline.entries[1].length,
            Some(Length::Minutes { value: 15 })
        );
        assert_eq!(outline.entries[2].length, None);
    }

    #[test]
    fn malformed_line_names_the_line_number() {
        let error = parse_authored("1. Fine\nnope | xyz\n").unwrap_err();
        assert!(error.starts_with("authored outline: line 2:"), "{error}");
        assert!(error.contains("unrecognized locator"), "{error}");
    }

    #[test]
    fn empty_part_heading_refuses() {
        let error = parse_authored("#   \n").unwrap_err();
        assert!(error.contains("line 1"), "{error}");
        assert!(error.contains("missing part title"), "{error}");
    }

    #[test]
    fn three_numbered_chapters_are_confident() {
        let outline =
            parse_authored("1. One\n2. Two\n3. Three\n").expect("parse");
        assert!(outline.confident);
        assert_eq!(outline.story_count(), 3);
    }

    #[test]
    fn closing_units_end_the_flat_part() {
        let outline = parse_authored(
            "# Part II\n1. One\nAfterword: Beyond Hope\nAppendix\n2. Two\n",
        )
        .expect("parse");
        let one = outline
            .entries
            .iter()
            .find(|entry| entry.title == "1. One")
            .expect("chapter one");
        assert_eq!(one.part.as_deref(), Some("Part II"));
        for title in ["Afterword: Beyond Hope", "Appendix", "2. Two"] {
            let entry = outline
                .entries
                .iter()
                .find(|entry| entry.title == title)
                .expect(title);
            assert_eq!(entry.part, None, "{title} ends the part");
            assert_eq!(entry.level, 1, "{title} is top level");
        }
    }

    #[test]
    fn two_unnumbered_chapters_are_confident_under_honor() {
        let outline =
            parse_authored("Introduction\nThe Problem\n").expect("parse");
        assert!(outline.confident);
        assert_eq!(outline.story_count(), 2);
    }
}
