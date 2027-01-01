//! Plans the whole demote: one row, one branch, and every link to them.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use super::{
    branch::{Branch, Units},
    home::{find_home, Home, HomeRow},
    refusals::refuse_source,
    row::{task_words, TaskWords},
    source::{spells_id, Source},
    types::{
        note_contents, DemoteContext, DemoteError, DemoteHome, DemoteHomeKind,
        DemoteHomeOwner, DemotePlan, DemoteRequest, DemotedTask,
    },
};
use crate::native::{
    block_ids_in_use::BlockIdsInUse,
    capture::{
        dominant_indent_unit, leading_whitespace, line_spans, list_item_body,
    },
    collect_done::{
        repair_links_in_note_with, split_line_ending,
        vault_relative_link_target, MovedBlockTarget, MovedBlockTargets,
    },
    markdown::MarkdownIndex,
    note_tasks::{self, BlockIdLookup, NoteTask},
    req_instants::{place_req_birth, OwnerReqGate},
    task_block_layout::{child_indent, insert_reqs, ReqTarget},
    task_dependencies::dependency_id,
    task_move::{
        transplant::{
            carry_between_notes, document_line_ending, live_block_id_rows,
            live_block_ids, remove_line_ranges, rename_fragments, LineRange,
            NoteToNote, RenameRecord, RepairedFile,
        },
        IdCollisionPolicy, VaultSnapshot,
    },
    task_reqs::{self, note_req_forest},
    task_status_hooks::reassign_mentions,
};

/// Plan turning a task back into a requirement or a note, or say why it must
/// stay a task. Nothing is read but `snapshot` and `context`.
pub(crate) fn plan_task_demote(
    snapshot: &VaultSnapshot,
    request: &DemoteRequest,
    context: &DemoteContext<'_>,
) -> Result<DemotePlan, DemoteError> {
    let source = Source::find(snapshot, &request.task, context)?;
    refuse_source(snapshot, &source, context)?;
    let words = task_words(
        source.line(),
        &source.located.task,
        &context.settings.global_filter,
    );
    if words.title.is_empty() {
        return Err(DemoteError::new(
            "demote_no_text",
            format!(
                "^{} has no words of its own — write some first",
                source.id
            ),
        ));
    }
    let home = find_home(snapshot, &source, &request.target, context)?;
    let branch = Branch::cut(&source, context.settings);
    let landing = match &home {
        Home::Row(row) => {
            replace_row(snapshot, &source, row, &branch, &words, context)?
        }
        Home::Task { path, owner } => add_requirement(
            snapshot,
            &source,
            (path, owner),
            &branch,
            &words,
            context,
        )?,
    };
    finish(snapshot, &source, &home, landing, branch, words, context)
}

/// Both notes once the branch has moved.
struct Landing {
    postimages: BTreeMap<PathBuf, String>,
    destination: PathBuf,
    renames: Vec<RenameRecord>,
    repaired_files: Vec<RepairedFile>,
    owner_notes_filed: usize,
}

fn replace_row(
    snapshot: &VaultSnapshot,
    source: &Source<'_>,
    row: &HomeRow,
    branch: &Branch,
    words: &TaskWords,
    context: &DemoteContext<'_>,
) -> Result<Landing, DemoteError> {
    let contents = note_contents(snapshot, &row.path)?;
    let lines: Vec<&str> = contents.split_inclusive('\n').collect();
    let (text, ending) = split_line_ending(lines[row.line]);
    let ending = match ending {
        "" => document_line_ending(contents),
        ending => ending,
    };
    let body = list_item_body(text).expect("a home row is a list item");
    let bullet = &text[..text.len() - body.len()];
    let checkbox = if row.is_req { "[ ] " } else { "" };
    let mut head = format!("{bullet}{checkbox}{} ^{}", words.title, source.id);
    if let Some(minute) = row.minute {
        head = place_req_birth(&head, minute).line;
    }
    let indent = leading_whitespace(text);

    if row.path == source.path() {
        let mut block = format!("{head}{ending}");
        block.push_str(&branch.under(
            &source.located.task.indentation,
            indent,
            &Units::Same,
            None,
        ));
        if !block.ends_with('\n') {
            block.push_str(ending);
        }
        let added = block.lines().count() - 1;
        let with_row = with_row_replaced(&lines, row.line, &block);
        let shift = if source.block.task_line > row.line {
            added
        } else {
            0
        };
        let after = remove_line_ranges(
            &with_row,
            &[LineRange {
                start: source.block.task_line + shift,
                end: source.block.last_line + 1 + shift,
            }],
        );
        return Ok(Landing::in_one_note(&row.path, after, 0));
    }

    let unit = row_unit(contents, row.line);
    let mut block = format!("{head}{ending}");
    block.push_str(&branch.under(
        &source.located.task.indentation,
        indent,
        &Units::Each(&unit),
        Some(ending),
    ));
    // The row's own link goes away, so nothing may count or repair it.
    let emptied = with_row_replaced(
        &lines,
        row.line,
        &lines[row.line].replacen(body, "", 1),
    );
    let from_end = lines.len() - row.line;
    into_other_note(
        snapshot,
        source,
        (&row.path, &emptied),
        block,
        |destination, block| {
            // Repaired links can only make the frontmatter longer, so the
            // row keeps its distance from the end.
            let lines: Vec<&str> = destination.split_inclusive('\n').collect();
            let row = lines.len() - from_end;
            Ok((with_row_replaced(&lines, row, block), 0))
        },
        context,
    )
}

