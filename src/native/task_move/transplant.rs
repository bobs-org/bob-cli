//! Shared fragment transplant primitives used by task move, merge, and split.

use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use super::super::{
    block_ids_in_use::BlockIdsInUse,
    capture::leading_whitespace,
    collect_done::{
        self, block_id_occurrences_in_text, is_simple_markdown_destination,
        next_available_block_id, repair_dependency_metadata,
        repair_links_in_note_with, repair_markdown_destination,
        repair_wiki_link_inner, split_block_fragment, split_line_ending,
        MovedBlockTargets, ResolveMovedNote,
    },
    intentions::{
        fields::canonical_subject,
        repair::{rewrite_owned_moved_links, RepairResult},
    },
    markdown,
    periods::note::carry_rewrite_digests,
    task_dependencies::inline_code_spans,
    vault_links::NoteIndex,
};

use super::plan::IdCollisionPolicy;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RenameRecord {
    pub(crate) path: PathBuf,
    pub(crate) old_block_id: String,
    pub(crate) new_block_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RepairedFile {
    pub(crate) path: PathBuf,
    pub(crate) link_count: usize,
    pub(crate) dependency_token_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LineRange {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RenameError {
    Collision {
        fragment_index: usize,
        block_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepairedPostimages {
    pub(crate) postimages: BTreeMap<PathBuf, String>,
    pub(crate) repaired_files: Vec<RepairedFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TransplantPlan {
    pub(crate) postimages: BTreeMap<PathBuf, String>,
    pub(crate) fragments: Vec<String>,
    pub(crate) renames: Vec<RenameRecord>,
    pub(crate) repaired_files: Vec<RepairedFile>,
    pub(crate) landing_lines: Vec<usize>,
}

/// Cut an arbitrary inclusive-start, exclusive-end line range from a note.
pub(crate) fn cut_line_range(
    contents: &str,
    range: &LineRange,
) -> Option<String> {
    if range.start >= range.end {
        return None;
    }
    let lines: Vec<&str> = contents.split_inclusive('\n').collect();
    (range.end <= lines.len()).then(|| lines[range.start..range.end].concat())
}

/// Remove sorted or unsorted line ranges, retaining the move engine's seam
/// cleanup so task moves keep their established output.
pub(crate) fn remove_line_ranges(
    contents: &str,
    ranges: &[LineRange],
) -> String {
    let lines: Vec<&str> = contents.split_inclusive('\n').collect();
    let mut drop = vec![false; lines.len()];
    for range in ranges {
        for index in range.start..range.end.min(drop.len()) {
            drop[index] = true;
        }
    }
    let mut result = String::new();
    let mut last_emitted_blank = false;
    let mut at_seam = false;
    for (index, line) in lines.iter().enumerate() {
        if drop[index] {
            at_seam = true;
            continue;
        }
        let blank = split_line_ending(line).0.trim().is_empty();
        if at_seam && blank && last_emitted_blank {
            at_seam = false;
            continue;
        }
        at_seam = false;
        result.push_str(line);
        last_emitted_blank = blank;
    }
    result
}

/// Rename descendant anchors against the destination, reserving every
/// collision-free incoming ID before assigning deterministic suffixes. IDs
/// that differ only in case collide.
pub(crate) fn rename_fragments(
    fragments: &[String],
    dest_path: &Path,
    dest_used: &BlockIdsInUse,
    collision_policy: IdCollisionPolicy,
) -> Result<
    (Vec<String>, Vec<RenameRecord>, BTreeMap<String, String>),
    RenameError,
> {
    let mut used = dest_used.clone();
    let mut reserved = BlockIdsInUse::default();
    for fragment in fragments {
        for occurrence in fragment_occurrences(fragment) {
            if !used.contains(&occurrence.id) {
                reserved.claim(&occurrence.id);
            }
        }
    }

    let mut rewritten = Vec::with_capacity(fragments.len());
    let mut renames = Vec::new();
    let mut id_map = BTreeMap::new();
    for (fragment_index, fragment) in fragments.iter().enumerate() {
        let occurrences = fragment_occurrences(fragment);
        let mut finals = Vec::with_capacity(occurrences.len());
        for occurrence in &occurrences {
            let final_id = if used.contains(&occurrence.id) {
                if collision_policy == IdCollisionPolicy::Refuse {
                    return Err(RenameError::Collision {
                        fragment_index,
                        block_id: occurrence.id.clone(),
                    });
                }
                next_available_block_id(&occurrence.id, &used, &reserved)
            } else {
                occurrence.id.clone()
            };
            if final_id != occurrence.id {
                renames.push(RenameRecord {
                    path: dest_path.to_path_buf(),
                    old_block_id: occurrence.id.clone(),
                    new_block_id: final_id.clone(),
                });
            }
            used.claim(&final_id);
            id_map.insert(occurrence.id.clone(), final_id.clone());
            finals.push(final_id);
        }
        let mut updated = fragment.clone();
        for (occurrence, final_id) in occurrences.iter().zip(&finals).rev() {
            if final_id != &occurrence.id {
                updated
                    .replace_range(occurrence.start..occurrence.end, final_id);
            }
        }
        rewritten.push(updated);
    }
    Ok((rewritten, renames, id_map))
}

/// Rebase list indentation while retaining the bytes inside fenced code,
/// apart from replacing the fragment's outer indentation prefix.
pub(crate) fn rebase_fragment(
    fragment: &str,
    source_indent: &str,
    destination_indent: &str,
    source_unit: &str,
    destination_unit: &str,
    convert_units: bool,
) -> String {
    if source_indent == destination_indent && !convert_units {
        return fragment.to_string();
    }
    rebase_lines(
        fragment,
        (source_indent, destination_indent),
        convert_units.then_some((source_unit, destination_unit)),
        false,
    )
}

/// [`rebase_fragment`] with converted units, moving each code block along
/// with the note that holds it. Only a block's own indent changes: its lines
/// keep their bytes from that indent on.
pub(crate) fn rebase_fragment_with_fences(
    fragment: &str,
    source_indent: &str,
    destination_indent: &str,
    source_unit: &str,
    destination_unit: &str,
) -> String {
    rebase_lines(
        fragment,
        (source_indent, destination_indent),
        Some((source_unit, destination_unit)),
        true,
    )
}

fn rebase_lines(
    fragment: &str,
    (source_indent, destination_indent): (&str, &str),
    units: Option<(&str, &str)>,
    move_fences: bool,
) -> String {
    let convert = |indent: &str| match units {
        Some((source_unit, destination_unit)) => {
            convert_indent(indent, source_unit, destination_unit)
        }
        None => indent.to_string(),
    };
    let lines: Vec<&str> = fragment.split_inclusive('\n').collect();
    // Use the shared physical-line index so nested/list-owned fences have
    // the same extent here as they do in readers and link repair. Only the
    // fragment's outer container prefix is replaced below; indentation
    // inside a fence is opaque.
    let markdown = markdown::MarkdownIndex::parse(fragment);
    let fenced = markdown.fenced_lines();
    let mut fences = markdown.fences.iter().peekable();
    let mut result = String::with_capacity(fragment.len());
    for (index, line) in lines.iter().enumerate() {
        let (content, ending) = split_line_ending(line);
        if move_fences && fenced.contains(&index) {
            while fences.next_if(|fence| fence.end_line <= index).is_some() {}
            let indent = fences
                .peek()
                .and_then(|fence| lines.get(fence.open_line))
                .map_or("", |open| leading_whitespace(open));
            if let Some(rest) = content.strip_prefix(indent) {
                let relative =
                    indent.strip_prefix(source_indent).unwrap_or(indent);
                result.push_str(destination_indent);
                result.push_str(&convert(relative));
                result.push_str(rest);
                result.push_str(ending);
                continue;
            }
            if content.trim().is_empty() {
                result.push_str(line);
                continue;
            }
        }
        if content.trim().is_empty() {
            if fenced.contains(&index) {
                let relative =
                    content.strip_prefix(source_indent).unwrap_or(content);
                result.push_str(destination_indent);
                result.push_str(relative);
            } else {
                result.push_str(content);
            }
            result.push_str(ending);
            continue;
        }
        let indent_len = content
            .find(|character: char| !matches!(character, ' ' | '\t'))
            .unwrap_or(content.len());
        let indent = &content[..indent_len];
        let relative = indent.strip_prefix(source_indent).unwrap_or(indent);
        let relative = if fenced.contains(&index) {
            relative.to_string()
        } else {
            convert(relative)
        };
        result.push_str(destination_indent);
        result.push_str(&relative);
        result.push_str(&content[indent_len..]);
        result.push_str(ending);
    }
    result
}

/// `indent` with each leading `source_unit` spelled as `destination_unit`.
pub(crate) fn convert_indent(
    indent: &str,
    source_unit: &str,
    destination_unit: &str,
) -> String {
    if source_unit.is_empty() || destination_unit.is_empty() {
        return indent.to_string();
    }
    let mut remaining = indent;
    let mut converted = String::with_capacity(indent.len());
    while let Some(rest) = remaining.strip_prefix(source_unit) {
        converted.push_str(destination_unit);
        remaining = rest;
    }
    converted.push_str(remaining);
    converted
}

/// Insert already-rebased fragments at a byte offset and report each
/// fragment's zero-based landing line.
pub(crate) fn insert_fragments_at_byte(
    contents: &str,
    offset: usize,
    fragments: &[String],
    extra_separator_after_heading: bool,
) -> Option<(String, Vec<usize>)> {
    if offset > contents.len() || !contents.is_char_boundary(offset) {
        return None;
    }
    let insertion = join_fragments(fragments, document_line_ending(contents));
    let (postimage, first_line) = insert_at_byte_with_line(
        contents,
        offset,
        &insertion,
        extra_separator_after_heading,
    );
    Some((postimage, fragment_landing_lines(first_line, fragments)))
}

/// Apply link repair to cut-source postimages and every other affected note.
/// The destination has already been link-repaired before insertion so its
/// line-based/slot insertion policy remains stable.
pub(crate) fn repair_vault_postimages(
    originals: &BTreeMap<PathBuf, String>,
    source_postimages: &BTreeMap<PathBuf, String>,
    destination: &Path,
    destination_postimage: String,
    note_index: &NoteIndex,
    moved_targets: &MovedBlockTargets,
    mut repair_counts: BTreeMap<PathBuf, (usize, usize)>,
) -> RepairedPostimages {
    let mut postimages = source_postimages.clone();
    postimages.insert(destination.to_path_buf(), destination_postimage);
    let source_paths: BTreeSet<PathBuf> =
        source_postimages.keys().cloned().collect();

    for (path, contents) in source_postimages {
        if path == destination {
            continue;
        }
        let repair = repair_links_in_note_with(
            contents,
            path,
            note_index,
            moved_targets,
            true,
        );
        add_repair(
            &mut repair_counts,
            path.clone(),
            repair.link_count,
            repair.dependency_metadata_count,
        );
        postimages.insert(path.clone(), repair.contents);
    }

    for (path, original) in originals {
        if path == destination || source_paths.contains(path) {
            continue;
        }
        let repair = repair_links_in_note_with(
            original,
            path,
            note_index,
            moved_targets,
            true,
        );
        if repair.link_count > 0 || repair.dependency_metadata_count > 0 {
            add_repair(
                &mut repair_counts,
                path.clone(),
                repair.link_count,
                repair.dependency_metadata_count,
            );
            postimages.insert(path.clone(), repair.contents);
        }
    }

    postimages.retain(|path, contents| {
        originals.get(path).map(String::as_str) != Some(contents.as_str())
    });
    let repaired_files = repair_counts
        .into_iter()
        .filter(|(_, (links, deps))| *links > 0 || *deps > 0)
        .map(
            |(path, (link_count, dependency_token_count))| RepairedFile {
                path,
                link_count,
                dependency_token_count,
            },
        )
        .collect();
    RepairedPostimages {
        postimages,
        repaired_files,
    }
}

/// Collect the completed transplant result after destination insertion and
/// vault-wide repair have both been planned.
pub(crate) fn finish_transplant(
    repaired: RepairedPostimages,
    fragments: Vec<String>,
    renames: Vec<RenameRecord>,
    landing_lines: Vec<usize>,
) -> TransplantPlan {
    TransplantPlan {
        postimages: repaired.postimages,
        fragments,
        renames,
        repaired_files: repaired.repaired_files,
        landing_lines,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnedRepairError {
    pub(crate) path: PathBuf,
    pub(crate) detail: String,
}

/// Repair canonical owned fields and carry draft digests across finished
/// postimages. `originals` is the captured pre-write snapshot: digest
/// eligibility always derives from it, so a staged mechanical edit cannot
/// turn an edited or reflected note back into a draft. Paths in `skip`
/// keep their planned link bytes and counts; final digest carry still runs
/// on the complete postimage after insertion. Owned-only rewrites join the
/// repair summary so previews and counts include them.
pub(crate) fn repair_owned_postimages<R: ResolveMovedNote>(
    originals: &BTreeMap<PathBuf, String>,
    postimages: &mut BTreeMap<PathBuf, String>,
    repaired_files: &mut Vec<RepairedFile>,
    note_index: &R,
    moved_targets: &MovedBlockTargets,
    skip: &[PathBuf],
) -> Result<(), OwnedRepairError> {
    for (path, original) in originals {
        let current = postimages.get(path).unwrap_or(original);
        let owned = if skip.contains(path) {
            RepairResult {
                contents: current.clone(),
                link_count: 0,
            }
        } else {
            rewrite_owned_moved_links(current, path, note_index, moved_targets)
                .map_err(|error| OwnedRepairError {
                    path: path.clone(),
                    detail: error.to_string(),
                })?
        };
        let subject = canonical_subject(&path.to_string_lossy());
        let carried = carry_rewrite_digests(original, &owned.contents, subject)
            .map_err(|error| OwnedRepairError {
                path: path.clone(),
                detail: error.to_string(),
            })?;
        if carried == *current {
            continue;
        }
        postimages.insert(path.clone(), carried);
        match repaired_files.iter_mut().find(|file| file.path == *path) {
            Some(file) => file.link_count += owned.link_count,
            None if owned.link_count > 0 => repaired_files.push(RepairedFile {
                path: path.clone(),
                link_count: owned.link_count,
                dependency_token_count: 0,
            }),
            None => {}
        }
    }
    repaired_files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(())
}

/// Rows on their way from one note into another, already renamed and laid
/// out for the destination.
pub(crate) struct NoteToNote<'a> {
    /// Every note as it was before the write.
    pub(crate) originals: &'a BTreeMap<PathBuf, String>,
    pub(crate) note_index: &'a NoteIndex,
    pub(crate) source: &'a Path,
    /// The source as links name it.
    pub(crate) source_target: &'a str,
    /// The source once the rows are gone.
    pub(crate) source_after: String,
    pub(crate) destination: &'a Path,
    /// The destination before the rows land.
    pub(crate) destination_before: &'a str,
    pub(crate) fragments: &'a [String],
    pub(crate) moved_targets: &'a MovedBlockTargets,
    /// IDs a link inside the rows may name that stay in the source.
    pub(crate) stayed_ids: &'a BTreeSet<String>,
    /// The final ID a pathless link inside the rows follows.
    pub(crate) pathless_ids: &'a BTreeMap<String, String>,
}

/// Every note of a finished [`NoteToNote`], with what the caller's own
/// insertion reported.
pub(crate) struct CarriedBetweenNotes<T> {
    pub(crate) postimages: BTreeMap<PathBuf, String>,
    pub(crate) repaired_files: Vec<RepairedFile>,
    pub(crate) landed: T,
}

/// Carry rows between two notes so that every link keeps working: links
/// inside the rows, in both notes, and in every other note. `insert` puts the
/// repaired rows into the repaired destination.
///
/// The destination is repaired before `insert` sees it, so a longer
/// frontmatter cannot shift the lines the caller reports.
pub(crate) fn carry_between_notes<T, E>(
    carry: NoteToNote<'_>,
    insert: impl FnOnce(&str, &[String]) -> Result<(String, T), E>,
) -> Result<CarriedBetweenNotes<T>, E>
where
    E: From<OwnedRepairError>,
{
    let NoteToNote {
        originals,
        note_index,
        source,
        source_target,
        source_after,
        destination,
        destination_before,
        fragments,
        moved_targets,
        stayed_ids,
        pathless_ids,
    } = carry;
    let mut links = 0;
    let mut dependencies = 0;
    let fragments: Vec<String> = fragments
        .iter()
        .map(|fragment| {
            let repaired = repair_moved_fragment(
                fragment,
                source,
                source_target,
                note_index,
                moved_targets,
                stayed_ids,
                pathless_ids,
            );
            links += repaired.link_count;
            dependencies += repaired.dependency_count;
            repaired.contents
        })
        .collect();

    let owned_error = |detail: String| OwnedRepairError {
        path: destination.to_path_buf(),
        detail,
    };
    let body = repair_links_in_note_with(
        destination_before,
        destination,
        note_index,
        moved_targets,
        true,
    );
    let owned = rewrite_owned_moved_links(
        &body.contents,
        destination,
        note_index,
        moved_targets,
    )
    .map_err(|error| owned_error(error.to_string()))?;
    // Whether the note is still a draft derives from its captured bytes.
    let ready = carry_rewrite_digests(
        originals
            .get(destination)
            .map_or(destination_before, String::as_str),
        &owned.contents,
        canonical_subject(&destination.to_string_lossy()),
    )
    .map_err(|error| owned_error(error.to_string()))?;
    let (destination_after, landed) = insert(&ready, &fragments)?;

    let RepairedPostimages {
        mut postimages,
        mut repaired_files,
    } = repair_vault_postimages(
        originals,
        &BTreeMap::from([(source.to_path_buf(), source_after)]),
        destination,
        destination_after,
        note_index,
        moved_targets,
        BTreeMap::from([(
            destination.to_path_buf(),
            (
                body.link_count + owned.link_count + links,
                body.dependency_metadata_count + dependencies,
            ),
        )]),
    );
    // The source's and every other note's owned fields follow the body pass.
    // The destination keeps its repair from before the insertion.
    repair_owned_postimages(
        originals,
        &mut postimages,
        &mut repaired_files,
        note_index,
        moved_targets,
        &[destination.to_path_buf()],
    )?;
    Ok(CarriedBetweenNotes {
        postimages,
        repaired_files,
        landed,
    })
}

pub(crate) fn live_block_ids(contents: &str) -> Vec<String> {
    live_block_id_rows(contents)
        .into_iter()
        .map(|(_, id)| id)
        .collect()
}

/// Each live line that ends in a block ID, zero-based, with the ID as
/// spelled. Frontmatter, fences, and multiline comments are not live.
pub(crate) fn live_block_id_rows(contents: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = contents.split_inclusive('\n').collect();
    let logical: Vec<&str> =
        lines.iter().map(|line| split_line_ending(line).0).collect();
    let hidden = hidden_markdown_indexes(&logical);
    logical
        .iter()
        .enumerate()
        .filter(|(index, _)| !hidden.contains(index))
        .filter_map(|(index, line)| {
            Some((index, collect_done::trailing_block_id_in_line(line)?))
        })
        .collect()
}

fn fragment_hidden_line_indexes(logical: &[&str]) -> BTreeSet<usize> {
    hidden_markdown_indexes(logical)
}

fn hidden_markdown_indexes(logical: &[&str]) -> BTreeSet<usize> {
    let frontmatter_end = markdown::strictly_closed_frontmatter_end(logical);
    let scan_start = frontmatter_end.map_or(0, |end| end + 1);
    let fenced = markdown::fenced_lines(logical, scan_start..logical.len());
    let mut hidden = fenced.clone();
    if let Some(end) = frontmatter_end {
        hidden.extend(0..=end);
    }
    let comment_input: Vec<&str> = logical
        .iter()
        .enumerate()
        .map(
            |(index, line)| {
                if hidden.contains(&index) {
                    ""
                } else {
                    *line
                }
            },
        )
        .collect();
    hidden.extend(markdown::multiline_comment_lines(&comment_input));
    hidden
}

fn add_repair(
    counts: &mut BTreeMap<PathBuf, (usize, usize)>,
    path: PathBuf,
    links: usize,
    deps: usize,
) {
    let entry = counts.entry(path).or_default();
    entry.0 += links;
    entry.1 += deps;
}

pub(crate) fn document_line_ending(contents: &str) -> &'static str {
    if contents.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

pub(crate) fn join_fragments(fragments: &[String], ending: &str) -> String {
    let mut joined = String::new();
    for fragment in fragments {
        if !joined.is_empty() && !joined.ends_with('\n') {
            joined.push_str(ending);
        }
        joined.push_str(fragment);
    }
    if !joined.is_empty() && !joined.ends_with('\n') {
        joined.push_str(ending);
    }
    joined
}

fn insert_at_byte_with_line(
    contents: &str,
    index: usize,
    insertion: &str,
    extra_separator_after_heading: bool,
) -> (String, usize) {
    let ending = document_line_ending(contents);
    let mut addition = insertion.to_string();
    let needs_leading = index > 0 && !contents[..index].ends_with('\n');
    if needs_leading {
        addition = format!("{ending}{addition}");
    }
    if index == 0 || contents[..index].ends_with(&format!("{ending}{ending}")) {
        // Already separated by a blank line.
    } else if extra_separator_after_heading
        || last_line_is_heading(&contents[..index])
    {
        addition = format!("{ending}{addition}");
    }
    let leading_len = addition.len().saturating_sub(insertion.len());
    let insertion_line = contents[..index].matches('\n').count()
        + addition[..leading_len].matches('\n').count();
    let mut result = String::with_capacity(contents.len() + addition.len());
    result.push_str(&contents[..index]);
    result.push_str(&addition);
    result.push_str(&contents[index..]);
    (result, insertion_line)
}

fn last_line_is_heading(prefix: &str) -> bool {
    let last = prefix
        .rsplit_once('\n')
        .map(|(_, last)| split_line_ending(last).0)
        .unwrap_or_else(|| split_line_ending(prefix).0);
    let last = if last.is_empty() {
        prefix
            .rsplit('\n')
            .nth(1)
            .map(|line| split_line_ending(line).0)
            .unwrap_or("")
    } else {
        last
    };
    markdown::atx_heading(last).is_some()
}

pub(crate) fn fragment_landing_lines(
    first_line: usize,
    fragments: &[String],
) -> Vec<usize> {
    let mut next = first_line;
    fragments
        .iter()
        .map(|fragment| {
            let line = next;
            next += fragment.lines().count().max(1);
            line
        })
        .collect()
}

pub(crate) struct Occurrence {
    pub(crate) id: String,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

pub(crate) fn fragment_occurrences(fragment: &str) -> Vec<Occurrence> {
    let lines: Vec<&str> = fragment.split_inclusive('\n').collect();
    let logical: Vec<&str> =
        lines.iter().map(|line| split_line_ending(line).0).collect();
    let hidden = hidden_markdown_indexes(&logical);
    let mut occurrences = Vec::new();
    let mut offset = 0;
    for (index, line) in lines.iter().enumerate() {
        let (content, _) = split_line_ending(line);
        if !hidden.contains(&index) {
            for occurrence in block_id_occurrences_in_text(content) {
                occurrences.push(Occurrence {
                    id: occurrence.id,
                    start: offset + occurrence.start,
                    end: offset + occurrence.end,
                });
            }
        }
        offset += line.len();
    }
    occurrences
}

pub(crate) struct FragmentRepair {
    pub(crate) contents: String,
    pub(crate) link_count: usize,
    pub(crate) dependency_count: usize,
}

pub(crate) fn repair_moved_fragment(
    fragment: &str,
    source_path: &Path,
    source_target: &str,
    note_index: &NoteIndex,
    moved_targets: &MovedBlockTargets,
    stayed_source_ids: &BTreeSet<String>,
    id_map: &BTreeMap<String, String>,
) -> FragmentRepair {
    let wiki = repair_fragment_wiki_links(
        fragment,
        source_path,
        source_target,
        note_index,
        moved_targets,
        stayed_source_ids,
        id_map,
    );
    let markdown = repair_fragment_markdown_links(
        &wiki.contents,
        source_path,
        source_target,
        note_index,
        moved_targets,
        stayed_source_ids,
        id_map,
    );
    let metadata =
        repair_dependency_metadata(&markdown.contents, moved_targets);
    FragmentRepair {
        contents: metadata.contents,
        link_count: wiki.link_count + markdown.link_count,
        dependency_count: metadata.count,
    }
}

fn repair_fragment_wiki_links(
    contents: &str,
    source_path: &Path,
    source_target: &str,
    note_index: &NoteIndex,
    moved_targets: &MovedBlockTargets,
    stayed_source_ids: &BTreeSet<String>,
    id_map: &BTreeMap<String, String>,
) -> collect_done::LinkRepairResult {
    let lines: Vec<&str> = contents
        .split_inclusive('\n')
        .map(|line| split_line_ending(line).0)
        .collect();
    let fenced = fragment_hidden_line_indexes(&lines);
    let mut repaired = String::with_capacity(contents.len());
    let mut link_count = 0;
    let mut cursor = 0;
    while let Some(relative_start) = contents[cursor..].find("[[") {
        let start = cursor + relative_start;
        let inner_start = start + 2;
        let Some(relative_end) = contents[inner_start..].find("]]") else {
            break;
        };
        let end = inner_start + relative_end;
        repaired.push_str(&contents[cursor..start]);
        let inner = &contents[inner_start..end];
        let line_index = contents[..start].matches('\n').count();
        let line = lines.get(line_index).copied().unwrap_or("");
        let line_start =
            contents[..start].rfind('\n').map_or(0, |index| index + 1);
        let code_spans = inline_code_spans(line);
        let relative_in_line = start.saturating_sub(line_start);
        let skip = fenced.contains(&line_index)
            || code_spans.iter().any(|span| {
                relative_in_line < span.end && end + 2 - line_start > span.start
            });
        let replacement = if skip {
            None
        } else {
            repair_fragment_wiki_inner(
                inner,
                source_path,
                source_target,
                note_index,
                moved_targets,
                stayed_source_ids,
                id_map,
            )
        };
        if let Some(new_inner) = replacement {
            repaired.push_str("[[");
            repaired.push_str(&new_inner);
            repaired.push_str("]]");
            link_count += 1;
        } else {
            repaired.push_str(&contents[start..end + 2]);
        }
        cursor = end + 2;
    }
    repaired.push_str(&contents[cursor..]);
    collect_done::LinkRepairResult {
        contents: repaired,
        link_count,
        dependency_metadata_count: 0,
    }
}

fn repair_fragment_wiki_inner(
    inner: &str,
    source_path: &Path,
    source_target: &str,
    note_index: &NoteIndex,
    moved_targets: &MovedBlockTargets,
    stayed_source_ids: &BTreeSet<String>,
    id_map: &BTreeMap<String, String>,
) -> Option<String> {
    let (target_with_fragment, alias) = match inner.find('|') {
        Some(index) => (&inner[..index], &inner[index..]),
        None => (inner, ""),
    };
    let (target, fragment) = split_block_fragment(target_with_fragment)?;
    let block_id = fragment.strip_prefix('^')?;
    if target.trim().is_empty() {
        if let Some(final_id) = id_map.get(block_id) {
            return Some(format!("#^{final_id}{alias}"));
        }
        if stayed_source_ids.contains(block_id) {
            return Some(format!("{source_target}#^{block_id}{alias}"));
        }
        return None;
    }
    repair_wiki_link_inner(inner, source_path, note_index, moved_targets)
}

fn repair_fragment_markdown_links(
    contents: &str,
    source_path: &Path,
    source_target: &str,
    note_index: &NoteIndex,
    moved_targets: &MovedBlockTargets,
    stayed_source_ids: &BTreeSet<String>,
    id_map: &BTreeMap<String, String>,
) -> collect_done::LinkRepairResult {
    let lines: Vec<&str> = contents
        .split_inclusive('\n')
        .map(|line| split_line_ending(line).0)
        .collect();
    let fenced = fragment_hidden_line_indexes(&lines);
    let mut repaired = String::with_capacity(contents.len());
    let mut link_count = 0;
    let mut cursor = 0;
    while let Some(relative_open) = contents[cursor..].find("](") {
        let open = cursor + relative_open;
        if let Some(wiki_start) =
            contents[cursor..].find("[[").map(|rel| cursor + rel)
            && wiki_start < open
        {
            let Some(wiki_end) = contents[wiki_start + 2..].find("]]") else {
                break;
            };
            let wiki_end = wiki_start + 2 + wiki_end + 2;
            repaired.push_str(&contents[cursor..wiki_end]);
            cursor = wiki_end;
            continue;
        }
        let destination_start = open + 2;
        let Some(relative_close) = contents[destination_start..].find(')')
        else {
            break;
        };
        let destination_end = destination_start + relative_close;
        repaired.push_str(&contents[cursor..destination_start]);
        let destination = &contents[destination_start..destination_end];
        let line_index = contents[..open].matches('\n').count();
        let line = lines.get(line_index).copied().unwrap_or("");
        let line_start =
            contents[..open].rfind('\n').map_or(0, |index| index + 1);
        let code_spans = inline_code_spans(line);
        let relative_in_line = open.saturating_sub(line_start);
        let skip = fenced.contains(&line_index)
            || code_spans.iter().any(|span| {
                relative_in_line < span.end
                    && destination_end + 1 - line_start > span.start
            });
        if skip {
            repaired.push_str(destination);
        } else if let Some(new_destination) =
            repair_fragment_markdown_destination(
                destination,
                source_path,
                source_target,
                note_index,
                moved_targets,
                stayed_source_ids,
                id_map,
            )
        {
            repaired.push_str(&new_destination);
            link_count += 1;
        } else {
            repaired.push_str(destination);
        }
        repaired.push(')');
        cursor = destination_end + 1;
    }
    repaired.push_str(&contents[cursor..]);
    collect_done::LinkRepairResult {
        contents: repaired,
        link_count,
        dependency_metadata_count: 0,
    }
}

fn repair_fragment_markdown_destination(
    destination: &str,
    source_path: &Path,
    source_target: &str,
    note_index: &NoteIndex,
    moved_targets: &MovedBlockTargets,
    stayed_source_ids: &BTreeSet<String>,
    id_map: &BTreeMap<String, String>,
) -> Option<String> {
    if !is_simple_markdown_destination(destination) {
        return None;
    }
    let (target, fragment) = split_block_fragment(destination)?;
    if target.contains("://") {
        return None;
    }
    let block_id = fragment.strip_prefix('^')?;
    if target.is_empty() {
        if let Some(final_id) = id_map.get(block_id) {
            return Some(format!("#^{final_id}"));
        }
        if stayed_source_ids.contains(block_id) {
            return Some(format!("{source_target}.md#^{block_id}"));
        }
        return None;
    }
    repair_markdown_destination(
        destination,
        source_path,
        note_index,
        moved_targets,
    )
}

#[cfg(test)]
mod tests;
