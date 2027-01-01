//! Records, notebooks, and prose notes as merge destinations.
//!
//! These notes hold no tasks, so a merge writes where plain capture into the
//! same note writes, in the shape that capture uses. Area and project
//! sections keep the stricter resolver in [`super::containers`].

use std::{
    ops::Range,
    path::{Path, PathBuf},
};

use super::{
    super::{
        albums::{
            index::IndexState,
            parse_album_declaration,
            prose_binding::is_bound_in,
            registry::{resolve_declaration, RouteResolution},
            write::plan_album_write,
            AlbumIssueSeverity,
        },
        capture::{
            self,
            notebook_place::{self, NotebookSectionPlace},
            sections::{find_bullet_section, insert_bullets_in_section},
            CaptureError,
        },
        capture_language::{notebook::notebook_sections, DrawerSelector},
        capture_record::resolve_record_section,
        note_stamp::stamp_note_text,
        notebooks::scan::{derive_title, first_alias},
        pomodoro_homes::{HomeResolver, IndexedHomeSource},
        projects::{
            self, frontmatter_is_album, frontmatter_is_area,
            frontmatter_is_idea_note, frontmatter_is_notebook,
            frontmatter_is_project, frontmatter_is_prose,
            frontmatter_type_names,
        },
        records::{
            area::AreaLookup,
            render::{
                apply_record_update, RecordNoteInput, RecordUpdateRequest,
            },
            schema::RecordType,
            staged_record, FolderIndex, StemLookup,
        },
        task_move::VaultSnapshot,
        vault_links::{LinkResolution, NoteIndex},
        vault_root::is_vault_root_path,
    },
    refusals,
    types::{
        MergeContainer, MergeContext, MergeError, MergeNoteKind,
        MergeTargetDescriptor, PreparedContainer, PreparedContainerKind,
    },
};

/// The record section that receives notes when none is named.
const RECORD_NOTES: &str = "Notes";

/// One place in a note without tasks that a merge writes to.
#[derive(Debug, Clone)]
pub(super) struct NotePlace<'a> {
    pub(super) path: PathBuf,
    pub(super) contents: &'a str,
    /// The note's display title, with its emoji as pickers show it.
    pub(super) title: String,
    pub(super) spot: NoteSpot,
    /// The lines that hold the place's notes; `None` when the merge creates
    /// its section.
    pub(super) body: Option<Range<usize>>,
    shape: NoteShape,
}

/// Which part of the note takes the merge.
#[derive(Debug, Clone)]
pub(super) enum NoteSpot {
    /// A section as the note has it, or as the merge creates it.
    Section(String),
    /// Above a notebook's first section.
    TopLevel,
    /// Beneath the notebook note on this line.
    Beneath {
        block_id: String,
        line: usize,
        indent: String,
    },
}

#[derive(Debug, Clone)]
enum NoteShape {
    Record {
        record_type: Box<RecordType>,
        album: PathBuf,
    },
    Notebook,
    Prose(DrawerSelector),
}

/// What a note address names, before any section is looked up.
enum NoteHome {
    /// An area or project. Its sections keep their own resolver.
    Tasks,
    Record {
        path: PathBuf,
        album: PathBuf,
    },
    Notebook(PathBuf),
    Prose(PathBuf),
}

