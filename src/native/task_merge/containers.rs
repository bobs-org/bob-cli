use std::{ops::Range, path::PathBuf};

use super::{
    super::{
        capture, capture_drawers, capture_language, capture_project_note,
        task_locator::{self, LocatedTask, TaskLocator},
        task_move::VaultSnapshot,
        vault_links::LinkResolution,
    },
    note_place::{note_place, NotePlace},
    types::{
        locator_text, MergeContainer, MergeContext, MergeError,
        PreparedContainer, PreparedContainerKind,
    },
};

pub(super) struct ResolvedDestination<'a> {
    pub(super) container: PreparedContainer,
    /// Set for a note that holds no tasks, which writes through its own
    /// place instead of at `insertion_offset`.
    pub(super) place: Option<NotePlace<'a>>,
    pub(super) contents: String,
    pub(super) title_indent: String,
    pub(super) child_indent: String,
    pub(super) child_unit: String,
    pub(super) warning: Option<String>,
}

pub(super) fn resolve_destination<'a>(
    snapshot: &'a VaultSnapshot,
    container: &MergeContainer,
    context: &MergeContext<'_>,
) -> Result<ResolvedDestination<'a>, MergeError> {
    if let Some(place) = note_place(snapshot, container, context)? {
        return Ok(note_destination(place));
    }
    match container {
        MergeContainer::Task(locator) => {
            let target = resolve_task(snapshot, locator, context)?;
            task_container(snapshot, target)
        }
        MergeContainer::Drawer(locator, selector) => {
            let target = resolve_task(snapshot, locator, context)?;
            if !target.task.status_type.is_open() {
                return Err(MergeError::new(
                    "merge_target_closed",
                    format!("^{} is closed", locator.block_id),
                ));
            }
            drawer_container(snapshot, target, selector, context)
        }
        MergeContainer::Section { note, selector } => {
            section_container(snapshot, note, selector, context)
        }
        MergeContainer::Note { note }
        | MergeContainer::NoteBullet(TaskLocator { note, .. }) => {
            Err(MergeError::new(
                "merge_container_failed",
                format!("`{note}` names no section"),
            ))
        }
    }
}

/// Copied notes nest beneath the title bullet with the note's own indent.
fn note_destination(place: NotePlace<'_>) -> ResolvedDestination<'_> {
    let child_unit = place.child_unit();
    let title_indent = place.title_indent(&child_unit);
    ResolvedDestination {
        container: place.container(),
        contents: place.contents.to_string(),
        child_indent: format!("{title_indent}{child_unit}"),
        title_indent,
        child_unit,
        warning: None,
        place: Some(place),
    }
}

pub(super) fn resolve_task(
    snapshot: &VaultSnapshot,
    locator: &TaskLocator,
    context: &MergeContext<'_>,
) -> Result<LocatedTask, MergeError> {
    task_locator::resolve_task(
        &snapshot.notes,
        &locator_text(locator),
        context.task_settings,
    )
    .map_err(|error| MergeError::new(error.code, error.message))
}

fn task_container(
    snapshot: &VaultSnapshot,
    target: LocatedTask,
) -> Result<ResolvedDestination<'static>, MergeError> {
    if !target.task.status_type.is_open() {
        return Err(MergeError::new(
            "merge_target_closed",
            format!(
                "^{} is closed",
                target.task.block_id.as_deref().unwrap_or("?")
            ),
        ));
    }
    let contents = note_contents(snapshot, &target.path)?;
    let lines = capture::line_spans(contents);
    let container = PreparedContainer {
        path: target.path.clone(),
        kind: PreparedContainerKind::Task,
        block_id: target.task.block_id.clone(),
        title: Some(target.task.description.clone()),
        // Task destinations use task_block_layout::insert_reqs, so this
        // plain-note insertion offset is intentionally unused.
        insertion_offset: 0,
        empty_heading: false,
    };
    let child_indent =
        super::super::task_block_layout::child_indent(&lines, &target.task);
    let child_unit = child_indent
        .strip_prefix(&target.task.indentation)
        .filter(|unit| !unit.is_empty())
        .unwrap_or("\t")
        .to_string();
    Ok(ResolvedDestination {
        container,
        contents: contents.to_string(),
        // Requirement blocks are relative: insert_reqs adds this task-child
        // indentation to every nonblank line.
        child_indent: child_unit.clone(),
        title_indent: String::new(),
        child_unit,
        warning: None,
        place: None,
    })
}

