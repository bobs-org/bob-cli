//! When a task becomes a row, its outgoing mentions belong to the row's
//! owner. Apply only that delta, leaving other sources for reconcile.

use super::*;
use crate::native::task_dependencies::block_link_spans;

/// Link repair has already followed the branch, including generated links.
/// Remove mirrors that now point at the row, and add the new owner's mention
/// only where the normal precedence and uncertainty rules allow it.
pub(crate) fn reassign_mentions(
    notes: &BTreeMap<PathBuf, String>,
    staged: &mut BTreeMap<PathBuf, String>,
    settings: &TasksSettings,
    note_index: &NoteIndex,
    (home, id): (&Path, &str),
    owner_line: Option<usize>,
    rows: &[String],
) -> Result<usize, String> {
    let targets: BTreeSet<_> = rows
        .iter()
        .flat_map(|row| block_link_spans(row))
        .filter_map(|span| {
            let path = note_index.resolve(Some(home), &span.target)?;
            (!path.starts_with("done")).then_some((path, span.block_id))
        })
        .collect();
    if targets.is_empty() {
        return Ok(0);
    }
    let paths: BTreeSet<_> = targets
        .iter()
        .map(|(path, _)| path.as_path())
        .chain([home])
        .collect();
    let mut files: Vec<_> = paths
        .into_iter()
        .filter_map(|path| {
            let contents = staged.get(path).or_else(|| notes.get(path))?;
            Some(FileScan {
                path: path.to_owned(),
                relative_path: path.to_owned(),
                tasks: parse_tasks(contents, settings),
                contents: contents.clone(),
            })
        })
        .collect();
    let mut pass = RelationsPass {
        files: &mut files,
        reservations: &mut BlockIdReservations::from_notes(
            notes
                .iter()
                .map(|(path, text)| (path.as_path(), text.as_str())),
        ),
        note_index,
        archives: &[],
        settings,
        previous_daily_file: None,
        quiet_deferred: &BTreeSet::new(),
        uncertain_dependents: &BTreeSet::new(),
        enabled: true,
        mentions_enabled: true,
        outcome: RelationsOutcome::default(),
        used: BTreeMap::new(),
    };
    let owner = owner_line.and_then(|line| pass.lookup_loc(home, line));
    let deps = pass.collect_dependency_state();
    let mut collected = pass.collect_edges();
    pass.collect_mentions(&mut collected, &deps);
    let mut removed = 0;
    let mut planned: BTreeMap<usize, Vec<BlocksEdit>> = BTreeMap::new();
    for target in targets {
        let Some(loc @ TaskRef::Active { file, task }) =
            pass.lookup_task(&target.0, &target.1)
        else {
            continue;
        };
        if pass.has_duplicate_task_id(loc) {
            continue;
        }
        let source =
            owner.filter(|owner| {
                collected.mention_by_target.get(&target).is_some_and(
                    |sources| sources.iter().any(|source| source.loc == *owner),
                )
            });
        if let Some(loc @ TaskRef::Active { file, task }) = source
            && pass.source_block_id(loc).is_none()
        {
            pass.mint_one(file, task, MintReason::Mention)
                .map_err(|error| error.message().to_owned())?;
        }
        let lines = logical_lines(&pass.files[file].contents);
        let fenced = fenced_lines(&lines, 0..lines.len());
        let line = pass.files[file].tasks[task].line_index;
        let children = linked_from_children_of(&lines, &fenced, line);
        let current = current_linked_from_entries(&children);
        let mut desired = current.clone();
        for child in &children {
            if let LinkedFromLine::Accepted { entries, .. } = &child.parsed {
                for entry in entries {
                    if entry.kind == RelationEntryKind::Mention
                        && entry.block_id == id
                        && note_index
                            .resolve(Some(&target.0), &entry.target)
                            .as_deref()
                            == Some(home)
                    {
                        desired.remove(&(
                            entry.canonical_text(),
                            entry.storage_label(),
                        ));
                    }
                }
            }
        }
        let lost = current.len() - desired.len();
        if let Some(owner_id) = source.and_then(|loc| pass.source_block_id(loc))
        {
            desired.insert((
                canonical_link(home, &owner_id, &target.0, note_index),
                Some(MENTION_LABEL.to_string()),
            ));
        }
        if desired != current
            && let BlocksLinePlan::Edits { edits, .. } =
                plan_linked_from_line(&lines, &fenced, line, &desired)
        {
            planned.entry(file).or_default().extend(edits);
            removed += lost;
        }
    }
    for (file, edits) in planned {
        pass.apply_edits(file, edits);
    }
    for &index in &pass.outcome.touched_files {
        let file = &pass.files[index];
        staged.insert(file.relative_path.clone(), file.contents.clone());
    }
    Ok(removed)
}
