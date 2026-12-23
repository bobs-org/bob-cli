//! Shared residence rule: a moved reading task drags its reference along.
//!
//! Phase `residence-rule` of epic `bob-cli-vg`: every writer that moves a
//! reading task updates the reference note's frontmatter `parent:` and the
//! managed embed in the same write batch, so a reference keeps living
//! where its task lives. This module is the pure core: text in, text out,
//! no filesystem, no locks. `plan_task_move` composes it after link repair,
//! and the plugin twin reimplements [`apply_residence_text`] in JavaScript
//! under the same golden vectors
//! (`tests/fixtures/ref_residence/vectors.json`).
//!
//! A moved block is a v2 reading task when its root line carries the exact
//! `#ref` token, a trailing `^ref-...` block ID, and a first wikilink that
//! resolves to a `ref/` note. Anything else is not a reading task and is
//! left alone: a loose `[[ref/...]]` link in an ordinary task (no `#ref`
//! token), or a `^h-...` follow-up (wrong ID prefix).
//!
//! The rule never stamps freshness, never re-serializes YAML, never touches
//! PDF bytes, and never writes outside the `parent:` value span and the
//! managed embed slot. Refusals stay warnings and leave healing to the
//! scan: the embed names another block, several open tasks claim the ref,
//! or the destination is not a root residence.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use crate::native::{
    collect_done, markdown,
    ref_tasks::{
        self, find_managed_embed, has_ref_token, is_open_mark,
        managed_embed_line, select_for_ref, LocatedRefTask, ManagedEmbed,
        Selected,
    },
    task_dependencies, vault_links, yaml_spans,
};

/// Stable skip reasons shared with the JavaScript twin. Warning prose is
/// intentionally not part of the contract: only `reason` is pinned by the
/// golden vectors.
pub(crate) const REASON_NOT_READING_TASK: &str = "not_reading_task";
pub(crate) const REASON_EMBED_DISAGREE: &str = "embed_disagree";
pub(crate) const REASON_LIST_PARENT: &str = "list_parent";
pub(crate) const REASON_AMBIGUOUS_PARENT: &str = "ambiguous_parent";
pub(crate) const REASON_UNCLOSED_FRONTMATTER: &str = "unclosed_frontmatter";

/// One reading task the move engine just landed. An adapter over the
/// engine's move record keeps this module free of the planner types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MovedReadingTask {
    pub dest_path: PathBuf,
    pub dest_line: usize,
    /// 1-based landing line in the destination postimage.
    pub block_id: String,
    /// New (post-rename) block ID.
    pub old_block_id: Option<String>,
    pub title: String,
}

/// One reference-note residence write the rule planned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RefParentUpdate {
    pub note: PathBuf,
    pub from: Option<String>,
    pub to: String,
    pub block_id: String,
    pub embed_updated: bool,
    pub title: String,
}

/// Outcome of the residence pass over one move plan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ResidenceReport {
    pub updates: Vec<RefParentUpdate>,
    pub warnings: Vec<String>,
}

/// Outcome of the pure text rule for one reference note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResidenceOutcome {
    Updated {
        contents: String,
        parent_before: Option<String>,
        embed_updated: bool,
    },
    Unchanged,
    Skipped {
        reason: &'static str,
    },
}