fn resolve_drawer(
    contents: &str,
    target: &LocatedTask,
    selector: &capture_language::DrawerSelector,
    context: &MergeContext<'_>,
) -> Result<
    (
        capture_drawers::DrawerResolved,
        capture_drawers::DrawerScope,
    ),
    MergeError,
> {
    let route = target
        .path
        .with_extension("")
        .to_string_lossy()
        .into_owned();
    let block_id = target.task.block_id.as_deref();
    let (resolved, scope) =
        if capture_drawers::is_prj_parent(contents, &target.task) {
            let resolved = capture_drawers::resolve_h2_for_write(
                &capture_drawers::project_h2_drawers(contents),
                &selector.text,
                selector.exact,
                context.drawer_catalog,
                &route,
                block_id,
            );
            (resolved, capture_drawers::DrawerScope::ProjectSection)
        } else {
            let resolved = capture_drawers::resolve_drawer_for_write(
                &capture_drawers::drawers(contents, &target.task),
                &selector.text,
                selector.exact,
                context.drawer_catalog,
                &route,
                block_id,
                capture_drawers::DrawerScope::Task,
            );
            (resolved, capture_drawers::DrawerScope::Task)
        };
    resolved
        .map(|resolved| (resolved, scope))
        .map_err(|error| MergeError::new(error.code, error.message))
}

/// The title of `target`'s drawer as the note has it. `None` when it has no
/// such drawer.
pub(super) fn existing_drawer_title(
    snapshot: &VaultSnapshot,
    target: &LocatedTask,
    selector: &capture_language::DrawerSelector,
    context: &MergeContext<'_>,
) -> Option<String> {
    let contents = note_contents(snapshot, &target.path).ok()?;
    let (resolved, _) =
        resolve_drawer(contents, target, selector, context).ok()?;
    match resolved.outcome {
        capture_drawers::DrawerResolveOutcome::Existing { drawer } => {
            Some(drawer.title)
        }
        capture_drawers::DrawerResolveOutcome::Create { .. } => None,
    }
}

fn drawer_container(
    snapshot: &VaultSnapshot,
    target: LocatedTask,
    selector: &capture_language::DrawerSelector,
    context: &MergeContext<'_>,
) -> Result<ResolvedDestination<'static>, MergeError> {
    let contents = note_contents(snapshot, &target.path)?;
    let (resolved, scope) =
        resolve_drawer(contents, &target, selector, context)?;
    let warning = resolved.warning.clone();
    let (contents, drawer, created) =
        capture_drawers::ensure_drawer(contents, &target.task, &resolved)
            .map_err(|message| {
                MergeError::new("merge_container_failed", message)
            })?;

    let (
        title_indent,
        child_indent,
        child_unit,
        insertion_offset,
        empty_heading,
    ) = if scope == capture_drawers::DrawerScope::ProjectSection {
        let (offset, empty) =
            capture_drawers::h2_insert_position(&contents, &drawer);
        let unit =
            capture::dominant_indent_unit(&capture::line_spans(&contents))
                .unwrap_or("\t")
                .to_string();
        (String::new(), unit.clone(), unit, offset, empty)
    } else {
        let insertion = capture_drawers::drawer_insertion(&contents, &drawer);
        let unit = insertion
            .indentation
            .strip_prefix(&drawer.indentation)
            .filter(|unit| !unit.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                capture::dominant_indent_unit(&capture::line_spans(&contents))
                    .unwrap_or("\t")
                    .to_string()
            });
        (
            insertion.indentation.clone(),
            format!("{}{unit}", insertion.indentation),
            unit,
            insertion.offset,
            false,
        )
    };
    let container = PreparedContainer {
        path: target.path.clone(),
        kind: PreparedContainerKind::Drawer {
            title: drawer.title,
            created,
        },
        block_id: target.task.block_id,
        title: Some(target.task.description),
        insertion_offset,
        empty_heading,
    };
    Ok(ResolvedDestination {
        container,
        contents,
        title_indent,
        child_indent,
        child_unit,
        warning,
        place: None,
    })
}