/// Where a merge into a record, notebook, or prose note writes. `None` for a
/// task, a drawer, or an area or project section.
///
/// The first run and its retry both come through here, so they always agree
/// on the note and its heading.
pub(super) fn note_place<'a>(
    snapshot: &'a VaultSnapshot,
    target: &MergeContainer,
    context: &MergeContext<'_>,
) -> Result<Option<NotePlace<'a>>, MergeError> {
    let (address, selector) = match target {
        MergeContainer::Task(_) | MergeContainer::Drawer(..) => {
            return Ok(None);
        }
        MergeContainer::Section { note, selector } => {
            (note.as_str(), Some(selector.clone()))
        }
        MergeContainer::Note { note } => (note.as_str(), None),
        MergeContainer::NoteBullet(parent) => {
            let home = note_home(snapshot, context.note_index, &parent.note)?;
            let NoteHome::Notebook(path) = home else {
                return Err(MergeError::new(
                    "notebook_parent_not_found",
                    format!("{} is not a notebook", parent.note),
                ));
            };
            return beneath_note(snapshot, path, &parent.block_id).map(Some);
        }
    };
    let (note, fragment) = split_address(address);
    let home = note_home(snapshot, context.note_index, note)?;
    if selector.is_none() {
        if matches!(home, NoteHome::Tasks) {
            return Err(MergeError::new(
                "merge_into_note_without_section",
                "a note holds tasks; use `bob task move -t dev`, or name a section with -s",
            ));
        }
        if let Some(fragment) = fragment {
            return Err(MergeError::new(
                "merge_into_note_without_section",
                format!(
                    "name the section on its own: -i {note} -s '{fragment}'"
                ),
            ));
        }
    }
    if let Some(selector) = &selector
        && !matches!(home, NoteHome::Tasks)
        && (selector.text.trim().is_empty()
            || selector.text.contains(['\n', '\r']))
    {
        return Err(MergeError::new(
            "merge_section_reserved",
            "section title must be a nonempty single line",
        ));
    }
    match home {
        NoteHome::Tasks => Ok(None),
        NoteHome::Record { path, album } => {
            record_place(snapshot, path, album, selector.as_ref()).map(Some)
        }
        NoteHome::Notebook(path) => {
            notebook_place(snapshot, path, selector.as_ref()).map(Some)
        }
        NoteHome::Prose(path) => {
            prose_place(snapshot, path, selector).map(Some)
        }
    }
}

/// Read `note:id` as the vault does. It names a task everywhere but in a
/// notebook, which holds none: there it names the note to file beneath.
pub(crate) fn settle_container(
    snapshot: &VaultSnapshot,
    note_index: &NoteIndex,
    target: MergeContainer,
) -> MergeContainer {
    let names_notebook = |note: &str| {
        matches!(
            note_index.resolve_detailed(None, note),
            LinkResolution::Found(path)
                if snapshot
                    .notes
                    .get(&path)
                    .is_some_and(|contents| is_notebook(contents))
        )
    };
    match target {
        MergeContainer::Task(locator) if names_notebook(&locator.note) => {
            MergeContainer::NoteBullet(locator)
        }
        target => target,
    }
}

/// The album folder of a record destination. An adapter with a vault reads
/// it for [`MergeContext::record_folder`], because the folder can hold
/// linked files that a planner's snapshot leaves out.
pub(crate) fn record_album_folder(
    snapshot: &VaultSnapshot,
    note_index: &NoteIndex,
    target: &MergeContainer,
) -> Option<String> {
    match target_home(snapshot, note_index, target)? {
        NoteHome::Record { album, .. } => Some(route(&album)),
        NoteHome::Tasks | NoteHome::Notebook(_) | NoteHome::Prose(_) => None,
    }
}

/// Whether `contents` is an area, a project, or an idea note. A bare
/// `> @note` moves tasks into one of those and merges them into any other
/// note. The move then refuses an idea note and names its owner.
pub(crate) fn note_holds_tasks(contents: &str) -> bool {
    holds_tasks(contents)
}

/// The lines of the place that `target` names in a record, notebook, or
/// prose note: its heading, or the note it is beneath, and all it holds.
/// `None` when `contents` has no such place, as before a merge creates it.
pub(crate) fn place_lines(
    contents: &str,
    target: &MergeTargetDescriptor,
) -> Option<Range<usize>> {
    let lines = capture::line_spans(contents);
    let headings = capture::sections::markdown_headings(&lines);
    let range = match (
        target.note_kind?,
        target.section.as_deref(),
        target.block_id.as_deref(),
    ) {
        (MergeNoteKind::Notebook, None, Some(parent)) => {
            let note = route(&target.path);
            let (line, _) =
                notebook_place::find_notebook_parent(contents, parent, &note)
                    .ok()?;
            notebook_place::note_block(contents, line)
        }
        (MergeNoteKind::Notebook, None, None) => {
            let region = notebook_place::note_region(contents, None);
            let title = headings
                .iter()
                .map(|heading| heading.line_index)
                .find(|line| region.contains(line));
            title.unwrap_or(region.start)..region.end
        }
        (MergeNoteKind::Prose, Some(section), _) => {
            let label = note_label(&target.path);
            let body = find_bullet_section(contents, section, true, &label)
                .ok()?
                .body?;
            body.start - 1..body.end
        }
        (_, Some(section), _) => {
            let heading = headings.iter().find(|heading| {
                heading.level == 2 && heading.title.trim() == section.trim()
            })?;
            let line = heading.line_index;
            line..record_section_body(contents, line).end
        }
        (_, None, _) => return None,
    };
    let blank = |line: &usize| {
        lines
            .get(*line)
            .is_none_or(|span| span.text.trim().is_empty())
    };
    let trailing = range.clone().rev().take_while(blank).count();
    (range.len() > trailing).then(|| range.start..range.end - trailing)
}