fn add_requirement(
    snapshot: &VaultSnapshot,
    source: &Source<'_>,
    (path, owner): (&Path, &NoteTask),
    branch: &Branch,
    words: &TaskWords,
    context: &DemoteContext<'_>,
) -> Result<Landing, DemoteError> {
    let contents = note_contents(snapshot, path)?;
    let lines = line_spans(contents);
    let unit = child_indent(&lines, owner);
    let unit = unit
        .strip_prefix(&owner.indentation)
        .filter(|unit| !unit.is_empty())
        .unwrap_or("\t");
    let mut block = format!("- [ ] {} ^{}\n", words.title, source.id);
    if let Some(minute) = context.minute {
        block = OwnerReqGate::new(lines[owner.line_index].text, minute, false)
            .stamp(&block);
    }
    block.push_str(&branch.under(
        &source.located.task.indentation,
        "",
        &Units::Each(unit),
        Some("\n"),
    ));
    let owner_id = owner.block_id.as_deref().unwrap_or_default();
    let insert = |contents: &str, block: &str| {
        let scan = note_tasks::scan(contents, context.settings);
        let BlockIdLookup::Found(owner) = scan.by_block_id(owner_id) else {
            unreachable!("the chosen task keeps its ID and its note");
        };
        let block = block.strip_suffix('\n').unwrap_or(block).to_string();
        let target = ReqTarget {
            line_index: owner.line_index,
            preimage: line_spans(contents)[owner.line_index].text,
        };
        insert_reqs(contents, target, &[block], context.settings)
            .map(|written| (written.updated, written.scooped))
            .map_err(|refusal| match refusal.code {
                "req_depth" => too_deep(),
                code => DemoteError::new(code, refusal.message),
            })
    };
    if path == source.path() {
        let without = remove_line_ranges(contents, &[source_lines(source)]);
        let (after, filed) = insert(&without, &block)?;
        return Ok(Landing::in_one_note(path, after, filed));
    }
    into_other_note(snapshot, source, (path, contents), block, insert, context)
}

impl Landing {
    /// Within a note every ID keeps its place, so no link changes.
    fn in_one_note(path: &Path, after: String, filed: usize) -> Self {
        Self {
            postimages: BTreeMap::from([(path.to_path_buf(), after)]),
            destination: path.to_path_buf(),
            renames: Vec::new(),
            repaired_files: Vec::new(),
            owner_notes_filed: filed,
        }
    }
}

