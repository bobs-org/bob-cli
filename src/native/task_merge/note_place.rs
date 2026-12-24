//! Records and prose notes as merge destinations.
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
            frontmatter_is_notebook, frontmatter_is_project,
            frontmatter_is_prose, frontmatter_type_names,
        },
        records::{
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
    types::{MergeContainer, MergeContext, MergeError, MergeNoteKind},
};

/// The record section that receives notes when none is named.
const RECORD_NOTES: &str = "Notes";

/// One place in a record or prose note that a merge writes to.
#[derive(Debug, Clone)]
pub(super) struct NotePlace<'a> {
    pub(super) path: PathBuf,
    pub(super) contents: &'a str,
    /// The note's display title, with its album's emoji.
    pub(super) title: String,
    /// The section as the note has it, or as the merge creates it.
    pub(super) section: String,
    /// The lines under the heading; `None` when the merge creates it.
    pub(super) body: Option<Range<usize>>,
    shape: NoteShape,
}

#[derive(Debug, Clone)]
enum NoteShape {
    Record {
        record_type: Box<RecordType>,
        album: PathBuf,
    },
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
    Prose(PathBuf),
}

/// Where a merge into a record or prose note writes. `None` for a task, a
/// drawer, or an area or project section.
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
            (note.as_str(), Some(literal_selector(selector)))
        }
        MergeContainer::Note { note } => (note.as_str(), None),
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
        NoteHome::Prose(path) => {
            prose_place(snapshot, path, selector).map(Some)
        }
    }
}

/// Whether `target` is a record or prose note, or a section of one.
pub(crate) fn names_record_or_prose(
    snapshot: &VaultSnapshot,
    note_index: &NoteIndex,
    target: &MergeContainer,
) -> bool {
    target_home(snapshot, note_index, target)
        .is_some_and(|home| !matches!(home, NoteHome::Tasks))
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
        NoteHome::Tasks | NoteHome::Prose(_) => None,
    }
}

fn target_home(
    snapshot: &VaultSnapshot,
    note_index: &NoteIndex,
    target: &MergeContainer,
) -> Option<NoteHome> {
    let (MergeContainer::Section { note, .. } | MergeContainer::Note { note }) =
        target
    else {
        return None;
    };
    note_home(snapshot, note_index, split_address(note).0).ok()
}

impl NotePlace<'_> {
    pub(super) fn kind(&self) -> MergeNoteKind {
        match self.shape {
            NoteShape::Record { .. } => MergeNoteKind::Record,
            NoteShape::Prose(_) => MergeNoteKind::Prose,
        }
    }

    /// The indent of a note beneath the title bullet.
    pub(super) fn child_unit(&self) -> String {
        match self.shape {
            NoteShape::Record { .. } => "  ".to_string(),
            NoteShape::Prose(_) => {
                let lines = capture::line_spans(self.contents);
                capture::dominant_indent_unit(&lines)
                    .unwrap_or("\t")
                    .to_string()
            }
        }
    }

    /// The title bullet's text: dated and signed where the album dates the
    /// record's own notes, and bare everywhere else.
    pub(super) fn bullet_text(
        &self,
        text: &str,
        context: &MergeContext<'_>,
    ) -> String {
        match &self.shape {
            NoteShape::Record { record_type, .. }
                if record_type.dated_notes && self.is_record_notes() =>
            {
                stamp_note_text(text, &context.stamp, context.signer)
            }
            _ => text.to_string(),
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
        self.section.trim() == RECORD_NOTES
    }

    fn record_note(&self, block: &str) -> RecordNoteInput {
        let mut lines = block.trim_end().lines();
        let head = lines.next().unwrap_or_default();
        let text = head.strip_prefix("- ").unwrap_or(head).to_string();
        let note = if self.is_record_notes() {
            RecordNoteInput::bullet(text)
        } else {
            RecordNoteInput::section(self.section.clone(), vec![text])
        };
        note.with_nested(lines.map(str::to_string).collect())
    }
}

/// `-s '"Title"'` asks for that exact title, as `#"Title"` does in capture.
fn literal_selector(selector: &DrawerSelector) -> DrawerSelector {
    let quoted = selector
        .text
        .trim()
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'));
    match quoted {
        Some(text) if !selector.exact => DrawerSelector {
            text: text.to_string(),
            exact: true,
        },
        _ => selector.clone(),
    }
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
    let is_prose = projects::parse_frontmatter(contents)
        .is_some_and(|frontmatter| frontmatter_is_prose(&frontmatter));
    if is_prose {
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
            "> adds to an existing record; create it first, then merge",
        ));
    }
    if stem.contains('/') {
        return Err(MergeError::new(
            "merge_note_unsupported",
            format!(
                "{folder}/{stem} is a track that Bob writes; pick a record: @{folder}/…"
            ),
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
        section,
        body: line_index.map(|line| record_section_body(contents, line)),
        shape: NoteShape::Record {
            record_type: Box::new(record_type),
            album,
        },
        path,
    })
}

fn prose_place(
    snapshot: &VaultSnapshot,
    path: PathBuf,
    selector: Option<DrawerSelector>,
) -> Result<NotePlace<'_>, MergeError> {
    let Some(selector) = selector else {
        return Err(MergeError::new(
            "prose_holds_no_tasks",
            format!(
                "a prose note holds no tasks; name a section: @{}#…",
                route(&path)
            ),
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
        section: section.title,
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
    MergeError::new(
        "album_holds_no_tasks",
        format!("{folder} is an album; pick a record: @{folder}/…"),
    )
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
    if kind == "a notebook" {
        return MergeError::new(
            "merge_note_unsupported",
            format!(
                "{name} is a notebook, and a merge cannot add to one yet; write the note with `bob capture '@{name} …'`"
            ),
        );
    }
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
        None => "name a task, a record, or a section of an area, project, or prose note".to_string(),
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
    if frontmatter.as_ref().is_some_and(frontmatter_is_notebook) {
        return "a notebook".to_string();
    }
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

fn holds_tasks(contents: &str) -> bool {
    projects::parse_frontmatter(contents).is_some_and(|frontmatter| {
        frontmatter_is_area(&frontmatter)
            || frontmatter_is_project(&frontmatter)
    })
}

fn is_album(contents: &str) -> bool {
    projects::parse_frontmatter(contents)
        .is_some_and(|frontmatter| frontmatter_is_album(&frontmatter))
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

fn section_refusal(error: CaptureError) -> MergeError {
    const CODES: &[&str] = &[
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
fn route(path: &Path) -> String {
    path.with_extension("").to_string_lossy().replace('\\', "/")
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// The note as plain capture names it in its messages.
fn note_label(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
