//! Snapshot-only planner for `bob task split`.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use chrono::NaiveDateTime;
use regex::Regex;
use serde::Serialize;

use super::carry::{
    carried_block, insert_managed_back_link, overlap_refusal, req_refusal,
    LineMove, ReqCandidate, SplitCandidateReq,
};
use crate::native::{
    agents,
    block_ids_in_use::BlockIdsInUse,
    capture::list_item_body,
    capture_block_ids::mint_block_id,
    collect_done::{
        repair_links_in_note_with, trailing_block_id_in_line,
        vault_relative_link_target, MovedBlockTarget, MovedBlockTargets,
    },
    intentions::{
        fields::canonical_subject, repair::rewrite_owned_moved_links,
    },
    markdown::MarkdownIndex,
    note_stamp::strip_note_stamp,
    note_tasks::{self, NoteTaskSettings},
    periods::note::carry_rewrite_digests,
    req_instants::place_req_birth,
    task_children::{self, TaskChildKind},
    task_dependencies::dependency_id,
    task_instants::stamp_birth,
    task_move::{
        transplant::{
            live_block_ids, rebase_fragment, rename_fragments,
            repair_moved_fragment, repair_owned_postimages,
            repair_vault_postimages, RenameRecord, RepairedFile,
        },
        IdCollisionPolicy, VaultSnapshot,
    },
    task_reqs,
    vault_links::NoteIndex,
};

/// A bracketed inline field (`[key:: value]`) with the horizontal space
/// before it. A split drops every one from the new title: the new task is
/// born today and inherits nothing, and a kept `[created::]` would outrank
/// its fresh one. Parenthesized fields stay, because Dataview renders their
/// value inline as prose (`Google Keep (ID::gkeep)`).
static SPLIT_INLINE_FIELD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[ \t]*\[[A-Za-z][A-Za-z0-9_-]*[ \t]*::[^\]\n]*\]")
        .expect("valid split inline field regex")
});

