//! Depends-On rewrites, BLOCKS mirrors, and target `[id::]` stamping.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use super::{
    discovery::resolve_dependency_identity,
    types::{join_note_lines, MoveContext, MoveError, OpenDependent},
};
use crate::native::{
    note_tasks,
    task_dependencies::{
        self, block_link_spans, blocks as blocks_mod,
        format as dependency_format, parse as dependency_parse,
    },
    task_status_hooks,
};

/// The vault-wide id reconcile R1 projects for a resolved `(path, block)`
/// identity: the task's existing valid `[id::]`, read from the current
/// staged text, otherwise the canonical encoding. Previous-daily targets
/// without `[id::]` stay unprojected. Archive targets project their own
/// `[id::]` or the canonical id and are never stamped here.
pub(super) fn projected_dependency_id(
    staged: &BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    path: &Path,
    block: &str,
) -> Option<String> {
    if let Some(existing) = existing_task_id(staged, context, path, block) {
        return Some(existing);
    }
    if context.previous_daily == Some(path) {
        return None;
    }
    task_dependencies::dependency_id(path, block).ok()
}

fn existing_task_id(
    staged: &BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    path: &Path,
    block: &str,
) -> Option<String> {
    let contents = staged.get(path)?;
    let scan = note_tasks::scan(contents, context.task_settings);
    let line_index = scan
        .tasks()
        .iter()
        .find(|task| task.block_id.as_deref() == Some(block))
        .map(|task| task.line_index)?;
    let line = contents.lines().nth(line_index)?;
    task_status_hooks::task_metadata(line, Some(block)).task_id
}

/// Rebuild `[dependsOn::]` as reconcile R1/R4 would: projected ids of
/// kept identities in order, then unaccounted existing ids while any
/// link remains unresolved.
pub(super) fn rebuild_depends_on_ids(
    staged: &BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    ordered: &[(PathBuf, String)],
    existing: &[String],
    has_unresolved: bool,
) -> Vec<String> {
    let mut kept = Vec::new();
    let mut seen = BTreeSet::new();
    for (path, block) in ordered {
        let Some(id) = projected_dependency_id(staged, context, path, block)
        else {
            continue;
        };
        if seen.insert(id.clone()) {
            kept.push(id);
        }
    }
    if has_unresolved {
        for id in existing {
            if seen.insert(id.clone()) {
                kept.push(id.clone());
            }
        }
    }
    kept
}