/// Carry `block` into another note: its IDs take free names there, and every
/// link follows.
fn into_other_note(
    snapshot: &VaultSnapshot,
    source: &Source<'_>,
    (destination, before): (&Path, &str),
    block: String,
    insert: impl FnOnce(&str, &str) -> Result<(String, usize), DemoteError>,
    context: &DemoteContext<'_>,
) -> Result<Landing, DemoteError> {
    let source_after =
        remove_line_ranges(source.contents, &[source_lines(source)]);
    let (fragments, renames, final_ids) = rename_fragments(
        &[block],
        destination,
        &snapshot.ids_in_use(
            || context.note_index.clone(),
            destination,
            before,
            (source.path(), &source_after),
        ),
        IdCollisionPolicy::Rename,
    )
    .expect("the rename policy never refuses a collision");
    let stayed_ids: BTreeSet<String> =
        live_block_ids(&source_after).into_iter().collect();
    let moved_targets =
        moved_targets((source.path(), destination), &final_ids)?;
    // A pathless link to a row that kept its name still works as it is.
    let pathless_ids = final_ids
        .iter()
        .filter(|(id, final_id)| id != final_id)
        .map(|(id, final_id)| (id.clone(), final_id.clone()))
        .collect();
    let carried = carry_between_notes(
        NoteToNote {
            originals: &snapshot.notes,
            note_index: context.note_index,
            source: source.path(),
            source_target: &link_target(source.path())?,
            source_after,
            destination,
            destination_before: before,
            fragments: &fragments,
            moved_targets: &moved_targets,
            stayed_ids: &stayed_ids,
            pathless_ids: &pathless_ids,
        },
        |destination, fragments| insert(destination, &fragments[0]),
    )?;
    Ok(Landing {
        postimages: carried.postimages,
        destination: destination.to_path_buf(),
        renames,
        repaired_files: carried.repaired_files,
        owner_notes_filed: carried.landed,
    })
}

fn finish(
    snapshot: &VaultSnapshot,
    source: &Source<'_>,
    home: &Home,
    mut landing: Landing,
    branch: Branch,
    words: TaskWords,
    context: &DemoteContext<'_>,
) -> Result<DemotePlan, DemoteError> {
    let block_id = landing
        .renames
        .iter()
        .find(|rename| rename.old_block_id == source.id)
        .map_or(&source.id, |rename| &rename.new_block_id)
        .clone();
    let mut links_kept = count_links(snapshot, source, home, context)?;
    let locate = |landing: &Landing| {
        let after = &landing.postimages[&landing.destination];
        let line = live_block_id_rows(after)
            .into_iter()
            .find(|(_, id)| *id == block_id)
            .map(|(line, _)| line)
            .expect("the row ends in its ID");
        let lines = line_spans(after);
        let scan = note_tasks::scan(after, context.settings);
        let block_end = scan.markdown.lines[line].block_end;
        let end = lines.partition_point(|line| line.end < block_end);
        let rows: Vec<_> = lines[line..=end]
            .iter()
            .map(|line| line.text.to_string())
            .collect();
        let original = match home {
            Home::Row(row) => row.owner.as_ref(),
            Home::Task { owner, .. } => Some(owner),
        };
        let owner = original.map(|original| {
            let owner = super::home::owner_above(
                &scan,
                scan.markdown.lines[line].parent,
            )
            .unwrap_or(original);
            DemoteHomeOwner {
                line: owner.line_index + 1,
                block_id: owner.block_id.clone(),
                title: owner.description.clone(),
            }
        });
        (line, owner, rows)
    };
    let (mut line, mut owner, mut rows) = locate(&landing);
    if context.mentions_enabled && rows.iter().any(|row| row.contains("#^")) {
        let removed = reassign_mentions(
            &snapshot.notes,
            &mut landing.postimages,
            context.settings,
            context.note_index,
            (&landing.destination, &block_id),
            owner.as_ref().map(|owner| owner.line - 1),
            &rows,
        )
        .map_err(|error| DemoteError::new("demote_mention_failed", error))?;
        links_kept = links_kept.saturating_sub(removed);
        // The mirror can move the row, or give an unnamed owner its first ID.
        (line, owner, rows) = locate(&landing);
    }
    let forest = note_req_forest(
        &landing.postimages[&landing.destination],
        context.settings,
    );
    let node = forest.iter().find(|node| node.line_index == line);
    if let Some(node) = node
        && forest.iter().any(|below| {
            below.depth_exceeded
                && (line..=node.subtree_end).contains(&below.line_index)
        })
    {
        return Err(too_deep());
    }
    let mut write_order = vec![landing.destination.clone()];
    write_order.extend(
        landing
            .postimages
            .keys()
            .filter(|path| {
                **path != landing.destination && *path != source.path()
            })
            .cloned(),
    );
    if landing.destination != source.path() {
        write_order.push(source.path().to_path_buf());
    }
    Ok(DemotePlan {
        task: DemotedTask {
            path: source.path().to_path_buf(),
            line: source.located.line,
            block_id: source.id.clone(),
            title: words.title,
        },
        home: DemoteHome {
            kind: match home {
                Home::Task { .. } => DemoteHomeKind::Task,
                Home::Row(row) if row.is_req => DemoteHomeKind::Row,
                Home::Row(_) => DemoteHomeKind::Note,
            },
            path: landing.destination,
            line: line + 1,
            block_id,
            text: rows[0].trim().to_string(),
            owner,
            depth: node.map(|node| node.depth),
        },
        rows,
        requirements: branch.requirements,
        notes: branch.notes,
        dropped: words.dropped,
        links_kept,
        owner_notes_filed: landing.owner_notes_filed,
        renamed_block_ids: landing.renames,
        repaired_files: landing.repaired_files,
        postimages: landing.postimages,
        write_order,
    })
}