fn target_home(
    snapshot: &VaultSnapshot,
    note_index: &NoteIndex,
    target: &MergeContainer,
) -> Option<NoteHome> {
    let note = match target {
        MergeContainer::Section { note, .. }
        | MergeContainer::Note { note } => split_address(note).0,
        MergeContainer::NoteBullet(parent) => &parent.note,
        MergeContainer::Task(_) | MergeContainer::Drawer(..) => return None,
    };
    note_home(snapshot, note_index, note).ok()
}

impl NotePlace<'_> {
    pub(super) fn kind(&self) -> MergeNoteKind {
        match self.shape {
            NoteShape::Record { .. } => MergeNoteKind::Record,
            NoteShape::Notebook => MergeNoteKind::Notebook,
            NoteShape::Prose(_) => MergeNoteKind::Prose,
        }
    }

    /// The place's `target.kind` in reports.
    pub(super) fn target_kind(&self) -> &'static str {
        match self.spot {
            NoteSpot::Section(_) => "section",
            NoteSpot::TopLevel => "notebook",
            NoteSpot::Beneath { .. } => "note_bullet",
        }
    }

    pub(super) fn section(&self) -> Option<&str> {
        match &self.spot {
            NoteSpot::Section(title) => Some(title),
            NoteSpot::TopLevel | NoteSpot::Beneath { .. } => None,
        }
    }

    /// The ID of the note that this place is beneath.
    pub(super) fn parent_id(&self) -> Option<&str> {
        match &self.spot {
            NoteSpot::Beneath { block_id, .. } => Some(block_id),
            NoteSpot::Section(_) | NoteSpot::TopLevel => None,
        }
    }

    pub(super) fn container(&self) -> PreparedContainer {
        PreparedContainer {
            path: self.path.clone(),
            kind: match &self.spot {
                NoteSpot::Section(title) => PreparedContainerKind::Section {
                    title: title.clone(),
                    created: self.body.is_none(),
                },
                NoteSpot::TopLevel => PreparedContainerKind::Notebook,
                NoteSpot::Beneath { .. } => PreparedContainerKind::NoteBullet,
            },
            block_id: self.parent_id().map(str::to_string),
            title: self.section().map(str::to_string),
            // The place writes itself.
            insertion_offset: 0,
            empty_heading: false,
        }
    }

    /// The indent of the title bullet, one `unit` below the note it is
    /// beneath.
    pub(super) fn title_indent(&self, unit: &str) -> String {
        match &self.spot {
            NoteSpot::Beneath { indent, .. } => format!("{indent}{unit}"),
            NoteSpot::Section(_) | NoteSpot::TopLevel => String::new(),
        }
    }

    /// The indent of a note beneath the title bullet.
    pub(super) fn child_unit(&self) -> String {
        match self.shape {
            NoteShape::Record { .. } => "  ".to_string(),
            NoteShape::Notebook | NoteShape::Prose(_) => {
                let lines = capture::line_spans(self.contents);
                capture::dominant_indent_unit(&lines)
                    .unwrap_or("\t")
                    .to_string()
            }
        }
    }

    /// The title bullet: dated and signed where the album dates the record's
    /// own notes, stamped `[created::…]` where a notebook stamps its notes,
    /// and bare everywhere else.
    pub(super) fn bullet_line(
        &self,
        text: &str,
        context: &MergeContext<'_>,
    ) -> String {
        match (&self.shape, &self.spot) {
            (NoteShape::Record { record_type, .. }, _)
                if record_type.dated_notes && self.is_record_notes() =>
            {
                let text =
                    stamp_note_text(text, &context.stamp, context.signer);
                format!("- {text}")
            }
            (
                NoteShape::Notebook,
                NoteSpot::Section(_) | NoteSpot::TopLevel,
            ) => notebook_place::note_line(text, context.today),
            _ => format!("- {text}"),
        }
    }

    /// Write the finished bullets, one block for each source, and return the
    /// note.
    pub(super) fn write(
        &self,
        blocks: &[String],
        context: &MergeContext<'_>,
    ) -> Result<String, MergeError> {
        match &self.shape {
            NoteShape::Record { record_type, .. } => {
                let notes = blocks
                    .iter()
                    .map(|block| self.record_note(block))
                    .collect::<Vec<_>>();
                apply_record_update(&RecordUpdateRequest {
                    record_type,
                    original: self.contents,
                    fields: &[],
                    notes: &notes,
                    note_stamp: None,
                    today: context.today,
                })
                .map(|update| update.markdown)
                .map_err(|error| {
                    MergeError::new(
                        "merge_container_failed",
                        format!("{}: {}", self.path.display(), error.message),
                    )
                })
            }
            NoteShape::Notebook => {
                let rows = blocks
                    .iter()
                    .map(|block| block.trim_end().lines().map(str::to_string))
                    .map(Iterator::collect::<Vec<_>>);
                Ok(match &self.spot {
                    NoteSpot::Beneath { line, .. } => {
                        let rows = rows.flatten().collect::<Vec<_>>();
                        notebook_place::insert_sub_notes(
                            self.contents,
                            *line,
                            &rows,
                        )
                    }
                    NoteSpot::Section(_) | NoteSpot::TopLevel => {
                        notebook_place::insert_notes(
                            self.contents,
                            self.notebook_section().as_ref(),
                            &rows.collect::<Vec<_>>(),
                        )
                    }
                })
            }
            NoteShape::Prose(selector) => {
                let block = blocks
                    .iter()
                    .map(|block| block.replace("\r\n", "\n"))
                    .map(|block| block.trim_end().to_string())
                    .collect::<Vec<_>>()
                    .join("\n");
                insert_bullets_in_section(
                    self.contents,
                    &block,
                    &selector.text,
                    selector.exact,
                    &note_label(&self.path),
                )
                .map_err(section_refusal)
            }
        }
    }

    /// The album note with its records index rendered over `record`, as a
    /// plain record capture stages it. `None` when nothing changes.
    pub(super) fn album_index(
        &self,
        snapshot: &VaultSnapshot,
        record: &str,
        context: &MergeContext<'_>,
    ) -> Result<Option<(PathBuf, String)>, MergeError> {
        let NoteShape::Record { album, .. } = &self.shape else {
            return Ok(None);
        };
        let before = note_contents(snapshot, album)?;
        let declaration =
            parse_album_declaration(album, before).ok_or_else(|| {
                MergeError::new(
                    "merge_container_failed",
                    format!("{} is not an album", album.display()),
                )
            })?;
        let directory = Path::new(&declaration.stem);
        let overlays = snapshot
            .notes
            .iter()
            .filter(|(path, _)| path.parent() == Some(directory))
            .map(|(path, contents)| {
                let contents = if *path == self.path {
                    record
                } else {
                    contents.as_str()
                };
                (path.clone(), contents.to_string())
            })
            .collect::<Vec<_>>();
        let snapshot_folder;
        let folder = match context.record_folder {
            Some(folder) => folder,
            None => {
                snapshot_folder =
                    FolderIndex::from_notes(&declaration.stem, &snapshot.notes);
                &snapshot_folder
            }
        };
        let planned = plan_album_write(
            &declaration,
            before,
            folder,
            &overlays,
            is_bound_in(&snapshot.notes, context.note_index, &declaration),
            context.record_areas.map(AreaLookup::as_context),
        );
        if planned.state == IndexState::Damaged {
            return Err(MergeError::new(
                "merge_container_failed",
                planned.findings.first().map_or_else(
                    || format!("{}: records index is damaged", album.display()),
                    |finding| finding.message.clone(),
                ),
            ));
        }
        Ok(planned.edit.map(|edit| (album.clone(), edit.after)))
    }

    fn is_record_notes(&self) -> bool {
        self.section()
            .is_some_and(|title| title.trim() == RECORD_NOTES)
    }

    fn notebook_section(&self) -> Option<NotebookSectionPlace> {
        self.section().map(|title| NotebookSectionPlace {
            title: title.to_string(),
            // A section's notes start below its heading.
            heading_line: self.body.as_ref().map(|body| body.start - 1),
        })
    }

    fn record_note(&self, block: &str) -> RecordNoteInput {
        let mut lines = block.trim_end().lines();
        let head = lines.next().unwrap_or_default();
        let text = head.strip_prefix("- ").unwrap_or(head).to_string();
        let note = match self.section() {
            Some(title) if !self.is_record_notes() => {
                RecordNoteInput::section(title.to_string(), vec![text])
            }
            _ => RecordNoteInput::bullet(text),
        };
        note.with_nested(lines.map(str::to_string).collect())
    }
}