/// Plan the residence writes for every moved reading task.
///
/// `snapshot_notes` is the pre-move vault; `postimages` is the move plan's
/// postimage map (mutated in place) so link repair has already settled when
/// the rule reads. Returns the reference-note updates plus plan warnings.
/// Anything the rule refuses stays a warning: the scan heals it later.
pub(crate) fn plan_residence_updates(
    snapshot_notes: &BTreeMap<PathBuf, String>,
    postimages: &mut BTreeMap<PathBuf, String>,
    moved: &[MovedReadingTask],
) -> ResidenceReport {
    let mut report = ResidenceReport::default();
    let readable: Vec<(MovedReadingTask, String, String)> = moved
        .iter()
        .filter_map(|task| {
            let dest_contents = postimages
                .get(&task.dest_path)
                .or_else(|| snapshot_notes.get(&task.dest_path))?;
            let line = dest_contents
                .split_inclusive('\n')
                .nth(task.dest_line.saturating_sub(1))
                .map(|line| {
                    collect_done::split_line_ending(line).0.to_string()
                })?;
            let (target, _) = parse_reading_task_line(&line)?;
            Some((task.clone(), line, target))
        })
        .collect();
    if readable.is_empty() {
        return report;
    }
    let route_of = |path: &Path| {
        path.file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_string()
    };
    for (task, line, target) in &readable {
        let route = route_of(&task.dest_path);
        if !is_root_note(&task.dest_path) {
            report.warnings.push(format!(
                "reference {stem}: destination {route} is not a vault-root file; leaving parent: for the scan to repair",
                stem = ref_note_stem(target, snapshot_notes, postimages),
                route = display_route(&task.dest_path),
            ));
            continue;
        }
        let Some(ref_path) =
            resolve_ref_link(target, snapshot_notes, postimages)
        else {
            continue;
        };
        let ref_stem = ref_path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_string();
        let claimants =
            collect_claimants(&ref_path, snapshot_notes, postimages);
        let selection = select_for_ref(&claimants, &[], None);
        if selection
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "multiple_open_ref_tasks")
        {
            let detail = selection
                .diagnostics
                .iter()
                .find(|diagnostic| diagnostic.code == "multiple_open_ref_tasks")
                .map(|diagnostic| diagnostic.detail.as_str())
                .unwrap_or("several open reading tasks claim this ref");
            report.warnings.push(format!(
                "reference {ref_stem}: {detail}; leaving parent: for the scan to repair"
            ));
            continue;
        }
        let dest_forward = forward_slashes(&task.dest_path);
        let winner_is_moved = matches!(&selection.task, Some(Selected::V2(winner))
            if winner.path == dest_forward
                && winner.block_id.as_deref() == Some(task.block_id.as_str()));
        if !winner_is_moved {
            if task_is_closed(line) && claimants.len() == 1 {
                // A lone closed reading task routed home stays owned by
                // its reference: fall through and update.
            } else {
                report.warnings.push(format!(
                    "reference {ref_stem}: the moved task is not the selected reading task; leaving parent: for the scan to repair"
                ));
                continue;
            }
        }
        if task_is_closed(line) && claimants.len() > 1 {
            report.warnings.push(format!(
                "reference {ref_stem}: the moved reading task is closed and other claimants exist; leaving parent: for the scan to repair"
            ));
            continue;
        }
        let current = postimages
            .get(&ref_path)
            .or_else(|| snapshot_notes.get(&ref_path))
            .cloned()
            .unwrap_or_default();
        match apply_residence_text(
            &current,
            line,
            &route,
            task.old_block_id.as_deref(),
        ) {
            ResidenceOutcome::Updated {
                contents,
                parent_before,
                embed_updated,
            } => {
                postimages.insert(ref_path.clone(), contents);
                let updated = postimages
                    .get(&ref_path)
                    .map(String::as_str)
                    .unwrap_or(&current);
                let title = ref_note_title(updated, &task.title);
                report.updates.push(RefParentUpdate {
                    note: ref_path,
                    from: parent_before,
                    to: route,
                    block_id: task.block_id.clone(),
                    embed_updated,
                    title,
                });
            }
            ResidenceOutcome::Unchanged => {}
            ResidenceOutcome::Skipped { reason } => {
                if reason == REASON_EMBED_DISAGREE {
                    let embed_id = managed_embed_block_id(&current)
                        .unwrap_or_else(|| "?".to_string());
                    report.warnings.push(format!(
                        "reference {ref_stem}: managed embed names ^{embed_id}, not ^{block_id}; leaving parent: for the scan to repair",
                        block_id = task.block_id,
                    ));
                }
            }
        }
    }
    report
        .updates
        .sort_by(|left, right| left.note.cmp(&right.note));
    report
}

/// Pure text rule: rewrite one reference note for a moved task line.
///
/// `moved_line` is the destination-postimage root line, `route` the new
/// residence route, `old_block_id` the pre-rename ID when the engine
/// renamed the block. Returns the rewritten note or a stable skip reason.
pub(crate) fn apply_residence_text(
    ref_note_contents: &str,
    moved_line: &str,
    route: &str,
    old_block_id: Option<&str>,
) -> ResidenceOutcome {
    let Some((_, block_id)) = parse_reading_task_line(moved_line) else {
        return ResidenceOutcome::Skipped {
            reason: REASON_NOT_READING_TASK,
        };
    };
    apply_residence_projection(
        ref_note_contents,
        route,
        &block_id,
        old_block_id,
    )
}

/// Apply the same owned parent/embed projection after a caller has already
/// resolved the reference identity. The explicit reparent facade uses this
/// for legacy task lines that the generic mover intentionally does not
/// recognize as `#ref` roots.
pub(crate) fn apply_residence_projection(
    ref_note_contents: &str,
    route: &str,
    block_id: &str,
    old_block_id: Option<&str>,
) -> ResidenceOutcome {
    apply_residence_projection_routes(
        ref_note_contents,
        route,
        route,
        block_id,
        old_block_id,
    )
}