static BLOCK_ID_BEFORE_INLINE_FIELDS_RE: LazyLock<Regex> =
    LazyLock::new(|| {
        Regex::new(
        r"\s+\^([A-Za-z0-9-]+)(?:\s+\[[A-Za-z][A-Za-z0-9_-]*::[^\]]*\])+\s*$",
    )
    .expect("valid block ID before inline fields regex")
    });

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) enum SplitSelection {
    Cursor {
        line: usize,
    },
    Count {
        line: usize,
        count: usize,
    },
    Lines {
        from: usize,
        to: usize,
    },
    Nth(Vec<usize>),
    Match(Vec<String>),
    Section {
        title: String,
    },
    BulletRef(String),
    /// A close-card requirement row key (`<owner key>/req/<path>~<8-hex>`).
    ReqKey(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SplitRequest {
    pub(crate) owner_path: PathBuf,
    /// One-based task or heading line. Ignored for `Section` when title is set.
    pub(crate) owner_line: usize,
    pub(crate) selection: SplitSelection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SplitSettings {
    pub(crate) linked_from_lines: bool,
    pub(crate) linked_from_mentions: bool,
    pub(crate) inbox_route: String,
}

impl Default for SplitSettings {
    fn default() -> Self {
        Self {
            linked_from_lines: true,
            linked_from_mentions: true,
            inbox_route: "mac_inbox.md".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SplitTask {
    pub(crate) path: String,
    pub(crate) line: usize,
    pub(crate) block_id: String,
    pub(crate) title: String,
    pub(crate) anchor_reused: bool,
    pub(crate) child_lines: usize,
    /// The carried requirement's depth under its owner; `None` for a note.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) req_depth: Option<usize>,
    /// For a carried requirement, every moved descendant line: its 1-based
    /// line in the owner's note before the write, and in `path` after it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) moves: Vec<LineMove>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SplitStub {
    pub(crate) path: String,
    pub(crate) line: usize,
    pub(crate) text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SplitPlacement {
    pub(crate) kind: &'static str,
    pub(crate) path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SplitPlan {
    pub(crate) postimages: BTreeMap<PathBuf, String>,
    pub(crate) repaired_files: Vec<RepairedFile>,
    /// IDs that another note already used, with the names they took there.
    pub(crate) renamed_block_ids: Vec<RenameRecord>,
    pub(crate) owner_path: PathBuf,
    pub(crate) owner_line: usize,
    pub(crate) owner_block_id: Option<String>,
    pub(crate) owner_minted_id: Option<String>,
    pub(crate) tasks: Vec<SplitTask>,
    pub(crate) stubs: Vec<SplitStub>,
    pub(crate) placement: SplitPlacement,
    pub(crate) notice: String,
    pub(crate) cursor_path: String,
    pub(crate) cursor_line: usize,
    pub(crate) clamped: Option<(usize, usize)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SplitCandidate {
    pub(crate) ordinal: usize,
    pub(crate) line: usize,
    pub(crate) title: String,
    pub(crate) drawer: Option<String>,
    pub(crate) child_lines: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) req: Option<SplitCandidateReq>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SplitError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

impl std::fmt::Display for SplitError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

#[derive(Debug, Clone)]
struct Candidate {
    line: usize,
    end: usize,
    indent: String,
    raw_body: String,
    title: String,
    child_lines: Vec<String>,
    drawer_title: Option<String>,
    /// The structural parent line: the owner task, a drawer title, or the
    /// parent req. Count mode walks siblings under one parent.
    parent: Option<usize>,
    /// Set when the line is a task requirement (any depth).
    req: Option<ReqCandidate>,
}

/// One new task before its block is laid out.
struct Draft {
    title: String,
    id: String,
    anchor_reused: bool,
    task_line: String,
    children: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwnerKind {
    Task,
    Section,
}

#[derive(Debug, Clone)]
struct SelectedOwner {
    kind: OwnerKind,
    line: usize,
    end: usize,
    title: String,
    block_id: Option<String>,
}

/// Plan a split. Each new task line is born `[created:: today]`, and
/// `birth` is the gesture's clock: `Some` stamps every new task with that
/// one minute through [`stamp_birth`] (docs/task-instants.md §Witness
/// rule), so a minute on another day than `today` stays date-only; `None`
/// writes date-only lines.
pub(crate) fn plan_task_split(
    snapshot: &VaultSnapshot,
    request: &SplitRequest,
    today: &str,
    birth: Option<NaiveDateTime>,
    settings: &SplitSettings,
    task_settings: &NoteTaskSettings,
) -> Result<SplitPlan, SplitError> {
    let source = snapshot.notes.get(&request.owner_path).ok_or_else(|| {
        error(
            "split_owner_missing",
            format!(
                "{} does not exist in the vault",
                request.owner_path.display()
            ),
        )
    })?;
    let mut files = snapshot.notes.clone();
    let owner =
        resolve_owner(source, &request.owner_path, request, task_settings)?;
    let candidates = collect_candidates(
        source,
        owner.line,
        owner.end,
        owner.kind,
        task_settings,
    );
    let mut selected = select_candidates(
        &candidates,
        &request.selection,
        source,
        &owner,
        task_settings,
    )?;
    selected.sort_unstable();
    selected.dedup();
    if selected.is_empty() {
        return Err(error(
            "split_no_selection",
            "no splittable bullets selected",
        ));
    }

    let placement = choose_placement(
        snapshot,
        &request.owner_path,
        source,
        &owner,
        &settings.inbox_route,
    );
    let destination_path =
        placement_path(snapshot, &request.owner_path, &placement)?;
    let destination_before =
        files.get(&destination_path).cloned().unwrap_or_default();
    let destination_is_source = destination_path == request.owner_path;
    let mut source_in_use = BlockIdsInUse::in_note(source);
    // Bob also reads an ID that stands before inline fields. The owner's
    // stays, and a bullet's is about to become a real one.
    let anchors: Vec<Option<String>> = selected
        .iter()
        .map(|index| {
            trailing_block_id_in_line(&without_inline_fields(
                &candidates[*index].raw_body,
            ))
        })
        .collect();
    if let Some(id) = &owner.block_id {
        source_in_use.add_row(id, owner.line);
    }
    for (index, anchor) in selected.iter().zip(&anchors) {
        if let Some(anchor) = anchor {
            source_in_use.add_row(anchor, candidates[*index].line);
        }
    }
    let branches: Vec<RangeInclusive<usize>> = selected
        .iter()
        .map(|index| candidates[*index].line..=candidates[*index].end)
        .collect();
    refuse_duplicate_ids(&source_in_use, &branches)?;

    let dest_in_use = if destination_is_source {
        source_in_use.clone()
    } else {
        BlockIdsInUse::in_note(&destination_before)
    };
    // A minted ID must be free where it lands, and must not take the name
    // of a row that travels there with it.
    let mut used = dest_in_use.clone();
    used.extend(source_in_use.ids_in(&branches));
    let owner_block_id = owner.block_id.clone();
    if let Some(id) = &owner_block_id {
        used.claim(id);
    }
    let owner_minted_id = if owner.kind == OwnerKind::Task
        && owner.block_id.is_none()
        && settings.linked_from_lines
        && settings.linked_from_mentions
    {
        let line = source.lines().nth(owner.line).expect("resolved owner");
        let mut reservations =
            crate::native::collect_done::BlockIdReservations::from_notes(
                snapshot
                    .notes
                    .iter()
                    .map(|(path, text)| (path.as_path(), text.as_str())),
            );
        // The owner stays in its own note, so its ID must be free there too.
        let taken = used.folded_ids().chain(source_in_use.folded_ids());
        let id = crate::native::capture_block_ids::mint_for_task_line(
            &owner.title,
            line,
            &taken.collect(),
            &request.owner_path,
            source,
            &mut reservations,
        )
        .map_err(|message| error("split_owner_id", message))?;
        used.claim(&id);
        Some(id)
    } else {
        None
    };
    let mention_id = owner_block_id.as_deref().or(owner_minted_id.as_deref());

    let source_lines = split_lines(source);
    let mut transformed_source = source_lines.clone();
    if let Some(id) = &owner_minted_id {
        transformed_source[owner.line] =
            set_trailing_block_id(&transformed_source[owner.line], id);
    }
    let base_indent = owner_indent(&source_lines[owner.line]);
    let mut drafts = Vec::new();
    for (candidate_index, anchor) in selected.iter().zip(anchors) {
        let candidate = &candidates[*candidate_index];
        let title = candidate.title.trim().to_string();
        let anchor_reused = anchor.is_some();
        let id = anchor.unwrap_or_else(|| {
            let flat = flatten_for_id(&title);
            mint_block_id(&flat, &used.folded_ids().collect())
        });
        used.claim(&id);
        let task_line = stamp_birth(
            &format!(
                "{base_indent}- [ ] #task {title} [created:: {today}] ^{id}\n"
            ),
            birth,
        );
        let children = rebase_children(
            &candidate.child_lines,
            &candidate.indent,
            &base_indent,
        );
        drafts.push(Draft {
            title,
            id,
            anchor_reused,
            task_line,
            children,
        });
    }
    // Every row that enters another note takes a free name there, before
    // the stub, the back-link, or any repaired link spells it.
    let (renamed_block_ids, final_ids) = if destination_is_source {
        (Vec::new(), BTreeMap::new())
    } else {
        rename_drafts(&mut drafts, &destination_path, &dest_in_use)
    };

    let mut generated_blocks = Vec::new();
    let mut planned_tasks = Vec::new();
    // Per planned task: the carried req's head line and its in-block moves.
    let mut planned_moves: Vec<Option<(usize, Vec<(usize, usize)>)>> =
        Vec::new();
    let mut stubs = Vec::new();
    for (candidate_index, draft) in selected.iter().zip(drafts) {
        let candidate = &candidates[*candidate_index];
        let Draft {
            title,
            id,
            anchor_reused,
            task_line,
            children,
        } = draft;
        let alias = alias_for(&title);
        let link = format!(
            "[[{}#^{id}|{alias}]]",
            if destination_path == request.owner_path {
                "".to_string()
            } else {
                note_target(&destination_path)
            }
        );
        let original_line = transformed_source[candidate.line].clone();
        let (_, ending) = split_ending(&original_line);
        // A carried requirement keeps its place as a `[>]` stub; any other
        // bullet keeps today's plain stub. The stub is still a req row, so
        // it keeps the req's valid birth minute (reviewer decision
        // `carry_stub_keeps_field = yes`): the owner's scope timeline
        // survives the carry.
        let marker = if candidate.req.is_some() { "[>] " } else { "" };
        let mut stub = format!("{}- {marker}{link}{ending}", candidate.indent);
        if let Some(minute) =
            candidate.req.as_ref().and_then(|req| req.created_at)
        {
            stub = place_req_birth(&stub, minute).line;
        }
        transformed_source[candidate.line] = stub.clone();
        for row in candidate.line + 1..=candidate.end {
            transformed_source[row].clear();
        }
        stubs.push(SplitStub {
            path: slash_path(&request.owner_path),
            line: candidate.line + 1,
            text: stub.trim().to_string(),
        });

        let back_link = (settings.linked_from_lines
            && settings.linked_from_mentions
            && owner.kind == OwnerKind::Task)
            .then_some(mention_id)
            .flatten()
            .map(|mention_id| {
                let parent_target = if destination_path == request.owner_path {
                    format!("#^{mention_id}")
                } else {
                    format!(
                        "{}#^{mention_id}",
                        note_target(&request.owner_path)
                    )
                };
                format!("[[{parent_target}]]")
            });
        let child_count = candidate.child_lines.len();
        let payload = if candidate.req.is_some() {
            // The branch becomes a canonical task block: the back-link in
            // the managed zone and the req's notes filed by the NOTES rule.
            let unit = nesting_unit(&source_lines, candidate);
            let block = carried_block(
                &task_line,
                &children,
                back_link.as_deref(),
                &format!("{base_indent}{unit}"),
                task_settings,
            );
            planned_moves.push(Some((candidate.line, block.moves)));
            block.lines.concat()
        } else if let Some(link) = back_link {
            // A plain split's back-link lands in the managed-link zone, as
            // the req-carry path does, so the fresh block is already
            // tidy-clean.
            let unit = nesting_unit(&source_lines, candidate);
            let mut scratch = task_line;
            scratch.push_str(&children.concat());
            planned_moves.push(None);
            insert_managed_back_link(
                &scratch,
                &link,
                &format!("{base_indent}{unit}"),
                task_settings,
            )
        } else {
            planned_moves.push(None);
            let mut payload = task_line;
            payload.push_str(&children.concat());
            payload
        };
        planned_tasks.push(SplitTask {
            path: slash_path(&destination_path),
            line: 0,
            block_id: id,
            title,
            anchor_reused,
            child_lines: child_count,
            req_depth: candidate.req.as_ref().map(|req| req.depth),
            moves: Vec::new(),
        });
        generated_blocks.push(payload);
    }

    let mut source_after = transformed_source.concat();
    // The parent id may have been minted after the source was snapshotted.
    if let Some(id) = &owner_minted_id {
        let mut lines = split_lines(&source_after);
        if owner.line < lines.len() {
            lines[owner.line] = set_trailing_block_id(&lines[owner.line], id);
            source_after = lines.concat();
        }
    }

    // Relocation identities for cross-note extraction: every anchor that
    // actually moves to a different note, including retained descendant
    // anchors. Same-note extraction fabricates no retargets, and freshly
    // minted anchors (absent from the source) never enter the map.
    let note_index = NoteIndex::from_paths(snapshot.notes.keys().cloned());
    let mut moved_targets = MovedBlockTargets::new();
    if !destination_is_source {
        let source_ids: BTreeSet<String> =
            live_block_ids(source).into_iter().collect();
        let stayed_ids: BTreeSet<String> =
            live_block_ids(&source_after).into_iter().collect();
        let relocated: Vec<(&String, &String)> = final_ids
            .iter()
            .filter(|(id, _)| {
                source_ids.contains(*id) && !stayed_ids.contains(*id)
            })
            .collect();
        if !relocated.is_empty() {
            let dest_target = vault_relative_link_target(
                &destination_path,
                "split destination",
            )
            .map_err(|err| error("split_invalid_path", err.to_string()))?;
            for (id, final_id) in relocated {
                let (Ok(old_dep), Ok(new_dep)) = (
                    dependency_id(&request.owner_path, id),
                    dependency_id(&destination_path, final_id),
                ) else {
                    continue;
                };
                moved_targets.insert(
                    (request.owner_path.clone(), id.clone()),
                    MovedBlockTarget {
                        archive_target: dest_target.clone(),
                        block_id: final_id.clone(),
                        old_dependency_id: old_dep,
                        new_dependency_id: new_dep,
                    },
                );
            }
        }
    }

    // Links inside the extracted payload keep working after relocation:
    // explicit references to moved anchors follow them, while pathless
    // references to stayed anchors are qualified back to the source.
    // Fragments are body text, never standalone canonical notes.
    let mut fragment_link_count = 0;
    let mut fragment_dep_count = 0;
    let mut repaired_generated = Vec::new();
    if !destination_is_source {
        let source_target =
            vault_relative_link_target(&request.owner_path, "split source")
                .map_err(|err| error("split_invalid_path", err.to_string()))?;
        let stayed_ids: BTreeSet<String> =
            live_block_ids(&source_after).into_iter().collect();
        // A pathless link to a row that kept its name still works as it is.
        let renamed: BTreeMap<String, String> = final_ids
            .iter()
            .filter(|(id, final_id)| id != final_id)
            .map(|(id, final_id)| (id.clone(), final_id.clone()))
            .collect();
        for payload in &generated_blocks {
            let repaired = repair_moved_fragment(
                payload,
                &request.owner_path,
                &source_target,
                &note_index,
                &moved_targets,
                &stayed_ids,
                &renamed,
            );
            fragment_link_count += repaired.link_count;
            fragment_dep_count += repaired.dependency_count;
            repaired_generated.extend(
                repaired.contents.split_inclusive('\n').map(str::to_owned),
            );
        }
    } else {
        for payload in &generated_blocks {
            repaired_generated
                .extend(payload.split_inclusive('\n').map(str::to_owned));
        }
    }

    let (postimages, repaired_files, dest_final) = if destination_is_source {
        if owner.kind == OwnerKind::Task {
            // The moved branches' rows were cleared out of the owner's
            // block, so its last line moved up by that many rows.
            let removed: usize = selected
                .iter()
                .map(|index| candidates[*index].end - candidates[*index].line)
                .sum();
            insert_after_block(
                &mut source_after,
                owner.end.saturating_sub(removed),
                &repaired_generated,
            );
        } else {
            insert_tasks_section(&mut source_after, &repaired_generated)?;
        }
        files.insert(request.owner_path.clone(), source_after.clone());
        let postimages = files
            .into_iter()
            .filter(|(path, contents)| {
                snapshot.notes.get(path) != Some(contents)
            })
            .collect();
        (postimages, Vec::new(), source_after)
    } else {
        // The destination body and owned fields are repaired before
        // insertion so landing and cursor lines are located on the final
        // bytes. Eligibility derives from the captured pre-write note.
        let dest_body_repair = repair_links_in_note_with(
            &destination_before,
            &destination_path,
            &note_index,
            &moved_targets,
            true,
        );
        let dest_owned = rewrite_owned_moved_links(
            &dest_body_repair.contents,
            &destination_path,
            &note_index,
            &moved_targets,
        )
        .map_err(|err| {
            error(
                "split_owned_repair",
                format!(
                    "could not verify owned link repair in {}: {err}",
                    destination_path.display()
                ),
            )
        })?;
        let dest_repaired = carry_rewrite_digests(
            &destination_before,
            &dest_owned.contents,
            canonical_subject(&destination_path.to_string_lossy()),
        )
        .map_err(|err| {
            error(
                "split_owned_repair",
                format!(
                    "could not carry draft digests in {}: {err}",
                    destination_path.display()
                ),
            )
        })?;
        let dest_after =
            insert_tasks_section_string(&dest_repaired, &repaired_generated)?;
        let mut repair_counts: BTreeMap<PathBuf, (usize, usize)> =
            BTreeMap::new();
        repair_counts.insert(
            destination_path.clone(),
            (
                dest_body_repair.link_count
                    + dest_owned.link_count
                    + fragment_link_count,
                dest_body_repair.dependency_metadata_count + fragment_dep_count,
            ),
        );
        let source_postimages =
            BTreeMap::from([(request.owner_path.clone(), source_after)]);
        let vault_repaired = repair_vault_postimages(
            &snapshot.notes,
            &source_postimages,
            &destination_path,
            dest_after,
            &note_index,
            &moved_targets,
            repair_counts,
        );
        let mut postimages = vault_repaired.postimages;
        let mut repaired_files = vault_repaired.repaired_files;
        repair_owned_postimages(
            &snapshot.notes,
            &mut postimages,
            &mut repaired_files,
            &note_index,
            &moved_targets,
            std::slice::from_ref(&destination_path),
        )
        .map_err(|err| {
            error(
                "split_owned_repair",
                format!(
                    "could not verify owned link repair in {}: {}",
                    err.path.display(),
                    err.detail
                ),
            )
        })?;
        let dest_final = postimages
            .get(&destination_path)
            .cloned()
            .unwrap_or(destination_before);
        (postimages, repaired_files, dest_final)
    };

    for (task, moves) in planned_tasks.iter_mut().zip(&planned_moves) {
        task.line = locate_line(&dest_final, &task.block_id).unwrap_or(0) + 1;
        // Link repair rewrites text inside lines and never adds or removes
        // one, so block offsets still land on the final bytes.
        if let Some((head, moves)) = moves {
            task.moves = moves
                .iter()
                .filter(|(old, _)| *old > 0)
                .map(|(old, new)| LineMove {
                    from: head + old + 1,
                    to: task.line + new,
                })
                .collect();
        }
    }
    let first = planned_tasks.first().expect("selected is nonempty");
    let notice = split_notice(&planned_tasks, &renamed_block_ids);
    let cursor_line =
        locate_line(&dest_final, &first.block_id).unwrap_or(0) + 1;
    let clamped = match request.selection {
        SplitSelection::Count { count, .. } if count > planned_tasks.len() => {
            Some((count, planned_tasks.len()))
        }
        _ => None,
    };
    Ok(SplitPlan {
        postimages,
        repaired_files,
        renamed_block_ids,
        owner_path: request.owner_path.clone(),
        owner_line: owner.line + 1,
        owner_block_id,
        owner_minted_id,
        tasks: planned_tasks,
        stubs,
        placement,
        notice,
        cursor_path: slash_path(&destination_path),
        cursor_line,
        clamped,
    })
}

pub(crate) fn list_task_split_candidates(
    snapshot: &VaultSnapshot,
    request: &SplitRequest,
    task_settings: &NoteTaskSettings,
) -> Result<Vec<SplitCandidate>, SplitError> {
    let source = snapshot.notes.get(&request.owner_path).ok_or_else(|| {
        error(
            "split_owner_missing",
            format!(
                "{} does not exist in the vault",
                request.owner_path.display()
            ),
        )
    })?;
    let owner =
        resolve_owner(source, &request.owner_path, request, task_settings)?;
    Ok(collect_candidates(
        source,
        owner.line,
        owner.end,
        owner.kind,
        task_settings,
    )
    .iter()
    .enumerate()
    .map(|(index, item)| SplitCandidate {
        ordinal: index + 1,
        line: item.line + 1,
        title: item.title.clone(),
        drawer: item.drawer_title.clone(),
        child_lines: item.child_lines.len(),
        req: item.req.as_ref().map(SplitCandidateReq::from),
    })
    .collect())
}

fn resolve_owner(
    source: &str,
    path: &Path,
    request: &SplitRequest,
    settings: &NoteTaskSettings,
) -> Result<SelectedOwner, SplitError> {
    let lines = split_lines(source);
    match &request.selection {
        SplitSelection::Section { title } => {
            let line = lines
                .iter()
                .position(|raw| {
                    heading(raw).is_some_and(|heading| {
                        heading.eq_ignore_ascii_case(title)
                    })
                })
                .ok_or_else(|| {
                    error(
                        "split_section_missing",
                        format!("no ## {title} section in {}", path.display()),
                    )
                })?;
            let end = lines
                .iter()
                .enumerate()
                .skip(line + 1)
                .find_map(|(index, raw)| {
                    heading(raw).is_some().then_some(index - 1)
                })
                .unwrap_or(lines.len() - 1);
            Ok(SelectedOwner {
                kind: OwnerKind::Section,
                line,
                end,
                title: title.clone(),
                block_id: None,
            })
        }
        _ => {
            let settings = settings.clone();
            let scan = note_tasks::scan(source, &settings);
            let line = request.owner_line.saturating_sub(1);
            // A requirement line names its root owner: the real task its
            // req chain hangs off.
            let line = task_reqs::note_req_forest(source, &settings)
                .iter()
                .find(|node| node.line_index == line)
                .map_or(line, |node| node.owner_line);
            let Some(task) = scan.task_at(line) else {
                let text = lines.get(line).map(|raw| raw.trim()).unwrap_or("");
                if text.starts_with("- [") && text.contains("#task") {
                    return Err(error("split_already_task", "Already a task — split one of its notes or drawer entries instead"));
                }
                if let Some(owner) = section_owner_for_bullet(&lines, line) {
                    return Ok(owner);
                }
                return Err(error(
                    "split_owner_missing",
                    format!(
                        "no task owner at {}:{}",
                        path.display(),
                        request.owner_line
                    ),
                ));
            };
            Ok(SelectedOwner {
                kind: OwnerKind::Task,
                line,
                end: line_end_index(&lines, task.block_end),
                title: task.description.clone(),
                block_id: task
                    .block_id
                    .clone()
                    .or_else(|| block_id_before_inline_fields(&lines[line])),
            })
        }
    }
}

fn section_owner_for_bullet(
    lines: &[String],
    bullet_line: usize,
) -> Option<SelectedOwner> {
    let bullet = lines.get(bullet_line)?;
    if !indent(strip_ending(bullet)).is_empty()
        || list_body(strip_ending(bullet)).is_none()
    {
        return None;
    }
    let heading_line = (0..bullet_line)
        .rev()
        .find(|index| heading(&lines[*index]).is_some())?;
    let title = heading(&lines[heading_line])?;
    let end = (heading_line + 1..lines.len())
        .find(|index| heading(&lines[*index]).is_some())
        .map(|index| index.saturating_sub(1))
        .unwrap_or_else(|| lines.len().saturating_sub(1));
    Some(SelectedOwner {
        kind: OwnerKind::Section,
        line: heading_line,
        end,
        title,
        block_id: None,
    })
}

fn block_id_before_inline_fields(line: &str) -> Option<String> {
    let captures = BLOCK_ID_BEFORE_INLINE_FIELDS_RE.captures(line)?;
    captures.get(1).map(|id| id.as_str().to_string())
}

fn collect_candidates(
    source: &str,
    owner_line: usize,
    owner_end: usize,
    kind: OwnerKind,
    settings: &NoteTaskSettings,
) -> Vec<Candidate> {
    let lines = split_lines(source);
    let content = lines
        .iter()
        .map(|line| strip_ending(line))
        .collect::<Vec<_>>();
    let scan = note_tasks::scan(source, settings);
    let fenced = scan.markdown.fenced_lines();
    let fence_ends: BTreeMap<usize, usize> = scan
        .markdown
        .fences
        .iter()
        .map(|fence| (fence.open_line, fence.end_line))
        .collect();
    let mut result = Vec::new();
    if kind == OwnerKind::Task {
        let owner_task = scan.task_at(owner_line).cloned();
        let reqs: Vec<task_reqs::ReqNode> =
            task_reqs::note_req_forest(source, settings)
                .into_iter()
                .filter(|node| {
                    node.owner_line == owner_line
                        && node.line_index <= owner_end
                })
                .collect();
        let req_lines: BTreeSet<usize> =
            reqs.iter().map(|node| node.line_index).collect();
        let owner_indent = indent(content[owner_line]);
        let mut drawer_lines = BTreeSet::new();
        for index in
            owner_line + 1..=owner_end.min(content.len().saturating_sub(1))
        {
            if fenced.contains(&index)
                || list_body(content[index]).is_none()
                || indent(content[index]).len() <= owner_indent.len()
            {
                continue;
            }
            if owner_task.as_ref().is_some_and(|task| {
                crate::native::capture_drawers::recognize_drawer_header(
                    source, task, index,
                )
                .is_some()
            }) {
                let drawer_indent = indent(content[index]).len();
                for entry in
                    index + 1..=owner_end.min(content.len().saturating_sub(1))
                {
                    if !content[entry].trim().is_empty()
                        && indent(content[entry]).len() <= drawer_indent
                    {
                        break;
                    }
                    if !fenced.contains(&entry)
                        && list_body(content[entry]).is_some()
                        && indent(content[entry]).len() > drawer_indent
                        && parent_list_line(
                            &content, entry, owner_line, &fenced,
                        ) == Some(index)
                    {
                        drawer_lines.insert(entry);
                    }
                }
            }
        }
        for index in
            owner_line + 1..=owner_end.min(content.len().saturating_sub(1))
        {
            if fenced.contains(&index) {
                continue;
            }
            let Some(body) = list_body(content[index]) else {
                continue;
            };
            let i = indent(content[index]);
            if i.len() <= owner_indent.len() || req_lines.contains(&index) {
                continue;
            }
            let direct = parent_list_line(&content, index, owner_line, &fenced);
            let is_direct = direct == Some(owner_line);
            if !is_direct && !drawer_lines.contains(&index) {
                continue;
            }
            let drawer_header = owner_task.as_ref().and_then(|task| {
                crate::native::capture_drawers::recognize_drawer_header(
                    source, task, index,
                )
            });
            let mut child_kind =
                task_children::classify_task_child_with_filter_and_gmail_folder(
                    content[index],
                    None,
                    &settings.global_filter,
                    &settings.gmail_folder,
                );
            if drawer_header.is_none()
                && matches!(child_kind, TaskChildKind::Drawer { .. })
            {
                child_kind = TaskChildKind::Authored;
            }
            // Only a direct child is the answer or a warning row. The answer
            // stays with its question, a warning with the task it is about.
            if matches!(
                child_kind,
                TaskChildKind::Answer | TaskChildKind::Warning(_)
            ) {
                if is_direct {
                    continue;
                }
                child_kind = TaskChildKind::Authored;
            }
            let drawer_title = drawer_header.map(|header| header.title);
            if drawer_title.is_some()
                || matches!(
                    child_kind,
                    TaskChildKind::ManagedLink(_)
                        | TaskChildKind::ManagedLog(_)
                        | TaskChildKind::Wire
                        | TaskChildKind::NestedTask { .. }
                        | TaskChildKind::SaseBlock
                )
            {
                continue;
            }
            let title = split_candidate_title(body);
            let end = list_subtree_end(
                &content,
                index,
                owner_end,
                &fence_ends,
                &fenced,
            );
            let child_lines = if end > index {
                lines[index + 1..=end.min(lines.len().saturating_sub(1))]
                    .to_vec()
            } else {
                Vec::new()
            };
            if body.trim_start().starts_with("(**)")
                || body.trim_start().starts_with("(**")
            {
                continue;
            }
            let parent_drawer = if is_direct {
                None
            } else {
                parent_list_line(&content, index, owner_line, &fenced)
                    .and_then(|parent| list_body(content[parent]))
                    .map(|body| body.trim().to_string())
            };
            result.push(Candidate {
                line: index,
                end,
                indent: i.to_string(),
                raw_body: body.to_string(),
                title,
                child_lines,
                drawer_title: parent_drawer,
                parent: direct,
                req: None,
            });
        }
        // Requirements at any depth, each with its whole branch.
        for node in &reqs {
            let index = node.line_index;
            let Some(body) = list_item_body(content[index]) else {
                continue;
            };
            let end = list_subtree_end(
                &content,
                index,
                owner_end,
                &fence_ends,
                &fenced,
            );
            let child_lines = if end > index {
                lines[index + 1..=end.min(lines.len().saturating_sub(1))]
                    .to_vec()
            } else {
                Vec::new()
            };
            result.push(Candidate {
                line: index,
                end,
                indent: indent(content[index]).to_string(),
                raw_body: body.to_string(),
                title: clean_split_title(&node.text),
                child_lines,
                drawer_title: None,
                parent: Some(node.parent.unwrap_or(owner_line)),
                req: Some(ReqCandidate::from_node(node)),
            });
        }
        result.sort_by_key(|candidate| candidate.line);
    } else {
        for index in
            owner_line + 1..=owner_end.min(content.len().saturating_sub(1))
        {
            if fenced.contains(&index) {
                continue;
            }
            let Some(body) = list_body(content[index]) else {
                continue;
            };
            if !indent(content[index]).is_empty() {
                continue;
            }
            let title = split_candidate_title(body);
            let end = list_subtree_end(
                &content,
                index,
                owner_end,
                &fence_ends,
                &fenced,
            );
            let child_lines = if end > index {
                lines[index + 1..=end.min(lines.len().saturating_sub(1))]
                    .to_vec()
            } else {
                Vec::new()
            };
            result.push(Candidate {
                line: index,
                end,
                indent: String::new(),
                raw_body: body.to_string(),
                title,
                child_lines,
                drawer_title: None,
                parent: Some(owner_line),
                req: None,
            });
        }
    }
    let _ = settings;
    result
}

fn select_candidates(
    candidates: &[Candidate],
    selection: &SplitSelection,
    source: &str,
    owner: &SelectedOwner,
    task_settings: &NoteTaskSettings,
) -> Result<Vec<usize>, SplitError> {
    let lines = split_lines(source);
    // Requirement candidates nest, so a line maps to the innermost
    // candidate whose branch holds it: the one that starts last.
    let line_to_candidate = |line: usize| {
        candidates
            .iter()
            .enumerate()
            .filter(|(_, candidate)| {
                line >= candidate.line && line <= candidate.end
            })
            .max_by_key(|(_, candidate)| candidate.line)
            .map(|(index, _)| index)
    };
    match selection {
        SplitSelection::Cursor { line } => {
            let index = line.saturating_sub(1);
            if owner.kind == OwnerKind::Task
                && note_tasks::scan(source, task_settings)
                    .sase_fences(owner.line)
                    .any(|fence| {
                        (fence.open_line..fence.end_line).contains(&index)
                    })
            {
                return Err(error(
                    "split_managed_line",
                    "Managed SASE block — split a note or drawer entry instead",
                ));
            }
            if owner.kind == OwnerKind::Task && index == owner.line {
                return Err(error("split_already_task", "Already a task — split one of its notes or drawer entries instead"));
            }
            if let Some(candidate) = line_to_candidate(index) {
                return validate_candidates(candidates, vec![candidate]);
            }
            if let Some(raw) = lines.get(index) {
                let raw = strip_ending(raw);
                let kind =
                    task_children::classify_task_child_with_filter_and_gmail_folder(
                        raw,
                        None,
                        &task_settings.global_filter,
                        &task_settings.gmail_folder,
                    );
                if kind == TaskChildKind::Answer {
                    return Err(error("split_managed_line", "The answer stays with its question — split a note or drawer entry instead"));
                }
                if matches!(
                    kind,
                    TaskChildKind::ManagedLink(_)
                        | TaskChildKind::ManagedLog(_)
                        | TaskChildKind::Wire
                        | TaskChildKind::Warning(_)
                        | TaskChildKind::SaseBlock
                ) || raw.trim_start().starts_with("- (**")
                {
                    return Err(error("split_managed_line", "Managed line — Bob writes it; split a note or drawer entry instead"));
                }
                if raw.trim_start().starts_with("- [x]")
                    || raw.trim_start().starts_with("- [X]")
                {
                    return Err(error(
                        "split_not_splittable",
                        "Checked box — split an unchecked note instead",
                    ));
                }
                if line_to_candidate(index).is_none()
                    && raw.contains("[[")
                    && !raw.contains(" ")
                {
                    return Err(error("split_stub", "Stub only links a task — split a note with its own text instead"));
                }
            }
            Err(error(
                "split_not_splittable",
                "That line is not a splittable note",
            ))
        }
        SplitSelection::Count { line, count } => {
            let start =
                line_to_candidate(line.saturating_sub(1)).ok_or_else(|| {
                    error(
                        "split_not_splittable",
                        "That line is not a splittable note",
                    )
                })?;
            let candidate = &candidates[start];
            let mut siblings = candidates
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    item.indent == candidate.indent
                        && item.drawer_title == candidate.drawer_title
                        && item.parent == candidate.parent
                        && item.line >= candidate.line
                })
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            siblings.truncate(*count);
            validate_candidates(candidates, siblings)
        }
        SplitSelection::Lines { from, to } => {
            // Every touched line selects its innermost candidate, so a
            // selection inside a nested req's branch never selects the
            // ancestor too.
            let touched: BTreeSet<usize> = (from.saturating_sub(1)..*to)
                .filter_map(line_to_candidate)
                .collect();
            let mut selected = touched.into_iter().collect::<Vec<_>>();
            selected.sort_by_key(|index| candidates[*index].line);
            validate_candidates(candidates, selected)
        }
        SplitSelection::Nth(picks) => {
            let mut selected = Vec::new();
            for pick in picks {
                if *pick == 0 || *pick > candidates.len() {
                    return Err(error(
                        "split_nth_missing",
                        format!("no splittable bullet {}", pick),
                    ));
                }
                selected.push(*pick - 1);
            }
            validate_candidates(candidates, selected)
        }
        SplitSelection::Match(texts) => {
            let mut selected = Vec::new();
            for text in texts {
                let matches = candidates
                    .iter()
                    .enumerate()
                    .filter(|(_, candidate)| candidate.title.contains(text))
                    .map(|(index, _)| index)
                    .collect::<Vec<_>>();
                match matches.as_slice() {
                    [index] => selected.push(*index),
                    [] => {
                        return Err(error(
                            "split_match_missing",
                            format!("no splittable bullet contains {text:?}"),
                        ))
                    }
                    _ => {
                        return Err(error(
                            "split_match_ambiguous",
                            format!(
                            "more than one splittable bullet contains {text:?}"
                        ),
                        ))
                    }
                }
            }
            validate_candidates(candidates, selected)
        }
        SplitSelection::Section { .. } => {
            validate_candidates(candidates, (0..candidates.len()).collect())
        }
        SplitSelection::BulletRef(value) => {
            let Some((line, digest)) = value.split_once(':') else {
                return Err(error(
                    "split_stale_ref",
                    "stale bullet reference; list candidates and try again",
                ));
            };
            let Ok(line) = line.parse::<usize>() else {
                return Err(error(
                    "split_stale_ref",
                    "stale bullet reference; list candidates and try again",
                ));
            };
            let Some(index) = candidates.iter().position(|candidate| {
                candidate.line + 1 == line
                    && lines.get(candidate.line).is_some_and(|raw| {
                        note_tasks::line_digest(strip_ending(raw)) == digest
                    })
            }) else {
                return Err(error(
                    "split_stale_ref",
                    "stale bullet reference; list candidates and try again",
                ));
            };
            validate_candidates(candidates, vec![index])
        }
        SplitSelection::ReqKey(key) => {
            let Some(index) = candidates.iter().position(|candidate| {
                candidate
                    .req
                    .as_ref()
                    .is_some_and(|req| key.ends_with(&req.row_key_suffix()))
            }) else {
                return Err(error(
                    "split_stale_ref",
                    "stale requirement reference; list candidates and try again",
                ));
            };
            validate_candidates(candidates, vec![index])
        }
    }
}

fn validate_candidates(
    candidates: &[Candidate],
    selected: Vec<usize>,
) -> Result<Vec<usize>, SplitError> {
    for index in &selected {
        let item = &candidates[*index];
        if let Some(req) = &item.req {
            if let Some(refused) = req_refusal(req) {
                return Err(refused);
            }
            if item.title.trim().is_empty() {
                return Err(error(
                    "split_not_splittable",
                    "Bullet has no text to split",
                ));
            }
            if is_stub(&item.title) {
                return Err(error("split_stub", "Stub only links a task — split a note with its own text instead"));
            }
            continue;
        }
        let (title, checked) = parse_bullet(&item.raw_body);
        let title = clean_split_title(title);
        if item.raw_body.contains("#task") {
            return Err(error("split_already_task", "Already a task — split one of its notes or drawer entries instead"));
        }
        if checked {
            return Err(error(
                "split_not_splittable",
                "Checked box — split an unchecked note instead",
            ));
        }
        if title.trim().is_empty() {
            return Err(error(
                "split_not_splittable",
                "Bullet has no text to split",
            ));
        }
        if is_stub(&title) {
            return Err(error("split_stub", "Stub only links a task — split a note with its own text instead"));
        }
    }
    // A req travels with its whole branch: selecting it together with one
    // of its ancestors is an overlap.
    for index in &selected {
        let item = &candidates[*index];
        let mut parent = item.req.as_ref().and_then(|req| req.parent_req);
        while let Some(line) = parent {
            let Some(ancestor) =
                candidates.iter().position(|other| other.line == line)
            else {
                break;
            };
            if selected.contains(&ancestor) {
                return Err(overlap_refusal(
                    &candidates[ancestor].title,
                    &item.title,
                ));
            }
            parent = candidates[ancestor]
                .req
                .as_ref()
                .and_then(|req| req.parent_req);
        }
    }
    Ok(selected)
}

fn choose_placement(
    snapshot: &VaultSnapshot,
    source_path: &Path,
    source: &str,
    owner: &SelectedOwner,
    inbox: &str,
) -> SplitPlacement {
    if owner.kind == OwnerKind::Section {
        return SplitPlacement {
            kind: "tasks_section",
            path: slash_path(source_path),
        };
    }
    let lines = split_lines(source);
    let task_line = strip_ending(&lines[owner.line]);
    let daily_owner = source_path.to_string_lossy().contains('/')
        && source_path
            .parent()
            .is_some_and(|parent| parent.to_string_lossy().starts_with("20"))
        || task_line.contains("#gtd");
    let root = inline_field(task_line, "root");
    if daily_owner {
        if let Some(root) = root {
            let path = path_with_md(&root);
            return SplitPlacement {
                kind: "root_note",
                path: slash_path(&path),
            };
        }
        return SplitPlacement {
            kind: "inbox",
            path: slash_path(&path_with_md(inbox)),
        };
    }
    let _ = snapshot;
    SplitPlacement {
        kind: "below_owner",
        path: slash_path(source_path),
    }
}

fn placement_path(
    snapshot: &VaultSnapshot,
    source: &Path,
    placement: &SplitPlacement,
) -> Result<PathBuf, SplitError> {
    match placement.kind {
        "below_owner" | "tasks_section" => Ok(source.to_path_buf()),
        _ => {
            let path = PathBuf::from(&placement.path);
            if snapshot.notes.contains_key(&path) {
                return Ok(path);
            }
            // Routes may be stored without the .md suffix.
            let with_ext = path_with_md(&path.to_string_lossy());
            if snapshot.notes.contains_key(&with_ext) {
                Ok(with_ext)
            } else {
                Ok(with_ext)
            }
        }
    }
}

fn insert_after_block(contents: &mut String, end: usize, generated: &[String]) {
    if generated.is_empty() {
        return;
    }
    let mut lines = split_lines(contents);
    let position = (end + 1).min(lines.len());
    let mut insertion = generated.to_vec();
    if position > 0 && !lines[position - 1].ends_with('\n') {
        lines[position - 1].push('\n');
    }
    lines.splice(position..position, insertion.drain(..));
    *contents = lines.concat();
}

fn insert_tasks_section(
    contents: &mut String,
    generated: &[String],
) -> Result<(), SplitError> {
    *contents = insert_tasks_section_string(contents, generated)?;
    Ok(())
}

fn insert_tasks_section_string(
    contents: &str,
    generated: &[String],
) -> Result<String, SplitError> {
    let mut lines = split_lines(contents);
    let heading_line = lines.iter().position(|line| {
        heading(line).is_some_and(|title| title.eq_ignore_ascii_case("Tasks"))
    });
    match heading_line {
        Some(start) => {
            let end = lines
                .iter()
                .enumerate()
                .skip(start + 1)
                .find_map(|(index, line)| {
                    heading(line).is_some().then_some(index)
                })
                .unwrap_or(lines.len());
            let insertion = (start + 1..end)
                .find(|index| lines[*index].trim().is_empty())
                .unwrap_or(end);
            let mut at = end;
            // Add after existing task rows in this section, keeping the heading's body contiguous.
            while at > start + 1 && lines[at - 1].trim().is_empty() {
                at -= 1;
            }
            let _ = insertion;
            if at > 0 && !lines[at - 1].ends_with('\n') {
                lines[at - 1].push('\n');
            }
            lines.splice(at..at, generated.iter().cloned());
        }
        None => {
            if !lines.is_empty()
                && !lines.last().unwrap().trim().is_empty()
                && !lines.last().unwrap().ends_with('\n')
            {
                lines.last_mut().unwrap().push('\n');
            }
            if !lines.is_empty() && !lines.last().unwrap().trim().is_empty() {
                lines.push("\n".to_string());
            }
            lines.push("## Tasks\n".to_string());
            lines.extend(generated.iter().cloned());
        }
    }
    Ok(lines.concat())
}

fn rebase_children(
    children: &[String],
    source_indent: &str,
    dest_indent: &str,
) -> Vec<String> {
    let rebased = rebase_fragment(
        &children.concat(),
        source_indent,
        dest_indent,
        "",
        "",
        false,
    );
    rebased.split_inclusive('\n').map(str::to_string).collect()
}

/// One indentation unit of the source: a carried req's own indent beyond
/// its structural parent's, else a tab. A new task with no children takes
/// its back-link at this unit.
fn nesting_unit(lines: &[String], candidate: &Candidate) -> String {
    candidate
        .parent
        .and_then(|parent| lines.get(parent))
        .map(|parent| indent(strip_ending(parent)))
        .and_then(|parent| candidate.indent.strip_prefix(parent))
        .filter(|unit| !unit.is_empty())
        .unwrap_or("\t")
        .to_string()
}

/// Refuse to promote rows whose ID the note uses twice. Bob could not say
/// which of the two a link means once one of them is a task.
fn refuse_duplicate_ids(
    in_use: &BlockIdsInUse,
    branches: &[RangeInclusive<usize>],
) -> Result<(), SplitError> {
    let Some((row, other)) = branches
        .iter()
        .find_map(|branch| in_use.duplicate_in(branch))
    else {
        return Ok(());
    };
    let (first, second) = if row.line < other.line {
        (row, other)
    } else {
        (other, row)
    };
    let ids = if first.id == second.id {
        format!("both end in ^{}", first.id)
    } else {
        format!(
            "end in ^{} and ^{}, the same ID to Obsidian",
            first.id, second.id
        )
    };
    Err(error(
        "split_duplicate_id",
        format!(
            "Lines {} and {} {ids} — rename one first",
            first.line + 1,
            second.line + 1
        ),
    ))
}

/// Give each row of `drafts` whose ID `destination` already uses the next
/// free number suffix. Returns the renames, and the final ID of every row.
fn rename_drafts(
    drafts: &mut [Draft],
    destination: &Path,
    dest_in_use: &BlockIdsInUse,
) -> (Vec<RenameRecord>, BTreeMap<String, String>) {
    let fragments: Vec<String> = drafts
        .iter()
        .map(|draft| format!("{}{}", draft.task_line, draft.children.concat()))
        .collect();
    let (fragments, renames, final_ids) = rename_fragments(
        &fragments,
        destination,
        dest_in_use,
        IdCollisionPolicy::Rename,
    )
    .expect("the rename policy never refuses a collision");
    for (draft, fragment) in drafts.iter_mut().zip(&fragments) {
        let mut lines = split_lines(fragment);
        draft.task_line = lines.remove(0);
        draft.children = lines;
        if let Some(id) = final_ids.get(&draft.id) {
            draft.id = id.clone();
        }
    }
    (renames, final_ids)
}

/// `✂ Split N note(s) into tasks · ◯ A · ◯ B`, naming requirements when
/// every pick is one and bullets when notes and requirements mix. Each
/// renamed ID follows as `^old is now ^new`.
fn split_notice(tasks: &[SplitTask], renames: &[RenameRecord]) -> String {
    let reqs = tasks.iter().filter(|task| task.req_depth.is_some()).count();
    let noun = match (reqs, tasks.len()) {
        (0, 1) => "note",
        (0, _) => "notes",
        (1, 1) => "requirement",
        (reqs, total) if reqs == total => "requirements",
        _ => "bullets",
    };
    let titles = tasks
        .iter()
        .map(|task| format!("◯ {}", short_notice_title(&task.title)));
    let renamed = renames.iter().map(|rename| {
        format!("^{} is now ^{}", rename.old_block_id, rename.new_block_id)
    });
    let details = titles.chain(renamed).collect::<Vec<_>>().join(" · ");
    format!("✂ Split {} {noun} into tasks · {details}", tasks.len())
}

fn split_candidate_title(body: &str) -> String {
    let (title, _) = parse_bullet(body);
    clean_split_title(title)
}

/// The words a split carries into the new task's title, stub alias, and
/// minted ID: every agent link and bracketed inline field, then a trailing
/// `^anchor`, then a canonical note-stamp lead removed.
fn clean_split_title(text: &str) -> String {
    let without_links = agents::links::strip_agent_links(text);
    let without_fields = without_inline_fields(&without_links);
    strip_note_stamp(without_trailing_id(&without_fields))
        .trim()
        .to_string()
}

fn without_inline_fields(text: &str) -> std::borrow::Cow<'_, str> {
    SPLIT_INLINE_FIELD_RE.replace_all(text, "")
}

fn parse_bullet(body: &str) -> (&str, bool) {
    let trimmed = body.trim();
    if let Some(rest) = trimmed.strip_prefix("[ ] ") {
        return (rest, false);
    }
    if trimmed.starts_with("[x] ") || trimmed.starts_with("[X] ") {
        return (&trimmed[4..], true);
    }
    (trimmed, false)
}

fn without_trailing_id(title: &str) -> &str {
    let title = title.trim_end();
    if let Some(id) = trailing_block_id_in_line(title) {
        let suffix = format!("^{id}");
        return title.strip_suffix(&suffix).unwrap_or(title).trim_end();
    }
    title
}

fn is_stub(title: &str) -> bool {
    let text = title.trim();
    text.starts_with("[[")
        && text.ends_with("]]")
        && !text[2..text.len().saturating_sub(2)].contains(' ')
        || text.starts_with("[[")
            && !text.contains("]] ")
            && text.ends_with("]]")
}

fn list_body(line: &str) -> Option<&str> {
    line.trim_start().strip_prefix("- ")
}

fn indent(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

fn parent_list_line(
    lines: &[&str],
    index: usize,
    floor: usize,
    fenced: &BTreeSet<usize>,
) -> Option<usize> {
    let current = indent(lines[index]).len();
    (floor..index).rev().find(|prior| {
        !fenced.contains(prior)
            && list_body(lines[*prior]).is_some()
            && indent(lines[*prior]).len() < current
    })
}

fn list_subtree_end(
    lines: &[&str],
    start: usize,
    limit: usize,
    fence_ends: &BTreeMap<usize, usize>,
    fenced: &BTreeSet<usize>,
) -> usize {
    let base = indent(lines[start]).len();
    let mut end = start;
    let last = limit.min(lines.len().saturating_sub(1));
    let mut index = start + 1;
    while index <= last {
        if let Some(fence_end) = fence_ends.get(&index) {
            // A fence at the candidate's indentation is a sibling zone
            // child, while a deeper fence travels with its containing bullet
            // as one opaque unit.
            if indent(lines[index]).len() <= base {
                return end;
            }
            end = fence_end.saturating_sub(1).min(last);
            index = (*fence_end).max(index + 1);
            continue;
        }
        if fenced.contains(&index) {
            index += 1;
            continue;
        }
        let line = lines[index];
        if line.trim().is_empty() {
            index += 1;
            continue;
        }
        if indent(line).len() <= base {
            break;
        }
        end = index;
        index += 1;
    }
    end
}

fn heading(line: &str) -> Option<String> {
    let text = strip_ending(line).trim_start();
    let title = text.strip_prefix("## ")?;
    Some(title.trim().trim_end_matches('#').trim().to_string())
}

fn split_lines(contents: &str) -> Vec<String> {
    if contents.is_empty() {
        return Vec::new();
    }
    contents.split_inclusive('\n').map(str::to_string).collect()
}

fn strip_ending(line: &str) -> &str {
    line.strip_suffix('\n')
        .unwrap_or(line)
        .strip_suffix('\r')
        .unwrap_or(line.strip_suffix('\n').unwrap_or(line))
}

fn split_ending(line: &str) -> (&str, &str) {
    if let Some(text) = line.strip_suffix("\r\n") {
        (text, "\r\n")
    } else if let Some(text) = line.strip_suffix('\n') {
        (text, "\n")
    } else {
        (line, "")
    }
}

fn owner_indent(line: &str) -> String {
    indent(strip_ending(line)).to_string()
}

fn set_trailing_block_id(line: &str, id: &str) -> String {
    if trailing_block_id_in_line(line).is_some() {
        return line.to_string();
    }
    let (content, ending) = split_ending(line);
    format!("{} ^{id}{ending}", content.trim_end())
}

fn line_end_index(lines: &[String], byte_end: usize) -> usize {
    let mut bytes = 0;
    for (index, line) in lines.iter().enumerate() {
        bytes += line.len();
        if bytes >= byte_end {
            return index;
        }
    }
    lines.len().saturating_sub(1)
}

/// The line of the row that ends in `^id`. An example in a fence is no row.
fn locate_line(contents: &str, id: &str) -> Option<usize> {
    let fenced = MarkdownIndex::parse(contents).fenced_lines();
    contents
        .split_inclusive('\n')
        .enumerate()
        .position(|(index, line)| {
            !fenced.contains(&index)
                && trailing_block_id_in_line(line).as_deref() == Some(id)
        })
}

fn alias_for(title: &str) -> String {
    let text = flatten_links(title)
        .replace("**", "")
        .replace("__", "")
        .replace("==", "")
        .replace("~~", "")
        .replace('`', "")
        .replace('|', "/")
        .replace(['[', ']'], "");
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= 80 {
        return collapsed;
    }
    let mut out = String::new();
    for word in collapsed.split_whitespace() {
        if out.chars().count()
            + word.chars().count()
            + usize::from(!out.is_empty())
            + 1
            > 80
        {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out.push('…');
    out
}

fn short_notice_title(title: &str) -> String {
    let collapsed = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= 80 {
        return collapsed;
    }
    let mut out = String::new();
    for word in collapsed.split_whitespace() {
        if out.chars().count()
            + word.chars().count()
            + usize::from(!out.is_empty())
            + 1
            > 80
        {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out.push('…');
    out
}

fn flatten_for_id(title: &str) -> String {
    flatten_links(title)
}

fn flatten_links(text: &str) -> String {
    let wiki = Regex::new(r"\[\[([^\]]+)\]\]").unwrap();
    let out = wiki
        .replace_all(text, |caps: &regex::Captures<'_>| {
            let content = caps.get(1).unwrap().as_str();
            let display = content
                .split('|')
                .nth(1)
                .unwrap_or(content.split('#').next().unwrap_or(content));
            display.to_string()
        })
        .to_string();
    let markdown = Regex::new(r"\[([^\]]+)\]\([^)]*\)").unwrap();
    markdown.replace_all(&out, "$1").to_string()
}

fn inline_field(line: &str, name: &str) -> Option<String> {
    let pattern = Regex::new(&format!(r"\[{name}::\s*([^\]]+)\]")).ok()?;
    pattern
        .captures(line)
        .and_then(|caps| caps.get(1))
        .map(|value| value.as_str().trim().to_string())
}

fn path_with_md(route: &str) -> PathBuf {
    let mut path = PathBuf::from(route);
    if path.extension().is_none() {
        path.set_extension("md");
    }
    path
}

fn note_target(path: &Path) -> String {
    path.with_extension("").to_string_lossy().replace('\\', "/")
}

fn slash_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn error(code: &'static str, message: impl Into<String>) -> SplitError {
    SplitError {
        code,
        message: message.into(),
    }
}