/// The area or project note that a section destination names. Every other
/// kind of note is settled by [`note_place`] before this.
fn section_note<'a>(
    snapshot: &'a VaultSnapshot,
    note: &str,
    context: &MergeContext<'_>,
) -> Result<(PathBuf, &'a str), MergeError> {
    let index = context
        .note_index
        .with_additional(snapshot.notes.keys().cloned());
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
    let original = note_contents(snapshot, &path)?;
    Ok((path, original))
}

/// The section that a merge into an area or project writes to, with its note.
pub(super) fn area_section<'a>(
    snapshot: &'a VaultSnapshot,
    note: &str,
    selector: &capture_language::DrawerSelector,
    context: &MergeContext<'_>,
) -> Result<(PathBuf, &'a str, SectionTitle), MergeError> {
    let (path, contents) = section_note(snapshot, note, context)?;
    let drawers = capture_drawers::project_h2_drawers(contents);
    let section = resolve_section_title(&drawers, selector)?;
    Ok((path, contents, section))
}

/// The section a destination names: its note's text and the lines under its
/// heading, unless the merge would have to create or refuse it.
pub(super) fn existing_section<'a>(
    snapshot: &'a VaultSnapshot,
    target: &MergeContainer,
    context: &MergeContext<'_>,
) -> Option<(&'a str, Range<usize>)> {
    if let Some(place) = note_place(snapshot, target, context).ok()? {
        return Some((place.contents, place.body?));
    }
    let MergeContainer::Section { note, selector } = target else {
        return None;
    };
    let (_, contents, section) =
        area_section(snapshot, note, selector, context).ok()?;
    let section = section.existing?;
    let lines = capture::line_spans(contents);
    let end = lines
        .iter()
        .position(|line| line.end > section.block_end)
        .unwrap_or(lines.len());
    Some((contents, section.line_index() + 1..end))
}

/// The link that a merge into `target` leaves on its source. See
/// [`PreparedContainer::provenance_link`].
pub(super) fn provenance_link(
    snapshot: &VaultSnapshot,
    target: &MergeContainer,
    context: &MergeContext<'_>,
) -> Result<Option<String>, MergeError> {
    if let Some(place) = note_place(snapshot, target, context)? {
        return Ok(place.container().provenance_link());
    }
    if !target.is_note() {
        return Ok(None);
    }
    let destination = resolve_destination(snapshot, target, context)?;
    Ok(destination.container.provenance_link())
}

fn section_container(
    snapshot: &VaultSnapshot,
    note: &str,
    selector: &capture_language::DrawerSelector,
    context: &MergeContext<'_>,
) -> Result<ResolvedDestination<'static>, MergeError> {
    let (path, original, title) =
        area_section(snapshot, note, selector, context)?;
    let mut contents = original.to_string();
    let mut created = false;
    let drawer = if let Some(drawer) = title.existing {
        drawer
    } else {
        created = true;
        contents = capture::append_h2_at_end(original, &title.title);
        capture_drawers::project_h2_drawers(&contents)
            .into_iter()
            .find(|drawer| drawer.title == title.title)
            .ok_or_else(|| {
                MergeError::new(
                    "merge_container_failed",
                    format!("failed to create section ## {}", title.title),
                )
            })?
    };
    let slot = capture::sections::bullet_slot_below_heading(
        &contents,
        drawer.line_index(),
    );
    if slot.above_text {
        let ending = capture::document_line_ending(&contents);
        contents = capture::insert_at(&contents, slot.offset, ending);
    }
    let unit = capture::dominant_indent_unit(&capture::line_spans(&contents))
        .unwrap_or("\t")
        .to_string();
    Ok(ResolvedDestination {
        container: PreparedContainer {
            path,
            kind: PreparedContainerKind::Section {
                title: drawer.title.clone(),
                created,
            },
            block_id: None,
            title: Some(drawer.title),
            insertion_offset: slot.offset,
            empty_heading: slot.below_heading,
        },
        contents,
        title_indent: String::new(),
        child_indent: unit.clone(),
        child_unit: unit,
        warning: None,
        place: None,
    })
}

