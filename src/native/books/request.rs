//! Typed inputs and source selection for a book birth.

use serde::{Deserialize, Serialize};

use super::{
    outline::{BookOutline, OutlineSource, OUTLINE_CAP},
    sources::authored::parse_authored,
};

/// A parsed, durable choice for a book birth. Authored content is stored as
/// entries so queued intake never depends on the original file or stdin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "outline", rename_all = "snake_case")]
pub(crate) enum BookBirthRequest {
    Automatic,
    Authored(BookOutline),
    WholeBook,
}

impl BookBirthRequest {
    /// Parsed from `-c/--chapters` in the CLI phase; execute consumes the
    /// resulting [`Self::Authored`] value from pending intent. An authored
    /// outline always wins: 1-40 story chapters birth, while an empty or
    /// parts-only file (0 chapters) or an over-cap file (>40) refuses.
    pub(crate) fn authored(text: &str) -> Result<Self, String> {
        let outline = parse_authored(text)?;
        check_authored_count(&outline)?;
        Ok(Self::Authored(outline))
    }

    /// Reject malformed serialized intent instead of silently replacing it
    /// with automatic source selection.
    pub(crate) fn validate(&self) -> Result<(), String> {
        let Self::Authored(outline) = self else {
            return Ok(());
        };
        if outline.source != OutlineSource::Authored {
            return Err(
                "pending authored book outline has a non-authored source"
                    .to_string(),
            );
        }
        check_authored_count(outline)?;
        let rebuilt =
            BookOutline::new(OutlineSource::Authored, outline.entries.clone());
        if rebuilt != *outline {
            return Err(
                "pending authored book outline has invalid chapter IDs or confidence"
                    .to_string(),
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BookSourceKind {
    Audible,
    Pdf,
    Markdown,
    Other,
}

/// Prefer a confident rendered-PDF outline, then a confident Markdown
/// heading outline. Keep an available low-confidence candidate for previews
/// when neither source clears the threshold.
pub(crate) fn pdf_or_markdown_candidate<'a>(
    pdf: Option<&'a BookOutline>,
    markdown: Option<&'a BookOutline>,
) -> (BookSourceKind, Option<&'a BookOutline>) {
    if pdf.is_some_and(|outline| outline.confident) {
        return (BookSourceKind::Pdf, pdf);
    }
    if markdown.is_some_and(|outline| outline.confident) {
        return (BookSourceKind::Markdown, markdown);
    }
    if let Some(pdf) = pdf {
        return (BookSourceKind::Pdf, Some(pdf));
    }
    if let Some(markdown) = markdown {
        return (BookSourceKind::Markdown, Some(markdown));
    }
    (BookSourceKind::Pdf, None)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BookBirthSelection {
    WholeBook,
    Outline(BookOutline),
    NoSource,
}

impl BookBirthSelection {
    /// Outline for a preview or diagnostic. This retains a low-confidence
    /// candidate so the operator can see why it did not become task input.
    pub(crate) fn preview_outline(&self) -> Option<&BookOutline> {
        match self {
            Self::Outline(outline) => Some(outline),
            Self::WholeBook | Self::NoSource => None,
        }
    }

    /// Effective outline persisted for a normal book birth. A missing source
    /// is represented explicitly, and low-confidence candidates keep source
    /// provenance but do not retain task addresses.
    pub(crate) fn effective_outline(&self) -> Option<BookOutline> {
        match self {
            Self::WholeBook => None,
            Self::NoSource => {
                Some(BookOutline::new(OutlineSource::None, Vec::new()))
            }
            Self::Outline(outline) if !outline.confident => {
                Some(BookOutline::new(outline.source, Vec::new()))
            }
            Self::Outline(outline) => Some(outline.clone()),
        }
    }
}

/// Refuse an authored outline with zero story chapters (empty or
/// parts-only) or more than `OUTLINE_CAP`: `-c` always wins, so there is
/// no silent zero-chapter birth.
fn check_authored_count(outline: &BookOutline) -> Result<(), String> {
    let count = outline.story_count();
    if count == 0 {
        return Err(format!(
            "authored outline has 0 story chapters; -c needs 1-{} chapters (parts-only outlines never birth chapters)",
            OUTLINE_CAP
        ));
    }
    if count > OUTLINE_CAP {
        return Err(format!(
            "authored outline has {count} story chapters; -c needs 1-{} chapters",
            OUTLINE_CAP
        ));
    }
    Ok(())
}

/// Select one source without I/O. Automatic selection is deliberately
/// constrained by the route kind: Audible metadata is never inferred from a
/// dossier PDF, and PDF outlines are never used for Audible routes.
pub(crate) fn select_source(
    request: &BookBirthRequest,
    kind: BookSourceKind,
    audible: Option<&BookOutline>,
    pdf: Option<&BookOutline>,
) -> Result<BookBirthSelection, String> {
    request.validate()?;
    match request {
        BookBirthRequest::WholeBook => Ok(BookBirthSelection::WholeBook),
        BookBirthRequest::Authored(outline) => {
            Ok(BookBirthSelection::Outline(outline.clone()))
        }
        BookBirthRequest::Automatic => {
            let candidate = match kind {
                BookSourceKind::Audible => audible,
                BookSourceKind::Pdf | BookSourceKind::Markdown => pdf,
                BookSourceKind::Other => None,
            };
            if let Some(candidate) = candidate {
                let expected = match kind {
                    BookSourceKind::Audible => OutlineSource::Audible,
                    BookSourceKind::Pdf | BookSourceKind::Markdown => {
                        OutlineSource::PdfOutline
                    }
                    BookSourceKind::Other => unreachable!(
                        "other source kinds cannot select an automatic outline"
                    ),
                };
                if candidate.source != expected {
                    return Err(format!(
                        "automatic {kind:?} source returned {:?} outline",
                        candidate.source
                    ));
                }
                Ok(BookBirthSelection::Outline(candidate.clone()))
            } else {
                Ok(BookBirthSelection::NoSource)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::books::outline::{ChapterRole, OutlineEntry};

    fn candidate(source: OutlineSource, count: usize) -> BookOutline {
        let entries = (1..=count)
            .map(|index| {
                let title = format!("Chapter {index}");
                OutlineEntry {
                    block_id: None,
                    display_title: title.clone(),
                    title,
                    role: ChapterRole::Chapter,
                    level: 1,
                    part: None,
                    locator: None,
                    length: None,
                }
            })
            .collect();
        BookOutline::new(source, entries)
    }

    #[test]
    fn automatic_selection_uses_only_the_matching_route_source() {
        let audible = candidate(OutlineSource::Audible, 1);
        let pdf = candidate(OutlineSource::PdfOutline, 3);
        let automatic = BookBirthRequest::Automatic;
        assert_eq!(
            select_source(
                &automatic,
                BookSourceKind::Audible,
                Some(&audible),
                Some(&pdf),
            )
            .expect("Audible source"),
            BookBirthSelection::Outline(audible.clone())
        );
        assert_eq!(
            select_source(
                &automatic,
                BookSourceKind::Pdf,
                Some(&audible),
                Some(&pdf),
            )
            .expect("PDF source"),
            BookBirthSelection::Outline(pdf)
        );
        let markdown = candidate(OutlineSource::PdfOutline, 3);
        assert_eq!(
            select_source(
                &automatic,
                BookSourceKind::Markdown,
                None,
                Some(&markdown),
            )
            .expect("Markdown source"),
            BookBirthSelection::Outline(markdown)
        );
        assert_eq!(
            select_source(
                &automatic,
                BookSourceKind::Other,
                Some(&audible),
                Some(&candidate(OutlineSource::PdfOutline, 3)),
            )
            .expect("no automatic source"),
            BookBirthSelection::NoSource
        );
        assert_eq!(
            select_source(
                &automatic,
                BookSourceKind::Audible,
                None,
                Some(&candidate(OutlineSource::PdfOutline, 3)),
            )
            .expect("Audible route must not use dossier PDF headings"),
            BookBirthSelection::NoSource
        );
    }

    #[test]
    fn confident_pdf_outline_precedes_markdown_fallback() {
        let pdf = candidate(OutlineSource::PdfOutline, 3);
        let markdown = candidate(OutlineSource::PdfOutline, 5);
        let (kind, outline) =
            pdf_or_markdown_candidate(Some(&pdf), Some(&markdown));
        assert_eq!(kind, BookSourceKind::Pdf);
        assert_eq!(outline, Some(&pdf));

        let weak_pdf = candidate(OutlineSource::PdfOutline, 2);
        let (kind, outline) =
            pdf_or_markdown_candidate(Some(&weak_pdf), Some(&markdown));
        assert_eq!(kind, BookSourceKind::Markdown);
        assert_eq!(outline, Some(&markdown));
    }

    #[test]
    fn authored_and_whole_book_choices_override_automatic_sources() {
        let authored =
            BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3")
                .expect("authored outline");
        let audible = candidate(OutlineSource::Audible, 5);
        assert!(matches!(
            select_source(
                &authored,
                BookSourceKind::Audible,
                Some(&audible),
                None,
            )
            .expect("authored selection"),
            BookBirthSelection::Outline(outline)
                if outline.source == OutlineSource::Authored
        ));
        assert_eq!(
            select_source(
                &BookBirthRequest::WholeBook,
                BookSourceKind::Audible,
                Some(&audible),
                None,
            )
            .expect("whole book"),
            BookBirthSelection::WholeBook
        );
    }

    #[test]
    fn malformed_authored_request_keeps_parser_line_number() {
        let error =
            BookBirthRequest::authored("Chapter 1\nBad chapter | unknown")
                .expect_err("invalid locator");
        assert!(error.contains("line 2"), "{error}");
    }

    #[test]
    fn two_unnumbered_authored_chapters_birth_under_honor() {
        let request = BookBirthRequest::authored("Introduction\nThe Problem\n")
            .expect("honor births two unnumbered chapters");
        let BookBirthRequest::Authored(outline) = &request else {
            panic!("expected authored request");
        };
        assert!(outline.confident);
        assert_eq!(outline.story_count(), 2);
        request.validate().expect("stored honor intent validates");
    }

    #[test]
    fn empty_and_over_cap_authored_outlines_refuse() {
        let empty = BookBirthRequest::authored("# Part Only\n")
            .expect_err("parts-only authored outline must refuse");
        assert!(empty.contains('0'), "{empty}");
        let many = (1..=41)
            .map(|n| format!("Chapter {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let over = BookBirthRequest::authored(&many)
            .expect_err("over-cap authored outline must refuse");
        assert!(over.contains("41"), "{over}");
    }

    #[test]
    fn low_confidence_selection_has_no_effective_task_entries() {
        let over_cap = candidate(OutlineSource::PdfOutline, 41);
        assert!(!over_cap.confident);
        let selected = BookBirthSelection::Outline(over_cap.clone());
        assert_eq!(selected.preview_outline(), Some(&over_cap));
        let effective =
            selected.effective_outline().expect("effective outline");
        assert!(effective.entries.is_empty());
        assert_eq!(effective.source, OutlineSource::PdfOutline);
        assert!(!effective.confident);
        let no_source = BookBirthSelection::NoSource
            .effective_outline()
            .expect("empty outline");
        assert_eq!(no_source.source, OutlineSource::None);
        assert!(no_source.entries.is_empty());
    }
}