/// Repoint every open dependent of `sources` (except `target`) to
/// `target` inside `staged`. Depends-On links are deduplicated by
/// resolved identity while preserving order; canonical child lines,
/// `[dependsOn::]`/`[id::]` fields, and both BLOCKS mirrors are
/// updated. Malformed dependency content is preserved untouched.
pub(crate) fn repoint_dependents(
    staged: &mut BTreeMap<PathBuf, String>,
    dependents: &[OpenDependent],
    sources: &BTreeSet<(PathBuf, String)>,
    target: &(PathBuf, String),
    context: &MoveContext<'_>,
) -> Result<(Vec<String>, Vec<String>), MoveError> {
    let mut repointed = Vec::new();
    let mut warnings = Vec::new();
    // Snapshot the index once; staged paths never change, only bytes.
    let index = context.note_index.with_additional(staged.keys().cloned());
    for dependent in dependents {
        let Some(block_id) = dependent.block_id.as_deref() else {
            return Err(MoveError::new(
                "merge_dependent_missing_id",
                format!(
                    "“{}” in {}:{} depends on a merge source but has no block id; add an id before merging",
                    dependent.description,
                    dependent.path.display(),
                    dependent.line_index + 1,
                ),
            ));
        };
        let identity = (dependent.path.clone(), block_id.to_string());
        if identity == *target {
            continue;
        }
        let Some(contents) = staged.get(&dependent.path).cloned() else {
            continue;
        };
        let lines: Vec<&str> = contents.lines().collect();
        let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
        let scan = note_tasks::scan(&contents, context.task_settings);
        let Some(task) = scan
            .tasks()
            .iter()
            .find(|task| task.block_id.as_deref() == Some(block_id))
        else {
            continue;
        };
        if !task.status_type.is_open() {
            continue;
        }
        let Some(child) = dependency_parse::dependency_child_of(
            &lines,
            &fenced,
            task.line_index,
        ) else {
            continue;
        };
        let dependency_parse::DependencyLine::Accepted { links, .. } =
            &child.parsed
        else {
            // Preserve malformed/uncertain content conservatively.
            continue;
        };
        let original_child =
            lines.get(child.line_index).unwrap_or(&"").to_string();
        let spans = block_link_spans(&original_child);
        if spans.len() != links.len() {
            return Err(MoveError::new(
                "merge_dependency_uncertain",
                format!(
                    "cannot safely repoint dependencies for ^{} in {}: parsed link spans do not match",
                    block_id,
                    dependent.path.display(),
                ),
            ));
        }
        let mut ordered: Vec<(PathBuf, String)> = Vec::new();
        let mut seen: BTreeSet<(PathBuf, String)> = BTreeSet::new();
        let mut link_texts = Vec::new();
        let mut has_unresolved = false;
        for (link, span) in links.iter().zip(&spans) {
            let Some(resolved) = resolve_dependency_identity(
                &index,
                &dependent.path,
                &link.target,
                &link.block_id,
            ) else {
                has_unresolved = true;
                link_texts.push(
                    original_child[span.full_start..span.full_end].to_string(),
                );
                warnings.push(format!(
                    "kept unresolved or ambiguous dependency [[{}#^{}]] on {}#^{}",
                    link.target,
                    link.block_id,
                    dependent.path.display(),
                    block_id,
                ));
                continue;
            };
            let mapped = if sources.contains(&resolved) {
                target.clone()
            } else {
                resolved
            };
            if seen.insert(mapped.clone()) {
                link_texts.push(dependency_format::canonical_link(
                    &mapped.0,
                    &mapped.1,
                    &dependent.path,
                    &index,
                ));
                ordered.push(mapped);
            }
        }
        // Drop the dependent's own identity if a self-edge would form;
        // the cycle validator refuses the batch first, so reaching here
        // means the self reference came from deduplication order.
        let mut note_lines: Vec<String> =
            contents.lines().map(str::to_string).collect();
        if link_texts.is_empty() {
            note_lines.remove(child.line_index);
        } else {
            note_lines[child.line_index] =
                task_status_hooks::rebuild_child_line(
                    &original_child,
                    &link_texts,
                );
        }
        // Rebuild derived fields from the kept dependency ids.
        let task_line =
            note_lines.get(task.line_index).cloned().unwrap_or_default();
        let metadata =
            task_status_hooks::task_metadata(&task_line, Some(block_id));
        let kept_field_ids = rebuild_depends_on_ids(
            staged,
            context,
            &ordered,
            &metadata.depends_on,
            has_unresolved,
        );
        // Preserve the existing task id; only the dependsOn list
        // changes. The child-line edit never touches the task line's
        // own fields, so the pre-edit metadata still holds the id.
        let updated_task_line = task_status_hooks::set_task_fields(
            &task_line,
            metadata.task_id.as_deref(),
            &kept_field_ids,
        );
        note_lines[task.line_index] = updated_task_line;
        staged.insert(
            dependent.path.clone(),
            join_note_lines(&contents, &note_lines),
        );
        // BLOCKS mirrors: detach from every source, attach to target.
        for source in sources {
            remove_blocks_entry(staged, source, &identity, context);
        }
        add_blocks_entry(staged, target, &identity, context)?;
        repointed.push(format!("{}#^{}", dependent.path.display(), block_id));
    }
    repointed.sort();
    repointed.dedup();
    warnings.sort();
    warnings.dedup();
    Ok((repointed, warnings))
}

/// Remove `dependent` from `owner`'s BLOCKS line, dropping the line when
/// it becomes empty. Malformed BLOCKS lines are left alone.
pub(crate) fn remove_blocks_entry(
    staged: &mut BTreeMap<PathBuf, String>,
    owner: &(PathBuf, String),
    dependent: &(PathBuf, String),
    context: &MoveContext<'_>,
) {
    let Some(contents) = staged.get(&owner.0).cloned() else {
        return;
    };
    let lines: Vec<&str> = contents.lines().collect();
    if lines.is_empty() {
        return;
    }
    let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
    let scan = note_tasks::scan(&contents, context.task_settings);
    let Some(task) = scan
        .tasks()
        .iter()
        .find(|task| task.block_id.as_deref() == Some(owner.1.as_str()))
    else {
        return;
    };
    let children =
        blocks_mod::blocks_children_of(&lines, &fenced, task.line_index);
    let Some(child) = children.first() else {
        return;
    };
    let blocks_mod::BlocksLine::Accepted { links, .. } = &child.parsed else {
        return;
    };
    let index = context.note_index.with_additional(staged.keys().cloned());
    let mut kept: Vec<String> = Vec::new();
    let mut removed = false;
    for link in links {
        let resolved = resolve_dependency_identity(
            &index,
            &owner.0,
            &link.target,
            &link.block_id,
        );
        if resolved.as_ref() == Some(dependent) {
            removed = true;
            continue;
        }
        kept.push(if link.target.is_empty() {
            format!("[[#^{}]]", link.block_id)
        } else {
            format!("[[{}#^{}]]", link.target, link.block_id)
        });
    }
    if !removed {
        return;
    }
    let mut note_lines: Vec<String> =
        contents.lines().map(str::to_string).collect();
    if kept.is_empty() {
        note_lines.remove(child.line_index);
    } else {
        let original = lines.get(child.line_index).unwrap_or(&"").to_string();
        let indent_len = original
            .bytes()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();
        let indent = original[..indent_len].to_string();
        note_lines[child.line_index] =
            blocks_mod::format_blocks_line(&indent, &kept);
    }
    staged.insert(owner.0.clone(), join_note_lines(&contents, &note_lines));
}