/// The zero-based line in `after` where each of `blocks` starts, given that
/// writing them into `before` was one insertion below the notes it followed.
/// The writers of these notes return only the text.
pub(super) fn landing_lines(
    before: &str,
    after: &str,
    blocks: &[String],
) -> Vec<Option<usize>> {
    let old = before.lines().collect::<Vec<_>>();
    let new = after.lines().collect::<Vec<_>>();
    // Matching from the top first puts the insertion after an equal bullet.
    let mut next = old
        .iter()
        .zip(&new)
        .take_while(|(old, new)| old == new)
        .count();
    blocks
        .iter()
        .map(|block| {
            let block = block.trim_end();
            let head = block.lines().next()?;
            let line =
                next + new[next..].iter().position(|line| *line == head)?;
            next = line + block.lines().count();
            Some(line)
        })
        .collect()
}

/// An address without its alias, split at the heading a pasted link names.
fn split_address(address: &str) -> (&str, Option<&str>) {
    let address = address
        .split_once('|')
        .map_or(address, |(note, _)| note)
        .trim();
    match address.split_once('#') {
        Some((note, fragment)) => {
            (note.trim(), Some(fragment).filter(|text| !text.is_empty()))
        }
        None => (address, None),
    }
}

fn note_home(
    snapshot: &VaultSnapshot,
    note_index: &NoteIndex,
    note: &str,
) -> Result<NoteHome, MergeError> {
    if let Some((album, stem)) = album_address(snapshot, note) {
        return record_home(snapshot, album, stem);
    }
    let index = note_index.with_additional(snapshot.notes.keys().cloned());
    let path = match index.resolve_detailed(None, note) {
        LinkResolution::Found(path) => path,
        LinkResolution::Ambiguous => {
            return Err(MergeError::new(
                "ambiguous_note",
                format!("`{note}` matches more than one note"),
            ));
        }
        LinkResolution::Missing => {
            return Err(MergeError::new(
                "task_not_found",
                format!("no note matches `{note}`"),
            ));
        }
    };
    let contents = note_contents(snapshot, &path)?;
    if holds_tasks(contents) {
        return Ok(NoteHome::Tasks);
    }
    if is_album(contents) {
        return Err(album_refusal(&route(&path)));
    }
    if let Some(album) = path.parent().and_then(|dir| album_note(snapshot, dir))
    {
        return Ok(NoteHome::Record { path, album });
    }
    if is_notebook(contents) {
        return Ok(NoteHome::Notebook(path));
    }
    if is_prose(contents) {
        return Ok(NoteHome::Prose(path));
    }
    Err(unsupported_note(snapshot, &index, &path, contents))
}

