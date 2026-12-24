//! Reading tasks as merge sources.
//!
//! Cancelling a reading task tells reference sync that the reference was
//! abandoned. A note section only needs to point at the reference, so a
//! reading sent there is linked and its task is left alone.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use super::{
    super::{
        capture, markdown,
        ref_residence::{ref_note_title, resolve_ref_link, wikilink_note},
        ref_tasks::{
            find_trackers, has_caret_ref, has_ref_token, parse_task_file_fact,
            sanitize_title_alias, strip_blockquote_prefix,
        },
        task_dependencies::raw_wikilink_spans,
        task_locator::LocatedTask,
        task_move::VaultSnapshot,
    },
    containers,
    types::{MergeContainer, MergeContext},
};

/// The link that files one reading in a note section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReadingLink {
    /// The reference note the task reads.
    pub(super) reference: PathBuf,
    /// The wikilink to write, such as `[[ref/papers/x|Title]]`.
    pub(super) link: String,
    /// What the reports call the reading: the link as it reads on screen.
    pub(super) title: String,
}

/// The link to write instead of merging `source`, when `target` is a note
/// section and reference sync takes `source` for a reading task.
pub(super) fn reading_link(
    snapshot: &VaultSnapshot,
    source: &LocatedTask,
    target: &MergeContainer,
) -> Option<ReadingLink> {
    target
        .is_note()
        .then(|| source_link(snapshot, source))
        .flatten()
}

/// Whether reference sync takes `source` for a reading task, so that a merge
/// into a note links it. `snapshot` needs the source's note and the paths of
/// the reference notes it links.
pub(crate) fn is_reading(
    snapshot: &VaultSnapshot,
    source: &LocatedTask,
) -> bool {
    source_link(snapshot, source).is_some()
}

fn source_link(
    snapshot: &VaultSnapshot,
    source: &LocatedTask,
) -> Option<ReadingLink> {
    let contents = snapshot.notes.get(&source.path)?;
    let line = contents.lines().nth(source.task.line_index)?;
    if has_caret_ref(line) {
        tracker_link(snapshot, source, contents, line)
    } else if has_ref_token(line) {
        task_link(snapshot, source, contents)
    } else {
        None
    }
}

/// A reading task in the reference's parent note, or a book's `^prj`: its
/// own first link, as written.
fn task_link(
    snapshot: &VaultSnapshot,
    source: &LocatedTask,
    contents: &str,
) -> Option<ReadingLink> {
    let candidate = parse_task_file_fact(contents)
        .candidates
        .into_iter()
        .find(|candidate| candidate.line_index == source.task.line_index)?;
    let reference = resolve_ref_link(
        candidate.target_raw.as_deref()?,
        &snapshot.notes,
        &BTreeMap::new(),
    )?;
    let line = strip_blockquote_prefix(&candidate.raw);
    let span = raw_wikilink_spans(line).into_iter().next()?;
    let link = line.get(span.open..span.end)?.to_string();
    let title = link
        .strip_suffix("]]")
        .and_then(|link| link.split_once('|'))
        .map(|(_, alias)| alias.trim().to_string())
        .filter(|alias| !alias.is_empty())
        .unwrap_or_else(|| note_title(snapshot, &reference));
    Some(ReadingLink {
        reference,
        link,
        title,
    })
}

/// The reference note's own title, or its file name.
fn note_title(snapshot: &VaultSnapshot, reference: &Path) -> String {
    let name = reference
        .file_stem()
        .unwrap_or(reference.as_os_str())
        .to_string_lossy();
    let contents = snapshot.notes.get(reference).map_or("", String::as_str);
    ref_note_title(contents, &name)
}

/// A legacy `^ref` tracker inside the reference note. Its own link names the
/// PDF, so the reference is linked by its path and title.
fn tracker_link(
    snapshot: &VaultSnapshot,
    source: &LocatedTask,
    contents: &str,
    line: &str,
) -> Option<ReadingLink> {
    if !source.path.starts_with("ref")
        || !find_trackers(contents)
            .iter()
            .any(|tracker| tracker.line == line.trim())
    {
        return None;
    }
    let target = source
        .path
        .with_extension("")
        .to_string_lossy()
        .replace('\\', "/");
    let alias = sanitize_title_alias(&ref_note_title(contents, ""));
    let link = if alias.is_empty() {
        format!("[[{target}]]")
    } else {
        format!("[[{target}|{alias}]]")
    };
    Some(ReadingLink {
        reference: source.path.clone(),
        link,
        title: note_title(snapshot, &source.path),
    })
}

/// Whether a bullet in the named section already links the reference. A link
/// to one of its headings or highlights counts.
pub(super) fn is_linked_in_section(
    snapshot: &VaultSnapshot,
    target: &MergeContainer,
    reading: &ReadingLink,
    context: &MergeContext<'_>,
) -> bool {
    let Some((contents, section)) =
        containers::existing_section(snapshot, target, context)
    else {
        return false;
    };
    let lines = capture::line_spans(contents);
    let texts: Vec<&str> = lines.iter().map(|line| line.text).collect();
    let fenced = markdown::fenced_lines(&texts, 0..texts.len());
    lines
        .iter()
        .enumerate()
        .filter(|(index, _)| section.contains(index))
        .filter(|(index, line)| {
            let indent = capture::leading_whitespace(line.text).len();
            !fenced.contains(index)
                && markdown::after_list_marker(line.text, indent).is_some()
        })
        .any(|(_, line)| {
            raw_wikilink_spans(line.text).iter().any(|span| {
                wikilink_note(line.text, span)
                    .and_then(|target| {
                        resolve_ref_link(
                            target,
                            &snapshot.notes,
                            &BTreeMap::new(),
                        )
                    })
                    .as_ref()
                    == Some(&reading.reference)
            })
        })
}