/// Same parent/embed projection with a distinct embed-note route.
///
/// Live callers keep [`apply_residence_projection`], which uses one route
/// for both. Archive reparent passes the live parent as `parent_route` and
/// the destination archive path without `.md` as `embed_route`.
pub(crate) fn apply_residence_projection_routes(
    ref_note_contents: &str,
    parent_route: &str,
    embed_route: &str,
    block_id: &str,
    old_block_id: Option<&str>,
) -> ResidenceOutcome {
    let effective_old = old_block_id.filter(|old| *old != block_id);
    let body_start = match frontmatter_end(ref_note_contents) {
        Some(end) => end,
        None => {
            if starts_with_frontmatter_opener(ref_note_contents) {
                return ResidenceOutcome::Skipped {
                    reason: REASON_UNCLOSED_FRONTMATTER,
                };
            }
            // No frontmatter at all: fall through and create it.
            usize::MAX
        }
    };
    // The embed confirms the relationship before any write: it must be
    // missing (healed below) or name this task's block. Any other block
    // disagrees and refuses the whole update.
    let body_text = body_slice(ref_note_contents, body_start);
    match find_managed_embed(&body_text) {
        Some(found)
            if found.block_id != block_id
                && Some(found.block_id.as_str()) != effective_old =>
        {
            return ResidenceOutcome::Skipped {
                reason: REASON_EMBED_DISAGREE,
            };
        }
        _ => {}
    }
    let ending = if ref_note_contents.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut lines = yaml_spans::split_lines(ref_note_contents);
    let mut parent_before: Option<String> = None;
    let mut parent_changed = false;
    // First body-line index: the embed slot never crosses frontmatter, so
    // a `#` comment inside frontmatter must not read as the note's H1.
    let mut body_index;
    if body_start == usize::MAX {
        let bom = ref_note_contents
            .starts_with('\u{feff}')
            .then_some("\u{feff}")
            .unwrap_or_default();
        let stripped = ref_note_contents
            .strip_prefix('\u{feff}')
            .unwrap_or(ref_note_contents);
        let mut created = String::with_capacity(
            ref_note_contents.len() + parent_route.len() + 32,
        );
        created.push_str(bom);
        created.push_str("---");
        created.push_str(ending);
        created.push_str(&format!("parent: \"[[{parent_route}]]\""));
        created.push_str(ending);
        created.push_str("---");
        created.push_str(ending);
        created.push_str(stripped);
        lines = yaml_spans::split_lines(&created);
        parent_changed = true;
        body_index = 3;
    } else {
        let close = body_start;
        match set_parent_value(&mut lines, 1, close, parent_route, ending) {
            ParentEdit::Changed { before } => {
                parent_before = before;
                parent_changed = true;
            }
            ParentEdit::Unchanged { before } => {
                parent_before = before;
            }
            ParentEdit::Skipped { reason } => {
                return ResidenceOutcome::Skipped { reason };
            }
        }
        body_index = close + 1;
    }
    body_index = body_index.min(lines.len());
    let embed_updated =
        heal_embed_slot(&mut lines, body_index, embed_route, block_id);
    if !parent_changed && !embed_updated {
        return ResidenceOutcome::Unchanged;
    }
    ResidenceOutcome::Updated {
        contents: yaml_spans::join_lines(&lines),
        parent_before,
        embed_updated,
    }
}

/// Update only the frontmatter `parent:` scalar, preserving every unrelated
/// byte. Used for frontmatter-owned references and same-parent repairs.
pub(crate) fn edit_parent_only(
    contents: &str,
    route: &str,
) -> Result<(String, Option<String>), &'static str> {
    let body_start = match frontmatter_end(contents) {
        Some(end) => end,
        None if starts_with_frontmatter_opener(contents) => {
            return Err(REASON_UNCLOSED_FRONTMATTER);
        }
        None => usize::MAX,
    };
    let ending = if contents.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut lines = yaml_spans::split_lines(contents);
    if body_start == usize::MAX {
        let bom = contents
            .starts_with('\u{feff}')
            .then_some("\u{feff}")
            .unwrap_or_default();
        let stripped = contents.strip_prefix('\u{feff}').unwrap_or(contents);
        let mut created =
            String::with_capacity(contents.len() + route.len() + 32);
        created.push_str(bom);
        created.push_str("---");
        created.push_str(ending);
        created.push_str(&format!("parent: \"[[{route}]]\""));
        created.push_str(ending);
        created.push_str("---");
        created.push_str(ending);
        created.push_str(stripped);
        return Ok((created, None));
    }
    let before =
        match set_parent_value(&mut lines, 1, body_start, route, ending) {
            ParentEdit::Changed { before }
            | ParentEdit::Unchanged { before } => before,
            ParentEdit::Skipped { reason } => return Err(reason),
        };
    Ok((yaml_spans::join_lines(&lines), before))
}

/// Where a reference note says its reading task is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct StatedResidence {
    /// The one note `parent:` names, without its brackets.
    pub parent: Option<String>,
    pub embed: Option<ManagedEmbed>,
}

pub(crate) fn stated_residence(contents: &str) -> StatedResidence {
    let Some(end) = frontmatter_end(contents) else {
        return StatedResidence::default();
    };
    let lines = yaml_spans::split_lines(contents);
    StatedResidence {
        parent: top_level_scalar(&lines, end, "parent")
            .map(|(_, value)| normalize_parent_scalar(&value))
            .filter(|parent| !parent.is_empty()),
        embed: find_managed_embed(&body_slice(contents, end)),
    }
}

/// The note with this `status:`, or `None` when it has no such line to change.
/// Everything else keeps its bytes.
pub(crate) fn with_status(contents: &str, status: &str) -> Option<String> {
    let end = frontmatter_end(contents)?;
    let mut lines = yaml_spans::split_lines(contents);
    let (index, value) = top_level_scalar(&lines, end, "status")?;
    if unquote_scalar(&value) == status {
        return Some(contents.to_string());
    }
    let line = &lines[index].text;
    let colon = yaml_spans::mapping_colon(line, 0)?;
    let after = &line[colon + 1..];
    let (_, comment) = yaml_spans::split_comment(after);
    lines[index].text = format!(
        "{}{}{status}{}{comment}",
        &line[..=colon],
        yaml_spans::gap_after_colon(after),
        yaml_spans::whitespace_before_comment(after),
    );
    Some(yaml_spans::join_lines(&lines))
}

