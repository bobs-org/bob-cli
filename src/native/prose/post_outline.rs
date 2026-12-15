//! The headings of one prose note, read for album section alignment.
//!
//! Pure: text in, headings out. An album bound to a prose note compares its
//! section choices with these, and nothing here ever writes the note.

use std::path::Path;

use super::{
    marker, outline, scan,
    section_model::{self, HostKind},
};

/// One authored heading, exactly as it reads in the note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PostHeading {
    /// 1-based physical line.
    pub(crate) line: usize,
    /// Markdown level: 1 for `#`, 2 for `##`, and so on.
    pub(crate) level: usize,
    /// Heading text with its section number and inline markup.
    pub(crate) text: String,
    /// The one-line `[!summary]` callout under the heading, if any.
    pub(crate) summary: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PostOutline {
    /// The frontmatter `title`, when the note has one.
    pub(crate) title: Option<String>,
    /// 1-based line where the unheaded opening starts.
    pub(crate) opening_line: usize,
    /// Every heading in document order.
    pub(crate) headings: Vec<PostHeading>,
    /// 1-based line just past the last one: where a heading added at the
    /// end of the note would go.
    pub(crate) end_line: usize,
}

pub(crate) fn post_outline(text: &str) -> PostOutline {
    let document = scan::classify(text);
    PostOutline {
        title: marker::parse_options(text).title,
        opening_line: outline::first_body_line(&document.lines),
        headings: section_model::heading_lines(&document)
            .into_iter()
            .map(|heading| PostHeading {
                line: heading.line,
                level: heading.level,
                text: heading.title,
                summary: heading.summary,
            })
            .collect(),
        end_line: document.lines.len() + 1,
    }
}

/// Whether these bytes (the frontmatter alone is enough) are a prose note:
/// `[[prose]]` or legacy `[[article]]`, with no second type.
pub(crate) fn is_prose_note(path: &Path, text: &str) -> bool {
    matches!(
        section_model::classify_host(path, text),
        Ok(HostKind::Prose)
    )
}

#[cfg(test)]
mod tests {
    use super::{is_prose_note, post_outline};
    use std::path::Path;

    #[test]
    fn outline_keeps_numbers_and_skips_fenced_headings() {
        let outline = post_outline(
            "---\ntype: \"[[prose]]\"\ntitle: My Post\n---\n\nOpening.\n\n## 1. What *is* it?\n\n```md\n## Not a heading\n```\n\nLast Part\n---------\n",
        );
        assert_eq!(outline.title.as_deref(), Some("My Post"));
        assert_eq!(outline.opening_line, 6);
        assert_eq!(outline.end_line, 16);
        let headings = outline
            .headings
            .iter()
            .map(|heading| (heading.line, heading.level, heading.text.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            headings,
            [(8, 2, "1. What *is* it?"), (14, 2, "Last Part")]
        );
    }

    #[test]
    fn outline_reads_each_heading_summary_before_its_subsections() {
        let outline = post_outline(
            "---\ntype: \"[[prose]]\"\n---\n\n# Top\n\n> [!summary] The whole thing.\n\n### Deep\n> [!summary] Only here.\n\n## Bare\n\nText.\n\n> [!summary] Too late.\n",
        );
        let summaries = outline
            .headings
            .iter()
            .map(|heading| {
                (heading.level, heading.summary.as_deref().unwrap_or("-"))
            })
            .collect::<Vec<_>>();
        assert_eq!(
            summaries,
            [(1, "The whole thing."), (3, "Only here."), (2, "-")]
        );
    }

    #[test]
    fn prose_identity_accepts_article_and_refuses_a_second_type() {
        let note = |types: &str| format!("---\ntype: {types}\n---\n");
        let path = Path::new("post.md");
        assert!(is_prose_note(path, &note("\"[[prose]]\"")));
        assert!(is_prose_note(path, &note("\"[[article]]\"")));
        assert!(!is_prose_note(path, &note("\"[[area]]\"")));
        assert!(!is_prose_note(
            path,
            &note("[\"[[project]]\", \"[[prose]]\"]")
        ));
        assert!(!is_prose_note(path, "No frontmatter.\n"));
    }
}