/// Links in the vault that open the row or a row under it, before and after.
/// The replaced row's own link is not one of them.
fn count_links(
    snapshot: &VaultSnapshot,
    source: &Source<'_>,
    home: &Home,
    context: &DemoteContext<'_>,
) -> Result<usize, DemoteError> {
    let in_use = BlockIdsInUse::in_note(source.contents);
    let ids: BTreeMap<String, String> = in_use
        .ids_in(&[source.range()])
        .map(|id| (id.to_string(), id.to_string()))
        .collect();
    let targets = moved_targets((source.path(), source.path()), &ids)?;
    let count = |path: &Path, contents: &str| {
        repair_links_in_note_with(
            contents,
            path,
            context.note_index,
            &targets,
            true,
        )
        .link_count
    };
    let mut links = 0;
    for (path, contents) in &snapshot.notes {
        if ids.keys().any(|id| spells_id(contents, id)) {
            links += count(path, contents);
        }
    }
    let replaced = match home {
        Home::Row(row) => {
            let contents = note_contents(snapshot, &row.path)?;
            count(&row.path, line_spans(contents)[row.line].text)
        }
        Home::Task { .. } => 0,
    };
    Ok(links - replaced)
}

fn moved_targets(
    (from, to): (&Path, &Path),
    final_ids: &BTreeMap<String, String>,
) -> Result<MovedBlockTargets, DemoteError> {
    let target = link_target(to)?;
    let mut targets = MovedBlockTargets::new();
    for (id, final_id) in final_ids {
        // A note whose path makes no dependency ID has none to repair.
        let dependency = |path, id: &str| {
            dependency_id(path, id).unwrap_or_else(|_| format!("^{id}"))
        };
        targets.insert(
            (from.to_path_buf(), id.clone()),
            MovedBlockTarget {
                archive_target: target.clone(),
                block_id: final_id.clone(),
                old_dependency_id: dependency(from, id),
                new_dependency_id: dependency(to, final_id),
            },
        );
    }
    Ok(targets)
}

fn link_target(path: &Path) -> Result<String, DemoteError> {
    vault_relative_link_target(path, "demote").map_err(|error| {
        DemoteError::new("demote_invalid_path", error.to_string())
    })
}

fn source_lines(source: &Source<'_>) -> LineRange {
    LineRange {
        start: source.block.task_line,
        end: source.block.last_line + 1,
    }
}

/// `lines` with one of them replaced by `block`. A last line that had no line
/// ending still has none.
fn with_row_replaced(lines: &[&str], row: usize, block: &str) -> String {
    let mut contents = lines[..row].concat();
    if row + 1 == lines.len() && !lines[row].ends_with('\n') {
        contents.push_str(split_line_ending(block).0);
    } else {
        contents.push_str(block);
    }
    contents.push_str(&lines[row + 1..].concat());
    contents
}

/// One level of indentation around the row: its own beyond its parent's.
fn row_unit(contents: &str, row: usize) -> String {
    let lines = line_spans(contents);
    let indent = |line: usize| leading_whitespace(lines[line].text);
    MarkdownIndex::parse(contents).lines[row]
        .parent
        .and_then(|parent| indent(row).strip_prefix(indent(parent)))
        .filter(|unit| !unit.is_empty())
        .or_else(|| dominant_indent_unit(&lines))
        .unwrap_or("\t")
        .to_string()
}

fn too_deep() -> DemoteError {
    DemoteError::new(
        "demote_depth",
        format!(
            "Requirements nest at most {} deep, and this branch would go deeper there — choose another task with --into",
            task_reqs::MAX_REQ_DEPTH
        ),
    )
}