/// The line and value of a key that the frontmatter has once, on one line.
fn top_level_scalar(
    lines: &[yaml_spans::Line],
    end: usize,
    key: &str,
) -> Option<(usize, String)> {
    let mut found = lines
        .iter()
        .enumerate()
        .take(end)
        .skip(1)
        .filter(|(_, line)| {
            yaml_spans::indentation(&line.text) == 0
                && !yaml_spans::blank_or_comment(&line.text)
        })
        .filter_map(|(index, line)| {
            let colon = yaml_spans::mapping_colon(&line.text, 0)?;
            (line.text[..colon].trim() == key).then(|| {
                let after = &line.text[colon + 1..];
                let (value, _) = yaml_spans::split_comment(after);
                (index, value.trim().to_string())
            })
        });
    let first = found.next()?;
    let is_plain = !first.1.is_empty()
        && !first.1.starts_with(['|', '>', '&', '*', '{'])
        && (!first.1.starts_with('[') || first.1.starts_with("[["));
    (is_plain && found.next().is_none()).then_some(first)
}

/// True when the moved root line is a v2 reading task: the exact `#ref`
/// token, a trailing `^ref-...` block ID, and a first wikilink target.
/// Returns that raw target and block ID.
fn parse_reading_task_line(line: &str) -> Option<(String, String)> {
    if !has_ref_token(line) {
        return None;
    }
    let block_id = collect_done::trailing_block_id_in_line(line)?;
    if !block_id.starts_with("ref-") {
        return None;
    }
    let span = task_dependencies::raw_wikilink_spans(line)
        .into_iter()
        .next()?;
    let target = wikilink_note(line, &span)?;
    Some((target.to_string(), block_id))
}

/// The note a wikilink names, without its heading, block, or alias.
pub(crate) fn wikilink_note<'a>(
    line: &'a str,
    span: &task_dependencies::WikilinkSpan,
) -> Option<&'a str> {
    let inside = line.get(span.open + 2..span.end - 2)?;
    let target = inside.split(['|', '#']).next()?.trim();
    (!target.is_empty()).then_some(target)
}

fn task_is_closed(moved_line: &str) -> bool {
    let stripped = ref_tasks::strip_blockquote_prefix(moved_line);
    ref_tasks::task_mark(stripped).is_some_and(|mark| !is_open_mark(mark))
}

fn is_root_note(path: &Path) -> bool {
    path.parent()
        .is_none_or(|parent| parent.as_os_str().is_empty())
}

fn forward_slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn display_route(path: &Path) -> String {
    forward_slashes(path)
        .strip_suffix(".md")
        .unwrap_or(&forward_slashes(path))
        .to_string()
}

fn ref_note_stem(
    target: &str,
    snapshot_notes: &BTreeMap<PathBuf, String>,
    postimages: &BTreeMap<PathBuf, String>,
) -> String {
    resolve_ref_link(target, snapshot_notes, postimages)
        .and_then(|path| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| target.to_string())
}

/// Resolve a reading-task link target to its `ref/` note path.
pub(crate) fn resolve_ref_link(
    target: &str,
    snapshot_notes: &BTreeMap<PathBuf, String>,
    postimages: &BTreeMap<PathBuf, String>,
) -> Option<PathBuf> {
    let target = target.trim();
    if target.is_empty() {
        return None;
    }
    let exists = |path: &Path| {
        snapshot_notes.contains_key(path) || postimages.contains_key(path)
    };
    if target.contains('/') || target.contains('\\') {
        let relative = vault_links::target_to_markdown_path(target)?;
        if relative
            .components()
            .next()
            .and_then(|component| component.as_os_str().to_str())
            != Some("ref")
        {
            return None;
        }
        if exists(&relative) {
            return Some(relative);
        }
        let lowered = relative.to_string_lossy().to_ascii_lowercase();
        let mut hits = snapshot_notes
            .keys()
            .chain(postimages.keys())
            .filter(|path| {
                path.to_string_lossy().to_ascii_lowercase() == lowered
            })
            .collect::<Vec<_>>();
        hits.sort();
        hits.dedup();
        return hits.first().map(|path| (*path).clone());
    }
    let mut hits = snapshot_notes
        .keys()
        .chain(postimages.keys())
        .filter(|path| {
            path.components()
                .next()
                .and_then(|component| component.as_os_str().to_str())
                == Some("ref")
                && path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| stem.eq_ignore_ascii_case(target))
        })
        .collect::<Vec<_>>();
    hits.sort();
    hits.dedup();
    if hits.len() == 1 {
        return Some(hits[0].clone());
    }
    None
}