/// `album/stem` for an address whose folder belongs to an album. Such an
/// address names one record and nothing else, so a record that is missing is
/// never taken for a note of the same name elsewhere.
fn album_address<'n>(
    snapshot: &VaultSnapshot,
    note: &'n str,
) -> Option<(PathBuf, &'n str)> {
    let (folder, stem) = note.split_once('/')?;
    let album = album_note(snapshot, Path::new(&folder.to_ascii_lowercase()))?;
    let stem = stem.strip_suffix(".md").unwrap_or(stem);
    // A project can sit in any folder.
    let is_task_note = snapshot
        .notes
        .get(Path::new(&format!("{folder}/{stem}.md")))
        .is_some_and(|contents| holds_tasks(contents));
    (!is_task_note).then_some((album, stem))
}

fn record_home(
    snapshot: &VaultSnapshot,
    album: PathBuf,
    stem: &str,
) -> Result<NoteHome, MergeError> {
    let folder = route(&album);
    if stem.is_empty() {
        return Err(album_refusal(&folder));
    }
    if stem.starts_with('^') {
        return Err(MergeError::new(
            "merge_creates_no_record",
            refusals::NEW_RECORD,
        ));
    }
    if stem.contains('/') {
        return Err(MergeError::new(
            "merge_note_unsupported",
            refusals::track(&folder, stem),
        ));
    }
    let path = PathBuf::from(format!("{folder}/{stem}.md"));
    if snapshot.notes.contains_key(&path) {
        return Ok(NoteHome::Record { path, album });
    }
    let records = FolderIndex::from_notes(&folder, &snapshot.notes);
    match records.lookup_stem(stem) {
        StemLookup::Exact(record) => Ok(NoteHome::Record {
            path: record.relative_path.clone(),
            album,
        }),
        StemLookup::Ambiguous(matches) => Err(MergeError::new(
            "record_not_found",
            format!(
                "record stem {stem:?} is ambiguous: {}",
                matches
                    .iter()
                    .map(|record| record.relative_path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )),
        StemLookup::None => {
            let nearest = records
                .nearest_stems(stem)
                .iter()
                .map(|record| format!("`@{folder}/{}`", record.stem))
                .collect::<Vec<_>>();
            let hint = if nearest.is_empty() {
                String::new()
            } else {
                format!("; did you mean {}?", nearest.join(", "))
            };
            Err(MergeError::new(
                "record_not_found",
                format!("record `{stem}` does not exist in {folder}{hint}"),
            ))
        }
    }
}

fn record_place<'a>(
    snapshot: &'a VaultSnapshot,
    path: PathBuf,
    album: PathBuf,
    selector: Option<&DrawerSelector>,
) -> Result<NotePlace<'a>, MergeError> {
    let contents = note_contents(snapshot, &path)?;
    let declaration =
        parse_album_declaration(&album, note_contents(snapshot, &album)?)
            .ok_or_else(|| {
                MergeError::new(
                    "merge_container_failed",
                    format!("{} is not an album", album.display()),
                )
            })?;
    let emoji = declaration.emoji.clone();
    let record_type = match resolve_declaration(declaration) {
        RouteResolution::AlbumValid { record_type, .. } => {
            record_type.record_type
        }
        RouteResolution::AlbumInvalid { findings, .. } => {
            let reason = findings
                .iter()
                .find(|finding| finding.severity == AlbumIssueSeverity::Error)
                .map_or("it has no record schema", |finding| &finding.message);
            return Err(MergeError::new(
                "album_schema_invalid",
                format!(
                    "{} cannot take records yet: {reason}",
                    album.display()
                ),
            ));
        }
        RouteResolution::Unclaimed { .. }
        | RouteResolution::DiscoveryIncomplete { .. } => {
            unreachable!("one parsed album is valid or invalid")
        }
    };
    let headings = notebook_sections(contents);
    let place = match selector {
        None => None,
        Some(selector) => Some(
            resolve_record_section(
                &headings,
                &selector.text,
                selector.exact,
                &path.display().to_string(),
                "merge",
            )
            .map_err(|refusal| {
                MergeError::new(refusal.code, refusal.message)
            })?,
        ),
    };
    // Naming `Notes` is the same as naming no section.
    let (section, line_index) = match place {
        Some(place) if place.title.trim() != RECORD_NOTES => {
            (place.title, place.line_index)
        }
        _ => (
            RECORD_NOTES.to_string(),
            headings
                .iter()
                .find(|heading| heading.title.trim() == RECORD_NOTES)
                .map(|heading| heading.line_index),
        ),
    };
    let title = staged_record(path.clone(), stem(&path), contents)
        .title
        .unwrap_or_else(|| stem(&path));
    Ok(NotePlace {
        contents,
        title: match emoji {
            Some(emoji) => format!("{emoji} {title}"),
            None => title,
        },
        spot: NoteSpot::Section(section),
        body: line_index.map(|line| record_section_body(contents, line)),
        shape: NoteShape::Record {
            record_type: Box::new(record_type),
            album,
        },
        path,
    })
}

