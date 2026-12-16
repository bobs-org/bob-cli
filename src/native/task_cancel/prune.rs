//! Pure immediate-semantics Pomodoro link pruning (`docs/task-relations.md` §17).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::native::{
    pomodoro::pomodoros_section_range,
    task_status_hooks::{after_list_marker, logical_lines, scan_pomodoros},
    vault_links::NoteIndex,
};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TaskIdentity {
    pub(crate) path: PathBuf,
    pub(crate) block_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PruneResult {
    pub(crate) content: Option<String>,
    pub(crate) changed: bool,
    pub(crate) removed_link_count: usize,
    pub(crate) removed_bullet_count: usize,
    pub(crate) removed_entry_count: usize,
    pub(crate) unresolved_count: usize,
    /// Every matched live link in an open Pomodoro, with its insertion
    /// position in `content`. Callers that replace a retired link can keep
    /// the offer at the exact slot even when pruning removed earlier lines.
    pub(crate) removed_slots: Vec<PrunedLinkSlot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PrunedLinkSlot {
    pub(crate) task: TaskIdentity,
    pub(crate) entry_index: usize,
    pub(crate) original_line: usize,
    /// Stable ledger-header identity used to rebase after other staged writes.
    pub(crate) entry_context: String,
    pub(crate) entry_ordinal: usize,
    /// Retained lines before this slot, relative to its pruned entry header.
    /// Includes plain notes, which are absent from the linked-bullet scan.
    pub(crate) retained_lines_before: usize,
    pub(crate) indentation: String,
}

#[derive(Debug, Clone)]
struct Match {
    start: usize,
    end: usize,
    bullet_line: usize,
    subtree_end: usize,
    dedicated: bool,
    task: TaskIdentity,
    entry_index: usize,
    indentation: String,
    display_text: Option<String>,
}

pub(crate) fn prune_daily(
    daily_path: &Path,
    daily_content: Option<&str>,
    targets: &BTreeSet<TaskIdentity>,
    index: &NoteIndex,
) -> PruneResult {
    prune_daily_with_display_texts(
        daily_path,
        daily_content,
        targets,
        index,
        &BTreeMap::new(),
    )
}

/// Cancel callers provide the clean task text used when authored child notes
/// keep a dedicated Pomodoro link bullet. Callers that consume links without
/// this map retain the historical whole-subtree prune behavior.
pub(crate) fn prune_daily_with_display_texts(
    daily_path: &Path,
    daily_content: Option<&str>,
    targets: &BTreeSet<TaskIdentity>,
    index: &NoteIndex,
    display_texts: &BTreeMap<TaskIdentity, String>,
) -> PruneResult {
    let Some(content) = daily_content else {
        return PruneResult {
            content: None,
            changed: false,
            removed_link_count: 0,
            removed_bullet_count: 0,
            removed_entry_count: 0,
            unresolved_count: 0,
            removed_slots: Vec::new(),
        };
    };
    let lines = logical_lines(content);
    let Some(section) = pomodoros_section_range(&lines) else {
        return unchanged(content);
    };
    let model = scan_pomodoros(&lines, section);
    let mut matches = Vec::new();
    let mut unresolved = 0usize;

    for bullet in &model.bullets {
        let entry = &model.entries[bullet.entry_index];
        if !entry.open {
            continue;
        }
        for link in &bullet.links {
            if link.struck {
                continue;
            }
            let resolved =
                index.resolve(Some(daily_path), &link.reference.target);
            let identity = resolved.map(|path| TaskIdentity {
                path,
                block_id: link.reference.block_id.clone(),
            });
            let matches_target = identity
                .as_ref()
                .is_some_and(|identity| targets.contains(identity));
            if matches_target {
                let task = identity.expect("matched identity");
                matches.push(Match {
                    start: link.edit_start,
                    end: link.edit_end,
                    bullet_line: bullet.line_index,
                    subtree_end: bullet.end_line,
                    dedicated: false,
                    display_text: display_texts.get(&task).cloned(),
                    task,
                    entry_index: bullet.entry_index,
                    indentation: bullet.indentation.clone(),
                });
            } else if identity.is_none()
                && targets
                    .iter()
                    .any(|target| target.block_id == link.reference.block_id)
            {
                unresolved += 1;
            } else {
            }
        }
    }

    for matched in &mut matches {
        let Some(bullet) = model
            .bullets
            .iter()
            .find(|bullet| bullet.line_index == matched.bullet_line)
        else {
            continue;
        };
        let occurrences = &bullet.links;
        matched.dedicated = occurrences.iter().all(|link| {
            !link.struck
                && targets.contains(&TaskIdentity {
                    path: index
                        .resolve(Some(daily_path), &link.reference.target)
                        .unwrap_or_default(),
                    block_id: link.reference.block_id.clone(),
                })
        }) && is_dedicated_line(
            lines[matched.bullet_line],
            occurrences
                .iter()
                .map(|link| (link.edit_start, link.edit_end)),
        );
    }

    if matches.is_empty() {
        return PruneResult {
            unresolved_count: unresolved,
            ..unchanged(content)
        };
    }

    let mut preserved_lines = BTreeSet::new();
    for matched in &matches {
        if !matched.dedicated
            || matched
                .display_text
                .as_deref()
                .is_none_or(|text| text.trim().is_empty())
        {
            continue;
        }
        let parent_indent = leading_indentation_len(lines[matched.bullet_line]);
        let has_notes =
            (matched.bullet_line + 1..matched.subtree_end).any(|line| {
                !lines[line].trim().is_empty()
                    && leading_indentation_len(lines[line]) > parent_indent
            });
        if has_notes {
            preserved_lines.insert(matched.bullet_line);
        }
    }

    let mut deleted_lines = BTreeSet::new();
    let mut removed_bullet_count = 0usize;
    for matched in &matches {
        if !matched.dedicated
            || preserved_lines.contains(&matched.bullet_line)
            || deleted_lines.contains(&matched.bullet_line)
        {
            continue;
        }
        if (matched.bullet_line..matched.subtree_end)
            .all(|line| deleted_lines.contains(&line))
        {
            continue;
        }
        deleted_lines.extend(matched.bullet_line..matched.subtree_end);
        removed_bullet_count += 1;
    }

    let mut edits_by_line =
        BTreeMap::<usize, Vec<(usize, usize, Option<String>)>>::new();
    for matched in &matches {
        if deleted_lines.contains(&matched.bullet_line)
            || (matched.dedicated
                && !preserved_lines.contains(&matched.bullet_line))
        {
            continue;
        }
        edits_by_line.entry(matched.bullet_line).or_default().push((
            matched.start,
            matched.end,
            if preserved_lines.contains(&matched.bullet_line) {
                matched.display_text.clone()
            } else {
                None
            },
        ));
    }
    let mut segments = content
        .split_inclusive('\n')
        .map(str::to_string)
        .collect::<Vec<_>>();
    for (line_index, edits) in edits_by_line {
        let Some(segment) = segments.get_mut(line_index) else {
            continue;
        };
        let ending = line_ending(segment).to_string();
        let mut updated = logical_line(segment).to_string();
        let mut edits = edits;
        edits.sort_by(|left, right| right.0.cmp(&left.0));
        for (start, end, replacement) in edits {
            if start <= end && end <= updated.len() {
                if let Some(replacement) = replacement {
                    updated.replace_range(start..end, &replacement);
                } else {
                    updated =
                        remove_token_and_normalize_gap(&updated, start, end);
                }
            }
        }
        *segment = format!("{updated}{ending}");
    }
    let mut output = String::new();
    let mut original_to_output = vec![0usize; segments.len() + 1];
    let mut output_line = 0usize;
    for (line, segment) in segments.into_iter().enumerate() {
        original_to_output[line] = output_line;
        if !deleted_lines.contains(&line) {
            output.push_str(&segment);
            output_line += 1;
        }
    }
    let end_index = original_to_output.len() - 1;
    original_to_output[end_index] = output_line;
    let output_lines = logical_lines(&output);
    let output_section = pomodoros_section_range(&output_lines);
    let output_model =
        output_section.map(|section| scan_pomodoros(&output_lines, section));
    let removed_slots = matches
        .iter()
        .filter_map(|matched| {
            let entry = model.entries.get(matched.entry_index)?;
            let entry_ordinal = model.entries[..matched.entry_index]
                .iter()
                .filter(|candidate| candidate.context == entry.context)
                .count();
            let output_model = output_model.as_ref()?;
            let output_entry_index = output_model
                .entries
                .iter()
                .enumerate()
                .filter(|(_, candidate)| candidate.context == entry.context)
                .nth(entry_ordinal)
                .map(|(index, _)| index)?;
            let insertion_line =
                original_to_output.get(matched.bullet_line).copied()?;
            let retained_lines_before = insertion_line.saturating_sub(
                output_model.entries[output_entry_index].line_index + 1,
            );
            Some(PrunedLinkSlot {
                task: matched.task.clone(),
                entry_index: matched.entry_index,
                original_line: matched.bullet_line,
                entry_context: entry.context.clone(),
                entry_ordinal,
                retained_lines_before,
                indentation: matched.indentation.clone(),
            })
        })
        .collect();
    PruneResult {
        changed: output != content,
        content: Some(output),
        removed_link_count: matches.len(),
        removed_bullet_count,
        removed_entry_count: 0,
        unresolved_count: unresolved,
        removed_slots,
    }
}

fn unchanged(content: &str) -> PruneResult {
    PruneResult {
        content: Some(content.to_string()),
        changed: false,
        removed_link_count: 0,
        removed_bullet_count: 0,
        removed_entry_count: 0,
        unresolved_count: 0,
        removed_slots: Vec::new(),
    }
}

fn is_dedicated_line<'a>(
    line: &str,
    spans: impl Iterator<Item = (usize, usize)>,
) -> bool {
    let Some(marker_end) = after_list_marker(
        line,
        line.bytes()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count(),
    ) else {
        return false;
    };
    let mut spans = spans.collect::<Vec<_>>();
    spans.sort_by_key(|span| span.0);
    let Some((first_start, _)) = spans.first().copied() else {
        return false;
    };
    let Some((_, last_end)) = spans.last().copied() else {
        return false;
    };
    line.get(marker_end..first_start)
        .map(str::trim)
        .is_some_and(str::is_empty)
        && line
            .get(last_end..)
            .map(str::trim)
            .is_some_and(str::is_empty)
        && spans.windows(2).all(|pair| {
            line.get(pair[0].1..pair[1].0)
                .map(str::trim)
                .is_some_and(str::is_empty)
        })
}

fn leading_indentation_len(line: &str) -> usize {
    line.as_bytes()
        .iter()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count()
}

fn remove_token_and_normalize_gap(
    line: &str,
    start: usize,
    end: usize,
) -> String {
    let prefix = &line[..start];
    let suffix = &line[end..];
    let indentation = line
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    let marker_end =
        after_list_marker(line, indentation).unwrap_or(indentation);
    let first_token = line
        .get(marker_end..start)
        .is_some_and(|before| before.trim().is_empty());

    if first_token {
        let suffix = drop_leading_link_separator(suffix);
        return format!("{prefix}{}", suffix.trim_start());
    }

    if suffix.trim().is_empty() {
        return drop_trailing_link_separator(prefix, marker_end).to_string();
    }

    let (suffix, removed_separator) = drop_one_leading_link_separator(suffix);
    if removed_separator {
        return format!("{prefix}{suffix}");
    }

    let left_space = prefix.chars().last().is_some_and(char::is_whitespace);
    let right_space = suffix.chars().next().is_some_and(char::is_whitespace);
    match (left_space, right_space) {
        (true, true) => {
            format!("{} {}", prefix.trim_end(), suffix.trim_start())
        }
        (true, false) => format!("{}{}", prefix.trim_end(), suffix),
        (false, true) => format!("{}{}", prefix, suffix.trim_start()),
        (false, false) => format!("{prefix}{suffix}"),
    }
}

fn drop_leading_link_separator(text: &str) -> &str {
    let (remaining, _) = drop_one_leading_link_separator(text);
    remaining
}

fn drop_one_leading_link_separator(text: &str) -> (&str, bool) {
    let trimmed = text.trim_start_matches([' ', '\t']);
    let Some(separator) = trimmed.chars().next() else {
        return (trimmed, false);
    };
    if !matches!(separator, ',' | '·') {
        return (text, false);
    }
    let after_separator = &trimmed[separator.len_utf8()..];
    (after_separator.trim_start_matches([' ', '\t']), true)
}

fn drop_trailing_link_separator(text: &str, marker_end: usize) -> &str {
    let trimmed = text.trim_end_matches([' ', '\t']);
    let Some(separator) = trimmed.chars().next_back() else {
        return trimmed;
    };
    if !matches!(separator, ',' | '·') {
        return trimmed;
    }
    let separator_start = trimmed.len() - separator.len_utf8();
    if separator_start < marker_end {
        return trimmed;
    }
    trimmed[..separator_start].trim_end_matches([' ', '\t'])
}

fn line_ending(segment: &str) -> &str {
    if segment.ends_with("\r\n") {
        "\r\n"
    } else if segment.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

fn logical_line(segment: &str) -> &str {
    let without_lf = segment.strip_suffix('\n').unwrap_or(segment);
    without_lf.strip_suffix('\r').unwrap_or(without_lf)
}