/// Every non-archived open-or-closed claimant for one ref note, for the
/// shared [`select_for_ref`] gate.
fn collect_claimants(
    ref_path: &Path,
    snapshot_notes: &BTreeMap<PathBuf, String>,
    postimages: &BTreeMap<PathBuf, String>,
) -> Vec<LocatedRefTask> {
    let mut paths: BTreeSet<&PathBuf> = BTreeSet::new();
    paths.extend(snapshot_notes.keys());
    paths.extend(postimages.keys());
    let mut claimants = Vec::new();
    for path in paths {
        if task_dependencies::is_archive_path(path) {
            continue;
        }
        let contents = postimages
            .get(path)
            .or_else(|| snapshot_notes.get(path))
            .map(String::as_str)
            .unwrap_or("");
        let facts = ref_tasks::parse_task_file_fact(contents);
        for candidate in &facts.candidates {
            let resolved = candidate.target_raw.as_deref().and_then(|target| {
                resolve_ref_link(target, snapshot_notes, postimages)
            });
            if resolved.as_deref() != Some(ref_path) {
                continue;
            }
            let forward = forward_slashes(path);
            let is_root = is_root_note(path);
            claimants.push(LocatedRefTask {
                path: forward,
                line_index: candidate.line_index,
                line: candidate.raw.clone(),
                mark: candidate.mark,
                block_id: collect_done::trailing_block_id_in_line(
                    &candidate.raw,
                ),
                archived: false,
                residence: is_root.then(|| {
                    path.file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or_default()
                        .to_string()
                }),
                closed_on: None,
                in_capture_target: false,
                queued: None,
            });
        }
    }
    claimants.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(left.line_index.cmp(&right.line_index))
    });
    claimants
}

pub(crate) fn ref_note_title(current: &str, fallback: &str) -> String {
    let title = markdown::strictly_closed_frontmatter_end(
        &current.lines().collect::<Vec<_>>(),
    )
    .and_then(|_| {
        crate::native::projects::parse_frontmatter(current).and_then(
            |frontmatter| {
                crate::native::projects::frontmatter_value(
                    &frontmatter,
                    "title",
                )
                .map(|value| {
                    crate::native::projects::trim_yaml_scalar(value.trim())
                        .to_string()
                })
            },
        )
    })
    .filter(|title| !title.is_empty());
    title.unwrap_or_else(|| fallback.to_string())
}

fn managed_embed_block_id(contents: &str) -> Option<String> {
    let body = match frontmatter_end(contents) {
        Some(end) => body_slice(contents, end),
        None if starts_with_frontmatter_opener(contents) => return None,
        None => contents.to_string(),
    };
    find_managed_embed(&body).map(|found| found.block_id)
}

/// Byte index of the first body line, or `None` without strictly closed
/// frontmatter. Line-based so CRLF documents keep their endings.
fn frontmatter_end(contents: &str) -> Option<usize> {
    let logical: Vec<&str> = contents.split_inclusive('\n').collect();
    let logical: Vec<&str> = logical
        .iter()
        .map(|line| collect_done::split_line_ending(line).0)
        .collect();
    markdown::strictly_closed_frontmatter_end(&logical)
}

fn starts_with_frontmatter_opener(contents: &str) -> bool {
    let mut lines = contents.split_inclusive('\n');
    match lines.next() {
        Some(first) => {
            let text = collect_done::split_line_ending(first).0;
            text.strip_prefix('\u{feff}').unwrap_or(text).trim_end() == "---"
        }
        None => false,
    }
}

fn body_slice(contents: &str, front_end: usize) -> String {
    if front_end == usize::MAX {
        return contents.to_string();
    }
    let lines: Vec<&str> = contents.split_inclusive('\n').collect();
    lines.get(front_end + 1..).unwrap_or(&[]).concat()
}