#[derive(Debug)]
pub(super) struct SectionTitle {
    pub(super) title: String,
    pub(super) existing: Option<capture_drawers::Drawer>,
}

pub(super) fn resolve_section_title(
    drawers: &[capture_drawers::Drawer],
    selector: &capture_language::DrawerSelector,
) -> Result<SectionTitle, MergeError> {
    let key = capture_drawers::drawer_key(&selector.text);
    if capture_drawers::is_reserved_drawer_key(&key)
        || capture_drawers::is_structural_h2_key(&key)
    {
        return Err(MergeError::new(
            "merge_section_reserved",
            format!("`{}` is a reserved section heading", selector.text),
        ));
    }
    if selector.text.trim().is_empty() || selector.text.contains(['\n', '\r']) {
        return Err(MergeError::new(
            "merge_section_reserved",
            "section title must be a nonempty single line",
        ));
    }

    let matches: Vec<&capture_drawers::Drawer> = if selector.exact {
        drawers
            .iter()
            .filter(|drawer| {
                capture_drawers::drawer_key(&drawer.title)
                    == capture_drawers::drawer_key(&selector.text)
            })
            .collect()
    } else {
        let slug = capture_language::selector_slug(&selector.text);
        let plain_key = capture_drawers::drawer_key(&selector.text);
        let spaced_key =
            capture_drawers::drawer_key(&selector.text.replace('-', " "));
        drawers
            .iter()
            .filter(|drawer| {
                drawer.slug.eq_ignore_ascii_case(&slug)
                    || drawer.key == plain_key
                    || drawer.key == spaced_key
            })
            .collect()
    };
    match matches.as_slice() {
        [drawer] => {
            return Ok(SectionTitle {
                title: drawer.title.clone(),
                existing: Some((*drawer).clone()),
            });
        }
        [_, _, ..] => {
            return Err(MergeError::new(
                "ambiguous_section",
                format!(
                    "section `{}` matches more than one heading",
                    selector.text
                ),
            ));
        }
        [] => {}
    }

    if !selector.exact
        && let Some(near) =
            capture_drawers::find_near_duplicate_drawer(drawers, &selector.text)
    {
        return Err(MergeError::new(
            "merge_section_near_duplicate",
            format!("did you mean `## {}`?", near.title),
        ));
    }

    let title = if selector.exact {
        selector.text.clone()
    } else {
        let normalized = capture_language::normalize_task_text(
            &selector.text.replace('-', " "),
        );
        capture_project_note::format_project_section_create_title(&normalized)
    };
    let new_key = capture_drawers::drawer_key(&title);
    if capture_drawers::is_reserved_drawer_key(&new_key)
        || capture_drawers::is_structural_h2_key(&new_key)
    {
        return Err(MergeError::new(
            "merge_section_reserved",
            format!("`{title}` is a reserved section heading"),
        ));
    }
    Ok(SectionTitle {
        title,
        existing: None,
    })
}

fn note_contents<'a>(
    snapshot: &'a VaultSnapshot,
    path: &PathBuf,
) -> Result<&'a str, MergeError> {
    snapshot.notes.get(path).map(String::as_str).ok_or_else(|| {
        MergeError::new(
            "task_not_found",
            format!("no note matches `{}`", path.display()),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_slug_matching_and_creation_are_strict() {
        let existing = capture_drawers::project_h2_drawers(
            "---\ntype: [[area]]\n---\n## Future Work\n- Existing\n",
        );
        assert_eq!(
            resolve_section_title(
                &existing,
                &capture_language::DrawerSelector {
                    text: "future-work".to_string(),
                    exact: false,
                },
            )
            .expect("exact slug")
            .title,
            "Future Work"
        );
        assert_eq!(
            resolve_section_title(
                &existing,
                &capture_language::DrawerSelector {
                    text: "future".to_string(),
                    exact: false,
                },
            )
            .expect_err("strict prefix")
            .code,
            "merge_section_near_duplicate"
        );
        assert_eq!(
            resolve_section_title(
                &existing,
                &capture_language::DrawerSelector {
                    text: "Exact Title".to_string(),
                    exact: true,
                },
            )
            .expect("literal create")
            .title,
            "Exact Title"
        );
    }
}