/// A notebook's top level, or one of its sections.
fn notebook_place<'a>(
    snapshot: &'a VaultSnapshot,
    path: PathBuf,
    selector: Option<&DrawerSelector>,
) -> Result<NotePlace<'a>, MergeError> {
    let contents = note_contents(snapshot, &path)?;
    let section = selector
        .map(|selector| {
            notebook_place::resolve_section(
                contents,
                &route(&path),
                &selector.text,
                selector.exact,
            )
        })
        .transpose()
        .map_err(section_refusal)?;
    let (spot, body) = match section {
        None => (
            NoteSpot::TopLevel,
            Some(notebook_place::note_region(contents, None)),
        ),
        Some(section) => (
            NoteSpot::Section(section.title),
            section
                .heading_line
                .map(|line| notebook_place::note_region(contents, Some(line))),
        ),
    };
    Ok(NotePlace {
        title: notebook_title(&path, contents),
        path,
        contents,
        spot,
        body,
        shape: NoteShape::Notebook,
    })
}

/// The notes beneath the notebook note `^block_id`.
fn beneath_note<'a>(
    snapshot: &'a VaultSnapshot,
    path: PathBuf,
    block_id: &str,
) -> Result<NotePlace<'a>, MergeError> {
    let contents = note_contents(snapshot, &path)?;
    let (line, indent) =
        notebook_place::find_notebook_parent(contents, block_id, &route(&path))
            .map_err(section_refusal)?;
    Ok(NotePlace {
        title: notebook_title(&path, contents),
        path,
        contents,
        spot: NoteSpot::Beneath {
            block_id: block_id.to_string(),
            line,
            indent,
        },
        body: Some(notebook_place::note_block(contents, line)),
        shape: NoteShape::Notebook,
    })
}