enum ParentEdit {
    Changed { before: Option<String> },
    Unchanged { before: Option<String> },
    Skipped { reason: &'static str },
}

/// Set the top-level `parent:` scalar between frontmatter lines
/// `1..close`, preserving key order, gaps, comments, and endings.
fn set_parent_value(
    lines: &mut Vec<yaml_spans::Line>,
    open: usize,
    close: usize,
    route: &str,
    ending: &str,
) -> ParentEdit {
    let mut matches = Vec::new();
    let mut fuzzy = false;
    for index in open..close.min(lines.len()) {
        let Some(line) = lines.get(index) else {
            continue;
        };
        if yaml_spans::indentation(&line.text) != 0
            || yaml_spans::blank_or_comment(&line.text)
        {
            continue;
        }
        let Some(colon) = yaml_spans::mapping_colon(&line.text, 0) else {
            continue;
        };
        let key = line.text[..colon].trim();
        if key == "parent" {
            matches.push(index);
        } else if key.eq_ignore_ascii_case("parent") {
            fuzzy = true;
        }
    }
    if matches.len() > 1 {
        return ParentEdit::Skipped {
            reason: REASON_AMBIGUOUS_PARENT,
        };
    }
    let quoted = format!("\"[[{route}]]\"");
    if let Some(&index) = matches.first() {
        let colon = yaml_spans::mapping_colon(&lines[index].text, 0)
            .expect("parent line has a mapping colon");
        let key_part = lines[index].text[..=colon].to_string();
        let after = lines[index].text[colon + 1..].to_string();
        let (value, comment) = yaml_spans::split_comment(&after);
        let current = value.trim();
        if current.is_empty() {
            // An empty scalar is missing; indented children make it a list.
            let mut child = index + 1;
            while child < close.min(lines.len()) {
                let text = &lines[child].text;
                if yaml_spans::blank_or_comment(text) {
                    child += 1;
                    continue;
                }
                break;
            }
            if child < close.min(lines.len())
                && yaml_spans::indentation(&lines[child].text) > 0
            {
                return ParentEdit::Skipped {
                    reason: REASON_LIST_PARENT,
                };
            }
            let (_, trailing) = yaml_spans::split_comment(&after);
            let gap = if value.chars().any(|cell| cell == ' ' || cell == '\t') {
                yaml_spans::gap_after_colon(&after).to_string()
            } else {
                " ".to_string()
            };
            lines[index].text = format!("{key_part}{gap}{quoted}{trailing}");
            return ParentEdit::Changed { before: None };
        }
        // A bare `[[route]]` scalar is the wikilink form, not a flow
        // list; anything comma-separated or block-shaped stays a refusal
        // so a list value is never collapsed to one residence.
        let bare = unquote_scalar(current);
        let single_wikilink = bare.starts_with("[[") && bare.ends_with("]]");
        if bare.contains(',')
            || bare.starts_with('|')
            || bare.starts_with('>')
            || (bare.starts_with('[') && !single_wikilink)
        {
            return ParentEdit::Skipped {
                reason: REASON_LIST_PARENT,
            };
        }
        let before = normalize_parent_scalar(current);
        if before == route {
            return ParentEdit::Unchanged {
                before: if before.is_empty() {
                    None
                } else {
                    Some(before)
                },
            };
        }
        let gap = yaml_spans::gap_after_colon(&after);
        let whitespace = yaml_spans::whitespace_before_comment(&after);
        lines[index].text =
            format!("{key_part}{gap}{quoted}{whitespace}{comment}");
        return ParentEdit::Changed {
            before: if before.is_empty() {
                None
            } else {
                Some(before)
            },
        };
    }
    if fuzzy {
        return ParentEdit::Skipped {
            reason: REASON_AMBIGUOUS_PARENT,
        };
    }
    lines_insert(
        lines,
        close.min(lines.len()),
        yaml_spans::Line {
            text: format!("parent: {quoted}"),
            ending: ending.to_string(),
        },
    );
    ParentEdit::Changed { before: None }
}

fn lines_insert(
    lines: &mut Vec<yaml_spans::Line>,
    index: usize,
    line: yaml_spans::Line,
) {
    let at = index.min(lines.len());
    lines.insert(at, line);
}

/// Strip one matching quote pair and surrounding whitespace.
fn unquote_scalar(value: &str) -> &str {
    let mut text = value.trim();
    if text.len() >= 2 {
        let bytes = text.as_bytes();
        if (bytes[0] == b'"' && bytes[text.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[text.len() - 1] == b'\'')
        {
            text = text[1..text.len() - 1].trim();
        }
    }
    text
}

/// Normalize one scalar `parent:` value to its route: strip quotes, the
/// `[[...]]` wrapper, aliases, and block fragments.
fn normalize_parent_scalar(value: &str) -> String {
    let text = unquote_scalar(value);
    let inner = text
        .strip_prefix("[[")
        .and_then(|rest| rest.strip_suffix("]]"))
        .unwrap_or(text);
    inner
        .split('|')
        .next()
        .unwrap_or("")
        .split('#')
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Heal the managed embed slot for `route`/`block_id` below `body_index`,
/// the first body line. Returns true when a line was inserted or replaced.
/// A note without an H1 keeps a missing embed: the scan owns that shape,
/// like the existing migration healer.
fn heal_embed_slot(
    lines: &mut Vec<yaml_spans::Line>,
    body_index: usize,
    route: &str,
    block_id: &str,
) -> bool {
    let expected = managed_embed_line(route, block_id);
    let texts: Vec<&str> = lines
        .iter()
        .skip(body_index)
        .map(|line| line.text.as_str())
        .collect();
    let fenced = markdown::fenced_lines(&texts, 0..texts.len());
    let h1 = texts.iter().enumerate().find_map(|(index, text)| {
        if fenced.contains(&index) {
            return None;
        }
        match markdown::atx_heading(text) {
            Some((1, _)) => Some(body_index + index),
            _ => None,
        }
    });
    let body: String = lines
        .iter()
        .skip(body_index)
        .map(|line| {
            let mut text = line.text.clone();
            text.push_str(&line.ending);
            text
        })
        .collect();
    if let Some(found) = find_managed_embed(&body) {
        if found.target == route && found.block_id == block_id {
            return false;
        }
        let at = body_index + found.line_index;
        let ending = lines
            .get(at)
            .map(|line| line.ending.clone())
            .unwrap_or_else(|| "\n".to_string());
        if let Some(slot) = lines.get_mut(at) {
            slot.text = expected;
            slot.ending = ending;
            return true;
        }
        return false;
    }
    let Some(h1) = h1 else {
        return false;
    };
    let ending = lines
        .get(h1)
        .map(|line| line.ending.clone())
        .unwrap_or_else(|| "\n".to_string());
    let blank = || yaml_spans::Line {
        text: String::new(),
        ending: ending.clone(),
    };
    // Mirror the migration healer: blanks wrap the embed exactly once.
    if lines
        .get(h1 + 1)
        .is_none_or(|line| !line.text.trim().is_empty())
    {
        lines_insert(lines, h1 + 1, blank());
    }
    if lines
        .get(h1 + 2)
        .is_none_or(|line| line.text.trim() != expected)
    {
        lines_insert(
            lines,
            h1 + 2,
            yaml_spans::Line {
                text: expected,
                ending: ending.clone(),
            },
        );
    } else {
        return false;
    }
    if lines
        .get(h1 + 3)
        .is_none_or(|line| !line.text.trim().is_empty())
    {
        lines_insert(lines, h1 + 3, blank());
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const VECTORS: &str =
        include_str!("../../tests/fixtures/ref_residence/vectors.json");

    fn moved(dest: &str, line: usize, block: &str) -> MovedReadingTask {
        MovedReadingTask {
            dest_path: PathBuf::from(dest),
            dest_line: line,
            block_id: block.to_string(),
            old_block_id: None,
            title: "Paper".to_string(),
        }
    }

    fn embed_line(contents: &str) -> Option<String> {
        let end = frontmatter_end(contents).unwrap_or(0);
        let body = if starts_with_frontmatter_opener(contents) {
            body_slice(contents, end)
        } else {
            contents.to_string()
        };
        find_managed_embed(&body).map(|found| {
            format!(
                "![[{target}#^{id}]]",
                target = found.target,
                id = found.block_id
            )
        })
    }

    #[test]
    fn golden_vectors_pin_the_pure_text_rule() {
        let vectors: Value =
            serde_json::from_str(VECTORS).expect("vectors.json parses");
        let cases = vectors["cases"].as_array().expect("cases array");
        assert!(!cases.is_empty(), "vectors carry at least one case");
        for case in cases {
            let id = case["id"].as_str().expect("case id");
            let ref_note = case["ref_note"].as_str().expect("ref_note");
            let task_line = case["task_line"].as_str().expect("task_line");
            let route = case["route"].as_str().expect("route");
            let old_block_id =
                case["old_block_id"].as_str().map(str::to_string);
            let expected = &case["expected"];
            let outcome = apply_residence_text(
                ref_note,
                task_line,
                route,
                old_block_id.as_deref(),
            );
            let expected_outcome =
                expected["outcome"].as_str().expect("outcome");
            match outcome {
                ResidenceOutcome::Updated {
                    contents,
                    parent_before,
                    embed_updated,
                } => {
                    assert_eq!(
                        expected_outcome, "updated",
                        "{id}: expected {expected_outcome}, rule updated"
                    );
                    assert_eq!(
                        Some(contents.as_str()),
                        expected["note_after"].as_str(),
                        "{id}: rewritten note bytes"
                    );
                    assert_eq!(
                        parent_before.as_deref(),
                        expected["parent_before"].as_str(),
                        "{id}: parent_before"
                    );
                    assert_eq!(
                        expected["parent_after"].as_str(),
                        Some(route),
                        "{id}: parent_after is the route"
                    );
                    assert_eq!(
                        embed_line(ref_note).as_deref(),
                        expected["embed_before"].as_str(),
                        "{id}: embed_before"
                    );
                    assert_eq!(
                        embed_line(&contents).as_deref(),
                        expected["embed_after"].as_str(),
                        "{id}: embed_after"
                    );
                    assert_eq!(
                        embed_updated,
                        expected["embed_updated"].as_bool().unwrap_or(false),
                        "{id}: embed_updated"
                    );
                }
                ResidenceOutcome::Unchanged => {
                    assert_eq!(
                        expected_outcome, "unchanged",
                        "{id}: expected {expected_outcome}, rule was unchanged"
                    );
                }
                ResidenceOutcome::Skipped { reason } => {
                    assert_eq!(
                        expected_outcome, "skipped",
                        "{id}: expected {expected_outcome}, rule skipped"
                    );
                    assert_eq!(
                        Some(reason),
                        expected["reason"].as_str(),
                        "{id}: skip reason"
                    );
                }
            }
        }
    }

    fn area_note(body: &str) -> String {
        format!("---\ntype: [[area]]\n---\n{body}")
    }

    fn vault(
        with_task_in_dest: bool,
        extra: Option<(&str, &str)>,
    ) -> (BTreeMap<PathBuf, String>, BTreeMap<PathBuf, String>) {
        let task =
            "- [ ] #task #ref [[ref/papers/paper|Paper]] [created::2026-12-01] ^ref-paper\n";
        let source_body = if with_task_in_dest {
            "## Tasks\n".to_string()
        } else {
            format!("## Tasks\n\n{task}")
        };
        let dest_body = if with_task_in_dest {
            format!("## Tasks\n\n{task}")
        } else {
            "## Tasks\n".to_string()
        };
        let ref_note = "---\ntitle: Paper\nparent: \"[[bob]]\"\n---\n# Paper\n\n![[bob#^ref-paper]]\n";
        let mut snapshot = BTreeMap::from([
            (PathBuf::from("bob.md"), area_note(&source_body)),
            (PathBuf::from("sase_blog.md"), area_note("## Tasks\n")),
            (PathBuf::from("ref/papers/paper.md"), ref_note.to_string()),
        ]);
        let mut postimages = BTreeMap::from([
            (PathBuf::from("bob.md"), area_note("## Tasks\n")),
            (PathBuf::from("sase_blog.md"), area_note(&dest_body)),
            (PathBuf::from("ref/papers/paper.md"), ref_note.to_string()),
        ]);
        if let Some((path, contents)) = extra {
            snapshot.insert(PathBuf::from(path), contents.to_string());
            postimages.insert(PathBuf::from(path), contents.to_string());
        }
        (snapshot, postimages)
    }

    #[test]
    fn orchestration_updates_parent_and_embed_for_one_claimant() {
        let (snapshot, mut postimages) = vault(true, None);
        // The moved line is dest line 6: three frontmatter lines,
        // `## Tasks`, a blank, then the task.
        let report = plan_residence_updates(
            &snapshot,
            &mut postimages,
            &[moved("sase_blog.md", 6, "ref-paper")],
        );
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(report.updates.len(), 1);
        let update = &report.updates[0];
        assert_eq!(update.note, PathBuf::from("ref/papers/paper.md"));
        assert_eq!(update.from.as_deref(), Some("bob"));
        assert_eq!(update.to, "sase_blog");
        assert!(update.embed_updated);
        let rewritten = postimages
            .get(&PathBuf::from("ref/papers/paper.md"))
            .expect("ref postimage");
        assert!(rewritten.contains("parent: \"[[sase_blog]]\""));
        assert!(rewritten.contains("![[sase_blog#^ref-paper]]"));
    }

    #[test]
    fn orchestration_refuses_a_second_open_claimant() {
        let other = "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task #ref [[ref/papers/paper|Paper]] [created::2026-12-01] ^ref-paper\n";
        let (snapshot, mut postimages) = vault(true, Some(("other.md", other)));
        let report = plan_residence_updates(
            &snapshot,
            &mut postimages,
            &[moved("sase_blog.md", 6, "ref-paper")],
        );
        assert!(report.updates.is_empty());
        assert_eq!(report.warnings.len(), 1);
        assert!(
            report.warnings[0].contains("2 open reading tasks claim this ref"),
            "{}",
            report.warnings[0]
        );
        let untouched = postimages
            .get(&PathBuf::from("ref/papers/paper.md"))
            .expect("ref postimage");
        assert!(untouched.contains("parent: \"[[bob]]\""));
    }

    #[test]
    fn orchestration_refuses_a_nested_destination() {
        let (snapshot, mut postimages) = vault(true, None);
        let nested = postimages
            .remove(&PathBuf::from("sase_blog.md"))
            .expect("dest postimage");
        postimages.insert(PathBuf::from("projects/nested.md"), nested);
        let report = plan_residence_updates(
            &snapshot,
            &mut postimages,
            &[moved("projects/nested.md", 6, "ref-paper")],
        );
        assert!(report.updates.is_empty());
        assert_eq!(report.warnings.len(), 1);
        assert!(
            report.warnings[0].contains("not a vault-root file"),
            "{}",
            report.warnings[0]
        );
    }

    #[test]
    fn trigger_needs_ref_token_ref_id_and_link() {
        assert!(parse_reading_task_line(
            "- [ ] #task #ref [[ref/papers/p|P]] ^ref-p"
        )
        .is_some());
        // Loose link in an ordinary task: not a reading task.
        assert!(parse_reading_task_line(
            "- [ ] #task [[ref/papers/p|P]] ^note-1"
        )
        .is_none());
        // Follow-up: wrong ID prefix.
        assert!(parse_reading_task_line(
            "- [ ] #task #ref [[ref/papers/p|🔖]] ^h-abc"
        )
        .is_none());
        // Case-insensitive token still counts.
        assert!(parse_reading_task_line(
            "- [ ] #task #Ref [[ref/papers/p|P]] ^ref-p"
        )
        .is_some());
    }

    #[test]
    fn normalize_parent_scalar_strips_wrappers() {
        for (raw, expected) in [
            ("\"[[sase]]\"", "sase"),
            ("[[sase]]", "sase"),
            ("'[[sase|Alias]]'", "sase"),
            ("sase", "sase"),
            ("[[sase#^ref-x]]", "sase"),
        ] {
            assert_eq!(normalize_parent_scalar(raw), expected);
        }
    }

    #[test]
    fn parent_only_edit_preserves_crlf_comments_and_key_order() {
        let before = "---\r\ntitle: Paper # keep title\r\nparent: \"[[old]]\" # keep parent comment\r\nstatus: ready\r\n---\r\n# Paper\r\n";
        let (after, parent) = edit_parent_only(before, "new/route").unwrap();
        assert_eq!(parent.as_deref(), Some("old"));
        assert_eq!(
            after,
            "---\r\ntitle: Paper # keep title\r\nparent: \"[[new/route]]\" # keep parent comment\r\nstatus: ready\r\n---\r\n# Paper\r\n"
        );
    }

    #[test]
    fn parent_only_edit_refuses_ambiguous_list_and_unclosed_frontmatter() {
        assert_eq!(
            edit_parent_only(
                "---\nparent: [[old]]\nparent: [[other]]\n---\n",
                "new"
            )
            .unwrap_err(),
            REASON_AMBIGUOUS_PARENT
        );
        assert_eq!(
            edit_parent_only("---\nparent:\n  - old\n---\n", "new")
                .unwrap_err(),
            REASON_LIST_PARENT
        );
        assert_eq!(
            edit_parent_only("---\nparent: [[old]]\n", "new").unwrap_err(),
            REASON_UNCLOSED_FRONTMATTER
        );
    }

    #[test]
    fn parent_only_edit_keeps_unchanged_bytes() {
        let before = "---\ntitle: Paper\nparent: \"[[same]]\"\n---\n# Paper\n";
        let (after, parent) = edit_parent_only(before, "same").unwrap();
        assert_eq!(after, before);
        assert_eq!(parent.as_deref(), Some("same"));
    }
}
