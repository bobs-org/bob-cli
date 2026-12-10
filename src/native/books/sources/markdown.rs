//! Markdown heading outline used as the no-render preview and fallback for
//! Markdown and vault-note book sources.

use crate::native::markdown as markdown_syntax;

use super::super::outline::{
    classify_role, clean_title, display_title_for, is_closing_unit,
    is_part_container, is_unnumbered_unit, parse_chapter_number, BookOutline,
    ChapterRole, ClassifyHints, OutlineEntry, OutlineSource,
};

/// Parse Markdown headings with the same confidence rules as a rendered PDF
/// outline. Frontmatter, fenced code, and comments do not contribute headings.
pub(crate) fn from_markdown(text: &str) -> BookOutline {
    let lines = text.lines().collect::<Vec<_>>();
    let hidden = markdown_syntax::non_content_line_indexes(&lines);
    let mut headings = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if hidden.contains(&index) {
            continue;
        }
        if let Some((level, title)) = markdown_syntax::atx_heading(line) {
            if let Some(title) = clean_title(title) {
                headings.push(Heading { level, title });
            }
            continue;
        }
        if index == 0 || hidden.contains(&(index - 1)) {
            continue;
        }
        let Some(level) = markdown_syntax::setext_underline(line) else {
            continue;
        };
        let previous = lines[index - 1].trim();
        if previous.is_empty()
            || markdown_syntax::atx_heading(previous).is_some()
            || markdown_syntax::setext_underline(previous).is_some()
        {
            continue;
        }
        if let Some(title) = clean_title(previous) {
            headings.push(Heading { level, title });
        }
    }

    // A leading H1 above deeper headings is usually the book's title, not a
    // chapter. Keep it when its own wording identifies a part or a numbered /
    // conventional unnumbered opening unit.
    if let Some(first) = headings.first()
        && first.level == 1
        && headings
            .iter()
            .skip(1)
            .any(|heading| heading.level > first.level)
        && !is_part_container(&first.title, false, None)
        && parse_chapter_number(&first.title).is_none()
        && !is_unnumbered_unit(&first.title.to_ascii_lowercase())
    {
        headings.remove(0);
    }

    let Some(root_level) = headings.first().map(|heading| heading.level) else {
        return BookOutline::new(OutlineSource::PdfOutline, Vec::new());
    };
    let mut selected = Vec::new();
    for (index, heading) in headings.iter().enumerate() {
        if heading.level != root_level {
            continue;
        }
        let part = is_part_container(&heading.title, false, None);
        selected.push(Selected {
            title: heading.title.clone(),
            level: 1,
            nested: part,
        });
        if !part {
            continue;
        }
        for child in headings.iter().skip(index + 1) {
            if child.level <= root_level {
                break;
            }
            if child.level == root_level + 1 {
                selected.push(Selected {
                    title: child.title.clone(),
                    level: 2,
                    nested: false,
                });
            }
        }
    }

    let total = selected.len();
    let mut current_part = None;
    let mut entries = Vec::with_capacity(selected.len());
    for (index, item) in selected.into_iter().enumerate() {
        let role = classify_role(
            &item.title,
            ClassifyHints {
                nested: item.nested,
                length_ms: None,
                index,
                total,
            },
        );
        if role == ChapterRole::Part {
            current_part = Some(item.title.clone());
        }
        let closing = role == ChapterRole::Chapter
            && !item.nested
            && item.level <= 1
            && is_closing_unit(&item.title);
        if closing {
            current_part = None;
        }
        let part = (role == ChapterRole::Chapter && !closing)
            .then(|| current_part.clone())
            .flatten();
        entries.push(OutlineEntry {
            block_id: None,
            display_title: display_title_for(&item.title),
            title: item.title,
            role,
            level: if closing { 1 } else { item.level },
            part,
            locator: None,
            length: None,
        });
    }
    BookOutline::new(OutlineSource::PdfOutline, entries)
}

#[derive(Debug)]
struct Heading {
    level: usize,
    title: String,
}

#[derive(Debug)]
struct Selected {
    title: String,
    level: u8,
    nested: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_title_frontmatter_fences_and_comments() {
        let outline = from_markdown(
            "---\ntitle: Four Thousand Weeks\n---\n\
             # Four Thousand Weeks\n\
             ## 1. The Limit-Embracing Life\n\
             ```md\n# 2. Example\n```\n\
             <!--\n# 3. Commented chapter\n-->\n\
             ## 2. The Efficiency Trap\n\
             ## 3. The End of Time\n",
        );
        assert!(outline.confident);
        assert_eq!(outline.story_count(), 3);
        assert_eq!(outline.entries[0].title, "1. The Limit-Embracing Life");
    }

    #[test]
    fn selects_chapter_children_under_markdown_parts() {
        let outline = from_markdown(
            "# Part I: Choosing to Choose\n\
             ## Introduction: In the Long Run, We're All Dead\n\
             ### section details are ignored\n\
             # Part II: Beyond Control\n\
             ## 1. Another Chapter\n",
        );
        assert_eq!(outline.entries.len(), 4);
        assert_eq!(outline.entries[0].role, ChapterRole::Part);
        assert_eq!(outline.entries[1].role, ChapterRole::Chapter);
        assert_eq!(
            outline.entries[1].part.as_deref(),
            Some("Part I: Choosing to Choose")
        );
        assert_eq!(outline.entries[3].title, "1. Another Chapter");
    }

    #[test]
    fn nested_closing_unit_keeps_its_part() {
        let outline = from_markdown("# Part I\n## 1. One\n## Conclusion\n");
        let conclusion = outline
            .entries
            .iter()
            .find(|entry| entry.title == "Conclusion")
            .expect("conclusion");
        // A unit truly nested under a part keeps its part.
        assert_eq!(conclusion.part.as_deref(), Some("Part I"));
    }

    #[test]
    fn ordinary_markdown_headings_remain_a_low_confidence_candidate() {
        let outline = from_markdown("# An essay\n\n## Context\n## Details\n");
        assert!(!outline.confident);
        assert_eq!(outline.story_count(), 2);
    }
}