fn notebook_title(path: &Path, contents: &str) -> String {
    let alias = first_alias(contents);
    let title = derive_title(contents, alias.as_deref(), &stem(path));
    format!("📓 {title}")
}

fn prose_place(
    snapshot: &VaultSnapshot,
    path: PathBuf,
    selector: Option<DrawerSelector>,
) -> Result<NotePlace<'_>, MergeError> {
    let Some(selector) = selector else {
        return Err(MergeError::new(
            "prose_holds_no_tasks",
            refusals::prose(&route(&path)),
        ));
    };
    let contents = note_contents(snapshot, &path)?;
    let section = find_bullet_section(
        contents,
        &selector.text,
        selector.exact,
        &note_label(&path),
    )
    .map_err(section_refusal)?;
    let title = staged_record(path.clone(), stem(&path), contents)
        .title
        .unwrap_or_else(|| {
            derive_title(
                contents,
                first_alias(contents).as_deref(),
                &stem(&path),
            )
        });
    Ok(NotePlace {
        path,
        contents,
        title,
        spot: NoteSpot::Section(section.title),
        body: section.body,
        shape: NoteShape::Prose(selector),
    })
}

/// The lines from below the heading at `line` to the next `#` or `##`.
fn record_section_body(contents: &str, line: usize) -> Range<usize> {
    let lines = capture::line_spans(contents);
    let end = capture::sections::markdown_headings(&lines)
        .iter()
        .find(|heading| heading.line_index > line && heading.level <= 2)
        .map_or(lines.len(), |heading| heading.line_index);
    line + 1..end
}

fn album_refusal(folder: &str) -> MergeError {
    MergeError::new("album_holds_no_tasks", refusals::album(folder))
}

/// Name what the note is and the nearest note that can take the merge: the
/// area or project the note belongs to.
fn unsupported_note(
    snapshot: &VaultSnapshot,
    index: &NoteIndex,
    path: &Path,
    contents: &str,
) -> MergeError {
    let name = route(path);
    let kind = describe_note(path, contents);
    let mut resolver = HomeResolver::new(IndexedHomeSource::from_notes(
        index,
        &snapshot.notes,
    ));
    let home = resolver
        .resolve_note(path)
        .residence_chain
        .into_iter()
        .skip(1)
        .map(PathBuf::from)
        .find(|owner| {
            snapshot
                .notes
                .get(owner)
                .is_some_and(|contents| holds_tasks(contents))
        });
    let advice = match home {
        Some(home) => {
            format!("name a task or section of its home, @{}", route(&home))
        }
        None => refusals::TAKES_A_MERGE.to_string(),
    };
    MergeError::new(
        "merge_note_unsupported",
        format!("{name} is {kind}, so a merge cannot add to it; {advice}"),
    )
}