/// Add `dependent` to `owner`'s BLOCKS line, creating the line when
/// absent. Entries are deduplicated by resolved identity.
pub(crate) fn add_blocks_entry(
    staged: &mut BTreeMap<PathBuf, String>,
    owner: &(PathBuf, String),
    dependent: &(PathBuf, String),
    context: &MoveContext<'_>,
) -> Result<(), MoveError> {
    let Some(contents) = staged.get(&owner.0).cloned() else {
        return Ok(());
    };
    let lines: Vec<&str> = contents.lines().collect();
    if lines.is_empty() {
        return Ok(());
    }
    let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
    let scan = note_tasks::scan(&contents, context.task_settings);
    let Some(task) = scan
        .tasks()
        .iter()
        .find(|task| task.block_id.as_deref() == Some(owner.1.as_str()))
    else {
        return Ok(());
    };
    let index = context.note_index.with_additional(staged.keys().cloned());
    let children =
        blocks_mod::blocks_children_of(&lines, &fenced, task.line_index);
    if let Some(child) = children.first() {
        let blocks_mod::BlocksLine::Accepted { links, .. } = &child.parsed
        else {
            return Ok(());
        };
        for link in links {
            let resolved = resolve_dependency_identity(
                &index,
                &owner.0,
                &link.target,
                &link.block_id,
            );
            if resolved.as_ref() == Some(dependent) {
                return Ok(());
            }
        }
        let mut kept: Vec<String> = links
            .iter()
            .map(|link| {
                if link.target.is_empty() {
                    format!("[[#^{}]]", link.block_id)
                } else {
                    format!("[[{}#^{}]]", link.target, link.block_id)
                }
            })
            .collect();
        kept.push(dependency_format::canonical_link(
            &dependent.0,
            &dependent.1,
            &owner.0,
            &index,
        ));
        blocks_mod::sort_blocks_links(&mut kept);
        kept.dedup();
        let original = lines.get(child.line_index).unwrap_or(&"").to_string();
        let indent_len = original
            .bytes()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();
        let indent = original[..indent_len].to_string();
        let mut note_lines: Vec<String> =
            contents.lines().map(str::to_string).collect();
        note_lines[child.line_index] =
            blocks_mod::format_blocks_line(&indent, &kept);
        staged.insert(owner.0.clone(), join_note_lines(&contents, &note_lines));
        return Ok(());
    }
    // No BLOCKS line: insert one at the canonical slot.
    let slot = blocks_mod::blocks_insert_slot(&lines, &fenced, task.line_index);
    let link = dependency_format::canonical_link(
        &dependent.0,
        &dependent.1,
        &owner.0,
        &index,
    );
    let text = blocks_mod::format_blocks_line(&slot.indent, &[link]);
    let mut note_lines: Vec<String> =
        contents.lines().map(str::to_string).collect();
    let at = slot.line_index.min(note_lines.len());
    note_lines.insert(at, text);
    staged.insert(owner.0.clone(), join_note_lines(&contents, &note_lines));
    Ok(())
}

/// Reconciliation assigns an encodable canonical id to a task the first
/// time another task depends on it. Keep that projection in the merge
/// postimage so the production dependency reconciler is already a no-op.
pub(crate) fn stamp_target_dependency_id(
    staged: &mut BTreeMap<PathBuf, String>,
    target: &(PathBuf, String),
    context: &MoveContext<'_>,
) {
    let Some(contents) = staged.get(&target.0).cloned() else {
        return;
    };
    let Some(line_index) = note_tasks::scan(&contents, context.task_settings)
        .tasks()
        .iter()
        .find(|task| task.block_id.as_deref() == Some(target.1.as_str()))
        .map(|task| task.line_index)
    else {
        return;
    };
    let Some(line) = contents.lines().nth(line_index) else {
        return;
    };
    let metadata = task_status_hooks::task_metadata(line, Some(&target.1));
    if metadata.task_id.is_some() {
        return;
    }
    let Ok(canonical) = task_dependencies::dependency_id(&target.0, &target.1)
    else {
        return;
    };
    let mut lines = contents
        .split_inclusive('\n')
        .map(str::to_string)
        .collect::<Vec<_>>();
    let Some(line) = lines.get_mut(line_index) else {
        return;
    };
    let ending = if line.ends_with("\r\n") {
        "\r\n"
    } else if line.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    let body = line.strip_suffix(ending).unwrap_or(line);
    let updated = task_status_hooks::set_task_fields(
        body,
        Some(&canonical),
        &metadata.depends_on,
    );
    *line = format!("{updated}{ending}");
    staged.insert(target.0.clone(), lines.concat());
}
