//! The sections a merge can name in one note, for the menus that list them.
//!
//! A menu asks the resolvers that the merge itself uses, so a row never
//! promises a heading that the merge would miss, refuse, or create.

use std::path::Path;

use super::{
    super::{
        capture::{
            self, notebook_place, sections::find_bullet_section,
            sections::markdown_headings,
        },
        capture_drawers,
        capture_language::{
            notebook::{notebook_sections, NotebookSection},
            DrawerSelector,
        },
        capture_record::resolve_record_section,
    },
    containers::resolve_section_title,
    note_place::{
        holds_tasks, is_album, is_notebook, is_prose, note_label, route,
        section_refusal,
    },
    types::MergeError,
};

/// One note's sections, scanned once.
pub(crate) enum NoteSections<'a> {
    /// An area or project.
    Tasks(Vec<capture_drawers::Drawer>),
    Record {
        headings: Vec<NotebookSection>,
        label: String,
    },
    Notebook {
        contents: &'a str,
        route: String,
    },
    Prose {
        contents: &'a str,
        label: String,
    },
}

/// The section that a selector names.
pub(crate) struct NamedSection {
    pub(crate) title: String,
    /// `false` when a merge would create it.
    pub(crate) exists: bool,
}

impl<'a> NoteSections<'a> {
    /// Read the note at `path`. `album` holds the note that shares its name
    /// with the note's folder. `None` when the note takes no merge.
    pub(crate) fn read(
        path: &Path,
        contents: &'a str,
        album: Option<&str>,
    ) -> Option<Self> {
        if holds_tasks(contents) {
            let drawers = capture_drawers::project_h2_drawers(contents);
            Some(Self::Tasks(drawers))
        } else if is_album(contents) {
            None
        } else if album.is_some_and(is_album) {
            Some(Self::Record {
                headings: notebook_sections(contents),
                label: path.display().to_string(),
            })
        } else if is_notebook(contents) {
            Some(Self::Notebook {
                contents,
                route: route(path),
            })
        } else if is_prose(contents) {
            Some(Self::Prose {
                contents,
                label: note_label(path),
            })
        } else {
            None
        }
    }

    /// The section that a merge into `#selector` writes to, or why it
    /// refuses.
    pub(crate) fn find(
        &self,
        selector: &DrawerSelector,
    ) -> Result<NamedSection, MergeError> {
        let (title, exists) = match self {
            Self::Tasks(drawers) => {
                let section = resolve_section_title(drawers, selector)?;
                (section.title, section.existing.is_some())
            }
            Self::Record { headings, label } => {
                let section = resolve_record_section(
                    headings,
                    &selector.text,
                    selector.exact,
                    label,
                    "merge",
                )
                .map_err(|refusal| {
                    MergeError::new(refusal.code, refusal.message)
                })?;
                (section.title, section.line_index.is_some())
            }
            Self::Notebook { contents, route } => {
                let section = notebook_place::resolve_section(
                    contents,
                    route,
                    &selector.text,
                    selector.exact,
                )
                .map_err(section_refusal)?;
                (section.title, section.heading_line.is_some())
            }
            Self::Prose { contents, label } => {
                let section = find_bullet_section(
                    contents,
                    &selector.text,
                    selector.exact,
                    label,
                )
                .map_err(section_refusal)?;
                (section.title, section.body.is_some())
            }
        };
        Ok(NamedSection { title, exists })
    }

    /// A prose note's own title, an H1 that no menu offers as a section.
    pub(crate) fn note_title(&self) -> Option<String> {
        let Self::Prose { contents, .. } = self else {
            return None;
        };
        let lines = capture::line_spans(contents);
        let first = markdown_headings(&lines).into_iter().next()?;
        (first.level == 1).then(|| first.title.to_string())
    }
}