/// The note's kind in words, by its place in the vault and then its type.
fn describe_note(path: &Path, contents: &str) -> String {
    if is_vault_root_path(&path.to_string_lossy()) {
        return "the vault root".to_string();
    }
    let frontmatter = projects::parse_frontmatter(contents);
    let folder = path
        .components()
        .next()
        .filter(|_| path.components().count() > 1)
        .and_then(|folder| folder.as_os_str().to_str())
        .unwrap_or_default();
    let of_folder = match folder {
        "daily" => Some("a daily note"),
        "ref" => Some("a reference note"),
        "bank" => Some("a bank note"),
        "done" => Some("an archive note"),
        _ => None,
    };
    let types = frontmatter
        .as_ref()
        .map(frontmatter_type_names)
        .unwrap_or_default();
    let of_type = types.iter().find_map(|name| {
        Some(match name.as_str() {
            "ref" => "a reference note",
            "day" | "daily" => "a daily note",
            "bank_month" => "a bank note",
            "mail" => "a mail note",
            "done" => "an archive note",
            "track" => "an album track",
            _ => return None,
        })
    });
    match (of_folder.or(of_type), types.first()) {
        (Some(kind), _) => kind.to_string(),
        (None, Some(name)) if name.starts_with(['a', 'e', 'i', 'o', 'u']) => {
            format!("an {name} note")
        }
        (None, Some(name)) => format!("a {name} note"),
        (None, None) => "an untyped note".to_string(),
    }
}

/// Whether a merge may find or add a task in this note: an area, a project, or
/// the idea note that holds their parked tasks.
pub(super) fn holds_tasks(contents: &str) -> bool {
    projects::parse_frontmatter(contents).is_some_and(|frontmatter| {
        frontmatter_is_area(&frontmatter)
            || frontmatter_is_project(&frontmatter)
            || frontmatter_is_idea_note(&frontmatter)
    })
}

/// Whether a note is a notebook. An area or project always holds tasks.
pub(super) fn is_notebook(contents: &str) -> bool {
    projects::parse_frontmatter(contents).is_some_and(|frontmatter| {
        frontmatter_is_notebook(&frontmatter)
            && !frontmatter_is_area(&frontmatter)
            && !frontmatter_is_project(&frontmatter)
    })
}

pub(crate) fn is_album(contents: &str) -> bool {
    projects::parse_frontmatter(contents)
        .is_some_and(|frontmatter| frontmatter_is_album(&frontmatter))
}

pub(super) fn is_prose(contents: &str) -> bool {
    projects::parse_frontmatter(contents)
        .is_some_and(|frontmatter| frontmatter_is_prose(&frontmatter))
}

/// The album whose records live in `folder`, a folder at the vault root.
fn album_note(snapshot: &VaultSnapshot, folder: &Path) -> Option<PathBuf> {
    if folder.components().count() != 1 {
        return None;
    }
    let album = PathBuf::from(format!("{}.md", folder.to_str()?));
    snapshot
        .notes
        .get(&album)
        .is_some_and(|contents| is_album(contents))
        .then_some(album)
}

pub(super) fn section_refusal(error: CaptureError) -> MergeError {
    const CODES: &[&str] = &[
        "notebook_parent_not_found",
        "notebook_section_ambiguous",
        "notebook_section_near_miss",
        "section_near_miss",
        "section_reserved",
        "section_unwritable",
        "areas_section_generated",
        "notebooks_section_generated",
        "albums_section_generated",
        "projects_section_generated",
    ];
    let code = CODES
        .iter()
        .find(|code| error.code() == Some(**code))
        .copied()
        .unwrap_or("merge_container_failed");
    MergeError::new(code, error.message)
}

fn note_contents<'a>(
    snapshot: &'a VaultSnapshot,
    path: &Path,
) -> Result<&'a str, MergeError> {
    snapshot.notes.get(path).map(String::as_str).ok_or_else(|| {
        MergeError::new(
            "task_not_found",
            format!("no note matches `{}`", path.display()),
        )
    })
}

/// A note's address: its path without `.md`.
pub(super) fn route(path: &Path) -> String {
    path.with_extension("").to_string_lossy().replace('\\', "/")
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// The note as plain capture names it in its messages.
pub(super) fn note_label(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
